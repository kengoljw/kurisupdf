//! 主界面事件循环 ui_impl。

use crate::{
    app_icon_bytes, clipboard, demo, demo_stamp_png, diag, empty_click_opens, icons, mode_cursor,
    over_floating, textsel, theme, titlebar, winbar, Cmd, MenuKind, PickList, ANNOT_DEMO_SEEDED,
    APP_ICON_SIZES, CALIB_DEMO_SEEDED, CAPTURE_DEMO_SEEDED, IMAGE_DEMO_SEEDED, PAN_DEMO_FRAMES,
    PICK_DEMO_SEEDED, POLY_DEMO_SEEDED, REPLACE_DEMO_SEEDED, SCALE_DEMO_SEEDED, SEARCH_DEMO,
    SNAP_SAVED, SYMBOL_DEMO_SEEDED, ZOOM_DEMO_SEEDED, PdfApp,
};
use eframe::egui;
use kurisupdf::annotations::{Pt, Shape, Style, SubSel, Tool};
use kurisupdf::pdfguard;
use pdfium_render::prelude::Pdfium;
use std::path::PathBuf;

impl PdfApp {
    pub(crate) fn ui_impl(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        diag::heartbeat();
        if !self.render_spawn_warned {
            if let Some(e) = self.renderer.spawn_error() {
                self.toast(format!("{e}（已降级：暂停渲染）"));
                self.render_spawn_warned = true;
            } else if let Some(e) = self.region_renderer.spawn_error() {
                self.toast(format!("{e}（已降级为整页渲染）"));
                self.render_spawn_warned = true;
            }
        }
        // 当前页的 PDF 自带标注还没读成（当时 PDFium 忙）就每帧再试，直到成功；
        // 失败时 scan_pdf_annots 会安排下一帧重绘，不会因错过渲染完成那一刻而永久漏掉标注。
        let cur_page = self.page_index;
        self.scan_pdf_annots(cur_page, &ctx);
        // 自动编号每帧重算（几十条排序代价可忽略），增删/拖动时自动接号，无需「重新编号」按钮。
        self.seq_nums = self.annot.seq_numbers();
        self.sync_image_textures(&ctx);
        // 排障 KURISU_PAN_DEMO=1：第 30 帧平移、第 45 帧移回，用于验证区域缓存（配 KURISU_REGION_LOG）。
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
        self.save_session_throttled(false);
        // 关窗口时后台写盘的结果：保存完自动关，失败就把工作副本放回去。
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
                    self.close_save_slot = None;
                    if let Some(w) = w {
                        if let Some(t) = &w.temp {
                                let _ = std::fs::remove_file(t);
                            }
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
                    // 写盘失败或线程 panic（超出 catch_unwind）时，从 channel/共享槽捡回工作副本。
                    self.working = w.or_else(|| {
                        self.close_save_slot
                            .take()
                            .and_then(|s| s.lock().unwrap_or_else(|p| p.into_inner()).take())
                    });
                    self.close_save_slot = None;
                    self.toast(format!("保存失败：{e}"));
                    self.close_allowed = false;
                    self.close_confirm = true;
                }
                Some(Err(())) => {
                    self.close_save_rx = None;
                    let recovered = self.close_save_slot.take().and_then(|s| {
                        s.lock().unwrap_or_else(|p| p.into_inner()).take()
                    });
                    if recovered.is_some() {
                        self.working = recovered;
                        self.toast("保存线程异常退出，未保存的改动已保留，请重新保存");
                    } else {
                        self.toast("保存线程异常退出");
                    }
                    self.close_allowed = false;
                    self.close_confirm = true;
                }
                None => {}
            }
        }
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
        // 点关窗：有未保存改动先问；后台还在保存则别让窗口先走；没有改动直接关并记干净退出。
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.close_save_rx.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.any_unsaved() && !self.close_allowed {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_confirm = true;
            } else if !self.clean_exit_saved {
                self.mark_clean_exit();
                self.clean_exit_saved = true;
            }
        }
        // 拖进窗口的 PDF：不管当前有没有打开文档都能直接开（多文件排队）。
        // Windows 走自己的 WM_DROPFILES 队列（winit 的 OLE 拖放悬停时会让界面持续重绘），其它平台仍用 egui 事件。
        let mut dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        dropped.extend(crate::titlebar::take_dropped_files());
        let dropped: Vec<PathBuf> = dropped
            .into_iter()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("pdf"))
                    .unwrap_or(false)
            })
            .collect();
        if !dropped.is_empty() {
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
        // 等锁重试：打开文件 / 页面编辑后的视图重载；绝不在 UI 线程等 PDFium 锁。
        if let Some(reload) = self.pending_view_reload.take() {
            match reload {
                crate::ViewReload::File(path, pwd, reuse) => {
                    self.load_view_from(&path, pwd.as_deref(), &ctx, reuse);
                }
                crate::ViewReload::Memory(bytes, reuse) => {
                    self.load_view_from_bytes(bytes, &ctx, reuse);
                }
            }
        }
        if let Some(path) = self.pending_replace_base.take() {
            self.replace_base(&path, &ctx);
        }
        if let Some((bytes, title)) = self.pending_open_mem.take() {
            self.open_pdf_bytes(bytes, title, &ctx);
        } else if let Some(path) = self.pending_open.take() {
            self.open_pdf(&path, &ctx);
        } else if let Some(path) = self.pending_open_queue.pop_front() {
            self.open_in_tab(&path, &ctx);
        }
        if !self.pending_open_queue.is_empty() {
            ctx.request_repaint();
        }
        ctx.set_zoom_factor(self.ui_scale);
        self.ppp = ctx.pixels_per_point().max(1.0);
        if self.theme_applied != Some(self.theme_dark) {
            theme::apply(&ctx, self.theme_dark);
            if std::env::var("KURISU_NO_TITLEBAR").is_err() {
                winbar::tint(theme::panel_rgb(self.theme_dark), theme::text_rgb(self.theme_dark));
            }
            self.theme_applied = Some(self.theme_dark);

        }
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
        // 用户刚操作过（缩放/平移/点按/按键/拖拽）时后台缩略图先让路；纯悬停不算，否则一直推迟缩略图。
        let interacting = ctx.input(|i| {
            i.events.iter().any(|ev| match ev {
                egui::Event::PointerMoved(_) => i.pointer.any_down(),
                _ => true,
            })
        });
        if interacting {
            pdfguard::note_input();
        }
        if let Ok(v) = std::env::var("KURISU_SCROLL") {
            if let Ok(px) = v.trim().parse::<f32>() {
                if let Some(a) = self.last_viewport.is_positive().then_some(self.last_viewport) {
                    self.continuous_mode = true;
                    self.scroll_y = (self.scroll_y + px).min(self.doc_height() - a.height());
                }
            }
        }
        if let Ok(v) = std::env::var("KURISU_ZOOM") {
            let vp_ok = self.last_viewport.is_positive();
            if vp_ok
                && self.doc_path.is_some()
                && !ZOOM_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
            {
                if let Ok(z) = v.trim().parse::<f32>() {
                    self.set_scale(z);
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
        // KURISU_ZOOM_SEQ=4,8,12 逐级放大，用于验证放大后区域图是否重渲（只设单级 ZOOM 测不到）。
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
        if let Ok(which) = std::env::var("KURISU_DEMO") {
            if self.doc_path.is_some()
                && self.last_viewport.is_positive()
                && !ANNOT_DEMO_SEEDED.load(std::sync::atomic::Ordering::Relaxed)
            {
                demo::seed(self, which.trim());
            }
        }
        if std::env::var("KURISU_SCALE_DEMO").is_ok()
            && !SCALE_DEMO_SEEDED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            if let Some(pdf) = self.doc_path.clone() {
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
                        if let Some(mut pick) = self.scale_ref.clone() {
                            pick.base = Some(Pt::new(120.0, 500.0));
                            pick.p1 = Some(Pt::new(120.0, 380.0));
                            self.scale_ref = Some(pick);
                        }
                    }
                }
            }
        }
        if let Ok(q) = std::env::var("KURISU_SEARCH") {
            if self.doc.is_some() && !SEARCH_DEMO.done() {
                self.search.query = q.clone();
                self.search.trigger_search = true;
                self.search.skip_debounce();
                SEARCH_DEMO.set_done();
            }
            if self.search.has_results() && !SEARCH_DEMO.reported() {
                SEARCH_DEMO.set_reported();
                eprintln!(
                    "SEARCH 命中 {} 处（共 {} 页）",
                    self.search.hits.len(),
                    self.page_count
                );
                if let Ok(q2) = std::env::var("KURISU_SEARCH2") {
                    self.search.query = q2;
                    self.search.skip_debounce();
                }
            }
        }
        if std::env::var("KURISU_DRAG_DEMO").is_ok() && self.doc_path.is_some() {
            if self.drag_symbol.is_none() {
                self.drag_symbol = Some("door-single".to_string());
                self.pending_symbol = None;
            }
        }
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
                        }
                    }
                }
            }
        }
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
        if std::env::var("KURISU_SEQ_DEMO").map(|v| v == "1").unwrap_or(false) {
            if !self.annot.seq.enabled {
                self.annot.seq.enabled = true;
                self.annot.seq.start = 1;
                self.annot.seq.format = kurisupdf::annotations::SeqFormat::Circled;
                self.annot.touch();
            }
        }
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
        self.node_bar_window(&ctx);
        self.pick_window(&ctx);
        self.text_editor_window(&ctx);
        self.calib_window(&ctx);
        self.symbols_window(&ctx);
        self.search_results_window(&ctx);
        self.stamps_window(&ctx);
        self.forms_window(&ctx);
        self.compare_window(&ctx);
        self.keymap_window(&ctx);
        self.capture_symbol_window(&ctx);
        self.settings_window(&ctx);
        self.shortcuts_window(&ctx);
        self.tab_close_confirm_window(&ctx);
        self.close_confirm_window(&ctx);
        self.pwd_window(&ctx);
        self.page_dialog_window(&ctx);
        self.blank_pdf_dialog_window(&ctx);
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
        self.autosave_tick(&ctx);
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
                // 直接退出：ViewportCommand::Close 在无桌面/自动化环境下可能不响应，
                // 导致 bench 进程挂住。bench 已拿到数据，退出安全。
                std::process::exit(0);
            } else {
                ctx.request_repaint();
            }
        }
    }

    pub(crate) fn page_chars(&mut self, page: usize) -> std::sync::Arc<Vec<textsel::CharBox>> {
        if let Some(c) = self.chars_cache.get(&page) {
            return c.clone();
        }
        let chars = match &self.doc {
            Some(doc) => textsel::load_chars(doc, page),
            None => Vec::new(),
        };
        let arc = std::sync::Arc::new(chars);
        self.chars_cache.insert(page, arc.clone());
        arc
    }

    pub(crate) fn handle_text_select(
        &mut self,
        avail: egui::Rect,
        mouse: Option<egui::Pos2>,
        pressed: bool,
        down: bool,
        released: bool,
    ) -> bool {
        let Some(pos) = mouse else {
            return false;
        };
        if !avail.contains(pos) {
            return false;
        }
        let Some(page) = self.page_at_screen(pos, avail) else {
            return false;
        };
        let Some(pt) = self.screen_to_pdf(page, pos, avail) else {
            return false;
        };
        let pad = 4.0 / self.scale.max(0.05);

        if pressed {
            let chars = self.page_chars(page);
            if let Some(i) = textsel::TextSel::index_at(&chars, pt.x, pt.y, pad) {
                self.textsel.page = page;
                self.textsel.anchor = Some(i);
                self.textsel.focus = Some(i);
            } else {
                self.textsel.clear();
            }
            return true;
        }
        if down && self.textsel.anchor.is_some() && self.textsel.page == page {
            let chars = self.page_chars(page);
            if let Some(i) = textsel::TextSel::index_at(&chars, pt.x, pt.y, pad) {
                self.textsel.focus = Some(i);
            }
            return true;
        }
        if released && self.textsel.is_active() {
            // 选完立刻进剪贴板——这个工具的主要用途就是复制
            self.copy_text_selection();
            return true;
        }
        false
    }

    pub(crate) fn toast(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_time = Some(std::time::Instant::now());
    }

    pub(crate) fn copy_text_selection(&mut self) -> bool {
        let page = self.textsel.page;
        let text = self
            .chars_cache
            .get(&page)
            .map(|c| self.textsel.text(c))
            .unwrap_or_default();
        if text.is_empty() {
            return false;
        }
        let n = text.chars().count();
        // 直接用 Win32 剪贴板：egui copy_text 需 clipboard feature，会带入 Linux 依赖。
        if clipboard::set_text(&text) {
            self.toast(format!("已复制 {n} 个字"));
            true
        } else {
            self.toast("复制失败：剪贴板被占用");
            false
        }
    }

    pub(crate) fn draw_toast(&self, painter: &egui::Painter, avail: egui::Rect, ctx: &egui::Context) {
        let Some(t0) = self.status_time else { return };
        let age = t0.elapsed().as_secs_f32();
        if age > 1.8 || self.status.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let alpha = if age > 1.4 {
            (((1.8 - age) / 0.4).clamp(0.0, 1.0) * 215.0) as u8
        } else {
            215
        };
        let galley = painter.layout_no_wrap(
            self.status.clone(),
            egui::FontId::proportional(13.0),
            egui::Color32::from_rgb(245, 245, 245),
        );
        let pad = egui::vec2(12.0, 7.0);
        let size = galley.size() + pad * 2.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(avail.center().x - size.x * 0.5, avail.bottom() - size.y - 20.0),
            size,
        );
        painter.rect_filled(rect, 8.0, egui::Color32::from_black_alpha(alpha));
        painter.galley(rect.min + pad, galley, egui::Color32::WHITE);
    }

    /// 自动保存失败时常驻的红字（不随时间淡出，直到保存成功）。
    pub(crate) fn draw_autosave_error(&self, painter: &egui::Painter, avail: egui::Rect) {
        let Some(err) = &self.autosave_error else { return };
        let dark = self.theme_dark;
        let galley = painter.layout_no_wrap(
            format!("⚠ {err}（稍后自动重试）"),
            egui::FontId::proportional(12.0),
            theme::error_text(dark),
        );
        let pad = egui::vec2(10.0, 5.0);
        let size = galley.size() + pad * 2.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(avail.left() + 12.0, avail.bottom() - size.y - 12.0),
            size,
        );
        painter.rect_filled(rect, 6.0, theme::error_bg(dark));
        painter.galley(rect.min + pad, galley, theme::error_text(dark));
    }

    pub(crate) fn draw_text_selection(&self, painter: &egui::Painter, avail: egui::Rect) {
        if !self.textsel.is_active() {
            return;
        }
        let page = self.textsel.page;
        let Some(chars) = self.chars_cache.get(&page) else {
            return;
        };
        textsel::paint_selection(painter, chars, &self.textsel, |x, y| {
            self.pdf_to_screen(page, Pt::new(x, y), avail)
        });
    }

    /// 按当前工具设置鼠标光标（放在帧末统一设置，避免被后续控件覆盖）。
    pub(crate) fn apply_cursor(&self, ctx: &egui::Context) {
        let Some(pos) = self.pointer_pos else { return };
        if !self.last_viewport.contains(pos) {
            return;
        }
        if over_floating(&[self.props_rect, self.editor_rect, self.menu_rect], Some(pos)) {
            return;
        }
        if ctx
            .layer_id_at(pos)
            .map(|l| l != egui::LayerId::background())
            .unwrap_or(false)
        {
            return;
        }
        if self.annot.tool == Tool::Hand {
            let img = self
                .cursors
                .pick(ctx.pixels_per_point(), self.pointer_down);
            ctx.set_cursor_image(Some(img));
            ctx.set_cursor_icon(egui::CursorIcon::Default);
            return;
        }
        ctx.set_cursor_image(None);
        ctx.set_cursor_icon(mode_cursor(self.annot.tool, self.pointer_down));
    }

    /// 调试用：把当前窗口画面存成 PNG（KURISU_SNAPSHOT=<path>）。
    pub(crate) fn snap_after_frame(&mut self, _frame: &mut eframe::Frame, ctx: &egui::Context) {
        static SNAP_PATH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let Some(path) = SNAP_PATH
            .get_or_init(|| std::env::var("KURISU_SNAPSHOT").ok())
            .clone()
        else {
            return;
        };
        // 图已落盘：本帧退出。
        if SNAP_SAVED.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!("SNAPSHOT: 完成，退出");
            std::process::exit(0);
        }
        self.snap_frames += 1;
        if self.snap_frames == 15 && std::env::var("KURISU_CHECK_TITLEBAR").is_ok() {
            if let Some((l, t, r, b)) = winbar::window_rect() {
                println!(
                    "TITLEBAR 窗口矩形=({l},{t},{r},{b}) 想要={:?} 左上取样={:?} 标题栏取样={:?} 右边缘={:?}",
                    theme::panel_rgb(self.theme_dark),
                    winbar::sample_pixel(l + 3, t + 3),
                    winbar::sample_pixel(l + 60, t + 15),
                    winbar::sample_pixel(r - 3, t + 200),
                );
            }
        }
        let at: u32 = std::env::var("KURISU_SNAPSHOT_FRAME")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(20);
        if self.snap_frames < at {
            ctx.request_repaint();
        } else if self.snap_frames == at {
            {
                eprintln!("SNAPSHOT: 请求截图 frame={at}");
                let p2 = path.clone();
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.resolution();
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for px in image.pixels() {
                        rgba.extend_from_slice(&[px.r(), px.g(), px.b(), px.a()]);
                    }
                    match image::save_buffer(
                        &p2,
                        &rgba,
                        w as u32,
                        h as u32,
                        image::ColorType::Rgba8,
                    ) {
                        Ok(_) => eprintln!("SNAPSHOT: 已保存 {p2} ({w}x{h})"),
                        Err(e) => eprintln!("SNAPSHOT: 保存失败 {e}"),
                    }
                    SNAP_SAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                });
                ctx.request_repaint();
            }
        } else if self.snap_frames <= at + 20 {
            ctx.request_repaint();
            if self.snap_frames == at + 20 {
                eprintln!("SNAPSHOT: 等待超时，关闭");
            }
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(crate) fn try_bind_pdfium(&mut self, path: &std::path::Path) {
        match Pdfium::bind_to_library(path) {
            Ok(b) => {
                self.pdfium = Some(Box::leak(Box::new(Pdfium::new(b))) as &'static Pdfium);
                self.status = format!("已加载 PDFium：{}", path.display());
                self.toast("PDFium 已就绪，可以打开 PDF 了");
            }
            Err(e) => {
                self.status = format!("加载失败：{e}");
                self.toast(format!("加载 PDFium 失败：{e}"));
            }
        }
    }

    pub(crate) fn empty_state(
        &mut self,
        painter: &egui::Painter,
        avail: egui::Rect,
        response: &egui::Response,
        ctx: &egui::Context,
    ) {
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let c = avail.center();
        let text = if self.theme_dark {
            egui::Color32::from_gray(215)
        } else {
            egui::Color32::from_gray(70)
        };
        let dim = if self.theme_dark {
            egui::Color32::from_gray(140)
        } else {
            egui::Color32::from_gray(120)
        };

        // 64 是预渲染档位里真正有的一张：按 1:1 画出来，不做任何缩放
        let badge = 64.0;
        let badge_rect = egui::Rect::from_center_size(
            egui::pos2(c.x, c.y - 58.0),
            egui::vec2(badge, badge),
        );
        if let Some(tex) = self.app_icon_tex(ctx, badge) {
            painter.image(
                tex.id(),
                badge_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }

        painter.text(
            egui::pos2(c.x, c.y + 8.0),
            egui::Align2::CENTER_CENTER,
            "点击任意位置打开 PDF",
            egui::FontId::proportional(20.0),
            text,
        );
        painter.text(
            egui::pos2(c.x, c.y + 34.0),
            egui::Align2::CENTER_CENTER,
            "也可以 Ctrl+O，或者把 PDF 拖进窗口",
            egui::FontId::proportional(13.0),
            dim,
        );
        if !self.status.starts_with("就绪") {
            let galley = painter.layout_no_wrap(
                self.status.clone(),
                egui::FontId::proportional(12.0),
                dim,
            );
            let pad = egui::vec2(14.0, 9.0);
            let size = galley.size() + pad * 2.0;
            let rect = egui::Rect::from_min_max(
                egui::pos2(c.x - size.x * 0.5, c.y + 58.0),
                egui::pos2(c.x + size.x * 0.5, c.y + 58.0 + size.y),
            );
            painter.rect_filled(
                rect,
                8.0,
                egui::Color32::from_black_alpha(215),
            );
            painter.galley(rect.min + pad, galley, egui::Color32::WHITE);
        }

        if empty_click_opens(self.doc.is_some(), response.clicked()) {
            self.open_requested = true;
            // 空闲时不会自动重绘下一帧，必须主动 request_repaint，否则对话框要等鼠标移动才弹出。
            ctx.request_repaint();
        }
    }

    /// 取一张够用的图标纹理（px 逻辑尺寸→屏幕像素）；挑不小于需要的档位而非最接近，避免放大发糊。
    pub(crate) fn app_icon_tex(&mut self, ctx: &egui::Context, px: f32) -> Option<egui::TextureHandle> {
        let want = (px * ctx.pixels_per_point()).round().max(8.0) as u32;
        let bucket = APP_ICON_SIZES
            .iter()
            .copied()
            .find(|s| *s >= want)
            .unwrap_or(*APP_ICON_SIZES.last()?);
        if let Some(t) = self.app_icon_tex.get(&bucket) {
            return Some(t.clone());
        }
        let bytes = app_icon_bytes(bucket);
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (w, h_px) = img.dimensions();
        let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h_px as usize], img.as_raw());
        let tex = ctx.load_texture(
            format!("app-icon-{bucket}"),
            ci,
            egui::TextureOptions::LINEAR,
        );
        self.app_icon_tex.insert(bucket, tex.clone());
        Some(tex)
    }

    pub(crate) fn handle_search_keys(&mut self, ctx: &egui::Context) {
        if !self.search.has_results() {
            return;
        }
        let (enter, shift) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift));
        if enter {
            if self.search.next_hit(!shift).is_some() {
                let idx = self.search.current_hit;
                self.jump_to_search_hit(idx, ctx);
            }
        }
    }

    /// 跳到第 idx 个搜索结果（设置当前页 + 连续模式滚动到命中处）。
    pub(crate) fn jump_to_search_hit(&mut self, idx: usize, ctx: &egui::Context) {
        let Some(hit) = self.search.hits.get(idx) else {
            return;
        };
        let (page, rect) = (hit.page, hit.rect);
        self.search.current_hit = idx;
        self.page_index = page;
        if self.continuous_mode {
            let tops = self.page_tops();
            let page_top = tops.get(page).copied().unwrap_or(0.0);
            let hit_y = (self.page_dims[page].1 - rect.max.y) * self.scale;
            self.scroll_y = (page_top + hit_y - self.last_viewport.height() * 0.4).max(0.0);
        }
        ctx.request_repaint();
    }
}

impl Drop for PdfApp {
    fn drop(&mut self) {
        // 退出时清掉临时镜像（工作副本的显示副本，不是用户文件）
        if let Some(w) = self.working.take() {
            if let Some(t) = &w.temp {
                                let _ = std::fs::remove_file(t);
                            }
        }
        for t in self.tabs.drain(..) {
            if let Some(p) = t.path {
                crate::app_files::remove_untitled_temp(&p);
            }
            if let Some(st) = t.state {
                if let Some(w) = st.working {
                    if let Some(t) = &w.temp {
                                let _ = std::fs::remove_file(t);
                            }
                }
            }
        }
        crate::app_files::cleanup_newpdf_temps_for_pid(std::process::id());
    }
}

impl eframe::App for PdfApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        diag::stage("退出：销毁 GL 资源/窗口");
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // 窗口标题以这里为准（winit 某些路径会用 app_name 覆盖 viewport 标题）
        if !self.title_sent {
            self.title_sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Title("KURISUpdf".to_owned()));
        }
        if !self.frame_ready {
            self.frame_ready = true;
            titlebar::enable_custom_frame(&ctx);
        }

        self.ui_impl(ui);
        if !self.close_allowed && self.close_save_rx.is_none() {
            diag::stage("界面主循环");
        }
        self.snap_after_frame(_frame, &ctx);
    }
}

