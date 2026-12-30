//! 页面坐标向量网格缓存（R4-2 + R4-11）。
//!
//! 填充与描边在「页面局部像素坐标」（未叠视图旋转、未叠平移、已乘缩放、原点在页面左上角）
//! 里预先用 egui 的 Tessellator 三角化一次（保留羽化 AA），每帧只做视图 90° 旋转 + 平移
//! 写回顶点，不再每帧 lyon 三角化 / 重新描边。几何、样式、缩放、像素密度变了才重建。

use crate::{
    cloud_bump, cloud_path, dash_param, dash_segments, dedup_pos, ellipse_pts, rect_pts,
    rect_pts_closed, PdfApp,
};
use eframe::egui;
use kurisupdf::annotations::{AnchorStyle, BlendMode, LineStyle, Pt, Shape, Style, TextMarkKind};
use kurisupdf::geometry;

/// 每个标注 id 一条缓存；页面平移/缩放/标准 90° 视图旋转都不需要重建。
#[derive(Default)]
pub(crate) struct ShapeMeshCache {
    entries: std::collections::HashMap<u64, CachedMesh>,
    /// 实际重建次数（测试与观测用：命中缓存时不增长）。
    pub(crate) builds: u32,
}

struct CachedMesh {
    page: usize,
    /// 页面尺寸（PDF 点）位模式；局部 y 翻转依赖页高。
    dims_bits: (u32, u32),
    /// 已烘焙旋转/样式的形状（原始形状 + rot 的结果）。
    shape: Shape,
    style: Style,
    scale_bits: u32,
    ppp_bits: u32,
    feather: (bool, u32),
    /// 本地像素坐标系里的三角网格（含羽化）。
    meshes: Vec<egui::Mesh>,
    /// 测面积：本地质心与面积（pt²），文字每帧按比例尺重算。
    measure: Option<(egui::Pos2, f32)>,
}

impl ShapeMeshCache {
    pub(crate) fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        self.entries.retain(|id, _| keep(*id));
        // 极端情况下（大量临时 id 不走 store 清理）兜底截断
        if self.entries.len() > 4096 {
            self.entries.clear();
        }
    }

    #[allow(dead_code)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// 这些形状只有矢量几何（无文字/图片/正片叠底），可整体走缓存。
pub(crate) fn cacheable_shape(shape: &Shape, style: &Style) -> bool {
    if style.fill.is_some()
        && (style.fill_blend == BlendMode::Multiply || style.blend == BlendMode::Multiply)
    {
        return false;
    }
    match shape {
        Shape::Rect { .. }
        | Shape::Ellipse { .. }
        | Shape::Freehand { .. }
        | Shape::TextMark { .. }
        | Shape::MeasureArea { .. } => true,
        Shape::Line { .. } | Shape::Arrow { .. } | Shape::Polyline { .. } | Shape::Polygon { .. } => {
            !style.show_measure
        }
        _ => false,
    }
}

fn push_dashed(
    out: &mut Vec<egui::Shape>,
    pts: &[egui::Pos2],
    stroke: egui::Stroke,
    dash: (f32, f32),
) {
    const MAX_DASH_SEGMENTS: usize = 600;
    let segs = dash_segments(pts, dash, MAX_DASH_SEGMENTS);
    let done = segs.len() >= MAX_DASH_SEGMENTS;
    for s in &segs {
        out.push(egui::Shape::line_segment(*s, stroke));
    }
    if done {
        if let Some(last) = pts.last() {
            let tail_start = segs.last().map(|s| s[1]).unwrap_or(*last);
            if tail_start.distance(*last) > 0.5 {
                out.push(egui::Shape::line_segment([tail_start, *last], stroke));
            }
        }
    }
}

fn push_path(
    out: &mut Vec<egui::Shape>,
    pts: Vec<egui::Pos2>,
    closed: bool,
    stroke: egui::Stroke,
    dash: Option<(f32, f32)>,
) {
    if pts.len() < 2 {
        return;
    }
    if let Some((on, off)) = dash {
        let mut v = pts.clone();
        if closed {
            v.push(pts[0]);
        }
        push_dashed(out, &v, stroke, (on, off));
    } else if closed {
        out.push(egui::Shape::closed_line(pts, stroke));
    } else {
        out.push(egui::Shape::line(pts, stroke));
    }
}

fn push_fill(
    out: &mut Vec<egui::Shape>,
    poly: &[egui::Pos2],
    color: egui::Color32,
    even_odd: bool,
) {
    if let Some(mesh) = geometry::fill_mesh(poly, color, even_odd) {
        out.push(egui::Shape::mesh(mesh));
    }
}

fn push_arrow_head(
    out: &mut Vec<egui::Shape>,
    from: egui::Pos2,
    to: egui::Pos2,
    stroke: egui::Stroke,
) {
    let dir = to - from;
    let len = dir.length();
    if len < 1e-3 {
        return;
    }
    let unit = dir / len;
    let perp = egui::vec2(-unit.y, unit.x);
    let head = (len * 0.18).clamp(6.0, 18.0);
    let p1 = to - unit * head + perp * head * 0.5;
    let p2 = to - unit * head - perp * head * 0.5;
    out.push(egui::Shape::line_segment([p1, to], stroke));
    out.push(egui::Shape::line_segment([p2, to], stroke));
}

fn push_endpoint_marker(
    out: &mut Vec<egui::Shape>,
    from: egui::Pos2,
    to: egui::Pos2,
    kind: AnchorStyle,
    stroke: egui::Stroke,
) {
    let r = (stroke.width * 1.6).max(2.5);
    match kind {
        AnchorStyle::None => {}
        AnchorStyle::Dot => out.push(egui::Shape::circle_filled(to, r, stroke.color)),
        AnchorStyle::Square => out.push(egui::Shape::rect_filled(
            egui::Rect::from_center_size(to, egui::vec2(r * 2.0, r * 2.0)),
            0.0,
            stroke.color,
        )),
        AnchorStyle::Arrow => push_arrow_head(out, from, to, stroke),
    }
}

fn push_line_endpoints(
    out: &mut Vec<egui::Shape>,
    pts: &[egui::Pos2],
    start: AnchorStyle,
    end: AnchorStyle,
    stroke: egui::Stroke,
) {
    if pts.len() < 2 {
        return;
    }
    let n = pts.len();
    push_endpoint_marker(out, pts[1], pts[0], start, stroke);
    push_endpoint_marker(out, pts[n - 2], pts[n - 1], end, stroke);
}

impl PdfApp {
    /// 页面局部像素坐标：`(x * s, (h_pt - y) * s)`（与 `rot_in_page` 的输入一致）。
    fn local_pos(&self, pt: Pt, h_pt: f32) -> egui::Pos2 {
        let s = self.scale;
        egui::pos2(pt.x * s, (h_pt - pt.y) * s)
    }

    /// 在页面局部像素坐标里构造矢量形状（不碰屏幕坐标、不画文字）。
    /// 测面积另返回 (本地质心, 面积 pt²)，供文字层使用。
    fn build_local_shapes(
        &self,
        shape: &Shape,
        style: &Style,
        h_pt: f32,
    ) -> (Vec<egui::Shape>, Option<(egui::Pos2, f32)>) {
        let s = self.scale;
        let loc = |p: Pt| self.local_pos(p, h_pt);
        let color = self.stroke_color(style);
        let w = if style.screen_fixed {
            style.width
        } else {
            (style.width * s).clamp(0.5, 24.0)
        };
        let stroke = egui::Stroke::new(w, color);
        let dash = dash_param(style.line_style, w);
        let fill_color = self.fill_color(style);
        let even_odd = style.fill_even_odd;
        let mut out: Vec<egui::Shape> = Vec::new();
        let mut measure: Option<(egui::Pos2, f32)> = None;

        match shape {
            Shape::Rect { a, b } => {
                let sa = loc(*a);
                let sb = loc(*b);
                let rect = egui::Rect::from_two_pos(sa, sb);
                let corners = rect_pts_closed(rect);
                if style.line_style == LineStyle::Cloud {
                    let pts = cloud_path(&corners, cloud_bump(s, style));
                    if let Some(fc) = fill_color {
                        push_fill(&mut out, &corners, fc, even_odd);
                    }
                    push_path(&mut out, pts, true, stroke, dash);
                } else {
                    let rp = rect_pts(rect);
                    if let Some(fc) = fill_color {
                        push_fill(&mut out, &rp, fc, even_odd);
                    }
                    push_path(&mut out, rp, true, stroke, dash);
                }
            }
            Shape::Ellipse { a, b } => {
                let sa = loc(*a);
                let sb = loc(*b);
                let rect = egui::Rect::from_two_pos(sa, sb);
                let pts = ellipse_pts(rect, 64);
                if let Some(fc) = fill_color {
                    push_fill(&mut out, &pts, fc, even_odd);
                }
                push_path(&mut out, pts, true, stroke, dash);
            }
            Shape::Line { a, b, bulge } => {
                let mut pts: Vec<egui::Pos2> = Vec::with_capacity(Shape::ARC_SAMPLES + 1);
                Shape::for_each_arc_pt(*a, *b, *bulge, |p| pts.push(loc(p)));
                push_path(&mut out, pts, false, stroke, dash);
            }
            Shape::Arrow { a, b, bulge, start_anchor, end_anchor } => {
                let mut pts: Vec<egui::Pos2> = Vec::with_capacity(Shape::ARC_SAMPLES + 1);
                Shape::for_each_arc_pt(*a, *b, *bulge, |p| pts.push(loc(p)));
                let pts = dedup_pos(pts);
                push_path(&mut out, pts.clone(), false, stroke, dash);
                push_line_endpoints(&mut out, &pts, *start_anchor, *end_anchor, stroke);
            }
            Shape::Polyline { start_anchor, end_anchor, .. } => {
                let mut pts: Vec<egui::Pos2> = Vec::new();
                for i in 0..shape.edge_count() {
                    if let Some((a, b, bulge)) = shape.edge(i) {
                        Shape::for_each_arc_pt(a, b, bulge, |p| pts.push(loc(p)));
                    }
                }
                let pts = dedup_pos(pts);
                push_path(&mut out, pts.clone(), false, stroke, dash);
                push_line_endpoints(&mut out, &pts, *start_anchor, *end_anchor, stroke);
            }
            Shape::Polygon { .. } => {
                if let Some(fc) = fill_color {
                    let outline: Vec<egui::Pos2> = shape
                        .outline_points()
                        .iter()
                        .map(|p| loc(*p))
                        .collect();
                    push_fill(&mut out, &outline, fc, even_odd);
                }
                let mut pts: Vec<egui::Pos2> = Vec::new();
                for i in 0..shape.edge_count() {
                    if let Some((a, b, bulge)) = shape.edge(i) {
                        Shape::for_each_arc_pt(a, b, bulge, |p| pts.push(loc(p)));
                    }
                }
                if style.line_style == LineStyle::Cloud {
                    let bump = cloud_bump(s, style);
                    push_path(&mut out, cloud_path(&dedup_pos(pts), bump), true, stroke, dash);
                } else {
                    push_path(&mut out, dedup_pos(pts), true, stroke, dash);
                }
            }
            Shape::Freehand { points } => {
                let pts: Vec<egui::Pos2> = points.iter().map(|p| loc(*p)).collect();
                push_path(&mut out, pts, false, stroke, dash);
            }
            Shape::TextMark { kind, rects } => {
                for (a, b) in rects {
                    let r = egui::Rect::from_two_pos(loc(*a), loc(*b));
                    match kind {
                        TextMarkKind::Highlight => {
                            let c = self.color_with_base_alpha(style, 110);
                            out.push(egui::Shape::rect_filled(r, 0.0, c));
                        }
                        TextMarkKind::Strikeout => {
                            let y = r.center().y;
                            out.push(egui::Shape::line_segment(
                                [egui::pos2(r.min.x, y), egui::pos2(r.max.x, y)],
                                egui::Stroke::new((w * 1.4).max(1.0), color),
                            ));
                        }
                    }
                }
            }
            Shape::MeasureArea { points, bulges } => {
                let n = points.len();
                let mut pts: Vec<egui::Pos2> = Vec::new();
                for i in 0..n {
                    let a = &points[i];
                    let b = &points[(i + 1) % n];
                    let mut first = true;
                    Shape::for_each_arc_pt(*a, *b, bulges.get(i).copied().unwrap_or(0.0), |p| {
                        if first {
                            first = false;
                            if i > 0 {
                                return;
                            }
                        }
                        let sp = loc(p);
                        if pts.last().map(|q| q.distance(sp) > 1e-3).unwrap_or(true) {
                            pts.push(sp);
                        }
                    });
                }
                if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
                    if first.distance(*last) < 1e-3 {
                        pts.pop();
                    }
                }
                if pts.len() < 3 {
                    return (out, None);
                }
                let stroke_m = egui::Stroke::new((style.width * s).clamp(0.5, 24.0), color);
                let fill_m = self.color_with_base_alpha(style, 40);
                if let Some(mesh) = geometry::fill_mesh(&pts, fill_m, false) {
                    out.push(egui::Shape::mesh(mesh));
                }
                let mut csum = egui::Vec2::ZERO;
                for p in &pts {
                    csum += p.to_vec2();
                }
                let centroid = egui::pos2(csum.x / pts.len() as f32, csum.y / pts.len() as f32);
                let mut area = 0.0f32;
                for i in 0..pts.len() {
                    let p = pts[i];
                    let q = pts[(i + 1) % pts.len()];
                    area += p.x * q.y - q.x * p.y;
                }
                let area_pt2 = area.abs() * 0.5 / (s * s).max(1e-6);
                out.push(egui::Shape::closed_line(pts, stroke_m));
                measure = Some((centroid, area_pt2));
            }
            _ => {}
        }
        (out, measure)
    }

    /// 命中缓存就只做旋转变换 + 平移提交；未命中则在页面局部坐标里重建一次网格并存入。
    /// 返回 false 表示当前页还没有屏幕原点（调用方走原路径/不画）。
    pub(crate) fn paint_cached_vector(
        &self,
        painter: &egui::Painter,
        avail: egui::Rect,
        page: usize,
        shape: &Shape,
        style: &Style,
        label_off: Pt,
        cache_id: u64,
    ) -> bool {
        let Some(origin) = self.page_origin(page, avail) else {
            return false;
        };
        let Some((w_pt, h_pt)) = self.page_dims.get(page).copied() else {
            return false;
        };
        let ctx = painter.ctx();
        let ppp = ctx.pixels_per_point();
        let opts = ctx.tessellation_options(|o| *o);
        let feather = (opts.feathering, opts.feathering_size_in_pixels.to_bits());
        let dims_bits = (w_pt.to_bits(), h_pt.to_bits());
        let scale_bits = self.scale.to_bits();
        let mut cache = self.mesh_cache.borrow_mut();
        let hit = cache
            .entries
            .get(&cache_id)
            .map(|e| {
                e.page == page
                    && e.dims_bits == dims_bits
                    && e.scale_bits == scale_bits
                    && e.ppp_bits == ppp.to_bits()
                    && e.feather == feather
                    && e.shape == *shape
                    && e.style == *style
            })
            .unwrap_or(false);
        if !hit {
            let (local, measure) = self.build_local_shapes(shape, style, h_pt);
            // 关闭像素网格对齐：否则三角化依赖绝对屏幕坐标，平移后会跳；羽化 AA 保留。
            let mut opts = opts;
            opts.round_line_segments_to_pixels = false;
            opts.round_rects_to_pixels = false;
            opts.parallel_tessellation = false;
            opts.prerasterized_discs = false;
            let mut tess = egui::epaint::Tessellator::new(ppp, opts, [0, 0], Vec::new());
            let clipped: Vec<egui::epaint::ClippedShape> = local
                .into_iter()
                .map(|s| egui::epaint::ClippedShape::new(egui::Rect::EVERYTHING, s))
                .collect();
            let prims = tess.tessellate_shapes(clipped);
            let mut meshes = Vec::new();
            for p in prims {
                if let egui::epaint::Primitive::Mesh(m) = p.primitive {
                    if !m.indices.is_empty() {
                        meshes.push(m);
                    }
                }
            }
            cache.builds += 1;
            cache.entries.insert(
                cache_id,
                CachedMesh {
                    page,
                    dims_bits,
                    shape: shape.clone(),
                    style: style.clone(),
                    scale_bits,
                    ppp_bits: ppp.to_bits(),
                    feather,
                    meshes,
                    measure,
                },
            );
        }
        let Some(entry) = cache.entries.get(&cache_id) else {
            return false;
        };
        let size = egui::vec2(w_pt * self.scale, h_pt * self.scale);
        for m in &entry.meshes {
            let mut out = egui::Mesh::with_texture(m.texture_id);
            out.vertices.reserve(m.vertices.len());
            for v in &m.vertices {
                let local = crate::rot_in_page(size, self.rotation, v.pos);
                out.vertices.push(egui::epaint::Vertex {
                    pos: origin + local.to_vec2(),
                    uv: v.uv,
                    color: v.color,
                });
            }
            out.indices = m.indices.clone();
            painter.add(egui::Shape::mesh(out));
        }
        if let Some((c_local, area_pt2)) = entry.measure {
            let centroid = origin + crate::rot_in_page(size, self.rotation, c_local).to_vec2();
            self.paint_measure_area_text(
                painter,
                self.page_index,
                centroid,
                area_pt2,
                label_off,
                style,
                self.stroke_color(style),
            );
        }
        true
    }
}
