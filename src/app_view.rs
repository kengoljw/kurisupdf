//! 画布上的标注绘制（形状/文字/测量标签/尺寸线/填充）。
//!
//! 从 `main.rs` 搬出来的第二阶段：这些方法只读 `PdfApp` 的状态、只往 painter 上画，
//! 不改变交互状态，所以搬走以后行为不变（有既有测试兜底）。

use crate::annotations;
use crate::paint_dashed;
use crate::PdfApp;
use eframe::egui;
use kurisupdf::annotations::{LineStyle, Pt, Shape};
use kurisupdf::layout;
use kurisupdf::annotations::Tool;
use crate::doc_state::RegionTex;
use crate::icons;
use crate::{pack_groups, Cmd, MenuKind, TKind, ORDINARY_TOOLS};
use crate::DragKind;
use crate::PAGE_GAP;
use crate::rot_in_page;

impl PdfApp {
    pub(crate) fn viewer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // 搜索：输入变了才重搜（300ms 防抖），实际抽取/匹配在后台线程做，
        // 主线程一帧都不等——密集图纸首次数秒也不会把界面冻住。
        if self.search.query_changed() {
            self.search.trigger_search = true;
        }
        if self.search.trigger_search && self.search.should_run_now() {
            self.search_submit(ctx);
        }

        // 侧边栏必须先于中央面板声明，才能正确占用左侧空间
        if self.show_sidebar && self.doc.is_some() {
            egui::Panel::left("sidebar")
                .resizable(true)
                .default_size(220.0)
                .size_range(180.0..=360.0)
                .show(ui, |ui| {
                    self.sidebar.tick();
                    if self.sidebar.needs_work() {
                        // 书签/页尺寸等锁被推迟了：几十毫秒后再来试，不然没输入就永远不刷新
                        ctx.request_repaint_after(std::time::Duration::from_millis(120));
                    }
                    // 正在整页渲染的页、当前页/下一页都不排缩略图
                    // （整页图出来直接缩，见 provide_thumb）
                    let mut pending: Vec<usize> = self.requested.keys().copied().collect();
                    pending.push(self.page_index);
                    if self.page_index + 1 < self.page_count {
                        pending.push(self.page_index + 1);
                    }
                    self.sidebar.set_pending_pages(pending);
                    if let Some(page) = self.sidebar.show(ui, ctx) {
                        self.goto_page(page);
                    }
                    // 缩略图拖拽换页序（真的改 PDF 文件）
                    if let Some((from, to)) = self.sidebar.take_pending_move() {
                        self.move_page(from, to, ctx);
                    }
                });
        }

        self.annot_list_panel(ui);

        // 画布底色比面板更深一档，让图纸"浮"起来
        let canvas_fill = ui.visuals().extreme_bg_color;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(canvas_fill))
            .show(ui, |ui| {
            self.handle_keys(ctx);

            let avail = ui.available_rect_before_wrap();
            self.last_viewport = avail;

            // 输入：滚轮滚动 / Ctrl+滚轮或捏合缩放
            let panel_min = ui.max_rect().min;
            let (scroll, hover, zoom, ctrl) = ctx.input(|i| {
                (
                    i.smooth_scroll_delta,
                    i.pointer.hover_pos(),
                    i.zoom_delta(),
                    i.modifiers.ctrl,
                )
            });

            self.pointer_pos = hover;
            self.pointer_down = ctx.input(|i| i.pointer.primary_down());
            self.last_modifiers = ctx.input(|i| i.modifiers);

            let mut need_repaint = false;
            if zoom != 1.0 {
                self.zoom_at(zoom, hover, panel_min);
                need_repaint = true;
            } else if ctrl && scroll.y != 0.0 {
                self.zoom_at((scroll.y * 0.002).exp(), hover, panel_min);
                need_repaint = true;
            } else if scroll.y != 0.0 {
                if self.continuous_mode {
                    self.scroll_y -= scroll.y;
                    self.clamp_scroll(avail.height());
                    // 同步当前页
                    self.page_index = layout::page_at_scroll(
                        &self.page_dims,
                        self.scale,
                        PAGE_GAP,
                        self.scroll_y,
                        avail.height(),
                        0.4,
                    );
                } else {
                    self.offset.y += scroll.y;
                }
                need_repaint = true;
            }
            if scroll.x != 0.0 && self.continuous_mode {
                self.offset.x += scroll.x;
                need_repaint = true;
            }

            // 拖拽平移
            let response = ui.allocate_rect(avail, egui::Sense::click_and_drag());

            // 右键：切换「标注 / 手型 / 选字」模式
            let menu_rect = response
                .context_menu(|ui| self.canvas_menu_ui(ui))
            .map(|r| r.response.rect);
            self.menu_rect = menu_rect;

            // 先处理标注输入（优先级高于平移）
            let (pressed, dbl, down, released, interact_pos) = ctx.input(|i| {
                (
                    i.pointer.primary_pressed(),
                    i.pointer.button_double_clicked(egui::PointerButton::Primary),
                    i.pointer.primary_down(),
                    i.pointer.primary_released(),
                    i.pointer.interact_pos(),
                )
            });
            // 演示/截图：没有真鼠标时也能指定一个指针位置（KURISU_CURSOR=x,y）
            // 属性面板的"指针是否在画布上"也认它，所以离屏截图也能拍到面板
            self.pointer_pos = interact_pos; // 先记下真鼠标位置
            let interact_pos = match std::env::var("KURISU_CURSOR") {
                Ok(v) => v.split_once(',').and_then(|(x, y)| {
                    Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
                }),
                Err(_) => interact_pos,
            };
            self.pointer_pos = interact_pos;
            let mut annot_busy = false;
            // 指针停在浮动窗（属性面板/文字编辑）上时，不要把它当成画布点击，
            // 否则点一下属性面板就会把选中清掉、改动也随之丢失。
            // 注意：不能用 is_pointer_over_egui()——画布本身也算 egui 区域，
            // 那样会把所有标注操作都挡掉。
            // 任何位于画布之上的 egui 图层——属性条、右键菜单、拾色器弹窗、
            // 下拉弹层、提示框——都算「在 UI 上」，一律不转发给画布。
            // 只用矩形判断会漏掉拾色器这种弹出层（它比属性条大很多）。
            let canvas_layer = ui.layer_id();
            let over_ui = match interact_pos {
                Some(pos) => ctx
                    .layer_id_at(pos)
                    .map(|l| l != canvas_layer)
                    .unwrap_or(false),
                None => false,
            };
            // 拖拽过程中不因为指针掠过浮动窗而中断
            let dragging = self.drag.is_some() && (down || released);
            // 表单填写面板打开时：点在字段上只选中字段，不触发标注工具
            let mut form_busy = false;
            if self.doc.is_some() && self.show_forms && self.forms_loaded && !over_ui {
                if let Some(pos) = interact_pos {
                    if let Some(page) = self.page_at_screen(pos, avail) {
                        if let Some(fi) = self.form_field_at(page, pos, avail) {
                            if pressed {
                                self.form_selected = Some(fi);
                                form_busy = true;
                                ctx.request_repaint();
                            }
                        }
                    }
                }
            }
            if self.doc.is_some() && (!over_ui || dragging) && !form_busy {
                match self.annot.tool {
                    Tool::Hand => {}
                    Tool::TextSelect => {
                        annot_busy = self.handle_text_select(
                            avail,
                            interact_pos,
                            pressed,
                            down,
                            released,
                        );
                    }
                    _ => {
                        annot_busy = self.handle_annotation_input(
                            avail,
                            interact_pos,
                            pressed,
                            dbl,
                            down,
                            released,
                        );
                    }
                }
            }

            // 绘制/拖拽中持续重绘，保证预览实时
            if annot_busy || self.annot.draft.is_some() || self.drag.is_some() {
                ctx.request_repaint();
            }

            if response.dragged_by(egui::PointerButton::Middle) {
                let d = response.drag_delta();
                if self.continuous_mode {
                    self.scroll_y -= d.y;
                    self.clamp_scroll(avail.height());
                } else {
                    self.offset += d;
                }
                need_repaint = true;
            } else if response.dragged_by(egui::PointerButton::Primary)
                && !annot_busy
                && matches!(self.annot.tool, Tool::Select | Tool::Hand)
            {
                // 选择工具下，空白处拖拽平移视图
                let d = response.drag_delta();
                if self.continuous_mode {
                    self.scroll_y -= d.y;
                    self.clamp_scroll(avail.height());
                } else {
                    self.offset += d;
                }
                self.offset.x += if self.continuous_mode { d.x } else { 0.0 };
                need_repaint = true;
            }

            if need_repaint {
                self.request_render();
            } else {
                // 每帧补一次请求（幂等：已请求/已缓存/已够清都直接返回）。
                // 深度放大的区域图就是靠这里在视口变化后补上的。
                self.request_render();
            }

            let painter = ui.painter_at(avail);
            // 画布底色跟随主题（深色灰 / 浅色灰）
            painter.rect_filled(
                avail,
                0.0,
                if self.theme_dark {
                    egui::Color32::from_gray(60)
                } else {
                    egui::Color32::from_gray(205)
                },
            );

            if self.doc.is_none() {
                self.empty_state(&painter, avail, &response, ctx);
                return;
            }

            if self.continuous_mode {
                self.draw_continuous(&painter, avail);
            } else {
                self.draw_single(&painter, avail);
            }

            // 表单字段覆盖层（画在页面之上、我的标注之下）
            self.draw_form_overlay(&painter, avail);

            // 鼠标位置对应的 PDF 坐标（供标注预览橡皮筋）
            let mouse_pdf = interact_pos.and_then(|p| {
                let pg = self.page_at_screen(p, avail)?;
                let pt = self.screen_to_pdf(pg, p, avail)?;
                Some((pg, pt))
            });

            // 标注层（画在页面之上）
            self.draw_annotations(&painter, avail, mouse_pdf);
            // 叠放候选：给每个候选标个号，指到哪一行就亮哪个
            self.paint_pick_marks(&painter, avail);

            // 尺寸标注的两点预览
            if let (Some((pg, a)), Some((hpage, hpt))) = (self.dim_first, mouse_pdf) {
                if pg == hpage {
                    let style = self.annot.style.clone();
                    let w = if style.screen_fixed {
                        style.width
                    } else {
                        (style.width * self.scale).clamp(0.5, 24.0)
                    };
                    self.paint_dimension_draft(
                        &painter, pg, avail, a, hpt, &style, w,
                        self.stroke_color(&style),
                    );
                }
            }
            // 校准：第一点已选时画一条待定直线
            if let (Some((pg, a)), Some((hpage, hpt))) = (self.calib_first, mouse_pdf) {
                if pg == hpage {
                    if let (Some(sa), Some(sb)) = (self.pdf_to_screen(pg, a, avail), self.pdf_to_screen(hpage, hpt, avail)) {
                        painter.line_segment([sa, sb], egui::Stroke::new(1.5, egui::Color32::from_rgb(240, 160, 40)));
                        painter.circle_filled(sa, 3.5, egui::Color32::from_rgb(240, 160, 40));
                    }
                }
            }
            // 角度/半径的三点预览：已点下的点 + 到光标处的橡皮筋
            if let Some((tool, pg, pts)) = &self.pending_pick {
                if let Some((hpage, hpt)) = mouse_pdf {
                    if hpage == *pg {
                        let accent = egui::Color32::from_rgb(240, 160, 40);
                        for p in pts {
                            if let Some(sp) = self.pdf_to_screen(*pg, *p, avail) {
                                painter.circle_filled(sp, 3.5, accent);
                            }
                        }
                        if let Some(last) = pts.last() {
                            if let (Some(s0), Some(s1)) = (
                                self.pdf_to_screen(*pg, *last, avail),
                                self.pdf_to_screen(hpage, hpt, avail),
                            ) {
                                paint_dashed(
                                    &painter,
                                    vec![s0, s1],
                                    1.5,
                                    accent,
                                    (5.0, 4.0),
                                );
                            }
                        }
                        if *tool == Tool::MeasureAngle && pts.len() == 2 {
                            let style = self.annot.style.clone();
                            let mut preview = style.clone();
                            preview.opacity = 150;
                            preview.line_style = LineStyle::Dashed;
                            self.paint_shape(
                                &painter,
                                avail,
                                *pg,
                                &Shape::Angle {
                                    a: pts[1],
                                    b: pts[0],
                                    c: hpt,
                                },
                                &preview,
                                None,
                                false,
                                None,
                                0.0,
                                Pt::default(),
                            );
                        }
                    }
                }
            }
            // 图章面板选了章：在光标处画半透明预览（点一下落位）
            if let (Some(text), Some((hpage, hpt))) = (self.pending_stamp.as_deref(), mouse_pdf) {
                let mut preview = self.annot.style.clone();
                preview.stroke = [200, 32, 32];
                preview.fill = None;
                preview.opacity = 140;
                preview.width = 1.2;
                preview.text_bold = true;
                let (w, h) = (120.0f32, 44.0f32);
                self.paint_shape(
                    &painter,
                    avail,
                    hpage,
                    &Shape::Stamp {
                        a: Pt::new(hpt.x - w * 0.5, hpt.y - h * 0.5),
                        b: Pt::new(hpt.x + w * 0.5, hpt.y + h * 0.5),
                        text: text.to_owned(),
                    },
                    &preview,
                    None,
                    false,
                    None,
                    0.0,
                    Pt::default(),
                );
            }
            // 从图库面板拖出来的符号：在光标处画半透明预览（松手就落在这里）
            if let (Some(id), Some((hpage, hpt))) = (self.drag_symbol.as_deref(), mouse_pdf) {
                if let (Some(def), Some(c)) = (
                    self.symbols.get(id),
                    self.pdf_to_screen(hpage, hpt, avail),
                ) {
                    let half = 24.0 * self.scale.max(0.05);
                    let rect = egui::Rect::from_center_size(c, egui::vec2(half * 2.0, half * 2.0));
                    let tint = egui::Color32::from_rgba_unmultiplied(40, 130, 200, 200);
                    for path in &def.paths {
                        let pts: Vec<egui::Pos2> = path
                            .points
                            .iter()
                            .map(|(u, v)| {
                                egui::pos2(
                                    rect.left() + u * rect.width(),
                                    // 符号 y 向上，屏幕 y 向下
                                    rect.bottom() - v * rect.height(),
                                )
                            })
                            .collect();
                        if pts.len() < 2 {
                            continue;
                        }
                        if path.filled {
                            painter.add(egui::Shape::convex_polygon(
                                pts.clone(),
                                tint.gamma_multiply(0.25),
                                egui::Stroke::new(1.2, tint),
                            ));
                        } else if path.closed {
                            painter.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.2, tint)));
                        } else {
                            painter.add(egui::Shape::line(pts, egui::Stroke::new(1.2, tint)));
                        }
                    }
                }
            }
            // 按参考点缩放：基点、参考点 1、两点连线和缩放预览
            if let Some(pick) = self.scale_ref.clone() {
                let accent = egui::Color32::from_rgb(40, 130, 200);
                let font = egui::FontId::proportional(11.0);
                let pick_page = self.annot.get(pick.id).map(|a| a.page).unwrap_or(0);
                if let Some(base) = pick.base {
                    if let Some(sb) = self.pdf_to_screen(pick_page, base, avail) {
                        // 基点：双圈 + 十字，和吸附提示区分开
                        painter.circle_stroke(sb, 5.0, egui::Stroke::new(1.6, accent));
                        painter.circle_stroke(sb, 8.5, egui::Stroke::new(1.0, accent));
                        painter.line_segment(
                            [sb - egui::vec2(12.0, 0.0), sb + egui::vec2(12.0, 0.0)],
                            egui::Stroke::new(1.0, accent),
                        );
                        painter.line_segment(
                            [sb - egui::vec2(0.0, 12.0), sb + egui::vec2(0.0, 12.0)],
                            egui::Stroke::new(1.0, accent),
                        );
                        painter.text(
                            sb + egui::vec2(11.0, -16.0),
                            egui::Align2::LEFT_TOP,
                            "基点",
                            font.clone(),
                            accent,
                        );
                    }
                }
                if let (Some(p1), Some((hpage, hpt))) = (pick.p1, mouse_pdf) {
                    if let (Some(sp1), Some(sh)) = (
                        self.pdf_to_screen(pick_page, p1, avail),
                        self.pdf_to_screen(hpage, hpt, avail),
                    ) {
                        painter.circle_filled(sp1, 4.0, accent);
                        painter.add(egui::Shape::dashed_line(
                            &[sp1, sh],
                            egui::Stroke::new(1.4, accent),
                            6.0,
                            4.0,
                        ));
                        // 距离按当前比例尺换算成实际长度，顺手显示出来
                        let d = p1.dist(&hpt);
                        let mm = d * self.annot.scale.mm_per_pt;
                        let label = if self.annot.measure_unit == kurisupdf::annotations::MeasureUnit::Mm {
                            format!("{mm:.1} mm")
                        } else {
                            format!("{:.3} m", mm / 1000.0)
                        };
                        let mid = sp1 + (sh - sp1) * 0.5;
                        painter.text(
                            mid + egui::vec2(8.0, -8.0),
                            egui::Align2::LEFT_BOTTOM,
                            label,
                            font.clone(),
                            accent,
                        );
                        // 预览：把图片按当前比例缩放后的虚线框（还没点下去就能看出大小）
                        if let Some(a) = self.annot.get(pick.id) {
                            if let Shape::Image { a: c0, b: c1, .. } = &a.shape {
                                let w = (c1.x - c0.x).abs().max(0.1);
                                let s = (d / w).clamp(0.01, 100.0);
                                let base = pick.base.unwrap_or(*c0);
                                let m = |p: &Pt| {
                                    Pt::new(base.x + (p.x - base.x) * s, base.y + (p.y - base.y) * s)
                                };
                                let (n0, n1) = (m(c0), m(c1));
                                if let (Some(s0), Some(s1)) = (
                                    self.pdf_to_screen(a.page, n0, avail),
                                    self.pdf_to_screen(a.page, n1, avail),
                                ) {
                                    let r = egui::Rect::from_two_pos(s0, s1);
                                    painter.add(egui::Shape::dashed_line(
                                        &[
                                            r.left_top(),
                                            r.right_top(),
                                            r.right_bottom(),
                                            r.left_bottom(),
                                            r.left_top(),
                                        ],
                                        egui::Stroke::new(1.0, accent.gamma_multiply(0.75)),
                                        5.0,
                                        4.0,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            // 标定比例尺：标出尺寸标注的两个端点（它们本身没有可见标记）
            if self.annot.tool == Tool::Calibrate {
                self.paint_calibrate_targets(&painter, avail);
            }
            // 吸附命中点提示
            if let Some((pg, sp)) = self.snap_hint {
                if let Some(s) = self.pdf_to_screen(pg, sp, avail) {
                    let c = egui::Color32::from_rgb(60, 200, 120);
                    painter.circle_stroke(s, 6.0, egui::Stroke::new(1.5, c));
                    painter.line_segment([s - egui::vec2(9.0, 0.0), s + egui::vec2(9.0, 0.0)], egui::Stroke::new(1.0, c));
                    painter.line_segment([s - egui::vec2(0.0, 9.0), s + egui::vec2(0.0, 9.0)], egui::Stroke::new(1.0, c));
                }
            }

            // 吸附放大镜：只要吸上了端点/线中心就亮出来，十字 = 最终落点；
            // 标定时全程显示（没吸上也要看准落点）
            if self.loupe_wanted() {
                if let Some(pos) = interact_pos {
                    self.paint_loupe(&painter, avail, pos);
                }
            }
            // 框选矩形
            if let Some(DragKind::Band { page, start, cur }) =
                self.drag.as_ref().map(|d| d.kind.clone())
            {
                if let (Some(sa), Some(sb)) =
                    (self.pdf_to_screen(page, start, avail), self.pdf_to_screen(page, cur, avail))
                {
                    let r = egui::Rect::from_two_pos(sa, sb);
                    painter.rect_filled(
                        r,
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(60, 140, 240, 28),
                    );
                    painter.rect_stroke(
                        r,
                        0.0,
                        egui::Stroke::new(1.0, egui::Color32::from_rgb(60, 140, 240)),
                        egui::StrokeKind::Middle,
                    );
                }
            }
            // 文字选中高亮
            self.draw_text_selection(&painter, avail);
            // 复制等操作的短暂提示
            self.paint_region_hint(&painter, avail, ui.input(|i| i.time));
            self.draw_toast(&painter, avail, ctx);
            self.draw_autosave_error(&painter, avail);

            // 搜索高亮
            if self.search.has_results() {
                self.draw_search_highlights(&painter, avail);
            }

        });
    }

    /// 把页面纹理按当前旋转画到 `view_rect` 里（用带 UV 的 Mesh，支持任意角度）。

    /// 把整页纹理（可能由多条横条组成）铺满页面矩形。
    pub(crate) fn paint_page_tex(
        &self,
        painter: &egui::Painter,
        view_rect: egui::Rect,
        pt: &crate::doc_state::PageTex,
    ) {
        if pt.strips.is_empty() {
            return;
        }
        let total = (pt.height_px.max(1)) as f32;
        if pt.strips.len() == 1 && pt.strips[0].y == 0 && pt.strips[0].h >= pt.height_px {
            self.paint_quad(painter, view_rect, (0.0, 0.0, 1.0, 1.0), pt.strips[0].tex.id());
            return;
        }
        for s in &pt.strips {
            let v0 = (s.y as f32 / total).clamp(0.0, 1.0);
            let v1 = ((s.y + s.h) as f32 / total).clamp(0.0, 1.0);
            if v1 <= v0 {
                continue;
            }
            self.paint_quad(painter, view_rect, (0.0, v0, 1.0, v1), s.tex.id());
        }
    }

    /// 从整页纹理里取一块 uv（放大镜兜底用），支持多条横条拼接。
    pub(crate) fn paint_page_uv_in_rect(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        pt: &crate::doc_state::PageTex,
        uv: (f32, f32, f32, f32),
    ) {
        if pt.strips.is_empty() || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let (u0, v0, u1, v1) = uv;
        if let Some(id) = pt.single_tex_id() {
            painter.image(
                id,
                rect,
                egui::Rect::from_min_max(egui::pos2(u0, v0), egui::pos2(u1, v1)),
                egui::Color32::WHITE,
            );
            return;
        }
        let total = pt.height_px.max(1) as f32;
        let span_v = (v1 - v0).max(1e-6);
        for s in &pt.strips {
            let sv0 = s.y as f32 / total;
            let sv1 = (s.y + s.h) as f32 / total;
            let iv0 = v0.max(sv0);
            let iv1 = v1.min(sv1);
            if iv1 <= iv0 {
                continue;
            }
            let top = rect.top() + (iv0 - v0) / span_v * rect.height();
            let bottom = rect.top() + (iv1 - v0) / span_v * rect.height();
            let sub = egui::Rect::from_min_max(
                egui::pos2(rect.left(), top),
                egui::pos2(rect.right(), bottom),
            );
            let span_s = (sv1 - sv0).max(1e-6);
            let lv0 = (iv0 - sv0) / span_s;
            let lv1 = (iv1 - sv0) / span_s;
            painter.image(
                s.tex.id(),
                sub,
                egui::Rect::from_min_max(egui::pos2(u0, lv0), egui::pos2(u1, lv1)),
                egui::Color32::WHITE,
            );
        }
    }

    /// 把页面矩形里的一块（uv 范围）画出来。整页图用 (0,0,1,1)，区域图用它自己那块。
    ///
    /// 坐标系必须用**屏幕上的页面矩形**，不能用"请求位图的宽度"：
    /// 位图宽度有上限（MAX_RENDER_W），而高度是按缩放算的，
    /// 拿这两个当宽高会把页面竖向拉长（1200% 时肉眼可见）。
    pub(crate) fn paint_quad(
        &self,
        painter: &egui::Painter,
        view_rect: egui::Rect,
        uv: (f32, f32, f32, f32),
        tex_id: egui::TextureId,
    ) {
        let (uw, uh) = (view_rect.width(), view_rect.height());
        let rot = self.rotation;
        let (u0, v0, u1, v1) = uv;
        // (未旋转页面内的相对坐标, 纹理 uv)
        let corners = [
            (u0, v0, 0.0f32, 0.0f32),
            (u1, v0, 1.0, 0.0),
            (u1, v1, 1.0, 1.0),
            (u0, v1, 0.0, 1.0),
        ];
        let mut mesh = egui::Mesh::default();
        mesh.texture_id = tex_id;
        for (ux, uy, tu, tv) in corners {
            let local = egui::pos2(ux * uw, uy * uh);
            let r = rot_in_page(egui::vec2(uw, uh), rot, local);
            let mut v = egui::epaint::Vertex::untextured(
                view_rect.min + r.to_vec2(),
                egui::Color32::WHITE,
            );
            v.uv = egui::pos2(tu, tv);
            mesh.vertices.push(v);
        }
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        painter.add(egui::Shape::mesh(mesh));
    }

    /// 还没有位图时，在页面中央画一个"渲染中"转圈。
    ///
    /// 以前这里是一片空白：大图纸首页要一秒多，用户会以为卡死了。
    /// 宁可直接等清晰的图，也不要先糊一张（那种"先模糊后精细"更难受）。
    pub(crate) fn paint_rendering_hint(&self, painter: &egui::Painter, rect: egui::Rect) {
        // 提示要画在**看得见的那部分**页面里（100% 缩放下整页比视口大得多，
        // 画在页面几何中心的话往往在屏幕外）
        let vis = rect.intersect(painter.clip_rect());
        if vis.width() < 120.0 || vis.height() < 80.0 {
            return;
        }
        let ctx = painter.ctx();
        let t = ctx.input(|i| i.time) as f32;
        let c = vis.center();
        let r = 10.0;
        let dark = self.theme_dark;
        let accent = crate::theme::hint_border(dark);
        painter.circle_filled(c, r + 7.0, crate::theme::spinner_bg(dark));
        // 转圈：72° 的弧，随时间旋转
        let base = t * 4.0;
        let mut pts = Vec::new();
        for i in 0..=8 {
            let a = base + i as f32 / 8.0 * std::f32::consts::TAU * 0.2;
            pts.push(c + egui::vec2(a.cos() * r, a.sin() * r));
        }
        for w in pts.windows(2) {
            painter.line_segment([w[0], w[1]], egui::Stroke::new(2.0, accent));
        }
        painter.text(
            c + egui::vec2(0.0, r + 14.0),
            egui::Align2::CENTER_TOP,
            "渲染中…",
            egui::FontId::proportional(11.0),
            crate::theme::hint_subtext(dark),
        );
    }

    /// 这一页上次渲染失败：画一块看得见的说明，而不是让用户对着空白猜。
    ///
    /// 以前失败只清掉在途标记、过 800ms 再试一次，界面上什么都不说——
    /// 用户看到的就是"这一页一直白着"，然后开始怀疑程序卡死了。
    pub(crate) fn paint_failed_hint(&self, painter: &egui::Painter, rect: egui::Rect) {
        let vis = rect.intersect(painter.clip_rect());
        if vis.width() < 180.0 || vis.height() < 96.0 {
            return;
        }
        let c = vis.center();
        let w = 236.0f32;
        let h = 74.0f32;
        let box_rect = egui::Rect::from_center_size(c, egui::vec2(w, h));
        let dark = self.theme_dark;
        let edge = crate::theme::hint_border(dark);
        painter.rect_filled(box_rect, 6.0, crate::theme::hint_bg(dark));
        painter.rect_stroke(
            box_rect,
            6.0,
            egui::Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        painter.text(
            box_rect.center() + egui::vec2(0.0, -12.0),
            egui::Align2::CENTER_CENTER,
            "这一页渲不出来",
            egui::FontId::proportional(14.0),
            crate::theme::hint_text(dark),
        );
        painter.text(
            box_rect.center() + egui::vec2(0.0, 10.0),
            egui::Align2::CENTER_CENTER,
            "点一下重试（放大/缩放一次也行）",
            egui::FontId::proportional(11.5),
            crate::theme::hint_subtext(dark),
        );
    }

    /// 单页模式绘制。
    pub(crate) fn draw_single(&self, painter: &egui::Painter, avail: egui::Rect) {
        let page = self.page_index;
        let size = self.view_size_px(page);
        let rect = egui::Rect::from_min_size(avail.min + self.offset, size);

        // 页面底色（未渲染完成时的占位）
        painter.rect_filled(rect, 0.0, egui::Color32::WHITE);

        // 宽度不一定正好等于当前需要（缩放中）：照样按页面矩形拉伸显示，
        // 比"等新图、先留白"看起来快得多
        match (
            self.page_textures.get(&page),
            self.region_tex.get(&page),
        ) {
            (Some(pt), region) => {
                self.paint_page_tex(painter, rect, pt);
                if let Some(rt) = region {
                    self.paint_region(painter, page, rect, rt);
                }
            }
            (None, Some(rt)) => self.paint_region(painter, page, rect, rt),
            (None, None) => {
                if self.render_failed.contains(&page) {
                    self.paint_failed_hint(painter, rect);
                } else {
                    self.paint_rendering_hint(painter, rect);
                }
            }
        }
    }

    /// 正在补视口那块清晰图时，右上角给个提示（不然用户只看到"很糊但没动静"）。
    pub(crate) fn paint_region_hint(&self, painter: &egui::Painter, avail: egui::Rect, time: f64) {
        if self.region_requested.is_empty() || !avail.is_positive() || avail.width() < 320.0 {
            return;
        }
        let text = format!("清晰化中{}", ".".repeat(1 + (time as usize * 2) % 3));
        let anchor = avail.right_top() + egui::vec2(-14.0, 12.0);
        let font = egui::FontId::proportional(12.0);
        let galley = painter.layout_no_wrap(text, font, egui::Color32::from_rgb(120, 96, 60));
        let pad = egui::vec2(8.0, 4.0);
        let rect = egui::Rect::from_min_size(
            anchor - egui::vec2(galley.size().x + pad.x * 2.0, 0.0),
            galley.size() + pad * 2.0,
        );
        painter.rect_filled(
            rect,
            4.0,
            egui::Color32::from_rgba_unmultiplied(255, 250, 240, 230),
        );
        painter.galley(rect.min + pad, galley, egui::Color32::from_rgb(120, 96, 60));
    }

    /// 把区域图贴到页面矩形里它对应的那一块（盖在整页图上面，更清晰）。
    pub(crate) fn paint_region(&self, painter: &egui::Painter, page: usize, view_rect: egui::Rect, rt: &RegionTex) {
        let Some((w_pts, h_pts)) = self.page_dims.get(page).copied() else {
            return;
        };
        if w_pts <= 0.0 || h_pts <= 0.0 {
            return;
        }
        let uv = (
            (rt.region.x / w_pts).clamp(0.0, 1.0),
            (rt.region.y / h_pts).clamp(0.0, 1.0),
            (rt.region.right() / w_pts).clamp(0.0, 1.0),
            (rt.region.bottom() / h_pts).clamp(0.0, 1.0),
        );
        self.paint_quad(painter, view_rect, uv, rt.tex.id());
    }

    /// 连续模式绘制：多页纵向排列。
    pub(crate) fn draw_continuous(&self, painter: &egui::Painter, avail: egui::Rect) {
        let tops = self.page_tops();
        let min_y = self.scroll_y;
        let max_y = self.scroll_y + avail.height();

        for page in 0..self.page_dims.len() {
            let size = self.view_size_px(page);
            let (w, h) = (size.x, size.y);
            let top = tops[page];
            if top + h < min_y - PAGE_GAP || top > max_y + PAGE_GAP {
                continue;
            }

            let screen_y = avail.top() - self.scroll_y + top;
            let x = avail.center().x - w * 0.5 + self.offset.x;
            let rect = egui::Rect::from_min_size(egui::pos2(x, screen_y), egui::vec2(w, h));

            // 存在两页之间的阴影/间隙感：先画白底
            painter.rect_filled(rect, 2.0, egui::Color32::WHITE);

            match (self.page_textures.get(&page), self.region_tex.get(&page)) {
                (Some(pt), region) => {
                    self.paint_page_tex(painter, rect, pt);
                    if let Some(rt) = region {
                        self.paint_region(painter, page, rect, rt);
                    }
                }
                (None, Some(rt)) => self.paint_region(painter, page, rect, rt),
                (None, None) => {
                    if self.render_failed.contains(&page) {
                        self.paint_failed_hint(painter, rect);
                    } else {
                        self.paint_rendering_hint(painter, rect);
                    }
                }
            }
        }
    }

    /// 绘制搜索高亮（支持两种模式）。
    pub(crate) fn draw_search_highlights(&self, painter: &egui::Painter, avail: egui::Rect) {
        if self.search.hits.is_empty() {
            return;
        }

        let tops = self.page_tops();

        for (idx, hit) in self.search.hits.iter().enumerate() {
            let page = hit.page;
            if page >= self.page_dims.len() {
                continue;
            }

            let scale = self.scale;
            let page_h_pts = self.page_dims[page].1;
            let page_w = self.page_width_px(page) as f32;
            let page_h = self.page_height_px(page);

            // 该页在屏幕上的左上角
            let (origin_x, origin_y) = if self.continuous_mode {
                let top = tops[page];
                let screen_y = avail.top() - self.scroll_y + top;
                let x = avail.center().x - page_w * 0.5 + self.offset.x;
                (x, screen_y)
            } else {
                if page != self.page_index {
                    continue;
                }
                (avail.min.x + self.offset.x, avail.min.y + self.offset.y)
            };

            // PDF 坐标 -> 屏幕（y 轴翻转）
            let x1 = origin_x + hit.rect.min.x * scale;
            let x2 = origin_x + hit.rect.max.x * scale;
            let y1 = origin_y + (page_h_pts - hit.rect.max.y) * scale;
            let y2 = origin_y + (page_h_pts - hit.rect.min.y) * scale;

            // 视口裁剪
            let hl_rect = egui::Rect::from_min_max(egui::pos2(x1, y1), egui::pos2(x2, y2));
            if !avail.intersects(hl_rect) {
                continue;
            }
            let _ = page_h;

            let is_current = idx == self.search.current_hit;
            painter.rect_filled(
                hl_rect,
                2.0,
                if is_current {
                    egui::Color32::from_rgba_unmultiplied(255, 235, 0, 170)
                } else {
                    egui::Color32::from_rgba_unmultiplied(255, 200, 0, 90)
                },
            );
        }
    }

    pub(crate) fn title_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let h = 30.0;
        egui::Panel::top("titlebar")
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin::symmetric(8, 0)),
            )
            .show(ui, |ui| {
                ui.set_height(h);
                let bar = ui.available_rect_before_wrap();
                let btn_w = 34.0;
                // 右侧三个窗口按钮
                let buttons = egui::Rect::from_min_max(
                    egui::pos2(bar.right() - btn_w * 3.0, bar.top()),
                    egui::pos2(bar.right(), bar.top() + h),
                );
                // 左边：图标 + 名字
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(bar.left() + 12.0, bar.top() + h * 0.5),
                    egui::vec2(16.0, 16.0),
                );
                if let Some(tex) = self.app_icon_tex(ui.ctx(), icon_rect.width()) {
                    ui.painter().image(
                        tex.id(),
                        icon_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                ui.painter().text(
                    egui::pos2(bar.left() + 26.0, bar.top() + h * 0.5),
                    egui::Align2::LEFT_CENTER,
                    "KURISUpdf",
                    egui::FontId::proportional(13.5),
                    ui.visuals().text_color(),
                );

                // 拖动 / 双击最大化
                let drag_area = egui::Rect::from_min_max(bar.min, egui::pos2(buttons.left(), bar.bottom()));
                let resp = ui.interact(
                    drag_area,
                    ui.scope_id().with("titlebar_drag"),
                    egui::Sense::click_and_drag(),
                );
                if resp.double_clicked() {
                    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                } else if resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                // 三个按钮
                let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                for (i, (name, tip)) in [
                    ("minus", "最小化"),
                    ("window_max", if maxed { "还原" } else { "最大化" }),
                    ("close", "关闭"),
                ]
                .into_iter()
                .enumerate()
                {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(buttons.left() + i as f32 * btn_w, buttons.top()),
                        egui::vec2(btn_w, h),
                    );
                    let id = ui.scope_id().with(("winbtn", i));
                    let resp = ui.interact(r, id, egui::Sense::click());
                    let hovered = resp.hovered();
                    if hovered {
                        let fill = if i == 2 {
                            egui::Color32::from_rgb(0xC0, 0x39, 0x2B)
                        } else {
                            ui.visuals().widgets.hovered.bg_fill
                        };
                        ui.painter().rect_filled(r, 0.0, fill);
                    }
                    let color = if hovered && i == 2 {
                        egui::Color32::WHITE
                    } else {
                        ui.visuals().text_color()
                    };
                    let ic = egui::Rect::from_center_size(r.center(), egui::vec2(13.0, 13.0));
                    icons::paint(ui.painter(), ic, name, color);
                    if resp.on_hover_text(tip).clicked() {
                        match i {
                            0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                            1 => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maxed)),
                            _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                        }
                    }
                }
            });
    }

    /// 标签栏：一个文件一个标签，可切换/关闭/新开。
    pub(crate) fn tab_strip(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.tabs.is_empty() {
            return;
        }
        let mut switch: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut open_new = false;
        egui::Panel::top("tabs")
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .inner_margin(egui::Margin::symmetric(6, 3)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    egui::ScrollArea::horizontal()
                        .id_salt("tab_scroll")
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                        )
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (i, t) in self.tabs.iter().enumerate() {
                                    let active = i == self.active_tab && t.state.is_none();
                                    let dirty_mark = if self.tab_dirty(i) { "*" } else { "" };
                                    let label = format!("{}{}", t.title, dirty_mark);
                                    let resp = ui
                                        .add(
                                            egui::Button::new(egui::RichText::new(label).size(12.0))
                                                .min_size(egui::vec2(0.0, 20.0))
                                                .fill(if active {
                                                    ui.visuals().selection.bg_fill.gamma_multiply(0.22)
                                                } else {
                                                    ui.visuals().widgets.inactive.bg_fill
                                                }),
                                        )
                                        .on_hover_text(format!(
                                            "{}{}",
                                            t.path
                                                .as_ref()
                                                .map(|p| p.display().to_string())
                                                .unwrap_or_default(),
                                            if dirty_mark.is_empty() {
                                                ""
                                            } else {
                                                "（有未保存的页面改动）"
                                            }
                                        ));
                                    // 中键关闭（浏览器习惯）
                                    if resp.clicked_by(egui::PointerButton::Middle) {
                                        close = Some(i);
                                    } else if resp.clicked() {
                                        switch = Some(i);
                                    }
                                    if active
                                        && icons::button(ui, "close", "关闭标签页 (Ctrl+W)", true, false, 18.0)
                                            .clicked()
                                    {
                                        close = Some(i);
                                    }
                                }
                            });
                        });
                    if icons::button(ui, "open", "打开 PDF（新标签）  Ctrl+O", true, false, 20.0)
                        .clicked()
                    {
                        open_new = true;
                    }
                });
            });
        if let Some(i) = close {
            self.close_tab(i);
        } else if let Some(i) = switch {
            self.switch_tab(i);
        } else if open_new {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .pick_file()
            {
                self.open_in_tab(&path, ctx);
            }
        }
    }

    pub(crate) fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let groups = self.toolbar_groups();
        let mut cmd: Option<Cmd> = None;
        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin::symmetric(6, 4)),
            )
            .show(ui, |ui| {
                // 先把每组排进能放下的行，再逐行画——这样窗口变窄时不会把按钮挤出屏幕
                let max_w = ui.available_width();
                for row in pack_groups(groups, max_w) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        for it in &row {
                            if let Some(c) = self.draw_item(ui, it) {
                                cmd = Some(c);
                            }
                        }
                    });
                }
            });
        if let Some(c) = cmd {
            self.run_cmd(c, ctx);
        }
    }

    /// 工具栏分组：同一组不会被拆到两行里，组之间可以换行。
    pub(crate) fn toolbar_groups(&self) -> Vec<Vec<TKind>> {
        let has_doc = self.doc.is_some();
        let has_sel = self.annot.selected.is_some();
        let has_user = self.annot.items.iter().any(|a| !a.from_pdf);
        let can_undo = self.annot.can_undo();
        let can_redo = self.annot.can_redo();

        let mut g: Vec<Vec<TKind>> = Vec::new();
        g.push(vec![
            TKind::Menu {
                icon: "file",
                tip: "文件：打开 / 另存为 / 导出图片 / 写回 PDF / 关闭标签",
                menu: MenuKind::File,
            },
            TKind::Menu {
                icon: "edit",
                tip: "编辑：撤销 / 重做 / 全选 / 复制 / 粘贴 / 删除",
                menu: MenuKind::Edit,
            },
            TKind::Menu {
                icon: "pages",
                tip: "页面：插入空白页 / 插入页面 / 删除页 / 旋转页",
                menu: MenuKind::Pages,
            },
            TKind::Menu {
                icon: "keyboard",
                tip: "设置：比例尺 / 单位 / 快捷键与全部功能 / 主题",
                menu: MenuKind::Settings,
            },
        ]);
        g.push(vec![TKind::btn("open", "打开 PDF（新标签）  (Ctrl+O)", Cmd::Open, true, None)]);
        g.push(vec![TKind::btn(
            "sidebar",
            "侧边栏：缩略图 / 大纲",
            Cmd::Sidebar,
            true,
            Some(self.show_sidebar),
        )]);
        g.push(vec![TKind::PageNav]);
        g.push(vec![
            TKind::btn("zoom_out", "缩小  (Ctrl+-)", Cmd::ZoomOut, has_doc, None),
            TKind::Zoom,
            TKind::btn("zoom_in", "放大  (Ctrl+=)", Cmd::ZoomIn, has_doc, None),
        ]);
        g.push(vec![
            TKind::btn("fit_width", "适应宽度  (Ctrl+1)", Cmd::FitWidth, has_doc, None),
            TKind::btn("fit_page", "适合页面  (Ctrl+2)", Cmd::FitPage, has_doc, None),
            TKind::btn(
                "rotate",
                "顺时针旋转视图 90°  (R)",
                Cmd::Rotate,
                has_doc,
                Some(self.rotation != 0),
            ),
        ]);
        g.push(vec![TKind::btn(
            "continuous",
            "连续模式：多页纵向滚动",
            Cmd::Continuous,
            true,
            Some(self.continuous_mode),
        )]);
        g.push(vec![TKind::Search]);

        // —— 第二段：标注工具 ——
        let mut modes = vec![
            TKind::btn(
                "mode_select",
                "标注模式：选择 / 画图  (G)",
                Cmd::Tool(Tool::Select),
                true,
                Some(self.annot.tool == Tool::Select),
            ),
            TKind::btn(
                "mode_hand",
                "手型模式：拖动页面  (H)",
                Cmd::Tool(Tool::Hand),
                true,
                Some(self.annot.tool == Tool::Hand),
            ),
            TKind::btn(
                "mode_text",
                "文字模式：拖选页面文字即复制  (F)",
                Cmd::Tool(Tool::TextSelect),
                true,
                Some(self.annot.tool == Tool::TextSelect),
            ),
        ];
        g.push(std::mem::take(&mut modes));

        let mut shapes = Vec::new();
        for (tool, icon, tip) in ORDINARY_TOOLS {
            shapes.push(TKind::btn(icon, tip, Cmd::Tool(*tool), true, Some(self.annot.tool == *tool)));
        }
        g.push(shapes);

        // PDF 文字标记：作用在"选字"模式拖选出来的范围上
        let has_text_sel = self.textsel.is_active();
        g.push(vec![
            TKind::btn(
                "highlight",
                "高亮选中的 PDF 文字（先切到选字模式拖选）",
                Cmd::MarkText(annotations::TextMarkKind::Highlight),
                has_text_sel,
                None,
            ),
            TKind::btn(
                "strikeout",
                "给选中的 PDF 文字加删除线",
                Cmd::MarkText(annotations::TextMarkKind::Strikeout),
                has_text_sel,
                None,
            ),
        ]);

        // 点选式测量：角度 / 半径 / 点坐标（都不碰 PDFium，纯几何）
        g.push(vec![
            TKind::btn(
                "angle",
                "角度测量：依次点顶点、两条边上的点",
                Cmd::Tool(Tool::MeasureAngle),
                true,
                Some(self.annot.tool == Tool::MeasureAngle),
            ),
            TKind::btn(
                "radius",
                "半径测量：在同一个圆/弧上点三个点",
                Cmd::Tool(Tool::MeasureRadius),
                true,
                Some(self.annot.tool == Tool::MeasureRadius),
            ),
            TKind::btn(
                "coord",
                "点坐标标注：点一下，标它相对页面左下角的坐标",
                Cmd::Tool(Tool::MeasureCoord),
                true,
                Some(self.annot.tool == Tool::MeasureCoord),
            ),
        ]);

        // 测长/测面已经并进折线、多边形的属性里；尺寸标注挪到右键菜单
        g.push(vec![TKind::btn(
            "calibrate",
            "校准比例：点图纸上两点的实际距离",
            Cmd::Tool(Tool::Calibrate),
            true,
            Some(self.annot.tool == Tool::Calibrate),
        )]);

        g.push(vec![
            TKind::btn("undo", "撤销  (Ctrl+Z)", Cmd::Undo, can_undo, None),
            TKind::btn("redo", "重做  (Ctrl+Y)", Cmd::Redo, can_redo, None),
            TKind::btn("save", "保存：页面改动写回 PDF + 标注侧车  (Ctrl+S)", Cmd::Save, self.doc_path.is_some(), None),
            TKind::btn(
                "export",
                "写回 PDF：另存为带标准注解的新文件",
                Cmd::Export,
                has_doc,
                None,
            ),
            TKind::btn("delete", "删除选中  (Delete)", Cmd::Delete, has_sel, None),
            TKind::btn("clear", "清空我的标注", Cmd::Clear, has_user, None),
        ]);

        g.push(vec![TKind::btn(
            "snap",
            "吸附：端点贴到页面像素 / 已有顶点  (按住 Alt 临时关闭)",
            Cmd::Snap,
            true,
            Some(self.snap_enabled),
        )]);

        g.push(vec![
            TKind::btn(
                "stamp",
                "图章与签名：文字章（已审/作废…）/ 图片章",
                Cmd::Stamps,
                true,
                Some(self.show_stamps),
            ),
            TKind::btn(
                "form",
                "表单填写（AcroForm）：点字段填值，保存写回 PDF",
                Cmd::Forms,
                has_doc,
                Some(self.show_forms),
            ),
        ]);
        g.push(vec![
            TKind::btn(
                "symbols",
                "建筑图库：门窗等符号，点一个再点图纸落位  (Ctrl+Shift+Y)",
                Cmd::Symbols,
                true,
                Some(self.show_symbols),
            ),
            TKind::btn("list", "标注列表", Cmd::List, true, Some(self.show_annot_list)),
            TKind::btn("csv", "导出测量结果 CSV", Cmd::Csv, has_doc, None),
            TKind::btn(
                if self.theme_dark { "theme_light" } else { "theme_dark" },
                if self.theme_dark { "切到浅色主题" } else { "切到深色主题" },
                Cmd::Theme,
                true,
                None,
            ),
            TKind::btn(
                "settings",
                "设置：比例、单位、小数、界面缩放",
                Cmd::Settings,
                true,
                Some(self.show_settings),
            ),
            TKind::btn("help", "帮助  (F1)", Cmd::Help, true, Some(self.show_help)),
        ]);
        g
    }

}
