//! 交互/渲染回归测试集（原 `main.rs` 里的 `mod dash_tests`，11.7 第四批搬出）。

    use kurisupdf::geometry;
    use super::*;
    use kurisupdf::annotations::LineStyle;
    use eframe::egui;

    fn tiny_dash_long_line() -> Vec<egui::Pos2> {
        vec![egui::pos2(0.0, 0.0), egui::pos2(4000.0, 0.0)]
    }

    #[test]
    fn gray_in_place_desaturates_and_keeps_alpha() {
        // 红、绿、白、半透明的黑
        let px = vec![
            egui::Color32::from_rgba_unmultiplied(200, 30, 30, 255),
            egui::Color32::from_rgba_unmultiplied(30, 200, 30, 255),
            egui::Color32::WHITE,
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 128),
        ];
        let mut img = egui::ColorImage::new([4, 1], px);
        gray_in_place(&mut img);
        let out: Vec<_> = img.pixels().to_vec();
        // 每个像素都变灰（R=G=B），alpha 原样
        for p in &out {
            assert_eq!(p.r(), p.g());
            assert_eq!(p.g(), p.b());
        }
        assert_eq!(out[0].a(), 255);
        assert_eq!(out[3].a(), 128);
        // 亮度 = (r*299 + g*587 + b*114)/1000 再压 245/255：
        // 红 (200,30,30) ≈ 76；绿 (30,200,30) ≈ 124。红更暗说明权重没接反。
        assert!(out[0].r() < 90, "红色应该更暗，实际 {}", out[0].r());
        assert!(out[1].r() > 110, "绿色应该更亮，实际 {}", out[1].r());
        assert!(out[1].r() > out[0].r() + 20);
        // 白色仍接近白
        assert!(out[2].r() > 240);
    }

    #[test]
    fn dash_segments_bounded_for_tiny_intervals() {
        // 线宽 0.5、缩放 0.2 时老代码的间隔约 0.4px；这里直接给最小参数
        let segs = dash_segments(&tiny_dash_long_line(), (0.8 * 1.0, 2.0 * 1.0 * 0.2), 600);
        assert!(segs.len() <= 600, "段数必须受预算约束，实际 {}", segs.len());
        assert!(segs.len() > 20, "点线仍应可见，实际 {}", segs.len());
    }

    /// 复刻旧实现的步进逻辑（f32、无预算），返回 (迭代次数, 到达位置)。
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

    /// 回归测试：旧实现里 f32 步进量小于该数量级的最小间隔时会原地踏步，
    /// 形成死循环（这就是「点线」假死的真正原因）。
    #[test]
    fn legacy_dash_algorithm_stalls_regression() {
        let cap = 2_000_000;
        let (it, t) = legacy_steps(1000.0, 0.8, 2.0, cap, 0.2);
        assert!(it >= cap, "旧实现应在 {t} 处卡死，实际迭代 {it} 次就结束了？");
        assert!(t < 10.0, "旧实现卡在很近的位置：{t}");
    }

    /// 新实现必须对超长单段也能在有限时间内结束，并且段数受预算约束。
    #[test]
    fn dash_segments_terminates_on_huge_segment() {
        let line = vec![egui::pos2(0.0, 0.0), egui::pos2(1_000_000.0, 0.0)];
        let t0 = std::time::Instant::now();
        let segs = dash_segments(&line, (0.8, 2.0), 600);
        let dt = t0.elapsed();
        assert_eq!(segs.len(), 600, "应画满预算后停止");
        assert!(dt.as_millis() < 200, "百万像素单段耗时 {:?}", dt);
        // 每段都必须有正长度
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
        // 极端参数下也必须在毫秒级返回（防止再次假死）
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

    /// 端到端：真跑一帧 egui，统计画布上的图元数量，确保不会爆炸。
    #[test]
    fn dotted_line_frame_shape_count_bounded() {
        let ctx = egui::Context::default();
        let dots = tiny_dash_long_line();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_dashed(ui.painter(), dots.clone(), 0.5, egui::Color32::RED, (0.8, 0.4));
        });
        let shapes = output.shapes.len();
        // 测试里没有渲染后端，需显式清掉纹理增量，否则 Drop 会 debug_assert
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

    /// 真实场景：整页尺寸的闭合点线多边形（多段、含长边）一帧的图元数量必须有界。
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

    /// 回归：指针停在浮动窗上时必须被识别为「在 egui 上」，
    /// 否则点属性面板会被当成点画布 → 取消选中 → 属性改动丢失。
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

        // 第 1 帧：建立窗口
        let mut out = ctx.run_ui(mk(egui::pos2(120.0, 120.0)), |ui| {
            egui::Window::new("w")
                .fixed_pos(egui::pos2(100.0, 100.0))
                .fixed_size(egui::vec2(300.0, 200.0))
                .show(ui.ctx(), |ui| {
                    ui.label("x");
                });
        });
        out.textures_delta.clear();

        // 第 2 帧：指针在窗口内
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

        // 第 3 帧：指针在画布空白处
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

    /// 构造一个不依赖 pdfium/窗口的 PdfApp，用于测试交互逻辑。
    fn test_app() -> PdfApp {
        PdfApp {
            pdfium: None,
            doc: None,
            rotation: 0,
            show_settings: false,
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
            editor_rect: None,
            menu_rect: None,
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
            save_path: None,
            save_dirty: None,
            pointer_pos: None,
            pointer_down: false,
            pick_list: None,
            pick_press: None,
            pick_hover: None,
            cursors: HandCursors::load(),
            status_time: None,
            props_more: false,
            props_slot: 0,
            text_editor: None,
            snap_frames: 0,
            textsel: textsel::TextSel::default(),
            chars_cache: HashMap::new(),
            pending_open: None,
            pending_open_queue: std::collections::VecDeque::new(),
            pending_view_reload: None,
            pending_replace_base: None,
            close_save_rx: None,
            export_rx: None,
            inbox_poll_at: None,
            compare: None,
            shortcuts: shortcuts::ShortcutMap::new(),
            show_keymap: false,
            key_capture: None,
            status: String::new(),
        }
    }

    /// 长度标注的两种制图写法：毫米取整不带单位 / 米一位小数带 m。
    /// （以前跟着"界面显示单位"走，选米时会算成 `L=5`）
    #[test]
    fn length_labels_follow_drafting_units() {
        let mut app = test_app();
        app.annot.scale.mm_per_pt = 1.0; // 1pt = 1mm
        app.annot.measure_unit = kurisupdf::annotations::MeasureUnit::Meter;
        let mut st = Style::default();
        // 12480pt = 12480mm = 12.48m
        assert_eq!(app.length_number(12480.0, &st), "12480");
        st.len_meters = true;
        assert_eq!(app.length_number(12480.0, &st), "12.5m");
    }

    /// 大框盖住小框：单击要能弹出候选列表（否则小的永远选不到），
    /// Alt+点击 要在这一叠里轮换。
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

        // 拖一下就移动，不当成"点选"，也就不弹列表
        app.pick_list = None;
        assert!(app.handle_annotation_input(avail, Some(at), true, false, true, false));
        let moved = at + egui::vec2(30.0, 0.0);
        app.handle_annotation_input(avail, Some(moved), false, false, true, false);
        app.handle_annotation_input(avail, Some(moved), false, false, false, true);
        assert!(app.pick_list.is_none(), "拖动不该弹候选列表");

        // Alt+点击：在整叠里轮换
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

    /// 双击结束折线时，第二下会再落一个点：结束时要把末尾那个重合点去掉。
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
            Shape::Polyline { points, bulges } => {
                assert_eq!(points.len(), 2, "末尾重合点应被去掉: {points:?}");
                assert!(bulges.len() <= points.len());
            }
            other => panic!("不是折线：{other:?}"),
        }
    }

    /// 12.6 交互修正：矩形/椭圆/线段/箭头改为两点点击（草稿跟随鼠标，第二次单击定终点）。
    #[test]
    fn two_click_shapes_start_then_confirm_on_second_click() {
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let p0 = egui::pos2(220.0, 220.0);
        let p1 = egui::pos2(380.0, 320.0);
        for tool in [Tool::Rect, Tool::Ellipse, Tool::Line, Tool::Arrow] {
            let mut app = test_app();
            app.annot.tool = tool;
            // 第一下：按下 + 原地松开 → 只定起点，不生成标注
            assert!(app.handle_annotation_input(avail, Some(p0), true, false, true, false));
            assert!(app.annot.draft.is_some(), "{tool:?} 按下后应有草稿");
            app.handle_annotation_input(avail, Some(p0), false, false, false, true);
            assert!(app.annot.draft.is_some(), "{tool:?} 单击松开后应保留草稿等第二下");
            assert!(app.annot.items.is_empty(), "{tool:?} 第一下不应直接成图");
            // 鼠标移动（没按键）→ 草稿第二点实时跟随
            app.handle_annotation_input(avail, Some(p1), false, false, false, false);
            let span = match &app.annot.draft.as_ref().unwrap().shape {
                Shape::Rect { a, b }
                | Shape::Ellipse { a, b }
                | Shape::Line { a, b, .. }
                | Shape::Arrow { a, b, .. } => a.dist(b),
                other => panic!("草稿形状不对：{other:?}"),
            };
            assert!(span > 50.0, "{tool:?} 移动后草稿应跟随指针，span={span}");
            // 第二下（同一点）不算确定，草稿仍然留着
            app.handle_annotation_input(avail, Some(p0), true, false, true, false);
            app.handle_annotation_input(avail, Some(p0), false, false, false, true);
            assert!(app.annot.draft.is_some(), "{tool:?} 同一点第二下应忽略");
            // 真正第二次单击 → 生成标注并切回选择工具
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

    /// 端到端回归：矩形工具「按下 → 拖动 → 松开」必须真的生成一个标注。
    /// （上一版因为指针门控写错，所有标注操作都被吞掉了。）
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

    /// 11.3：流式横条按 y 攒进暂存区，收齐后能覆盖整页。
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
        app.requested.insert(0, w);
        let mut y = 0;
        while y < total_h {
            let h = (total_h - y).min(80);
            let strip = egui::ColorImage::filled([w as usize, h as usize], egui::Color32::WHITE);
            app.apply_page_strip(&ctx, 0, w, y, total_h, strip);
            y += h;
        }
        let st = app.streaming_page.get(&0).expect("应攒出暂存页");
        assert!(st.strips.len() > 1, "长页应被分成多条");
        assert!(strips_cover(&st.strips, total_h), "横条应盖满整页");
        assert!(
            st.color.as_ref().is_some_and(|c| c.width() == w as usize && c.height() == total_h as usize),
            "当前页应攒出整页 CPU 像素（吸附/吸管用）"
        );
        // 有缺口时必须判覆盖失败
        let mut broken = st.strips.clone();
        broken.remove(1);
        assert!(!strips_cover(&broken, total_h), "缺一条不能算收齐");
    }

    /// 12.4：图章面板选好章后，点画布落下 /Stamp 图章并保持待盖章。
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

    /// 12.3：角度/半径/坐标三个点选式测量工具。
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

    /// 12.8：自定义快捷键映射生效（改完 ModeHand 后旧键不再切模式，新键生效）。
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

    /// 回归（用户报的「吸附端点失效」）：画图形时，吸附到已有顶点后按下，
    /// 那一下**不能被顶点手柄抢走**——否则点落不下去，反而把旧顶点拖走。
    #[test]
    fn drawing_tool_click_wins_over_vertex_handle() {
        let mut app = test_app();
        app.snap_enabled = true;
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 700.0));
        // 一条已有折线，端点在 (400,300)；并且**保持选中**（这才触发手柄）
        let id = app.annot.add(
            0,
            Shape::polyline(vec![Pt::new(400.0, 300.0), Pt::new(500.0, 300.0)]),
            Style::default(),
        );
        app.annot.select_only(id);
        app.annot.tool = Tool::Polyline;
        let avail = app.last_viewport;
        let before = app.annot.get(id).unwrap().shape.bounds();
        // 屏幕坐标：PDF(400,300) → (400, 792-300=492)，往上偏一点
        app.handle_annotation_input(avail, Some(egui::pos2(403.0, 489.0)), true, false, true, false);
        // 应该开始新草稿并吸到 (400,300)，而不是拖走旧顶点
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

    /// 建筑图库：选一个符号后点画布，必须生成 `Shape::Symbol` 标注（连续放）。
    #[test]
    fn placing_a_symbol_creates_symbol_annotation() {
        let mut app = test_app();
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        let Some(def) = app.symbols.all().first().cloned() else {
            return; // 图库空了就跳过
        };
        app.pending_symbol = Some(def.id.clone());
        app.annot.tool = Tool::Select;

        assert!(app.handle_annotation_input(
            avail,
            Some(egui::pos2(400.0, 300.0)),
            true,
            false,
            true,
            false
        ));
        assert_eq!(app.annot.items.len(), 1, "点一下就放一个符号");
        match &app.annot.items[0].shape {
            Shape::Symbol { id, a, b } => {
                assert_eq!(id, &def.id);
                assert!((b.x - a.x).abs() > 10.0, "放置框不该退化");
            }
            other => panic!("放出来的不是符号：{other:?}"),
        }
        // 连续放：再点一次又多一个
        app.handle_annotation_input(avail, Some(egui::pos2(500.0, 340.0)), true, false, true, false);
        assert_eq!(app.annot.items.len(), 2, "保持选中时可以连续放");
        // Esc 由快捷键处理；这里确认清除后不再落位
        app.pending_symbol = None;
        app.handle_annotation_input(avail, Some(egui::pos2(560.0, 380.0)), true, false, true, false);
        assert_eq!(app.annot.items.len(), 2, "取消后不该再落位");
    }

    /// 端到端回归：选中已有标注后，改样式必须落到标注上。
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

        // 选择工具下点中图形 → 同步样式到面板
        app.annot.tool = Tool::Select;
        app.handle_annotation_input(avail, Some(egui::pos2(300.0, 270.0)), true, false, true, false);
        assert_eq!(app.annot.selected, Some(id));

        // 属性窗里改描边 + 填充
        app.annot.style.stroke = [1, 2, 3];
        app.annot.style.fill = Some([9, 8, 7]);
        app.annot.apply_style_to_selected();

        let a = app.annot.get(id).unwrap();
        assert_eq!(a.style.stroke, [1, 2, 3], "描边改动应落到标注上");
        assert_eq!(a.style.fill, Some([9, 8, 7]), "填充改动应落到标注上");
    }

    /// 回归：拖动图形要跟手，且指针拖出画布再回来不能跳。
    #[test]
    fn dragging_shape_follows_pointer_without_jumps() {
        let mut app = test_app();
        app.annot.tool = Tool::Rect;
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));

        // 画一个矩形：PDF (100,600)-(200,700) → 屏幕 (200,192)-(300,292)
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

        // 按下矩形中心并向下拖 5 帧，每帧 10px
        app.annot.tool = Tool::Select;
        let mut y = 242.0;
        app.handle_annotation_input(avail, Some(egui::pos2(250.0, y)), true, false, true, false);
        for _ in 0..5 {
            y += 10.0;
            app.handle_annotation_input(avail, Some(egui::pos2(250.0, y)), false, false, true, false);
        }
        let moved = center(&app);
        // 屏幕下移 50px = PDF y 减少 50
        assert!(
            (start.1 - moved.1 - 50.0).abs() < 0.5,
            "拖动应跟手：Δy={}",
            start.1 - moved.1
        );

        // 拖出画布（远超底部）→ 被夹在画布边缘，不应该继续飞
        app.handle_annotation_input(avail, Some(egui::pos2(250.0, 5000.0)), false, false, true, false);
        let edge = center(&app);
        assert!(edge.1 < moved.1, "拖出画布时应继续跟到边缘");

        // 指针从边缘（700）回到 300：图形应连续地跟着回移 400，而不是跳到别处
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

    /// 手型模式下点击画布不应该产生标注
    #[test]
    fn hand_tool_does_not_draw() {
        let app = test_app();
        assert_eq!(app.annot.tool, Tool::Select);
        // 手型模式下 viewer 根本不会调用 handle_annotation_input；
        // 这里验证工具本身不带绘制语义
        assert!(!Tool::Hand.uses_page_annotation());
        assert!(!Tool::TextSelect.uses_page_annotation());
        assert!(Tool::Rect.uses_page_annotation());
        assert!(Tool::Select.uses_page_annotation());
    }

    fn sel_app() -> PdfApp {
        let mut app = test_app();
        app.annot.tool = Tool::TextSelect;
        // 两个假字符，覆盖 PDF (99..101, 691..693) 和 (109..111, 691..693)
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

    /// 剪贴板是全局资源，测试之间要串行
    static CLIP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 选完文字（松开鼠标）要真的进系统剪贴板
    #[test]
    fn text_selection_copies_on_release() {
        let _guard = CLIP_LOCK.lock().unwrap();
        // **先**把用户原来的剪贴板内容存下来（后面要原样还回去）
        let prev = clipboard::get_text();
        // 屏幕锁定/被独占时系统剪贴板不可访问（连 PowerShell 都失败）：
        // 这是环境不可用，跳过而不是误报失败
        if !clipboard::set_text("SENTINEL") {
            eprintln!("跳过：系统剪贴板当前不可访问");
            return;
        }
        let ctx = egui::Context::default();
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));

        let mut out = ctx.run_ui(egui::RawInput::default(), |_ui| {
            let mut app = sel_app();
            // 按下：选中 A
            app.handle_text_select(avail, Some(egui::pos2(200.0, 200.0)), true, true, false);
            // 拖动：扩到 B
            app.handle_text_select(avail, Some(egui::pos2(210.0, 200.0)), false, true, false);
            // 松开：应当自动复制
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

    /// Ctrl+C 也能复制
    #[test]
    fn ctrl_c_copies_selection() {
        let _guard = CLIP_LOCK.lock().unwrap();
        // **先**把用户原来的剪贴板内容存下来（后面要原样还回去）
        let prev = clipboard::get_text();
        // 屏幕锁定/被独占时系统剪贴板不可访问（连 PowerShell 都失败）：
        // 这是环境不可用，跳过而不是误报失败
        if !clipboard::set_text("SENTINEL") {
            eprintln!("跳过：系统剪贴板当前不可访问");
            return;
        }

        let ctx = egui::Context::default();
        let mut modifiers = egui::Modifiers::default();
        modifiers.command = true;
        modifiers.ctrl = true;
        let mut raw = egui::RawInput::default();
        // egui 只从 ModifiersChanged 更新修饰键状态（Key 事件里带的不算）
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

    /// 端到端：真窗口流程（pdfium 从临时镜像读图）——插入空白页后
    /// 页面数要立刻 +1，且新页能被 pdfium 渲染出来。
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
        // 拿不到锁会推迟到下一帧：测试里循环重试（和真 UI 的 pending_open 一样）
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
        // 工作副本是延迟创建的：只是看的时候不该花几百毫秒去解析整份 PDF
        assert!(app.working.is_none(), "打开时不该建工作副本");
        app.page_index = 0;
        app.insert_blank_page(&ctx);
        assert!(app.working.is_some(), "真正改页面时才建工作副本");
        // 页面编辑后的视图重载也可能因后台渲染占锁而推迟：同样等到它完成
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.page_count != pages + 1 {
            if let Some((p, pw)) = app.pending_view_reload.take() {
                app.load_view_from(&p, pw.as_deref(), &ctx);
            }
            if app.page_count == pages + 1 {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "等视图重载超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // 视图已经按新文档重建（来自临时镜像）
        assert_eq!(app.page_count, pages + 1, "插入后页数要 +1");
        assert_eq!(app.page_dims.len(), pages + 1);
        // pdfium 真的能渲染新插入的那一页
        let doc = app.doc.as_ref().unwrap();
        let page = doc.pages().get(1).unwrap();
        let cfg = PdfRenderConfig::new().set_target_width(200);
        assert!(page.render_with_config(&cfg).is_ok(), "新页应该能渲染");
        // 原文件依然没动
        assert_eq!(std::fs::read(&work).unwrap(), before);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 主线程拿不到 PDFium 锁时，打开文件必须立即返回并排队，
    /// 不能在 UI 线程死等（慢机上后台渲染/缩略图一占就是几秒到几十秒）。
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
        app.load_view_from(std::path::Path::new("does-not-exist.pdf"), None, &ctx);
        let took = start.elapsed();
        drop(held);
        assert!(took < std::time::Duration::from_millis(200), "不应阻塞：{took:?}");
        assert!(app.pending_view_reload.is_some(), "应该排队等下一帧");
    }

    /// 整页纹理缺席（低内存被淘汰/还没出图）但区域图盖住了时，
    /// 放大镜仍然要画出来，不能因为 page_textures 里没这一页就直接 return。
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
            0,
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

    /// 真的能键盘输入：把文字喂给 egui 事件流，编辑框要收进去；
    /// 然后在画布上点一下，内容必须落到标注上（"文字没法输入"的完整回归）。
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

        // 点画布 = 确定
        app.handle_annotation_input(avail, Some(egui::pos2(700.0, 700.0)), true, false, true, false);
        assert!(app.text_editor.is_none(), "点画布后编辑框应关闭");
        let text = app
            .annot
            .get(id)
            .and_then(|a| a.shape.text().cloned())
            .unwrap_or_default();
        assert!(text.contains("ABC"), "点画布应把内容写进标注，实际 {text:?}");
    }

    /// 标签的引线端点（anchor）要能被拖走，且文字框不动。
    #[test]
    fn label_leader_endpoint_is_draggable() {
        let mut app = test_app();
        app.annot.tool = Tool::Label;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        app.handle_annotation_input(avail, Some(egui::pos2(320.0, 260.0)), true, false, true, false);
        let id = app.annot.selected.expect("应有新标签");
        // 先结束文字编辑（放置后会自动打开编辑框）
        app.handle_annotation_input(avail, Some(egui::pos2(800.0, 800.0)), true, false, true, false);
        app.annot.selected = Some(id);
        let (pos0, anchor0) = match &app.annot.get(id).unwrap().shape {
            Shape::Label { pos, anchor, .. } => (*pos, *anchor),
            _ => unreachable!(),
        };
        let start = app.pdf_to_screen(0, anchor0, avail).unwrap();
        let target = start + egui::vec2(40.0, 30.0);

        // 按下 → 拖动 → 松开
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

    /// 拖旋转手柄：标注真的转起来了，转完还能命中到新位置。
    #[test]
    fn dragging_rotation_handle_turns_annotation() {
        let mut app = test_app();
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        // 放一个矩形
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
        // 转完之后点在旋转后的矩形里能选中，在原来的位置选不中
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
        // 原来矩形的右边缘 (290,150)：转 90° 后跑出去了
        assert_eq!(app2.annot.hit_test(0, Pt::new(290.0, 150.0), 0.5), None);
        assert_eq!(id2, app2.annot.items[0].id);
    }

    /// 尺寸数字：mm 下不带单位、去掉多余的小数零。
    #[test]
    fn dimension_text_follows_drafting_habit() {
        let mut app = test_app();
        app.annot.scale.mm_per_pt = 1.0; // 1pt = 1mm，方便验算
        let mut style = Style::default();
        style.decimals = 1;
        assert_eq!(app.dimension_text(1500.0, &style), "1500");
        assert_eq!(app.dimension_text(65.5, &style), "65.5");
        // 不是毫米时保留单位，避免歧义
        app.annot.measure_unit = annotations::MeasureUnit::Meter;
        // 1pt = 1000mm = 1m，所以 1500pt = 1500m
        app.annot.scale.mm_per_pt = 1000.0;
        assert_eq!(app.dimension_text(1500.0, &style), "1500 m");
        app.annot.scale.mm_per_pt = 1000.0 / 1000.0; // 1pt = 1m 的千分之一 → 1.5 m
        assert_eq!(app.dimension_text(1500.0, &style), "1.5 m");
    }

    /// 选中的文字按行合并成矩形，去掉行尾空白。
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
        // 第一行去掉行尾空格，右边界到 B 的右边
        assert!((rows[0].2 - 22.0).abs() < 0.01, "{rows:?}");
        assert!((rows[1].1 - 80.0).abs() < 0.01, "{rows:?}");
    }

    /// 高亮标注真的能在页面上画出来（不 panic）且能被选中。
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

    /// 面积文字可以拖到别处（位置可调）。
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
        // 点在文字上按下
        app.handle_annotation_input(avail, Some(center), true, false, true, false);
        assert!(
            matches!(app.drag.as_ref().map(|d| &d.kind), Some(DragKind::LabelMove { .. })),
            "应抓起面积文字"
        );
        let target = center + egui::vec2(60.0, 40.0);
        app.handle_annotation_input(avail, Some(target), false, false, true, false);
        app.handle_annotation_input(avail, Some(target), false, false, false, true);
        let off = app.annot.get(id).unwrap().label_off;
        // PDF 的 y 向上，屏幕往下拖 → PDF 的 y 变小
        assert!(off.x > 5.0 && off.y < -5.0, "偏移量应被记录：{off:?}");
    }

    /// 快捷键总表要能被搜索面板正确渲染：分组非空、名字不重复、关键绑定都在。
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
        // 关键绑定不能在文档里写错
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
        // 标注旋转不提供快捷键
        // 标注旋转只用手柄/属性面板，不设快捷键
        assert!(
            !KEYMAP
                .iter()
                .flat_map(|(_, items)| items.iter())
                .any(|(n, _)| n.contains("旋转标注") || n.contains("旋转选中")),
            "标注旋转不该有快捷键"
        );
    }

    /// G / H / F = 三种浏览模式的快捷键。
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
            // egui 的修饰键来自 ModifiersChanged 事件，不是 Key 事件里的字段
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

    /// 工具栏里不再有云线工具，云线改成线型。
    #[test]
    fn cloud_is_a_line_style_not_a_tool() {
        assert!(
            !ORDINARY_TOOLS.iter().any(|(_, icon, _)| *icon == "cloud"),
            "工具栏不应再有云线按钮"
        );
        assert_eq!(annotations::Tool::ALL.len(), 19);
        assert!(annotations::LineStyle::ALL.contains(&LineStyle::Cloud));
        assert_eq!(LineStyle::Cloud.label(), "云线");
        // 线型能存盘再读回来
        assert_eq!(LineStyle::from_index(LineStyle::Cloud.as_index()), LineStyle::Cloud);
    }

    /// 云线只是画法不同：命中检测仍按矩形算。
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

    /// 关窗口提示：已保存过就不再问；有没保存的标注改动 / 页面改动才问。
    #[test]
    fn adding_annotations_makes_close_ask_to_save() {
        // 没打开文档：不问
        assert!(!needs_close_confirm(false, false, false));
        // 什么都没改：不问
        assert!(!needs_close_confirm(true, false, false));
        // 有没保存的标注改动
        assert!(needs_close_confirm(true, true, false));
        // 只有页面改动
        assert!(needs_close_confirm(true, false, true));

        // 端到端：真打开 PDF → 加标注 → 未保存 → 保存后不再问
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
        // 侧车路径存在（正常打开文件时一定有）
        app.save_path = Some(
            std::env::temp_dir().join(format!("kurisupdf_close_{}.kurisu.json", std::process::id())),
        );
        // 和打开文档时一样：当前标注就是已保存状态
        app.saved_hash = app.annot.user_hash();
        assert!(!app.any_unsaved(), "刚打开不该问");

        // 懒加载的 PDF 自带标注（翻页时才读）不能算"未保存"：
        // 加一条 from_pdf 的标注，哈希不变 → 仍然不问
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

        // 存过侧车（自动保存就是这一步）→ 不再问
        app.saved_hash = app.annot.user_hash();
        assert!(!app.any_unsaved(), "保存过就不该再问");

        // 再改一次用户自己的标注 → 又要问
        if let Some(a) = app.annot.items.iter_mut().find(|a| !a.from_pdf) {
            a.style.stroke = [1, 2, 3];
        }
        assert!(app.any_unsaved(), "改了之后又要问");
    }

    /// 比例尺的两种方式：直接选图纸比例 / 在图上量取。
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

        // 选一个标准比例 → mm/pt 与说明都要跟着变
        let mut app = test_app();
        app.apply_scale_ratio(100.0);
        assert!((app.annot.scale.mm_per_pt - 25.4 / 72.0 * 100.0).abs() < 1e-4);
        assert!(app.annot.scale.desc.contains("1:100"), "{}", app.annot.scale.desc);
        assert!(matches!(app.scale_mode, ScaleMode::Pick));
        // 标准比例表里都是常用值
        assert!(STANDARD_SCALES.contains(&100.0));
        assert!(STANDARD_SCALES.len() >= 15);
    }

    /// 标定比例尺：点尺寸标注的端点要吸得住。
    ///
    /// 尺寸线离被测点偏了一个 `gap`，图上没有可见标记落在 a/b 上，
    /// 所以顶点容差给到 12 屏幕像素——手抖也不会漏。
    #[test]
    fn calibrate_snaps_to_dimension_endpoints() {
        let mut app = test_app();
        app.page_dims = vec![(800.0, 600.0)];
        app.scale = 1.0; // 1 屏幕像素 = 1pt，容差就是 12pt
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
        // 端点附近 10pt 内：吸到端点**本身**（不是偏了 gap 的尺寸线）
        let (p, hint) = app.snap_point(0, Pt::new(105.0, 108.0), None);
        assert!((p.x - 100.0).abs() < 1e-3 && (p.y - 100.0).abs() < 1e-3, "{p:?}");
        assert!(hint.is_some(), "吸上了要给提示");
        // 第二个端点 likewise
        let (p2, _) = app.snap_point(0, Pt::new(294.0, 104.0), None);
        assert!((p2.x - 300.0).abs() < 1e-3, "{p2:?}");
        // 超过容差就不吸（这里没有页面位图，只可能吸到顶点）
        let (p3, h3) = app.snap_point(0, Pt::new(160.0, 160.0), None);
        assert!((p3.x - 160.0).abs() < 1e-3 && h3.is_none(), "{p3:?}");
    }

    /// 标定时把尺寸标注的两个端点画出来（不然图上根本没有标记可点）。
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

    /// 放大镜的 uv 必须和页面网格一致（v 由 PDF 的 y 向上翻成图像向下）。
    #[test]
    fn loupe_uv_matches_the_page_mapping() {
        let (w, h) = (600.0f32, 800.0f32);
        // 页面正中
        let r = loupe_uv(Pt::new(300.0, 400.0), 20.0, w, h);
        assert!((r.center().x - 0.5).abs() < 1e-4);
        assert!((r.center().y - 0.5).abs() < 1e-4);
        assert!((r.width() - 20.0 / w).abs() < 1e-4);
        // 靠上（PDF 的 y 大）→ v 小
        let top = loupe_uv(Pt::new(300.0, 780.0), 20.0, w, h);
        assert!(top.center().y < 0.1, "{:?}", top);
        // 靠下（PDF 的 y 小）→ v 大
        let bot = loupe_uv(Pt::new(300.0, 20.0), 20.0, w, h);
        assert!(bot.center().y > 0.9, "{:?}", bot);
        // 永远 min < max，且不越界
        for y in [-50.0f32, 0.0, 400.0, 800.0, 900.0] {
            let r = loupe_uv(Pt::new(0.0, y), 60.0, w, h);
            assert!(r.min.x >= 0.0 && r.max.x <= 1.0 && r.min.y <= r.max.y);
        }
    }

    /// 放大镜里的十字相对光标：向右/向下为正，PDF 的 y 要翻成屏幕的 y。
    #[test]
    fn loupe_cross_offset_follows_screen_coordinates() {
        // 图心在 (raw+target)/2，所以落点只偏**一半**：2pt → 1pt → ×6 = 6px
        let off = loupe_cross_offset(Pt::new(10.0, 10.0), Pt::new(12.0, 13.0), 1.0, 6.0);
        assert!((off.x - 6.0).abs() < 1e-4, "{off:?}");
        assert!((off.y + 9.0).abs() < 1e-4, "{off:?}"); // PDF y 大 → 屏幕向上
        // 没吸附时十字在正中
        let z = loupe_cross_offset(Pt::new(5.0, 5.0), Pt::new(5.0, 5.0), 2.0, 6.0);
        assert_eq!((z.x, z.y), (0.0, 0.0));
    }

    /// 属性面板的高度估算要跟着行数走（多一行控件不加高度就会画到框外）。
    #[test]
    fn props_panel_height_tracks_extra_rows() {
        let base = props_panel_height(false, false, false, false);
        assert_eq!(base, 168.0, "3 行样式 + 图层行 + 底部图标行");
        assert_eq!(props_panel_height(false, false, true, false), 198.0, "更多");
        // 文字 + 更多：多两行（细体/边框、行距）
        assert_eq!(
            props_panel_height(true, false, true, false),
            198.0 + 26.0 + 44.0,
            "文字/标签行 + 更多两行"
        );
        assert_eq!(props_panel_height(true, false, false, false) - base, 26.0, "文字/标签行");
        assert_eq!(props_panel_height(false, false, false, true) - base, 20.0, "只读/多选小字");
        assert_eq!(props_panel_height(false, true, false, false) - base, 30.0, "节点编辑行");
        // 折线选中时最高：三行样式 + 显示长度 + 节点编辑 + 底部图标
        let poly = props_panel_height(false, true, false, false);
        assert!(poly > base, "折线要更高：{poly} vs {base}");
    }

    /// 端到端：折线选中时，属性面板里必须**看得见**节点编辑命令（文字按钮），
    /// 而且面板实际高度不能超过估算高度（否则会画到背景框外）。
    #[test]
    fn props_panel_shows_node_editing_commands() {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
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
        // 指针落在画布上，否则面板会自动隐藏
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 780.0),
        ));
        raw.events.push(egui::Event::PointerMoved(egui::pos2(400.0, 420.0)));

        let mut found: Vec<String> = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                app.props_window(ui.ctx());
            });
            let mut v = Vec::new();
            for c in &out.shapes {
                texts(&c.shape, &mut v);
            }
            found = v;
            out.textures_delta.clear();
        }
        for want in ["节点", "插点", "删点", "成弧"] {
            assert!(
                found.iter().any(|t| t == want),
                "属性面板里没有「{want}」，实际有：{found:?}"
            );
        }
        let h = app.props_rect.expect("面板应该显示出来了").height();
        let est = props_panel_height(false, true, false, false);
        assert!(h <= est + 2.0, "实际 {h} 超过估算 {est}（会画到框外）");
    }

    /// 文字/标签的「更多」里要有行距，而且面板高度得跟着长。
    #[test]
    fn text_more_panel_shows_line_spacing() {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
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
        let id = app.annot.add(
            0,
            Shape::Text {
                pos: Pt::new(200.0, 300.0),
                text: "第一行\n第二行".into(),
            },
            Style::default(),
        );
        app.annot.selected = Some(id);
        app.props_more = true;

        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 780.0),
        ));
        raw.events.push(egui::Event::PointerMoved(egui::pos2(400.0, 420.0)));

        let mut found: Vec<String> = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                app.props_window(ui.ctx());
            });
            let mut v = Vec::new();
            for c in &out.shapes {
                texts(&c.shape, &mut v);
            }
            found = v;
            out.textures_delta.clear();
        }
        for want in ["B", "I", "№", "U", "行距"] {
            assert!(
                found.iter().any(|t| t == want),
                "文字属性面板里没有「{want}」，实际有：{found:?}"
            );
        }
        let h = app.props_rect.expect("面板应该显示出来了").height();
        let est = props_panel_height(true, false, true, false);
        assert!(h <= est + 2.0, "实际 {h} 超过估算 {est}（会画到框外）");
    }

    /// 按参考点缩放：三下点完，图片宽度正好等于两点距离，基点不动。
    #[test]
    fn scale_ref_three_clicks_resize_the_image() {
        let mut app = test_app();
        app.page_dims = vec![(800.0, 600.0)];
        let id = app.annot.add(
            0,
            Shape::Image {
                asset: "abc0123456789def".into(),
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 260.0),
            },
            Style::default(),
        );
        app.begin_scale_ref(id);
        // 基点：图片左下角 —— 缩放后这个点必须原地不动
        app.scale_ref_click(0, Pt::new(100.0, 100.0));
        app.scale_ref_click(0, Pt::new(0.0, 500.0));
        // 参考点 1→2 相距 400：图片宽度从 200 变成 400（2 倍）
        app.scale_ref_click(0, Pt::new(400.0, 500.0));

        assert!(app.scale_ref.is_none(), "第三下之后应该退出取点");
        let (a, b) = match &app.annot.get(id).unwrap().shape {
            Shape::Image { a, b, .. } => (*a, *b),
            other => panic!("形状变了：{other:?}"),
        };
        assert!((b.x - a.x - 400.0).abs() < 1e-3, "宽度应等于参考距离：{}", b.x - a.x);
        assert!((b.y - a.y - 320.0).abs() < 1e-3, "高度按同一比例：{}", b.y - a.y);
        assert!((a.x - 100.0).abs() < 1e-3 && (a.y - 100.0).abs() < 1e-3, "基点不能动");
        // 撤销要能回退整次缩放
        app.annot.undo();
        let (a2, b2) = match &app.annot.get(id).unwrap().shape {
            Shape::Image { a, b, .. } => (*a, *b),
            other => panic!("形状变了：{other:?}"),
        };
        assert!(((b2.x - a2.x) - 200.0).abs() < 1e-3, "撤销后回到原宽");
    }

    /// 取点中途 Esc：图片不动，只退出取点。
    #[test]
    fn cancelling_scale_ref_leaves_the_image_alone() {
        let mut app = test_app();
        app.page_dims = vec![(800.0, 600.0)];
        let id = app.annot.add(
            0,
            Shape::Image {
                asset: "abc0123456789def".into(),
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 260.0),
            },
            Style::default(),
        );
        app.begin_scale_ref(id);
        app.scale_ref_click(0, Pt::new(100.0, 100.0));
        app.scale_ref = None; // Esc 走的就是这一句
        let (a, b) = match &app.annot.get(id).unwrap().shape {
            Shape::Image { a, b, .. } => (*a, *b),
            other => panic!("形状变了：{other:?}"),
        };
        assert!((b.x - a.x - 200.0).abs() < 1e-3);
        assert!((a.x - 100.0).abs() < 1e-3);
    }

    /// 参考点重合（距离 0）要拒绝，不能把图片缩成一条线。
    #[test]
    fn zero_length_reference_is_rejected() {
        let mut app = test_app();
        app.page_dims = vec![(800.0, 600.0)];
        let id = app.annot.add(
            0,
            Shape::Image {
                asset: "abc0123456789def".into(),
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 260.0),
            },
            Style::default(),
        );
        app.begin_scale_ref(id);
        app.scale_ref_click(0, Pt::new(100.0, 100.0));
        app.scale_ref_click(0, Pt::new(200.0, 300.0));
        app.scale_ref_click(0, Pt::new(200.0, 300.0));
        let (a, b) = match &app.annot.get(id).unwrap().shape {
            Shape::Image { a, b, .. } => (*a, *b),
            other => panic!("形状变了：{other:?}"),
        };
        assert!((b.x - a.x - 200.0).abs() < 1e-3, "距离为 0 时不该改尺寸");
        assert!(app.scale_ref.is_none(), "但也要退出取点，别卡住");
    }

    // ---- 离屏光栅化：不开窗口、不用显卡驱动 ----

    /// 跑几帧界面，把最后一帧光栅化成图片。
    ///
    /// 用 `softrender`（纯 CPU）而不是真窗口：不打扰用户，也不依赖驱动。
    /// 跑 3 帧是为了让字体图集、主题、面板位置都稳定下来。
    fn offscreen(size: [f32; 2], mut draw: impl FnMut(&mut egui::Ui)) -> kurisupdf::softrender::Canvas {
        let ctx = egui::Context::default();
        fonts::setup_chinese_fonts(&ctx);
        let mut tex = kurisupdf::softrender::Textures::new();
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0], size[1]),
        ));
        let mut canvas = None;
        for _ in 0..3 {
            let mut out = ctx.run_ui(raw.clone(), |ui| draw(ui));
            canvas = Some(kurisupdf::softrender::render(&ctx, &out, &mut tex, 2));
            out.textures_delta.clear();
        }
        canvas.expect("至少要跑一帧")
    }

    /// 给离屏测试造一个属性面板环境（不打开 PDF，只测界面）。
    fn props_demo_app(shape: Shape) -> PdfApp {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(440.0, 460.0));
        app.pointer_pos = Some(egui::pos2(220.0, 230.0));
        let id = app.annot.add(0, shape, Style::default());
        app.annot.selected = Some(id);
        app
    }

    /// 面板矩形里"内容最靠下的一行"（比较两种面板的高度）。
    fn content_bottom(img: &image::RgbaImage, rect: egui::Rect) -> u32 {
        let (x0, y0) = (rect.left().max(0.0) as u32, rect.top().max(0.0) as u32);
        let (x1, y1) = (
            (rect.right() as u32).min(img.width()),
            (rect.bottom() as u32).min(img.height()),
        );
        let base = img.get_pixel(x0 + 6, y0 + 6);
        let mut bottom = y0;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = img.get_pixel(x, y);
                let d = (p[0] as i32 - base[0] as i32).abs()
                    + (p[1] as i32 - base[1] as i32).abs()
                    + (p[2] as i32 - base[2] as i32).abs();
                if d > 24 {
                    bottom = bottom.max(y);
                    break;
                }
            }
        }
        bottom
    }

    /// 折线选中时，属性面板必须真的多画出「节点 插点 删点 成弧」那一行。
    ///
    /// 纯 CPU 离屏渲染：不开窗口、不抢焦点、不需要显卡。
    #[test]
    fn offscreen_node_row_is_really_painted() {
        let mut poly_app = props_demo_app(Shape::polyline(vec![
            Pt::new(150.0, 220.0),
            Pt::new(360.0, 260.0),
            Pt::new(250.0, 320.0),
        ]));
        let mut rect_app = props_demo_app(Shape::Rect {
            a: Pt::new(160.0, 220.0),
            b: Pt::new(300.0, 300.0),
        });
        let poly = offscreen([440.0, 460.0], |ui| poly_app.props_window(ui.ctx())).image();
        let rect = offscreen([440.0, 460.0], |ui| rect_app.props_window(ui.ctx())).image();

        // 真的画了东西
        let distinct = poly
            .pixels()
            .map(|p| [p[0], p[1], p[2]])
            .collect::<std::collections::HashSet<_>>();
        assert!(distinct.len() > 60, "面板几乎没画东西：{} 种颜色", distinct.len());

        let poly_rect = poly_app.props_rect.expect("折线面板没显示");
        let rect_rect = rect_app.props_rect.expect("矩形面板没显示");
        let pb = content_bottom(&poly, poly_rect);
        let rb = content_bottom(&rect, rect_rect);
        assert!(
            pb >= rb + 15,
            "折线面板应该多出节点编辑那一行：垫底 {pb} vs 矩形 {rb}"
        );
        if std::env::var("KURISU_KITTEST_OUT").is_ok() {
            std::fs::create_dir_all("target/offscreen").ok();
            poly.save("target/offscreen/props_polyline.png").ok();
            rect.save("target/offscreen/props_rect.png").ok();
        }
    }

    /// 整个界面（工具栏 + 画布 + 面板）都要能离屏渲染。
    #[test]
    fn offscreen_full_ui_renders() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        // test_app 默认深色，这里验浅栗色主题
        app.theme_dark = false;
        app.theme_applied = None;
        app.pointer_pos = Some(egui::pos2(300.0, 300.0));
        let img = offscreen([900.0, 620.0], |ui| app.ui_impl(ui)).image();
        assert_eq!((img.width(), img.height()), (900, 620));
        let distinct = img
            .pixels()
            .map(|p| [p[0], p[1], p[2]])
            .collect::<std::collections::HashSet<_>>();
        assert!(distinct.len() > 100, "界面没画出来：{} 种颜色", distinct.len());
        // 工具栏区域的底色应该是浅栗色系（不是纯白/纯黑）
        let bar = img.get_pixel(400, 12);
        assert!(
            bar[0] > 150 && bar[2] < bar[0],
            "工具栏底色不对：{bar:?}"
        );
        if std::env::var("KURISU_KITTEST_OUT").is_ok() {
            std::fs::create_dir_all("target/offscreen").ok();
            img.save("target/offscreen/full_ui.png").ok();
        }
    }

    /// 没有位图时画"渲染中"转圈：页面太小就不画，够大就有东西。
    #[test]
    fn rendering_hint_respects_room() {
        let app = test_app();
        let avail = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let draw = |rect: egui::Rect| {
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let p = ui.painter().with_clip_rect(avail);
                app.paint_rendering_hint(&p, rect);
            });
            let n = out.shapes.len();
            out.textures_delta.clear();
            n
        };
        let tiny = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(50.0, 50.0));
        assert_eq!(draw(tiny), 0, "页面太小时不该画提示");
        let big = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(600.0, 400.0));
        assert!(draw(big) >= 3, "大页面要画出转圈 + 文字");
        // 整页比视口大时，提示要落在看得见的那部分
        let huge = egui::Rect::from_min_size(egui::pos2(-400.0, -2000.0), egui::vec2(1684.0, 2384.0));
        assert!(draw(huge) >= 3, "超大页面也要画（画在可见部分）");
    }

    /// 放大到很深时，请求的位图要有限制（否则一张几百 MB、渲好几秒）。
    #[test]
    fn render_width_is_capped() {
        let mut app = test_app();
        // 一个 1000 宽（页面区）的窗口：整页图最多渲到屏幕的两倍 = 2000px
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 800.0));
        app.page_dims = vec![(1684.0, 2384.0)]; // A1，长宽比 1.415
        app.scale = 1.0;
        assert_eq!(app.page_width_px(0), 1684, "正常缩放不裁");

        // 1200%：想要 20208px。先被"总像素"和"绝对宽度"压，再被**屏幕两倍**压到 2000
        app.scale = 12.0;
        let w = app.page_width_px(0) as f32;
        assert!(w < 20208.0, "不能真按 1200% 整页渲：{w}");
        assert_eq!(w, 2000.0, "整页图不该超过屏幕的两倍（多出来的分辨率显示不出来）");
        let h = app.page_height_px(0);
        assert!(w * h <= max_render_pixels() * 1.02, "总像素超上限：{w}x{h}");
        // 长宽比必须和页面一致（否则画出来会变形）
        assert!((h / w - 2384.0 / 1684.0).abs() < 0.01, "长宽比变了：{w}x{h}");

        // 窗口很宽时，"屏幕两倍"就不再是瓶颈，回到总像素/绝对宽度的上限
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(5000.0, 3000.0));
        let w = app.page_width_px(0) as f32;
        assert!(w < 20208.0 && w <= 8000.0, "绝对宽度上限也生效：{w}");

        // 很窄很长的页面：总像素上限才是真正起作用的那条
        app.page_dims = vec![(100.0, 5000.0)];
        app.scale = 32.0;
        let w = app.page_width_px(0) as f32;
        assert!(w <= 8000.0, "绝对宽度上限：{w}");
        assert!(
            w * app.page_height_px(0) as f32 <= max_render_pixels() * 1.02,
            "总像素上限：{w}"
        );
    }

    /// 缩放时不能把已画好的位图清掉：清了就只剩白底，"过了很久还没有清晰结果"。
    #[test]
    fn zooming_keeps_the_old_bitmap_as_backdrop() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.dims_known = vec![true];
        let img = egui::ColorImage::filled([400, 566], egui::Color32::WHITE);
        let tex = ctx.load_texture("p", img, egui::TextureOptions::LINEAR);
        app.page_textures.insert(
            0,
            PageTex::single(tex, 400, 566, None),
        );
        app.zoom_at(9.0, Some(egui::pos2(400.0, 300.0)), egui::pos2(220.0, 125.0));
        assert!(app.scale > 8.0, "应该放大到 900% 附近：{}", app.scale);
        assert!(
            app.page_textures.contains_key(&0),
            "缩放把位图清掉了——用户会看到一片白，等很久"
        );
    }

    /// 区域渲染用不了时，必须退回整页渲染（否则永远停在糊的状态）。
    #[test]
    fn deep_zoom_falls_back_when_region_render_is_unavailable() {
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.dims_known = vec![true];
        app.scale = 9.0;
        assert!(app.deep_zoom(0));
        app.region_unavailable = true;
        assert!(!app.deep_zoom(0), "区域渲染不可用时不该再算深度放大");
    }

    /// 放大以后必须重新渲染区域图：已有那块"更大、但每点像素更少"的图不能拿来顶。
    ///
    /// 回归用例：旧实现比较的是纹理总宽度（≈视口宽度，与缩放无关），
    /// 于是第一块区域图出来之后就再也不请求了——用户看到的"放大到某一档就不重绘"。
    #[test]
    fn deeper_zoom_asks_for_a_sharper_region() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.dims_known = vec![true];
        app.page_count = 1;
        app.doc_path = Some(std::path::PathBuf::from("dummy.pdf"));
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 760.0));
        let avail = egui::Rect::from_min_size(egui::pos2(200.0, 120.0), egui::vec2(1000.0, 760.0));

        // 先来一块"覆盖整页、但只有 0.5 像素/点"的区域图（相当于 400% 时渲的）
        let img = egui::ColorImage::filled([64, 64], egui::Color32::WHITE);
        let tex = ctx.load_texture("region-old", img, egui::TextureOptions::LINEAR);
        app.region_tex.insert(
            0,
            RegionTex {
                region: Region {
                    x: 0.0,
                    y: 0.0,
                    w: 1684.0,
                    h: 2384.0,
                },
                width_px: 842,
                tex,
                color: None,
            },
        );

        // 放大到 1200%：屏幕像素/点 变成 ~0.59，旧图只有 0.5 —— 不够清，必须重渲
        app.scale = 12.0;
        app.region_requested.clear();
        let _ = app.region_request_if_needed(0, avail);
        assert!(
            app.region_requested.contains_key(&0),
            "放大后应该重新请求区域图，而不是继续用旧的拉伸"
        );
    }

    /// 反过来：已有的区域图分辨率够、也盖得住，就不该重复请求（别把渲染线程压死）。
    #[test]
    fn sharp_enough_region_is_not_re_requested() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.dims_known = vec![true];
        app.page_count = 1;
        app.doc_path = Some(std::path::PathBuf::from("dummy.pdf"));
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 760.0));
        let avail = egui::Rect::from_min_size(egui::pos2(200.0, 120.0), egui::vec2(1000.0, 760.0));

        // 12 像素/点（正好是 1200% 需要的密度），盖住整页。
        // 纹理本身给个小的就行：判断只读 width_px / region 这两个元数据。
        let img = egui::ColorImage::filled([64, 64], egui::Color32::WHITE);
        let tex = ctx.load_texture("region-sharp", img, egui::TextureOptions::LINEAR);
        app.region_tex.insert(
            0,
            RegionTex {
                region: Region {
                    x: 0.0,
                    y: 0.0,
                    w: 1684.0,
                    h: 2384.0,
                },
                width_px: 1684 * 12,
                tex,
                color: None,
            },
        );

        app.scale = 12.0;
        app.region_requested.clear();
        let _ = app.region_request_if_needed(0, avail);
        assert!(
            !app.region_requested.contains_key(&0),
            "已经够清就不该再请求，否则一直在白渲"
        );
    }

    /// 低内存：非当前页的 CPU 位图会被省掉；切过去时按已有宽度补渲一次（只发一次请求）。
    #[test]
    fn switching_page_refills_missing_cpu_image_once() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(595.0, 842.0), (595.0, 842.0)];
        app.dims_known = vec![true, true];
        app.page_count = 2;
        app.last_viewport = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 700.0));
        let img = egui::ColorImage::filled([400, 566], egui::Color32::WHITE);
        let tex = ctx.load_texture("p1", img, egui::TextureOptions::LINEAR);
        app.page_textures.insert(
            1,
            PageTex::single(tex, 400, 566, None), // 省掉了 CPU 位图
        );
        app.page_index = 1;
        // 吸附发现没有 CPU 像素 → 记在 Cell 里
        app.color_refill_cell.set(Some(1));
        app.request_single();
        assert_eq!(app.color_refill, Some(1), "应该记下要补像素");
        // 这一页的纹理还不够清（400 < 595），所以会先请一张整页图——它同时带来 CPU 像素
        let first = *app.requested.get(&1).expect("应该发过请求");
        assert!(first >= 400, "请求宽度不合理：{first}");
        // 再跑一帧不会重复发
        app.request_single();
        assert_eq!(app.requested.get(&1), Some(&first), "同一页不该重复请求");
    }

    /// 低内存：连续模式翻开几十页后，页面位图总和不能无限涨。
    #[test]
    fn many_pages_do_not_pile_up_textures() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.continuous_mode = true;
        app.page_count = 60;
        app.page_dims = vec![(595.0, 842.0); 60];
        app.dims_known = vec![true; 60];
        app.page_index = 30;
        app.last_viewport = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 700.0));
        // 塞 60 页假纹理，每页 1MP
        let img = egui::ColorImage::filled([1000, 1000], egui::Color32::WHITE);
        for page in 0..60usize {
            let tex = ctx.load_texture(format!("p{page}"), img.clone(), egui::TextureOptions::LINEAR);
            app.page_textures.insert(
                page,
                PageTex::single(tex, 1000, 1000, None),
            );
        }
        let before: f32 = app.page_textures.len() as f32;
        app.evict_page_textures();
        let total: f32 = app
            .page_textures
            .values()
            .map(|t| (t.width_px.max(1) * t.height_px.max(1)) as f32)
            .sum();
        assert!(total <= cache_pixel_budget() * 1.01, "没腾出内存：{total}");
        assert!(
            app.page_textures.len() < before as usize,
            "一页都没删（{} 页）",
            app.page_textures.len()
        );
        assert!(app.page_textures.contains_key(&30), "当前页不能删");
    }

    /// 深度放大：要把"屏幕视口"换成"页面上那一块"，且输出像素≈屏幕像素（1:1）。
    #[test]
    fn deep_zoom_maps_the_viewport_to_a_page_region() {
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.dims_known = vec![true];
        app.scale = 12.0;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1060.0, 735.0));
        app.last_viewport = avail;
        assert!(app.deep_zoom(0), "1200% 应该算深度放大");

        let (r, out_w) = app.visible_page_region(0, avail).expect("应该能算出区域");
        // 视口在页面坐标里是 1060/12 ≈ 88pt；再加余量（可能被页面边界夹住）
        let viewport_pt = 1060.0 / 12.0;
        assert!(
            r.w >= viewport_pt - 0.5,
            "区域不能比视口还小：{} < {viewport_pt}",
            r.w
        );
        assert!(
            r.w <= viewport_pt * 2.1,
            "余量不该超过视口的一倍多：{}",
            r.w
        );
        assert!(r.right() <= 1684.5 && r.bottom() <= 2384.5, "区域跑出页面了：{r:?}");
        // 输出宽度 = 区域在屏幕上的物理像素（1:1，ppp=1）
        assert!(
            (out_w as f32 - (r.w * 12.0)).abs() < 8.0,
            "输出宽度应该≈区域像素：{out_w}"
        );

        // 旋转 90°：区域仍然落在页面内，长宽比对调
        app.rotation = 90;
        let (r2, _) = app.visible_page_region(0, avail).expect("旋转后也要能算");
        assert!(r2.right() <= 1684.5 && r2.bottom() <= 2384.5, "旋转后跑出页面：{r2:?}");
        assert!(r2.h > r2.w, "旋转 90° 后区域应该更高而不是更宽：{r2:?}");

        // 100%：整页图就是清晰的，不该走区域渲染
        app.rotation = 0;
        app.scale = 1.0;
        assert!(!app.deep_zoom(0), "100% 不该算深度放大");
    }

    /// 页面网格必须铺满屏幕上的页面矩形——高位图宽度有上限，但显示不能变形。
    #[test]
    fn page_mesh_fills_the_view_rect() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.scale = 12.0; // 1200%：请求宽度会被压到 ~4750，但屏幕上是 20208×28608
        app.offset = egui::Vec2::ZERO;
        let img = egui::ColorImage::filled([4, 6], egui::Color32::WHITE);
        let tex = ctx.load_texture("page", img.clone(), egui::TextureOptions::LINEAR);
        app.page_textures.insert(
            0,
            PageTex::single(
                tex,
                app.page_width_px(0),
                6,
                Some(std::sync::Arc::new(img)),
            ),
        );
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 700.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.draw_single(ui.painter(), avail);
        });
        // 找画页面纹理的那个 mesh（顶点数 4）
        let mut checked = false;
        for c in &out.shapes {
            if let egui::Shape::Mesh(m) = &c.shape {
                if m.vertices.len() == 4 {
                    let xs: Vec<f32> = m.vertices.iter().map(|v| v.pos.x).collect();
                    let ys: Vec<f32> = m.vertices.iter().map(|v| v.pos.y).collect();
                    let (x0, x1) = (
                        xs.iter().cloned().fold(f32::MAX, f32::min),
                        xs.iter().cloned().fold(f32::MIN, f32::max),
                    );
                    let (y0, y1) = (
                        ys.iter().cloned().fold(f32::MAX, f32::min),
                        ys.iter().cloned().fold(f32::MIN, f32::max),
                    );
                    let (w, h) = (x1 - x0, y1 - y0);
                    let page = app.view_size_px(0);
                    assert!((w - page.x).abs() < 1.0, "mesh 宽度 {w} != 页面宽 {}", page.x);
                    assert!((h - page.y).abs() < 1.0, "mesh 高度 {h} != 页面高 {}", page.y);
                    checked = true;
                }
            }
        }
        out.textures_delta.clear();
        assert!(checked, "没找到页面纹理的 mesh");
    }

    /// 缩放时**不丢**旧纹理：新图还没出来之前先拉伸顶上，避免闪白屏。
    #[test]
    fn zooming_keeps_the_old_texture() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(595.0, 842.0)];
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let img = egui::ColorImage::filled([595, 842], egui::Color32::WHITE);
        let tex = ctx.load_texture("t", img.clone(), egui::TextureOptions::LINEAR);
        app.page_textures.insert(
            0,
            PageTex::single(tex, 595, 842, Some(std::sync::Arc::new(img))),
        );
        app.set_scale(2.0);
        assert!(
            app.page_textures.contains_key(&0),
            "缩放后旧纹理必须留着，否则会先白屏"
        );
        // 内存里的原始像素也要在（吸附/吸管用）
        assert!(app.page_textures[&0].color.as_ref().unwrap().width() == 595);
    }

    /// 首帧渲染宽度：不要先给一张糊图。
    #[test]
    fn first_render_width_avoids_blurry_preview() {
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];

        // 布局还没跑过（刚 open）：直接按需要宽度，不猜
        app.last_viewport = egui::Rect::NOTHING;
        assert_eq!(app.first_render_width(1684), 1684);

        // 常见情况：页面宽度和窗口差不多 → 一次画到位，没有"先糊后清"
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 900.0));
        assert_eq!(app.first_render_width(1500), 1500);

        // 深度放大（页面宽度远超窗口）：先给一屏宽的图顶上，但要 ≥ 900
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 900.0));
        let w = app.first_render_width(9000);
        assert_eq!(w, 1200, "先用一屏宽度的图顶上");
        assert!(w < 9000);

        // 窗口很窄时预览图不要小到 900 以下（否则糊得离谱）
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 600.0));
        assert_eq!(app.first_render_width(9000), 900);
    }

    /// 快速判断加密：只扫尾部，不能整份解析（打开大图纸时这点很关键）。
    #[test]
    fn looks_encrypted_scans_only_the_tail() {
        let dir = std::env::temp_dir().join(format!("kurisu_enc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 普通 PDF（尾部没有 /Encrypt）
        let plain = dir.join("plain.pdf");
        let mut body = b"%PDF-1.7\n".to_vec();
        body.extend(std::iter::repeat_n(b'x', 200_000));
        body.extend(b"\ntrailer\n<< /Size 1 >>\n%%EOF\n");
        std::fs::write(&plain, &body).unwrap();
        assert!(!kurisupdf::pdfedit::looks_encrypted(&plain));

        // 尾部带 /Encrypt
        let enc = dir.join("enc.pdf");
        let mut body = b"%PDF-1.7\n".to_vec();
        body.extend(std::iter::repeat_n(b'x', 200_000));
        body.extend(b"\ntrailer\n<< /Encrypt 9 0 R /Size 10 >>\n%%EOF\n");
        std::fs::write(&enc, &body).unwrap();
        assert!(kurisupdf::pdfedit::looks_encrypted(&enc));

        // 不存在的文件不能 panic
        assert!(!kurisupdf::pdfedit::looks_encrypted(&dir.join("nope.pdf")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 空画布上点一下 → 记下"该弹打开对话框了"（真正弹窗在下一帧统一处理）。
    #[test]
    fn clicking_empty_canvas_asks_to_open() {
        assert!(!empty_click_opens(true, true), "有文档时点画布不该弹打开");
        assert!(!empty_click_opens(false, false));
        assert!(empty_click_opens(false, true));

        let mut app = test_app();
        assert!(app.doc.is_none(), "这个用例要的是没打开文档的状态");

        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let center = screen.center();

        let mut press = |pressed: Option<bool>| {
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(screen);
            input.events.push(egui::Event::PointerMoved(center));
            let Some(pressed) = pressed else {
                let mut out = ctx.run_ui(input, |ui| {
                    let avail = ui.available_rect_before_wrap();
                    let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());
                    let painter = ui.painter_at(avail);
                    app.empty_state(&painter, avail, &resp, ui.ctx());
                });
                out.textures_delta.clear();
                return;
            };
            input.events.push(egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            let mut out = ctx.run_ui(input, |ui| {
                let avail = ui.available_rect_before_wrap();
                let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());
                let painter = ui.painter_at(avail);
                app.empty_state(&painter, avail, &resp, ui.ctx());
            });
            out.textures_delta.clear();
        };

        // 先把指针挪进来（交互是以上一帧的 hover 为准），再按下、松开
        press(None);
        press(Some(true));
        press(Some(false));
        assert!(app.open_requested, "点空画布应该请求打开文件");
    }

    /// 应用图标就是 DSH kurisu 皮肤里的 Amadeus 徽记：绯红→青绿渐变 + 白色 A。
    #[test]
    fn app_icon_is_the_kurisu_badge() {
        let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
            .expect("icon.png 应能解码")
            .to_rgba8();
        assert_eq!(img.dimensions(), (256, 256), "运行时图标应为 256×256");

        // 圆角外应透明
        assert_eq!(img.get_pixel(2, 2)[3], 0, "四角要透明");
        // 左上偏绯红、右下偏青绿（135° 渐变）
        let tl = img.get_pixel(52, 52);
        let br = img.get_pixel(204, 204);
        assert!(tl[3] == 255 && tl[0] > tl[2], "左上应是绯红：{tl:?}");
        assert!(br[3] == 255 && br[2] > br[0], "右下应是青绿：{br:?}");
        // 中部有白色的 A
        let white = (0..256)
            .flat_map(|y| (0..256).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let p = img.get_pixel(*x, *y);
                p[0] > 240 && p[1] > 240 && p[2] > 240 && p[3] == 255
            })
            .count();
        assert!(white > 800, "中间的白色字母太小：{white} 个像素");

        // 每个尺寸都预渲染过，16px 也要有该有的样子
        for s in APP_ICON_SIZES {
            let bytes = app_icon_bytes(*s);
            let im = image::load_from_memory(bytes).unwrap().to_rgba8();
            assert_eq!(im.dimensions(), (*s, *s), "{s}px 图标尺寸不对");
            // 预乘/去预乘没做对时会出现"半透明黑边"：alpha 很低但 RGB 全黑
            let mut dark = 0;
            for px in im.pixels() {
                if px[3] > 8 && px[3] < 200 && px[0] < 60 && px[1] < 60 && px[2] < 60 {
                    dark += 1;
                }
            }
            assert_eq!(dark, 0, "{s}px 图标边缘发黑（预乘 alpha 没处理对）");
        }

        // 多尺寸 ico：头 6 字节是 ICONDIR，之后每 16 字节一个 ICONDIRENTRY
        let ico = include_bytes!("../assets/icon.ico");
        assert_eq!(&ico[0..4], &[0, 0, 1, 0], "ico 魔数不对");
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        assert!(count >= 8, "ico 里的尺寸太少：{count}");
        for i in 0..count {
            let off = 6 + i * 16;
            let w = if ico[off] == 0 { 256 } else { ico[off] as usize };
            assert!(w >= 16, "出现了过小的尺寸：{w}");
        }
    }

    /// 区域渲染"等超时"以后不能一票否决：一次超时只是重新发一次请求，
    /// 连着三次都没有任何结果才退回整页渲染。
    ///
    /// 回归用例：旧代码第一次超时就 `region_unavailable = true`，
    /// 于是整份文档再也不会清晰化 —— 用户看到的就是"放大到某一档之后不再重绘"。
    #[test]
    fn region_timeout_is_retried_before_falling_back() {
        let mut app = test_app();
        app.region_unavailable = false;
        app.region_hard_fail = false;
        app.region_stall = 0;
        app.region_sent_at = Some(std::time::Instant::now());

        app.region_wait_timeout();
        assert!(!app.region_unavailable, "第一次超时不该关掉区域渲染");
        assert_eq!(app.region_stall, 1);
        assert!(app.region_sent_at.is_none(), "超时后要清掉计时，重新起算");

        app.region_wait_timeout();
        assert!(!app.region_unavailable, "第二次超时仍然该继续试");
        assert_eq!(app.region_stall, 2);

        app.region_wait_timeout();
        assert!(app.region_unavailable, "连续三次一条结果都没有，才退回整页");
    }

    /// 换缩放级别时，之前"因为慢而放弃"的结论要作废，重新给区域渲染一个机会。
    #[test]
    fn zoom_change_retries_slow_region_rendering() {
        let mut app = test_app();
        app.region_unavailable = true;
        app.region_hard_fail = false;
        app.region_stall = 3;
        app.set_scale(4.0);
        assert!(!app.region_unavailable, "换了缩放级别应该重新试区域渲染");
        assert_eq!(app.region_stall, 0);
    }

    /// 硬失败（区域渲染明确返回失败：打不开第二份文档、页面带 /Rotate）不该反复重试。
    #[test]
    fn hard_region_failure_is_not_retried_on_zoom() {
        let mut app = test_app();
        app.region_unavailable = true;
        app.region_hard_fail = true;
        app.set_scale(5.0);
        assert!(app.region_unavailable, "硬失败重试也是白试");
        app.retry_region_after_slow();
        assert!(app.region_unavailable);
    }

    /// 结果回来了（哪怕是被顶掉的那一条）就说明管道是活的：卡住计数清零。
    #[test]
    fn any_region_result_clears_the_stall_counter() {
        let mut app = test_app();
        app.region_stall = 3;
        app.region_requested.insert(7, (Region { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, 100));
        app.region_sent_at = Some(std::time::Instant::now());
        // 被顶掉的那条（is_current = false）也算"管道活着"
        app.region_result_arrived(false, false, 900);
        assert_eq!(app.region_stall, 0, "有结果回来就不该再算卡住");
        assert!(
            app.region_sent_at.is_some(),
            "还有未完成的请求，计时应该重新起算"
        );
    }

    /// 一次慢了 1.6 秒的区域渲染，会把"等多久算太久"的阈值放宽到 6.4 秒，
    /// 免得下一次正常但慢的结果又被误判成卡住。
    #[test]
    fn slow_region_result_widens_the_timeout() {
        let mut app = test_app();
        app.region_wait_s = 3.0;
        app.region_result_arrived(true, true, 1600);
        assert!(app.region_wait_s > 6.0, "阈值应随实测往返放宽：{}", app.region_wait_s);
        assert_eq!(app.region_rtt_ms, 1600);
        // 有上限，别放到天荒地老
        app.region_result_arrived(true, true, 60_000);
        assert!(app.region_wait_s <= 30.0);
    }

    /// 整页渲染失败后要退避：否则每帧重发一次请求，把正在渲的那一次顶掉，
    /// 页面永远渲不完（只看到「渲染中…」）。
    #[test]
    fn failed_full_render_backs_off_before_retrying() {
        let mut app = test_app();
        app.render_retry_at.clear();
        assert!(!app.render_backoff_active(0, 800), "还没失败过，不该退避");
        app.render_retry_at
            .insert((0, 800), std::time::Instant::now());
        assert!(app.render_backoff_active(0, 800), "刚失败过，应该退避");
        assert!(
            !app.render_backoff_active(0, 400),
            "别的宽度是另一次尝试，不该被牵连"
        );
        // 把时间往前拨到退避期之外
        app.render_retry_at.insert(
            (0, 800),
            std::time::Instant::now() - std::time::Duration::from_millis(800),
        );
        assert!(!app.render_backoff_active(0, 800), "过了退避期要允许重试");
    }

    /// 量一下 PDFium 的渲染耗时（首屏快慢的根因判断）。
    #[test]
    fn measure_render_cost() {
        let Some(pdfium) = locate_pdfium().and_then(|p| Pdfium::bind_to_library(&p).ok().map(Pdfium::new)) else {
            return;
        };
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        let t0 = std::time::Instant::now();
        let doc = pdfium.load_pdf_from_file(&src, None).unwrap();
        eprintln!("载入文档 {}ms", t0.elapsed().as_millis());
        for w in [300, 612, 900, 1836] {
            let t = std::time::Instant::now();
            let page = doc.pages().get(0).unwrap();
            let cfg = PdfRenderConfig::new().set_target_width(w);
            let _ = page.render_with_config(&cfg).and_then(|b| b.as_image());
            eprintln!("渲染 {w}px {}ms", t.elapsed().as_millis());
        }
    }

    /// 文字工具：单击 → 生成 Text 标注 + 立刻打开编辑框（"文字没法输入"的回归）。
    #[test]
    fn text_tool_creates_annotation_and_opens_editor() {
        let mut app = test_app();
        app.annot.tool = Tool::Text;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let pos = egui::pos2(300.0, 300.0);
        let used = app.handle_annotation_input(avail, Some(pos), true, false, true, false);
        assert!(used);
        let id = app.annot.selected.expect("应该选中新建的文字");
        assert!(matches!(app.annot.get(id).unwrap().shape, Shape::Text { .. }));
        let ed = app.text_editor.as_ref().expect("应该自动打开文字编辑框");
        assert_eq!(ed.id, id);
    }

    /// 标签工具：单击 → 生成 Label（有引线锚点）+ 打开编辑框。
    #[test]
    fn label_tool_creates_annotation_and_opens_editor() {
        let mut app = test_app();
        app.annot.tool = Tool::Label;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let pos = egui::pos2(320.0, 260.0);
        app.handle_annotation_input(avail, Some(pos), true, false, true, false);
        let id = app.annot.selected.expect("应该选中新建的标签");
        let click = app.screen_to_pdf(0, pos, avail).unwrap();
        match &app.annot.get(id).unwrap().shape {
            Shape::Label { anchor, pos: text_pos, .. } => {
                assert!(anchor.dist(&click) < 1.5, "锚点应落在点击位置");
                assert!(
                    text_pos.x > anchor.x && text_pos.y > anchor.y,
                    "文字框应在右上方"
                );
            }
            other => panic!("应该是 Label，实际 {other:?}"),
        }
        assert!(app.text_editor.is_some());
    }

    /// 核心行为：页面编辑**只改内存**，原文件在「保存」之前必须一个字节都不变。
    #[test]
    fn page_edit_is_in_memory_until_save() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !src.exists() {
            eprintln!("跳过：缺少 test_bookmarks.pdf");
            return;
        }
        let dir = std::env::temp_dir().join(format!("kurisupdf_mem_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let work = dir.join("drawing.pdf");
        std::fs::copy(&src, &work).unwrap();
        let before = std::fs::read(&work).unwrap();
        let pages_before = kurisupdf::pdfedit::load(&work).unwrap().get_pages().len();

        let mut app = test_app();
        app.doc_path = Some(work.clone());
        app.save_path = Some(dir.join("drawing.kurisu.json"));
        app.working = Some(WorkingDoc {
            doc: kurisupdf::pdfedit::load(&work).unwrap(),
            temp: dir.join("mirror.pdf"),
            dirty: false,
        });
        let ctx = egui::Context::default();

        app.insert_blank_page(&ctx);

        // 1) 原文件没被动过
        assert_eq!(
            std::fs::read(&work).unwrap(),
            before,
            "没点保存之前，原文件必须一个字节都不变"
        );
        // 2) 内存里确实多了一页，且标记为脏
        let mem_pages = app.working.as_ref().unwrap().doc.get_pages().len();
        assert_eq!(mem_pages, pages_before + 1);
        assert!(app.working.as_ref().unwrap().dirty);
        assert!(app.tab_dirty(app.active_tab));

        // 3) 保存之后才落盘
        app.save_all();
        let after = std::fs::read(&work).unwrap();
        assert_ne!(after, before, "保存后文件应该变了");
        assert_eq!(
            kurisupdf::pdfedit::load(&work).unwrap().get_pages().len(),
            pages_before + 1
        );
        assert!(!app.working.as_ref().unwrap().dirty, "保存后不该还是脏的");
        // 4) 第一次保存会留一份备份
        assert!(dir.join("drawing.bak.pdf").exists(), "应该生成 .bak.pdf 备份");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 表单填写：懒加载 AcroForm → 改内存模型 → flush 写回工作副本 → 保存才落盘。
    #[test]
    fn forms_edit_flush_and_save_roundtrip() {
        use lopdf::{dictionary, Document, Object, ObjectId, Stream};
        let dir = std::env::temp_dir().join(format!(
            "kurisupdf_form_{}_{}",
            std::process::id(),
            temp_stamp()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("form.pdf");

        // 迷你 AcroForm PDF：一页 + 一个文本域
        let mut d = Document::with_version("1.5");
        let font = d.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });
        let contents = d.add_object(Stream::new(dictionary! {}, Vec::new()));
        let pages_id: ObjectId = d.new_object_id();
        let page_id: ObjectId = d.new_object_id();
        let text_id = d.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "FT" => "Tx",
            "T" => "UserName",
            "Rect" => vec![50.into(), 700.into(), 250.into(), 724.into()],
            "V" => Object::string_literal("Alice"),
            "P" => page_id,
        });
        d.set_object(
            page_id,
            Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 400.into(), 800.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "Helv" => font } },
                "Annots" => vec![Object::Reference(text_id)],
                "Contents" => Object::Reference(contents),
            }),
        );
        d.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let acro_id = d.add_object(dictionary! {
            "Fields" => vec![Object::Reference(text_id)],
            "DR" => dictionary! { "Font" => dictionary! { "Helv" => font } },
        });
        let catalog_id = d.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
            "AcroForm" => acro_id,
        });
        d.trailer.set("Root", Object::Reference(catalog_id));
        d.save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();

        let mut app = test_app();
        app.doc_path = Some(path.clone());
        app.save_path = Some(dir.join("form.kurisu.json"));
        app.load_forms(); // 懒加载：自动建内存工作副本
        assert_eq!(app.forms.len(), 1);
        assert_eq!(app.forms[0].value, "Alice");
        assert!(app.working.is_some(), "表单编辑需要内存工作副本");
        assert!(!app.working.as_ref().unwrap().dirty, "只读加载不该标脏");

        app.forms[0].value = "Bob".into();
        app.forms_dirty = true;
        assert!(app.tab_dirty(app.active_tab));
        assert!(app.any_pdf_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), before, "保存前原文件不能变");

        assert!(app.flush_forms_to_working().unwrap());
        assert!(app.working.as_ref().unwrap().dirty);
        assert!(!app.forms_dirty);
        assert_eq!(std::fs::read(&path).unwrap(), before, "flush 只改内存副本");

        app.save_all();
        assert!(!app.working.as_ref().unwrap().dirty);
        let saved = kurisupdf::pdfedit::load(&path).unwrap();
        let fields = kurisupdf::form::extract_fields(&saved);
        assert_eq!(fields[0].value, "Bob", "保存后 PDF 里应是新值");
        assert!(dir.join("form.bak.pdf").exists(), "保存应留备份");
        // 有 pdfium 时顺手确认保存出来的 PDF 仍能被真实内核打开
        if let Some(p) = locate_pdfium() {
            if let Ok(b) = Pdfium::bind_to_library(&p) {
                let pdfium = Pdfium::new(b);
                assert!(
                    pdfium.load_pdf_from_file(&path, None).is_ok(),
                    "保存后的表单 PDF 应能被 pdfium 打开"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 表单字段命中测试：点在 PDF 矩形换算后的屏幕位置才算命中。
    #[test]
    fn form_field_hit_test() {
        use kurisupdf::form::{FormField, FormKind, FormWidget};
        let mut app = test_app();
        app.page_count = 1;
        app.page_dims = vec![(400.0, 800.0)];
        app.scale = 1.0;
        app.continuous_mode = false;
        app.offset = egui::Vec2::ZERO;
        let w = FormWidget {
            id: (7, 0),
            page: 0,
            rect: [50.0, 700.0, 250.0, 724.0],
            on_state: None,
        };
        app.forms = vec![FormField {
            field_id: (7, 0),
            name: "UserName".into(),
            kind: FormKind::Text {
                multiline: false,
                max_len: None,
                password: false,
            },
            widgets: vec![w],
            value: "Alice".into(),
            options: Vec::new(),
            readonly: false,
            required: false,
        }];
        app.forms_loaded = true;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        let inside = app
            .pdf_to_screen(0, Pt::new(100.0, 712.0), avail)
            .unwrap();
        assert_eq!(app.form_field_at(0, inside, avail), Some(0));
        let outside = app
            .pdf_to_screen(0, Pt::new(300.0, 712.0), avail)
            .unwrap();
        assert_eq!(app.form_field_at(0, outside, avail), None);
        assert_eq!(app.form_field_at(1, inside, avail), None, "别的页不命中");
    }

    /// 端到端：我们加密出来的 PDF，**pdfium（Chrome 同款内核）必须能用密码打开**。
    /// 这是唯一有说服力的判据 —— lopdf 自己读加密文件是懒加载的。
    #[test]
    fn pdfium_can_open_our_encrypted_pdf() {
        let Some(pdfium) = locate_pdfium().and_then(|p| {
            Pdfium::bind_to_library(&p)
                .ok()
                .map(|b| Pdfium::new(b))
        }) else {
            eprintln!("跳过：没有 pdfium.dll");
            return;
        };
        // 用一个真实文件当素材
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !src.exists() {
            eprintln!("跳过：缺少 test_bookmarks.pdf");
            return;
        }
        let mut doc = kurisupdf::pdfedit::load(&src).unwrap();
        let want_pages = doc.get_pages().len();

        let out = std::env::temp_dir().join(format!("kurisupdf_e2e_enc_{}.pdf", std::process::id()));
        kurisupdf::pdfcrypt::save_encrypted(&doc, &out, "kai-1234").unwrap();

        // 1) 不给密码：打不开
        assert!(
            pdfium.load_pdf_from_file(&out, None).is_err(),
            "没有密码不该能打开加密 PDF"
        );
        // 2) 密码错：打不开
        assert!(
            pdfium.load_pdf_from_file(&out, Some("nope")).is_err(),
            "错密码不该能打开"
        );
        // 3) 正确密码：能打开，页数一致，而且能真的渲染出内容
        let opened = pdfium
            .load_pdf_from_file(&out, Some("kai-1234"))
            .expect("pdfium 应该能用正确密码打开我们加密的文件");
        assert_eq!(opened.pages().len() as usize, want_pages);
        let page = opened.pages().get(0).unwrap();
        let cfg = PdfRenderConfig::new().set_target_width(400);
        let img = page.render_with_config(&cfg).and_then(|b| b.as_image()).unwrap();
        let rgba = img.to_rgba8();
        let dark = rgba.pixels().filter(|p| p.0[0] < 200).count();
        assert!(dark > 20, "渲染出来应该有内容（深色像素 {dark}）");

        // 4) 解密后重新保存（不加密）也该正常
        let _ = std::fs::remove_file(&out);

        // 顺带：明文保存路径不受影响
        doc.save(&out).unwrap();
        assert!(pdfium.load_pdf_from_file(&out, None).is_ok());
        let _ = std::fs::remove_file(&out);
    }

    /// 页码范围解析："1-3,5"，空串=全部，越界/乱写要报错。
    #[test]
    fn page_range_parsing() {
        assert_eq!(PdfApp::parse_page_range("", 5).unwrap(), vec![1, 2, 3, 4, 5]);
        assert_eq!(PdfApp::parse_page_range("1-3,5", 5).unwrap(), vec![1, 2, 3, 5]);
        assert_eq!(PdfApp::parse_page_range("3, 3, 1", 5).unwrap(), vec![1, 3]);
        assert_eq!(PdfApp::parse_page_range("2-2", 5).unwrap(), vec![2]);
        assert_eq!(PdfApp::parse_page_range("1，4", 5).unwrap(), vec![1, 4]);
        assert!(PdfApp::parse_page_range("6", 5).is_err(), "越界要报错");
        assert!(PdfApp::parse_page_range("0", 5).is_err(), "页码从 1 开始");
        assert!(PdfApp::parse_page_range("3-2", 5).is_err(), "倒序区间要报错");
        assert!(PdfApp::parse_page_range("abc", 5).is_err());
    }

    /// 拖动换页序后，标注的页码要跟着这个置换走。
    #[test]
    fn page_move_remaps_annotations() {
        // 第 1 页挪到最后
        assert_eq!(permute_index(0, 0, 2), 2);
        assert_eq!(permute_index(1, 0, 2), 0);
        assert_eq!(permute_index(2, 0, 2), 1);
        // 最后一页挪到最前
        assert_eq!(permute_index(2, 2, 0), 0);
        assert_eq!(permute_index(0, 2, 0), 1);
        assert_eq!(permute_index(1, 2, 0), 2);
        // 中间对调
        assert_eq!(permute_index(1, 1, 3), 3);
        assert_eq!(permute_index(2, 1, 3), 1);
        assert_eq!(permute_index(3, 1, 3), 2);
        assert_eq!(permute_index(0, 1, 3), 0);
        // 原地不动
        assert_eq!(permute_index(1, 1, 1), 1);
    }

    /// 标签页切换必须把「一个文档的全部状态」整体换出换入：
    /// 页码、缩放、标注都要各自独立，不能串台。
    #[test]
    fn tabs_swap_document_state() {
        let mut app = test_app();
        app.tabs.push(Tab {
            title: "a.pdf".into(),
            path: Some("a.pdf".into()),
            state: None,
        });
        app.active_tab = 0;
        app.doc_path = Some("a.pdf".into());
        app.page_index = 3;
        app.scale = 2.0;
        let shape = Shape::Rect {
            a: Pt::new(10.0, 10.0),
            b: Pt::new(60.0, 40.0),
        };
        app.annot.add(3, shape, Style::default());

        // 第二个标签：一开始是空的
        app.tabs.push(Tab {
            title: "b.pdf".into(),
            path: Some("b.pdf".into()),
            state: None,
        });
        app.switch_tab(1);
        assert_eq!(app.page_index, 0, "新标签应从第一页开始");
        assert!(app.annot.items.is_empty(), "新标签不该看到别人的标注");
        assert!(app.doc_path.is_none());

        app.page_index = 7;
        app.scale = 0.5;

        // 切回第一个：页码/缩放/标注都要回来
        app.switch_tab(0);
        assert_eq!(app.page_index, 3);
        assert_eq!(app.scale, 2.0);
        assert_eq!(app.annot.items.len(), 1);
        assert_eq!(app.annot.items[0].page, 3);
        assert_eq!(app.doc_path.as_deref(), Some(std::path::Path::new("a.pdf")));

        // 关掉当前（第一个）标签：应落到剩下的 b.pdf，且状态是 b 的
        app.close_tab(0);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.page_index, 7);
        assert_eq!(app.scale, 0.5);
        assert!(app.annot.items.is_empty());
    }

    /// 工具栏上出现的每个图标名都必须真的存在，否则会画出"看不见的按钮"。
    #[test]
    fn every_toolbar_icon_exists() {
        let app = test_app();
        let mut used = Vec::new();
        for group in app.toolbar_groups() {
            for it in group {
                if let TKind::Icon { icon, .. } = it {
                    used.push(icon);
                }
            }
        }
        assert!(used.len() > 25, "工具栏图标太少，可能没收集到：{used:?}");
        // 下拉菜单里用到的图标（menu_body 里是字面量，这里列表保持一致）
        for name in [
            "open", "save_as", "photo", "export", "close", "undo", "redo", "select_all",
            "copy", "paste", "delete", "clear", "page_new", "page_import", "rotate", "next",
            "prev", "file", "edit", "pages",
        ] {
            used.push(name);
        }
        let mut missing = Vec::new();
        for name in used {
            if !icons::exists(name) {
                missing.push(name);
            }
        }
        assert!(missing.is_empty(), "这些图标不存在：{missing:?}");
    }

    #[test]
    fn page_rotation_roundtrip() {
        let size = egui::vec2(612.0, 792.0);
        for rot in [0u16, 90, 180, 270] {
            for p in [
                egui::pos2(0.0, 0.0),
                egui::pos2(612.0, 0.0),
                egui::pos2(0.0, 792.0),
                egui::pos2(612.0, 792.0),
                egui::pos2(123.0, 456.0),
            ] {
                let r = rot_in_page(size, rot, p);
                let back = unrot_in_page(size, rot, r);
                assert!(
                    (back.x - p.x).abs() < 1e-3 && (back.y - p.y).abs() < 1e-3,
                    "rot={rot} p={p:?} back={back:?}"
                );
            }
        }
        // 90°：页面右上角 (612,0) 应转到右下角 (792, 612)（尺寸已互换为 792x612）
        let r = rot_in_page(size, 90, egui::pos2(612.0, 0.0));
        assert!((r.x - 792.0).abs() < 1e-3 && (r.y - 612.0).abs() < 1e-3, "{r:?}");
    }

    /// 旋转后 pdf↔屏幕 往返必须一致（否则标注会画歪、点不中）
    #[test]
    fn pdf_screen_roundtrip_under_rotation() {
        let avail = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(800.0, 600.0));
        for rot in [0u16, 90, 180, 270] {
            let mut app = test_app();
            app.rotation = rot;
            app.last_viewport = avail;
            for pt in [
                Pt::new(10.0, 20.0),
                Pt::new(300.0, 400.0),
                Pt::new(612.0, 792.0),
            ] {
                let s = app.pdf_to_screen(0, pt, avail).expect("应有屏幕坐标");
                let back = app.screen_to_pdf(0, s, avail).expect("应能反算");
                assert!(
                    (back.x - pt.x).abs() < 0.01 && (back.y - pt.y).abs() < 0.01,
                    "rot={rot} pt={pt:?} -> screen={s:?} -> back={back:?}"
                );
            }
        }
    }

    /// 旋转 90° 后页面屏幕矩形宽高互换
    #[test]
    fn rotated_page_rect_swaps_size() {
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 1000.0));
        let mut app = test_app();
        app.last_viewport = avail;
        let r0 = app.page_screen_rect(0, avail).unwrap();
        app.rotation = 90;
        let r90 = app.page_screen_rect(0, avail).unwrap();
        assert!((r0.width() - 612.0).abs() < 1.0 && (r0.height() - 792.0).abs() < 1.0);
        assert!((r90.width() - 792.0).abs() < 1.0 && (r90.height() - 612.0).abs() < 1.0);
        // 适合页面也要跟着旋转后的尺寸算
        app.set_scale(1.0);
        app.fit_page(792.0, 612.0);
        assert!((app.scale - 1.0).abs() < 0.01, "旋转后刚好铺满，scale={}", app.scale);
    }

    #[test]
    fn mode_cursor_matches_tool() {
        assert_eq!(mode_cursor(Tool::Hand, false), egui::CursorIcon::PointingHand);
        assert_eq!(mode_cursor(Tool::Hand, true), egui::CursorIcon::PointingHand);
        assert_eq!(mode_cursor(Tool::TextSelect, false), egui::CursorIcon::Text);
        assert_eq!(mode_cursor(Tool::Select, false), egui::CursorIcon::Default);
        assert_eq!(mode_cursor(Tool::Rect, false), egui::CursorIcon::Crosshair);
        assert_eq!(mode_cursor(Tool::Polygon, false), egui::CursorIcon::Crosshair);
    }

    /// 端到端：真的跑一帧，检查平台输出里的光标
    #[test]
    fn apply_cursor_requests_expected_icons() {
        for (tool, want, want_image) in [
            (Tool::Hand, egui::CursorIcon::Default, true),
            (Tool::TextSelect, egui::CursorIcon::Text, false),
            (Tool::Select, egui::CursorIcon::Default, false),
            (Tool::Rect, egui::CursorIcon::Crosshair, false),
        ] {
            let ctx = egui::Context::default();
            let mut app = test_app();
            app.annot.tool = tool;
            app.last_viewport =
                egui::Rect::from_min_size(egui::pos2(0.0, 60.0), egui::vec2(800.0, 600.0));
            app.pointer_pos = Some(egui::pos2(300.0, 300.0));
            app.pointer_down = false;

            let mut out = ctx.run_ui(egui::RawInput::default(), |_ui| {
                app.apply_cursor(&ctx);
            });
            let icon = out.platform_output.cursor_icon;
            let has_image = out.platform_output.cursor_image.is_some();
            out.textures_delta.clear();
            assert_eq!(icon, want, "工具 {tool:?} 的系统光标不对");
            assert_eq!(has_image, want_image, "工具 {tool:?} 的自定义光标不对");
        }
    }

    /// 手型：松开是张开手掌，按住是握拳，且位图规格合法
    #[test]
    fn hand_cursors_are_valid_and_switch_on_press() {
        let c = HandCursors::load();
        for (img, name) in [
            (&c.open_32, "open_32"),
            (&c.closed_32, "closed_32"),
            (&c.open_48, "open_48"),
            (&c.closed_48, "closed_48"),
        ] {
            let [w, h] = img.size;
            assert_eq!(
                img.rgba.len(),
                (w as usize) * (h as usize) * 4,
                "{name} 的 RGBA 长度不对"
            );
            assert!(img.hotspot[0] < w && img.hotspot[1] < h, "{name} 热点越界");
        }
        // 高 DPI 用 48px，普通 DPI 用 32px
        assert_eq!(c.pick(1.0, false).size, [32, 32]);
        assert_eq!(c.pick(2.0, false).size, [48, 48]);
        // 按下/松开必须是不同的位图
        assert_ne!(c.pick(1.0, false).rgba, c.pick(1.0, true).rgba);
    }

    fn vp() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(0.0, 60.0), egui::vec2(1200.0, 800.0))
    }
    fn size() -> egui::Vec2 {
        egui::vec2(PROPS_W, 104.0)
    }

    /// 属性条不能压住图形，也不能超出窗口
    #[test]
    fn panel_never_covers_shape_or_leaves_window() {
        let cases = [
            // 中间
            egui::Rect::from_min_size(egui::pos2(500.0, 300.0), egui::vec2(200.0, 150.0)),
            // 贴左上
            egui::Rect::from_min_size(egui::pos2(5.0, 65.0), egui::vec2(120.0, 80.0)),
            // 贴右下
            egui::Rect::from_min_size(egui::pos2(1000.0, 700.0), egui::vec2(190.0, 150.0)),
            // 贴下边
            egui::Rect::from_min_size(egui::pos2(400.0, 740.0), egui::vec2(300.0, 110.0)),
            // 又宽又高
            egui::Rect::from_min_size(egui::pos2(200.0, 400.0), egui::vec2(700.0, 300.0)),
        ];
        for shape in cases {
            let (_, p) = place_panel(vp(), shape, size(), 0);
            let r = egui::Rect::from_min_size(p, size());
            assert!(vp().contains_rect(r), "超出窗口: shape={shape:?} panel={r:?}");
            assert!(!r.intersects(shape), "压住图形: shape={shape:?} panel={r:?}");
        }
    }

    /// 图形在窗口上方时，优先放在下面（给拾色器留空间的那种排法）
    #[test]
    fn panel_leaves_room_for_color_picker() {
        let shape = egui::Rect::from_min_size(egui::pos2(300.0, 100.0), egui::vec2(200.0, 80.0));
        let (_, p) = place_panel(vp(), shape, size(), 0);
        let r = egui::Rect::from_min_size(p, size());
        assert!(
            r.bottom() + PICKER_ROOM <= vp().bottom(),
            "面板下方空间不足，拾色器会顶出窗口: panel={r:?}"
        );
    }

    /// 图形几乎铺满窗口时，至少面板要在窗口内
    #[test]
    fn panel_stays_inside_when_shape_fills_view() {
        let shape = vp().expand(50.0);
        let (_, p) = place_panel(vp(), shape, size(), 0);
        let r = egui::Rect::from_min_size(p, size());
        assert!(vp().contains_rect(r), "面板跑出窗口: {r:?}");
    }

    /// 回归：没有浮动窗时，画布任何位置都不能被判定为「在窗上」，
    /// 否则所有标注操作都会被挡掉（上一版就是这么坏掉的）。
    #[test]
    fn canvas_clicks_are_never_over_floating() {
        let pos = egui::pos2(300.0, 300.0);
        assert!(!over_floating(&[None, None, None], Some(pos)));
        // 指针位置缺失时也不能拦
        let props = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(240.0, 200.0));
        assert!(!over_floating(&[Some(props), None], None));

        assert!(over_floating(&[Some(props)], Some(egui::pos2(150.0, 150.0))));
        assert!(!over_floating(&[Some(props)], Some(egui::pos2(500.0, 500.0))));

        let editor = egui::Rect::from_min_size(egui::pos2(600.0, 100.0), egui::vec2(300.0, 200.0));
        assert!(over_floating(
            &[Some(props), Some(editor)],
            Some(egui::pos2(650.0, 150.0))
        ));
        // 右键菜单也算浮动区，点菜单项不会穿透到画布
        let menu = egui::Rect::from_min_size(egui::pos2(200.0, 400.0), egui::vec2(160.0, 120.0));
        assert!(over_floating(&[Some(menu)], Some(egui::pos2(250.0, 450.0))));
    }

    /// 回归：拾色器这类弹出层（前景 Area）在画布之上，
    /// 点它不能被当成点画布，否则属性条会被关掉、颜色改不动。
    #[test]
    fn popup_layer_is_above_canvas() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let pos = egui::pos2(120.0, 120.0);

        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(screen);
        raw.events.push(egui::Event::PointerMoved(pos));

        let draw = |ui: &mut egui::Ui| {
            // 模拟拾色器弹层
            egui::Area::new(egui::Id::unique("picker"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos - egui::vec2(10.0, 10.0))
                .show(ui.ctx(), |ui| {
                    ui.set_min_size(egui::vec2(120.0, 120.0));
                    ui.label("picker");
                });
        };
        // 命中测试用的是上一帧的图层矩形，所以跑两帧
        let mut out = ctx.run_ui(raw.clone(), |ui| draw(ui));
        out.textures_delta.clear();
        let mut out = ctx.run_ui(raw, |ui| draw(ui));
        out.textures_delta.clear();

        let canvas = egui::LayerId::background();
        let over_popup = ctx.layer_id_at(pos);
        assert!(
            over_popup.map(|l| l != canvas).unwrap_or(false),
            "鼠标在弹出层上时应归属弹层，而不是画布（实际 {over_popup:?}）"
        );
        // 弹层之外仍是画布
        let outside = ctx.layer_id_at(egui::pos2(700.0, 550.0));
        assert_eq!(outside, Some(canvas), "弹层外应还是画布层");
    }

    #[test]
    fn cloud_points_bulge_outward_and_are_smooth() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(220.0, 120.0));
        let bump = 14.0;
        let pts = cloud_path(&rect_pts_closed(rect), bump);
        assert!(pts.len() > 40, "云线点太少：{}", pts.len());
        let mut outside = 0;
        for p in &pts {
            // 允许在矩形边上，或向外凸出不超过 bump
            let dx = (rect.left() - p.x).max(p.x - rect.right()).max(0.0);
            let dy = (rect.top() - p.y).max(p.y - rect.bottom()).max(0.0);
            let d = (dx * dx + dy * dy).sqrt();
            // 波浪半径取决于每条边的等分步长，最多约 bump*1.15
            assert!(d <= bump * 1.2, "点凸出过多: {p:?} d={d}");
            if d > 0.5 {
                outside += 1;
            }
        }
        // 大部分点应该凸在外面（形成波浪），而不是全在矩形边上
        assert!(
            outside > pts.len() / 3,
            "云线几乎没有波浪：outside={outside}/{}",
            pts.len()
        );
        // 相邻点间距应平滑（无锯齿跳变）
        for w in pts.windows(2) {
            let d = w[0].distance(w[1]);
            assert!(d < bump, "相邻点跳变过大: {d}");
        }
    }

    /// 标签引线：贴在框边的那一段必须**横平竖直**，肘点落在框边法向上。
    #[test]
    fn label_leader_starts_axis_parallel() {
        let r = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(80.0, 30.0));
        // 落点在右边：贴在**右边中点**、肩线水平
        let pts = label_leader(r, egui::pos2(300.0, 110.0), 12.0);
        assert_eq!(pts.len(), 3);
        assert!((pts[0].x - r.right()).abs() < 1e-3, "应贴右边: {:?}", pts[0]);
        assert!((pts[0].y - r.center().y).abs() < 1e-3, "应接在右边中点: {:?}", pts[0]);
        assert!((pts[0].y - pts[1].y).abs() < 1e-3, "肩线应水平: {pts:?}");
        assert!((pts[1].x - (r.right() + 12.0)).abs() < 1e-3, "肘点在外侧: {pts:?}");
        assert_eq!(*pts.last().unwrap(), egui::pos2(300.0, 110.0), "末端就是落点");

        // 落点在左边：贴左边框
        let pts = label_leader(r, egui::pos2(-40.0, 120.0), 12.0);
        assert!((pts[0].x - r.left()).abs() < 1e-3, "应贴左边: {:?}", pts[0]);
        // 落点在下方：贴下边中点、肩线竖直
        let pts = label_leader(r, egui::pos2(140.0, 300.0), 12.0);
        assert!((pts[0].y - r.bottom()).abs() < 1e-3, "应贴下边: {:?}", pts[0]);
        assert!((pts[0].x - r.center().x).abs() < 1e-3, "应接在下边中点: {:?}", pts[0]);
        assert!((pts[0].x - pts[1].x).abs() < 1e-3, "肩线应竖直: {pts:?}");
    }

    #[test]
    fn multiply_color_math() {
        let a = egui::Color32::from_rgba_unmultiplied(255, 128, 0, 255);
        let b = egui::Color32::from_rgb(128, 128, 128);
        let m = geometry::multiply_color(a, b);
        assert!((m.r() as i32 - 128).abs() <= 1, "r={}", m.r());
        assert!((m.g() as i32 - 64).abs() <= 1, "g={}", m.g());
        assert_eq!(m.b(), 0);
        assert_eq!(m.a(), 255);
    }

    /// 回归：半透明填充色的网格顶点颜色必须与设置的颜色一致
    /// （之前用了预乘通道，导致颜色被二次预乘、明显发暗）。
    #[test]
    fn fill_mesh_keeps_straight_color_with_alpha() {
        let poly = vec![
            egui::pos2(0.0, 0.0),
            egui::pos2(100.0, 0.0),
            egui::pos2(100.0, 100.0),
            egui::pos2(0.0, 100.0),
        ];
        let want = egui::Color32::from_rgba_unmultiplied(230, 40, 20, 60);
        let mesh = geometry::fill_mesh(&poly, want, false).unwrap();
        for v in &mesh.vertices {
            let [r, g, b, a] = v.color.to_srgba_unmultiplied();
            // Color32 内部预乘存储，低透明度下往返有量化误差（约 ±5）
            assert!((r as i32 - 230).abs() <= 6, "r={r}");
            assert!((g as i32 - 40).abs() <= 6, "g={g}");
            assert!((b as i32 - 20).abs() <= 6, "b={b}");
            assert_eq!(a, 60, "alpha 不能变");
        }
    }

    /// 正片叠底乘白色应保持原色（alpha 不变）
    /// 正片叠底网格：必须带上页面纹理和正确的 UV，否则就退化成纯色了
    #[test]
    fn fill_mesh_uv_maps_to_page_texture() {
        let page = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(200.0, 400.0));
        let poly = vec![
            egui::pos2(150.0, 150.0),
            egui::pos2(250.0, 150.0),
            egui::pos2(250.0, 250.0),
            egui::pos2(150.0, 250.0),
        ];
        let tex = egui::TextureId::User(7);
        let mesh = geometry::fill_mesh_uv(&poly, egui::Color32::RED, false, tex, |p| {
            egui::pos2(
                (p.x - page.left()) / page.width(),
                (p.y - page.top()) / page.height(),
            )
        })
        .unwrap();

        assert_eq!(mesh.texture_id, tex, "必须绑定页面纹理");
        for v in &mesh.vertices {
            let want = egui::pos2(
                (v.pos.x - page.left()) / page.width(),
                (v.pos.y - page.top()) / page.height(),
            );
            assert!((v.uv.x - want.x).abs() < 1e-5 && (v.uv.y - want.y).abs() < 1e-5);
            // UV 必须落在页面范围内（否则会采样到边缘/空白）
            assert!((0.0..=1.0).contains(&v.uv.x) && (0.0..=1.0).contains(&v.uv.y));
        }
    }

    #[test]
    fn multiply_white_is_identity_with_alpha() {
        let a = egui::Color32::from_rgba_unmultiplied(200, 100, 50, 80);
        let m = geometry::multiply_color(a, egui::Color32::WHITE);
        let (x, y) = (a.to_srgba_unmultiplied(), m.to_srgba_unmultiplied());
        assert_eq!(x, y);
    }

    #[test]
    fn fill_mesh_sampled_multiplies_vertex_colors() {
        let poly = vec![
            egui::pos2(0.0, 0.0),
            egui::pos2(100.0, 0.0),
            egui::pos2(100.0, 100.0),
            egui::pos2(0.0, 100.0),
        ];
        let base = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 255);
        let mesh = geometry::fill_mesh_sampled(&poly, base, false, |_| {
            egui::Color32::from_rgb(128, 128, 128)
        })
        .unwrap();
        for v in &mesh.vertices {
            assert_eq!(v.color.r(), 128);
            assert_eq!(v.color.a(), 255);
        }
    }

    #[test]
    fn straight_edge_samples_two_points() {
        let a = Pt::new(0.0, 0.0);
        let b = Pt::new(100.0, 0.0);
        assert_eq!(Shape::sample_arc(a, b, 0.0).len(), 2);
        assert_eq!(Shape::sample_arc(a, b, 0.2).len(), Shape::ARC_SAMPLES + 1);
    }

    #[test]
    fn straight_edge_midpoint_is_center() {
        let s = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(50.0, 80.0),
        ]);
        let m = s.edge_midpoint(0).unwrap();
        assert!((m.x - 50.0).abs() < 1e-3 && m.y.abs() < 1e-3, "实际 {m:?}");
    }

