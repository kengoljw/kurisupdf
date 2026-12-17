    use super::*;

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


    /// P0-3 回归：保存闭包 panic 时，工作副本必须留在共享槽里，
    /// 且 dirty 与临时镜像文件都在，UI 才能把它还给用户。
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
            temp: temp.clone(),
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
        assert!(kept.temp.exists(), "临时镜像文件不能提前删掉");
        assert_eq!(kept.temp, temp);
        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P1-9 回归：侧车写入失败时原文件不变，没有留下半截 JSON。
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

    /// P1-8 回归：读坏的侧车被改名留存，不会因为自动保存被直接覆盖。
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

    /// P2-5 回归：诊断文本里的用户目录 / 用户名被脱敏。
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

    /// P2-7 回归：超过 32MB 的侧车直接拒绝，不去读进内存。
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
