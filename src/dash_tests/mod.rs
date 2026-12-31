//! 交互/渲染回归测试集。

    use kurisupdf::geometry;
    use super::*;
    use kurisupdf::annotations::LineStyle;
    use eframe::egui;

    fn tiny_dash_long_line() -> Vec<egui::Pos2> {
        vec![egui::pos2(0.0, 0.0), egui::pos2(4000.0, 0.0)]
    }

    #[test]
    fn gray_in_place_desaturates_and_keeps_alpha() {
        let px = vec![
            egui::Color32::from_rgba_unmultiplied(200, 30, 30, 255),
            egui::Color32::from_rgba_unmultiplied(30, 200, 30, 255),
            egui::Color32::WHITE,
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 128),
        ];
        let mut img = egui::ColorImage::new([4, 1], px);
        gray_in_place(&mut img);
        let out: Vec<_> = img.pixels().to_vec();
        // 灰度化：R=G=B，alpha 不变
        for p in &out {
            assert_eq!(p.r(), p.g());
            assert_eq!(p.g(), p.b());
        }
        assert_eq!(out[0].a(), 255);
        assert_eq!(out[3].a(), 128);
        // 亮度 = (r*299 + g*587 + b*114)/1000 * 245/255；红≈76 暗于绿≈124，权重没接反
        assert!(out[0].r() < 90, "红色应该更暗，实际 {}", out[0].r());
        assert!(out[1].r() > 110, "绿色应该更亮，实际 {}", out[1].r());
        assert!(out[1].r() > out[0].r() + 20);
        // 白色仍接近白
        assert!(out[2].r() > 240);
    }

    #[test]
    fn dash_segments_bounded_for_tiny_intervals() {
        // 最小参数：线宽 0.5、缩放 0.2（老代码间隔约 0.4px）
        let segs = dash_segments(&tiny_dash_long_line(), (0.8 * 1.0, 2.0 * 1.0 * 0.2), 600);
        assert!(segs.len() <= 600, "段数必须受预算约束，实际 {}", segs.len());
        assert!(segs.len() > 20, "点线仍应可见，实际 {}", segs.len());
    }

    /// 复刻旧实现的 f32 无预算步进，返回 (迭代次数, 到达位置)。
    fn legacy_steps(seg: f32, on: f32, off: f32, cap: usize, scale_off: f32) -> (usize, f32) {
        let on = on * 1.0f32;
        let off = off * 1.0f32 * scale_off;
        let period = (on + off).max(0.5);
        let mut acc = 0.0f32;
        let mut t = 0.0f32;
        let mut it = 0usize;
        while t < seg && it < cap {
            it += 1;
            let phase = acc % period;
            if phase < on {
                let draw = (on - phase).min(seg - t);
                t += draw;
                acc += draw;
            } else {
                let skip = (period - phase).min(seg - t);
                t += skip;
                acc += skip;
            }
        }
        (it, t)
    }

    /// 回归：旧实现 f32 步进小于最小间隔时原地踏步死循环。
    #[test]
    fn legacy_dash_algorithm_stalls_regression() {
        let cap = 2_000_000;
        let (it, t) = legacy_steps(1000.0, 0.8, 2.0, cap, 0.2);
        assert!(it >= cap, "旧实现应在 {t} 处卡死，实际迭代 {it} 次就结束了？");
        assert!(t < 10.0, "旧实现卡在很近的位置：{t}");
    }

    /// 新实现对超长单段须在有限时间内结束，且段数受预算约束。
    #[test]
    fn dash_segments_terminates_on_huge_segment() {
        let line = vec![egui::pos2(0.0, 0.0), egui::pos2(1_000_000.0, 0.0)];
        let t0 = std::time::Instant::now();
        let segs = dash_segments(&line, (0.8, 2.0), 600);
        let dt = t0.elapsed();
        assert_eq!(segs.len(), 600, "应画满预算后停止");
        assert!(dt.as_millis() < 200, "百万像素单段耗时 {:?}", dt);
        // 每段必须有正长度
        for s in &segs {
            assert!(s[0].distance(s[1]) > 1e-4);
        }
    }

    #[test]
    fn dash_segments_never_zero_length() {
        for dash in [(0.0, 0.0), (0.01, 0.01), (0.8, 2.0)] {
            let segs = dash_segments(&tiny_dash_long_line(), dash, 600);
            for s in &segs {
                assert!(s[0].distance(s[1]) > 1e-4, "不能出现零长段，dash={dash:?}");
            }
        }
    }

    #[test]
    fn dash_segments_terminates_quickly() {
        // 极端参数也须毫秒级返回，防止再次假死
        let start = std::time::Instant::now();
        for _ in 0..50 {
            let _ = dash_segments(&tiny_dash_long_line(), (0.01, 0.01), 600);
        }
        assert!(
            start.elapsed().as_millis() < 500,
            "50 次极端虚线切分耗时 {:?}，过慢",
            start.elapsed()
        );
    }

    /// 统计一帧 egui 的图元数量，确保不会爆炸。
    #[test]
    fn dotted_line_frame_shape_count_bounded() {
        let ctx = egui::Context::default();
        let dots = tiny_dash_long_line();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_dashed(ui.painter(), dots.clone(), 0.5, egui::Color32::RED, (0.8, 0.4));
        });
        let shapes = output.shapes.len();
        // 无渲染后端时须清纹理增量，否则 Drop 会 debug_assert
        output.textures_delta.clear();
        assert!(shapes < 800, "一帧图元数量过多：{shapes}");
        assert!(shapes > 10, "点线仍然应该画出来：{shapes}");
    }

    #[test]
    fn dash_param_is_safe_across_widths_and_zooms() {
        for ls in LineStyle::ALL {
            for w in [0.5f32, 1.0, 2.0, 8.0, 24.0, 100.0] {
                if let Some((on, off)) = dash_param(ls, w) {
                    assert!(
                        (2.0..=24.0).contains(&on) && (2.0..=24.0).contains(&off),
                        "{ls:?} w={w} 参数越界: on={on} off={off}"
                    );
                    assert!(on + off >= 4.0, "周期过小会炸图元: {on}+{off}");
                }
            }
        }
        assert!(dash_param(LineStyle::Solid, 1.0).is_none());
    }

    /// 整页闭合点线多边形（多段、含长边）单帧图元数量须有界。
    #[test]
    fn dotted_polygon_frame_shape_count_bounded() {
        let mut pts = Vec::new();
        for i in 0..40 {
            let a = i as f32 / 40.0 * std::f32::consts::TAU;
            pts.push(egui::pos2(1000.0 + 900.0 * a.cos(), 700.0 + 600.0 * a.sin()));
        }
        pts.push(pts[0]);
        let dash = dash_param(LineStyle::Dotted, 0.5).unwrap();
        assert!(dash.0 + dash.1 >= 4.0);

        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_dashed(ui.painter(), pts.clone(), 0.5, egui::Color32::RED, dash);
        });
        let shapes = output.shapes.len();
        output.textures_delta.clear();
        assert!(shapes < 900, "整页点线图元爆炸：{shapes}");
    }

    /// 回归：指针在浮动窗上须判为「在 egui 上」，否则点属性面板会取消选中、丢失属性改动。
    #[test]
    fn pointer_over_window_is_detected() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));

        let mk = |pos: egui::Pos2| {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(screen);
            raw.events.push(egui::Event::PointerMoved(pos));
            raw
        };

        let mut out = ctx.run_ui(mk(egui::pos2(120.0, 120.0)), |ui| {
            egui::Window::new("w")
                .fixed_pos(egui::pos2(100.0, 100.0))
                .fixed_size(egui::vec2(300.0, 200.0))
                .show(ui.ctx(), |ui| {
                    ui.label("x");
                });
        });
        out.textures_delta.clear();

        let mut over_window = false;
        let mut out = ctx.run_ui(mk(egui::pos2(120.0, 120.0)), |ui| {
            egui::Window::new("w")
                .fixed_pos(egui::pos2(100.0, 100.0))
                .fixed_size(egui::vec2(300.0, 200.0))
                .show(ui.ctx(), |ui| {
                    ui.label("x");
                });
            over_window = ui.ctx().is_pointer_over_egui();
        });
        out.textures_delta.clear();
        assert!(over_window, "指针在浮动窗上应判定为 over egui");

        let mut out = ctx.run_ui(mk(egui::pos2(700.0, 550.0)), |ui| {
            egui::Window::new("w")
                .fixed_pos(egui::pos2(100.0, 100.0))
                .fixed_size(egui::vec2(300.0, 200.0))
                .show(ui.ctx(), |ui| {
                    ui.label("x");
                });
            let _ = ui.ctx().is_pointer_over_egui();
        });
        out.textures_delta.clear();
        let mut over_canvas = false;
        let mut out = ctx.run_ui(mk(egui::pos2(700.0, 550.0)), |ui| {
            egui::Window::new("w")
                .fixed_pos(egui::pos2(100.0, 100.0))
                .fixed_size(egui::vec2(300.0, 200.0))
                .show(ui.ctx(), |ui| {
                    ui.label("x");
                });
            over_canvas = ui.ctx().is_pointer_over_egui();
        });
        out.textures_delta.clear();
        assert!(!over_canvas, "指针在画布空白处不应判定为 over egui");
    }

    /// 构造不依赖 pdfium/窗口的 PdfApp 以测试交互逻辑。
    fn test_app() -> PdfApp {
        PdfApp {
            pdfium: None,
            doc: None,
            doc_bytes: None,
            rotation: 0,
            views: vec![crate::view_state::ViewState::new()],
            active_view: 0,
            draw_view: 0,
            show_settings: false,
            show_search_results: false,
            zoom_presets: kurisupdf::prefs::DEFAULT_ZOOM_PRESETS.to_vec(),
            zoom_presets_text: String::new(),
            symbol_defaults: std::collections::HashMap::new(),
            show_symbols: false,
            show_stamps: false,
            stamp_text: String::new(),
            pending_stamp: None,
            pending_symbol: None,
            symbol_category: None,
            page_index: 0,
            page_count: 1,
            page_dims: vec![(612.0, 792.0)],
            dims_known: vec![true],
            pdf_annots_scanned: std::collections::HashSet::new(),
            pdf_annot_colors: None,
            open_dialog_rx: None,
            scale: 1.0,
            offset: egui::Vec2::ZERO,
            scroll_y: 0.0,
            renderer: render::Renderer::new(),
            region_renderer: render::RegionRenderer::new(),
            symbols: kurisupdf::symbols::SymbolLibrary::builtin(),
            page_textures: HashMap::new(),
            streaming_page: HashMap::new(),
            region_tex: HashMap::new(),
            region_cache: kurisupdf::regioncache::RegionCache::new(
                // 与整页纹理缓存同量级：低内存 16MP，大内存 40MP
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
            show_sidebar: false,
            continuous_mode: false,
            search: search::SearchState::new(),
            search_service: search::SearchService::new(),
            annot: AnnotStore::new(),
            drag: None,
            bench: None,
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
            theme_dark: true,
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
            show_forms: false,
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
            text_editor: None,
            snap_frames: 0,
            textsel: textsel::TextSel::default(),
            chars_cache: HashMap::new(),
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
            shortcuts: shortcuts::ShortcutMap::new(),
            show_keymap: false,
            key_capture: None,
            status: String::new(),
            watermark_enabled: false,
            watermark_text: String::new(),
            fixed_label_text: String::new(),
            page_number_enabled: false,
        }
    }

    /// 视口裁剪（R4-12）：视口内的标注一律画，视口外的跳过；
    /// 选中的标注永远画（手柄不能消失）。
    #[test]
    fn viewport_culling_keeps_visible_and_selected() {
        let mut app = test_app();
        app.scale = 1.0;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        // 页面 612x792pt，缩放 1.0 → 屏幕上页面从 (0,0) 开始
        let inside = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(200.0, 200.0),
            },
            Style::default(),
        );
        // 页面底部的一个矩形：PDF y 向上，屏幕 y = 792 - pt.y，落在 600px 视口下方
        let outside = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 20.0),
                b: Pt::new(200.0, 80.0),
            },
            Style::default(),
        );
        let in_a = app.annot.get(inside).unwrap().clone();
        let out_a = app.annot.get(outside).unwrap().clone();
        assert!(
            app.annotation_visible(&in_a, avail),
            "视口内的标注必须画"
        );
        assert!(
            !app.annotation_visible(&out_a, avail),
            "视口外的标注应被裁掉"
        );
        // 选中后不能裁（手柄不能消失）
        app.annot.selected = Some(outside);
        assert!(
            app.annotation_visible(&out_a, avail),
            "选中的标注不能被裁"
        );
    }

    /// 长度标注：毫米取整不带单位，米一位小数带 m。
    #[test]
    fn length_labels_follow_drafting_units() {
        let mut app = test_app();
        app.annot.scale.mm_per_pt = 1.0; // 1pt = 1mm
        app.annot.measure_unit = kurisupdf::annotations::MeasureUnit::Meter;
        let mut st = Style::default();
        // 12480pt = 12.48m
        assert_eq!(app.length_number(12480.0, &st), "12480");
        st.len_meters = true;
        assert_eq!(app.length_number(12480.0, &st), "12.5m");
    }

    /// 大框盖小框：单击弹出候选列表（否则小的选中不了），Alt+点击轮换。
    #[test]
    fn overlapping_annotations_offer_a_pick_list() {
        let mut app = test_app();
        app.annot.tool = Tool::Select;
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let st = Style::default();
        let big = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(120.0, 120.0),
                b: Pt::new(420.0, 360.0),
            },
            st.clone(),
        );
        let small = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(180.0, 180.0),
                b: Pt::new(280.0, 260.0),
            },
            st,
        );
        let at = app
            .pdf_to_screen(0, Pt::new(240.0, 240.0), avail)
            .expect("叠放处应在页内");

        assert!(app.handle_annotation_input(avail, Some(at), true, false, true, false));
        assert_eq!(app.annot.selected, Some(small), "默认选最上层");
        let pressed = app.pick_press.as_ref().expect("叠放时按下要记账");
        assert_eq!(pressed.ids, vec![small, big], "候选从最上层往下排");
        app.handle_annotation_input(avail, Some(at), false, false, false, true);
        let list = app.pick_list.as_ref().expect("单击后应弹候选列表");
        assert_eq!(list.ids, vec![small, big]);

        // 拖动即移动，不算“点选”，不弹列表
        app.pick_list = None;
        assert!(app.handle_annotation_input(avail, Some(at), true, false, true, false));
        let moved = at + egui::vec2(30.0, 0.0);
        app.handle_annotation_input(avail, Some(moved), false, false, true, false);
        app.handle_annotation_input(avail, Some(moved), false, false, false, true);
        assert!(app.pick_list.is_none(), "拖动不该弹候选列表");

        app.annot.clear_selection();
        app.annot.select_only(small);
        app.last_modifiers = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        assert!(app.handle_annotation_input(avail, Some(at), true, false, true, false));
        assert_eq!(app.annot.selected, Some(big), "Alt+点击 换到下面那个");
        assert!(app.pick_press.is_none(), "轮换时不用再弹列表");
        app.last_modifiers = egui::Modifiers::default();
    }

    /// 双击结束折线时去掉末尾重合点。
    #[test]
    fn double_click_does_not_leave_an_extra_vertex() {
        let mut app = test_app();
        app.annot.tool = Tool::Polyline;
        app.scale = 1.0;
        let a = Pt::new(100.0, 100.0);
        let b = Pt::new(200.0, 100.0);
        app.annot.draft = Some(kurisupdf::annotations::Draft {
            page: 0,
            shape: Shape::polyline(vec![a, b, b]),
            style: Style::default(),
        });
        app.finish_multi_point();
        let poly = app.annot.items.last().expect("应生成一条折线");
        match &poly.shape {
            Shape::Polyline { points, bulges, .. } => {
                assert_eq!(points.len(), 2, "末尾重合点应被去掉: {points:?}");
                assert!(bulges.len() <= points.len());
            }
            other => panic!("不是折线：{other:?}"),
        }
    }

    /// 矩形/椭圆/线段/箭头两点点击：草稿跟随鼠标，第二次单击定终点。
    #[test]
    fn two_click_shapes_start_then_confirm_on_second_click() {
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let p0 = egui::pos2(220.0, 220.0);
        let p1 = egui::pos2(380.0, 320.0);
        for tool in [Tool::Rect, Tool::Ellipse, Tool::Line, Tool::Arrow] {
            let mut app = test_app();
            app.annot.tool = tool;
            assert!(app.handle_annotation_input(avail, Some(p0), true, false, true, false));
            assert!(app.annot.draft.is_some(), "{tool:?} 按下后应有草稿");
            app.handle_annotation_input(avail, Some(p0), false, false, false, true);
            assert!(app.annot.draft.is_some(), "{tool:?} 单击松开后应保留草稿等第二下");
            assert!(app.annot.items.is_empty(), "{tool:?} 第一下不应直接成图");
            app.handle_annotation_input(avail, Some(p1), false, false, false, false);
            let span = match &app.annot.draft.as_ref().unwrap().shape {
                Shape::Rect { a, b }
                | Shape::Ellipse { a, b }
                | Shape::Line { a, b, .. }
                | Shape::Arrow { a, b, .. } => a.dist(b),
                other => panic!("草稿形状不对：{other:?}"),
            };
            assert!(span > 50.0, "{tool:?} 移动后草稿应跟随指针，span={span}");
            // 同一点第二下不算确定，草稿保留
            app.handle_annotation_input(avail, Some(p0), true, false, true, false);
            app.handle_annotation_input(avail, Some(p0), false, false, false, true);
            assert!(app.annot.draft.is_some(), "{tool:?} 同一点第二下应忽略");
            // 真正第二次单击：生成标注并切回选择工具
            assert!(app.handle_annotation_input(avail, Some(p1), true, false, true, false));
            app.handle_annotation_input(avail, Some(p1), false, false, false, true);
            assert_eq!(app.annot.items.len(), 1, "{tool:?} 第二次点击应生成一个标注");
            assert!(app.annot.draft.is_none(), "{tool:?} 完成后草稿应清掉");
            assert_eq!(app.annot.tool, Tool::Select, "{tool:?} 完成后应切回选择");
            let ok = matches!(
                (&app.annot.items[0].shape, tool),
                (Shape::Rect { .. }, Tool::Rect)
                    | (Shape::Ellipse { .. }, Tool::Ellipse)
                    | (Shape::Line { .. }, Tool::Line)
                    | (Shape::Arrow { .. }, Tool::Arrow)
            );
            assert!(ok, "{tool:?} 生成的形状类型应匹配：{:?}", app.annot.items[0].shape);
            assert_eq!(app.annot.selected, Some(app.annot.items[0].id));
        }
    }

    /// 回归：矩形工具按下→拖动→松开须生成标注（旧版指针门控吞掉标注操作）。
    #[test]
    fn drawing_a_rect_creates_annotation() {
        let mut app = test_app();
        app.annot.tool = Tool::Rect;
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));

        let p0 = egui::pos2(220.0, 220.0);
        let p1 = egui::pos2(380.0, 320.0);
        assert!(app.handle_annotation_input(avail, Some(p0), true, false, true, false));
        assert!(app.annot.draft.is_some(), "按下后应有草稿");
        app.handle_annotation_input(avail, Some(p1), false, false, true, false);
        app.handle_annotation_input(avail, Some(p1), false, false, false, true);

        assert_eq!(app.annot.items.len(), 1, "松开后应生成一个标注");
        assert!(matches!(app.annot.items[0].shape, Shape::Rect { .. }));
        assert_eq!(app.annot.selected, Some(app.annot.items[0].id));
    }

    /// 流式横条按 y 攒入暂存区，收齐后覆盖整页。
    #[test]
    fn streaming_strips_assemble_into_staging_page() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(595.0, 842.0)];
        app.dims_known = vec![true];
        app.page_count = 1;
        app.page_index = 0;
        app.scale = 1.0;
        let w = app.page_width_px(0);
        let total_h = (w as f32 * 842.0 / 595.0).round() as i32;
        app.requested.insert((0, 0), w);
        let mut y = 0;
        while y < total_h {
            let h = (total_h - y).min(80);
            let strip = egui::ColorImage::filled([w as usize, h as usize], egui::Color32::WHITE);
            app.apply_page_strip(&ctx, 0, 0, w, y, total_h, strip);
            y += h;
        }
        let st = app.streaming_page.get(&(0, 0)).expect("应攒出暂存页");
        assert!(st.strips.len() > 1, "长页应被分成多条");
        assert!(strips_cover(&st.strips, total_h), "横条应盖满整页");
        assert!(
            st.color.as_ref().is_some_and(|c| c.width() == w as usize && c.height() == total_h as usize),
            "当前页应攒出整页 CPU 像素（吸附/吸管用）"
        );
        // 有缺口须判覆盖失败
        let mut broken = st.strips.clone();
        broken.remove(1);
        assert!(!strips_cover(&broken, total_h), "缺一条不能算收齐");
    }

    /// 图章面板选章后点画布落下 /Stamp 并保持待盖章（连续放）。
    #[test]
    fn stamp_pending_places_stamp_annotation() {
        let mut app = test_app();
        app.scale = 1.0;
        app.snap_enabled = false;
        app.pending_stamp = Some("已审".to_owned());
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let sp = app.pdf_to_screen(0, Pt::new(300.0, 400.0), avail).unwrap();
        assert!(app.handle_annotation_input(avail, Some(sp), true, false, true, false));
        app.handle_annotation_input(avail, Some(sp), false, false, false, true);
        let a = app.annot.items.last().expect("应生成图章");
        match &a.shape {
            Shape::Stamp { a, b, text } => {
                assert_eq!(text, "已审");
                let cx = (a.x + b.x) * 0.5;
                let cy = (a.y + b.y) * 0.5;
                assert!((cx - 300.0).abs() < 1.0 && (cy - 400.0).abs() < 1.0, "落点应在光标处");
            }
            other => panic!("不是图章：{other:?}"),
        }
        assert!(app.pending_stamp.is_some(), "保持待盖章，方便连续盖");
    }

    /// 角度/半径/坐标三个点选式测量工具。
    #[test]
    fn angle_radius_coord_tools_create_annotations() {
        let mut app = test_app();
        app.scale = 1.0;
        app.snap_enabled = false;
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let click = |app: &mut PdfApp, pt: Pt| {
            let sp = app.pdf_to_screen(0, pt, avail).expect("页内点");
            app.handle_annotation_input(avail, Some(sp), true, false, true, false);
            app.handle_annotation_input(avail, Some(sp), false, false, false, true);
        };

        app.annot.tool = Tool::MeasureAngle;
        click(&mut app, Pt::new(300.0, 300.0)); // 顶点
        click(&mut app, Pt::new(400.0, 300.0));
        click(&mut app, Pt::new(300.0, 400.0));
        let angle = app.annot.items.last().expect("角度标注应生成").shape.clone();
        match angle {
            Shape::Angle { a, b, c } => {
                let deg = kurisupdf::annotations::angle_between(a, b, c).to_degrees();
                assert!((deg - 90.0).abs() < 1.0, "角度应约 90°，实际 {deg}");
            }
            other => panic!("不是角度：{other:?}"),
        }
        assert_eq!(app.annot.tool, Tool::Select, "选完自动切回选择");

        app.annot.tool = Tool::MeasureRadius;
        click(&mut app, Pt::new(350.0, 400.0));
        click(&mut app, Pt::new(300.0, 450.0));
        click(&mut app, Pt::new(250.0, 400.0));
        match &app.annot.items.last().expect("半径标注应生成").shape {
            Shape::Radius { center, on } => {
                assert!(center.dist(&Pt::new(300.0, 400.0)) < 1.0, "圆心不对：{center:?}");
                assert!((center.dist(on) - 50.0).abs() < 1.0, "半径不对");
            }
            other => panic!("不是半径：{other:?}"),
        }

        app.annot.tool = Tool::MeasureCoord;
        click(&mut app, Pt::new(123.0, 456.0));
        assert!(matches!(
            app.annot.items.last().map(|a| &a.shape),
            Some(Shape::Coord { .. })
        ));
        assert_eq!(app.annot.tool, Tool::Select);
    }

    /// 自定义快捷键映射生效：ModeHand 改键后旧键失效、新键生效。
    #[test]
    fn customized_shortcut_overrides_mode_key() {
        use egui::{Key, Modifiers};
        let mut app = test_app();
        let combo = crate::shortcuts::parse_combo("Ctrl+J").unwrap();
        app.shortcuts
            .set(crate::shortcuts::Action::ModeHand, vec![combo]);
        let press = |key: Key, mods: Modifiers, app: &mut PdfApp| {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            ));
            if mods != Modifiers::NONE {
                input.events.push(egui::Event::ModifiersChanged(mods));
            }
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            });
            let mut out = ctx.run_ui(input, |ui| app.apply_mode_keys(ui.ctx()));
            out.textures_delta.clear();
        };
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        app.annot.tool = Tool::Rect;
        press(Key::H, Modifiers::NONE, &mut app);
        assert_eq!(app.annot.tool, Tool::Rect, "旧键 H 已被移走");
        press(Key::J, ctrl, &mut app);
        assert_eq!(app.annot.tool, Tool::Hand, "新键 Ctrl+J 应切到手型");
    }

    /// 回归：吸附到已有顶点后按下不能被顶点手柄抢走（否则点落不下、旧顶点被拖走）。
    #[test]
    fn drawing_tool_click_wins_over_vertex_handle() {
        let mut app = test_app();
        app.snap_enabled = true;
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 700.0));
        // 已有折线端点 (400,300)，保持选中以触发手柄
        let id = app.annot.add(
            0,
            Shape::polyline(vec![Pt::new(400.0, 300.0), Pt::new(500.0, 300.0)]),
            Style::default(),
        );
        app.annot.select_only(id);
        app.annot.tool = Tool::Polyline;
        let avail = app.last_viewport;
        let before = app.annot.get(id).unwrap().shape.bounds();
        // PDF(400,300) → 屏幕(400, 792-300=492)，再往上偏一点
        app.handle_annotation_input(avail, Some(egui::pos2(403.0, 489.0)), true, false, true, false);
        let draft = app.annot.draft.as_ref().expect("应该开始折线草稿");
        match &draft.shape {
            Shape::Polyline { points, .. } => {
                assert!(
                    points[0].dist(&Pt::new(400.0, 300.0)) < 0.01,
                    "应按吸附点落第一点，实际 {:?}",
                    points[0]
                );
            }
            other => panic!("草稿不是折线：{other:?}"),
        }
        assert_eq!(
            app.annot.get(id).unwrap().shape.bounds(),
            before,
            "已有标注不该被拖动"
        );
    }

    /// 图库选符号后：按下起稿、松手落位；单击用默认尺寸，落位后自动退出放置模式便于编辑。
    #[test]
    fn placing_a_symbol_creates_symbol_annotation() {
        let mut app = test_app();
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let Some(def) = app.symbols.all().first().cloned() else {
            return; // 图库为空则跳过
        };
        app.pending_symbol = Some(def.id.clone());
        app.annot.tool = Tool::Select;

        // 按下开始起草
        assert!(app.handle_annotation_input(
            avail,
            Some(egui::pos2(400.0, 300.0)),
            true,
            false,
            true,
            false
        ));
        assert!(app.annot.draft.is_some(), "按下后应有符号草稿");
        // 松手落位（没拖动 → 默认 48pt）
        app.handle_annotation_input(
            avail,
            Some(egui::pos2(400.0, 300.0)),
            false,
            false,
            false,
            true,
        );
        assert_eq!(app.annot.items.len(), 1, "松手后应落下一个符号");
        match &app.annot.items[0].shape {
            Shape::Symbol { id, a, b } => {
                assert_eq!(id, &def.id);
                assert!((b.x - a.x - 48.0).abs() < 1.0, "单击默认 48pt 方框");
                assert!((b.y - a.y - 48.0).abs() < 1.0);
            }
            other => panic!("放出来的不是符号：{other:?}"),
        }
        assert!(app.pending_symbol.is_none(), "落位后应退出放置模式");
        assert_eq!(app.annot.tool, Tool::Select, "落位后回到选择工具");
        // 拖拽可自定义放置框大小
        app.pending_symbol = Some(def.id.clone());
        app.handle_annotation_input(
            avail,
            Some(egui::pos2(500.0, 320.0)),
            true,
            false,
            true,
            false,
        );
        app.handle_annotation_input(
            avail,
            Some(egui::pos2(620.0, 400.0)),
            false,
            false,
            true,
            false,
        );
        app.handle_annotation_input(
            avail,
            Some(egui::pos2(620.0, 400.0)),
            false,
            false,
            false,
            true,
        );
        assert_eq!(app.annot.items.len(), 2, "拖拽松手应落第二个符号");
        match &app.annot.items[1].shape {
            Shape::Symbol { a, b, .. } => {
                assert!((b.x - a.x).abs() > 48.0, "拖拽框应大于默认尺寸");
            }
            other => panic!("拖拽落位不是符号：{other:?}"),
        }
    }

    /// 分解图库符号：变成可逐个编辑的标注（折线/多边形/文字）。
    #[test]
    fn elevation_symbol_uses_gb_auto_size_and_default_text() {
        let mut app = test_app();
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        assert!(app.symbols.get("yq-elevation").is_some());
        app.pending_symbol = Some("yq-elevation".into());
        app.annot.tool = Tool::Select;
        app.handle_annotation_input(avail, Some(egui::pos2(400.0, 300.0)), true, false, true, false);
        app.handle_annotation_input(avail, Some(egui::pos2(400.0, 300.0)), false, false, false, true);
        assert_eq!(app.annot.items.len(), 1);
        let a = &app.annot.items[0];
        match &a.shape {
            Shape::Symbol { id, a, b } => {
                assert_eq!(id, "yq-elevation");
                // 612×792pt 约 A4：3.5mm 字高 → 总高 7.25mm ≈ 20.55pt，宽约为高的 1.93 倍
                let (w, h) = ((b.x - a.x).abs(), (b.y - a.y).abs());
                assert!((h - 20.55).abs() < 0.8, "高度 {h}");
                assert!((w - h * 14.0 / 7.25).abs() < 1.0, "宽度 {w}");
            }
            other => panic!("不是标高符号：{other:?}"),
        }
        assert!(a.symbol_texts.is_empty(), "默认文字来自符号定义 ±0.000");
        let def = app.symbols.get("yq-elevation").unwrap();
        assert_eq!(def.texts[0].text, "±0.000");
    }

    #[test]
    fn exploding_symbol_yields_editable_annotations() {
        let mut app = test_app();
        let def = app.symbols.all()[0].clone();
        let id = app.annot.add(
            0,
            Shape::Symbol {
                id: def.id.clone(),
                a: Pt::new(100.0, 100.0),
                b: Pt::new(200.0, 160.0),
            },
            kurisupdf::annotations::Style::default(),
        );
        app.annot.select_only(id);
        app.explode_selected_symbol();
        assert!(
            app.annot
                .items
                .iter()
                .all(|a| !matches!(a.shape, Shape::Symbol { .. })),
            "分解后不应残留符号标注"
        );
        assert!(app.annot.items.len() >= 2, "应拆出多条矢量路径");
    }

    /// 端到端回归：选中已有标注后改样式须落到标注上。
    #[test]
    fn style_edit_after_select_reaches_annotation() {
        let mut app = test_app();
        app.annot.tool = Tool::Rect;
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let p0 = egui::pos2(220.0, 220.0);
        let p1 = egui::pos2(380.0, 320.0);
        app.handle_annotation_input(avail, Some(p0), true, false, true, false);
        app.handle_annotation_input(avail, Some(p1), false, false, true, false);
        app.handle_annotation_input(avail, Some(p1), false, false, false, true);
        let id = app.annot.items[0].id;

        app.annot.tool = Tool::Select;
        app.handle_annotation_input(avail, Some(egui::pos2(300.0, 270.0)), true, false, true, false);
        assert_eq!(app.annot.selected, Some(id));

        app.annot.style.stroke = [1, 2, 3];
        app.annot.style.fill = Some([9, 8, 7]);
        app.annot.apply_style_to_selected();

        let a = app.annot.get(id).unwrap();
        assert_eq!(a.style.stroke, [1, 2, 3], "描边改动应落到标注上");
        assert_eq!(a.style.fill, Some([9, 8, 7]), "填充改动应落到标注上");
    }

    /// 回归：拖动图形要跟手，指针拖出画布再回来不能跳。
    #[test]
    fn dragging_shape_follows_pointer_without_jumps() {
        let mut app = test_app();
        app.annot.tool = Tool::Rect;
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));

        // 矩形 PDF (100,600)-(200,700) → 屏幕 (200,192)-(300,292)
        let p0 = egui::pos2(200.0, 192.0);
        let p1 = egui::pos2(300.0, 292.0);
        app.handle_annotation_input(avail, Some(p0), true, false, true, false);
        app.handle_annotation_input(avail, Some(p1), false, false, true, false);
        app.handle_annotation_input(avail, Some(p1), false, false, false, true);
        let id = app.annot.items[0].id;

        let center = |app: &PdfApp| {
            let (a, b) = app.annot.get(id).unwrap().shape.bounds();
            ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
        };
        let start = center(&app);

        // 中心按下向下拖 5 帧，每帧 10px
        app.annot.tool = Tool::Select;
        let mut y = 242.0;
        app.handle_annotation_input(avail, Some(egui::pos2(250.0, y)), true, false, true, false);
        for _ in 0..5 {
            y += 10.0;
            app.handle_annotation_input(avail, Some(egui::pos2(250.0, y)), false, false, true, false);
        }
        let moved = center(&app);
        // 屏幕下移 50px = PDF y 减 50
        assert!(
            (start.1 - moved.1 - 50.0).abs() < 0.5,
            "拖动应跟手：Δy={}",
            start.1 - moved.1
        );

        // 拖出画布被夹在边缘，不应继续飞
        app.handle_annotation_input(avail, Some(egui::pos2(250.0, 5000.0)), false, false, true, false);
        let edge = center(&app);
        assert!(edge.1 < moved.1, "拖出画布时应继续跟到边缘");

        // 指针从边缘回移到 300：图形连续回移 400，不跳
        app.handle_annotation_input(avail, Some(egui::pos2(250.0, 300.0)), false, false, true, false);
        let back = center(&app);
        assert!(
            (back.1 - (edge.1 + 400.0)).abs() < 1.0,
            "回到画布内应连续跟手：edge={} back={}",
            edge.1,
            back.1
        );

        app.handle_annotation_input(avail, Some(egui::pos2(250.0, 300.0)), false, false, false, true);
        assert!(app.drag.is_none(), "松开后应结束拖拽");
    }

    /// 手型模式下点击画布不应产生标注。
    #[test]
    fn hand_tool_does_not_draw() {
        let app = test_app();
        assert_eq!(app.annot.tool, Tool::Select);
        // 手型模式不调用 handle_annotation_input，这里验证工具本身无绘制语义
        assert!(!Tool::Hand.uses_page_annotation());
        assert!(!Tool::TextSelect.uses_page_annotation());
        assert!(Tool::Rect.uses_page_annotation());
        assert!(Tool::Select.uses_page_annotation());
    }

    /// 手型/选字模式下选中图库符号后，点画布仍应能落位（符号放置与当前工具解耦）。
    #[test]
    fn pending_symbol_places_even_in_hand_mode() {
        let mut app = test_app();
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let def = app.symbols.all().first().cloned().expect("图库不为空");
        app.pending_symbol = Some(def.id.clone());
        for tool in [Tool::Hand, Tool::TextSelect, Tool::Select] {
            app.annot.tool = tool;
            app.handle_annotation_input(avail, Some(egui::pos2(400.0, 300.0)), true, false, true, false);
            app.handle_annotation_input(avail, Some(egui::pos2(400.0, 300.0)), false, false, false, true);
            assert!(app.pending_symbol.is_none(), "落位后应退出放置模式");
            let placed = app.annot.items.iter().any(|a| matches!(a.shape, Shape::Symbol { .. }));
            assert!(placed, "工具 {tool:?} 下应能放符号");
        }
    }

    fn sel_app() -> PdfApp {
        let mut app = test_app();
        app.annot.tool = Tool::TextSelect;
        // 两个假字符覆盖 PDF (99..101,691..693) 和 (109..111,691..693)
        let chars = vec![
            textsel::CharBox {
                ch: 'A',
                left: 99.0,
                bottom: 691.0,
                right: 101.0,
                top: 693.0,
            },
            textsel::CharBox {
                ch: 'B',
                left: 109.0,
                bottom: 691.0,
                right: 111.0,
                top: 693.0,
            },
        ];
        app.chars_cache.insert(app.textsel.page, std::sync::Arc::new(chars));
        app
    }

    /// 剪贴板是全局资源，测试之间须串行。
    static CLIP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 松开鼠标选完文字后须进入系统剪贴板。
    #[test]
    fn text_selection_copies_on_release() {
        let _guard = CLIP_LOCK.lock().unwrap();
        // 先保存用户原剪贴板内容，测试后还原
        let prev = clipboard::get_text();
        // 剪贴板不可访问时跳过（环境不可用，不误报失败）
        if !clipboard::set_text("SENTINEL") {
            eprintln!("跳过：系统剪贴板当前不可访问");
            return;
        }
        let ctx = egui::Context::default();
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));

        let mut out = ctx.run_ui(egui::RawInput::default(), |_ui| {
            let mut app = sel_app();
            app.handle_text_select(avail, Some(egui::pos2(200.0, 200.0)), true, true, false);
            app.handle_text_select(avail, Some(egui::pos2(210.0, 200.0)), false, true, false);
            app.handle_text_select(avail, Some(egui::pos2(210.0, 200.0)), false, false, true);
            assert!(app.textsel.is_active(), "松开后选中状态应保留");
        });
        out.textures_delta.clear();

        let got = clipboard::get_text();
        if let Some(p) = prev {
            let _ = clipboard::set_text(&p);
        }
        assert_eq!(got.as_deref(), Some("AB"), "松开时应把选中文字写进系统剪贴板");
    }

    /// Ctrl+C 也能复制。
    #[test]
    fn ctrl_c_copies_selection() {
        let _guard = CLIP_LOCK.lock().unwrap();
        let prev = clipboard::get_text();
        if !clipboard::set_text("SENTINEL") {
            eprintln!("跳过：系统剪贴板当前不可访问");
            return;
        }

        let ctx = egui::Context::default();
        let mut modifiers = egui::Modifiers::default();
        modifiers.command = true;
        modifiers.ctrl = true;
        let mut raw = egui::RawInput::default();
        // egui 只从 ModifiersChanged 更新修饰键（Key 事件中的不算）
        raw.events.push(egui::Event::ModifiersChanged(modifiers));
        raw.events.push(egui::Event::Key {
            key: egui::Key::C,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });

        let mut out = ctx.run_ui(raw, |_ui| {
            let mut app = sel_app();
            app.textsel.anchor = Some(0);
            app.textsel.focus = Some(1);
            app.handle_keys(&ctx);
        });
        out.textures_delta.clear();

        let got = clipboard::get_text();
        if let Some(p) = prev {
            let _ = clipboard::set_text(&p);
        }
        assert_eq!(got.as_deref(), Some("AB"), "Ctrl+C 应把选中文字写进系统剪贴板");
    }

    /// 端到端：插入空白页后页数立刻 +1，且新页能被 pdfium 渲染。
    #[test]
    fn inserted_page_shows_up_through_pdfium() {
        let Some(pdfium) = locate_pdfium().and_then(|p| {
            Pdfium::bind_to_library(&p).ok().map(Pdfium::new)
        }) else {
            eprintln!("跳过：没有 pdfium.dll");
            return;
        };
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !src.exists() {
            eprintln!("跳过：缺少 test_bookmarks.pdf");
            return;
        }
        let dir = std::env::temp_dir().join(format!("kurisupdf_e2e_page_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let work = dir.join("drawing.pdf");
        std::fs::copy(&src, &work).unwrap();
        let before = std::fs::read(&work).unwrap();

        let ctx = egui::Context::default();
        let mut app = test_app();
        app.pdfium = Some(Box::leak(Box::new(pdfium)));
        // 拿不到锁会推迟到下一帧：循环重试（同 UI 的 pending_open）
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            app.open_pdf(&work, &ctx);
            if app.pending_open.is_none() {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "等 PDFium 锁超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let pages = app.page_count;
        assert!(pages >= 2);
        // 工作副本延迟创建：只查看不应解析整份 PDF
        assert!(app.working.is_none(), "打开时不该建工作副本");
        app.page_index = 0;
        app.insert_blank_page(&ctx);
        assert!(app.working.is_some(), "真正改页面时才建工作副本");
        // 页面编辑后的视图重载也可能占锁而推迟：同样等到完成
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.page_count != pages + 1 {
            if let Some(r) = app.pending_view_reload.take() {
                match r {
                    crate::ViewReload::File(p, pw, reuse) => {
                        app.load_view_from(&p, pw.as_deref(), &ctx, reuse)
                    }
                    crate::ViewReload::Memory(b, reuse) => {
                        app.load_view_from_bytes(b, &ctx, reuse)
                    }
                }
            }
            if app.page_count == pages + 1 {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "等视图重载超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert_eq!(app.page_count, pages + 1, "插入后页数要 +1");
        assert_eq!(app.page_dims.len(), pages + 1);
        let doc = app.doc.as_ref().unwrap();
        let page = doc.pages().get(1).unwrap();
        let cfg = PdfRenderConfig::new().set_target_width(200);
        assert!(page.render_with_config(&cfg).is_ok(), "新页应该能渲染");
        // 原文件仍未改动
        assert_eq!(std::fs::read(&work).unwrap(), before);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 主线程拿不到 PDFium 锁时打开文件须立即返回并排队，不能在 UI 线程死等。
    #[test]
    fn opening_defers_instead_of_blocking_the_ui_thread() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        let held = pdfguard::lock();
        let start = std::time::Instant::now();
        app.open_pdf(std::path::Path::new("does-not-exist.pdf"), &ctx);
        let took = start.elapsed();
        drop(held);
        assert!(took < std::time::Duration::from_millis(200), "不应阻塞：{took:?}");
        assert!(
            app.pending_open.is_some(),
            "拿不到锁应该记下来等下一帧，而不是丢掉"
        );
    }

    /// 页面编辑后的视图重载也不能在 UI 线程等锁。
    #[test]
    fn view_reload_defers_instead_of_blocking_the_ui_thread() {
        let mut app = test_app();
        let Some(pdfium) = locate_pdfium().and_then(|p| {
            Pdfium::bind_to_library(&p).ok().map(Pdfium::new)
        }) else {
            eprintln!("跳过：没有 pdfium.dll");
            return;
        };
        app.pdfium = Some(Box::leak(Box::new(pdfium)));
        let ctx = egui::Context::default();
        let held = pdfguard::lock();
        let start = std::time::Instant::now();
        app.load_view_from(std::path::Path::new("does-not-exist.pdf"), None, &ctx, None);
        let took = start.elapsed();
        drop(held);
        assert!(took < std::time::Duration::from_millis(200), "不应阻塞：{took:?}");
        assert!(app.pending_view_reload.is_some(), "应该排队等下一帧");
    }

    /// 整页纹理缺席但区域图覆盖时，放大镜仍须绘制。
    #[test]
    fn loupe_paints_from_region_texture_without_page_texture() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(400.0, 300.0)];
        app.dims_known = vec![true];
        app.page_count = 1;
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let img = egui::ColorImage::filled([64, 64], egui::Color32::WHITE);
        let tex = ctx.load_texture("region", img, egui::TextureOptions::LINEAR);
        app.region_tex.insert(
            (0, 0),
            RegionTex {
                region: Region {
                    x: 0.0,
                    y: 0.0,
                    w: 400.0,
                    h: 300.0,
                },
                width_px: 400,
                tex,
                color: None,
            },
        );
        assert!(app.page_textures.is_empty());
        app.snap_hint = Some((0, Pt::new(200.0, 150.0)));
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let cursor = app
            .pdf_to_screen(0, Pt::new(206.0, 155.0), avail)
            .expect("光标应在页内");
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.paint_loupe(ui.painter(), avail, cursor);
        });
        out.textures_delta.clear();
        fn texts_of(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        texts_of(s, out);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for cs in &out.shapes {
            texts_of(&cs.shape, &mut texts);
        }
        assert!(
            texts.iter().any(|t| t.contains("6×")),
            "没有整页纹理时放大镜也应从区域图画出：{texts:?}"
        );
    }

    /// 回归：键盘输入文字进编辑框，点画布后内容落到标注。
    #[test]
    fn typing_reaches_text_annotation() {
        let mut app = test_app();
        app.annot.tool = Tool::Text;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        app.handle_annotation_input(avail, Some(egui::pos2(300.0, 300.0)), true, false, true, false);
        let id = app.annot.selected.expect("应有新文字");

        let ctx = egui::Context::default();
        for frame in 0..3 {
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            ));
            if frame == 1 {
                input.events.push(egui::Event::Text("ABC".into()));
            }
            let mut out = ctx.run_ui(input, |ui| {
                app.text_editor_window(ui.ctx());
            });
            out.textures_delta.clear();
        }
        let typed = app.text_editor.as_ref().map(|e| e.text.clone()).unwrap_or_default();
        assert!(typed.contains("ABC"), "键盘输入应该进到编辑框，实际 {typed:?}");
        // 所见即所得：输入过程中标注本体也应实时跟着变，文字框/引线才不会等提交才跳
        let live = app
            .annot
            .get(id)
            .and_then(|a| a.shape.text().cloned())
            .unwrap_or_default();
        assert!(live.contains("ABC"), "输入时标注文字应实时更新，实际 {live:?}");

        app.handle_annotation_input(avail, Some(egui::pos2(700.0, 700.0)), true, false, true, false);
        assert!(app.text_editor.is_none(), "点画布后编辑框应关闭");
        let text = app
            .annot
            .get(id)
            .and_then(|a| a.shape.text().cloned())
            .unwrap_or_default();
        assert!(text.contains("ABC"), "点画布应把内容写进标注，实际 {text:?}");
    }

    /// 内联文字编辑（Task 4）：编辑框贴在标注文本框附近；点编辑框内不提交，点画布空白处提交。
    #[test]
    fn inline_text_editor_sits_on_annotation_and_click_inside_keeps_it_open() {
        let mut app = test_app();
        app.annot.tool = Tool::Text;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        app.handle_annotation_input(
            avail,
            Some(egui::pos2(300.0, 300.0)),
            true,
            false,
            true,
            false,
        );
        let id = app.annot.selected.expect("应有新文字");

        let ctx = egui::Context::default();
        for _ in 0..3 {
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            ));
            let mut out = ctx.run_ui(input, |ui| {
                app.text_editor_window(ui.ctx());
            });
            out.textures_delta.clear();
        }
        let rect = app.editor_rect.expect("内联编辑框应有屏幕矩形");
        let p1 = match &app.annot.get(id).unwrap().shape {
            kurisupdf::annotations::Shape::Text { pos, .. } => *pos,
            other => panic!("应为文字标注: {other:?}"),
        };
        let anchor = app.pdf_to_screen(0, p1, avail).unwrap();
        assert!(
            (rect.min.x - anchor.x).abs() < 2.0 && (rect.min.y - anchor.y).abs() < 2.0,
            "编辑框应精确贴在文字原位: rect={rect:?} anchor={anchor:?}"
        );
        assert!(
            rect.width() < 120.0,
            "编辑框不应再是最小 160 宽的大白框: rect={rect:?}"
        );

        // 点编辑框内部不提交
        app.handle_annotation_input(avail, Some(rect.center()), true, false, true, false);
        assert!(app.text_editor.is_some(), "点编辑框内不应提交");
        // 点画布空白处提交
        app.handle_annotation_input(
            avail,
            Some(egui::pos2(850.0, 850.0)),
            true,
            false,
            true,
            false,
        );
        assert!(app.text_editor.is_none(), "点画布空白处应提交");
    }

    /// 标签内联编辑框要落在标签文字框的文字起点（pos + 6,3），且大小随当前文字而不是固定 160×60。
    #[test]
    fn inline_label_editor_sits_exactly_on_label_text_origin() {
        use kurisupdf::annotations::{Pt, Shape};
        let mut app = test_app();
        let pos = Pt::new(120.0, 420.0);
        let anchor = Pt::new(40.0, 360.0);
        let id = app.annot.add(
            0,
            Shape::Label {
                pos,
                anchor,
                text: "标签".to_string(),
                elbow: Some(Pt::new(80.0, 380.0)),
            },
            app.annot.style.clone(),
        );
        app.annot.selected = Some(id);
        app.text_editor = Some(crate::TextEditor::new(id, "标签".to_string()));
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            ));
            let mut out = ctx.run_ui(input, |ui| {
                app.text_editor_window(ui.ctx());
            });
            out.textures_delta.clear();
        }
        let rect = app.editor_rect.expect("标签编辑框应有屏幕矩形");
        let sp = app.pdf_to_screen(0, pos, avail).unwrap();
        let expected = sp + egui::vec2(6.0, 3.0);
        assert!(
            (rect.min - expected).length() < 2.0,
            "标签编辑框应落在标签文字起点: rect={rect:?} expected={expected:?}"
        );
        assert!(
            rect.width() < 120.0,
            "标签编辑框不应是固定 160 宽的大框: rect={rect:?}"
        );
    }

    /// 标签引线端点（anchor）可拖走，文字框不动。
    #[test]
    fn label_leader_endpoint_is_draggable() {
        let mut app = test_app();
        app.annot.tool = Tool::Label;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let first = egui::pos2(320.0, 260.0);
        let second = egui::pos2(460.0, 300.0);
        app.handle_annotation_input(avail, Some(first), true, false, true, false);
        assert!(app.annot.selected.is_none(), "第一次点击不应立即生成标签");
        app.handle_annotation_input(avail, Some(second), true, false, true, false);
        let id = app.annot.selected.expect("第二次点击后应有新标签");
        // 先结束文字编辑（放置后会自动打开编辑框）
        app.handle_annotation_input(avail, Some(egui::pos2(800.0, 800.0)), true, false, true, false);
        app.annot.selected = Some(id);
        let (pos0, anchor0) = match &app.annot.get(id).unwrap().shape {
            Shape::Label { pos, anchor, .. } => (*pos, *anchor),
            _ => unreachable!(),
        };
        let start = app.pdf_to_screen(0, anchor0, avail).unwrap();
        let target = start + egui::vec2(40.0, 30.0);

        app.handle_annotation_input(avail, Some(start), true, false, true, false);
        assert!(app.drag.is_some(), "应当抓住了一个手柄");
        app.handle_annotation_input(avail, Some(target), false, false, true, false);
        app.handle_annotation_input(avail, Some(target), false, false, false, true);

        let (pos1, anchor1) = match &app.annot.get(id).unwrap().shape {
            Shape::Label { pos, anchor, .. } => (*pos, *anchor),
            _ => unreachable!(),
        };
        assert!(anchor1.dist(&anchor0) > 5.0, "引线端点应该被拖动了");
        assert!(pos1.dist(&pos0) < 0.5, "文字框不该跟着动");
    }

    /// 拖旋转手柄：标注真的旋转，转完能命中新位置。
    #[test]
    fn dragging_rotation_handle_turns_annotation() {
        let mut app = test_app();
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let id = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 200.0),
            },
            Style::default(),
        );
        app.annot.selected = Some(id);

        // 旋转手柄在包围盒上边中点上方 26px
        let up = 26.0 / app.scale.max(1e-6);
        let (_, hp) = app.annot.rotation_handle(0, up).unwrap();
        let start = app.pdf_to_screen(0, hp, avail).unwrap();
        let center = app.pdf_to_screen(0, app.annot.get(id).unwrap().center(), avail).unwrap();
        // 从正上方拖到正右方 = 顺时针 90°
        let target = center + (start - center).rot90();

        app.handle_annotation_input(avail, Some(start), true, false, true, false);
        assert!(matches!(app.drag.as_ref().map(|d| &d.kind), Some(DragKind::Rotate { .. })), "应抓住旋转手柄");
        app.handle_annotation_input(avail, Some(target), false, false, true, false);
        app.handle_annotation_input(avail, Some(target), false, false, false, true);

        let rot = app.annot.get(id).unwrap().rot;
        assert!(
            (rot - std::f32::consts::FRAC_PI_2).abs() < 0.05,
            "应该转约 90°，实际 {}°",
            rot.to_degrees()
        );
        let inside_after = app.annot.hit_test(0, Pt::new(200.0, 150.0), 0.5);
        assert_eq!(inside_after, Some(id), "中心永远在矩形里");
        let mut app2 = test_app();
        app2.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 200.0),
            },
            Style::default(),
        );
        let id2 = app2.annot.items[0].id;
        app2.annot.items[0].rot = std::f32::consts::FRAC_PI_2;
        // 原右边缘 (290,150) 旋转后已跑出
        assert_eq!(app2.annot.hit_test(0, Pt::new(290.0, 150.0), 0.5), None);
        assert_eq!(id2, app2.annot.items[0].id);
    }

    /// 尺寸数字：mm 下不带单位、去掉多余小数零。
    #[test]
    fn dimension_text_follows_drafting_habit() {
        let mut app = test_app();
        app.annot.scale.mm_per_pt = 1.0; // 1pt = 1mm
        let mut style = Style::default();
        style.decimals = 1;
        assert_eq!(app.dimension_text(1500.0, &style), "1500");
        assert_eq!(app.dimension_text(65.5, &style), "65.5");
        // 非毫米时保留单位，避免歧义
        app.annot.measure_unit = annotations::MeasureUnit::Meter;
        // 1pt = 1000mm = 1m，1500pt = 1500m
        app.annot.scale.mm_per_pt = 1000.0;
        assert_eq!(app.dimension_text(1500.0, &style), "1500 m");
        app.annot.scale.mm_per_pt = 1000.0 / 1000.0; // 1pt = 1m 的千分之一 → 1.5m
        assert_eq!(app.dimension_text(1500.0, &style), "1.5 m");
    }

    /// 选中文字按行合并成矩形，去掉行尾空白。
    #[test]
    fn text_selection_becomes_line_rects() {
        use textsel::CharBox;
        let mk = |ch: char, left: f32, bottom: f32| CharBox {
            ch,
            left,
            bottom,
            right: left + 6.0,
            top: bottom + 10.0,
        };
        let chars = vec![
            mk('A', 10.0, 100.0),
            mk('B', 16.0, 100.0),
            mk(' ', 22.0, 100.0),
            mk('C', 10.0, 80.0),
            mk('D', 16.0, 80.0),
        ];
        let rows = textsel::line_rects(&chars, 0, 4);
        assert_eq!(rows.len(), 2, "应该分成两行：{rows:?}");
        // 第一行去行尾空格，右边界到 B 右边
        assert!((rows[0].2 - 22.0).abs() < 0.01, "{rows:?}");
        assert!((rows[1].1 - 80.0).abs() < 0.01, "{rows:?}");
    }

    /// 高亮标注能在页面画出来（不 panic）且能被选中。
    #[test]
    fn text_mark_annotation_is_selectable() {
        let mut app = test_app();
        let id = app.annot.add(
            0,
            annotations::Shape::text_mark(
                annotations::TextMarkKind::Highlight,
                vec![(Pt::new(100.0, 100.0), Pt::new(200.0, 112.0))],
            ),
            Style::default(),
        );
        assert_eq!(app.annot.hit_test(0, Pt::new(150.0, 106.0), 0.5), Some(id));
        assert_eq!(shape_kind_label(&app.annot.get(id).unwrap().shape), "高亮");
    }

    /// 面积文字可拖到别处（位置可调）。
    #[test]
    fn area_label_can_be_dragged() {
        let mut app = test_app();
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let id = app.annot.add(
            0,
            Shape::MeasureArea {
                points: vec![
                    Pt::new(100.0, 100.0),
                    Pt::new(300.0, 100.0),
                    Pt::new(300.0, 250.0),
                ],
                bulges: vec![0.0; 3],
            },
            Style::default(),
        );
        app.annot.selected = Some(id);
        let (center, _px) = app.measure_label_box(app.annot.get(id).unwrap(), avail).unwrap();
        app.handle_annotation_input(avail, Some(center), true, false, true, false);
        assert!(
            matches!(app.drag.as_ref().map(|d| &d.kind), Some(DragKind::LabelMove { .. })),
            "应抓起面积文字"
        );
        let target = center + egui::vec2(60.0, 40.0);
        app.handle_annotation_input(avail, Some(target), false, false, true, false);
        app.handle_annotation_input(avail, Some(target), false, false, false, true);
        let off = app.annot.get(id).unwrap().label_off;
        // PDF 的 y 向上：屏幕往下拖 → PDF y 变小
        assert!(off.x > 5.0 && off.y < -5.0, "偏移量应被记录：{off:?}");
    }


    /// 选中标注后方向键微调：按屏幕像素换算（y 轴反向），Shift 可 10px。
    #[test]
    fn arrow_nudge_moves_selected_annotation() {
        let mut app = test_app();
        let id = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 200.0),
                b: Pt::new(180.0, 260.0),
            },
            Style::default(),
        );
        app.annot.selected = Some(id);
        app.annot.tool = Tool::Select;
        assert!(app.nudge_selection(1.0, 0.0), "向右微调 1px");
        match &app.annot.get(id).unwrap().shape {
            Shape::Rect { a, b } => {
                assert!((a.x - 101.0).abs() < 1e-3, "x 应 +1：{a:?}");
                assert!((a.y - 200.0).abs() < 1e-3);
                assert!((b.x - 181.0).abs() < 1e-3);
            }
            other => panic!("形状变了：{other:?}"),
        }
        // 屏幕向下 = PDF y 减小
        assert!(app.nudge_selection(0.0, 10.0));
        match &app.annot.get(id).unwrap().shape {
            Shape::Rect { a, .. } => assert!((a.y - 190.0).abs() < 1e-3, "屏幕向下应 PDF y-10：{a:?}"),
            other => panic!("形状变了：{other:?}"),
        }
        // 未选中时不吞方向键
        app.annot.selected = None;
        app.annot.multi.clear();
        assert!(!app.nudge_selection(1.0, 0.0));
    }

    /// 拖手柄/顶点时不能吸附回自己原来的位置（否则一点一点发漂/跳到旧位置）。
    #[test]
    fn dragging_handle_does_not_snap_to_itself() {
        let mut app = test_app();
        let id = app.annot.add(
            0,
            Shape::polyline(vec![Pt::new(100.0, 500.0), Pt::new(200.0, 500.0)]),
            Style::default(),
        );
        app.annot.selected = Some(id);
        app.drag = Some(DragState {
            kind: DragKind::Vertex { id, idx: 0 },
        });
        let raw = Pt::new(101.0, 500.0);
        let (snapped, hint) = app.snap_point(0, raw, None);
        assert!(hint.is_none() || snapped.dist(&Pt::new(100.0, 500.0)) > 0.5,
            "不应吸回正在拖动的旧顶点：{snapped:?} hint={hint:?}");
        // 其它标注的顶点仍可吸附
        let other = app.annot.add(
            0,
            Shape::polyline(vec![Pt::new(300.0, 300.0), Pt::new(400.0, 300.0)]),
            Style::default(),
        );
        let _ = other;
        let (snapped2, hint2) = app.snap_point(0, Pt::new(301.0, 300.0), None);
        assert!(hint2.is_some() && snapped2.dist(&Pt::new(300.0, 300.0)) < 0.01);
    }

    /// 线段也有「标记尺寸」：开启后画布上出现按图幅毫米算出的长度数字。
    #[test]
    fn line_show_measure_draws_dimension_value() {
        let mut app = test_app();
        let mut st = Style::default();
        st.show_measure = true;
        st.width = 0.8;
        // 200pt * 25.4/72 = 70.56mm -> 取整 71
        app.annot.add(
            0,
            Shape::Line {
                a: Pt::new(100.0, 300.0),
                b: Pt::new(300.0, 300.0),
                bulge: 0.0,
            },
            st,
        );
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 700.0));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.draw_annotations(ui.painter(), avail, None);
        });
        let mut texts = Vec::new();
        fn walk(shapes: &[egui::epaint::ClippedShape], texts: &mut Vec<String>) {
            for cs in shapes {
                if let egui::Shape::Text(t) = &cs.shape {
                    texts.push(t.galley.text().to_owned());
                } else if let egui::Shape::Vec(v) = &cs.shape {
                    for s in v {
                        if let egui::Shape::Text(t) = s {
                            texts.push(t.galley.text().to_owned());
                        }
                    }
                }
            }
        }
        walk(&out.shapes, &mut texts);
        out.textures_delta.clear();
        assert!(
            texts.iter().any(|t| t == "71"),
            "应画出长度数字 71（不带 L 前缀），实际 {texts:?}"
        );
    }

    /// 旋转 90° 后方向键仍按屏幕方向移动。
    #[test]
    fn arrow_nudge_respects_view_rotation() {
        let mut app = test_app();
        app.rotation = 90;
        let id = app.annot.add(
            0,
            Shape::Line {
                a: Pt::new(10.0, 10.0),
                b: Pt::new(20.0, 10.0),
                bulge: 0.0,
            },
            Style::default(),
        );
        app.annot.selected = Some(id);
        assert!(app.nudge_selection(1.0, 0.0));
        match &app.annot.get(id).unwrap().shape {
            Shape::Line { a, b, .. } => {
                // 屏幕向右在 90° 视图里对应页面 y 向上（PDF y+）
                assert!((a.x - 10.0).abs() < 1e-3, "屏幕右移不应改页面 x：{a:?}");
                assert!((a.y - 11.0).abs() < 1e-3, "屏幕右移应改页面 y+：{a:?}");
                assert!((b.y - 11.0).abs() < 1e-3);
            }
            other => panic!("形状变了：{other:?}"),
        }
    }

    /// 快捷键总表能被搜索面板正确渲染：分组非空、名字不重复、关键绑定齐全。
    #[test]
    fn keymap_is_complete_and_consistent() {
        assert!(KEYMAP.len() >= 5, "应有文件/编辑/视图/标注/其它 分组");
        let mut names = std::collections::HashSet::new();
        let mut bound = 0;
        for (group, items) in KEYMAP {
            assert!(!group.is_empty());
            assert!(!items.is_empty(), "分组 {group} 不能是空的");
            for (name, keys) in items.iter() {
                assert!(!name.is_empty() && !keys.is_empty(), "空条目");
                assert!(names.insert(*name), "重复的功能名：{name}");
                if *keys != "—" {
                    bound += 1;
                }
            }
        }
        assert!(bound > 15, "带快捷键的功能太少：{bound}");
        let find = |n: &str| {
            KEYMAP
                .iter()
                .flat_map(|(_, items)| items.iter())
                .find(|(name, _)| *name == n)
                .map(|(_, k)| *k)
                .unwrap_or("")
        };
        assert_eq!(find("保存（页面改动 + 标注侧车）"), "Ctrl+S");
        assert_eq!(find("打开 PDF（新标签）"), "Ctrl+O");
        assert_eq!(find("撤销"), "Ctrl+Z");
        assert_eq!(find("旋转视图 90°"), "R");
        assert_eq!(find("适合整页"), "Ctrl+2");
        assert_eq!(find("适应宽度"), "Ctrl+1");
        assert_eq!(find("标注模式（选择 / 画图）"), "G");
        assert_eq!(find("手型模式（拖页面）"), "H");
        assert_eq!(find("文字模式（选字 / 复制）"), "F");
        assert_eq!(find("帮助浮层"), "F1");
        // 标注旋转只用手柄/属性面板，不设快捷键
        assert!(
            !KEYMAP
                .iter()
                .flat_map(|(_, items)| items.iter())
                .any(|(n, _)| n.contains("旋转标注") || n.contains("旋转选中")),
            "标注旋转不该有快捷键"
        );
    }

    /// G / H / F = 三种浏览模式快捷键。
    #[test]
    fn mode_keys_switch_browse_mode() {
        use egui::{Key, Modifiers};
        assert_eq!(mode_shortcut(Key::G), Some(Tool::Select));
        assert_eq!(mode_shortcut(Key::H), Some(Tool::Hand));
        assert_eq!(mode_shortcut(Key::F), Some(Tool::TextSelect));
        assert_eq!(mode_shortcut(Key::A), None);

        let press = |mods: Modifiers, key: Key, app: &mut PdfApp| {
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            ));
            // egui 修饰键来自 ModifiersChanged 事件，不是 Key 事件字段
            if mods != Modifiers::NONE {
                input.events.push(egui::Event::ModifiersChanged(mods));
            }
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            });
            let mut out = ctx.run_ui(input, |ui| app.apply_mode_keys(ui.ctx()));
            out.textures_delta.clear();
        };

        let mut app = test_app();
        app.annot.tool = Tool::Rect;
        press(Modifiers::NONE, Key::H, &mut app);
        assert_eq!(app.annot.tool, Tool::Hand, "H 应切到手型");
        press(Modifiers::NONE, Key::G, &mut app);
        assert_eq!(app.annot.tool, Tool::Select, "G 应切到标注模式");
        press(Modifiers::NONE, Key::F, &mut app);
        assert_eq!(app.annot.tool, Tool::TextSelect, "F 应切到文字模式");

        // 带 Ctrl 的组合键不能抢（Windows 上 ctrl 就是 command）
        let ctrl = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        press(ctrl, Key::H, &mut app);
        assert_eq!(app.annot.tool, Tool::TextSelect, "Ctrl+H 不该切模式");
    }

    /// 工具栏不再有云线工具，云线改成线型。
    #[test]
    fn cloud_is_a_line_style_not_a_tool() {
        assert!(
            !ORDINARY_TOOLS.iter().any(|(_, icon, _)| *icon == "cloud"),
            "工具栏不应再有云线按钮"
        );
        assert_eq!(annotations::Tool::ALL.len(), 19);
        assert!(annotations::LineStyle::ALL.contains(&LineStyle::Cloud));
        assert_eq!(LineStyle::Cloud.label(), "云线");
        // 线型能存盘再读回
        assert_eq!(LineStyle::from_index(LineStyle::Cloud.as_index()), LineStyle::Cloud);
    }

    /// 云线只是画法不同，命中检测仍按矩形算。
    #[test]
    fn cloud_rect_hit_tests_as_rect() {
        let mut app = test_app();
        let mut st = Style::default();
        st.line_style = LineStyle::Cloud;
        let id = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 200.0),
            },
            st,
        );
        assert_eq!(app.annot.hit_test(0, Pt::new(200.0, 150.0), 0.5), Some(id));
        assert_eq!(app.annot.hit_test(0, Pt::new(200.0, 260.0), 0.5), None);
    }

    /// 关窗提示：已保存过不再问；有未保存的标注/页面改动才问。
    #[test]
    fn adding_annotations_makes_close_ask_to_save() {
        // 没打开文档：不问
        assert!(!needs_close_confirm(false, false, false));
        // 什么都没改：不问
        assert!(!needs_close_confirm(true, false, false));
        // 有未保存标注改动：问
        assert!(needs_close_confirm(true, true, false));
        // 只有页面改动：问
        assert!(needs_close_confirm(true, false, true));

        // 端到端：打开 PDF → 加标注 → 未保存 → 保存后不再问
        let mut app = test_app();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        let Some(pdfium) =
            locate_pdfium().and_then(|p| Pdfium::bind_to_library(&p).ok().map(Pdfium::new))
        else {
            return;
        };
        if !src.exists() {
            return;
        }
        let pdfium: &'static Pdfium = Box::leak(Box::new(pdfium));
        let Ok(doc) = pdfium.load_pdf_from_file(&src, None) else {
            return;
        };
        app.doc = Some(std::sync::Arc::new(doc));
        // 侧车路径存在（正常打开文件时一定存在）
        app.save_path = Some(
            std::env::temp_dir().join(format!("kurisupdf_close_{}.kurisu.json", std::process::id())),
        );
        // 同打开文档：当前标注即已保存状态
        app.saved_hash = app.annot.user_hash();
        assert!(!app.any_unsaved(), "刚打开不该问");

        // 懒加载 PDF 自带的 from_pdf 标注不算未保存：哈希不变，仍不问
        let before = app.annot.user_hash();
        let a = annotations::Annotation {
            id: 999_001,
            page: 0,
            shape: Shape::Rect {
                a: Pt::new(1.0, 1.0),
                b: Pt::new(2.0, 2.0),
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: true,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::new(0.0, 0.0),
            symbol_texts: Vec::new(),
        symbol_size_locked: false,
        };
        app.annot.items.push(a);
        assert_eq!(app.annot.user_hash(), before, "PDF 自带标注不该影响用户哈希");
        assert!(!app.any_unsaved(), "多读了一页的 PDF 标注，不能算未保存");

        app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(10.0, 10.0),
                b: Pt::new(100.0, 60.0),
            },
            Style::default(),
        );
        assert!(app.any_unsaved(), "加完标注还没保存，应该问一句");

        // 存过侧车（自动保存）→ 不再问
        app.saved_hash = app.annot.user_hash();
        assert!(!app.any_unsaved(), "保存过就不该再问");

        // 再改一次用户自己的标注 → 又要问
        let uid = app
            .annot
            .items
            .iter()
            .find(|a| !a.from_pdf)
            .map(|a| a.id)
            .expect("应有一条用户标注");
        if let Some(a) = app.annot.get_mut(uid) {
            a.style.stroke = [1, 2, 3];
        }
        assert!(app.any_unsaved(), "改了之后又要问");
    }

    /// 比例尺两种方式：直接选图纸比例 / 图上量取。
    #[test]
    fn scale_modes_are_consistent() {
        assert!(matches!(
            scale_mode_from_desc("两点标定：100.00pt = 10.00 m"),
            ScaleMode::Measure
        ));
        assert!(matches!(
            scale_mode_from_desc("1:100 手动设置"),
            ScaleMode::Pick
        ));
        assert_eq!(trim_num(100.0), "100");
        assert_eq!(trim_num(2.5), "2.5");
        assert_eq!(trim_num(0.5), "0.5");
        assert_eq!(trim_num(2000.0), "2000");

        // 选标准比例 → mm/pt 与说明跟着变
        let mut app = test_app();
        app.apply_scale_ratio(100.0);
        assert!((app.annot.scale.mm_per_pt - 25.4 / 72.0 * 100.0).abs() < 1e-4);
        assert!(app.annot.scale.desc.contains("1:100"), "{}", app.annot.scale.desc);
        assert!(matches!(app.scale_mode, ScaleMode::Pick));
        // 标准比例表都是常用值
        assert!(STANDARD_SCALES.contains(&100.0));
        assert!(STANDARD_SCALES.len() >= 15);
    }

    /// 标定比例尺：尺寸端点容差 12 屏幕像素（尺寸线偏 gap，图上无可见标记）。
    #[test]
    fn calibrate_snaps_to_dimension_endpoints() {
        let mut app = test_app();
        app.page_dims = vec![(800.0, 600.0)];
        app.scale = 1.0; // 1 屏幕像素 = 1pt，容差即 12pt
        app.snap_enabled = true;
        app.last_modifiers = egui::Modifiers::default();
        app.annot.add(
            0,
            Shape::Dimension {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 100.0),
                gap: 20.0,
            },
            Style::default(),
        );
        // 端点附近 10pt 内吸到端点本身（非偏 gap 的尺寸线）
        let (p, hint) = app.snap_point(0, Pt::new(105.0, 108.0), None);
        assert!((p.x - 100.0).abs() < 1e-3 && (p.y - 100.0).abs() < 1e-3, "{p:?}");
        assert!(hint.is_some(), "吸上了要给提示");
        let (p2, _) = app.snap_point(0, Pt::new(294.0, 104.0), None);
        assert!((p2.x - 300.0).abs() < 1e-3, "{p2:?}");
        // 超容差不吸（无页面位图时只可能吸顶点）
        let (p3, h3) = app.snap_point(0, Pt::new(160.0, 160.0), None);
        assert!((p3.x - 160.0).abs() < 1e-3 && h3.is_none(), "{p3:?}");
    }

    /// 标定时画出尺寸标注两个端点，便于点击。
    #[test]
    fn calibrate_shows_dimension_endpoints() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(800.0, 600.0)];
        app.scale = 1.0;
        app.annot.add(
            0,
            Shape::Dimension {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 100.0),
                gap: 20.0,
            },
            Style::default(),
        );
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 60.0), egui::vec2(900.0, 700.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.paint_calibrate_targets(ui.painter(), avail);
        });
        let shapes = out.shapes.len();
        out.textures_delta.clear();
        assert_eq!(shapes, 2, "两个端点各一个空心圈：{shapes}");
    }

    /// 放大镜 uv 与页面网格一致（v 由 PDF y 向上翻成图像向下）。
    #[test]
    fn loupe_uv_matches_the_page_mapping() {
        let (w, h) = (600.0f32, 800.0f32);
        // 页面正中
        let r = loupe_uv(Pt::new(300.0, 400.0), 20.0, w, h);
        assert!((r.center().x - 0.5).abs() < 1e-4);
        assert!((r.center().y - 0.5).abs() < 1e-4);
        assert!((r.width() - 20.0 / w).abs() < 1e-4);
        // 靠上（PDF y 大）→ v 小
        let top = loupe_uv(Pt::new(300.0, 780.0), 20.0, w, h);
        assert!(top.center().y < 0.1, "{:?}", top);
        // 靠下（PDF y 小）→ v 大
        let bot = loupe_uv(Pt::new(300.0, 20.0), 20.0, w, h);
        assert!(bot.center().y > 0.9, "{:?}", bot);
        // 永远 min < max 且不越界
        for y in [-50.0f32, 0.0, 400.0, 800.0, 900.0] {
            let r = loupe_uv(Pt::new(0.0, y), 60.0, w, h);
            assert!(r.min.x >= 0.0 && r.max.x <= 1.0 && r.min.y <= r.max.y);
        }
    }

    /// 放大镜十字相对光标：右/下为正，PDF y 翻成屏幕 y。
    #[test]
    fn loupe_cross_offset_follows_screen_coordinates() {
        // 图心在 (raw+target)/2，落点只偏一半：2pt→1pt→×6=6px
        let off = loupe_cross_offset(Pt::new(10.0, 10.0), Pt::new(12.0, 13.0), 1.0, 6.0);
        assert!((off.x - 6.0).abs() < 1e-4, "{off:?}");
        assert!((off.y + 9.0).abs() < 1e-4, "{off:?}"); // PDF y 大 → 屏幕向上
        // 没吸附时十字在正中
        let z = loupe_cross_offset(Pt::new(5.0, 5.0), Pt::new(5.0, 5.0), 2.0, 6.0);
        assert_eq!((z.x, z.y), (0.0, 0.0));
    }

    /// 属性面板高度估算须随行数增长，避免控件画到框外。
    #[test]
    fn props_panel_height_tracks_extra_rows() {
        let base = props_panel_height(false, false);
        assert_eq!(base, 230.0, "线宽/不透明/旋转/底部命令按钮（含图层图标）");
        assert_eq!(props_panel_height(true, false) - base, 76.0, "文字/标签行");
        assert_eq!(props_panel_height(false, true) - base, 20.0, "只读/多选小字");
    }

    /// 节点操作浮在节点旁（不占主属性面板）；折线/多边形底栏有“A”命令按钮开关显示面积/长度。
    #[test]
    fn node_commands_float_near_node_and_panel_has_no_node_row() {
        fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.pos)),
                egui::Shape::Vec(v) => {
                    for s in v {
                        texts(s, out);
                    }
                }
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(800.0, 600.0)];
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 60.0), egui::vec2(900.0, 700.0));
        app.annot.style.show_measure = true;
        let id = app.annot.add(
            0,
            Shape::polyline(vec![
                Pt::new(150.0, 220.0),
                Pt::new(360.0, 300.0),
                Pt::new(540.0, 240.0),
            ]),
            Style::default(),
        );
        app.annot.selected = Some(id);
        // 指针落在画布上，否则面板自动隐藏
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 780.0),
        ));
        raw.events.push(egui::Event::PointerMoved(egui::pos2(400.0, 420.0)));

        // 1) 未选节点：主面板不含节点命令，但有底栏 “A” 命令按钮，且高度不超估算
        let mut found: Vec<(String, egui::Pos2)> = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                app.props_window(ui.ctx());
                app.node_bar_window(ui.ctx());
            });
            let mut v = Vec::new();
            for c in &out.shapes {
                texts(&c.shape, &mut v);
            }
            found = v;
            out.textures_delta.clear();
        }
        assert!(
            !found
                .iter()
                .any(|(t, _)| t == "插点" || t == "删点" || t == "成弧"),
            "未选节点时不该出现节点命令浮条：{found:?}"
        );
        assert!(
            found.iter().any(|(t, _)| t == "L"),
            "折线底栏应有显示长度的 L 命令按钮：{found:?}"
        );
        let h = app.props_rect.expect("面板应该显示出来了").height();
        assert!(
            h <= props_panel_height(false, false) + 2.0,
            "实际 {h} 超过估算（会画到框外）"
        );

        // 2) 选中一条边：节点命令浮条出现在节点旁边
        app.annot.sub = kurisupdf::annotations::SubSel::Edge(0);
        let a = app.annot.get(id).unwrap();
        let node_sp = app
            .pdf_to_screen(
                0,
                a.rot_pt(a.shape.edge_midpoint(0).unwrap()),
                app.last_viewport,
            )
            .unwrap();
        let mut bar: Vec<(String, egui::Pos2)> = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                app.props_window(ui.ctx());
                app.node_bar_window(ui.ctx());
            });
            let mut v = Vec::new();
            for c in &out.shapes {
                texts(&c.shape, &mut v);
            }
            bar = v;
            out.textures_delta.clear();
        }
        for want in ["插点", "删点", "成弧"] {
            let hit = bar.iter().find(|(t, _)| t == want);
            assert!(
                hit.is_some(),
                "选中边后节点旁浮条里没有「{want}」：{bar:?}"
            );
            let pos = hit.unwrap().1;
            assert!(
                (pos.x - node_sp.x).abs() < 260.0 && (pos.y - node_sp.y).abs() < 80.0,
                "「{want}」浮条应在节点 {node_sp:?} 附近，实际文字在 {pos:?}"
            );
        }
    }

    /// R4-2/R4-11：页面局部网格跨视图旋转命中；旋转+平移后顶点与 `pdf_to_screen` 对齐。
    #[test]
    fn mesh_cache_reuses_geometry_and_tracks_view_rotation() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 600.0)];
        app.dims_known = vec![true];
        app.scale = 1.5;
        app.offset = egui::vec2(13.0, 27.0);
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        let shape = Shape::Rect {
            a: Pt::new(50.0, 80.0),
            b: Pt::new(250.0, 400.0),
        };
        let mut style = Style::default();
        style.fill = Some([10, 200, 30]);

        for rot in [0u16, 90, 180, 270] {
            app.rotation = rot;
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let p = ui.painter().with_clip_rect(avail);
                assert!(
                    app.paint_cached_vector(&p, avail, 0, &shape, &style, Pt::default(), 77),
                    "旋转 {rot}° 应能画出缓存矢量"
                );
            });
            let mut pts: Vec<egui::Pos2> = Vec::new();
            for c in &out.shapes {
                if let egui::Shape::Mesh(m) = &c.shape {
                    for v in &m.vertices {
                        pts.push(v.pos);
                    }
                }
            }
            out.textures_delta.clear();
            assert!(!pts.is_empty(), "旋转 {rot}° 应产出网格");
            let sa = app.pdf_to_screen(0, Pt::new(50.0, 80.0), avail).unwrap();
            let sb = app.pdf_to_screen(0, Pt::new(250.0, 400.0), avail).unwrap();
            let expect = egui::Rect::from_two_pos(sa, sb);
            let mut lo = egui::Vec2::splat(f32::INFINITY);
            let mut hi = egui::Vec2::splat(f32::NEG_INFINITY);
            for p in &pts {
                lo = lo.min(p.to_vec2());
                hi = hi.max(p.to_vec2());
            }
            let bb = egui::Rect::from_min_max(egui::pos2(lo.x, lo.y), egui::pos2(hi.x, hi.y));
            assert!(
                (bb.center().x - expect.center().x).abs() < 1.5
                    && (bb.center().y - expect.center().y).abs() < 1.5,
                "旋转 {rot}° 网格中心 {bb:?} 应跟屏幕矩形 {expect:?} 重合"
            );
            // 描边半宽 + 羽化允许外扩几像素
            assert!(
                bb.width() >= expect.width() - 1.0
                    && bb.width() <= expect.width() + 8.0
                    && bb.height() >= expect.height() - 1.0
                    && bb.height() <= expect.height() + 8.0,
                "旋转 {rot}° 网格尺寸 {bb:?} 与屏幕矩形 {expect:?} 差太多"
            );
        }
        assert_eq!(
            app.mesh_cache.borrow().builds,
            1,
            "四种视图旋转应命中同一份页面局部网格"
        );
        assert_eq!(app.mesh_cache.borrow().len(), 1);

        // 改缩放要重建
        app.scale = 2.0;
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let p = ui.painter().with_clip_rect(avail);
            assert!(app.paint_cached_vector(&p, avail, 0, &shape, &style, Pt::default(), 77));
        });
        out.textures_delta.clear();
        assert_eq!(app.mesh_cache.borrow().builds, 2, "缩放变了应重建");

        // 改样式也要重建
        style.stroke = [1, 2, 3];
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let p = ui.painter().with_clip_rect(avail);
            assert!(app.paint_cached_vector(&p, avail, 0, &shape, &style, Pt::default(), 77));
        });
        out.textures_delta.clear();
        assert_eq!(app.mesh_cache.borrow().builds, 3, "样式变了应重建");
    }

    /// 带文字/图片/正片叠底/测量标签的形状不走矢量缓存（仍走原绘制路径）。
    #[test]
    fn mesh_cache_only_covers_vector_only_shapes() {
        let mut style = Style::default();
        let rect = Shape::Rect {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(10.0, 10.0),
        };
        assert!(crate::app_mesh_cache::cacheable_shape(&rect, &style));
        let text = Shape::Text {
            pos: Pt::new(0.0, 0.0),
            text: "x".into(),
        };
        assert!(!crate::app_mesh_cache::cacheable_shape(&text, &style));
        let poly = Shape::Polygon {
            points: vec![Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), Pt::new(0.0, 10.0)],
            bulges: vec![0.0, 0.0, 0.0],
        };
        style.show_measure = true;
        assert!(!crate::app_mesh_cache::cacheable_shape(&poly, &style));
        style.show_measure = false;
        style.fill = Some([1, 2, 3]);
        style.fill_blend = kurisupdf::annotations::BlendMode::Multiply;
        assert!(!crate::app_mesh_cache::cacheable_shape(&poly, &style));
        style.fill_blend = kurisupdf::annotations::BlendMode::Normal;
        style.blend = kurisupdf::annotations::BlendMode::Multiply;
        assert!(
            !crate::app_mesh_cache::cacheable_shape(&poly, &style),
            "通用叠加=多重时填充也要走页面纹理真混合，不能走纯色缓存"
        );
    }

    /// 打开文件后按图幅规范化标注/符号显示大小（GB/T 50001 推荐字高）。
    #[test]
    fn open_auto_sizes_annotations_to_sheet_format() {
        use kurisupdf::annotations::{Pt, Shape, Style};
        let mut app = test_app();
        // A3 图幅（297×210mm ≈ 842×595pt）：推荐字高 3.5mm
        app.page_dims = vec![(842.0, 595.0)];
        let tid = app.annot.add(
            0,
            Shape::Text {
                pos: Pt::new(100.0, 100.0),
                text: "注释".into(),
            },
            Style::default(),
        );
        let sid = app.annot.add(
            0,
            Shape::Symbol {
                id: "yq-elevation".into(),
                a: Pt::new(80.0, 80.0),
                b: Pt::new(120.0, 110.0),
            },
            Style::default(),
        );
        app.auto_size_annotations_to_sheet();

        let t = app.annot.get(tid).unwrap();
        let expect_pt = 3.5 * 72.0 / 25.4;
        assert!(
            (t.style.font_size - expect_pt).abs() < 0.1,
            "A3 字高 {} 期望 {expect_pt}",
            t.style.font_size
        );
        let s = app.annot.get(sid).unwrap();
        let (_, bmax) = s.shape.bounds();
        let (bmin, _) = s.shape.bounds();
        let h = bmax.y - bmin.y;
        assert!(
            (h - 7.25 * 72.0 / 25.4).abs() < 0.3,
            "A3 标高符号高 {h}（期望 7.25mm）"
        );

        // 手动调整后再次打开（首次已规范化）：保留手动大小，不再自动改。
        {
            let t = app.annot.get_mut(tid).unwrap();
            t.style.font_size = 22.0;
        }
        app.page_dims = vec![(2384.0, 1684.0)]; // A1 图幅：推荐 5mm
        app.auto_size_annotations_to_sheet();
        let t = app.annot.get(tid).unwrap();
        assert!(
            (t.style.font_size - 22.0).abs() < 0.01,
            "第二次打开不应再改字号：{}",
            t.style.font_size
        );
    }

    mod more_a;
    mod more_b;
