//! 画布上的标注绘制（形状/文字/测量标签/尺寸线/填充）。
//!
//! 从 `main.rs` 搬出来的第二阶段：这些方法只读 `PdfApp` 的状态、只往 painter 上画，
//! 不改变交互状态，所以搬走以后行为不变（有既有测试兜底）。

use crate::annotations;
use crate::dash_param;
use crate::paint_arrow_head;
use crate::paint_dashed;
use crate::cloud_bump;
use crate::cloud_path;
use crate::ellipse_pts;
use crate::rect_pts;
use crate::rect_pts_closed;
use crate::dedup_pos;
use crate::PdfApp;
use eframe::egui;
use crate::dimstd;
use crate::fonts;
use crate::label_leader;
use crate::MM_TO_PT;
use kurisupdf::annotations::{
    pt_to_units, AnchorStyle, BlendMode, LineStyle,
    MeasureUnit, Pt, Shape, Style, SubSel, TextAlign, TextFont,
};
use kurisupdf::geometry;
use kurisupdf::layout;
use kurisupdf::annotations::Tool;
use crate::doc_state::RegionTex;
use crate::icons;
use crate::{pack_groups, Cmd, MenuKind, TKind, ORDINARY_TOOLS};
use crate::DragKind;
use crate::PAGE_GAP;
use crate::rot_in_page;

impl PdfApp {
    // ===== 标注绘制 =====

    pub(crate) fn draw_annotations(&self, painter: &egui::Painter, avail: egui::Rect, mouse_pdf: Option<(usize, Pt)>) {
        for a in &self.annot.items {
            if !a.visible {
                continue;
            }
            if a.from_pdf && !self.show_pdf_annots {
                continue;
            }
            let selected = self.annot.selected == Some(a.id);
            self.paint_shape(
                painter,
                avail,
                a.page,
                &a.shape,
                &a.style,
                self.seq_nums.get(&a.id).copied(),
                selected,
                None,
                a.rot,
                a.label_off,
            );
            if !a.from_pdf && !a.content.is_empty() && !matches!(a.shape, Shape::Text { .. }) {
                let (min, max) = a.shape.bounds();
                if let Some(sp) = self.pdf_to_screen(a.page, Pt::new(min.x, max.y), avail) {
                    painter.text(
                        sp,
                        egui::Align2::LEFT_BOTTOM,
                        &a.content,
                        egui::FontId::proportional(12.0),
                        self.stroke_color(&a.style),
                    );
                }
            }
        }

        // 正在绘制的草稿 + 橡皮筋预览（半透明虚线，明确区分于已完成标注）
        if let Some(draft) = &self.annot.draft {
            // 多点工具：从最后一点到鼠标位置的预览线
            if let Some((mpage, mpt)) = mouse_pdf {
                if mpage == draft.page {
                    match &draft.shape {
                        Shape::Polyline { points, .. } | Shape::Polygon { points, .. } => {
                            if let Some(last) = points.last() {
                                if let (Some(s0), Some(s1)) = (
                                    self.pdf_to_screen(draft.page, *last, avail),
                                    self.pdf_to_screen(draft.page, mpt, avail),
                                ) {
                                    paint_dashed(
                                        painter,
                                        vec![s0, s1],
                                        1.5,
                                        egui::Color32::from_rgba_unmultiplied(255, 140, 0, 220),
                                        (5.0, 4.0),
                                    );
                                }
                                // 多边形：闭合段预览（首点）
                                if matches!(draft.shape, Shape::Polygon { .. })
                                    && points.len() >= 2
                                {
                                    if let (Some(s0), Some(s1)) = (
                                        self.pdf_to_screen(draft.page, mpt, avail),
                                        self.pdf_to_screen(draft.page, points[0], avail),
                                    ) {
                                        paint_dashed(
                                            painter,
                                            vec![s0, s1],
                                            1.0,
                                            egui::Color32::from_rgba_unmultiplied(255, 140, 0, 120),
                                            (3.0, 4.0),
                                        );
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            // 草稿本体用半透明虚线风格绘制
            let mut preview = draft.style.clone();
            preview.opacity = 150;
            preview.line_style = LineStyle::Dashed;
            self.paint_shape(
                painter,
                avail,
                draft.page,
                &draft.shape,
                &preview,
                None,
                false,
                None,
                0.0,
                Pt::default(),
            );
        }

        // 选中标注的控制点、边中点手柄、弧线手柄
        if let Some(id) = self.annot.selected {
            if let Some(a) = self.annot.get(id) {
                let blue = egui::Color32::from_rgb(0, 150, 255);
                let orange = egui::Color32::from_rgb(255, 140, 0);

                // 顶点手柄（选中的顶点高亮）
                for (idx, cp) in a.shape.control_points().iter().enumerate() {
                    if let Some(sp) = self.pdf_to_screen(a.page, a.rot_pt(*cp), avail) {
                        let sel = matches!(self.annot.sub, SubSel::Vertex(i) if i == idx);
                        painter.circle_filled(sp, 4.5, egui::Color32::WHITE);
                        painter.circle_stroke(
                            sp,
                            4.5,
                            egui::Stroke::new(if sel { 2.5 } else { 1.5 }, if sel { orange } else { blue }),
                        );
                    }
                }

                // 边中点手柄（折线/多边形）
                // 直线边：小方块（单击=插入节点）；弧线边：橙色圆点（拖动=调曲率）
                for i in 0..a.shape.edge_count() {
                    if let Some(m) = a.shape.edge_midpoint(i) {
                        if let Some(sp) = self.pdf_to_screen(a.page, a.rot_pt(m), avail) {
                            let sel = matches!(self.annot.sub, SubSel::Edge(e) if e == i);
                            let curved = a.shape.edge_is_curved(i);
                            if curved {
                                painter.circle_filled(sp, if sel { 6.0 } else { 5.0 }, orange);
                                painter.circle_stroke(
                                    sp,
                                    if sel { 6.0 } else { 5.0 },
                                    egui::Stroke::new(1.5, egui::Color32::WHITE),
                                );
                            } else {
                                let sz = if sel { 4.0 } else { 3.0 };
                                let rect =
                                    egui::Rect::from_center_size(sp, egui::vec2(sz * 2.0, sz * 2.0));
                                painter.rect_filled(
                                    rect,
                                    1.0,
                                    if sel {
                                        orange
                                    } else {
                                        egui::Color32::from_white_alpha(210)
                                    },
                                );
                                painter.rect_stroke(
                                    rect,
                                    1.0,
                                    egui::Stroke::new(1.2, orange),
                                    egui::StrokeKind::Middle,
                                );
                            }
                        }
                    }
                }

                // 选中边：蓝色高亮该边
                if let SubSel::Edge(e) = self.annot.sub {
                    if let Some((p, q, bulge)) = a.shape.edge(e) {
                        let pts: Vec<egui::Pos2> = Shape::sample_arc(p, q, bulge)
                            .iter()
                            .map(|pt| a.rot_pt(*pt))
                            .filter_map(|pt| self.pdf_to_screen(a.page, pt, avail))
                            .collect();
                        if pts.len() >= 2 {
                            painter.add(egui::Shape::line(
                                pts,
                                egui::Stroke::new(2.5, egui::Color32::from_rgba_unmultiplied(0, 150, 255, 200)),
                            ));
                        }
                    }
                }

                // 线段/箭头的单弧线手柄
                if let Some(h) = a.shape.arc_handle() {
                    if let Some(sp) = self.pdf_to_screen(a.page, a.rot_pt(h), avail) {
                        painter.circle_filled(sp, 5.0, orange);
                    }
                }

                // 旋转手柄：包围盒上边中点正上方 26px 的圆，一根细线吊着
                let up = 26.0 / self.scale.max(1e-6);
                if let Some((_, hp)) = self.annot.rotation_handle(a.page, up) {
                    let (min, maxb) = a.shape.bounds();
                    let edge_mid = a.rot_pt(Pt::new((min.x + maxb.x) * 0.5, min.y));
                    if let (Some(sp), Some(ep)) = (
                        self.pdf_to_screen(a.page, hp, avail),
                        self.pdf_to_screen(a.page, edge_mid, avail),
                    ) {
                        painter.line_segment([ep, sp], egui::Stroke::new(1.2, blue));
                        painter.circle_filled(sp, 6.0, egui::Color32::WHITE);
                        painter.circle_stroke(sp, 6.0, egui::Stroke::new(1.8, blue));
                        // 圆弧箭头示意"可旋转"
                        let r = 3.4;
                        let mut pts = Vec::new();
                        for k in 0..=12 {
                            let t = -1.4 + 2.8 * (k as f32 / 12.0);
                            pts.push(egui::pos2(sp.x + r * t.cos(), sp.y + r * t.sin()));
                        }
                        painter.add(egui::Shape::line(pts, egui::Stroke::new(1.4, blue)));
                    }
                }
            }
        }
    }

    /// 吸管：从当前页面的位图上取一个点的颜色。
    pub(crate) fn pick_color_at(&self, page: usize, pos: egui::Pos2, avail: egui::Rect) -> Option<egui::Color32> {
        let rect = self.page_screen_rect(page, avail)?;
        let tex = self.page_textures.get(&page)?;
        let img = tex.color.as_ref()?;
        if rect.width() <= 1.0 || rect.height() <= 1.0 {
            return None;
        }
        let u = (pos.x - rect.min.x) / rect.width();
        let v = (pos.y - rect.min.y) / rect.height();
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return None;
        }
        let x = ((u * img.width() as f32) as usize).min(img.width().saturating_sub(1));
        let y = ((v * img.height() as f32) as usize).min(img.height().saturating_sub(1));
        img.pixels().get(y * img.width() + x).copied()
    }

    /// 测量文字（长度/面积）在屏幕上的中心点与字高，用于拖动和提示框。
    pub(crate) fn measure_label_box(&self, a: &annotations::Annotation, avail: egui::Rect) -> Option<(egui::Pos2, f32)> {
        let pts: Vec<Pt> = match &a.shape {
            Shape::MeasureArea { points, .. } => points.clone(),
            Shape::MeasureLen { points } => points.clone(),
            Shape::Polyline { points, .. } | Shape::Polygon { points, .. } => points.clone(),
            _ => return None,
        };
        if pts.is_empty() {
            return None;
        }
        let n = pts.len() as f32;
        let cx = pts.iter().map(|p| p.x).sum::<f32>() / n;
        let cy = pts.iter().map(|p| p.y).sum::<f32>() / n;
        let off = egui::vec2(a.label_off.x, a.label_off.y);
        let sp = self.pdf_to_screen(a.page, Pt::new(cx + off.x, cy + off.y), avail)?;
        Some((sp, (dimstd::TEXT_MM * MM_TO_PT * self.scale).clamp(7.0, 96.0)))
    }

    /// 应用不透明度/叠加模式后的描边色。
    pub(crate) fn stroke_color(&self, style: &Style) -> egui::Color32 {
        let (r, g, b) = match style.blend {
            BlendMode::Normal => (style.stroke[0], style.stroke[1], style.stroke[2]),
            BlendMode::Multiply => (
                (style.stroke[0] as f32 * 0.9) as u8,
                (style.stroke[1] as f32 * 0.9) as u8,
                (style.stroke[2] as f32 * 0.9) as u8,
            ),
            BlendMode::Screen => (
                style.stroke[0].saturating_add(40),
                style.stroke[1].saturating_add(40),
                style.stroke[2].saturating_add(40),
            ),
            BlendMode::Overlay => (
                (style.stroke[0] as f32 * 1.1).min(255.0) as u8,
                (style.stroke[1] as f32 * 1.1).min(255.0) as u8,
                (style.stroke[2] as f32 * 1.1).min(255.0) as u8,
            ),
        };
        egui::Color32::from_rgba_unmultiplied(r, g, b, style.opacity)
    }

    /// 标注文字用哪个字体族（见 `annotations::TextFont` / `fonts.rs`）。
    pub(crate) fn text_family(&self, style: &Style) -> egui::FontFamily {
        match style.text_font {
            TextFont::Sans => egui::FontFamily::Proportional,
            other => egui::FontFamily::Name(std::sync::Arc::from(
                other.family_key().unwrap_or(fonts::LIGHT_FAMILY),
            )),
        }
    }

    pub(crate) fn fill_color(&self, style: &Style) -> Option<egui::Color32> {
        style.fill.map(|f| {
            // 填充透明度要和整体不透明度相乘
            let a = ((style.fill_alpha as u16 * style.opacity as u16) / 255) as u8;
            egui::Color32::from_rgba_unmultiplied(f[0], f[1], f[2], a)
        })
    }

    pub(crate) fn paint_shape(
        &self,
        painter: &egui::Painter,
        avail: egui::Rect,
        page: usize,
        shape: &Shape,
        style: &Style,
        // 自动编号里这条是第几号（没参与编号就是 None）
        seq: Option<u32>,
        selected: bool,
        _zoom_hint: Option<f32>,
        rot: f32,
        label_off: Pt,
    ) {
        let color = self.stroke_color(style);
        // 线宽：screen_fixed 时固定为屏幕像素，否则随缩放
        let w = if style.screen_fixed {
            style.width
        } else {
            (style.width * self.scale).clamp(0.5, 24.0)
        };
        let stroke = egui::Stroke::new(w, color);
        let dash = dash_param(style.line_style, w);
        // 旋转：绕着自身包围盒中心转，再换算到屏幕
        // 旋转：直接把旋转烘焙进几何再画（矩形/椭圆变成多边形，
        // 这样 from_two_pos 那种"轴对齐"画法才不会把形状画歪）
        let (ob0, ob1) = shape.bounds();
        let spin_c = Pt::new((ob0.x + ob1.x) * 0.5, (ob0.y + ob1.y) * 0.5);
        let baked: Option<Shape> = if rot == 0.0 {
            None
        } else {
            shape.rotated(spin_c, rot)
        };
        let shape: &Shape = baked.as_ref().unwrap_or(shape);
        // 符号：没烘焙时按原角度转；烘焙过（rotated() 已经把放置框转好了）就不要再转一次
        let rot_rad = if baked.is_some() { 0.0 } else { rot };
        let conv = |p: Pt| self.pdf_to_screen(page, p, avail);

        let paint_path = |pts: Vec<egui::Pos2>, closed: bool| {
            if pts.len() < 2 {
                return;
            }
            if let Some((on, off)) = dash {
                let mut v = pts.clone();
                if closed {
                    v.push(pts[0]);
                }
                paint_dashed(painter, v, w, color, (on, off));
            } else if closed {
                painter.add(egui::Shape::closed_line(pts, stroke));
            } else {
                painter.add(egui::Shape::line(pts, stroke));
            }
        };

        match shape {
            Shape::Rect { a, b } => {
                if let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) {
                    let rect = egui::Rect::from_two_pos(sa, sb);
                    let corners = rect_pts_closed(rect);
                    if style.line_style == LineStyle::Cloud {
                        // 云线 = 沿矩形轮廓生成一圈半圆浪
                        let pts = cloud_path(&corners, cloud_bump(self.scale, style));
                        if style.fill.is_some() {
                            self.paint_fill(painter, page, avail, &corners, style);
                        }
                        paint_path(pts, true);
                    } else {
                        self.paint_fill(painter, page, avail, &rect_pts(rect), style);
                        paint_path(rect_pts(rect), true);
                    }
                }
            }
            Shape::Ellipse { a, b } => {
                if let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) {
                    let rect = egui::Rect::from_two_pos(sa, sb);
                    self.paint_fill(painter, page, avail, &ellipse_pts(rect, 64), style);
                    paint_path(ellipse_pts(rect, 64), true);
                }
            }
            // 建筑图库符号：几何来自符号库（归一化路径），放置框是 a→b，再按 rot 旋转
            Shape::Symbol { id, a, b } => {
                if let Some(def) = self.symbols.get(id) {
                    let rot = rot_rad;
                    for (pts, closed, filled) in def.place(*a, *b, rot) {
                        let screen: Vec<egui::Pos2> =
                            pts.iter().filter_map(|p| conv(*p)).collect();
                        if screen.len() < 2 {
                            continue;
                        }
                        if filled {
                            self.paint_fill(painter, page, avail, &screen, style);
                        }
                        if closed {
                            painter.add(egui::Shape::closed_line(
                                screen,
                                egui::Stroke::new(stroke.width, stroke.color),
                            ));
                        } else {
                            paint_path(screen, false);
                        }
                    }
                    // 符号自带的文字（标高数值、索引号等）
                    for (pos, text, size) in def.place_texts(*a, *b, rot) {
                        if let Some(sp) = conv(pos) {
                            painter.text(
                                sp,
                                egui::Align2::CENTER_CENTER,
                                text,
                                egui::FontId::proportional(size * self.scale),
                                color,
                            );
                        }
                    }
                }
            }
            Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge } => {
                let arc = Shape::sample_arc(*a, *b, *bulge);
                let pts: Vec<egui::Pos2> = arc.iter().filter_map(|p| conv(*p)).collect();
                paint_path(pts.clone(), false);
                if matches!(shape, Shape::Arrow { .. }) {
                    if let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) {
                        paint_arrow_head(painter, sa, sb, stroke);
                    }
                }
            }
            Shape::Polyline { .. } => {
                // 逐边采样，支持每条边独立弧线
                let mut screen: Vec<egui::Pos2> = Vec::new();
                for i in 0..shape.edge_count() {
                    if let Some((a, b, bulge)) = shape.edge(i) {
                        for p in Shape::sample_arc(a, b, bulge) {
                            if let Some(sp) = conv(p) {
                                screen.push(sp);
                            }
                        }
                    }
                }
                paint_path(dedup_pos(screen), false);
                // 显示长度（替代原来的"测长"工具）
                if style.show_measure {
                    if let Shape::Polyline { points, bulges } = shape {
                        if points.len() >= 2 {
                            self.paint_measure_len(
                                painter, page, avail, points, bulges, style, label_off,
                            );
                        }
                    }
                }
            }
            Shape::Polygon { .. } => {
                // 填充：用密集轮廓点（含弧线边）做耳切三角化，支持凹多边形
                {
                    let outline: Vec<egui::Pos2> = shape
                        .outline_points()
                        .iter()
                        .filter_map(|p| conv(*p))
                        .collect();
                    self.paint_fill(painter, page, avail, &outline, style);
                }
                // 描边：逐边采样弧线
                let mut screen: Vec<egui::Pos2> = Vec::new();
                for i in 0..shape.edge_count() {
                    if let Some((a, b, bulge)) = shape.edge(i) {
                        for p in Shape::sample_arc(a, b, bulge) {
                            if let Some(sp) = conv(p) {
                                screen.push(sp);
                            }
                        }
                    }
                }
                if style.line_style == LineStyle::Cloud {
                    let bump = cloud_bump(self.scale, style);
                    paint_path(cloud_path(&dedup_pos(screen.clone()), bump), true);
                } else {
                    paint_path(dedup_pos(screen), true);
                }
                // 显示面积（替代原来的"测面"工具）
                if style.show_measure {
                    if let Shape::Polygon { points, bulges } = shape {
                        if points.len() >= 3 {
                            self.paint_measure_area(
                                painter, page, avail, points, bulges, style, label_off,
                            );
                        }
                    }
                }
            }
            Shape::Label { pos, anchor, text } => {
                if let (Some(sp), Some(sa)) = (conv(*pos), conv(*anchor)) {
                    let shown = match seq {
                        Some(n) => format!("{}{}", self.annot.seq.format.render(n), text),
                        None => text.clone(),
                    };
                    let galley = self.layout_text(painter, &shown, style, color);
                    let pad = egui::vec2(6.0, 3.0);
                    let box_rect = egui::Rect::from_min_size(sp, galley.size() + pad * 2.0);
                    // 引线：从文字框边先横/竖走一小段"肩"，再斜着指向落点——
                    // 和制图习惯一致，也从根上避免引线斜斜地插进字里
                    let shoulder = (self.font_px(style) * 1.2).clamp(10.0, 30.0);
                    let leader = label_leader(box_rect, sa, shoulder);
                    let elbow = leader[leader.len() - 2];
                    // 引线画在文字框下面
                    paint_path(leader, false);
                    match style.label_anchor {
                        AnchorStyle::None => {}
                        AnchorStyle::Dot => {
                            painter.circle_filled(sa, (w * 1.6).max(2.5), color);
                        }
                        AnchorStyle::Square => {
                            let r = (w * 1.6).max(2.5);
                            painter.rect_filled(
                                egui::Rect::from_center_size(sa, egui::vec2(r * 2.0, r * 2.0)),
                                0.0,
                                color,
                            );
                        }
                        AnchorStyle::Arrow => paint_arrow_head(painter, elbow, sa, stroke),
                    }
                    // 标签框：有填充色就用它，没有就是半透白（保证字能看清）
                    let box_fill = self
                        .fill_color(style)
                        .unwrap_or(egui::Color32::from_white_alpha(235));
                    painter.rect_filled(box_rect, 3.0, box_fill);
                    // 边框：打开「边框」时按线宽画，否则保持 1px 的细框
                    let bw = if style.text_frame {
                        if style.screen_fixed {
                            style.width
                        } else {
                            (style.width * self.scale).clamp(0.5, 24.0)
                        }
                    } else {
                        1.0
                    };
                    painter.rect_stroke(
                        box_rect,
                        3.0,
                        egui::Stroke::new(bw, color),
                        egui::StrokeKind::Middle,
                    );
                    painter.galley(box_rect.min + pad, galley.clone(), color);
                    if style.text_bold {
                        painter.galley(
                            box_rect.min + pad + egui::vec2(0.7, 0.0),
                            galley.clone(),
                            color,
                        );
                    }
                    if style.text_underline {
                        Self::paint_underline(painter, &galley, box_rect.min + pad, color, 1.2);
                    }
                }
            }
            Shape::Image { asset, a, b } => {
                // 放置框四个角（旋转已经烘焙进 shape，见 paint_shape 开头）
                if let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) {
                    let rect = egui::Rect::from_two_pos(sa, sb);
                    if style.fill.is_some() {
                        // 图片底下的填充色当作"衬底"，和别的形状一致
                        self.paint_fill(painter, page, avail, &rect_pts(rect), style);
                    }
                    if let Some(tex) = self.image_texture(asset, style.blend) {
                        let mut mesh = egui::Mesh::with_texture(tex.id());
                        let uv = |u: f32, v: f32| (u, v);
                        for (p, uv) in [
                            (rect.left_top(), uv(0.0, 0.0)),
                            (rect.right_top(), uv(1.0, 0.0)),
                            (rect.right_bottom(), uv(1.0, 1.0)),
                            (rect.left_bottom(), uv(0.0, 1.0)),
                        ] {
                            mesh.vertices.push(egui::epaint::Vertex {
                                pos: p,
                                uv: egui::pos2(uv.0, uv.1),
                                color: egui::Color32::WHITE,
                            });
                        }
                        mesh.indices = vec![0, 1, 2, 0, 2, 3];
                        painter.add(egui::Shape::mesh(mesh));
                    } else {
                        // 图片还没读出来（或文件丢了）：画个框，别让用户以为标注消失了
                        paint_path(rect_pts(rect), true);
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "图片丢失",
                            egui::FontId::proportional(12.0),
                            color,
                        );
                    }
                }
            }
            Shape::Freehand { points } => {
                let pts: Vec<egui::Pos2> = points.iter().filter_map(|p| conv(*p)).collect();
                paint_path(pts, false);
            }
            Shape::Text { pos, text } => {
                if let Some(sp) = conv(*pos) {
                    let shown = match seq {
                        Some(n) => format!("{}{}", self.annot.seq.format.render(n), text),
                        None => text.clone(),
                    };
                    self.paint_text(painter, sp, &shown, style, color);
                }
            }
            Shape::MeasureLen { points } => {
                self.paint_measure_len(painter, page, avail, points, &[], style, label_off);
            }
            Shape::MeasureArea { points, bulges } => {
                self.paint_measure_area(painter, page, avail, points, bulges, style, label_off);
            }
            Shape::Dimension { a, b, gap } => {
                self.paint_dimension(painter, page, avail, *a, *b, *gap, style, w, color);
            }
            Shape::Angle { a, b, c } => {
                self.paint_angle(painter, page, avail, *a, *b, *c, style, w, color);
            }
            Shape::Radius { center, on } => {
                self.paint_radius(painter, page, avail, *center, *on, style, w, color);
            }
            Shape::Coord { p } => {
                self.paint_coord(painter, page, avail, *p, style, color);
            }
            Shape::Stamp { a, b, text } => {
                self.paint_stamp(painter, page, avail, *a, *b, text, style, rot_rad, color, w);
            }
            Shape::TextMark { kind, rects } => {
                for (a, b) in rects {
                    let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) else {
                        continue;
                    };
                    let r = egui::Rect::from_two_pos(sa, sb);
                    match kind {
                        annotations::TextMarkKind::Highlight => {
                            // 半透明荧光笔：能透出底下的字
                            let c = egui::Color32::from_rgba_unmultiplied(
                                color.r(),
                                color.g(),
                                color.b(),
                                (style.opacity as u32 * 110 / 255) as u8,
                            );
                            painter.rect_filled(r, 0.0, c);
                        }
                        annotations::TextMarkKind::Strikeout => {
                            let y = r.center().y;
                            painter.line_segment(
                                [egui::pos2(r.min.x, y), egui::pos2(r.max.x, y)],
                                egui::Stroke::new((w * 1.4).max(1.0), color),
                            );
                        }
                    }
                }
            }
        }

        if selected {
            // 选中框用"原形状的包围盒 + 旋转"来画（不能用烘焙后形状的包围盒，
            // 那是旋转后的轴对齐外框，会再转一次）
            let corners = [
                Pt::new(ob0.x, ob0.y),
                Pt::new(ob1.x, ob0.y),
                Pt::new(ob1.x, ob1.y),
                Pt::new(ob0.x, ob1.y),
            ];
            let pts: Vec<egui::Pos2> = corners
                .iter()
                .map(|p| annotations::rotate_pt(*p, spin_c, rot))
                .filter_map(|p| self.pdf_to_screen(page, p, avail))
                .collect();
            if pts.len() == 4 {
                painter.add(egui::Shape::closed_line(
                    pts,
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(0, 150, 255)),
                ));
            }
        }
    }

    /// 生成文字布局（支持倾斜；加粗用重复绘制模拟）。
    /// 叠放候选列表开着的时候，在画布上给每个候选标号（① ② …）：
    /// 列表里两行都写着「矩形」，不标号根本分不清谁是谁。
    /// 指针停在某一行上，对应的那个就亮起来。
    fn paint_pick_marks(&self, painter: &egui::Painter, avail: egui::Rect) {
        let Some(pick) = &self.pick_list else { return };
        let accent = egui::Color32::from_rgb(240, 160, 40);
        for (i, id) in pick.ids.iter().enumerate().take(9) {
            let Some(a) = self.annot.get(*id) else { continue };
            // 文字/标签的 bounds 只覆盖一个点，用估算文字框补全（和属性条一致）
            let (mut min, mut max) = a.shape.bounds();
            if let Some((p0, p1)) = a.shape.text_box(a.style.font_size) {
                min = Pt::new(min.x.min(p0.x).min(p1.x), min.y.min(p0.y).min(p1.y));
                max = Pt::new(max.x.max(p0.x).max(p1.x), max.y.max(p0.y).max(p1.y));
            }
            let corners = [
                Pt::new(min.x, min.y),
                Pt::new(max.x, min.y),
                Pt::new(max.x, max.y),
                Pt::new(min.x, max.y),
            ];
            let pts: Vec<egui::Pos2> = corners
                .iter()
                .map(|p| a.rot_pt(*p))
                .filter_map(|p| self.pdf_to_screen(a.page, p, avail))
                .collect();
            if pts.len() != 4 {
                continue;
            }
            let on = self.pick_hover == Some(*id);
            let (w, c) = if on {
                (2.6, accent)
            } else {
                (1.2, egui::Color32::from_rgba_unmultiplied(240, 160, 40, 170))
            };
            let mut ring = pts.clone();
            ring.push(pts[0]);
            paint_dashed(painter, ring, w, c, (5.0, 3.0));
            // 序号徽标挂在**屏幕**左上角（PDF 的 y 向上，直接取 pts[0] 会跑到左下角）
            let badge = egui::pos2(
                pts.iter().fold(f32::INFINITY, |m, p| m.min(p.x)),
                pts.iter().fold(f32::INFINITY, |m, p| m.min(p.y)),
            ) + egui::vec2(-2.0, -2.0);
            painter.circle_filled(
                badge,
                9.0,
                if on { accent } else { egui::Color32::from_gray(252) },
            );
            painter.circle_stroke(badge, 9.0, egui::Stroke::new(1.2, accent));
            painter.text(
                badge,
                egui::Align2::CENTER_CENTER,
                format!("{}", i + 1),
                egui::FontId::proportional(11.0),
                if on { egui::Color32::BLACK } else { accent },
            );
        }
    }

    pub(crate) fn layout_text(
        &self,
        painter: &egui::Painter,
        text: &str,
        style: &Style,
        color: egui::Color32,
    ) -> std::sync::Arc<egui::Galley> {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        let px = self.font_px(style);
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::new(px, self.text_family(style)),
                color,
                italics: style.text_italic,
                // 行距：多行标签才有意义；单行时不影响
                line_height: Some(px * style.line_spacing.clamp(0.8, 3.0)),
                ..Default::default()
            },
        );
        painter.layout_job(job)
    }

    /// 给一段已经排好版的文字画下划线（每一行一条）。
    ///
    /// 用 `rect_without_leading_space()`：那是"逻辑行"的矩形，去掉了段前空格，
    /// 下划线才会贴着字走，不会被行距撑出去。
    pub(crate) fn paint_underline(
        painter: &egui::Painter,
        galley: &std::sync::Arc<egui::Galley>,
        origin: egui::Pos2,
        color: egui::Color32,
        width: f32,
    ) {
        for row in &galley.rows {
            let r = row.rect_without_leading_space();
            if r.width() <= 0.5 || row.glyphs.is_empty() {
                continue;
            }
            let y = origin.y + r.bottom() - 1.5;
            painter.line_segment(
                [
                    egui::pos2(origin.x + r.left(), y),
                    egui::pos2(origin.x + r.right(), y),
                ],
                egui::Stroke::new(width.max(1.0), color),
            );
        }
    }

    /// 画普通文字（按对齐方式定位，可加粗）。
    pub(crate) fn paint_text(
        &self,
        painter: &egui::Painter,
        pos: egui::Pos2,
        text: &str,
        style: &Style,
        color: egui::Color32,
    ) {
        let galley = self.layout_text(painter, text, style, color);
        let w = galley.size().x;
        let dx = match style.text_align {
            TextAlign::Left => 0.0,
            TextAlign::Center => -w * 0.5,
            TextAlign::Right => -w,
        };
        let p = pos + egui::vec2(dx, 0.0);
        // 文字框：填充用 fill（PDF 的 FreeText 用 /C 当底色，浅黄便签），
        // 边框用 stroke + width——和矩形/多边形是同一套属性。
        let pad = egui::vec2(4.0, 2.0);
        let frame = egui::Rect::from_min_size(p, galley.size()).expand2(pad);
        if let Some(fc) = self.fill_color(style) {
            painter.rect_filled(frame, 2.0, fc);
        }
        if style.text_frame {
            let w = if style.screen_fixed {
                style.width
            } else {
                (style.width * self.scale).clamp(0.5, 24.0)
            };
            painter.rect_stroke(frame, 2.0, egui::Stroke::new(w, color), egui::StrokeKind::Middle);
        }
        painter.galley(p, galley.clone(), color);
        if style.text_bold {
            painter.galley(p + egui::vec2(0.7, 0.0), galley.clone(), color);
        }
        if style.text_underline {
            Self::paint_underline(painter, &galley, p, color, 1.2);
        }
    }

    /// 填充（支持正常覆盖 / 正片叠底）。
    pub(crate) fn paint_fill(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        poly: &[egui::Pos2],
        style: &Style,
    ) {
        let Some(fc) = self.fill_color(style) else { return };

        // 正片叠底：把填充网格的 UV 贴到页面位图上，epaint 会做「纹理 × 顶点色」，
        // 也就是页面像素 × 填充色，真正逐像素相乘。
        if style.fill_blend == BlendMode::Multiply {
            if let (Some(page_rect), Some(tex)) =
                (self.page_screen_rect(page, avail), self.page_textures.get(&page))
            {
                if tex.width_px == self.page_width_px(page) {
                    if let Some(id) = tex.single_tex_id() {
                    let size = page_rect.size().max(egui::vec2(1.0, 1.0));
                    if let Some(mesh) =
                        geometry::fill_mesh_uv(poly, fc, style.fill_even_odd, id, |p| {
                            egui::pos2(
                                (p.x - page_rect.left()) / size.x,
                                (p.y - page_rect.top()) / size.y,
                            )
                        })
                    {
                        painter.add(egui::Shape::mesh(mesh));
                        return;
                    }
                    }
                }
            }
        }

        if let Some(mesh) = geometry::fill_mesh(poly, fc, style.fill_even_odd) {
            painter.add(egui::Shape::mesh(mesh));
        }
    }

    /// 长度数字（不带前缀）：毫米取整不带单位，或米一位小数带 `m`。
    ///
    /// 建筑制图里尺寸数字就是数字本身，`L=` 这种前缀是软件的味道。
    pub(crate) fn length_number(&self, len_pt: f32, style: &Style) -> String {
        let mm = len_pt * self.annot.scale.mm_per_pt;
        if style.len_meters {
            format!("{:.1}m", mm / 1000.0)
        } else {
            format!("{}", mm.round() as i64)
        }
    }

    /// 一条**符合建筑制图标准**的尺寸标注（GB/T 50001-2017）：
    ///
    /// - 尺寸界线：自被注点向外 2mm 起，越过尺寸线 2mm（细线）
    /// - 尺寸线：与被注线段平行，偏移 3mm（粗线）
    /// - 起止符号：45° 中粗斜线（建筑制图不用箭头）
    /// - 尺寸数字：字高 3.5mm；横向字头朝上、竖向字头朝左、斜向沿尺寸线放
    ///   （放不下时移到尺寸线外并加引出线）
    ///
    /// `nrm` 指向尺寸线所在的一侧。
    #[allow(clippy::too_many_arguments)]
    fn paint_standard_dim(
        &self,
        painter: &egui::Painter,
        sa: egui::Pos2,
        sb: egui::Pos2,
        nrm: egui::Vec2,
        value: &str,
        color: egui::Color32,
        stroke: egui::Stroke,
        thin: egui::Stroke,
        font: egui::FontId,
    ) {
        let mm = |v: f32| v * MM_TO_PT * self.scale;
        let dir = (sb - sa) / (sb - sa).length().max(1e-6);
        let gap = mm(dimstd::DIM_LINE_GAP_MM);
        let da = sa + nrm * gap;
        let db = sb + nrm * gap;

        // 尺寸界线：两端各从被注点往外 2mm 起，越过尺寸线 2mm
        let g0 = mm(dimstd::WITNESS_GAP_MM);
        let over = mm(dimstd::WITNESS_OVER_MM);
        painter.line_segment([sa - dir * g0, da + nrm * over], thin);
        painter.line_segment([sb + dir * g0, db + nrm * over], thin);

        // 尺寸线
        painter.line_segment([da, db], stroke);

        // 45° 起止斜线（建筑制图的中粗斜线，不用箭头）
        let half = mm(dimstd::TICK_MM) * 0.5;
        let tdir = (dir + nrm).normalized();
        for p in [da, db] {
            painter.line_segment([p - tdir * half, p + tdir * half], stroke);
        }

        // 尺寸数字
        let galley = painter.layout_no_wrap(value.to_owned(), font, color);
        let vertical = dir.y.abs() > dir.x.abs();
        // 竖向字头朝左（-90°）；斜向沿尺寸线，且不能倒着
        let ang = if vertical {
            -std::f32::consts::FRAC_PI_2
        } else {
            let mut a = dir.y.atan2(dir.x);
            if a > std::f32::consts::FRAC_PI_2 || a < -std::f32::consts::FRAC_PI_2 {
                a += std::f32::consts::PI;
            }
            a
        };
        let rot = egui::emath::Rot2::from_angle(ang);
        let half_size = galley.size() * 0.5;
        let lift = nrm * (mm(dimstd::TEXT_GAP_MM) + galley.size().y * 0.5);
        let fits = (db - da).length() >= galley.size().x + mm(2.0);
        let (target, leader) = if fits {
            (da.lerp(db, 0.5) + lift, None)
        } else {
            // 尺寸线太短放不下：数字移到尺寸线外，用引出线指回来
            let outside = da - dir * (half_size.x + mm(1.5)) + lift;
            (outside, Some((da, outside)))
        };
        if let Some((from, to)) = leader {
            painter.line_segment([from, to], thin);
        }
        let pos = target - rot * half_size;
        painter.add(egui::epaint::TextShape {
            pos,
            galley,
            underline: egui::Stroke::NONE,
            fallback_color: color,
            override_text_color: Some(color),
            opacity_factor: 1.0,
            angle: ang,
        });
    }

    /// 折线/测长的长度标注：**按建筑制图标准**画成分段尺寸标注。
    ///
    /// 每一段一条尺寸线（界线 + 45° 起止斜线 + 数字），数字就是数字本身。
    /// **总长不画在图上**，选中后在属性面板里查。
    /// 折线/测长的长度标注：**按建筑制图标准**画成分段尺寸标注。
    ///
    /// 每一段一条尺寸线（界线 + 45° 起止斜线 + 数字），数字就是数字本身。
    /// **总长不画在图上**，选中后在属性面板里查。
    pub(crate) fn paint_measure_len(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        points: &[Pt],
        bulges: &[f32],
        style: &Style,
        _label_off: Pt,
    ) {
        let conv = |p: Pt| self.pdf_to_screen(page, p, avail);
        let pts: Vec<egui::Pos2> = points.iter().filter_map(|p| conv(*p)).collect();
        if pts.len() < 2 {
            return;
        }
        let color = self.stroke_color(style);
        let w = if style.screen_fixed {
            style.width
        } else {
            (style.width * self.scale).clamp(0.5, 24.0)
        };
        let stroke = egui::Stroke::new(w, color);
        let thin = egui::Stroke::new((w * 0.6).max(0.6), color);
        // 尺寸数字的字高按图幅毫米算（3.5mm），和「尺寸标注」工具一致
        let px = (dimstd::TEXT_MM * MM_TO_PT * self.scale).clamp(7.0, 96.0);
        let font = egui::FontId::new(px, self.text_family(style));

        for i in 0..points.len().saturating_sub(1) {
            let a = points[i];
            let b = points[i + 1];
            // 弧段按弧长算（改了曲率数值要跟着变），但尺寸线仍按弦（直段）画
            let arc = Shape::sample_arc(a, b, bulges.get(i).copied().unwrap_or(0.0));
            let len_pt: f32 = arc.windows(2).map(|w| w[0].dist(&w[1])).sum();
            let (Some(sa), Some(sb)) = (conv(a), conv(b)) else {
                continue;
            };
            // 尺寸线放在"上方"（屏幕坐标：向右的线段 → 尺寸线在上）
            let dir = (sb - sa) / (sb - sa).length().max(1e-6);
            let nrm = egui::vec2(dir.y, -dir.x);
            let value = self.length_number(len_pt, style);
            self.paint_standard_dim(
                painter,
                sa,
                sb,
                nrm,
                &value,
                color,
                stroke,
                thin,
                font.clone(),
            );
        }
    }

    pub(crate) fn paint_measure_area(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        points: &[Pt],
        bulges: &[f32],
        style: &Style,
        label_off: Pt,
    ) {
        let conv = |p: Pt| self.pdf_to_screen(page, p, avail);
        let mut pts: Vec<egui::Pos2> = Vec::new();
        let n = points.len();
        for i in 0..n {
            let a = &points[i];
            let b = &points[(i + 1) % n];
            let seg = Shape::sample_arc(*a, *b, bulges.get(i).copied().unwrap_or(0.0));
            for (k, p) in seg.iter().enumerate() {
                if i > 0 && k == 0 {
                    continue;
                }
                if let Some(sp) = conv(*p) {
                    if pts.last().map(|q| q.distance(sp) > 1e-3).unwrap_or(true) {
                        pts.push(sp);
                    }
                }
            }
        }
        if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
            if first.distance(*last) < 1e-3 {
                pts.pop();
            }
        }
        if pts.len() < 3 {
            return;
        }
        let color = self.stroke_color(style);
        let stroke = egui::Stroke::new(
            (style.width * self.scale).clamp(0.5, 24.0),
            color,
        );
        // 浅填充 + 描边
        let fill_color = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 40);
        if let Some(mesh) = geometry::fill_mesh(&pts, fill_color, false) {
            painter.add(egui::Shape::mesh(mesh));
        }
        // 面积值画在质心
        let mut csum = egui::Vec2::ZERO;
        for p in &pts {
            csum += p.to_vec2();
        }
        let centroid = csum / pts.len() as f32;
        let area_pt2 = self.measure_area_screen(&pts);
        // 面积文字：3.5mm 字高（A3 图幅）、Arial Black、单位 sqm
        let t = annotations::area_text(
            area_pt2,
            self.annot.scale.mm_per_pt,
            style.decimals,
        );
        let text_color = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 255);
        let px = (dimstd::TEXT_MM * MM_TO_PT * self.scale).clamp(7.0, 96.0);
        let centroid = egui::pos2(centroid.x, centroid.y)
            + egui::vec2(label_off.x * self.scale, label_off.y * self.scale);
        painter.text(
            centroid,
            egui::Align2::CENTER_CENTER,
            t,
            egui::FontId::new(
                px,
                if style.text_font != TextFont::Sans {
                    self.text_family(style)
                } else {
                    // 面积标注按制图标准用粗黑体（Arial Bold，见 fonts.rs）
                    egui::FontFamily::Name(std::sync::Arc::from(fonts::HEAVY_FAMILY))
                },
            ),
            text_color,
        );
        painter.add(egui::Shape::closed_line(pts, stroke));
    }

    /// 屏幕像素面积的 PDF pt²（面积换算与缩放成反比）。
    pub(crate) fn measure_area_screen(&self, pts: &[egui::Pos2]) -> f32 {
        let mut a = 0.0f32;
        for i in 0..pts.len() {
            let p = pts[i];
            let q = pts[(i + 1) % pts.len()];
            a += p.x * q.y - q.x * p.y;
        }
        a.abs() * 0.5 / (self.scale * self.scale).max(1e-6)
    }

    /// 尺寸标注（按建筑制图标准）：
    /// - 尺寸界线：与被注位置垂直，离图形 2mm 起笔，越过尺寸线 2mm 收笔
    /// - 尺寸线：平行于被注长度，端部用 45° 中粗斜线（不用箭头）
    /// - 数字：在尺寸线上方居中；水平尺寸字头朝上，垂直尺寸字头朝左（旋转 90°）
    /// - 字高 3.5mm（A3 图幅），数值默认按 mm 写、不带单位
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_dimension(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        a: Pt,
        b: Pt,
        gap: f32,
        style: &Style,
        w: f32,
        color: egui::Color32,
    ) {
        let (Some(sa), Some(sb)) = (
            self.pdf_to_screen(page, a, avail),
            self.pdf_to_screen(page, b, avail),
        ) else {
            return;
        };
        // 图幅上的 mm → 屏幕 px（跟着缩放走，不跟测量比例尺走）
        let mm = |v: f32| v * MM_TO_PT * self.scale;

        let stroke = egui::Stroke::new(w, color);
        let thin = egui::Stroke::new((w * 0.6).max(0.6), color);
        let dir = (sb - sa) / (sb - sa).length().max(1e-6);
        let nrm0 = egui::vec2(-dir.y, dir.x);
        let sgn = if gap < 0.0 { -1.0 } else { 1.0 };
        // 指向尺寸线所在的那一侧
        let nrm = nrm0 * sgn;
        let off = gap * self.scale;
        let da = sa + nrm0 * off;
        let db = sb + nrm0 * off;

        // 尺寸界线
        let g0 = mm(dimstd::WITNESS_GAP_MM);
        let over = mm(dimstd::WITNESS_OVER_MM);
        for (base, end) in [(sa, da), (sb, db)] {
            painter.line_segment([base + nrm * g0, end + nrm * over], thin);
        }

        // 尺寸线
        painter.line_segment([da, db], stroke);

        // 45° 起止斜线（建筑制图的中粗斜线，不用箭头）
        let half = mm(dimstd::TICK_MM) * 0.5;
        let tdir = (dir + nrm).normalized();
        for p in [da, db] {
            painter.line_segment([p - tdir * half, p + tdir * half], stroke);
        }

        // 尺寸数字
        let t = self.dimension_text(a.dist(&b), style);
        let px = (dimstd::TEXT_MM * MM_TO_PT * self.scale).clamp(7.0, 96.0);
        let galley = painter.layout_no_wrap(t, egui::FontId::new(px, self.text_family(style)), color);
        let vertical = dir.y.abs() > dir.x.abs();
        let ang = if vertical {
            -std::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
        let target = da.lerp(db, 0.5) + nrm * (mm(dimstd::TEXT_GAP_MM) + galley.size().y * 0.5);
        let rot = egui::emath::Rot2::from_angle(ang);
        let pos = target - rot * (galley.size() * 0.5);
        painter.add(egui::epaint::TextShape {
            pos,
            galley,
            underline: egui::Stroke::NONE,
            fallback_color: color,
            override_text_color: Some(color),
            opacity_factor: 1.0,
            angle: ang,
        });
    }

    /// 尺寸数字：默认按 mm 写、不带单位、整数（建筑制图习惯）；
    /// 用户把单位改成其它时才附单位，避免歧义。
    pub(crate) fn dimension_text(&self, len_pt: f32, style: &Style) -> String {
        let unit = self.annot.measure_unit;
        let mm_per_pt = self.annot.scale.mm_per_pt;
        let v = pt_to_units(mm_per_pt, unit, len_pt);
        let d = style.decimals;
        let mut t = format!("{v:.d$}", d = d as usize);
        // 去掉多余的 .0（1500.0 → 1500），符合"尺寸数字取整数"的习惯
        if t.contains('.') {
            while t.ends_with('0') {
                t.pop();
            }
            if t.ends_with('.') {
                t.pop();
            }
        }
        if unit == MeasureUnit::Mm {
            t
        } else {
            format!("{t} {}", unit.label())
        }
    }

    /// 在屏幕上画尺寸（草稿预览用，gap 固定 20 屏幕像素）。
    pub(crate) fn paint_dimension_draft(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        a: Pt,
        b: Pt,
        style: &Style,
        w: f32,
        color: egui::Color32,
    ) {
        self.paint_dimension(painter, page, avail, a, b, 20.0 / self.scale.max(1e-6), style, w, color);
    }

    /// 三点角度：两条边 + 一段圆弧 + 角度文字。
    pub(crate) fn paint_angle(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        a: Pt,
        b: Pt,
        c: Pt,
        style: &Style,
        w: f32,
        color: egui::Color32,
    ) {
        let (Some(sa), Some(sb), Some(sc)) = (
            self.pdf_to_screen(page, a, avail),
            self.pdf_to_screen(page, b, avail),
            self.pdf_to_screen(page, c, avail),
        ) else {
            return;
        };
        let u = sa - sb;
        let v = sc - sb;
        let (lu, lv) = (u.length(), v.length());
        if lu < 1e-3 || lv < 1e-3 {
            return;
        }
        let stroke = egui::Stroke::new(w, color);
        let thin = egui::Stroke::new((w * 0.6).max(0.6), color);
        painter.line_segment([sb, sa], thin);
        painter.line_segment([sb, sc], thin);
        // 圆弧半径跟着边长走，但别小到看不清
        let r = (0.32 * lu.min(lv)).clamp(10.0, 160.0);
        let ang1 = u.y.atan2(u.x);
        let mut d = v.y.atan2(v.x) - ang1;
        while d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        }
        while d < -std::f32::consts::PI {
            d += std::f32::consts::TAU;
        }
        let n = 28;
        let arc: Vec<egui::Pos2> = (0..=n)
            .map(|i| {
                let t = ang1 + d * (i as f32 / n as f32);
                sb + egui::vec2(t.cos(), t.sin()) * r
            })
            .collect();
        painter.add(egui::Shape::line(arc, stroke));
        let deg = annotations::angle_between(a, b, c).to_degrees();
        let mid = ang1 + d * 0.5;
        let lr = r + 16.0;
        let pos = sb + egui::vec2(mid.cos(), mid.sin()) * lr;
        let px = (dimstd::TEXT_MM * MM_TO_PT * self.scale).clamp(7.0, 96.0);
        painter.text(
            pos,
            egui::Align2::CENTER_CENTER,
            format!("{deg:.1}°"),
            egui::FontId::new(px, self.text_family(style)),
            color,
        );
    }

    /// 半径：圆心十字符 + 到圆周上一点的半径线 + `R=...`。
    pub(crate) fn paint_radius(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        center: Pt,
        on: Pt,
        style: &Style,
        w: f32,
        color: egui::Color32,
    ) {
        let (Some(sc), Some(so)) = (
            self.pdf_to_screen(page, center, avail),
            self.pdf_to_screen(page, on, avail),
        ) else {
            return;
        };
        let stroke = egui::Stroke::new(w, color);
        let thin = egui::Stroke::new((w * 0.6).max(0.6), color);
        // 圆心十字
        let arm = 5.0;
        painter.line_segment([sc - egui::vec2(arm, 0.0), sc + egui::vec2(arm, 0.0)], thin);
        painter.line_segment([sc - egui::vec2(0.0, arm), sc + egui::vec2(0.0, arm)], thin);
        painter.line_segment([sc, so], stroke);
        painter.circle_filled(so, (w * 1.2).max(2.5), color);
        let rad_pt = center.dist(&on);
        let label = format!("R={}", self.length_number(rad_pt, style));
        let dir = (so - sc) / (so - sc).length().max(1e-6);
        let nrm = egui::vec2(-dir.y, dir.x);
        let mid = sc.lerp(so, 0.5) + nrm * 14.0;
        let px = (dimstd::TEXT_MM * MM_TO_PT * self.scale).clamp(7.0, 96.0);
        painter.text(
            mid,
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::new(px, self.text_family(style)),
            color,
        );
    }

    /// 点坐标：十字标记 + `X=...  Y=...`（相对页面左下角，按比例尺换算）。
    pub(crate) fn paint_coord(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        p: Pt,
        style: &Style,
        color: egui::Color32,
    ) {
        let Some(sp) = self.pdf_to_screen(page, p, avail) else {
            return;
        };
        let arm = 6.0;
        let stroke = egui::Stroke::new(1.4, color);
        painter.line_segment([sp - egui::vec2(arm, 0.0), sp + egui::vec2(arm, 0.0)], stroke);
        painter.line_segment([sp - egui::vec2(0.0, arm), sp + egui::vec2(0.0, arm)], stroke);
        let x = self.length_number(p.x, style);
        let y = self.length_number(p.y, style);
        let px = (dimstd::TEXT_MM * MM_TO_PT * self.scale).clamp(7.0, 96.0);
        painter.text(
            sp + egui::vec2(9.0, -9.0),
            egui::Align2::LEFT_BOTTOM,
            format!("X={x}  Y={y}"),
            egui::FontId::new(px, self.text_family(style)),
            color,
        );
    }

    /// 文字章：双线框 + 居中大字；可旋转（文字跟着章一起转）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_stamp(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        a: Pt,
        b: Pt,
        text: &str,
        style: &Style,
        rot: f32,
        color: egui::Color32,
        w: f32,
    ) {
        let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
        let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
        let (bw, bh) = ((x1 - x0).max(0.1), (y1 - y0).max(0.1));
        let center = Pt::new((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let proj = |p: Pt| self.pdf_to_screen(page, annotations::rotate_pt(p, center, rot), avail);
        let quad = |inset: f32| -> Vec<egui::Pos2> {
            let ix = inset.min(bw * 0.45);
            let iy = inset.min(bh * 0.45);
            [
                Pt::new(x0 + ix, y0 + iy),
                Pt::new(x1 - ix, y0 + iy),
                Pt::new(x1 - ix, y1 - iy),
                Pt::new(x0 + ix, y1 - iy),
            ]
            .iter()
            .filter_map(|p| proj(*p))
            .collect()
        };
        let outer = quad(0.0);
        if outer.len() == 4 {
            painter.add(egui::Shape::closed_line(
                outer,
                egui::Stroke::new((w * 1.6).max(1.4), color),
            ));
        }
        let inset = (bw.min(bh) * 0.10).max(1.2);
        let inner = quad(inset);
        if inner.len() == 4 {
            painter.add(egui::Shape::closed_line(
                inner,
                egui::Stroke::new((w * 0.7).max(0.7), color),
            ));
        }
        let Some(cs) = self.pdf_to_screen(page, center, avail) else {
            return;
        };
        let w_px = bw * self.scale;
        let h_px = bh * self.scale;
        let n = text.chars().count().max(1) as f32;
        let px = (h_px * 0.46).min(w_px / (n * 1.08)).clamp(6.0, 240.0);
        let galley = painter.layout_no_wrap(
            text.to_owned(),
            egui::FontId::new(px, self.text_family(style)),
            color,
        );
        let rot2 = egui::emath::Rot2::from_angle(-rot);
        let pos = cs - rot2 * (galley.size() * 0.5);
        let shape = egui::epaint::TextShape {
            pos,
            galley,
            underline: egui::Stroke::NONE,
            fallback_color: color,
            override_text_color: Some(color),
            opacity_factor: 1.0,
            angle: -rot,
        };
        painter.add(shape.clone());
        // 章字默认加粗：偏移一点再描一遍（和文字标注的加粗模拟一致）
        if style.text_bold {
            let mut second = shape;
            second.pos += egui::vec2(0.6, 0.0);
            painter.add(second);
        }
    }

    pub(crate) fn font_px(&self, style: &Style) -> f32 {
        if style.screen_fixed {
            style.font_size
        } else {
            (style.font_size * self.scale).clamp(6.0, 72.0)
        }
    }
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
        let accent = egui::Color32::from_rgb(150, 120, 96);
        painter.circle_filled(c, r + 7.0, egui::Color32::from_gray(255));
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
            egui::Color32::from_gray(150),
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
        let edge = egui::Color32::from_rgb(190, 122, 96);
        painter.rect_filled(box_rect, 6.0, egui::Color32::from_rgba_unmultiplied(255, 248, 244, 246));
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
            egui::Color32::from_rgb(120, 72, 56),
        );
        painter.text(
            box_rect.center() + egui::vec2(0.0, 10.0),
            egui::Align2::CENTER_CENTER,
            "点一下重试（放大/缩放一次也行）",
            egui::FontId::proportional(11.5),
            egui::Color32::from_rgb(150, 120, 104),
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
