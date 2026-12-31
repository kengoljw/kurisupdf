    use super::*;

    /// 文字/标签「更多」含行距，且面板高度随之增长。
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
        let est = props_panel_height(true, false);
        assert!(h <= est + 2.0, "实际 {h} 超过估算 {est}（会画到框外）");
    }

    /// 按参考点缩放：三下点完图片宽度等于两点距离，基点不动。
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
        // 基点图片左下角，缩放后须原地不动
        app.scale_ref_click(0, Pt::new(100.0, 100.0));
        app.scale_ref_click(0, Pt::new(0.0, 500.0));
        // 参考点相距 400：图片宽度 200 → 400
        app.scale_ref_click(0, Pt::new(400.0, 500.0));

        assert!(app.scale_ref.is_none(), "第三下之后应该退出取点");
        let (a, b) = match &app.annot.get(id).unwrap().shape {
            Shape::Image { a, b, .. } => (*a, *b),
            other => panic!("形状变了：{other:?}"),
        };
        assert!((b.x - a.x - 400.0).abs() < 1e-3, "宽度应等于参考距离：{}", b.x - a.x);
        assert!((b.y - a.y - 320.0).abs() < 1e-3, "高度按同一比例：{}", b.y - a.y);
        assert!((a.x - 100.0).abs() < 1e-3 && (a.y - 100.0).abs() < 1e-3, "基点不能动");
        // 撤销须回退整次缩放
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
        app.scale_ref = None; // Esc 即清除 scale_ref
        let (a, b) = match &app.annot.get(id).unwrap().shape {
            Shape::Image { a, b, .. } => (*a, *b),
            other => panic!("形状变了：{other:?}"),
        };
        assert!((b.x - a.x - 200.0).abs() < 1e-3);
        assert!((a.x - 100.0).abs() < 1e-3);
    }

    /// 参考点重合（距离 0）须拒绝，不能缩成一条线。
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

    /// R4-2/R4-11 端到端：带填充的矩形标注经缓存网格离屏光栅化后真的画出颜色，多帧只建一次网格。
    #[test]
    fn offscreen_cached_annotation_really_paints() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.dims_known = vec![true];
        app.scale = 1.0;
        let mut style = Style::default();
        style.fill = Some([220, 30, 30]);
        style.fill_alpha = 200;
        app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 300.0),
            },
            style,
        );
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let img = offscreen([400.0, 400.0], |ui| {
            let p = ui.painter().with_clip_rect(avail);
            app.draw_annotations(&p, avail, None);
        })
        .image();
        // 屏幕 y 上下翻转：PDF y 100..300 落在屏幕 y 100..300
        let px = img.get_pixel(200, 200);
        assert!(
            px[0] > 150 && px[0] > px[1] + 60 && px[0] > px[2] + 60,
            "矩形填充没画出来：{px:?}"
        );
        assert_eq!(app.mesh_cache.borrow().builds, 1, "多帧应只重建一次网格");
        assert_eq!(app.mesh_cache.borrow().len(), 1);
    }

    /// 叠加模式“多重”：流式渲染的页面会有多条纹理横条，必须逐条贴图并裁剪，
    /// 不能因为不是单张纹理就退回普通纯色填充。
    #[test]
    fn multiply_fill_samples_multi_strip_page_texture() {
        let ctx = egui::Context::default();
        crate::fonts::setup_chinese_fonts(&ctx);
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.dims_known = vec![true];
        app.scale = 1.0;
        app.offset = egui::Vec2::ZERO;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let top_tex = ctx.load_texture(
            "strip-top",
            egui::ColorImage::filled([400, 200], egui::Color32::from_rgb(255, 0, 0)),
            egui::TextureOptions::LINEAR,
        );
        let bottom_tex = ctx.load_texture(
            "strip-bottom",
            egui::ColorImage::filled([400, 200], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        app.page_textures.insert(
            (0, 0),
            crate::doc_state::PageTex {
                width_px: 400,
                height_px: 400,
                strips: vec![
                    crate::doc_state::StripTex {
                        tex: top_tex,
                        y: 0,
                        h: 200,
                    },
                    crate::doc_state::StripTex {
                        tex: bottom_tex,
                        y: 200,
                        h: 200,
                    },
                ],
                color: None,
            },
        );
        let mut style = Style::default();
        style.fill = Some([128, 128, 128]);
        style.fill_alpha = 255;
        style.set_blend(kurisupdf::annotations::BlendMode::Multiply);
        app.annot.add(
            0,
            Shape::polygon(vec![
                Pt::new(10.0, 390.0),
                Pt::new(390.0, 390.0),
                Pt::new(390.0, 10.0),
                Pt::new(10.0, 10.0),
            ]),
            style,
        );
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(avail);
        let mut soft = kurisupdf::softrender::Textures::new();
        let mut canvas = None;
        for _ in 0..3 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                let p = ui.painter().with_clip_rect(avail);
                app.draw_annotations(&p, avail, None);
            });
            canvas = Some(kurisupdf::softrender::render(&ctx, &out, &mut soft, 2));
            out.textures_delta.clear();
        }
        let img = canvas.unwrap().image();
        let top = img.get_pixel(200, 100);
        let bottom = img.get_pixel(200, 300);
        // 上半页红底 × 灰色填充 = 暗红；若退回普通填充会是纯灰。
        assert!(
            top[0] > 100 && top[1] < 40 && top[2] < 40,
            "多重填充没有与页面纹理相乘（上半页应为暗红）：{top:?}"
        );
        // 下半页白底 × 灰色填充 = 灰。
        assert!(
            (bottom[0] as i32 - 128).abs() <= 12
                && (bottom[1] as i32 - 128).abs() <= 12
                && (bottom[2] as i32 - 128).abs() <= 12,
            "下半页白底多重后应保持灰色：{bottom:?}"
        );
    }

    /// 不透明度必须覆盖整个面积显示：opacity=0 时面积文字和淡填充都要消失（多边形与测面积都测）。
    #[test]
    fn opacity_zero_hides_area_overlay_and_text() {
        let pts = vec![
            Pt::new(100.0, 100.0),
            Pt::new(300.0, 100.0),
            Pt::new(300.0, 300.0),
            Pt::new(100.0, 300.0),
        ];
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let shapes = [
            (
                "多边形显示面积",
                Shape::Polygon {
                    points: pts.clone(),
                    bulges: vec![0.0; 4],
                },
                true,
            ),
            ("测面积对象", Shape::measure_area(pts), false),
        ];
        for (name, shape, show_measure) in shapes {
            let mut center_pixels = Vec::new();
            for opacity in [0u8, 255u8] {
                let mut app = test_app();
                app.page_dims = vec![(400.0, 400.0)];
                app.dims_known = vec![true];
                app.scale = 1.0;
                let mut style = Style::default();
                style.fill = Some([40, 60, 200]);
                style.fill_alpha = 255;
                style.show_measure = show_measure;
                style.opacity = opacity;
                app.annot.add(0, shape.clone(), style);
                let img = offscreen([400.0, 400.0], |ui| {
                    let p = ui.painter().with_clip_rect(avail);
                    app.draw_annotations(&p, avail, None);
                })
                .image();
                // 选一个落在面积文字/填充里的中心像素，并和空白角落比较。
                let corner = img.get_pixel(2, 2);
                let center = img.get_pixel(200, 200);
                if opacity == 0 {
                    assert_eq!(
                        *center, *corner,
                        "{name}: 不透明度 0% 时面积文字/填充不应还显示：center={center:?}, bg={corner:?}"
                    );
                } else {
                    assert_ne!(
                        *center, *corner,
                        "{name}: 不透明度 100% 时应画出面积文字/填充"
                    );
                }
                center_pixels.push(*center);
            }
            assert_ne!(center_pixels[0], center_pixels[1]);
        }
    }

    // 离屏光栅化：纯 CPU，不开窗口、不依赖显卡驱动

    /// 跑 3 帧后用 softrender（纯 CPU）光栅化最后一帧，字体/主题/面板位置才稳定。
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

    /// 造一个属性面板环境（不打开 PDF，只测界面）。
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

    /// 节点命令浮条：选中边后在节点旁离屏画出浮条（CPU 离屏），主属性面板不再含节点行。
    #[test]
    fn offscreen_node_bar_floats_near_node() {
        let shape = Shape::polyline(vec![
            Pt::new(150.0, 220.0),
            Pt::new(360.0, 260.0),
            Pt::new(250.0, 320.0),
        ]);
        let mut bar_app = props_demo_app(shape.clone());
        bar_app.annot.sub = kurisupdf::annotations::SubSel::Edge(0);
        let mut no_app = props_demo_app(shape);
        let img_bar = offscreen([440.0, 460.0], |ui| {
            bar_app.props_window(ui.ctx());
            bar_app.node_bar_window(ui.ctx());
        })
        .image();
        let img_no = offscreen([440.0, 460.0], |ui| {
            no_app.props_window(ui.ctx());
            no_app.node_bar_window(ui.ctx());
        })
        .image();
        let mut diff = 0usize;
        let mut lo = (u32::MAX, u32::MAX);
        let mut hi = (0u32, 0u32);
        for (x, y, p) in img_bar.enumerate_pixels() {
            let q = img_no.get_pixel(x, y);
            let d = (p[0] as i32 - q[0] as i32).abs()
                + (p[1] as i32 - q[1] as i32).abs()
                + (p[2] as i32 - q[2] as i32).abs();
            if d > 24 {
                diff += 1;
                lo = (lo.0.min(x), lo.1.min(y));
                hi = (hi.0.max(x), hi.1.max(y));
            }
        }
        assert!(diff > 80, "节点命令浮条没画出来（diff={diff} 像素）");
        let id = bar_app.annot.selected.unwrap();
        let a = bar_app.annot.get(id).unwrap();
        let sp = bar_app
            .pdf_to_screen(
                0,
                a.rot_pt(a.shape.edge_midpoint(0).unwrap()),
                bar_app.last_viewport,
            )
            .unwrap();
        let cx = (lo.0 + hi.0) as f32 * 0.5;
        let cy = (lo.1 + hi.1) as f32 * 0.5;
        assert!(
            (cx - sp.x).abs() < 200.0 && (cy - sp.y).abs() < 90.0,
            "节点命令浮条应画在节点 {sp:?} 旁，实际差异区中心 ({cx}, {cy})"
        );
        if std::env::var("KURISU_KITTEST_OUT").is_ok() {
            std::fs::create_dir_all("target/offscreen").ok();
            img_bar.save("target/offscreen/node_bar.png").ok();
            img_no.save("target/offscreen/no_node_bar.png").ok();
        }
    }

    /// 多边形属性面板预览：填充色块窗格 + 底栏“A”命令按钮（CPU 离屏）。
    #[test]
    fn offscreen_polygon_props_panel_preview() {
        let mut app = props_demo_app(Shape::polygon(vec![
            Pt::new(120.0, 120.0),
            Pt::new(320.0, 140.0),
            Pt::new(280.0, 300.0),
            Pt::new(130.0, 280.0),
        ]));
        let id = app.annot.selected.unwrap();
        let a = app.annot.get_mut(id).unwrap();
        a.style.fill = Some([40, 60, 200]);
        app.annot.style.fill = Some([40, 60, 200]);
        app.annot.style.show_measure = true;
        app.annot.sub = kurisupdf::annotations::SubSel::Vertex(0);
        let img = offscreen([440.0, 460.0], |ui| {
            app.props_window(ui.ctx());
            app.node_bar_window(ui.ctx());
        })
        .image();
        if std::env::var("KURISU_KITTEST_OUT").is_ok() {
            std::fs::create_dir_all("target/offscreen").ok();
            img.save("target/offscreen/polygon_panel.png").ok();
        }
        let distinct = img
            .pixels()
            .map(|p| [p[0], p[1], p[2]])
            .collect::<std::collections::HashSet<_>>();
        assert!(distinct.len() > 40, "面板/浮条几乎没画东西：{} 种颜色", distinct.len());
    }

    /// 属性面板各行“说明 / 数字框 / 滑竿”三列对齐；叠加/填充规则/端点都做成底栏图标；总长不在面板里。
    #[test]
    fn props_numeric_rows_align_columns_and_layer_is_icon() {
        for name in ["layer", "blend"] {
            assert!(icons::exists(name), "底栏命令图标 {name} 应能解析");
        }
        let mut app = props_demo_app(Shape::polyline(vec![
            Pt::new(100.0, 220.0),
            Pt::new(300.0, 260.0),
            Pt::new(240.0, 320.0),
        ]));
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 60.0), egui::vec2(900.0, 600.0));
        app.pointer_pos = Some(egui::pos2(450.0, 300.0));
        app.annot.style.show_measure = true;
        let ctx = egui::Context::default();
        crate::fonts::setup_chinese_fonts(&ctx);
        let mut raw = egui::RawInput::default();
        raw.screen_rect =
            Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0)));
        raw.events.push(egui::Event::PointerMoved(app.pointer_pos.unwrap()));
        let mut labels: Vec<(String, egui::Pos2)> = Vec::new();
        let mut boxes: Vec<egui::Rect> = Vec::new();
        let mut rails: Vec<egui::Rect> = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                app.props_window(ui.ctx());
            });
            fn go(
                shape: &egui::Shape,
                labels: &mut Vec<(String, egui::Pos2)>,
                boxes: &mut Vec<egui::Rect>,
                rails: &mut Vec<egui::Rect>,
            ) {
                match shape {
                    egui::Shape::Text(t) => {
                        labels.push((t.galley.job.text.clone(), t.pos));
                    }
                    egui::Shape::Rect(r) if (r.rect.height() - 20.0).abs() < 2.0 => {
                        boxes.push(r.rect);
                    }
                    egui::Shape::Rect(r) if r.rect.height() <= 8.0 && r.rect.width() > 20.0 => {
                        rails.push(r.rect);
                    }
                    egui::Shape::Vec(v) => {
                        for s in v {
                            go(s, labels, boxes, rails);
                        }
                    }
                    _ => {}
                }
            }
            labels.clear();
            boxes.clear();
            rails.clear();
            for c in &out.shapes {
                go(&c.shape, &mut labels, &mut boxes, &mut rails);
            }
            out.textures_delta.clear();
        }
        let label_x: Vec<f32> = ["线宽", "不透明", "旋转", "标注偏移"]
            .iter()
            .map(|want| {
                let xs: Vec<f32> = labels
                    .iter()
                    .filter(|(t, _)| t == want)
                    .map(|(_, p)| p.x)
                    .collect();
                assert!(!xs.is_empty(), "属性面板缺少说明「{want}」：{labels:?}");
                xs[0]
            })
            .collect();
        for x in &label_x {
            assert!((x - label_x[0]).abs() < 0.5, "说明列未对齐：{label_x:?}");
        }
        assert!(
            !labels.iter().any(|(t, _)| t == "字号"),
            "折线没有文字时不应显示无效的「字号」：{labels:?}"
        );
        for gone in ["叠加", "常规", "多重", "总长", "实线", "非零", "奇偶"] {
            assert!(
                !labels.iter().any(|(t, _)| t.contains(gone)),
                "底栏图标化后正文不应再出现「{gone}」：{labels:?}"
            );
        }
        // 数字框列（线宽/不透明/旋转/标注偏移）左边与宽度一致。
        let num_boxes: Vec<egui::Rect> = boxes
            .iter()
            .copied()
            .filter(|r| (r.width() - 66.0).abs() < 0.8)
            .collect();
        assert!(num_boxes.len() >= 4, "数字框数量不足：{num_boxes:?}");
        let x0 = num_boxes[0].min.x;
        assert!(
            num_boxes.iter().all(|r| (r.min.x - x0).abs() < 0.5),
            "数字框未对齐：{num_boxes:?}"
        );
        // 滑竿长度必须真正吃掉行内剩余宽度（egui Slider 认 spacing.slider_width，不是 add_sized）。
        assert!(!rails.is_empty(), "应能检测到滑竿轨道矩形：{rails:?}");
        let max_rail = rails.iter().map(|r| r.width()).fold(0.0f32, f32::max);
        assert!(
            max_rail > 64.0 && max_rail <= 82.0,
            "滑竿应随剩余宽度变长但仍截在约 80px（截图黄线处）：rails={rails:?}"
        );
        // 各行滑竿宽度一致（说明/数字列固定，剩余空间全给滑竿）。
        let rail_w0 = rails[0].width();
        assert!(
            rails.iter().all(|r| (r.width() - rail_w0).abs() < 1.0),
            "各行滑竿宽度应一致：{rails:?}"
        );
        // 底栏命令变长（端点/长度/单位）时面板自动加宽，给滑竿留出更多剩余宽度。
        let rect = app.props_rect.expect("面板应显示");
        assert!(
            rect.width() > PROPS_W + 10.0,
            "折线带长度命令时底栏较长，面板应加宽以容纳并让滑竿自适应：{rect:?}"
        );
        assert!(
            max_rail <= 82.0,
            "底栏变长后滑竿不应无限拉长，应停在约 80px：max_rail={max_rail}"
        );
        // 面板默认贴在标注对象右上角（此视口右侧有空间）。
        let id = app.annot.selected.unwrap();
        let bbox = app
            .annot
            .get(id)
            .map(|a| a.shape.bounds())
            .unwrap();
        let p0 = app.pdf_to_screen(0, bbox.0, app.last_viewport).unwrap();
        let p1 = app.pdf_to_screen(0, bbox.1, app.last_viewport).unwrap();
        let shape_rect = egui::Rect::from_two_pos(p0, p1).expand(8.0);
        assert!(
            (rect.min.x - (shape_rect.right() + 10.0)).abs() < 1.5
                && (rect.min.y - shape_rect.top()).abs() < 1.5,
            "属性面板默认应在对象右上角：panel={rect:?}, shape={shape_rect:?}"
        );
        if std::env::var("KURISU_KITTEST_OUT").is_ok() {
            let img = offscreen([1000.0, 700.0], |ui| {
                app.props_window(ui.ctx());
            })
            .image();
            std::fs::create_dir_all("target/offscreen").ok();
            img.save("target/offscreen/props_align.png").ok();
        }
    }

    /// 文字/标签保留有效的「字号」；叠加/端点/填充规则图标渲染互不相同。
    #[test]
    fn text_panel_keeps_font_size_and_bottom_line_style_icon() {
        let mut app = props_demo_app(Shape::Text {
            pos: Pt::new(180.0, 300.0),
            text: "标注".into(),
        });
        app.annot.style.font_size = 18.0;
        let ctx = egui::Context::default();
        crate::fonts::setup_chinese_fonts(&ctx);
        let mut raw = egui::RawInput::default();
        raw.screen_rect =
            Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 460.0)));
        raw.events.push(egui::Event::PointerMoved(app.pointer_pos.unwrap()));
        let mut labels: Vec<String> = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                app.props_window(ui.ctx());
            });
            fn go(shape: &egui::Shape, labels: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => labels.push(t.galley.job.text.clone()),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            go(s, labels);
                        }
                    }
                    _ => {}
                }
            }
            labels.clear();
            for c in &out.shapes {
                go(&c.shape, &mut labels);
            }
            out.textures_delta.clear();
        }
        assert!(labels.iter().any(|t| t == "字号"), "文字对象应有字号：{labels:?}");
        for gone in ["叠加", "常规", "多重", "总长"] {
            assert!(
                !labels.iter().any(|t| t.contains(gone)),
                "文字面板正文不应再出现「{gone}」：{labels:?}"
            );
        }
        assert!(icons::exists("blend"), "应有叠加模式图标");

        // 字号确实生效：12pt 与 24pt 的绘制字高应明显不同。
        let size_ctx = egui::Context::default();
        crate::fonts::setup_chinese_fonts(&size_ctx);
        let paint_font_px = |fs: f32| -> f32 {
            let mut st = Style::default();
            st.font_size = fs;
            let color = app.stroke_color(&st);
            let mut out = size_ctx.run_ui(egui::RawInput::default(), |ui| {
                app.paint_text(ui.painter(), egui::pos2(10.0, 10.0), "尺", &st, color, true, 0.0);
            });
            let mut px = 0.0;
            fn go(shape: &egui::Shape, px: &mut f32) {
                match shape {
                    egui::Shape::Text(t) => {
                        if let Some(sec) = t.galley.job.sections.first() {
                            *px = sec.format.font_id.size;
                        }
                    }
                    egui::Shape::Vec(v) => {
                        for s in v {
                            go(s, px);
                        }
                    }
                    _ => {}
                }
            }
            for c in &out.shapes {
                go(&c.shape, &mut px);
            }
            out.textures_delta.clear();
            px
        };
        let px12 = paint_font_px(12.0);
        let px24 = paint_font_px(24.0);
        assert!(px12 > 5.0 && px24 > px12 * 1.8, "字号 12→24 应放大绘制文字：{px12} → {px24}");
    }

    /// 叠加模式、填充规则、始末端点图标都用同一套 20×20 图标样式绘制，且各类型可区分。
    #[test]
    fn bottom_icon_samples_distinguish_modes_and_endpoints() {
        let images = |name: &str, render: &mut dyn FnMut(&mut egui::Ui)| -> Vec<[u8; 4]> {
            let img = offscreen([20.0, 20.0], |ui| render(ui)).image();
            if std::env::var("KURISU_KITTEST_OUT").is_ok() {
                std::fs::create_dir_all("target/offscreen").ok();
                img.save(format!("target/offscreen/{name}.png")).ok();
            }
            img.pixels().map(|p| p.0).collect()
        };
        let mut r_norm = |ui: &mut egui::Ui| {
            let _ = crate::app_props::fill_rule_button(ui, false, "");
        };
        let mut r_even = |ui: &mut egui::Ui| {
            let _ = crate::app_props::fill_rule_button(ui, true, "");
        };
        let img_norm = images("fill_rule_nonzero", &mut r_norm);
        let img_even = images("fill_rule_evenodd", &mut r_even);
        assert_ne!(img_norm, img_even, "非零环绕与奇偶规则的图标应不同");

        let mut endpoint_imgs = Vec::new();
        for kind in kurisupdf::annotations::AnchorStyle::ALL {
            let mut r = |ui: &mut egui::Ui| {
                let _ = crate::app_props::endpoint_style_button(ui, kind, true, "");
            };
            let img = images(&format!("endpoint_{kind:?}"), &mut r);
            endpoint_imgs.push((kind, img));
        }
        for i in 0..endpoint_imgs.len() {
            for j in (i + 1)..endpoint_imgs.len() {
                assert_ne!(
                    endpoint_imgs[i].1, endpoint_imgs[j].1,
                    "端点 {:?} 与 {:?} 的图标不应相同",
                    endpoint_imgs[i].0, endpoint_imgs[j].0
                );
            }
        }
        // 同一端点形状在“起点/终点”两个位置上也应能看出左右区别（即使都是“无”）。
        for kind in kurisupdf::annotations::AnchorStyle::ALL {
            let mut r_start = |ui: &mut egui::Ui| {
                let _ = crate::app_props::endpoint_style_button(ui, kind, true, "");
            };
            let mut r_end = |ui: &mut egui::Ui| {
                let _ = crate::app_props::endpoint_style_button(ui, kind, false, "");
            };
            assert_ne!(
                images(&format!("endpoint_{kind:?}_start"), &mut r_start),
                images(&format!("endpoint_{kind:?}_end"), &mut r_end),
                "{kind:?} 的起点/终点图标应有左右区别"
            );
        }
    }

    /// 箭头/折线端点形状：旧项目 JSON 默认兼容；画布上端点形状可见。
    #[test]
    fn endpoint_shapes_paint_and_old_json_defaults() {
        let old_arrow: Shape = serde_json::from_str(
            r#"{"Arrow":{"a":{"x":0.0,"y":0.0},"b":{"x":40.0,"y":0.0},"bulge":0.0}}"#,
        )
        .expect("旧箭头 JSON 应兼容");
        match old_arrow {
            Shape::Arrow { start_anchor, end_anchor, .. } => {
                assert_eq!(start_anchor, kurisupdf::annotations::AnchorStyle::None);
                assert_eq!(end_anchor, kurisupdf::annotations::AnchorStyle::Arrow);
            }
            other => panic!("解析成了 {other:?}"),
        }
        let old_poly: Shape = serde_json::from_str(
            r#"{"Polyline":{"points":[{"x":0.0,"y":0.0},{"x":40.0,"y":0.0}],"bulges":[0.0,0.0]}}"#,
        )
        .expect("旧折线 JSON 应兼容");
        match old_poly {
            Shape::Polyline { start_anchor, end_anchor, .. } => {
                assert_eq!(start_anchor, kurisupdf::annotations::AnchorStyle::None);
                assert_eq!(end_anchor, kurisupdf::annotations::AnchorStyle::None);
            }
            other => panic!("解析成了 {other:?}"),
        }

        let render = |start: kurisupdf::annotations::AnchorStyle,
                      end: kurisupdf::annotations::AnchorStyle|
         -> Vec<[u8; 4]> {
            let mut app = test_app();
            app.page_dims = vec![(200.0, 100.0)];
            app.dims_known = vec![true];
            app.scale = 1.0;
            app.annot.add(
                0,
                Shape::Polyline {
                    points: vec![Pt::new(20.0, 50.0), Pt::new(180.0, 50.0)],
                    bulges: vec![0.0, 0.0],
                    start_anchor: start,
                    end_anchor: end,
                },
                Style::default(),
            );
            let img = offscreen([220.0, 120.0], |ui| {
                let avail = ui.max_rect();
                let painter = ui.painter_at(avail);
                app.draw_annotations(&painter, avail, None);
            })
            .image();
            img.pixels().map(|p| p.0).collect()
        };
        use kurisupdf::annotations::AnchorStyle;
        let none = render(AnchorStyle::None, AnchorStyle::None);
        let arrow = render(AnchorStyle::None, AnchorStyle::Arrow);
        let dot = render(AnchorStyle::Dot, AnchorStyle::Square);
        let diff = |a: &[[u8; 4]], b: &[[u8; 4]]| -> usize {
            a.iter()
                .zip(b)
                .filter(|(p, q)| {
                    (p[0] as i32 - q[0] as i32).abs()
                        + (p[1] as i32 - q[1] as i32).abs()
                        + (p[2] as i32 - q[2] as i32).abs()
                        > 24
                })
                .count()
        };
        assert!(diff(&none, &arrow) > 20, "终点箭头应画出来");
        assert!(diff(&none, &dot) > 20, "起点圆点/终点方块应画出来");
        assert!(diff(&arrow, &dot) > 20, "不同端点形状应可区分");
    }

    /// 悬停在线段上显示总长，3 秒后消失，离开再悬停可重新显示。
    #[test]
    fn hover_over_segment_shows_total_then_expires_after_three_seconds() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.dims_known = vec![true];
        app.scale = 1.0;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(440.0, 460.0));
        app.last_viewport = avail;
        app.annot.scale.mm_per_pt = 1.0;
        app.annot.add(
            0,
            Shape::polyline(vec![
                Pt::new(80.0, 300.0),
                Pt::new(200.0, 300.0),
                Pt::new(200.0, 180.0),
            ]),
            Style::default(),
        );
        let on_line = app
            .pdf_to_screen(0, Pt::new(140.0, 300.0), avail)
            .expect("线段中点应在屏幕上");
        let t0 = std::time::Instant::now();
        app.update_hover_len_at(avail, Some(on_line), t0, true);
        let hint = app.hover_len_hint.as_ref().expect("悬停线段应显示总长");
        assert!(hint.text.contains("240"), "总长应约 240：{}", hint.text);
        app.update_hover_len_at(avail, Some(on_line), t0 + std::time::Duration::from_millis(2500), true);
        assert!(app.hover_len_hint.is_some(), "未到 3 秒应还显示");
        // 浮签文字画在鼠标旁
        let ctx = egui::Context::default();
        crate::fonts::setup_chinese_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.paint_hover_len_hint(ui.painter(), avail);
        });
        let mut painted = Vec::new();
        fn go(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        go(s, out);
                    }
                }
                _ => {}
            }
        }
        for c in &out.shapes {
            go(&c.shape, &mut painted);
        }
        out.textures_delta.clear();
        assert!(painted.iter().any(|t| t.starts_with("总长")), "应画出「总长 …」：{painted:?}");

        app.update_hover_len_at(avail, Some(on_line), t0 + std::time::Duration::from_millis(3100), true);
        assert!(app.hover_len_hint.is_none(), "过 3 秒应消失");
        app.update_hover_len_at(avail, Some(on_line), t0 + std::time::Duration::from_millis(3300), true);
        assert!(app.hover_len_hint.is_none(), "一直停在同一线段上不应重新弹出");
        let away = app.pdf_to_screen(0, Pt::new(10.0, 10.0), avail).unwrap();
        app.update_hover_len_at(avail, Some(away), t0 + std::time::Duration::from_millis(3400), true);
        assert!(app.hover_len_hovered.is_none());
        app.update_hover_len_at(avail, Some(away), t0 + std::time::Duration::from_millis(3500), true);
        app.update_hover_len_at(avail, Some(on_line), t0 + std::time::Duration::from_millis(3600), true);
        assert!(app.hover_len_hint.is_some(), "离开后重新悬停应再次显示");
    }

    /// 新建空白 PDF：A0~A4 图幅与横向/纵向尺寸换算正确，生成的 PDF 页面尺寸一致。
    #[test]
    fn blank_pdf_paper_sizes_and_orientation() {
        let (w, h) = crate::PaperSize::A3.size_pt(false);
        assert!((w - 297.0 * 72.0 / 25.4).abs() < 0.01);
        assert!((h - 420.0 * 72.0 / 25.4).abs() < 0.01);
        let (lw, lh) = crate::PaperSize::A3.size_pt(true);
        assert!((lw - h).abs() < 0.01 && (lh - w).abs() < 0.01, "横向应交换宽高");
        let bytes = crate::app_files::build_blank_pdf_bytes(lw, lh).expect("生成空白 PDF");
        let doc = lopdf::Document::load_mem(&bytes).expect("应能重新载入空白 PDF");
        let (pw, ph) = kurisupdf::pdfedit::page_size(&doc, 0);
        assert!((pw - lw).abs() < 0.1 && (ph - lh).abs() < 0.1, "页面尺寸应一致：{pw}×{ph}");

        let mut app = test_app();
        let ctx = egui::Context::default();
        app.new_blank_pdf(&ctx);
        let d = app.blank_pdf_dialog.as_ref().expect("应打开新建空白 PDF 对话框");
        assert_eq!(d.paper, crate::PaperSize::A4);
        assert!(!d.landscape);
        // 弹出界面含图幅与方向选项
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        let mut labels = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| app.blank_pdf_dialog_window(ui.ctx()));
            fn go(shape: &egui::Shape, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
                    egui::Shape::Vec(v) => for s in v { go(s, out) },
                    _ => {}
                }
            }
            labels.clear();
            for c in &out.shapes { go(&c.shape, &mut labels); }
            out.textures_delta.clear();
        }
        for want in ["图幅", "A0", "A1", "A2", "A3", "A4", "方向", "纵向", "横向"] {
            assert!(labels.iter().any(|t| t == want), "新建空白 PDF 对话框缺少「{want}」：{labels:?}");
        }
    }

    /// 底栏线型图标直接用当前线型画样线：五种线型渲染结果应各不相同。
    #[test]
    fn line_style_icons_render_each_current_style() {
        let mut images = Vec::new();
        for ls in LineStyle::ALL {
            let img = offscreen([20.0, 20.0], |ui| {
                let _ = crate::app_props::line_style_button(ui, ls, "");
            })
            .image();
            let px: Vec<[u8; 4]> = img.pixels().map(|p| p.0).collect();
            images.push((ls, px));
        }
        for i in 0..images.len() {
            for j in (i + 1)..images.len() {
                assert_ne!(
                    images[i].1, images[j].1,
                    "{:?} 与 {:?} 的线型图标不应一样",
                    images[i].0, images[j].0
                );
            }
        }
    }

    /// 尺寸线偏移按 GB/T 50001 不小于 10mm 渲染（旧项目里的 0/8mm 也夹到 10mm）。
    #[test]
    fn dimension_offset_clamped_to_standard_minimum() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(440.0, 460.0));
        let pts = vec![Pt::new(80.0, 300.0), Pt::new(300.0, 300.0)];
        let bulges = vec![0.0f32];
        fn dim_line_y(app: &PdfApp, pts: &[Pt], bulges: &[f32], offset_mm: f32) -> f32 {
            let mut style = Style::default();
            style.dim_offset_mm = offset_mm;
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.paint_measure_len(
                    ui.painter(),
                    0,
                    app.last_viewport,
                    pts,
                    bulges,
                    &style,
                    Pt::default(),
                );
            });
            let mut ys = Vec::new();
            fn go(shape: &egui::Shape, ys: &mut Vec<f32>) {
                if let egui::Shape::LineSegment { points, .. } = shape {
                    // 尺寸线是横向细实线，取所有水平线段中偏离被测线段最远的那条（不含界线/斜线）
                    if (points[0].y - points[1].y).abs() < 0.01 && (points[0].x - points[1].x).abs() > 100.0 {
                        ys.push(points[0].y);
                    }
                } else if let egui::Shape::Vec(v) = shape {
                    for s in v {
                        go(s, ys);
                    }
                }
            }
            for c in &out.shapes {
                go(&c.shape, &mut ys);
            }
            out.textures_delta.clear();
            ys.into_iter()
                .fold(f32::NAN, |a, b| if a.is_nan() { b } else { a.max(b) })
        }
        let base_y = app.pdf_to_screen(0, pts[0], app.last_viewport).unwrap().y;
        for off in [0.0f32, 8.0, 10.0] {
            let y = dim_line_y(&app, &pts, &bulges, off);
            let dist = (y - base_y).abs();
            let want = 10.0 * crate::MM_TO_PT;
            assert!(
                (dist - want).abs() < 0.6,
                "offset={off}mm 时尺寸线应离线段 10mm（{want}px），实际 {dist}px"
            );
        }
    }

    /// 整个界面（工具栏+画布+面板）都能离屏渲染。
    #[test]
    fn offscreen_full_ui_renders() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        // test_app 默认深色，这里验证浅栗色主题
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
        // 工具栏底色应为浅栗色系（非纯白/纯黑）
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

    /// 无位图时画「渲染中」转圈：页面太小不画，够大才有东西。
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
        // 整页比视口大时提示要落在可见部分
        let huge = egui::Rect::from_min_size(egui::pos2(-400.0, -2000.0), egui::vec2(1684.0, 2384.0));
        assert!(draw(huge) >= 3, "超大页面也要画（画在可见部分）");
    }

    /// 深度放大的请求位图须有限制，否则一张几百 MB、渲好几秒。
    #[test]
    fn render_width_is_capped() {
        let mut app = test_app();
        // 1000 宽窗口：整页图最多渲到屏幕两倍 = 2000px
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 800.0));
        app.page_dims = vec![(1684.0, 2384.0)]; // A1，长宽比 1.415
        app.scale = 1.0;
        assert_eq!(app.page_width_px(0), 1684, "正常缩放不裁");

        // 1200% 想要 20208px，依次被总像素/绝对宽度/屏幕两倍压到 2000
        app.scale = 12.0;
        let w = app.page_width_px(0) as f32;
        assert!(w < 20208.0, "不能真按 1200% 整页渲：{w}");
        assert_eq!(w, 2000.0, "整页图不该超过屏幕的两倍（多出来的分辨率显示不出来）");
        let h = app.page_height_px(0);
        assert!(w * h <= max_render_pixels() * 1.02, "总像素超上限：{w}x{h}");
        // 长宽比须与页面一致，否则变形
        assert!((h / w - 2384.0 / 1684.0).abs() < 0.01, "长宽比变了：{w}x{h}");

        // 宽窗口时屏幕两倍不再是瓶颈，回到总像素/绝对宽度上限
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(5000.0, 3000.0));
        let w = app.page_width_px(0) as f32;
        assert!(w <= 8000.0, "绝对宽度上限也生效：{w}");

        // 窄长页面时总像素上限起作用
        app.page_dims = vec![(100.0, 5000.0)];
        app.scale = 32.0;
        let w = app.page_width_px(0) as f32;
        assert!(w <= 8000.0, "绝对宽度上限：{w}");
        assert!(
            w * app.page_height_px(0) as f32 <= max_render_pixels() * 1.02,
            "总像素上限：{w}"
        );
    }

    /// 缩放时不能清掉已画位图，否则只剩白底、长期无清晰结果。
    #[test]
    fn zooming_keeps_the_old_bitmap_as_backdrop() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.dims_known = vec![true];
        let img = egui::ColorImage::filled([400, 566], egui::Color32::WHITE);
        let tex = ctx.load_texture("p", img, egui::TextureOptions::LINEAR);
        app.page_textures.insert(
            (0, 0),
            PageTex::single(tex, 400, 566, None),
        );
        app.zoom_at(9.0, Some(egui::pos2(400.0, 300.0)), egui::pos2(220.0, 125.0));
        assert!(app.scale > 8.0, "应该放大到 900% 附近：{}", app.scale);
        assert!(
            app.page_textures.contains_key(&(0, 0)),
            "缩放把位图清掉了——用户会看到一片白，等很久"
        );
    }

    /// 区域渲染不可用时必须退回整页渲染，否则永远模糊。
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

    /// 回归：放大后须重渲区域图（旧实现比较纹理总宽度，首块区域图后再不请求）。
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

        // 先给覆盖整页、仅 0.5px/pt 的区域图（相当于 400% 渲染）
        let img = egui::ColorImage::filled([64, 64], egui::Color32::WHITE);
        let tex = ctx.load_texture("region-old", img, egui::TextureOptions::LINEAR);
        app.region_tex.insert(
            (0, 0),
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

        // 放大到 1200%：需要 ~0.59px/pt，旧图 0.5 不够清，必须重渲
        app.scale = 12.0;
        app.region_requested.clear();
        let _ = app.region_request_if_needed(0, avail);
        assert!(
            app.region_requested.contains_key(&(0, 0)),
            "放大后应该重新请求区域图，而不是继续用旧的拉伸"
        );
    }

    /// 反过来：已有区域图分辨率够且覆盖整页时不应重复请求。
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

        // 12px/pt（1200% 所需密度）覆盖整页；判断只读 width_px / region 元数据，纹理可小
        let img = egui::ColorImage::filled([64, 64], egui::Color32::WHITE);
        let tex = ctx.load_texture("region-sharp", img, egui::TextureOptions::LINEAR);
        app.region_tex.insert(
            (0, 0),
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
            !app.region_requested.contains_key(&(0, 0)),
            "已经够清就不该再请求，否则一直在白渲"
        );
    }

    /// 低内存：省掉非当前页 CPU 位图；切过去按已有宽度补渲一次（只发一次请求）。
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
            (0, 1),
            PageTex::single(tex, 400, 566, None), // 省掉 CPU 位图
        );
        app.page_index = 1;
        // 吸附无 CPU 像素 → 记在 Cell
        app.color_refill_cell.set(Some((0, 1)));
        app.request_single();
        assert_eq!(app.color_refill, Some((0, 1)), "应该记下要补像素");
        // 纹理不够清（400 < 595）→ 先请整页图，同时带来 CPU 像素
        let first = *app.requested.get(&(0, 1)).expect("应该发过请求");
        assert!(first >= 400, "请求宽度不合理：{first}");
        // 再跑一帧不重复发请求
        app.request_single();
        assert_eq!(app.requested.get(&(0, 1)), Some(&first), "同一页不该重复请求");
    }

    /// 低内存：连续模式翻几十页后页面位图总和不能无限涨。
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
                (0, page),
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
        assert!(app.page_textures.contains_key(&(0, 30)), "当前页不能删");
    }

    /// 深度放大：屏幕视口换成页面上那一块，输出像素≈屏幕像素（1:1）。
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
        // 视口在页面坐标中为 1060/12 ≈ 88pt，再加余量（可能被页面边界夹住）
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
        // 输出宽度 = 区域屏幕物理像素（1:1，ppp=1）
        assert!(
            (out_w as f32 - (r.w * 12.0)).abs() < 8.0,
            "输出宽度应该≈区域像素：{out_w}"
        );

        // 旋转 90°：区域仍在页面内，长宽比对调
        app.rotation = 90;
        let (r2, _) = app.visible_page_region(0, avail).expect("旋转后也要能算");
        assert!(r2.right() <= 1684.5 && r2.bottom() <= 2384.5, "旋转后跑出页面：{r2:?}");
        assert!(r2.h > r2.w, "旋转 90° 后区域应该更高而不是更宽：{r2:?}");

        // 100% 整页图已清晰，不应走区域渲染
        app.rotation = 0;
        app.scale = 1.0;
        assert!(!app.deep_zoom(0), "100% 不该算深度放大");
    }

    /// 页面网格须铺满屏幕上的页面矩形：位图宽度有上限但显示不能变形。
    #[test]
    fn page_mesh_fills_the_view_rect() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];
        app.scale = 12.0; // 1200%：请求宽度压到 ~4750，屏幕为 20208×28608
        app.offset = egui::Vec2::ZERO;
        let img = egui::ColorImage::filled([4, 6], egui::Color32::WHITE);
        let tex = ctx.load_texture("page", img.clone(), egui::TextureOptions::LINEAR);
        app.page_textures.insert(
            (0, 0),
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
        // 找画页面纹理的 mesh（4 顶点）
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

    /// 缩放时不丢旧纹理：新图未到先拉伸顶上，避免闪白屏。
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
            (0, 0),
            PageTex::single(tex, 595, 842, Some(std::sync::Arc::new(img))),
        );
        app.set_scale(2.0);
        assert!(
            app.page_textures.contains_key(&(0, 0)),
            "缩放后旧纹理必须留着，否则会先白屏"
        );
        // 内存原始像素也要在（吸附/吸管用）
        assert!(app.page_textures[&(0, 0)].color.as_ref().unwrap().width() == 595);
    }

    /// 首帧渲染宽度：不要先给一张糊图。
    #[test]
    fn first_render_width_avoids_blurry_preview() {
        let mut app = test_app();
        app.page_dims = vec![(1684.0, 2384.0)];

        // 布局未跑过（刚 open）：按需要宽度，不猜
        app.last_viewport = egui::Rect::NOTHING;
        assert_eq!(app.first_render_width(1684), 1684);

        // 页面宽度与窗口相近 → 一次画到位，无「先糊后清」
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 900.0));
        assert_eq!(app.first_render_width(1500), 1500);

        // 深度放大：先给一屏宽的图顶上，但须 ≥ 900
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 900.0));
        let w = app.first_render_width(9000);
        assert_eq!(w, 1200, "先用一屏宽度的图顶上");
        assert!(w < 9000);

        // 窗口很窄时预览图不要小于 900，否则太糊
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 600.0));
        assert_eq!(app.first_render_width(9000), 900);
    }

    /// 快速判断加密：只扫尾部，不能整份解析（打开大图纸关键）。
    #[test]
    fn looks_encrypted_scans_only_the_tail() {
        let dir = std::env::temp_dir().join(format!("kurisu_enc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 普通 PDF：尾部无 /Encrypt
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

    /// 空画布点击记下「该弹打开对话框」（下一帧统一处理）。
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

        // 先把指针挪进来（交互以上一帧 hover 为准），再按下、松开
        press(None);
        press(Some(true));
        press(Some(false));
        assert!(app.open_requested, "点空画布应该请求打开文件");
    }

    /// 打开失败等 status 文案在欢迎页底部以黑底 toast 展示，不叠在欢迎语上
    #[test]
    fn open_error_status_shows_as_toast_on_welcome() {
        let mut app = test_app();
        app.status = "打开失败: 系统找不到指定的文件。".to_owned();
        app.status_time = Some(std::time::Instant::now());
        assert!(app.doc.is_none());

        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let center = screen.center();
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(screen);
        input.events.push(egui::Event::PointerMoved(center));
        let mut darks = 0u32;
        let mut out = ctx.run_ui(input, |ui| {
            let avail = ui.available_rect_before_wrap();
            let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());
            let painter = ui.painter_at(avail);
            app.empty_state(&painter, avail, &resp, ui.ctx());
        });
        for cs in &out.shapes {
            if let egui::epaint::Shape::Rect(rect) = &cs.shape {
                let c = rect.fill;
                if c.a() >= 200 && c.r() < 50 && c.g() < 50 && c.b() < 50 {
                    darks += 1;
                }
            }
        }
        let mut texts: Vec<String> = Vec::new();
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
        assert!(darks >= 1, "欢迎页底部应有黑底错误提示矩形");
        assert!(texts.iter().any(|t| t.contains("打开失败")), "错误 status 应在欢迎页画出来：{texts:?}");
    }

    /// 应用图标是 Amadeus 徽记：绯红→青绿 135° 渐变 + 白色 A。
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
        // 中部有白色 A
        let white = (0..256)
            .flat_map(|y| (0..256).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let p = img.get_pixel(*x, *y);
                p[0] > 240 && p[1] > 240 && p[2] > 240 && p[3] == 255
            })
            .count();
        assert!(white > 800, "中间的白色字母太小：{white} 个像素");

        // 每个尺寸都预渲染，16px 也有应有样子
        for s in APP_ICON_SIZES {
            let bytes = app_icon_bytes(*s);
            let im = image::load_from_memory(bytes).unwrap().to_rgba8();
            assert_eq!(im.dimensions(), (*s, *s), "{s}px 图标尺寸不对");
            // 预乘/去预乘出错会出现半透明黑边：alpha 很低但 RGB 全黑
            let mut dark = 0;
            for px in im.pixels() {
                if px[3] > 8 && px[3] < 200 && px[0] < 60 && px[1] < 60 && px[2] < 60 {
                    dark += 1;
                }
            }
            assert_eq!(dark, 0, "{s}px 图标边缘发黑（预乘 alpha 没处理对）");
        }

        // 多尺寸 ico：头 6 字节 ICONDIR，之后每 16 字节一个 ICONDIRENTRY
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

    /// 区域渲染连续 3 次无结果才退回整页渲染；单次超时只重发（旧实现首次超时就永久禁用）。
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

    /// 换缩放级别时，之前「因慢放弃」的结论作废，重新给区域渲染机会。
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

    /// 硬失败（明确返回失败：打不开第二份文档、页面带 /Rotate）不应反复重试。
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

    /// 结果回来（哪怕已被顶掉）即说明管道活着：卡住计数清零。
    #[test]
    fn any_region_result_clears_the_stall_counter() {
        let mut app = test_app();
        app.region_stall = 3;
        app.region_requested.insert((0, 7), (Region { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, 100));
        app.region_sent_at = Some(std::time::Instant::now());
        // 被顶掉的（is_current=false）也算管道活着
        app.region_result_arrived(false, false, 900);
        assert_eq!(app.region_stall, 0, "有结果回来就不该再算卡住");
        assert!(
            app.region_sent_at.is_some(),
            "还有未完成的请求，计时应该重新起算"
        );
    }

    /// 慢区渲 1.6s 后阈值放宽到 6.4s，免得下次正常但慢的结果被误判卡住。
    #[test]
    fn slow_region_result_widens_the_timeout() {
        let mut app = test_app();
        app.region_wait_s = 3.0;
        app.region_result_arrived(true, true, 1600);
        assert!(app.region_wait_s > 6.0, "阈值应随实测往返放宽：{}", app.region_wait_s);
        assert_eq!(app.region_rtt_ms, 1600);
        // 有上限，不能无限放宽
        app.region_result_arrived(true, true, 60_000);
        assert!(app.region_wait_s <= 30.0);
    }

    /// 整页渲染失败后须退避，否则每帧重发会顶掉正在渲染的请求，永远停在「渲染中」。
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
        // 把时间拨到退避期之外
        app.render_retry_at.insert(
            (0, 800),
            std::time::Instant::now() - std::time::Duration::from_millis(800),
        );
        assert!(!app.render_backoff_active(0, 800), "过了退避期要允许重试");
    }

    /// 测量 PDFium 渲染耗时（用于判断首屏慢的原因）。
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

    /// 文字工具：单击生成 Text 标注并立刻打开编辑框（文字无法输入的回归）。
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

    /// 标签工具：单击生成 Label（有引线锚点）并打开编辑框。
    #[test]
    fn label_tool_creates_annotation_and_opens_editor() {
        let mut app = test_app();
        app.annot.tool = Tool::Label;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let pos = egui::pos2(320.0, 260.0);
        let second = egui::pos2(520.0, 300.0);
        app.handle_annotation_input(avail, Some(pos), true, false, true, false);
        assert!(app.annot.selected.is_none(), "第一次点击只固定引线起点");
        app.handle_annotation_input(avail, Some(pos), false, false, false, true);
        app.handle_annotation_input(avail, Some(second), true, false, true, false);
        let id = app.annot.selected.expect("第二次点击后应该选中新建的标签");
        let click = app.screen_to_pdf(0, pos, avail).unwrap();
        let elbow_click = app.screen_to_pdf(0, second, avail).unwrap();
        match &app.annot.get(id).unwrap().shape {
            Shape::Label { anchor, elbow, .. } => {
                assert!(anchor.dist(&click) < 1.5, "锚点应落在第一次点击位置");
                let elbow = elbow.expect("两次点击应记录水平横线起点");
                assert!(elbow.dist(&elbow_click) < 1.5, "水平线起点应在第二次点击位置");
            }
            other => panic!("应该是 Label，实际 {other:?}"),
        }
        assert!(app.text_editor.is_some());
    }

    /// 核心行为：页面编辑只改内存，保存前原文件一字节不变。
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
            temp: Some(dir.join("mirror.pdf")),
            dirty: false,
        });
        let ctx = egui::Context::default();

        app.insert_blank_page(&ctx);

        // 1) 原文件未动
        assert_eq!(
            std::fs::read(&work).unwrap(),
            before,
            "没点保存之前，原文件必须一个字节都不变"
        );
        // 2) 内存多一页且标记为脏
        let mem_pages = app.working.as_ref().unwrap().doc.get_pages().len();
        assert_eq!(mem_pages, pages_before + 1);
        assert!(app.working.as_ref().unwrap().dirty);
        assert!(app.tab_dirty(app.active_tab));

        // 3) 保存后才落盘
        app.save_all();
        let after = std::fs::read(&work).unwrap();
        assert_ne!(after, before, "保存后文件应该变了");
        assert_eq!(
            kurisupdf::pdfedit::load(&work).unwrap().get_pages().len(),
            pages_before + 1
        );
        assert!(!app.working.as_ref().unwrap().dirty, "保存后不该还是脏的");
        // 4) 首次保存留一份备份
        assert!(dir.join("drawing.bak.pdf").exists(), "应该生成 .bak.pdf 备份");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 表单填写：懒加载 AcroForm → 改内存 → flush 写工作副本 → 保存才落盘。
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
        // 有 pdfium 时确认保存出的 PDF 仍能被真实内核打开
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

    /// 表单字段命中：点在 PDF 矩形换算后的屏幕位置才算命中。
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

    /// 端到端：加密 PDF 须能由 pdfium 用密码打开（lopdf 读加密文件是懒加载）。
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
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !src.exists() {
            eprintln!("跳过：缺少 test_bookmarks.pdf");
            return;
        }
        let mut doc = kurisupdf::pdfedit::load(&src).unwrap();
        let want_pages = doc.get_pages().len();

        let out = std::env::temp_dir().join(format!("kurisupdf_e2e_enc_{}.pdf", std::process::id()));
        kurisupdf::pdfcrypt::save_encrypted(&doc, &out, "kai-1234").unwrap();

        // 1) 无密码：打不开
        assert!(
            pdfium.load_pdf_from_file(&out, None).is_err(),
            "没有密码不该能打开加密 PDF"
        );
        // 2) 错密码：打不开
        assert!(
            pdfium.load_pdf_from_file(&out, Some("nope")).is_err(),
            "错密码不该能打开"
        );
        // 3) 正确密码：能打开、页数一致、能渲染内容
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

        // 4) 解密重存（不加密）也正常
        let _ = std::fs::remove_file(&out);

        // 明文保存路径同样正常
        doc.save(&out).unwrap();
        assert!(pdfium.load_pdf_from_file(&out, None).is_ok());
        let _ = std::fs::remove_file(&out);
    }

    /// 页码范围解析："1-3,5"、空串=全部、越界/乱写报错。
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

    /// 拖动换页序后，标注页码跟着置换走。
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

    /// 标签页切换整体换出/换入文档状态：页码、缩放、标注各自独立不串台。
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

        // 第二个标签初始为空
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

        // 切回第一个：页码/缩放/标注都恢复
        app.switch_tab(0);
        assert_eq!(app.page_index, 3);
        assert_eq!(app.scale, 2.0);
        assert_eq!(app.annot.items.len(), 1);
        assert_eq!(app.annot.items[0].page, 3);
        assert_eq!(app.doc_path.as_deref(), Some(std::path::Path::new("a.pdf")));

        // 关闭第一个标签：落到 b.pdf 并恢复其状态
        app.close_tab(0);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.page_index, 7);
        assert_eq!(app.scale, 0.5);
        assert!(app.annot.items.is_empty());
    }

    #[test]
    fn closing_dirty_tab_waits_for_confirmation() {
        let mut app = test_app();
        app.tabs.push(Tab {
            title: "dirty.pdf".into(),
            path: None,
            state: None,
        });
        app.active_tab = 0;
        app.working = Some(WorkingDoc {
            doc: lopdf::Document::with_version("1.7"),
            temp: None,
            dirty: true,
        });
        // 有页面改动：点关闭不能静默吞掉，必须进入待确认状态
        app.close_tab(0);
        assert_eq!(app.tabs.len(), 1, "未确认前不能直接关掉有改动的标签");
        assert_eq!(app.pending_close, Some(0));
        // 不保存关闭：直接清理
        app.pending_close = None;
        app.close_tab_now(0);
        assert!(app.tabs.is_empty());
    }

    /// 工具栏每个图标名都必须真实存在，否则画出「看不见的按钮」。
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
        // 下拉菜单用到的图标（menu_body 中为字面量，列表保持一致）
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
        // 90°：右上角 (612,0) 转到右下角 (792,612)（尺寸互换为 792x612）
        let r = rot_in_page(size, 90, egui::pos2(612.0, 0.0));
        assert!((r.x - 792.0).abs() < 1e-3 && (r.y - 612.0).abs() < 1e-3, "{r:?}");
    }

    /// 旋转后 pdf↔屏幕往返必须一致，否则标注画歪、点不中。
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

    /// 旋转 90° 后页面屏幕矩形宽高互换。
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
        // 适合页面也按旋转后尺寸算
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

    /// 端到端：真跑一帧，检查平台输出里的光标。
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


    /// 复制/粘贴标注对象：选中标注 Ctrl+C 后 Ctrl+V 应生成独立副本（PDF 自带标注也可复制）。
    #[test]
    fn copy_paste_annotation_object_creates_copy() {
        let mut app = test_app();
        let id = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(160.0, 140.0),
            },
            Style::default(),
        );
        app.annot.items[0].from_pdf = true;
        app.annot.selected = Some(id);
        app.copy_annots();
        app.paste_annots();
        assert_eq!(app.annot.items.len(), 2, "粘贴应生成一个新的标注对象");
        let pasted = app.annot.items.iter().find(|a| a.id != id).unwrap();
        assert!(!pasted.from_pdf, "粘贴出来的标注应是可自由编辑的新标注");
        assert!(pasted.visible);
    }

    /// 标签工具：第一次点击只出现引线起点；移动鼠标有预览；第二次点击才生成标签。
    #[test]
    fn label_tool_click_click_preview_and_creation() {
        let mut app = test_app();
        app.annot.tool = Tool::Label;
        let avail = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 900.0));
        app.last_viewport = avail;
        let first = egui::pos2(320.0, 260.0);
        let second = egui::pos2(520.0, 300.0);
        app.handle_annotation_input(avail, Some(first), true, false, true, false);
        app.handle_annotation_input(avail, Some(first), false, false, false, true);
        assert!(app.annot.selected.is_none(), "第一次点击不应生成标签");
        match &app.annot.draft.as_ref().unwrap().shape {
            Shape::Label { anchor, elbow, .. } => {
                let click = app.screen_to_pdf(0, first, avail).unwrap();
                assert!(anchor.dist(&click) < 1.5);
                assert!(elbow.is_none(), "第一次点击后只固定引线起点，不应有横线起点");
            }
            other => panic!("草稿应为 Label，实际 {other:?}"),
        }
        // 鼠标移到第二个点：预览应出现横线起点
        app.handle_annotation_input(avail, Some(second), false, false, false, false);
        match &app.annot.draft.as_ref().unwrap().shape {
            Shape::Label { elbow, .. } => {
                let e = elbow.expect("移动鼠标后应出现标签预览横线");
                let click2 = app.screen_to_pdf(0, second, avail).unwrap();
                assert!(e.dist(&click2) < 1.5);
            }
            other => panic!("草稿应为 Label，实际 {other:?}"),
        }
        // 第二次单击：落成标签并打开文字编辑
        app.handle_annotation_input(avail, Some(second), true, false, true, false);
        let id = app.annot.selected.expect("第二次点击后应选中新建标签");
        let click1 = app.screen_to_pdf(0, first, avail).unwrap();
        let click2 = app.screen_to_pdf(0, second, avail).unwrap();
        match &app.annot.get(id).unwrap().shape {
            Shape::Label { anchor, elbow, pos, .. } => {
                assert!(anchor.dist(&click1) < 1.5, "引线起点应为第一次点击");
                let elbow = elbow.expect("应记录第二次点击作为横线起点");
                assert!(elbow.dist(&click2) < 1.5, "横线起点应为第二次点击");
                assert!(pos.x > elbow.x, "文字框应接在横线右侧");
            }
            other => panic!("应为 Label，实际 {other:?}"),
        }
        assert!(app.annot.draft.is_none());
        assert_eq!(app.annot.tool, Tool::Select);
        assert!(app.text_editor.is_some(), "完成后应自动打开文字编辑框");
    }

    /// 所有绘制对象以及建筑图库符号都支持复制/粘贴，且符号文字覆盖、旋转、备注等属性一起保留。
    #[test]
    fn copy_paste_covers_all_objects_and_symbol_metadata() {
        use kurisupdf::annotations::Shape;
        let mut app = test_app();
        let shapes = vec![
            Shape::Rect { a: Pt::new(10.0, 10.0), b: Pt::new(30.0, 20.0) },
            Shape::Ellipse { a: Pt::new(10.0, 10.0), b: Pt::new(30.0, 20.0) },
            Shape::Line { a: Pt::new(10.0, 10.0), b: Pt::new(30.0, 20.0), bulge: 0.0 },
            Shape::Arrow { a: Pt::new(10.0, 10.0), b: Pt::new(30.0, 20.0), bulge: 0.0, start_anchor: kurisupdf::annotations::AnchorStyle::None, end_anchor: kurisupdf::annotations::AnchorStyle::Arrow },
            Shape::polyline(vec![Pt::new(10.0, 10.0), Pt::new(20.0, 30.0)]),
            Shape::polygon(vec![Pt::new(10.0, 10.0), Pt::new(30.0, 10.0), Pt::new(20.0, 30.0)]),
            Shape::Label {
                pos: Pt::new(40.0, 40.0),
                anchor: Pt::new(10.0, 10.0),
                text: "标签".into(),
                elbow: Some(Pt::new(25.0, 40.0)),
            },
            Shape::Freehand { points: vec![Pt::new(10.0, 10.0), Pt::new(20.0, 20.0)] },
            Shape::Text { pos: Pt::new(10.0, 10.0), text: "文字".into() },
            Shape::Symbol {
                id: "elev".into(),
                a: Pt::new(10.0, 10.0),
                b: Pt::new(30.0, 20.0),
            },
        ];
        for shape in shapes {
            app.annot.items.clear();
            let id = app.annot.add(0, shape, Style::default());
            {
                let a = app.annot.get_mut(id).unwrap();
                a.rot = 0.25;
                a.content = "备注".into();
                a.label_off = Pt::new(3.0, -2.0);
                a.symbol_texts = vec!["±0.000".into()];
                a.symbol_size_locked = true;
            }
            app.annot.selected = Some(id);
            app.copy_annots();
            let n = app.annot.items.len();
            app.paste_annots();
            assert_eq!(app.annot.items.len(), n + 1, "粘贴应生成新对象");
            let p = app.annot.items.last().unwrap();
            assert!(!p.from_pdf);
            assert_eq!(p.rot, 0.25);
            assert_eq!(p.content, "备注");
            assert_eq!(p.label_off, Pt::new(3.0, -2.0));
            assert_eq!(p.symbol_texts, vec!["±0.000".to_owned()]);
            assert!(p.symbol_size_locked);
        }
    }

    /// 验证键盘 Ctrl+C / Ctrl+V 真正作用于画布对象（不是只测直接调用）。
    #[test]
    fn keyboard_copy_paste_shortcuts_copy_canvas_objects() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        let id = app.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(10.0, 10.0),
                b: Pt::new(40.0, 30.0),
            },
            Style::default(),
        );
        app.annot.selected = Some(id);
        let key = |k: egui::Key| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
        };
        let mods = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::ModifiersChanged(mods));
        raw.events.push(key(egui::Key::C));
        let mut out = ctx.run_ui(raw, |_ui| {
            app.handle_keys(&ctx);
        });
        out.textures_delta.clear();
        assert_eq!(app.annot_clip.len(), 1, "Ctrl+C 应复制选中对象");
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::ModifiersChanged(mods));
        raw.events.push(key(egui::Key::V));
        let mut out = ctx.run_ui(raw, |_ui| {
            app.handle_keys(&ctx);
        });
        out.textures_delta.clear();
        assert_eq!(app.annot.items.len(), 2, "Ctrl+V 应粘贴出新对象");
    }

    /// 文件菜单：最近文件收在二级菜单里；悬停「最近打开」展开列出条目，点「清空最近文件」返回 ClearRecent。
    #[test]
    fn file_menu_lists_recent_files_and_clear_command() {
        fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push((t.galley.job.text.clone(), t.pos));
                }
                egui::Shape::Vec(v) => {
                    for s in v {
                        texts(s, out);
                    }
                }
                _ => {}
            }
        }

        // 预置 exe 旁的 conf：prefs_path() 在测试里指向 target/debug/kurisupdf.conf
        let conf = crate::prefs_path().expect("测试环境应能定位 exe 目录");
        let dir = std::env::temp_dir().join(format!("kurisu_recent_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let pdf_a = dir.join("图纸A.pdf");
        let pdf_b = dir.join("图纸B.pdf");
        std::fs::write(&pdf_a, b"%PDF-1.4").unwrap();
        std::fs::write(&pdf_b, b"%PDF-1.4").unwrap();
        // 写入两条 recent_file（直接调 prefs，避免依赖 open_pdf）
        let _ = kurisupdf::prefs::push_recent_file(&conf, &pdf_a);
        let _ = kurisupdf::prefs::push_recent_file(&conf, &pdf_b);

        let ctx = egui::Context::default();
        let mut app = test_app();
        let frame = |pointer: egui::Pos2, press: Option<bool>, app: &mut PdfApp| -> (Option<Cmd>, Vec<(String, egui::Pos2)>) {
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(800.0, 600.0),
            ));
            input.events.push(egui::Event::PointerMoved(pointer));
            if let Some(pressed) = press {
                input.events.push(egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let mut cmd = None;
            let mut out = ctx.run_ui(input, |ui| {
                let resp = ui.button("文件");
                egui::Popup::menu(&resp)
                    .open_memory(Some(egui::SetOpenCommand::Bool(true)))
                    .show(|ui| {
                        ui.set_min_width(210.0);
                        cmd = app.menu_body(ui, MenuKind::File);
                    });
            });
            let mut menu_texts: Vec<(String, egui::Pos2)> = Vec::new();
            for c in &out.shapes {
                texts(&c.shape, &mut menu_texts);
            }
            out.textures_delta.clear();
            (cmd, menu_texts)
        };

        // 第一帧：一级菜单里只有「最近打开」入口，不再平铺最近文件名
        let _ = frame(egui::pos2(0.0, 0.0), None, &mut app);
        let (_, first) = frame(egui::pos2(0.0, 0.0), None, &mut app);
        let recent_pos = first
            .iter()
            .find(|(t, _)| t.contains("最近打开"))
            .map(|(_, p)| *p)
            .expect("文件菜单应有一级「最近打开」入口");
        assert!(
            !first.iter().any(|(t, _)| t.contains("图纸A.pdf")),
            "一级文件菜单不应直接平铺最近文件：{:?}",
            first.iter().map(|(t, _)| t).collect::<Vec<_>>()
        );

        // 第二帧：指针悬停「最近打开」，二级菜单展开并列出文件名与清除命令
        let hover = recent_pos + egui::vec2(40.0, 8.0);
        let _ = frame(hover, None, &mut app);
        let _ = frame(hover, None, &mut app);
        let (_, opened) = frame(hover, None, &mut app);
        let names: Vec<&str> = opened.iter().map(|(t, _)| t.as_str()).collect();
        assert!(
            names.iter().any(|t| t.contains("图纸A.pdf")),
            "展开二级菜单应列出最近文件名，实际文本：{names:?}"
        );
        let clear_pos = opened
            .iter()
            .find(|(t, _)| t.contains("清空最近文件"))
            .map(|(_, p)| *p + egui::vec2(40.0, 8.0))
            .expect("二级菜单应有「清空最近文件」");

        // 悬停并点击「清空最近文件」：返回 ClearRecent
        let (_, _) = frame(clear_pos, None, &mut app);
        let (_, _) = frame(clear_pos, Some(true), &mut app);
        let (cmd, _) = frame(clear_pos, Some(false), &mut app);
        assert!(
            matches!(cmd, Some(Cmd::ClearRecent)),
            "点二级菜单的「清空最近文件」应返回 ClearRecent，实际：{:?}",
            cmd.is_some()
        );

        // 清理 conf 里的 recent_file 行，不影响其它测试
        let _ = kurisupdf::prefs::clear_recent_files(&conf);
        let _ = std::fs::remove_dir_all(&dir);
    }

/// 缩略图跳页后，视口字段同步不能把 page_index 又覆盖回上一帧的旧值。

/// 被新批次顶掉的渲染请求必须清掉自己的在途标记，否则这张图（例如插入空白页后的原首页）
/// 之后再也发不出请求；同页若已有新宽度请求则不能被误清。
#[test]
fn cancelled_render_clears_its_own_requested_marker_only() {
    let mut app = test_app();
    app.requested.insert((0, 0), 800);
    app.handle_render_cancelled((0, 0), 800);
    assert!(!app.requested.contains_key(&(0, 0)), "被顶掉的旧请求必须清标记");

    app.requested.insert((0, 0), 1200);
    app.handle_render_cancelled((0, 0), 800);
    assert_eq!(
        app.requested.get(&(0, 0)),
        Some(&1200),
        "同页新宽度的在途标记不能被旧结果误删"
    );
}

#[test]
fn goto_page_survives_view_sync() {
    let mut app = test_app();
    app.page_count = 3;
    app.page_dims = vec![(595.0, 842.0); 3];
    app.views = vec![crate::view_state::ViewState::new()];
    app.goto_page(2);
    // 模拟 viewer 每帧开始/结束的同步顺序
    app.sync_fields_to_view(app.active_view);
    app.sync_view_to_fields(0);
    assert_eq!(app.page_index, 2, "跳页结果不该被 views[0] 的旧状态覆盖");
}

/// 尺寸标注的字高/线宽/起止符只按图幅比例取尺度，不随被标注折线的“线宽”变化。
#[test]
fn length_dimension_scale_follows_sheet_not_shape_width() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        app.last_viewport =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(440.0, 460.0));
        let pts = vec![Pt::new(80.0, 300.0), Pt::new(300.0, 300.0), Pt::new(300.0, 120.0)];
        let bulges = vec![0.0f32; pts.len() - 1];

        fn paint_widths(
            app: &PdfApp,
            pts: &[Pt],
            bulges: &[f32],
            shape_width: f32,
        ) -> (Vec<f32>, Vec<(String, f32)>) {
            let mut style = Style::default();
            style.width = shape_width;
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.paint_measure_len(
                    ui.painter(),
                    0,
                    app.last_viewport,
                    pts,
                    bulges,
                    &style,
                    Pt::default(),
                );
            });
            let mut widths = Vec::new();
            let mut texts = Vec::new();
            fn go(
                shape: &egui::Shape,
                widths: &mut Vec<f32>,
                texts: &mut Vec<(String, f32)>,
            ) {
                match shape {
                    egui::Shape::LineSegment { stroke, .. } => widths.push(stroke.width),
                    egui::Shape::Text(t) => texts.push((
                        t.galley.job.text.clone(),
                        t.galley.job.sections[0].format.font_id.size,
                    )),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            go(s, widths, texts);
                        }
                    }
                    _ => {}
                }
            }
            for c in &out.shapes {
                go(&c.shape, &mut widths, &mut texts);
            }
            out.textures_delta.clear();
            (widths, texts)
        }

        let (w_thin, t_thin) = paint_widths(&app, &pts, &bulges, 0.5);
        let (w_thick, t_thick) = paint_widths(&app, &pts, &bulges, 15.0);
        assert!(!w_thin.is_empty() && !t_thin.is_empty());
        assert_eq!(w_thin, w_thick, "改折线线宽不应改变尺寸标注线宽");
        assert_eq!(t_thin, t_thick, "改折线线宽不应改变尺寸标注字高");
        let sheet_px = app.sheet_text_px(0);
    assert!(
        t_thin.iter().all(|(_, px)| (*px - sheet_px).abs() < 0.01),
        "尺寸数字应等于图幅推荐字高：{t_thin:?} vs {sheet_px}"
    );
    assert_eq!(Style::default().dim_offset_mm, 10.0, "默认尺寸线偏移应符合 GB/T 50001 不小于 10mm");
    assert_eq!(crate::dimstd::DIM_LINE_GAP_MM, 10.0);
}

    /// 折线长度标注：数值不带 L 前缀，且各分段尺寸线都在同一侧（偏移后长度变长的一侧）。
    #[test]
    fn polyline_len_uses_longer_offset_side() {
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        app.last_viewport = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(440.0, 460.0));
        let pts = vec![
            Pt::new(80.0, 300.0),
            Pt::new(300.0, 300.0),
            Pt::new(300.0, 120.0),
            Pt::new(120.0, 120.0),
        ];
        let bulges = vec![0.0f32; pts.len().saturating_sub(1)];
        let style = Style::default();
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            app.paint_measure_len(painter, 0, app.last_viewport, &pts, &bulges, &style, Pt::default());
        });
        // 收集尺寸文字（分段顺序）
        let mut labels: Vec<(String, egui::Pos2)> = Vec::new();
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
        for c in &out.shapes {
            texts(&c.shape, &mut labels);
        }
        out.textures_delta.clear();
        assert_eq!(labels.len(), pts.len() - 1, "每段一个长度标签：{labels:?}");
        for (i, (txt, pos)) in labels.iter().enumerate() {
            assert!(
                !txt.starts_with("L ") && txt.chars().all(|c| c.is_ascii_digit()),
                "第{i}段长度标签应为纯数字（无 L 前缀）：{txt:?}"
            );
            // 同一侧：标签应在该段“行进方向左侧”法线一侧
            let a = pts[i];
            let b = pts[i + 1];
            let sa = app.pdf_to_screen(0, a, app.last_viewport).unwrap();
            let sb = app.pdf_to_screen(0, b, app.last_viewport).unwrap();
            let dir = (sb - sa) / (sb - sa).length().max(1e-6);
            let nrm = egui::vec2(dir.y, -dir.x);
            let mid = sa + (sb - sa) * 0.5;
            let d = (*pos - mid).dot(nrm);
            assert!(d > 0.0, "第{i}段标签 {pos:?} 应在行进方向左侧（{nrm:?}），偏差 {d}");
        }
        if std::env::var("KURISU_KITTEST_OUT").is_ok() {
            let img = offscreen([440.0, 460.0], |ui| {
                let painter = ui.painter();
                app.paint_measure_len(
                    painter, 0, app.last_viewport, &pts, &bulges, &style, Pt::default(),
                );
            })
            .image();
            std::fs::create_dir_all("target/offscreen").ok();
            img.save("target/offscreen/polyline_len.png").ok();
        }
    }

    /// 折线反向绘制时，尺寸标注仍应选在“等距偏移后长度变长的一侧”（弯道外侧）。
    #[test]
    fn polyline_len_dimension_uses_longer_offset_side_regardless_of_direction() {
        assert!(icons::exists("unit_mm") && icons::exists("unit_m"), "单位图标应能解析");
        let mut app = test_app();
        app.page_dims = vec![(400.0, 400.0)];
        app.scale = 1.0;
        app.last_viewport = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(440.0, 460.0));
        let fwd = vec![
            Pt::new(80.0, 300.0),
            Pt::new(300.0, 300.0),
            Pt::new(300.0, 120.0),
            Pt::new(120.0, 120.0),
        ];
        let rev: Vec<Pt> = fwd.iter().rev().cloned().collect();
        let style = Style::default();
        let ctx = egui::Context::default();
        fn collect_labels(
            app: &PdfApp,
            pts: &[Pt],
            style: &Style,
            ctx: &egui::Context,
        ) -> Vec<(String, egui::Pos2)> {
            let bulges = vec![0.0f32; pts.len().saturating_sub(1)];
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let painter = ui.painter();
                app.paint_measure_len(
                    painter,
                    0,
                    app.last_viewport,
                    pts,
                    &bulges,
                    style,
                    Pt::default(),
                );
            });
            let mut labels = Vec::new();
            fn go(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
                match shape {
                    egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.pos)),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            go(s, out);
                        }
                    }
                    _ => {}
                }
            }
            for c in &out.shapes {
                go(&c.shape, &mut labels);
            }
            out.textures_delta.clear();
            labels
        }
        for (pts, is_rev) in [(&fwd, false), (&rev, true)] {
            let labels = collect_labels(&app, pts, &style, &ctx);
            assert_eq!(labels.len(), pts.len() - 1);
            for (i, (txt, pos)) in labels.iter().enumerate() {
                assert!(
                    !txt.starts_with("L ") && txt.chars().all(|c| c.is_ascii_digit()),
                    "标签应为纯数字：{txt:?}"
                );
                let sa = app.pdf_to_screen(0, pts[i], app.last_viewport).unwrap();
                let sb = app.pdf_to_screen(0, pts[i + 1], app.last_viewport).unwrap();
                let dir = (sb - sa) / (sb - sa).length().max(1e-6);
                // 屏幕左侧法线；原折线顺时针画，外侧=左侧；反向画时外侧=右侧
                let left = egui::vec2(dir.y, -dir.x);
                let outer = if is_rev { -left } else { left };
                let mid = sa + (sb - sa) * 0.5;
                let d = (*pos - mid).dot(outer);
                assert!(
                    d > 0.0,
                    "{}第{i}段标签 {pos:?} 应在偏移变长的外侧（{outer:?}），偏差 {d}",
                    if is_rev { "反向" } else { "正向" }
                );
            }
        }
    }

    /// 旋转文字真正带角度绘制（以前只转左上角点，文字本身还是横的）。
    #[test]
    fn rotated_text_paints_with_rotation_angle() {
        let app = test_app();
        let ctx = egui::Context::default();
        crate::fonts::setup_chinese_fonts(&ctx);
        let mut st = Style::default();
        st.font_size = 18.0;
        let color = app.stroke_color(&st);
        let ang = std::f32::consts::FRAC_PI_2;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.paint_text(ui.painter(), egui::pos2(40.0, 60.0), "尺", &st, color, true, ang);
        });
        out.textures_delta.clear();
        let mut angles = Vec::new();
        fn go(shape: &egui::Shape, out: &mut Vec<f32>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.angle),
                egui::Shape::Vec(v) => {
                    for s in v {
                        go(s, out);
                    }
                }
                _ => {}
            }
        }
        for c in &out.shapes {
            go(&c.shape, &mut angles);
        }
        assert!(
            angles.iter().any(|a| (*a + ang).abs() < 1e-4),
            "旋转文字应以 -rot 角度绘制，实际 = {angles:?}"
        );
    }

    /// 水印 / 页码 / 右上角固定标签：开关与文字变化必须真正画到页面上。
    #[test]
    fn page_overlays_draw_watermark_page_number_and_label() {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.angle)),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, out);
                    }
                }
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::fonts::setup_chinese_fonts(&ctx);
        let mut app = test_app();
        app.page_dims = vec![(600.0, 800.0); 3];
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(600.0, 800.0));
        let mut off = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.draw_page_overlays(ui.painter(), 1, rect);
        });
        off.textures_delta.clear();
        let mut texts = Vec::new();
        for c in &off.shapes {
            collect(&c.shape, &mut texts);
        }
        assert!(texts.is_empty(), "默认关闭时不应画任何叠加层：{texts:?}");

        app.watermark_enabled = true;
        app.watermark_text = "招标附件-2".into();
        app.page_number_enabled = true;
        app.fixed_label_text = "招标附件-2".into();
        let mut on = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.draw_page_overlays(ui.painter(), 1, rect);
        });
        on.textures_delta.clear();
        let mut texts = Vec::new();
        for c in &on.shapes {
            collect(&c.shape, &mut texts);
        }
        let wm = texts.iter().find(|(t, a)| t == "招标附件-2" && *a < -0.1);
        assert!(wm.is_some(), "应画出斜向水印：{texts:?}");
        let pn = texts.iter().find(|(t, _)| t.contains("第 2 页") && t.contains("共 3 页"));
        assert!(pn.is_some(), "应画出右下角页码：{texts:?}");
        let labels = texts.iter().filter(|(t, _)| t == "招标附件-2").count();
        assert!(labels >= 2, "固定标签与水印都应出现：{texts:?}");
    }

/// 系统边界自检（供 scripts/package.py 调用的独立测试）：默认忽略，避免和其他剪贴板测试并发。
#[test]
#[ignore]
fn selftest_boundaries() {
    assert_eq!(crate::run_selftest(), 0);
}
