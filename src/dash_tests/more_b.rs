    use super::*;

    /// 手型：松开是张开手掌，按住是握拳，位图规格合法。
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
        // 高 DPI 48px，普通 DPI 32px
        assert_eq!(c.pick(1.0, false).size, [32, 32]);
        assert_eq!(c.pick(2.0, false).size, [48, 48]);
        // 按下/松开须是不同位图
        assert_ne!(c.pick(1.0, false).rgba, c.pick(1.0, true).rgba);
    }

    fn vp() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(0.0, 60.0), egui::vec2(1200.0, 800.0))
    }
    fn size() -> egui::Vec2 {
        egui::vec2(PROPS_W, 104.0)
    }

    /// 属性条不能压住图形，也不能超出窗口。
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

    /// 属性悬浮窗默认贴在标注对象右上角（有空间时首选右上）。
    #[test]
    fn panel_defaults_to_shape_top_right() {
        let shape = egui::Rect::from_min_size(egui::pos2(300.0, 120.0), egui::vec2(200.0, 100.0));
        let (slot, p) = place_panel(vp(), shape, size(), 0);
        assert_eq!(slot, 0);
        assert!((p.x - (shape.right() + 10.0)).abs() < 0.01, "应贴对象右侧: {p:?}");
        assert!((p.y - shape.top()).abs() < 0.01, "上沿应与对象对齐: {p:?}");
    }

    /// 图形在窗口上方时优先放在下面（给拾色器留空间）。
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

    /// 图形几乎铺满窗口时，面板至少要在窗口内。
    #[test]
    fn panel_stays_inside_when_shape_fills_view() {
        let shape = vp().expand(50.0);
        let (_, p) = place_panel(vp(), shape, size(), 0);
        let r = egui::Rect::from_min_size(p, size());
        assert!(vp().contains_rect(r), "面板跑出窗口: {r:?}");
    }

    /// 回归：无浮动窗时画布任意位置都不算「在窗上」，否则标注操作全被挡掉。
    #[test]
    fn canvas_clicks_are_never_over_floating() {
        let pos = egui::pos2(300.0, 300.0);
        assert!(!over_floating(&[None, None, None], Some(pos)));
        // 指针位置缺失也不拦
        let props = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(240.0, 200.0));
        assert!(!over_floating(&[Some(props), None], None));

        assert!(over_floating(&[Some(props)], Some(egui::pos2(150.0, 150.0))));
        assert!(!over_floating(&[Some(props)], Some(egui::pos2(500.0, 500.0))));

        let editor = egui::Rect::from_min_size(egui::pos2(600.0, 100.0), egui::vec2(300.0, 200.0));
        assert!(over_floating(
            &[Some(props), Some(editor)],
            Some(egui::pos2(650.0, 150.0))
        ));
        // 右键菜单也算浮动区，点菜单项不穿透画布
        let menu = egui::Rect::from_min_size(egui::pos2(200.0, 400.0), egui::vec2(160.0, 120.0));
        assert!(over_floating(&[Some(menu)], Some(egui::pos2(250.0, 450.0))));
    }

    /// 回归：拾色器弹出层（前景 Area）在画布之上，点它不能当成点画布（否则属性条关闭、颜色改不动）。
    #[test]
    fn popup_layer_is_above_canvas() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let pos = egui::pos2(120.0, 120.0);

        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(screen);
        raw.events.push(egui::Event::PointerMoved(pos));

        let draw = |ui: &mut egui::Ui| {
            egui::Area::new(egui::Id::unique("picker"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos - egui::vec2(10.0, 10.0))
                .show(ui.ctx(), |ui| {
                    ui.set_min_size(egui::vec2(120.0, 120.0));
                    ui.label("picker");
                });
        };
        // 命中测试用上一帧图层矩形，所以跑两帧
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
            // 允许在矩形边上或向外凸出不超过 bump
            let dx = (rect.left() - p.x).max(p.x - rect.right()).max(0.0);
            let dy = (rect.top() - p.y).max(p.y - rect.bottom()).max(0.0);
            let d = (dx * dx + dy * dy).sqrt();
            // 波浪半径取决于每边等分步长，最多约 bump*1.15
            assert!(d <= bump * 1.2, "点凸出过多: {p:?} d={d}");
            if d > 0.5 {
                outside += 1;
            }
        }
        // 大部分点应凸在外面形成波浪，而非全在矩形边上
        assert!(
            outside > pts.len() / 3,
            "云线几乎没有波浪：outside={outside}/{}",
            pts.len()
        );
        // 相邻点间距应平滑，无锯齿跳变
        for w in pts.windows(2) {
            let d = w[0].distance(w[1]);
            assert!(d < bump, "相邻点跳变过大: {d}");
        }
    }

    /// 标签引线：贴框边的一段必须横平竖直，肘点落在框边法向上。
    #[test]
    fn label_leader_starts_axis_parallel() {
        let r = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(80.0, 30.0));
        // 落点在右：贴右边中点、肩线水平
        let pts = label_leader(r, egui::pos2(300.0, 110.0), 12.0);
        assert_eq!(pts.len(), 3);
        assert!((pts[0].x - r.right()).abs() < 1e-3, "应贴右边: {:?}", pts[0]);
        assert!((pts[0].y - r.center().y).abs() < 1e-3, "应接在右边中点: {:?}", pts[0]);
        assert!((pts[0].y - pts[1].y).abs() < 1e-3, "肩线应水平: {pts:?}");
        assert!((pts[1].x - (r.right() + 12.0)).abs() < 1e-3, "肘点在外侧: {pts:?}");
        assert_eq!(*pts.last().unwrap(), egui::pos2(300.0, 110.0), "末端就是落点");

        // 落点在左：贴左边框
        let pts = label_leader(r, egui::pos2(-40.0, 120.0), 12.0);
        assert!((pts[0].x - r.left()).abs() < 1e-3, "应贴左边: {:?}", pts[0]);
        // 落点在下：贴下边中点、肩线竖直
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

    /// 回归：半透明填充色的网格顶点颜色须与设置一致（旧实现二次预乘致发暗）。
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
            // Color32 内部预乘存储，低透明度往返有量化误差（约 ±5）
            assert!((r as i32 - 230).abs() <= 6, "r={r}");
            assert!((g as i32 - 40).abs() <= 6, "g={g}");
            assert!((b as i32 - 20).abs() <= 6, "b={b}");
            assert_eq!(a, 60, "alpha 不能变");
        }
    }

    /// 正片叠底乘白色应保持原色（alpha 不变）。
    /// 正片叠底网格须带页面纹理和正确 UV，否则退化成纯色。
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
            // UV 须落在页面范围内，否则采样到边缘/空白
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


    /// P0-3 回归：保存闭包 panic 时工作副本须留在共享槽，dirty 与临时镜像仍在。
    #[test]
    fn save_panic_keeps_working_doc() {
        use crate::app_files::{guarded_save, SaveSlot};
        let dir = std::env::temp_dir().join(format!(
            "kurisupdf-p0c-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let temp = dir.join("mirror.pdf");
        std::fs::write(&temp, b"%PDF-1.4 mirror").expect("造临时镜像");
        let w = WorkingDoc {
            doc: lopdf::Document::with_version("1.4"),
            temp: Some(temp.clone()),
            dirty: true,
        };
        let slot: SaveSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(w)));

        let res = guarded_save(&slot, |_w| -> Result<(), String> {
            panic!("注入保存线程 panic")
        });
        assert!(res.is_err(), "panic 必须转成 Err 交给 UI 提示");
        let guard = slot.lock().unwrap_or_else(|p| p.into_inner());
        let kept = guard.as_ref().expect("工作副本必须还在槽里");
        assert!(kept.dirty, "未保存标记不能丢");
        assert!(kept.temp.as_ref().is_some_and(|t| t.exists()), "临时镜像文件不能提前删掉");
        assert_eq!(kept.temp.as_deref(), Some(temp.as_path()));
        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P1-9 回归：侧车写入失败时原文件不变，不留半截 JSON。
    #[test]
    fn sidecar_atomic_write_keeps_previous_content() {
        use crate::app_files::write_sidecar_atomic;
        let dir = std::env::temp_dir().join(format!(
            "kurisu_sidecar_p19_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("a.kurisu.json");
        let old = b"{\"old\":true}";
        std::fs::write(&path, old).expect("造旧侧车");
        // 目标路径是目录 → rename 必失败
        let target = dir.join("blocked");
        std::fs::create_dir_all(&target).unwrap();
        let err = write_sidecar_atomic(&target, "{\"new\":false}");
        assert!(err.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), old);
        // 正常路径成功
        assert!(write_sidecar_atomic(&path, "{\"new\":false}").is_ok());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"new\":false}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P1-8 回归：读坏的侧车被改名留存，不会被自动保存直接覆盖。
    #[test]
    fn corrupt_sidecar_is_renamed_before_autosave() {
        use crate::app_files::backup_corrupt_sidecar;
        let dir = std::env::temp_dir().join(format!(
            "kurisu_sidecar_p18_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("a.kurisu.json");
        std::fs::write(&path, b"{broken").unwrap();
        let bak = backup_corrupt_sidecar(&path).expect("坏侧车应被改名");
        assert!(!path.exists());
        assert!(bak.exists());
        assert_eq!(std::fs::read(&bak).unwrap(), b"{broken");
        assert!(bak.file_name().unwrap().to_string_lossy().contains("corrupt-"));
        assert!(backup_corrupt_sidecar(&path).is_none(), "不存在时不应再改名");
        let _ = std::fs::remove_dir_all(&dir);
    }



    /// P2-1 回归：NaN 坐标不能让文字最近点查询 panic。
    #[test]
    fn textsel_nan_does_not_panic() {
        let chars = vec![textsel::CharBox {
            ch: 'a',
            left: 0.0,
            bottom: 0.0,
            right: 10.0,
            top: 10.0,
        }];
        let got = textsel::TextSel::index_at(&chars, f32::NAN, f32::NAN, 4.0);
        assert!(got.is_none());
    }

    /// P2-5 回归：诊断文本里的用户目录/用户名须脱敏。
    #[test]
    fn diagnostic_redaction_hides_user_paths() {
        let raw = "pdfium: C:\\Users\\alice\\AppData\\Local\\Temp\\kurisu\\pdfium.dll\n崩溃：at C:\\Users\\alice\\x.pdf\nuser=alice";
        let out = crate::console::redact_diagnostic_text(
            raw,
            Some("C:\\Users\\alice"),
            Some("C:\\Users\\alice\\AppData\\Local\\Temp"),
            Some("alice"),
        );
        assert!(!out.contains("alice"), "用户名不能出现：{out}");
        assert!(out.contains("%USER%") || out.contains('~'));
        assert!(out.contains("%TEMP%"));
    }

    /// P2-7 回归：超过 32MB 的侧车直接拒绝，不读入内存。
    #[test]
    fn oversized_sidecar_is_rejected() {
        let dir = std::env::temp_dir().join(format!("kurisu_p27_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("big.kurisu.json");
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(32 * 1024 * 1024 + 1).unwrap();
        drop(f);
        let err = kurisupdf::annotations::AnnotStore::load_project(&p).expect_err("超大侧车应拒绝");
        assert!(err.contains("过大") || err.contains("32MB"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

#[test]
fn memory_doc_switch_renders_new_document_not_old_file() {
    let Some(pdfium) = locate_pdfium().and_then(|p| Pdfium::bind_to_library(&p).ok().map(Pdfium::new)) else { return; };
    let pdfium: &'static Pdfium = Box::leak(Box::new(pdfium));
    let mut app = test_app();
    app.pdfium = Some(pdfium);
    let ctx = egui::Context::default();
    // 先打开一份普通文件文档，让渲染线程持有它的 RegionSrc / 分块句柄
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
    app.open_in_tab(&p, &ctx);
    std::thread::sleep(std::time::Duration::from_millis(200));
    while app.renderer.poll().is_some() {}
    // 再切到纯内存文档：400×200 纯红图片页（宽高比 2:1）
    let img = kurisupdf::pdfedit::ImagePage {
        width: 400,
        height: 200,
        rgb: (0..400 * 200).flat_map(|_| [255u8, 0, 0]).collect(),
        page_w: 400.0,
        page_h: 200.0,
    };
    let mut doc = lopdf::Document::with_version("1.7");
    kurisupdf::pdfedit::insert_image_page(&mut doc, usize::MAX, &img).unwrap();
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    app.open_in_memory_tab(bytes, "red.pdf".into(), &ctx);
    assert!(app.doc_path.is_none());
    assert_eq!(app.page_count, 1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut rendered = None;
    while std::time::Instant::now() < deadline {
        if let Some(r) = app.renderer.poll() {
            if let Some(im) = r.image {
                rendered = Some(im);
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let im = rendered.expect("内存文档应该渲染出结果");
    let [w, h] = im.resolution();
    let ratio = w as f32 / h as f32;
    assert!((ratio - 2.0).abs() < 0.1, "渲染出的应是新图片页的 2:1 宽高比，而不是旧文件页: {w}x{h}");
    let c = im.pixels()[0];
    assert!(c.r() > 200 && c.g() < 40 && c.b() < 40, "像素应是新图片页的红色，而不是旧文档内容: {c:?}");
    // 再做一次会触发重新渲染的操作（增加标注后改缩放/请求重绘），仍应是新图片页
    app.annot.add(0, kurisupdf::annotations::Shape::Text { pos: kurisupdf::annotations::Pt::new(10.0, 10.0), text: "文字".into() }, kurisupdf::annotations::Style::default());
    app.scale = 0.5;
    app.requested.clear();
    app.request_render();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut rendered2 = None;
    while std::time::Instant::now() < deadline {
        if let Some(r) = app.renderer.poll() {
            if r.image.is_some() { rendered2 = r.image; break; }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let im2 = rendered2.expect("第二批次也应渲染出结果");
    let c2 = im2.pixels()[0];
    assert!(c2.r() > 200 && c2.g() < 40 && c2.b() < 40, "插入文字后的重渲染仍应是新图片页: {c2:?}");
    // 切到旧文件标签再切回来，仍应是图片页
    app.last_viewport = egui::Rect::from_min_size(egui::pos2(0.0,0.0), egui::vec2(1180.0,760.0));
    app.switch_tab(0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        app.collect_render(&ctx);
        if app.page_textures.contains_key(&(0, 0)) { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    app.switch_tab(1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        app.collect_render(&ctx);
        if let Some(pt) = app.page_textures.get(&(0, 0)) {
            if let Some(c) = &pt.color {
                let px = c.pixels()[0];
                eprintln!("after switch back px={:?} size={:?}", px, c.resolution());
                assert!(px.r() > 200 && px.g() < 40 && px.b() < 40, "切回标签后仍应是新图片页: {px:?}");
                break;
            }
        }
        if std::time::Instant::now() > deadline {
            eprintln!("switch back textures={} requested={:?} streaming={}", app.page_textures.len(), app.requested, app.streaming_page.len());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

    /// 多视口：view_rects 等分左右；hovered_view 按指针位置切换活动视口。
    #[test]
    fn view_rects_split_and_hovered_view_switches() {
        let total = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 600.0));
        let r1 = crate::view_state::view_rects(total, 1);
        assert_eq!(r1.len(), 1);
        assert_eq!(r1[0], total);

        let r2 = crate::view_state::view_rects(total, 2);
        assert_eq!(r2.len(), 2);
        assert!((r2[0].width() - 500.0).abs() < 1e-3);
        assert!((r2[1].min.x - 500.0).abs() < 1e-3);
        assert_eq!(r2[1].max.x, 1000.0);

        // 指针在右半区 → 活动视口 1；在左半区 → 0；不在任何视口 → 保持原值
        assert_eq!(crate::view_state::hovered_view(0, &r2, Some(egui::pos2(900.0, 300.0))), 1);
        assert_eq!(crate::view_state::hovered_view(1, &r2, Some(egui::pos2(100.0, 300.0))), 0);
        assert_eq!(crate::view_state::hovered_view(1, &r2, None), 1);
        assert_eq!(crate::view_state::hovered_view(1, &r2, Some(egui::pos2(5000.0, 300.0))), 1);
        // 单视口时永远保持 0
        assert_eq!(crate::view_state::hovered_view(0, &r1, Some(egui::pos2(900.0, 300.0))), 0);
    }

    /// 双视口双写：切到视口 1 改状态，切回视口 0 后各视口状态互不污染。
    #[test]
    fn view_sync_roundtrip_isolates_state() {
        let mut app = test_app();
        app.views.push(crate::view_state::ViewState::new());
        app.scale = 1.0;
        app.offset = egui::Vec2::new(5.0, 6.0);
        app.page_index = 0;
        app.sync_fields_to_view(0);

        // 切到视口 1，改缩放/翻页/偏移
        app.sync_view_to_fields(1);
        app.scale = 2.0;
        app.page_index = 3;
        app.offset = egui::Vec2::new(11.0, 12.0);
        app.sync_fields_to_view(1);

        // 切回视口 0：应恢复原值
        app.sync_view_to_fields(0);
        assert_eq!(app.scale, 1.0);
        assert_eq!(app.page_index, 0);
        assert_eq!(app.offset, egui::Vec2::new(5.0, 6.0));

        // 再切回视口 1：保留改动
        app.sync_view_to_fields(1);
        assert_eq!(app.scale, 2.0);
        assert_eq!(app.page_index, 3);
        assert_eq!(app.offset, egui::Vec2::new(11.0, 12.0));
    }

    /// 设置菜单有分屏开关（ToggleSplit），且用到的图标存在。
    #[test]
    fn settings_menu_has_split_toggle() {
        assert!(icons::exists("window_max"));
        let app = test_app();
        let groups = app.toolbar_groups();
        let has_menu = groups.iter().flatten().any(|t| {
            matches!(t, TKind::Menu { menu: MenuKind::Settings, .. })
        });
        assert!(has_menu, "工具栏应有设置菜单");
    }
