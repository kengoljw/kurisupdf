//! 画布上的标注绘制（形状/文字/测量标签/尺寸线/填充）。


use crate::annotations;
use crate::dash_param;
use crate::{paint_endpoint_marker, paint_line_endpoints};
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
    pt_to_units, BlendMode, LineStyle,
    MeasureUnit, Pt, Shape, Style, SubSel, TextAlign, TextFont,
};
use kurisupdf::geometry;
use crate::HoverLenHint;
use kurisu_ui::theme;

impl PdfApp {

    /// 标注的保守页面坐标包围盒（不包含描边与字体外延）。
    /// 二次曲线在控制多边形内，所以控制点包围盒必定包住真实形状；
    /// 尺寸线的 gap 点可能在内部，所以尺寸线单独用自己的外推点。
    fn annotation_hull(a: &annotations::Annotation) -> Option<(Pt, Pt)> {
        let mut lo = Pt::new(f32::INFINITY, f32::INFINITY);
        let mut hi = Pt::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut any = false;
        let mut add = |p: Pt| {
            any = true;
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        };
        let closed = matches!(a.shape, Shape::Polygon { .. });
        match &a.shape {
            Shape::Dimension { a: p0, b: p1, gap } => {
                add(*p0);
                add(*p1);
                add(annotations::dimension_line_mid(*p0, *p1, *gap));
            }
            // 控制点即页面坐标；二次曲线在控制多边形内，故包围盒安全
            Shape::Polyline { points, bulges, .. }
            | Shape::Polygon { points, bulges }
            | Shape::MeasureArea { points, bulges } => {
                for p in points {
                    add(*p);
                }
                // 弧边的控制点在顶点包围盒外，弧线在控制多边形内，两者都要纳入
                let n = points.len();
                for i in 0..n {
                    let bulge = bulges.get(i).copied().unwrap_or(0.0);
                    if bulge.abs() < 1e-4 {
                        continue;
                    }
                    let j = if closed {
                        (i + 1) % n
                    } else {
                        i + 1
                    };
                    if j >= n {
                        continue;
                    }
                    add(Shape::arc_ctrl(points[i], points[j], bulge));
                }
            }
            Shape::Freehand { points } | Shape::MeasureLen { points } => {
                for p in points {
                    add(*p);
                }
            }
            // 弧线边：控制点在外侧，弧线在控制多边形内，两者都要纳入
            Shape::Line { a: p0, b: p1, bulge }
            | Shape::Arrow { a: p0, b: p1, bulge, .. } => {
                add(*p0);
                add(*p1);
                add(Shape::arc_ctrl(*p0, *p1, *bulge));
            }
            Shape::TextMark { rects, .. } => {
                for (p0, p1) in rects {
                    add(*p0);
                    add(*p1);
                }
            }
            _ => {
                // 其余形状用自己的包围盒（矩形/圆/弧线等，已经是紧围盒）
                let (m0, m1) = a.shape.bounds();
                add(m0);
                add(m1);
            }
        }
        if any {
            Some((lo, hi))
        } else {
            None
        }
    }

    /// 标注是否与视口相交（保守裁剪：只有确定在视口外才跳过）。
    /// 用控制点包围盒估算，不改几何、不改渲染；顾疑的情况一律不裁。
    pub(crate) fn annotation_visible(
        &self,
        a: &annotations::Annotation,
        avail: egui::Rect,
    ) -> bool {
        // 选中的标注永远要画（选择框、手柄不能消失）
        if self.annot.selected == Some(a.id) || self.annot.multi.contains(&a.id) {
            return true;
        }
        let Some(page_rect) = self.page_screen_rect(a.page, avail) else {
            return true;
        };
        let Some((w_pt, h_pt)) = self.page_dims.get(a.page).copied() else {
            return true;
        };
        let Some((min, max)) = Self::annotation_hull(a) else {
            return true;
        };
        // 页面坐标（PDF 点）→ 屏幕坐标；视图旋转只换坐标轴，不改大小
        let c = a.center();
        let mut corners = [
            Pt::new(min.x, min.y),
            Pt::new(max.x, min.y),
            Pt::new(max.x, max.y),
            Pt::new(min.x, max.y),
        ];
        // 标注自身旋转会把坐标转出本式包围盒，这里一并转过来
        if a.rot != 0.0 {
            for p in corners.iter_mut() {
                *p = annotations::rotate_pt(*p, c, a.rot);
            }
        }
        let size = egui::vec2(w_pt * self.scale, h_pt * self.scale);
        let mut lo = egui::Vec2::splat(f32::INFINITY);
        let mut hi = egui::Vec2::splat(f32::NEG_INFINITY);
        for p in corners {
            let local = egui::pos2(p.x * self.scale, (h_pt - p.y) * self.scale);
            let rotated = crate::rot_in_page(size, self.rotation, local);
            lo = lo.min(rotated.to_vec2());
            hi = hi.max(rotated.to_vec2());
        }
        let origin = page_rect.min;
        let rect = egui::Rect::from_min_max(origin + lo, origin + hi);
        // 裁剪区略宽，避免笔笔竖直的标注在边界上被砍掉
        let margin = 64.0;
        rect.expand(margin).intersects(avail)
    }

    pub(crate) fn draw_annotations(&self, painter: &egui::Painter, avail: egui::Rect, mouse_pdf: Option<(usize, Pt)>) {
        // 清掉已删除标注的网格缓存
        {
            let live: std::collections::HashSet<u64> =
                self.annot.items.iter().map(|a| a.id).collect();
            self.mesh_cache.borrow_mut().retain(|id| live.contains(&id));
        }
        for a in &self.annot.items {
            if !a.visible {
                continue;
            }
            if a.from_pdf && !self.show_pdf_annots {
                continue;
            }
            // 视口外的标注不画（放大到 1200% 时大部分在视口外，这里省下来都不画）
            if !self.annotation_visible(a, avail) {
                continue;
            }
            let selected = self.annot.selected == Some(a.id);
            let editing = self
                .text_editor
                .as_ref()
                .map(|e| e.id == a.id)
                .unwrap_or(false);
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
                &a.symbol_texts,
                Some(a.id),
                editing,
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

        // 正在绘制的草稿 + 橡皮筋预览（半透明虚线，区别于已完成标注）。
        if let Some(draft) = &self.annot.draft {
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
            let waiting_label = match &draft.shape {
                Shape::Label { anchor, elbow: None, .. } => Some(*anchor),
                _ => None,
            };
            if let Some(anchor) = waiting_label {
                // 标签第一次点击：只画出引线起点（及到鼠标的橡皮筋），不提前显示文字框。
                let sa = self.pdf_to_screen(draft.page, anchor, avail);
                if let Some(sa) = sa {
                    let orange = egui::Color32::from_rgba_unmultiplied(255, 140, 0, 230);
                    painter.circle_filled(sa, 4.0, orange);
                    painter.circle_stroke(
                        sa,
                        7.0,
                        egui::Stroke::new(1.2, egui::Color32::from_rgba_unmultiplied(255, 140, 0, 150)),
                    );
                    if let Some((mpage, mpt)) = mouse_pdf {
                        if mpage == draft.page {
                            if let Some(sm) = self.pdf_to_screen(draft.page, mpt, avail) {
                                paint_dashed(painter, vec![sa, sm], 1.5, orange, (5.0, 4.0));
                            }
                        }
                    }
                }
            } else {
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
                    &[],
                    None,
                    false,
                );
            }
        }

        if let Some(id) = self.annot.selected {
            if let Some(a) = self.annot.get(id) {
                let blue = egui::Color32::from_rgb(0, 150, 255);
                let orange = egui::Color32::from_rgb(255, 140, 0);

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

                if let SubSel::Edge(e) = self.annot.sub {
                    if let Some((p, q, bulge)) = a.shape.edge(e) {
                        // 不分配：直接推进屏幕点，弧线边逐点采样
                        let mut pts: Vec<egui::Pos2> = Vec::new();
                        Shape::for_each_arc_pt(p, q, bulge, |pt| {
                            if let Some(sp) = self.pdf_to_screen(a.page, a.rot_pt(pt), avail) {
                                pts.push(sp);
                            }
                        });
                        if pts.len() >= 2 {
                            painter.add(egui::Shape::line(
                                pts,
                                egui::Stroke::new(2.5, egui::Color32::from_rgba_unmultiplied(0, 150, 255, 200)),
                            ));
                        }
                    }
                }

                if let Some(h) = a.shape.arc_handle() {
                    if let Some(sp) = self.pdf_to_screen(a.page, a.rot_pt(h), avail) {
                        painter.circle_filled(sp, 5.0, orange);
                    }
                }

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

    pub(crate) fn pick_color_at(&self, page: usize, pos: egui::Pos2, avail: egui::Rect) -> Option<egui::Color32> {
        let rect = self.page_screen_rect(page, avail)?;
        let tex = self.page_textures.get(&(self.draw_view, page))?;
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
        Some((sp, self.sheet_text_px(a.page)))
    }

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

    /// 在描边色基础上取一个固定的附加透明度（面积预览底色/文字高亮），并与整体不透明度相乘。
    /// 不能直接拿 `stroke_color` 的预乘通道再 from_rgba_unmultiplied，否则会二次压暗/丢失透明度。
    pub(crate) fn color_with_base_alpha(&self, style: &Style, base_alpha: u8) -> egui::Color32 {
        let [r, g, b, _] = self.stroke_color(style).to_srgba_unmultiplied();
        let a = ((base_alpha as u16 * style.opacity as u16) / 255) as u8;
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub(crate) fn paint_shape(
        &self,
        painter: &egui::Painter,
        avail: egui::Rect,
        page: usize,
        shape: &Shape,
        style: &Style,
        seq: Option<u32>,
        selected: bool,
        _zoom_hint: Option<f32>,
        rot: f32,
        label_off: Pt,
        symbol_texts: &[String],
        cache_id: Option<u64>,
        hide_text: bool,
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
        // 旋转直接烘焙进几何再画（轴对齐画法才不会歪）；包围盒只在需要时算，弧线多边形逐边采样太贵。
        // 文字形状的 bounds 只有一个点，改用文字框，旋转中心才是文字中心。
        let bb = if rot != 0.0 || selected {
            Some(if matches!(shape, Shape::Text { .. }) {
                shape
                    .text_box(style.font_size)
                    .unwrap_or_else(|| shape.bounds())
            } else {
                shape.bounds()
            })
        } else {
            None
        };
        let baked: Option<Shape> = if rot == 0.0 {
            None
        } else {
            let (ob0, ob1) = bb.unwrap();
            let spin_c = Pt::new((ob0.x + ob1.x) * 0.5, (ob0.y + ob1.y) * 0.5);
            shape.rotated(spin_c, rot)
        };
        let shape: &Shape = baked.as_ref().unwrap_or(shape);
        // 符号：没烘焙时按原角度转；烘焙过（rotated() 已经把放置框转好了）就不要再转一次
        let rot_rad = if baked.is_some() { 0.0 } else { rot };
        let conv = |p: Pt| self.pdf_to_screen(page, p, avail);

        // R4-2/R4-11：矢量形状走页面局部坐标网格缓存，每帧只做视图旋转 + 平移
        let reused = match cache_id {
            Some(cid) if crate::app_mesh_cache::cacheable_shape(shape, style) => {
                self.paint_cached_vector(painter, avail, page, shape, style, label_off, cid)
            }
            _ => false,
        };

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

        if !reused {
        match shape {
            Shape::Rect { a, b } => {
                if let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) {
                    let rect = egui::Rect::from_two_pos(sa, sb);
                    let corners = rect_pts_closed(rect);
                    if style.line_style == LineStyle::Cloud {
                        let pts = cloud_path(&corners, cloud_bump(self.scale, style));
                        if style.fill.is_some() {
                            self.paint_fill(painter, page, avail, &corners, style);
                        }
                        paint_path(pts, true);
                    } else {
                        let rp = rect_pts(rect);
                        self.paint_fill(painter, page, avail, &rp, style);
                        paint_path(rp, true);
                    }
                }
            }
            Shape::Ellipse { a, b } => {
                if let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) {
                    let rect = egui::Rect::from_two_pos(sa, sb);
                    let pts = ellipse_pts(rect, 64);
                    self.paint_fill(painter, page, avail, &pts, style);
                    paint_path(pts, true);
                }
            }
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
                    for (i, (pos, text, size)) in def.place_texts(*a, *b, rot).into_iter().enumerate() {
                        let text = symbol_texts
                            .get(i)
                            .filter(|t| !t.is_empty())
                            .cloned()
                            .unwrap_or(text);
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
            Shape::Line { a, b, bulge } => {
                let mut pts: Vec<egui::Pos2> = Vec::with_capacity(Shape::ARC_SAMPLES + 1);
                Shape::for_each_arc_pt(*a, *b, *bulge, |p| {
                    if let Some(sp) = conv(p) {
                        pts.push(sp);
                    }
                });
                paint_path(pts, false);
                if style.show_measure {
                    self.paint_measure_len(
                        painter,
                        page,
                        avail,
                        &[*a, *b],
                        &[*bulge],
                        style,
                        label_off,
                    );
                }
            }
            Shape::Arrow { a, b, bulge, start_anchor, end_anchor } => {
                let mut pts: Vec<egui::Pos2> = Vec::with_capacity(Shape::ARC_SAMPLES + 1);
                Shape::for_each_arc_pt(*a, *b, *bulge, |p| {
                    if let Some(sp) = conv(p) {
                        pts.push(sp);
                    }
                });
                let pts = dedup_pos(pts);
                paint_path(pts.clone(), false);
                paint_line_endpoints(painter, &pts, *start_anchor, *end_anchor, stroke);
            }
            Shape::Polyline { start_anchor, end_anchor, .. } => {
                let mut screen: Vec<egui::Pos2> = Vec::new();
                for i in 0..shape.edge_count() {
                    if let Some((a, b, bulge)) = shape.edge(i) {
                        Shape::for_each_arc_pt(a, b, bulge, |p| {
                            if let Some(sp) = conv(p) {
                                screen.push(sp);
                            }
                        });
                    }
                }
                let screen = dedup_pos(screen);
                paint_path(screen.clone(), false);
                paint_line_endpoints(painter, &screen, *start_anchor, *end_anchor, stroke);
                if style.show_measure {
                    if let Shape::Polyline { points, bulges, .. } = shape {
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
                if style.fill.is_some() {
                    let outline: Vec<egui::Pos2> = shape
                        .outline_points()
                        .iter()
                        .filter_map(|p| conv(*p))
                        .collect();
                    self.paint_fill(painter, page, avail, &outline, style);
                }
                let mut screen: Vec<egui::Pos2> = Vec::new();
                for i in 0..shape.edge_count() {
                    if let Some((a, b, bulge)) = shape.edge(i) {
                        Shape::for_each_arc_pt(a, b, bulge, |p| {
                            if let Some(sp) = conv(p) {
                                screen.push(sp);
                            }
                        });
                    }
                }
                if style.line_style == LineStyle::Cloud {
                    let bump = cloud_bump(self.scale, style);
                    paint_path(cloud_path(&dedup_pos(screen), bump), true);
                } else {
                    paint_path(dedup_pos(screen), true);
                }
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
            Shape::Label { pos, anchor, text, elbow } => {
                if let (Some(sp), Some(sa)) = (conv(*pos), conv(*anchor)) {
                    let shown = seq.map(|n| format!("{}{}", self.annot.seq.format.render(n), text));
                    let galley = self
                        .layout_text(painter, shown.as_deref().unwrap_or(text), style, color);
                    let pad = egui::vec2(6.0, 3.0);
                    let box_rect = egui::Rect::from_min_size(sp, galley.size() + pad * 2.0);
                    // 两次点击的标签：从文字框边沿水平连到第二次点击的 elbow，再斜指 anchor。
                    let shoulder = (self.font_px(style) * 1.2).clamp(10.0, 30.0);
                    let leader = if let Some(el) = elbow {
                        if let Some(se) = conv(*el) {
                            let right = anchor.x <= el.x;
                            let pin = egui::pos2(
                                if right { box_rect.left() } else { box_rect.right() },
                                se.y,
                            );
                            vec![pin, se, sa]
                        } else {
                            label_leader(box_rect, sa, shoulder)
                        }
                    } else {
                        label_leader(box_rect, sa, shoulder)
                    };
                    let elbow = leader[leader.len() - 2];
                    paint_path(leader, false);
                    paint_endpoint_marker(painter, elbow, sa, style.label_anchor, stroke);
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
                    if !hide_text {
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
            }
            Shape::Image { asset, a, b } => {
                if let (Some(sa), Some(sb)) = (conv(*a), conv(*b)) {
                    let rect = egui::Rect::from_two_pos(sa, sb);
                    if style.fill.is_some() {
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
                    // 正在内联编辑时仍画文字框/底色（尺寸随实时文字变化），只把字形交给编辑浮层
                    self.paint_text(painter, sp, &shown, style, color, !hide_text, rot);
                }
            }
            Shape::MeasureLen { points } => {
                self.paint_measure_len(painter, page, avail, points, &[], style, label_off);
            }
            Shape::MeasureArea { points, bulges } => {
                self.paint_measure_area(painter, page, avail, points, bulges, style, label_off);
            }
            Shape::Dimension { a, b, gap } => {
                self.paint_dimension(painter, page, avail, *a, *b, *gap, style, color);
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
                            let c = self.color_with_base_alpha(style, 110);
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
        }

        if selected {
            // 选中框用原形状包围盒 + 旋转，不能用烘焙后形状的包围盒（会再转一次）。
            let (ob0, ob1) = bb.unwrap();
            let spin_c = Pt::new((ob0.x + ob1.x) * 0.5, (ob0.y + ob1.y) * 0.5);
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
    /// 候选列表打开时在画布给每个候选标号（①②…），指针悬停项高亮，避免两行「矩形」分不清。
    pub(crate) fn paint_pick_marks(&self, painter: &egui::Painter, avail: egui::Rect) {
        let Some(pick) = &self.pick_list else { return };
        let accent = egui::Color32::from_rgb(240, 160, 40);
        for (i, id) in pick.ids.iter().enumerate().take(9) {
            let Some(a) = self.annot.get(*id) else { continue };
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
                line_height: Some(px * style.line_spacing.clamp(0.8, 3.0)),
                ..Default::default()
            },
        );
        painter.layout_job(job)
    }

    /// 给排版文字画下划线：用逻辑行矩形，去掉段前空格，避免被行距撑出去。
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

    pub(crate) fn paint_underline_rot(
        painter: &egui::Painter,
        galley: &std::sync::Arc<egui::Galley>,
        origin: egui::Pos2,
        rot2: egui::emath::Rot2,
        color: egui::Color32,
        width: f32,
    ) {
        for row in &galley.rows {
            let r = row.rect_without_leading_space();
            if r.width() <= 0.5 || row.glyphs.is_empty() {
                continue;
            }
            let y = r.bottom() - 1.5;
            let a = origin + rot2 * egui::vec2(r.left(), y);
            let b = origin + rot2 * egui::vec2(r.right(), y);
            painter.line_segment([a, b], egui::Stroke::new(width.max(1.0), color));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_text(
        &self,
        painter: &egui::Painter,
        pos: egui::Pos2,
        text: &str,
        style: &Style,
        color: egui::Color32,
        draw_text: bool,
        rot: f32,
    ) {
        // 直排文字（竖排）：每个字符按 90° 顺时针旋转，从上向下堆叠，列从右到左。
        if style.text_vertical {
            if !draw_text {
                return;
            }
            let px = self.font_px(style);
            let mut cy = pos.y;
            let mut cx = pos.x;
            for ch in text.chars() {
                let s = ch.to_string();
                let galley = self.layout_text(painter, &s, style, color);
                let w = galley.size().x;
                let h = galley.size().y;
                let dx = match style.text_align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => -w * 0.5,
                    TextAlign::Right => -w,
                };
                let p = egui::pos2(cx + dx, cy);
                painter.galley(p, galley.clone(), color);
                cy += h.max(px);
                cx += 2.0; // 列间距
            }
            return;
        }

        let galley = self.layout_text(painter, text, style, color);
        let w = galley.size().x;
        let dx = match style.text_align {
            TextAlign::Left => 0.0,
            TextAlign::Center => -w * 0.5,
            TextAlign::Right => -w,
        };
        let p = pos + egui::vec2(dx, 0.0);
        // egui 的 TextShape.angle 正=屏幕顺时针；PDF 旋转正=数学逆时针，屏幕上看是逆时针，故取 -rot。
        let rot2 = egui::emath::Rot2::from_angle(-rot);
        // 文字框填充用 fill、边框用 stroke+width（与其它形状同一套属性）。
        let pad = egui::vec2(4.0, 2.0);
        if rot == 0.0 {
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
                painter.rect_stroke(
                    frame,
                    2.0,
                    egui::Stroke::new(w, color),
                    egui::StrokeKind::Middle,
                );
            }
        } else {
            let gs = galley.size();
            let corners = [
                egui::pos2(-pad.x, -pad.y),
                egui::pos2(gs.x + pad.x, -pad.y),
                egui::pos2(gs.x + pad.x, gs.y + pad.y),
                egui::pos2(-pad.x, gs.y + pad.y),
            ]
            .map(|v| p + rot2 * egui::vec2(v.x, v.y));
            if let Some(fc) = self.fill_color(style) {
                painter.add(egui::Shape::convex_polygon(corners.to_vec(), fc, egui::Stroke::NONE));
            }
            if style.text_frame {
                let w = if style.screen_fixed {
                    style.width
                } else {
                    (style.width * self.scale).clamp(0.5, 24.0)
                };
                painter.add(egui::Shape::closed_line(
                    corners.to_vec(),
                    egui::Stroke::new(w, color),
                ));
            }
        }
        if !draw_text {
            return;
        }
        let make_shape = |offset: egui::Vec2| {
            let mut shape = egui::epaint::TextShape::new(
                p + rot2 * offset,
                galley.clone(),
                color,
            );
            shape.override_text_color = Some(color);
            shape.angle = -rot;
            shape
        };
        painter.add(make_shape(egui::Vec2::ZERO));
        if style.text_bold {
            painter.add(make_shape(egui::vec2(0.7, 0.0)));
        }
        if style.text_underline {
            Self::paint_underline_rot(painter, &galley, p, rot2, color, 1.2);
        }
    }

    pub(crate) fn paint_fill(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        poly: &[egui::Pos2],
        style: &Style,
    ) {
        let Some(fc) = self.fill_color(style) else { return };

        // 正片叠底：整体叠加或填充叠加为多重时，填充网格 UV 贴到页面位图，
        // epaint 用「纹理 × 顶点色」实现逐像素相乘。
        if style.blend == BlendMode::Multiply || style.fill_blend == BlendMode::Multiply {
            // 真实窗口走 GL 回调：正片叠底直接作用于当前帧缓冲，页面内容与之前的标注都参与相乘。
            if crate::multiply_gl::gpu_enabled() {
                if let Some(shape) = crate::multiply_gl::multiply_fill_shape(
                    painter,
                    poly,
                    fc,
                    style.fill_even_odd,
                ) {
                    painter.add(shape);
                    return;
                }
            }
            // 无 GL 的离屏渲染/测试：用页面纹理采样近似（只能乘页面位图）。
            if let (Some(page_rect), Some(tex)) =
                (
                    self.page_screen_rect(page, avail),
                    self.page_textures.get(&(self.draw_view, page)),
                )
            {
                if self.paint_fill_multiply(
                    painter,
                    page,
                    page_rect,
                    tex,
                    poly,
                    fc,
                    style.fill_even_odd,
                ) {
                    return;
                }
            }
        }

        if let Some(mesh) = geometry::fill_mesh(poly, fc, style.fill_even_odd) {
            painter.add(egui::Shape::mesh(mesh));
        }
    }

    /// 正片叠底填充：页面纹理可能是流式渲染的多条横条（或单张整页），按横条分别贴图并裁剪；
    /// UV 用未旋转页面坐标计算，90°/270° 视图旋转时也能对齐。
    #[allow(clippy::too_many_arguments)]
    fn paint_fill_multiply(
        &self,
        painter: &egui::Painter,
        page: usize,
        page_rect: egui::Rect,
        tex: &crate::doc_state::PageTex,
        poly: &[egui::Pos2],
        color: egui::Color32,
        even_odd: bool,
    ) -> bool {
        let Some(base) = geometry::fill_mesh(poly, color, even_odd) else {
            return false;
        };
        if base.vertices.is_empty() || tex.strips.is_empty() {
            return false;
        }
        let Some((w_pt, h_pt)) = self.page_dims.get(page).copied() else {
            return false;
        };
        let unrot = egui::vec2(w_pt * self.scale, h_pt * self.scale).max(egui::vec2(1.0, 1.0));
        let total_h = tex.height_px.max(1) as f32;
        let clip_outer = painter.clip_rect();
        let mut drew = false;
        for s in &tex.strips {
            let sv0 = (s.y as f32 / total_h).clamp(0.0, 1.0);
            let sv1 = ((s.y + s.h) as f32 / total_h).clamp(0.0, 1.0);
            if sv1 <= sv0 {
                continue;
            }
            // 横条在未旋转页面里是 y 方向的一段，旋转后仍是轴对齐矩形（0/180 横向、90/270 竖向）。
            let y0 = sv0 * unrot.y;
            let y1 = sv1 * unrot.y;
            let mut rmin = egui::pos2(f32::INFINITY, f32::INFINITY);
            let mut rmax = egui::pos2(f32::NEG_INFINITY, f32::NEG_INFINITY);
            for c in [
                egui::pos2(0.0, y0),
                egui::pos2(unrot.x, y0),
                egui::pos2(unrot.x, y1),
                egui::pos2(0.0, y1),
            ] {
                let p = page_rect.min + crate::rot_in_page(unrot, self.rotation, c).to_vec2();
                rmin = rmin.min(p);
                rmax = rmax.max(p);
            }
            let clip = clip_outer.intersect(egui::Rect::from_min_max(rmin, rmax));
            if clip.width() <= 0.0 || clip.height() <= 0.0 {
                continue;
            }
            let mut mesh = base.clone();
            mesh.texture_id = s.tex.id();
            for v in &mut mesh.vertices {
                let local_unrot = crate::unrot_in_page(
                    unrot,
                    self.rotation,
                    v.pos - page_rect.min.to_vec2(),
                );
                let u = (local_unrot.x / unrot.x).clamp(0.0, 1.0);
                let v_full = (local_unrot.y / unrot.y).clamp(0.0, 1.0);
                let v_local = ((v_full - sv0) / (sv1 - sv0)).clamp(0.0, 1.0);
                v.uv = egui::pos2(u, v_local);
            }
            painter.with_clip_rect(clip).add(egui::Shape::mesh(mesh));
            drew = true;
        }
        drew
    }

    /// 长度数字：毫米取整不带单位，或米一位小数带 m（建筑制图尺寸数字不带 L= 前缀）。
    pub(crate) fn length_number(&self, len_pt: f32, style: &Style) -> String {
        let mm = len_pt * self.annot.scale.mm_per_pt;
        if style.len_meters {
            format!("{:.1}m", mm / 1000.0)
        } else {
            format!("{}", mm.round() as i64)
        }
    }

    /// 按建筑制图标准画一条尺寸标注（GB/T 50001）：尺寸线/尺寸界线细实线、45°中粗斜线、
    /// 字高 3.5mm，横向字头朝上、竖向字头朝左、斜向沿尺寸线；数字在尺寸线上方（竖向左侧），
    /// 放不下时移到起端外并加引出线。`side_n` 为从被测点指向尺寸线一侧的单位法线。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_standard_dim(
        &self,
        painter: &egui::Painter,
        sa: egui::Pos2,
        sb: egui::Pos2,
        side_n: egui::Vec2,
        offset_mm: f32,
        value: &str,
        color: egui::Color32,
        stroke: egui::Stroke,
        thin: egui::Stroke,
        font: egui::FontId,
    ) {
        let mm = |v: f32| v * MM_TO_PT * self.scale;
        let side = if side_n.length_sq() > 1e-8 {
            side_n.normalized()
        } else {
            egui::vec2(0.0, -1.0)
        };
        // 按规范：尺寸线距被标注线段不小于 10mm；旧项目里的 8mm 也按规范渲染。
        let dist = mm(offset_mm.clamp(dimstd::DIM_LINE_MIN_MM, dimstd::DIM_LINE_MAX_MM));
        let da = sa + side * dist;
        let db = sb + side * dist;
        self.paint_dim_core(
            painter, sa, sb, da, db, side, value, color, stroke, thin, font,
        );
    }

    /// 尺寸标注公共画法：sa/sb 为被测点，da/db 为尺寸线端点，ext_n 为尺寸界线伸出方向。
    #[allow(clippy::too_many_arguments)]
    fn paint_dim_core(
        &self,
        painter: &egui::Painter,
        sa: egui::Pos2,
        sb: egui::Pos2,
        da: egui::Pos2,
        db: egui::Pos2,
        ext_n: egui::Vec2,
        value: &str,
        color: egui::Color32,
        stroke: egui::Stroke,
        thin: egui::Stroke,
        font: egui::FontId,
    ) {
        let mm = |v: f32| v * MM_TO_PT * self.scale;
        // 尺寸界线：细实线；离被测点 2mm 起笔，越过尺寸线 2mm。
        let g0 = mm(dimstd::WITNESS_GAP_MM);
        let over = mm(dimstd::WITNESS_OVER_MM);
        let ext = if ext_n.length_sq() > 1e-8 {
            ext_n.normalized()
        } else {
            egui::vec2(0.0, -1.0)
        };
        painter.line_segment([sa + ext * g0, da + ext * over], thin);
        painter.line_segment([sb + ext * g0, db + ext * over], thin);

        // 尺寸线：细实线。方向规范化成“向右 / 向上”，横平竖直的数字与斜线才不会随点击顺序翻转。
        painter.line_segment([da, db], thin);
        let mut dir = db - da;
        let len = dir.length();
        if len < 1e-4 {
            return;
        }
        dir /= len;
        let flip = dir.x < -1e-6 || (dir.x.abs() <= 1e-6 && dir.y > 0.0);
        if flip {
            dir = -dir;
        }
        let (d0, d1) = if flip { (db, da) } else { (da, db) };
        // 对应 PDF y 向上的“上方/左侧”法线；横向上在尺寸线上方，竖向上在尺寸线左侧。
        let up = egui::vec2(dir.y, -dir.x);

        // 起止符：45° 中粗斜线“/”（与尺寸界线顺时针成 45°），长度 2.5mm。
        let half = mm(dimstd::TICK_MM) * 0.5;
        let tdir = (dir + up).normalized();
        let tick_stroke = egui::Stroke::new(
            (stroke.width * 0.8)
                .max(thin.width * 1.3)
                .max(0.9),
            color,
        );
        for p in [da, db] {
            painter.line_segment([p - tdir * half, p + tdir * half], tick_stroke);
        }

        let galley = painter.layout_no_wrap(value.to_owned(), font, color);
        let ang = dir.y.atan2(dir.x);
        let rot = egui::emath::Rot2::from_angle(ang);
        let w = galley.size().x;
        let h = galley.size().y;
        // 旋转后文字在法线方向上的半高，保证字与尺寸线间距恒为 1mm。
        let u = rot * egui::vec2(1.0, 0.0);
        let v = rot * egui::vec2(0.0, 1.0);
        let perp_half = 0.5 * (w * u.dot(up).abs() + h * v.dot(up).abs());
        let gap_text = mm(dimstd::TEXT_GAP_MM);
        let fits = len >= w + mm(2.0);
        let (center, leader) = if fits {
            (
                d0.lerp(d1, 0.5) + up * (gap_text + perp_half),
                None,
            )
        } else {
            let c = d0 - dir * (w * 0.5 + mm(1.5)) + up * (gap_text + perp_half);
            let edge = c + dir * (w * 0.5);
            (c, Some((d0 + up * gap_text, edge)))
        };
        if let Some((from, to)) = leader {
            painter.line_segment([from, to], thin);
        }
        let pos = center - rot * (galley.size() * 0.5);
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

    /// 鼠标悬停在折线/线段上时更新总长浮签（3 秒后自动消失；离开线段立即收起）。
    pub(crate) fn update_hover_len(
        &mut self,
        ctx: &egui::Context,
        avail: egui::Rect,
        pointer: Option<egui::Pos2>,
        allow: bool,
    ) {
        let now = std::time::Instant::now();
        self.update_hover_len_at(avail, pointer, now, allow);
        if let Some(h) = &self.hover_len_hint {
            let ttl = std::time::Duration::from_secs(3);
            let elapsed = now.saturating_duration_since(h.entered);
            if elapsed < ttl {
                ctx.request_repaint_after(ttl - elapsed);
            }
        }
    }

    pub(crate) fn update_hover_len_at(
        &mut self,
        avail: egui::Rect,
        pointer: Option<egui::Pos2>,
        now: std::time::Instant,
        allow: bool,
    ) {
        fn pt_seg_dist(a: Pt, b: Pt, p: Pt) -> f32 {
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len2 = dx * dx + dy * dy;
            if len2 < 1e-12 {
                return a.dist(&p);
            }
            let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
            a.lerp(&b, t).dist(&p)
        }
        if !allow {
            self.hover_len_hint = None;
            self.hover_len_hovered = None;
            return;
        }
        let Some(pos) = pointer.filter(|p| avail.contains(*p)) else {
            self.hover_len_hint = None;
            self.hover_len_hovered = None;
            return;
        };
        let Some(page) = self.page_at_screen(pos, avail) else {
            self.hover_len_hint = None;
            self.hover_len_hovered = None;
            return;
        };
        let Some(pt) = self.screen_to_pdf(page, pos, avail) else {
            self.hover_len_hint = None;
            self.hover_len_hovered = None;
            return;
        };
        let tol = 6.0 / self.scale.max(0.05);
        let mut hit: Option<(u64, String)> = None;
        for a in self.annot.items.iter().rev() {
            if a.page != page || !a.visible || (a.from_pdf && !self.show_pdf_annots) {
                continue;
            }
            let has_len = matches!(
                a.shape,
                Shape::Polyline { .. }
                    | Shape::MeasureLen { .. }
                    | Shape::Line { .. }
                    | Shape::Arrow { .. }
            );
            if !has_len {
                continue;
            }
            let local = if a.rot != 0.0 {
                annotations::rotate_pt(pt, a.center(), -a.rot)
            } else {
                pt
            };
            let near = match &a.shape {
                Shape::Polyline { .. } => (0..a.shape.edge_count()).any(|i| {
                    a.shape
                        .dist_to_edge(i, local)
                        .map(|d| d <= tol)
                        .unwrap_or(false)
                }),
                Shape::MeasureLen { points } => points
                    .windows(2)
                    .any(|w| pt_seg_dist(w[0], w[1], local) <= tol),
                Shape::Line { a: p0, b: p1, bulge }
                | Shape::Arrow { a: p0, b: p1, bulge, .. } => Shape::sample_arc(*p0, *p1, *bulge)
                    .windows(2)
                    .any(|w| pt_seg_dist(w[0], w[1], local) <= tol),
                _ => false,
            };
            if near {
                if let Some(total) = annotations::shape_length_pt(&a.shape) {
                    hit = Some((a.id, self.length_number(total, &a.style)));
                }
                break;
            }
        }
        match hit {
            Some((id, text)) => {
                if self.hover_len_hovered != Some(id) {
                    self.hover_len_hovered = Some(id);
                    self.hover_len_hint = Some(HoverLenHint {
                        text,
                        pos,
                        entered: now,
                    });
                } else if let Some(h) = self.hover_len_hint.as_mut() {
                    if now.saturating_duration_since(h.entered) < std::time::Duration::from_secs(3) {
                        h.pos = pos;
                        h.text = text;
                    } else {
                        self.hover_len_hint = None;
                    }
                }
            }
            None => {
                self.hover_len_hint = None;
                self.hover_len_hovered = None;
            }
        }
    }

    /// 总长浮签：画在鼠标旁，3 秒后不画（状态由 update_hover_len 清掉）。
    pub(crate) fn paint_hover_len_hint(&self, painter: &egui::Painter, avail: egui::Rect) {
        let Some(h) = &self.hover_len_hint else {
            return;
        };
        if h.entered.elapsed() >= std::time::Duration::from_secs(3) {
            return;
        }
        let dark = self.theme_dark;
        let text = format!("总长 {}", h.text);
        let font = egui::FontId::proportional(12.0);
        let galley = painter.layout_no_wrap(text, font, theme::hint_text(dark));
        let pad = egui::vec2(8.0, 4.0);
        let size = galley.size() + pad * 2.0;
        let mut pos = h.pos + egui::vec2(14.0, 16.0);
        pos.x = pos.x.min(avail.right() - size.x - 6.0).max(avail.left() + 6.0);
        pos.y = pos.y.min(avail.bottom() - size.y - 6.0).max(avail.top() + 6.0);
        let rect = egui::Rect::from_min_size(pos, size);
        painter.rect_filled(rect, 5.0, theme::hint_bg(dark));
        painter.rect_stroke(
            rect,
            5.0,
            egui::Stroke::new(1.0, theme::hint_border(dark)),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + pad, galley, theme::hint_text(dark));
    }

    /// 折线/测长长度标注按建筑制图标准画成分段尺寸：每段尺寸线（界线+45°斜线+数字），总长不上图。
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
        // 尺寸标注的比例只服从图幅（按图幅推荐字高取线宽），不随被标注折线自身的线宽变化。
        let (dim_w, thin_w) = self.dim_stroke_widths(page);
        let stroke = egui::Stroke::new(dim_w, color);
        let thin = egui::Stroke::new(thin_w, color);
        let px = self.sheet_text_px(page);
        let font = egui::FontId::new(px, self.text_family(style));
        // 整条折线统一选“等距偏移后长度变长的一侧”（折线弯道外侧）画尺寸线，
        // 避免按行进方向固定的左侧法线在某些绘制方向下落到内侧。
        let side = longer_offset_side(&pts);

        for i in 0..points.len().saturating_sub(1) {
            let a = points[i];
            let b = points[i + 1];
            // 弧段按弧长算（改了曲率数值要跟着变），但尺寸线仍按弦（直段）画
            let mut len_pt: f32 = 0.0;
            let mut prev: Option<Pt> = None;
            Shape::for_each_arc_pt(a, b, bulges.get(i).copied().unwrap_or(0.0), |p| {
                if let Some(q) = prev {
                    len_pt += q.dist(&p);
                }
                prev = Some(p);
            });
            let (Some(sa), Some(sb)) = (conv(a), conv(b)) else {
                continue;
            };
            // 取整条折线选定那一侧的法线（以屏幕左侧法线为基准，乘以 side 正负）。
            let dir = (sb - sa) / (sb - sa).length().max(1e-6);
            let nrm = egui::vec2(dir.y, -dir.x) * side;
            // 尺寸数字不带前缀；数值随单位（毫米取整 / 米一位小数 + m）
            let value = self.length_number(len_pt, style);
            self.paint_standard_dim(
                painter,
                sa,
                sb,
                nrm,
                style.dim_offset_mm,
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
            // 不分配：弧线边逐点采样（第一段不重复起点）
            let mut first = true;
            Shape::for_each_arc_pt(*a, *b, bulges.get(i).copied().unwrap_or(0.0), |p| {
                if first {
                    first = false;
                    if i > 0 {
                        return;
                    }
                }
                if let Some(sp) = conv(p) {
                    if pts.last().map(|q| q.distance(sp) > 1e-3).unwrap_or(true) {
                        pts.push(sp);
                    }
                }
            });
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
        let fill_color = self.color_with_base_alpha(style, 40);
        if let Some(mesh) = geometry::fill_mesh(&pts, fill_color, false) {
            painter.add(egui::Shape::mesh(mesh));
        }
        let mut csum = egui::Vec2::ZERO;
        for p in &pts {
            csum += p.to_vec2();
        }
        let centroid = csum / pts.len() as f32;
        let area_pt2 = self.measure_area_screen(&pts);
        let centroid = egui::pos2(centroid.x, centroid.y);
        self.paint_measure_area_text(painter, page, centroid, area_pt2, label_off, style, color);
        painter.add(egui::Shape::closed_line(pts, stroke));
    }

    /// 测面积的值文字（3.5mm 字高、Arial Black）：每帧按比例尺重算，网格缓存命中时也调用。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_measure_area_text(
        &self,
        painter: &egui::Painter,
        page: usize,
        centroid: egui::Pos2,
        area_pt2: f32,
        label_off: Pt,
        style: &Style,
        color: egui::Color32,
    ) {
        let t = annotations::area_text(area_pt2, self.annot.scale.mm_per_pt, style.decimals);
        let text_color = color;
        let px = self.sheet_text_px(page);
        // label_off 存 PDF 坐标（y 向上），屏幕 y 向下，纵向取反。
        let centroid = centroid + egui::vec2(label_off.x * self.scale, -label_off.y * self.scale);
        painter.text(
            centroid,
            egui::Align2::CENTER_CENTER,
            t,
            egui::FontId::new(
                px,
                if style.text_font != TextFont::Sans {
                    self.text_family(style)
                } else {
                    egui::FontFamily::Name(std::sync::Arc::from(fonts::HEAVY_FAMILY))
                },
            ),
            text_color,
        );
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

    /// 尺寸标注（建筑制图标准）：界线距图形2mm越线2mm、尺寸线平行、45°中粗斜线、数字居中无单位（默认 mm）。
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
        color: egui::Color32,
    ) {
        let (Some(sa), Some(sb)) = (
            self.pdf_to_screen(page, a, avail),
            self.pdf_to_screen(page, b, avail),
        ) else {
            return;
        };
        let (dim_w, thin_w) = self.dim_stroke_widths(page);
        let stroke = egui::Stroke::new(dim_w, color);
        let thin = egui::Stroke::new(thin_w, color);
        let raw = sb - sa;
        let len = raw.length();
        if len < 1e-4 {
            return;
        }
        let rdir = raw / len;
        // PDF 坐标 y 向上：(-dy, dx) 转到屏幕坐标（y 向下）为 (dir.y, -dir.x)
        let pdf_n = egui::vec2(rdir.y, -rdir.x);
        // 独立尺寸标注也遵守 GB/T 50001：尺寸线距被标注线段不小于 10mm（保持原侧向）。
        let min_gap = dimstd::DIM_LINE_MIN_MM * MM_TO_PT;
        let gap = if gap.abs() < min_gap {
            min_gap.copysign(gap)
        } else {
            gap
        };
        let off = gap * self.scale;
        let da = sa + pdf_n * off;
        let db = sb + pdf_n * off;
        let ext = if off.abs() > 1e-4 {
            pdf_n * off.signum()
        } else {
            pdf_n
        };
        let px = self.sheet_text_px(page);
        let font = egui::FontId::new(px, self.text_family(style));
        let value = self.dimension_text(a.dist(&b), style);
        self.paint_dim_core(
            painter, sa, sb, da, db, ext, &value, color, stroke, thin, font,
        );
    }

    pub(crate) fn dimension_text(&self, len_pt: f32, style: &Style) -> String {
        let unit = self.annot.measure_unit;
        let mm_per_pt = self.annot.scale.mm_per_pt;
        let v = pt_to_units(mm_per_pt, unit, len_pt);
        let d = style.decimals;
        let mut t = format!("{v:.d$}", d = d as usize);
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

    pub(crate) fn paint_dimension_draft(
        &self,
        painter: &egui::Painter,
        page: usize,
        avail: egui::Rect,
        a: Pt,
        b: Pt,
        style: &Style,
        color: egui::Color32,
    ) {
        self.paint_dimension(
            painter,
            page,
            avail,
            a,
            b,
            dimstd::DIM_LINE_GAP_MM * MM_TO_PT,
            style,
            color,
        );
    }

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
        let px = self.sheet_text_px(page);
        painter.text(
            pos,
            egui::Align2::CENTER_CENTER,
            format!("{deg:.1}°"),
            egui::FontId::new(px, self.text_family(style)),
            color,
        );
    }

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
        let px = self.sheet_text_px(page);
        painter.text(
            mid,
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::new(px, self.text_family(style)),
            color,
        );
    }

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
        let px = self.sheet_text_px(page);
        painter.text(
            sp + egui::vec2(9.0, -9.0),
            egui::Align2::LEFT_BOTTOM,
            format!("X={x}  Y={y}"),
            egui::FontId::new(px, self.text_family(style)),
            color,
        );
    }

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
        if style.text_bold {
            let mut second = shape;
            second.pos += egui::vec2(0.6, 0.0);
            painter.add(second);
        }
    }

    /// 当前图幅按 GB/T 50001 推荐的标注字高（毫米）：A4/A3=3.5，A2/A1=5，A0=7。
    pub(crate) fn sheet_text_mm(&self, page: usize) -> f32 {
        self.page_dims
            .get(page)
            .map(|&(w, h)| kurisupdf::symbols::SymbolDef::gb_text_mm_for_page(w, h))
            .unwrap_or(dimstd::TEXT_MM)
    }

    /// 图幅推荐字高换算成屏幕像素（含缩放，夹在 7..96px）。
    pub(crate) fn sheet_text_px(&self, page: usize) -> f32 {
        (self.sheet_text_mm(page) * MM_TO_PT * self.scale).clamp(7.0, 96.0)
    }

    /// 尺寸标注线宽（中粗线, 细线），按图幅推荐字高的 GB 比例取屏幕像素：
    /// 只服从图幅/缩放，不随被标注图形自身的“线宽”滑竿变化。
    pub(crate) fn dim_stroke_widths(&self, page: usize) -> (f32, f32) {
        let px = self.sheet_text_px(page);
        let thick = (px * 0.14).clamp(0.9, 8.0);
        let thin = (px * 0.07).clamp(0.6, 6.0);
        (thick, thin)
    }

    pub(crate) fn font_px(&self, style: &Style) -> f32 {
        if style.screen_fixed {
            style.font_size
        } else {
            (style.font_size * self.scale).clamp(6.0, 72.0)
        }
    }
}

/// 折线沿某侧法线等距偏移 d=1 后的总长（屏幕坐标；长度与偏移距离成正比）。
fn offset_polyline_len(pts: &[egui::Pos2], side: f32) -> f32 {
    let d = 1.0f32;
    let mut segs: Vec<(egui::Pos2, egui::Pos2, egui::Vec2)> = Vec::new();
    for w in pts.windows(2) {
        let v = w[1] - w[0];
        let len = v.length();
        if len < 1e-6 {
            continue;
        }
        let dir = v / len;
        let n = egui::vec2(dir.y, -dir.x) * side;
        segs.push((w[0], w[1], n));
    }
    if segs.is_empty() {
        return 0.0;
    }
    let start = segs[0].0 + segs[0].2 * d;
    let end = segs[segs.len() - 1].1 + segs[segs.len() - 1].2 * d;
    let mut total = 0.0f32;
    let mut prev = start;
    for i in 0..segs.len().saturating_sub(1) {
        let (p0, p1, n0) = segs[i];
        let (q0, q1, n1) = segs[i + 1];
        let a = p0 + n0 * d;
        let b = q0 + n1 * d;
        let dir0 = p1 - p0;
        let dir1 = q1 - q0;
        let denom = dir0.x * dir1.y - dir0.y * dir1.x;
        let joint = if denom.abs() < 1e-4 {
            b
        } else {
            let diff = b - a;
            let t = (diff.x * dir1.y - diff.y * dir1.x) / denom;
            a + dir0 * t
        };
        total += prev.distance(joint);
        prev = joint;
    }
    total += prev.distance(end);
    total
}

/// 比较折线向两侧等距偏移后的总长，返回更长一侧（+1=屏幕左侧法线，-1=右侧）；并列时取左侧。
fn longer_offset_side(pts: &[egui::Pos2]) -> f32 {
    let left = offset_polyline_len(pts, 1.0);
    let right = offset_polyline_len(pts, -1.0);
    if right > left + 1e-4 {
        -1.0
    } else {
        1.0
    }
}
