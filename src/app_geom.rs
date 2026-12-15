//! 纯几何/绘制辅助与手型光标（11.7 第十二批搬出；经根部 `pub(crate) use` 重导出）。

use eframe::egui;
use kurisupdf::annotations::{LineStyle, Pt, Shape, Style, Tool};

/// 手型工具的自定义光标位图（Photoshop 风格：张开手掌 / 握拳）。
///
/// 系统光标里没有「张开的手」，winit 还会把 Grab 映射成四向箭头，
/// 所以这里内嵌 PNG，用 egui 的自定义光标通道显示。
pub(crate) struct HandCursors {
    /// 32px：100% 缩放
    pub(crate) open_32: egui::CustomCursorImage,
    pub(crate) closed_32: egui::CustomCursorImage,
    /// 48px：高 DPI
    pub(crate) open_48: egui::CustomCursorImage,
    pub(crate) closed_48: egui::CustomCursorImage,
}

impl HandCursors {
    pub(crate) fn load() -> Self {
        Self {
            open_32: cursor_image(include_bytes!("../assets/hand_open_32.png")),
            closed_32: cursor_image(include_bytes!("../assets/hand_closed_32.png")),
            open_48: cursor_image(include_bytes!("../assets/hand_open_48.png")),
            closed_48: cursor_image(include_bytes!("../assets/hand_closed_48.png")),
        }
    }

    /// 按 DPI 和按下状态取对应位图。
    pub(crate) fn pick(&self, pixels_per_point: f32, down: bool) -> egui::CustomCursorImage {
        let hi = pixels_per_point > 1.25;
        match (hi, down) {
            (false, false) => self.open_32.clone(),
            (false, true) => self.closed_32.clone(),
            (true, false) => self.open_48.clone(),
            (true, true) => self.closed_48.clone(),
        }
    }
}

/// 把内嵌 PNG 转成 egui 的自定义光标（热点放在手掌中心）。
pub(crate) fn cursor_image(png: &[u8]) -> egui::CustomCursorImage {
    let img = image::load_from_memory(png)
        .expect("内嵌光标位图损坏")
        .to_rgba8();
    let (w, h) = img.dimensions();
    egui::CustomCursorImage {
        rgba: std::sync::Arc::from(img.into_raw().into_boxed_slice()),
        size: [w as u16, h as u16],
        // 手掌中心：约 (52%, 62%)
        hotspot: [
            (w as f32 * 0.52).round() as u16,
            (h as f32 * 0.62).round() as u16,
        ],
    }
}

/// 属性条的标称宽度。
pub(crate) const PROPS_W: f32 = 238.0;
/// 拾色器弹层大约需要的高度，属性条要给它留出空间。
pub(crate) const PICKER_ROOM: f32 = 420.0;

/// 计算属性条该放在哪里：不压住图形、不出窗口，并尽量给拾色器留出下方空间。
/// 返回 (选择的方位, 位置)，方位 0上 1右 2左 3下，用于下次防抖。
pub(crate) fn place_panel(
    viewport: egui::Rect,
    shape_rect: egui::Rect,
    size: egui::Vec2,
    slot: usize,
) -> (usize, egui::Pos2) {
    let gap = 10.0;
    let candidates = [
        egui::pos2(shape_rect.left(), shape_rect.top() - size.y - gap),
        egui::pos2(shape_rect.right() + gap, shape_rect.top()),
        egui::pos2(shape_rect.left() - size.x - gap, shape_rect.top()),
        egui::pos2(shape_rect.left(), shape_rect.bottom() + gap),
    ];
    let inside = |p: egui::Pos2| viewport.contains_rect(egui::Rect::from_min_size(p, size));
    let clear = |p: egui::Pos2| !egui::Rect::from_min_size(p, size).intersects(shape_rect);
    let room_below = |p: egui::Pos2| p.y + size.y + PICKER_ROOM <= viewport.bottom();

    // 1) 不压图形、不出窗口、还给拾色器留够下方空间
    for k in 0..4 {
        let i = (slot + k) % 4;
        if inside(candidates[i]) && clear(candidates[i]) && room_below(candidates[i]) {
            return (i, candidates[i]);
        }
    }
    // 2) 只要求不压图形、不出窗口
    for k in 0..4 {
        let i = (slot + k) % 4;
        if inside(candidates[i]) && clear(candidates[i]) {
            return (i, candidates[i]);
        }
    }
    // 3) 兜底：夹进窗口（图形几乎铺满时允许重叠）
    let p = candidates[0];
    let max_y = (viewport.bottom() - size.y - 6.0).max(viewport.top() + 6.0);
    let max_x = (viewport.right() - size.x - 6.0).max(viewport.left() + 6.0);
    (
        0,
        egui::pos2(
            p.x.clamp(viewport.left() + 6.0, max_x),
            p.y.clamp(viewport.top() + 6.0, max_y),
        ),
    )
}

/// 各模式的鼠标光标：标注=箭头/十字，手型=手（拖动时抓握），选字=I 形。
pub(crate) fn mode_cursor(tool: Tool, _down: bool) -> egui::CursorIcon {
    match tool {
        // Windows 上 winit 把 Grab/Grabbing 映射成 IDC_SIZEALL（四向箭头，像个罗盘），
        // 所以在 Windows 用 Pointer（IDC_HAND，手形）才是真正的"手"。
        Tool::Hand => egui::CursorIcon::PointingHand,
        Tool::TextSelect => egui::CursorIcon::Text,
        Tool::Select => egui::CursorIcon::Default,
        _ => egui::CursorIcon::Crosshair,
    }
}

/// 页面内坐标的旋转（原点在页面左上角，y 向下）。
///
/// `size` 是**未旋转**的页面尺寸（像素或点都行）；`rotation` 取 0/90/180/270，
/// 表示把页面顺时针转多少度显示。返回值仍在"转后"的页面框内。
pub(crate) fn rot_in_page(size: egui::Vec2, rotation: u16, p: egui::Pos2) -> egui::Pos2 {
    match rotation % 360 {
        90 => egui::pos2(size.y - p.y, p.x),
        180 => egui::pos2(size.x - p.x, size.y - p.y),
        270 => egui::pos2(p.y, size.x - p.x),
        _ => p,
    }
}

/// `rot_in_page` 的逆运算。
pub(crate) fn unrot_in_page(size: egui::Vec2, rotation: u16, p: egui::Pos2) -> egui::Pos2 {
    match rotation % 360 {
        90 => egui::pos2(p.y, size.y - p.x),
        180 => egui::pos2(size.x - p.x, size.y - p.y),
        270 => egui::pos2(size.x - p.y, p.x),
        _ => p,
    }
}

/// 指针是否落在浮动窗（属性面板 / 文字编辑）上。
///
/// 只有这两个窗会挡住画布；画布本身绝不能被算成「在 UI 上」。
pub(crate) fn over_floating(rects: &[Option<egui::Rect>], pos: Option<egui::Pos2>) -> bool {
    let Some(pos) = pos else { return false };
    rects
        .iter()
        .flatten()
        .any(|r| r.contains(pos))
}

/// 标注类型的中文名（用于属性窗标题）。
pub(crate) fn shape_kind_label(shape: &Shape) -> &'static str {
    kurisupdf::annotations::shape_label(shape)
}

pub(crate) fn translate_shape(shape: &mut Shape, dx: f32, dy: f32) {
    let mv = |p: &mut Pt| {
        p.x += dx;
        p.y += dy;
    };
    match shape {
        Shape::Rect { a, b }
        | Shape::Ellipse { a, b }
        | Shape::Line { a, b, .. }
        | Shape::Arrow { a, b, .. }
        | Shape::Symbol { a, b, .. }
        | Shape::Image { a, b, .. } => {
            mv(a);
            mv(b);
        }
        Shape::Polyline { points, .. }
        | Shape::Polygon { points, .. }
        | Shape::Freehand { points } => {
            for p in points.iter_mut() {
                mv(p);
            }
        }
        Shape::Label { pos, anchor, .. } => {
            mv(pos);
            mv(anchor);
        }
        Shape::Text { pos, .. } => mv(pos),
        Shape::TextMark { rects, .. } => {
            for (a, b) in rects.iter_mut() {
                mv(a);
                mv(b);
            }
        }
        Shape::MeasureLen { points }
        | Shape::MeasureArea { points, .. } => {
            for p in points.iter_mut() {
                mv(p);
            }
        }
        Shape::Dimension { a, b, .. } => {
            mv(a);
            mv(b);
        }
        Shape::Angle { a, b, c } => {
            mv(a);
            mv(b);
            mv(c);
        }
        Shape::Stamp { a, b, .. } => {
            mv(a);
            mv(b);
        }
        Shape::Radius { center, on } => {
            mv(center);
            mv(on);
        }
        Shape::Coord { p } => mv(p),
    }
}

/// 判断形状是否退化（太小，不值得保留）。
pub(crate) fn is_degenerate(shape: &Shape) -> bool {
    match shape {
        Shape::Rect { a, b }
        | Shape::Ellipse { a, b }
        | Shape::Line { a, b, .. }
        | Shape::Arrow { a, b, .. }
        | Shape::Symbol { a, b, .. }
        | Shape::Image { a, b, .. }
        => (a.x - b.x).abs() < 1.5 && (a.y - b.y).abs() < 1.5,
        Shape::Polyline { points, .. } => points.len() < 2,
        Shape::Polygon { points, .. } => points.len() < 3,
        Shape::Freehand { points } => points.len() < 2,
        Shape::Label { .. } | Shape::Text { .. } => false,
        Shape::MeasureLen { points } => points.len() < 2,
        Shape::MeasureArea { points, .. } => points.len() < 3,
        Shape::Dimension { a, b, .. } => a.dist(b) < 1.5,
        Shape::Angle { a, b, c } => a.dist(b) < 1.5 || b.dist(c) < 1.5,
        Shape::Radius { center, on } => center.dist(on) < 1.5,
        Shape::Coord { .. } => false,
        Shape::Stamp { a, b, .. } => (a.x - b.x).abs() < 8.0 || (a.y - b.y).abs() < 6.0,
        // 文字标记只要有一行就算有效
        Shape::TextMark { rects, .. } => rects.is_empty(),
    }
}

/// 矩形四个角点（闭合）。
pub(crate) fn rect_pts(r: egui::Rect) -> Vec<egui::Pos2> {
    vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// 椭圆采样点。
pub(crate) fn ellipse_pts(rect: egui::Rect, n: usize) -> Vec<egui::Pos2> {
    let c = rect.center();
    let r = rect.size() * 0.5;
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            egui::pos2(c.x + r.x * t.cos(), c.y + r.y * t.sin())
        })
        .collect()
}

/// 云线浪的半径（屏幕像素）。
pub(crate) fn cloud_bump(scale: f32, style: &Style) -> f32 {
    (10.0 * scale * style.cloud_scale).clamp(5.0, 160.0)
}

/// 闭合矩形四角（不重复首点）。
pub(crate) fn rect_pts_closed(r: egui::Rect) -> Vec<egui::Pos2> {
    vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// 把任意闭合折线变成"修订云线"：每条边等分，每段向外画一个半圆浪。
/// 向外 = 远离图形重心。
pub(crate) fn cloud_path(points: &[egui::Pos2], bump: f32) -> Vec<egui::Pos2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let bump = bump.max(3.0);
    let n = points.len();
    let mut center = egui::Vec2::ZERO;
    for p in points {
        center += p.to_vec2();
    }
    center /= n as f32;
    let center = egui::pos2(center.x, center.y);

    let mut out = Vec::new();
    for i in 0..n {
        let p0 = points[i];
        let p1 = points[(i + 1) % n];
        let chord = p1 - p0;
        let seg = chord.length();
        if seg < 1e-3 {
            continue;
        }
        let dir = chord / seg;
        let mid = p0.lerp(p1, 0.5);
        let mut nrm = egui::vec2(-dir.y, dir.x);
        if nrm.dot(mid - center) < 0.0 {
            nrm = -nrm;
        }
        // 每段一个半圆：段长约 2×半径
        let steps = (seg / (bump * 2.0)).round().max(1.0) as usize;
        let arc_pts = 8;
        for k in 0..steps {
            let t0 = k as f32 / steps as f32;
            let t1 = (k + 1) as f32 / steps as f32;
            let a = p0 + chord * t0;
            let b = p0 + chord * t1;
            let c = a.lerp(b, 0.5);
            let r = (b - a).length() * 0.5;
            for s in 0..arc_pts {
                let ang = std::f32::consts::PI * (s as f32 / arc_pts as f32);
                out.push(egui::pos2(
                    c.x - dir.x * r * ang.cos() + nrm.x * r * ang.sin(),
                    c.y - dir.y * r * ang.cos() + nrm.y * r * ang.sin(),
                ));
            }
        }
    }
    out
}


/// 标签引线（屏幕坐标）：`[框上引脚, 肘点, 落点]`。
///
/// 引脚固定在文字框**某条边的中点**（按落点在哪一侧选边）；从引脚沿该边的外法向
/// 走一段"肩"（横平竖直），再由肘点斜着指向落点。制图里的引线就是这么画的：
/// 和文字框接触的那一段永远平行于坐标轴，而且接在边中间，不会像原来那样
/// 沿着边上下滑动。
pub(crate) fn label_leader(r: egui::Rect, target: egui::Pos2, shoulder: f32) -> Vec<egui::Pos2> {
    let d = target - r.center();
    let horizontal = d.x.abs() > d.y.abs();
    let (pin, normal) = if horizontal {
        let right = d.x >= 0.0;
        (
            egui::pos2(if right { r.right() } else { r.left() }, r.center().y),
            egui::vec2(if right { 1.0 } else { -1.0 }, 0.0),
        )
    } else {
        let down = d.y >= 0.0;
        (
            egui::pos2(r.center().x, if down { r.bottom() } else { r.top() }),
            egui::vec2(0.0, if down { 1.0 } else { -1.0 }),
        )
    };
    let elbow = pin + normal * shoulder.max(1.0);
    vec![pin, elbow, target]
}


/// 计算虚线在屏幕上的 (实线段, 间隔) 像素长度。
///
/// 关键：间隔按屏幕像素算并夹紧，绝不随线宽/缩放成比例缩小。
/// 否则线宽 0.5、缩放 0.2 时间隔会小到 0.4px，一条长线要画几十万个小段，
/// 每帧重算重绘会把 UI 卡死。
pub(crate) fn dash_param(line_style: LineStyle, width_px: f32) -> Option<(f32, f32)> {
    let (on, off) = line_style.dash_pattern()?;
    let unit = width_px.max(1.0).clamp(1.0, 4.0);
    Some((
        (on * unit).clamp(2.0, 24.0),
        (off * unit).clamp(2.0, 24.0),
    ))
}

/// 把折线按虚线样式切成线段（纯函数，便于测试）。
///
/// 为了避免极端参数（间隔极小、线段极长）产生海量小段把 UI 卡死，
/// 设有硬性最小周期与总段数预算：预算用尽后剩余部分不再细分，
/// 由调用方按实线补画。
pub(crate) fn dash_segments(pts: &[egui::Pos2], dash: (f32, f32), budget: usize) -> Vec<[egui::Pos2; 2]> {
    let on = dash.0.max(1.0) as f64;
    let off = dash.1.max(1.0) as f64;
    let period = (on + off).max(3.0);
    let mut segs: Vec<[egui::Pos2; 2]> = Vec::new();
    // 累计弧长始终折回一个周期内，避免长折线累计到很大后 f32 精度不够、
    // 步进量小于该数量级的最小间隔而“原地踏步”造成死循环。
    let mut acc: f64 = 0.0;
    for w in pts.windows(2) {
        let (p0, p1) = (w[0], w[1]);
        let d = p1 - p0;
        let seg = d.length() as f64;
        if seg < 1e-4 {
            continue;
        }
        let dirx = d.x as f64 / seg;
        let diry = d.y as f64 / seg;
        let mut t = 0.0f64;
        // 硬性迭代上限：每像素最多推进一次，彻底杜绝任何浮点不前进的死循环
        let max_iter = seg as usize + 4;
        let mut iter = 0usize;
        while t < seg && segs.len() < budget && iter < max_iter {
            iter += 1;
            let phase = acc % period;
            let step = if phase < on {
                let draw = (on - phase).min(seg - t);
                let a = egui::pos2(
                    (p0.x as f64 + dirx * t) as f32,
                    (p0.y as f64 + diry * t) as f32,
                );
                let b = egui::pos2(
                    (p0.x as f64 + dirx * (t + draw)) as f32,
                    (p0.y as f64 + diry * (t + draw)) as f32,
                );
                segs.push([a, b]);
                draw
            } else {
                (period - phase).min(seg - t)
            };
            let step = step.max(f64::MIN_POSITIVE);
            t += step;
            acc = (acc + step) % period;
        }
        if segs.len() >= budget {
            break;
        }
    }
    segs
}

/// 按虚线样式绘制折线：先切成线段，超出预算则把剩余部分画成实线。
pub(crate) fn paint_dashed(
    painter: &egui::Painter,
    pts: Vec<egui::Pos2>,
    width: f32,
    color: egui::Color32,
    dash: (f32, f32),
) {
    const MAX_DASH_SEGMENTS: usize = 600;
    let stroke = egui::Stroke::new(width, color);
    let segs = dash_segments(&pts, dash, MAX_DASH_SEGMENTS);
    let done = segs.len() >= MAX_DASH_SEGMENTS;
    for s in &segs {
        painter.line_segment(*s, stroke);
    }
    if done {
        // 预算用尽：从最后一段的终点到折线末尾补一条实线
        if let Some(last) = pts.last() {
            let tail_start = segs.last().map(|s| s[1]).unwrap_or(*last);
            if tail_start.distance(*last) > 0.5 {
                painter.line_segment([tail_start, *last], stroke);
            }
        }
    }
}

/// 去掉相邻重复点（逐边采样拼接时会重复端点）。
pub(crate) fn dedup_pos(pts: Vec<egui::Pos2>) -> Vec<egui::Pos2> {
    let mut out: Vec<egui::Pos2> = Vec::with_capacity(pts.len());
    for p in pts {
        if out
            .last()
            .map(|q| (q.x - p.x).abs() > 0.01 || (q.y - p.y).abs() > 0.01)
            .unwrap_or(true)
        {
            out.push(p);
        }
    }
    out
}

/// 画箭头头部。
pub(crate) fn paint_arrow_head(
    painter: &egui::Painter,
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
    painter.line_segment([p1, to], stroke);
    painter.line_segment([p2, to], stroke);
}


/// 横条是否首尾相接盖满整页高度（流式收齐校验）。
pub(crate) fn strips_cover(strips: &[crate::doc_state::StripTex], height: i32) -> bool {
    let mut y = 0i32;
    for s in strips {
        if s.y > y {
            return false;
        }
        if s.y + s.h > y {
            y = s.y + s.h;
        }
    }
    y >= height
}

