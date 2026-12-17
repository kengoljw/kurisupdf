    use super::*;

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
        let img = image::load_from_memory(include_bytes!("../../assets/icon.png"))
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
        let ico = include_bytes!("../../assets/icon.ico");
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
    #[ignore = "needs pdfium.dll"]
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
    #[ignore = "needs pdfium.dll"]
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

