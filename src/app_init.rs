//! `PdfApp::new` 启动装配、收件箱轮询与压测种子。

use crate::{
    defaults_path, diag, fonts, locate_pdfium, prefs_path, render, search, shortcuts,
    shortcuts_path, sidebar, textsel, BenchState, HandCursors, PageDialog, PageDialogMode, PdfApp,
    PwdDialog, PwdMode, ScaleMode, TextEditor,
};
use eframe::egui;
use kurisupdf::annotations::{
    AnchorStyle, AnnotStore, BlendMode, LineStyle, PinPos, Pt, Shape, Style, Tool,
};
use pdfium_render::prelude::Pdfium;
use std::collections::HashMap;

impl PdfApp {
    pub(crate) fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        // 上次崩溃/强杀留下的明文工作副本：超过 1 小时的启动即清。
        let removed = kurisupdf::pdfwrite::cleanup_stale_work_copies();
        if removed > 0 {
            eprintln!("已清理 {removed} 个残留工作副本");
        }
        fonts::setup_chinese_fonts(&_cc.egui_ctx);
        // 记下显卡/驱动，卡顿日志里能看到。
        if _cc.gl.is_some() {
            crate::multiply_gl::set_gpu_enabled(true);
        }
        if let Some(gl) = &_cc.gl {
            use eframe::glow::HasContext as _;
            let (r, v, ver) = unsafe {
                (
                    gl.get_parameter_string(eframe::glow::RENDERER),
                    gl.get_parameter_string(eframe::glow::VENDOR),
                    gl.get_parameter_string(eframe::glow::VERSION),
                )
            };
            diag::set_gl(&r, &v, &ver);
        }

        let mut annot = AnnotStore::new();
        if let Some(path) = defaults_path() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let st = Style::from_conf(&text);
                annot.default_style = st.clone();
                annot.style = st;
            }
        }

        let pdfium = match locate_pdfium() {
            Some(path) => match Pdfium::bind_to_library(&path) {
                Ok(bindings) => {
                    let p = Pdfium::new(bindings);
                    Some(Box::leak(Box::new(p)) as &'static Pdfium)
                }
                Err(e) => {
                    eprintln!("PDFium 绑定失败 ({path:?}): {e}");
                    None
                }
            },
            None => {
                eprintln!("未找到 pdfium.dll：请设置 PDFIUM_LIB_PATH 或将 DLL 放到可执行文件旁");
                None
            }
        };

        let zoom_presets = prefs_path()
            .map(|p| kurisupdf::prefs::load_zoom_presets(&p))
            .unwrap_or_else(|| kurisupdf::prefs::DEFAULT_ZOOM_PRESETS.to_vec());
        let zoom_presets_text = kurisupdf::prefs::format_zoom_presets(&zoom_presets);
        let symbol_defaults = prefs_path()
            .map(|p| kurisupdf::prefs::load_symbol_defaults(&p))
            .unwrap_or_default();
        let overlay_prefs = prefs_path()
            .map(|p| kurisupdf::prefs::load_overlay_prefs(&p))
            .unwrap_or_default();
        crate::app_files::cleanup_stale_newpdf_temps();

        Self {
            status: match pdfium {
                Some(_) => "就绪：点击「打开」选择 PDF".to_owned(),
                None => "PDFium 绑定失败，无法继续".to_owned(),
            },
            pdfium,
            doc: None,
            doc_bytes: None,
            page_index: 0,
            page_count: 0,
            page_dims: Vec::new(),
            dims_known: Vec::new(),
            pdf_annots_scanned: std::collections::HashSet::new(),
            pdf_annot_colors: None,
            open_dialog_rx: None,
            scale: 1.0,
            offset: egui::Vec2::ZERO,
            scroll_y: 0.0,
            renderer: render::Renderer::new(),
            region_renderer: render::RegionRenderer::new(),
            symbols: {
                // 内置示例 + 程序目录 symbols/ 里的用户符号。
                let mut lib = kurisupdf::symbols::SymbolLibrary::builtin();
                if let Some(dir) = kurisupdf::symbols::SymbolLibrary::dir_near_exe() {
                    if let Ok(n) = lib.load_dir(&dir) {
                        if n > 0 && std::env::var("KURISU_TIMING").is_ok() {
                            eprintln!("TIMING 图库载入 {n} 个符号：{}", dir.display());
                        }
                    }
                }
                lib
            },
            page_textures: HashMap::new(),
            streaming_page: HashMap::new(),
            region_tex: HashMap::new(),
            region_cache: kurisupdf::regioncache::RegionCache::new(
                // 和整页纹理缓存同一个量级：低内存机 16MP，大内存 40MP
                (kurisupdf::mem::cache_pixel_budget() * 1024.0 * 1024.0) as usize,
            ),
            region_cache_hit: None,
            region_requested: HashMap::new(),
            loupe_renderer: render::RegionRenderer::new(),
            loupe_tex: None,
            loupe_requested: None,
            loupe_want: std::cell::Cell::new(None),
            loupe_idle_since: None,
            color_refill: None,
            color_refill_cell: std::cell::Cell::new(None),
            region_unavailable: false,
            region_sent_at: None,
            region_stall: 0,
            region_wait_s: 3.0,
            region_hard_fail: false,
            region_rtt_ms: 0,
            region_retry_at: None,
            requested: HashMap::new(),
            render_retry_at: HashMap::new(),
            render_failed: std::collections::HashSet::new(),
            gray_base: std::env::var("KURISU_GRAY").is_ok(),
            seq_nums: HashMap::new(),
            mesh_cache: std::cell::RefCell::new(Default::default()),
            img_tex: HashMap::new(),
            zoom_at: None,
            last_viewport: egui::Rect::NOTHING,
            sidebar: sidebar::Sidebar::new(),
            show_sidebar: true,
            // 可用 KURISU_CONTINUOUS=1 强制以连续模式启动（调试用）
            continuous_mode: std::env::var("KURISU_CONTINUOUS").map(|v| v == "1").unwrap_or(false),
            search: search::SearchState::new(),
            search_service: search::SearchService::new(),
            annot,
            drag: None,
            text_editor: None,
            snap_frames: 0,
            props_rect: None,
            props_pos: None,
            editor_rect: None,
            menu_rect: None,
            hover_len_hint: None,
            hover_len_hovered: None,
            show_pdf_annots: true,
            calib_first: None,
            scale_ref: None,
            capture_symbol: None,
            drag_symbol: None,
            clean_exit_saved: false,
            session_json: None,
            session_at: None,
            calib_dialog: None,
            saved_hash: 0,
            dim_first: None,
            pending_pick: None,
            snap_hint: None,
            snap_enabled: true,
            last_modifiers: egui::Modifiers::default(),
            pdfium_help_dismissed: false,
            rotation: 0,
            // 视口数：KURISU_VIEWS=2 开启分屏（右侧视口纯渲染，交互只作用于左侧）
            views: if std::env::var("KURISU_VIEWS").map(|v| v == "2").unwrap_or(false) {
                let v0 = crate::view_state::ViewState::new();
                vec![v0.clone(), v0]
            } else {
                vec![crate::view_state::ViewState::new()]
            },
            active_view: 0,
            draw_view: 0,
            // 截图核对用：KURISU_SHOW_SETTINGS=1 启动就打开设置面板
            show_settings: std::env::var("KURISU_SHOW_SETTINGS").is_ok(),
            show_search_results: false,
            zoom_presets,
            zoom_presets_text,
            symbol_defaults,
            show_symbols: std::env::var("KURISU_SYMBOLS").is_ok(),
            show_stamps: std::env::var("KURISU_STAMPS").is_ok(),
            stamp_text: "已审".to_string(),
            pending_stamp: None,
            pending_symbol: None,
            symbol_category: None,
            theme_dark: false,
            title_sent: false,
            frame_ready: false,
            scale_ratio: 100.0,
            scale_mode: ScaleMode::Pick,
            opened_at: None,
            pick_color: None,
            app_icon_tex: HashMap::new(),
            open_requested: false,
            show_shortcuts: false,
            shortcuts_filter: String::new(),
            doc_gen: 0,
            dims_rev: 0,
            page_tops_cache: std::cell::RefCell::new(None),
            tabs: Vec::new(),
            active_tab: 0,
            annot_clip: Vec::new(),
            password: None,
            working: None,
            pending_close: None,
            close_confirm: false,
            close_allowed: false,
            pwd_dialog: None,
            page_dialog: None,
            blank_pdf_dialog: None,
            theme_applied: None,
            ui_scale: 1.0,
            ppp: 1.0,
            show_annot_list: false,
            show_forms: std::env::var("KURISU_FORMS").is_ok(),
            forms: Vec::new(),
            forms_loaded: false,
            forms_dirty: false,
            form_selected: None,
            show_help: false,
            doc_path: None,
            view_pdf_path: None,
            save_path: None,
            save_dirty: None,
            autosave_retry_at: None,
            autosave_failures: 0,
            autosave_error: None,
            pointer_pos: None,
            pointer_down: false,
            pick_list: None,
            pick_press: None,
            pick_hover: None,
            cursors: HandCursors::load(),
            status_time: None,
            props_slot: 0,
            textsel: textsel::TextSel::default(),
            chars_cache: HashMap::new(),
            watermark_enabled: overlay_prefs.watermark_enabled,
            watermark_text: overlay_prefs.watermark_text,
            fixed_label_text: overlay_prefs.fixed_label_text,
            page_number_enabled: overlay_prefs.page_number_enabled,
            pending_open: None,
            pending_open_mem: None,
            pending_open_queue: std::collections::VecDeque::new(),
            pending_view_reload: None,
            pending_replace_base: None,
            close_save_rx: None,
            close_save_slot: None,
            render_spawn_warned: false,
            export_rx: None,
            inbox_poll_at: None,
            compare: None,
            shortcuts: shortcuts::ShortcutMap::load(shortcuts_path().as_deref()),
            show_keymap: false,
            key_capture: None,
            bench: std::env::var("KURISU_BENCH")
                .map(|v| v == "1")
                .unwrap_or(false)
                .then(|| BenchState {
                    started: false,
                    frames: 0,
                    sum_ms: 0.0,
                    max_ms: 0.0,
                }),
        }
    }

    /// 取走第二个实例交来的文件并打开（最多 250ms 查一次目录）。
    pub(crate) fn poll_inbox(&mut self, ctx: &egui::Context) {
        let now = std::time::Instant::now();
        if let Some(t) = self.inbox_poll_at {
            if now.duration_since(t).as_millis() < 250 {
                return;
            }
        }
        self.inbox_poll_at = Some(now);
        for path in kurisupdf::instance::take_inbox() {
            if path.exists() {
                self.open_in_tab(&path, ctx);
            }
        }
    }

    /// 性能自测：塞入若干点线标注，并估算旧参数下每帧要画的虚线小段数量。
    pub(crate) fn bench_seed(&mut self) {
        if std::env::var("KURISU_CLOUD_DEMO")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            let mut st = self.annot.default_style.clone();
            st.stroke = [220, 40, 40];
            st.width = 1.5;
            st.line_style = LineStyle::Cloud;
            self.annot.add(
                0,
                Shape::Rect {
                    a: Pt::new(340.0, 640.0),
                    b: Pt::new(560.0, 740.0),
                },
                st.clone(),
            );
            self.annot.add(
                0,
                Shape::Polygon {
                    points: vec![
                        Pt::new(600.0, 620.0),
                        Pt::new(730.0, 640.0),
                        Pt::new(700.0, 740.0),
                    ],
                    bulges: vec![0.0; 3],
                },
                st,
            );
        }
        if std::env::var("KURISU_SHOW_SHORTCUTS")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.show_shortcuts = true;
        }
        if std::env::var("KURISU_SCALE_PICK")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.apply_scale_ratio(100.0);
            self.show_settings = true;
        }
        if std::env::var("KURISU_CLOSE_CONFIRM")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.close_confirm = true;
        }
        if let Ok(f) = std::env::var("KURISU_SHORTCUTS_FILTER") {
            self.show_shortcuts = true;
            self.shortcuts_filter = f;
        }
        if std::env::var("KURISU_STD_DEMO")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            let mut st = self.annot.default_style.clone();
            st.width = 0.8;
            st.stroke = [0, 0, 0];
            let d1 = self.annot.add(
                0,
                Shape::Dimension {
                    a: Pt::new(380.0, 560.0),
                    b: Pt::new(690.0, 560.0),
                    gap: 46.0,
                },
                st.clone(),
            );
            self.annot.add(
                0,
                Shape::Dimension {
                    a: Pt::new(720.0, 470.0),
                    b: Pt::new(720.0, 700.0),
                    gap: 46.0,
                },
                st,
            );
            let mut ast = self.annot.default_style.clone();
            ast.stroke = [0, 90, 200];
            self.annot.add(
                0,
                Shape::MeasureArea {
                    points: vec![
                        Pt::new(430.0, 620.0),
                        Pt::new(600.0, 620.0),
                        Pt::new(560.0, 720.0),
                        Pt::new(430.0, 700.0),
                    ],
                    bulges: vec![0.0; 4],
                },
                ast,
            );
            self.annot.selected = Some(d1);
        }

        if let Ok(t) = std::env::var("KURISU_BENCH_TOOL") {
            self.annot.tool = match t.as_str() {
                "hand" => Tool::Hand,
                "text" => Tool::TextSelect,
                _ => Tool::Select,
            };
        }
        if std::env::var("KURISU_NO_SEED").map(|v| v == "1").unwrap_or(false) {
            return;
        }
        if let Ok(r) = std::env::var("KURISU_BENCH_ROTATE") {
            self.rotation = r.parse::<u16>().unwrap_or(0) % 360;
        }
        if std::env::var("KURISU_BENCH_DARK")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.theme_dark = true;
        }
        if std::env::var("KURISU_BENCH_LIGHT")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.theme_dark = false;
        }
        if std::env::var("KURISU_SHOW_SETTINGS")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.show_settings = true;
        }
        match std::env::var("KURISU_BENCH_DIALOG").as_deref() {
            Ok("extract") => {
                self.page_dialog = Some(PageDialog {
                    mode: PageDialogMode::Extract,
                    range: "1-2".into(),
                    per_file: 1,
                    error: None,
                });
            }
            Ok("split") => {
                self.page_dialog = Some(PageDialog {
                    mode: PageDialogMode::Split,
                    range: String::new(),
                    per_file: 2,
                    error: None,
                });
            }
            Ok("pwd") => {
                self.pwd_dialog = Some(PwdDialog {
                    mode: PwdMode::Unlock,
                    path: std::path::PathBuf::from(r"C:\图纸\加密图纸.pdf"),
                    text: String::new(),
                    message: "这个 PDF 有密码".to_string(),
                    batch: None,
                });
            }
            _ => {}
        }
        if std::env::var("KURISU_BENCH_LIST")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.show_annot_list = true;
        }
        let n: usize = std::env::var("KURISU_BENCH_N")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20);
        let mut style = Style::default();
        style.line_style = LineStyle::Dotted;
        style.width = 1.0;
        style.screen_fixed = false;
        style.fill = None;

        // 间隔按屏幕像素夹紧，否则线宽 0.5、缩放 0.2 时会缩到 0.4px 以下。
        let old_w = 0.5f32;
        let old_period = (0.8 * old_w.max(1.0) + 2.0 * old_w.max(1.0) * 0.2).max(1e-3);
        let mut legacy_segments = 0usize;

        for i in 0..n {
            let cx = 150.0 + (i % 4) as f32 * 120.0;
            let cy = 150.0 + (i / 4) as f32 * 120.0;
            let mut pts: Vec<Pt> = Vec::new();
            let mut perimeter = 0.0f32;
            for k in 0..40 {
                let a = k as f32 / 40.0 * std::f32::consts::TAU;
                let p = Pt::new(cx + 70.0 * a.cos(), cy + 55.0 * a.sin());
                if let Some(last) = pts.last() {
                    perimeter += last.dist(&p);
                }
                pts.push(p);
            }
            perimeter += pts.last().unwrap().dist(&pts[0]);
            legacy_segments += (perimeter / old_period) as usize;
            self.annot.add(0, Shape::polygon(pts), style.clone());
        }
        let mut cloud_style = style.clone();
        cloud_style.line_style = LineStyle::Solid;
        cloud_style.width = 1.5;
        cloud_style.label_anchor = AnchorStyle::Arrow;
        cloud_style.label_pin = PinPos::Bottom;
        cloud_style.line_style = LineStyle::Cloud;
        self.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(380.0, 600.0),
                b: Pt::new(500.0, 700.0),
            },
            cloud_style.clone(),
        );
        let label_id = self.annot.add(
            0,
            Shape::Label {
                pos: Pt::new(310.0, 660.0),
                anchor: Pt::new(470.0, 560.0),
                text: "标签引线".to_string(),
                elbow: None,
            },
            cloud_style.clone(),
        );
        let mut text_style = cloud_style.clone();
        text_style.text_bold = true;
        text_style.text_italic = true;
        text_style.font_size = 16.0;
        self.annot.add(
            0,
            Shape::Text {
                pos: Pt::new(320.0, 736.0),
                text: "文字内容".to_string(),
            },
            text_style,
        );
        let mut mul_style = cloud_style.clone();
        mul_style.fill = Some([220, 80, 40]);
        mul_style.fill_alpha = 160;
        mul_style.fill_blend = BlendMode::Multiply;
        let rect_id = self.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(330.0, 560.0),
                b: Pt::new(470.0, 620.0),
            },
            mul_style.clone(),
        );
        if std::env::var("KURISU_BENCH_EDIT").map(|v| v == "1").unwrap_or(false) {
            if let Some(text) = self.annot.get(label_id).and_then(|a| a.shape.text().cloned()) {
                self.text_editor = Some(TextEditor::new(label_id, text));
            }
        }
        let mut norm_style = cloud_style.clone();
        norm_style.fill = Some([40, 120, 220]);
        norm_style.fill_alpha = 80;
        norm_style.fill_blend = BlendMode::Normal;
        self.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(330.0, 660.0),
                b: Pt::new(470.0, 720.0),
            },
            norm_style,
        );

        let mut measure_style = cloud_style.clone();
        measure_style.line_style = LineStyle::Solid;
        measure_style.decimals = 1;
        self.annot.scale.mm_per_pt = 0.5;
        self.annot.scale.desc = "示例：1pt = 0.5mm".to_string();
        self.annot.touch();
        self.annot.add(
            0,
            Shape::MeasureLen {
                points: vec![
                    Pt::new(300.0, 700.0),
                    Pt::new(420.0, 700.0),
                    Pt::new(420.0, 660.0),
                ],
            },
            measure_style.clone(),
        );
        self.annot.add(
            0,
            Shape::MeasureArea {
                points: vec![
                    Pt::new(300.0, 620.0),
                    Pt::new(400.0, 620.0),
                    Pt::new(400.0, 560.0),
                    Pt::new(300.0, 560.0),
                ],
                bulges: vec![0.0; 4],
            },
            measure_style.clone(),
        );
        self.annot.add(
            0,
            Shape::Dimension {
                a: Pt::new(300.0, 520.0),
                b: Pt::new(430.0, 520.0),
                gap: 26.0,
            },
            measure_style,
        );

        match std::env::var("KURISU_ROT_DEMO").as_deref() {
            Ok("1") => {
                if let Some(a) = self.annot.get_mut(rect_id) {
                    a.rot = 30.0f32.to_radians();
                }
                self.annot.selected = Some(rect_id);
            }
            Ok("label") => {
                if let Some(a) = self
                    .annot
                    .items
                    .iter()
                    .find(|a| matches!(a.shape, Shape::Label { .. }))
                {
                    self.annot.selected = Some(a.id);
                }
            }
            _ => {}
        }
        if std::env::var("KURISU_BENCH_SELECT").map(|v| v == "1").unwrap_or(false) {
            self.annot.selected = Some(rect_id);
            self.annot.style = mul_style;
            let chars = self.page_chars(0);
            if chars.len() > 300 {
                self.textsel.page = 0;
                self.textsel.anchor = Some(200);
                self.textsel.focus = Some(280);
                self.toast("已复制 81 个字");
            }
        }

        eprintln!(
            "BENCH: 默认样式 stroke={:?} width={} line={:?}",
            self.annot.default_style.stroke,
            self.annot.default_style.width,
            self.annot.default_style.line_style
        );
        eprintln!(
            "BENCH: 注入 {n} 个点线标注 + 云线/标签/文字/正片叠底矩形；旧参数每帧约 {legacy_segments} 个虚线小段，新参数上限 {}",
            n * 600
        );
}
}
