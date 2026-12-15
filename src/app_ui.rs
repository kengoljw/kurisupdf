//! 主界面事件循环 `ui_impl`（从 `main.rs` 搬出的 11.7 第三批）。

use crate::{
    demo, demo_stamp_png, diag, icons, theme, winbar, Cmd, MenuKind, PickList,
    ANNOT_DEMO_SEEDED, CALIB_DEMO_SEEDED, CAPTURE_DEMO_SEEDED, IMAGE_DEMO_SEEDED,
    PAN_DEMO_FRAMES, PICK_DEMO_SEEDED, POLY_DEMO_SEEDED, REPLACE_DEMO_SEEDED,
    SCALE_DEMO_SEEDED, SEARCH_DEMO, SYMBOL_DEMO_SEEDED, ZOOM_DEMO_SEEDED, PdfApp,
};
use eframe::egui;
use kurisupdf::annotations::{Pt, Shape, Style, SubSel, Tool};
use kurisupdf::pdfguard;
use std::path::PathBuf;

impl PdfApp {
    /// 界面主体。
    ///
    /// 不含任何 eframe 专属操作（窗口标题、边框、截图），所以测试可以拿
    /// `egui_kittest` 把它离屏渲染出来——不需要真的开一个窗口。
    pub(crate) fn ui_impl(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        diag::heartbeat();
        // 自动编号：每帧重算一遍（几十条标注的排序，代价可以忽略），
        // 好处是增删/拖动/改顺序时号自己就接上，不需要任何"重新编号"按钮
        self.seq_nums = self.annot.seq_numbers();
        self.sync_image_textures(&ctx);
        // 排障：KURISU_PAN_DEMO=1 —— 第 30 帧平移到别处、第 45 帧再移回来。
        // 用来量区域缓存到底省了多少（配合 KURISU_REGION_LOG 看日志）。
        if std::env::var("KURISU_PAN_DEMO").is_ok() {
            let n = PAN_DEMO_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            match n {
                30 => {
                    self.offset.x -= 500.0;
                    eprintln!("PAN 平移出去 {}px", 500);
                }
                45 => {
                    self.offset.x += 500.0;
                    eprintln!("PAN 平移回来 {}px", 500);
                }
                _ => {}
            }
        }
        self.poll_search(&ctx);
        // 会话快照：状态变了才写盘，且最多 2 秒一次（崩了/被强杀之后能原样回来）
        self.save_session_throttled(false);
        // 关窗口时后台写盘的结果：保存完自动关，失败就把工作副本放回去
        if self.close_save_rx.is_some() {
            let done = self.close_save_rx.as_ref().and_then(|rx| match rx.try_recv() {
                Ok(v) => Some(Ok(v)),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    None
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(())),
            });
            match done {
                Some(Ok((Ok(()), w))) => {
                    self.close_save_rx = None;
                    if let Some(w) = w {
                        let _ = std::fs::remove_file(&w.temp);
                    }
                    self.saved_hash = self.annot.user_hash();
                    self.save_dirty = None;
                    self.close_allowed = true;
                    self.close_confirm = false;
                    self.mark_clean_exit();
                    self.clean_exit_saved = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Some(Ok((Err(e), w))) => {
                    self.close_save_rx = None;
                    self.working = w;
                    self.toast(format!("保存失败：{e}"));
                    self.close_allowed = false;
                    self.close_confirm = true;
                }
                Some(Err(())) => {
                    self.close_save_rx = None;
                    self.toast("保存线程异常退出");
                    self.close_allowed = false;
                }
                None => {}
            }
        }
        // 后台导出 PNG 的结果
        if self.export_rx.is_some() {
            match self.export_rx.as_ref().map(|rx| rx.try_recv()) {
                Some(Ok(res)) => {
                    self.export_rx = None;
                    match res {
                        Ok(msg) => self.toast(msg),
                        Err(e) => self.toast(e),
                    }
                }
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                _ => {
                    self.export_rx = None;
                }
            }
        }
        // 点窗口关闭：有没保存的页面改动就先问一句
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.close_save_rx.is_some() {
                // 后台还在保存：别让窗口先跑掉
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.any_unsaved() && !self.close_allowed {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_confirm = true;
            } else if !self.clean_exit_saved && self.close_allowed {
                // 没有未保存改动，直接关：这也是正常退出
                self.mark_clean_exit();
                self.clean_exit_saved = true;
            } else if !self.clean_exit_saved {
                self.mark_clean_exit();
                self.clean_exit_saved = true;
            }
        }
        // 拖进窗口的 PDF：不管当前有没有打开文档都能直接开（多文件排队）
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| {
                    let p = f.path().to_path_buf();
                    let is_pdf = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("pdf"))
                        .unwrap_or(false);
                    is_pdf.then_some(p)
                })
                .collect()
        });
        if !dropped.is_empty() {
            // 丢文件进来也是用户操作：后台缩略图/渲染先让路
            pdfguard::note_input();
            for p in dropped {
                if !self.pending_open_queue.contains(&p)
                    && !self.tabs.iter().any(|t| t.path.as_deref() == Some(p.as_path()))
                {
                    self.pending_open_queue.push_back(p);
                }
            }
            ctx.request_repaint();
        }
        // 等锁重试：打开文件 / 页面编辑后的视图重载。
        // 绝不在 UI 线程等 PDFium 锁（慢机上整页渲染一占就是几秒到几十秒）。
        if let Some((path, pwd)) = self.pending_view_reload.take() {
            self.load_view_from(&path, pwd.as_deref(), &ctx);
        }
        if let Some(path) = self.pending_replace_base.take() {
            self.replace_base(&path, &ctx);
        }
        if let Some(path) = self.pending_open.take() {
            self.open_pdf(&path, &ctx);
        } else if let Some(path) = self.pending_open_queue.pop_front() {
            self.open_in_tab(&path, &ctx);
        }
        if !self.pending_open_queue.is_empty() {
            ctx.request_repaint();
        }
        // 界面缩放 / 主题
        ctx.set_zoom_factor(self.ui_scale);
        self.ppp = ctx.pixels_per_point().max(1.0);
        if self.theme_applied != Some(self.theme_dark) {
            theme::apply(&ctx, self.theme_dark);
            // 窗口栏也刷成同一套颜色（Windows 11；老系统忽略）
            if std::env::var("KURISU_NO_TITLEBAR").is_err() {
                winbar::tint(theme::panel_rgb(self.theme_dark), theme::text_rgb(self.theme_dark));
            }
            self.theme_applied = Some(self.theme_dark);

        }
        // 截图核对用：两个叠放的矩形 + 已经弹出的候选列表（KURISU_PICK_DEMO=1）
        if std::env::var("KURISU_PICK_DEMO").map(|v| v == "1").unwrap_or(false)
            && self.doc_path.is_some()
            && self.last_viewport.is_positive()
            && !PICK_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            let st = self.annot.style.clone();
            let big = self.annot.add(
                0,
                Shape::Rect {
                    a: Pt::new(150.0, 260.0),
                    b: Pt::new(520.0, 560.0),
                },
                st.clone(),
            );
            let small = self.annot.add(
                0,
                Shape::Rect {
                    a: Pt::new(220.0, 330.0),
                    b: Pt::new(360.0, 450.0),
                },
                st,
            );
            self.annot.select_only(small);
            if let Some(at) = self.pdf_to_screen(0, Pt::new(250.0, 360.0), self.last_viewport) {
                self.pick_list = Some(PickList {
                    at,
                    ids: vec![small, big],
                    press: Pt::new(250.0, 360.0),
                });
            }
        }
        // 截图核对用：加一条尺寸标注并切到标定工具（KURISU_CALIB_DEMO=1）
        if std::env::var("KURISU_CALIB_DEMO").map(|v| v == "1").unwrap_or(false)
            && self.doc_path.is_some()
            && !CALIB_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            let style = self.annot.style.clone();
            self.annot.add(
                0,
                Shape::Dimension {
                    a: Pt::new(120.0, 480.0),
                    b: Pt::new(520.0, 480.0),
                    gap: 26.0,
                },
                style,
            );
            self.annot.tool = Tool::Calibrate;
        }
        // 用户刚操作过（缩放/平移/点按/按键/拖拽）→ 后台活儿（缩略图）先让路。
        // 纯悬停移动不算，否则只是动鼠标就会一直推迟缩略图。
        let interacting = ctx.input(|i| {
            i.events.iter().any(|ev| match ev {
                egui::Event::PointerMoved(_) => i.pointer.any_down(),
                _ => true,
            })
        });
        if interacting {
            pdfguard::note_input();
        }
        // 压测用：每帧滚动 KURISU_SCROLL 像素（测连续模式的内存/翻页）
        if let Ok(v) = std::env::var("KURISU_SCROLL") {
            if let Ok(px) = v.trim().parse::<f32>() {
                if let Some(a) = self.last_viewport.is_positive().then_some(self.last_viewport) {
                    self.continuous_mode = true;
                    self.scroll_y = (self.scroll_y + px).min(self.doc_height() - a.height());
                }
            }
        }
        // 截图核对用：直接把缩放设到指定倍数（KURISU_ZOOM=12）
        if let Ok(v) = std::env::var("KURISU_ZOOM") {
            // 等视口有了再种（首帧 last_viewport 还是空的，对不准页面中心）
            let vp_ok = self.last_viewport.is_positive();
            if vp_ok
                && self.doc_path.is_some()
                && !ZOOM_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
            {
                if let Ok(z) = v.trim().parse::<f32>() {
                    self.set_scale(z);
                    // 对准页面中心，不然 1200% 第一眼是空白边距
                    let vp = self.last_viewport.size();
                    if !self.continuous_mode {
                        let size = self.view_size_px(self.page_index);
                        if size.x > vp.x {
                            self.offset.x = -(size.x - vp.x) * 0.5;
                        }
                        if size.y > vp.y {
                            self.offset.y = -(size.y - vp.y) * 0.5;
                        }

                    }
                }
            }
        }
        // 截图核对用：按顺序逐级放大（KURISU_ZOOM_SEQ=4,8,12），每级停 40 帧。
        // 用来验证"放大之后会不会重新渲染区域图"——只设一次 KURISU_ZOOM 是测不出来的：
        // 那时还没有旧区域图可复用，走不到那条判断。
        if let Ok(seq) = std::env::var("KURISU_ZOOM_SEQ") {
            if self.doc_path.is_some() && self.last_viewport.is_positive() {
                use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
                static TICK: AtomicU32 = AtomicU32::new(0);
                static STEP: AtomicUsize = AtomicUsize::new(0);
                let steps: Vec<f32> = seq
                    .split(',')
                    .filter_map(|x| x.trim().parse::<f32>().ok())
                    .collect();
                let t = TICK.fetch_add(1, Ordering::Relaxed);
                let delay = std::env::var("KURISU_ZOOM_SEQ_DELAY")
                    .ok()
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(40);
                if t >= delay && (t - delay) % 40 == 39 {
                    if let Some(z) = steps.get(STEP.load(Ordering::Relaxed)) {
                        self.set_scale(*z);
                        let vp = self.last_viewport.size();
                        let size = self.view_size_px(self.page_index);
                        if size.x > vp.x {
                            self.offset.x = -(size.x - vp.x) * 0.5;
                        }
                        if size.y > vp.y {
                            self.offset.y = -(size.y - vp.y) * 0.5;
                        }
                        STEP.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
        // 截图核对用：在图库符号放上去（KURISU_PLACE_SYMBOL=door-single）
        if let Ok(id) = std::env::var("KURISU_PLACE_SYMBOL") {
            if self.doc_path.is_some()
                && self.last_viewport.is_positive()
                && !SYMBOL_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
            {
                if self.symbols.get(&id).is_some() {
                    let a = self.annot.add(
                        self.page_index,
                        Shape::Symbol {
                            id,
                            a: Pt::new(120.0, 200.0),
                            b: Pt::new(220.0, 300.0),
                        },
                        self.annot.style.clone(),
                    );
                    self.annot.select_only(a);
                    self.annot.sub = SubSel::None;
                }
            }
        }
        // 截图核对用：README 说明图用的演示标注（KURISU_DEMO=legend|plan|symbols）
        if let Ok(which) = std::env::var("KURISU_DEMO") {
            if self.doc_path.is_some()
                && self.last_viewport.is_positive()
                && !ANNOT_DEMO_SEEDED.load(std::sync::atomic::Ordering::Relaxed)
            {
                demo::seed(self, which.trim());
            }
        }
        // 截图核对用：把一段"按参考点缩放"的取点点到第二步，看清叠加提示
        // （配合 KURISU_CURSOR 一起用：能看到基线、参考点 1、橡皮线和缩放预览框）
        if std::env::var("KURISU_SCALE_DEMO").is_ok()
            && !SCALE_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            if let Some(pdf) = self.doc_path.clone() {
                // 现场生成一张"图章"样的图，不往仓库里塞二进制
                let bytes = demo_stamp_png();
                if let Ok(bytes) = bytes {
                    if let Ok(hash) = kurisupdf::assets::store(&pdf, &bytes) {
                        let mut st = Style::default();
                        st.blend = kurisupdf::annotations::BlendMode::Multiply;
                        self.annot.push_undo();
                        let id = self.annot.add(
                            0,
                            Shape::Image {
                                asset: hash,
                                a: Pt::new(120.0, 380.0),
                                b: Pt::new(300.0, 500.0),
                            },
                            st,
                        );
                        self.sync_image_textures(&ctx);
                        self.begin_scale_ref(id);
                        // 直接补上前两步：基点、参考点 1
                        if let Some(mut pick) = self.scale_ref.clone() {
                            pick.base = Some(Pt::new(120.0, 500.0));
                            pick.p1 = Some(Pt::new(120.0, 380.0));
                            self.scale_ref = Some(pick);
                        }
                    }
                }
            }
        }
        // 截图核对用：KURISU_SEARCH=<词> 打开就搜（顺便量"首次抽取 vs 二次命中"）
        if let Ok(q) = std::env::var("KURISU_SEARCH") {
            if self.doc.is_some() && !SEARCH_DEMO.done() {
                self.search.query = q.clone();
                self.search.trigger_search = true;
                self.search.skip_debounce(); // 截图时不等 300ms
                SEARCH_DEMO.set_done();
            }
            // 结果回来了就打在日志里（KURISU_TIMING/REGION_LOG 都能看见）
            if self.search.has_results() && !SEARCH_DEMO.reported() {
                SEARCH_DEMO.set_reported();
                eprintln!(
                    "SEARCH 命中 {} 处（共 {} 页）",
                    self.search.hits.len(),
                    self.page_count
                );
                // 第二个词：文本层已经建好，这一次应该只剩纯匹配的耗时
                if let Ok(q2) = std::env::var("KURISU_SEARCH2") {
                    self.search.query = q2;
                    self.search.skip_debounce();
                }
            }
        }
        // 截图核对用：假装正从图库拖一个符号（KURISU_DRAG_DEMO=1 + KURISU_CURSOR）
        if std::env::var("KURISU_DRAG_DEMO").is_ok() && self.doc_path.is_some() {
            if self.drag_symbol.is_none() {
                self.drag_symbol = Some("door-single".to_string());
                self.pending_symbol = None;
            }
        }
        // 截图核对用：画三笔再打开「存进图库」弹窗（KURISU_CAPTURE_DEMO=1）
        if std::env::var("KURISU_CAPTURE_DEMO").is_ok()
            && !CAPTURE_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            let mut st = Style::default();
            st.fill = Some([230, 200, 170]);
            st.fill_alpha = 90;
            self.annot.add(
                0,
                Shape::Rect {
                    a: Pt::new(150.0, 420.0),
                    b: Pt::new(320.0, 560.0),
                },
                st,
            );
            self.annot.add(
                0,
                Shape::Line {
                    a: Pt::new(150.0, 560.0),
                    b: Pt::new(320.0, 420.0),
                    bulge: 0.0,
                },
                Style::default(),
            );
            let ids: Vec<u64> = self.annot.items.iter().map(|a| a.id).collect();
            self.annot.selected = ids.last().copied();
            ids.iter().for_each(|id| {
                self.annot.multi.insert(*id);
            });
            self.begin_capture_symbol();
        }
        // 截图核对用：把 KURISU_IMAGE_DEMO 指定的图片插进来（正片叠底）
        if let Ok(p) = std::env::var("KURISU_IMAGE_DEMO") {
            if let Some(pdf) = self.doc_path.clone() {
                if !IMAGE_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    if let Ok(bytes) = std::fs::read(p.trim()) {
                        if let Ok(hash) = kurisupdf::assets::store(&pdf, &bytes) {
                            let mut st = Style::default();
                            st.blend = kurisupdf::annotations::BlendMode::Multiply;
                            st.stroke = [200, 60, 60];
                            self.annot.push_undo();
                            let id = self.annot.add(
                                self.page_index,
                                Shape::Image {
                                    asset: hash,
                                    a: Pt::new(120.0, 380.0),
                                    b: Pt::new(420.0, 620.0),
                                },
                                st,
                            );
                            self.annot.select_only(id);
                            self.sync_image_textures(&ctx);
                            self.props_more = true;
                        }
                    }
                }
            }
        }
        // 截图核对用：先加两条标注，再把底图换成 KURISU_REPLACE_DEMO 指定的 PDF
        // （验证"标注留在原地"这条路）
        if let Ok(p) = std::env::var("KURISU_REPLACE_DEMO") {
            if self.doc_path.is_some()
                && !REPLACE_DEMO_SEEDED.load(std::sync::atomic::Ordering::Relaxed)
            {
                REPLACE_DEMO_SEEDED.store(true, std::sync::atomic::Ordering::Relaxed);
                self.annot.add(
                    0,
                    Shape::Rect {
                        a: Pt::new(80.0, 560.0),
                        b: Pt::new(300.0, 700.0),
                    },
                    Style::default(),
                );
                let mut ts = Style::default();
                ts.font_size = 20.0;
                self.annot.add(
                    0,
                    Shape::Text {
                        pos: Pt::new(80.0, 520.0),
                        text: "这条批注应该留在原地".into(),
                    },
                    ts,
                );
                self.replace_base(std::path::Path::new(p.trim()), &ctx);
            }
        }
        // 截图核对用：打开自动编号（KURISU_SEQ_DEMO=1），配合 KURISU_DEMO 的标签一起看
        if std::env::var("KURISU_SEQ_DEMO").map(|v| v == "1").unwrap_or(false) {
            if !self.annot.seq.enabled {
                self.annot.seq.enabled = true;
                self.annot.seq.start = 1;
                self.annot.seq.format = kurisupdf::annotations::SeqFormat::Circled;
            }
        }
        // 截图核对用：放一个折线并选中它（看属性面板的「节点编辑」那两行）
        if std::env::var("KURISU_POLY_DEMO").map(|v| v == "1").unwrap_or(false)
            && self.doc_path.is_some()
            && !POLY_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            let mut st = self.annot.style.clone();
            st.show_measure = true;
            let id = self.annot.add(
                0,
                Shape::polyline(vec![
                    Pt::new(150.0, 220.0),
                    Pt::new(360.0, 300.0),
                    Pt::new(540.0, 240.0),
                ]),
                st,
            );
            self.annot.selected = Some(id);
            // 选中第一条边，截图里能看到「插点/成弧」是可用状态
            self.annot.sub = SubSel::Edge(0);
        }
        let bench_t0 = self.bench.as_ref().map(|_| std::time::Instant::now());
        if let Some(b) = self.bench.as_mut() {
            if !b.started {
                b.started = true;
                self.bench_seed();
            }
        }
        self.collect_render(&ctx);
        // 后台"打开"对话框的结果
        if let Some(rx) = self.open_dialog_rx.take() {
            match rx.try_recv() {
                Ok(Some(path)) => self.open_in_tab(&path, &ctx),
                Ok(None) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.open_dialog_rx = Some(rx);
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if std::mem::take(&mut self.open_requested) {
            self.run_cmd(Cmd::Open, &ctx);
        }
        self.poll_inbox(&ctx);
        self.title_bar(ui, &ctx);
        self.toolbar(ui, &ctx);
        self.tab_strip(ui, &ctx);
        self.viewer(ui, &ctx);
        self.handle_search_keys(&ctx);
        self.props_window(&ctx);
        self.pick_window(&ctx);
        self.text_editor_window(&ctx);
        self.calib_window(&ctx);
        self.symbols_window(&ctx);
        self.stamps_window(&ctx);
        self.compare_window(&ctx);
        self.keymap_window(&ctx);
        self.capture_symbol_window(&ctx);
        self.settings_window(&ctx);
        self.shortcuts_window(&ctx);
        self.close_confirm_window(&ctx);
        self.pwd_window(&ctx);
        self.page_dialog_window(&ctx);
        if std::env::var("KURISU_MENU_PREVIEW").is_ok() {
            egui::Window::new("右键菜单预览")
                .default_pos(egui::pos2(340.0, 130.0))
                .show(&ctx, |ui| self.canvas_menu_ui(ui));
            for (i, (title, kind)) in [
                ("文件菜单", MenuKind::File),
                ("编辑菜单", MenuKind::Edit),
                ("页面菜单", MenuKind::Pages),
                ("设置菜单", MenuKind::Settings),
            ]
            .into_iter()
            .enumerate()
            {
                egui::Window::new(title)
                    .default_pos(egui::pos2(600.0 + i as f32 * 225.0, 130.0))
                    .resizable(false)
                    .title_bar(false)
                    .show(&ctx, |ui| {
                        let _ = self.menu_body(ui, kind);
                    });
            }
        }
        if std::env::var("KURISU_ICON_SHEET").is_ok() {
            egui::Window::new("图标总览")
                .default_width(660.0)
                .resizable(false)
                .show(&ctx, |ui| {
                    let mut all = icons::names();
                    all.sort();
                    let cols = 8;
                    let cell = egui::vec2(80.0, 56.0);
                    let rows = (all.len() + cols - 1) / cols;
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(cell.x * cols as f32, cell.y * rows as f32),
                        egui::Sense::hover(),
                    );
                    for (i, name) in all.iter().enumerate() {
                        let cx = rect.left() + (i % cols) as f32 * cell.x;
                        let cy = rect.top() + (i / cols) as f32 * cell.y;
                        let icon_rect = egui::Rect::from_center_size(
                            egui::pos2(cx + cell.x * 0.5, cy + 24.0),
                            egui::vec2(34.0, 34.0),
                        );
                        icons::paint(ui.painter(), icon_rect, name, ui.visuals().text_color());
                        ui.painter().text(
                            egui::pos2(cx + cell.x * 0.5, cy + 46.0),
                            egui::Align2::CENTER_CENTER,
                            *name,
                            egui::FontId::proportional(9.0),
                            ui.visuals().weak_text_color(),
                        );
                    }
                });
        }
        self.help_window(&ctx);
        self.pdfium_help_window(&ctx);
        self.autosave_tick();
        self.apply_cursor(&ctx);

        if let (Some(b), Some(t0)) = (self.bench.as_mut(), bench_t0) {
            b.frames += 1;
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            if b.frames > 3 {
                b.sum_ms += ms;
                b.max_ms = b.max_ms.max(ms);
            }
            if b.frames >= 63 {
                eprintln!(
                    "BENCH: frames={} avg_ms={:.2} max_ms={:.2} annots={}",
                    b.frames,
                    b.sum_ms / (b.frames - 3) as f64,
                    b.max_ms,
                    self.annot.items.len()
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint();
            }
        }
    }
}
