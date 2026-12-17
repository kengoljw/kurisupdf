use super::*;

/// 包围盒累加器：边采样边取最小/最大，省掉「先收集成 Vec 再扫一遍」的两份开销。
struct BoxAcc {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    any: bool,
}

impl BoxAcc {
    fn new() -> Self {
        Self {
            min_x: f32::INFINITY,
            min_y: f32::INFINITY,
            max_x: f32::NEG_INFINITY,
            max_y: f32::NEG_INFINITY,
            any: false,
        }
    }

    #[inline]
    fn add(&mut self, p: Pt) {
        self.any = true;
        self.min_x = self.min_x.min(p.x);
        self.min_y = self.min_y.min(p.y);
        self.max_x = self.max_x.max(p.x);
        self.max_y = self.max_y.max(p.y);
    }

    fn is_empty(&self) -> bool {
        !self.any
    }

    fn get(&self) -> (Pt, Pt) {
        if !self.any {
            return (Pt::new(0.0, 0.0), Pt::new(0.0, 0.0));
        }
        (
            Pt::new(self.min_x, self.min_y),
            Pt::new(self.max_x, self.max_y),
        )
    }
}

impl Shape {
    /// 测面积形状。
    pub fn measure_area(points: Vec<Pt>) -> Self {
        let n = points.len();
        Shape::MeasureArea {
            points,
            bulges: vec![0.0; n],
        }
    }

    /// 文字标记形状。
    pub fn text_mark(kind: TextMarkKind, rects: Vec<(Pt, Pt)>) -> Self {
        Shape::TextMark { kind, rects }
    }

    /// 每行文字的矩形（只有文字标记有）。
    pub fn mark_rects(&self) -> &[(Pt, Pt)] {
        match self {
            Shape::TextMark { rects, .. } => rects,
            _ => &[],
        }
    }

    /// 测量类形状（测长/测面/尺寸），显示值随比例尺实时重算。
    pub fn is_measure(&self) -> bool {
        matches!(
            self,
            Shape::MeasureLen { .. }
                | Shape::MeasureArea { .. }
                | Shape::Dimension { .. }
                | Shape::Angle { .. }
                | Shape::Radius { .. }
                | Shape::Coord { .. }
        )
    }

    /// 测量总长（点）。
    pub fn measure_length(&self) -> f32 {
        match self {
            Shape::MeasureLen { points } => {
                let mut t = 0.0f32;
                for w in points.windows(2) {
                    t += w[0].dist(&w[1]);
                }
                t
            }
            Shape::Dimension { a, b, .. } => a.dist(b),
            _ => 0.0,
        }
    }

    /// 测量面积（点²），多边形含弧线边（按采样轮廓）。
    pub fn measure_area_value(&self) -> f32 {
        let (points, bulges) = match self {
            Shape::MeasureArea { points, bulges } => (points, bulges),
            _ => return 0.0,
        };
        if points.len() < 3 {
            return 0.0;
        }
        // 展开弧线边成采样轮廓
        let mut out: Vec<Pt> = Vec::new();
        let n = points.len();
        for i in 0..n {
            let a = &points[i];
            let b = &points[(i + 1) % n];
            let bulge = bulges.get(i).copied().unwrap_or(0.0);
            for (k, p) in Shape::sample_arc(*a, *b, bulge).iter().enumerate() {
                if i > 0 && k == 0 {
                    continue;
                }
                if out.last().map(|q| q.dist(p) > 1e-4).unwrap_or(true) {
                    out.push(*p);
                }
            }
        }
        // 鞋带公式（面积取绝对值，y 翻转不影响）
        let mut a = 0.0f32;
        for i in 0..out.len() {
            let p = &out[i];
            let q = &out[(i + 1) % out.len()];
            a += p.x * q.y - q.x * p.y;
        }
        a.abs() * 0.5
    }

    /// 构造折线/多边形时初始化 bulges。
    pub fn polyline(points: Vec<Pt>) -> Self {
        let n = points.len();
        Shape::Polyline {
            points,
            bulges: vec![0.0; n],
        }
    }

    pub fn polygon(points: Vec<Pt>) -> Self {
        let n = points.len();
        Shape::Polygon {
            points,
            bulges: vec![0.0; n],
        }
    }

    pub fn bounds(&self) -> (Pt, Pt) {
        // 逐点累加，不先把参与计算的点收集成 Vec（弧线边每边 33 点点集不再各开一份）
        let mut acc = BoxAcc::new();
        match self {
            Shape::Rect { a, b }
            | Shape::Ellipse { a, b }
            | Shape::Line { a, b, .. }
            | Shape::Arrow { a, b, .. }
            | Shape::Symbol { a, b, .. }
            | Shape::Image { a, b, .. }
            | Shape::Stamp { a, b, .. } => {
                acc.add(*a);
                acc.add(*b);
            }
            Shape::Angle { a, b, c } => {
                acc.add(*a);
                acc.add(*b);
                acc.add(*c);
            }
            Shape::Radius { center, on } => {
                acc.add(*center);
                acc.add(*on);
            }
            Shape::Coord { p } => acc.add(*p),
            Shape::TextMark { rects, .. } => {
                for (a, b) in rects {
                    acc.add(*a);
                    acc.add(*b);
                }
            }
            Shape::Polyline { .. }
            | Shape::Polygon { .. }
            | Shape::MeasureLen { .. }
            | Shape::MeasureArea { .. }
            | Shape::Dimension { .. } => {
                for i in 0..self.edge_count() {
                    if let Some((a, b, bulge)) = self.edge(i) {
                        Self::for_each_arc_pt(a, b, bulge, |p| acc.add(p));
                    }
                }
                if acc.is_empty() {
                    for p in self.control_points() {
                        acc.add(p);
                    }
                }
            }
            Shape::Freehand { points } => {
                for p in points {
                    acc.add(*p);
                }
            }
            Shape::Label { pos, anchor, .. } => {
                acc.add(*pos);
                acc.add(*anchor);
            }
            Shape::Text { pos, .. } => acc.add(*pos),
        }
        acc.get()
    }

    /// 把旋转烘焙进几何（写回 PDF 用：PDF 没有通用的"旋转注解"）。
    /// 无法表达的（云线）返回 None，由调用方跳过。
    pub fn rotated(&self, c: Pt, ang: f32) -> Option<Shape> {
        let r = |p: Pt| rotate_pt(p, c, ang);
        let rp = |v: &Vec<Pt>| v.iter().map(|p| r(*p)).collect::<Vec<_>>();
        Some(match self {
            // 矩形/椭圆旋转后不再是轴对齐的，落成多边形
            Shape::Rect { a, b } => {
                let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
                let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
                Shape::polygon(vec![
                    r(Pt::new(x0, y0)),
                    r(Pt::new(x1, y0)),
                    r(Pt::new(x1, y1)),
                    r(Pt::new(x0, y1)),
                ])
            }
            Shape::Ellipse { a, b } => {
                let (cx, cy) = ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                let (rx, ry) = ((b.x - a.x).abs() * 0.5, (b.y - a.y).abs() * 0.5);
                let mut pts = Vec::with_capacity(48);
                for i in 0..48 {
                    let t = std::f32::consts::TAU * i as f32 / 48.0;
                    pts.push(r(Pt::new(cx + rx * t.cos(), cy + ry * t.sin())));
                }
                Shape::polygon(pts)
            }
            Shape::Line { a, b, bulge } => Shape::Line {
                a: r(*a),
                b: r(*b),
                bulge: *bulge,
            },
            Shape::Arrow { a, b, bulge } => Shape::Arrow {
                a: r(*a),
                b: r(*b),
                bulge: *bulge,
            },
            Shape::Polyline { points, bulges } => Shape::Polyline {
                points: rp(points),
                bulges: bulges.clone(),
            },
            Shape::Polygon { points, bulges } => Shape::Polygon {
                points: rp(points),
                bulges: bulges.clone(),
            },
            Shape::Freehand { points } => Shape::Freehand {
                points: rp(points),
            },
            Shape::Text { pos, text } => Shape::Text {
                pos: r(*pos),
                text: text.clone(),
            },
            Shape::Label { pos, anchor, text } => Shape::Label {
                pos: r(*pos),
                anchor: r(*anchor),
                text: text.clone(),
            },
            Shape::MeasureLen { points } => Shape::MeasureLen {
                points: rp(points),
            },
            Shape::MeasureArea { points, bulges } => Shape::MeasureArea {
                points: rp(points),
                bulges: bulges.clone(),
            },
            Shape::Dimension { a, b, gap } => Shape::Dimension {
                a: r(*a),
                b: r(*b),
                gap: *gap,
            },
            Shape::Angle { a, b, c } => Shape::Angle {
                a: r(*a),
                b: r(*b),
                c: r(*c),
            },
            Shape::Radius { center, on } => Shape::Radius {
                center: r(*center),
                on: r(*on),
            },
            Shape::Coord { p } => Shape::Coord { p: r(*p) },
            // 图章带文字排版，不烘焙成几何：绘制/写回时用 Annotation.rot 整体旋转
            Shape::Stamp { .. } => return None,
            // 符号**不烘焙**：几何来自图库的归一化路径，必须交给 `SymbolDef::place()`
            // 绕放置框中心刚性旋转。烘焙 a/b 两个角点会把放置框变成"旋转后的包围盒"，
            // place() 再按 min/max 归一化，符号就被拉歪/转错（门就是这个问题）。
            Shape::Symbol { .. } => return None,
            Shape::Image { asset, a, b } => Shape::Image {
                asset: asset.clone(),
                a: r(*a),
                b: r(*b),
            },
            Shape::TextMark { kind, rects } => Shape::TextMark {
                kind: *kind,
                rects: rects
                    .iter()
                    .map(|(a, b)| (r(*a), r(*b)))
                    .collect::<Vec<_>>(),
            },
        })
    }

    /// 旋转要不要"烘焙进几何"（写回 PDF / 光栅绘制都按这个判断）。
    ///
    /// 符号要先绕放置框中心刚性旋转再展开路径，所以不能烘焙。
    pub fn bakes_rotation(&self) -> bool {
        !matches!(self, Shape::Symbol { .. } | Shape::Stamp { .. })
    }

    /// 文字/标签的近似包围盒（PDF 坐标，y 向上）。按字号粗估，用于命中与选中框。
    pub fn text_box(&self, font_size: f32) -> Option<(Pt, Pt)> {
        let fs = font_size.max(1.0);
        match self {
            Shape::Text { pos, text } => {
                let (w, h) = text_extent(text, fs);
                Some((*pos, Pt::new(pos.x + w, pos.y - h)))
            }
            Shape::Label { pos, text, .. } => {
                let (w, h) = text_extent(text, fs);
                // 与绘制时的 padding 保持一致（6,3）
                let pad_x = fs * 0.5;
                Some((
                    Pt::new(pos.x - pad_x.min(6.0), pos.y + 3.0),
                    Pt::new(pos.x + w + 6.0, pos.y - h - 3.0),
                ))
            }
            _ => None,
        }
    }

    /// 文字内容（文字 / 标签）。
    pub fn text(&self) -> Option<&String> {
        match self {
            Shape::Text { text, .. } | Shape::Label { text, .. } | Shape::Stamp { text, .. } => {
                Some(text)
            }
            _ => None,
        }
    }

    /// 可编辑的文字内容。
    pub fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            Shape::Text { text, .. } | Shape::Label { text, .. } | Shape::Stamp { text, .. } => {
                Some(text)
            }
            _ => None,
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self, Shape::Text { .. } | Shape::Label { .. })
    }

    /// 参与几何的点数（哈希/统计用）。
    pub fn points_count(&self) -> usize {
        match self {
            Shape::Polyline { points, .. }
            | Shape::Polygon { points, .. }
            | Shape::MeasureLen { points }
            | Shape::MeasureArea { points, .. } => points.len(),
            Shape::Freehand { points } => points.len(),
            _ => self.control_points().len(),
        }
    }

    pub fn vertex_count(&self) -> usize {
        match self {
            Shape::Polyline { points, .. } | Shape::Polygon { points, .. } => points.len(),
            _ => 0,
        }
    }

    /// 可拖拽的控制点（顶点）。
    pub fn control_points(&self) -> Vec<Pt> {
        match self {
            // 矩形给四个角：拖哪个角都行（内部仍是 a/b 两个对角点，不变成多边形）
            Shape::Rect { a, b } | Shape::Stamp { a, b, .. } => {
                vec![*a, Pt::new(b.x, a.y), *b, Pt::new(a.x, b.y)]
            }
            Shape::Ellipse { a, b }
            | Shape::Line { a, b, .. }
            | Shape::Arrow { a, b, .. }
            | Shape::Symbol { a, b, .. }
            | Shape::Image { a, b, .. } => vec![*a, *b],
            Shape::Angle { a, b, c } => vec![*a, *b, *c],
            Shape::Radius { center, on } => vec![*center, *on],
            Shape::Coord { p } => vec![*p],
            Shape::Polyline { points, .. }
            | Shape::Polygon { points, .. }
            | Shape::Freehand { points } => points.clone(),
            Shape::Label { pos, anchor, .. } => vec![*pos, *anchor],
            Shape::Text { pos, .. } => vec![*pos],
            Shape::MeasureLen { points } => points.clone(),
            Shape::MeasureArea { points, .. } => points.clone(),
            Shape::Dimension { a, b, gap } => {
                vec![*a, *b, dimension_line_mid(*a, *b, *gap)]
            }
            // 文字标记没有可拖的控制点（整块移动用 Moving）
            Shape::TextMark { .. } => Vec::new(),
        }
    }

    /// 等比例缩放：拖角点时保持原来的宽高比（矩形的四个角）。
    /// 返回 false 表示这个形状不支持（交给普通的单点拖动）。
    pub fn scale_control_point(&mut self, idx: usize, p: Pt) -> bool {
        let (a0, b0) = match self {
            Shape::Rect { a, b } | Shape::Stamp { a, b, .. } => (*a, *b),
            _ => return false,
        };
        let (w0, h0) = ((b0.x - a0.x).abs(), (b0.y - a0.y).abs());
        if w0 < 1e-3 || h0 < 1e-3 {
            return false;
        }
        // 四个角：拖谁就以它的**对角**为固定点（矩形是 a/b 两个对角，共四个角）
        let fixed = match idx {
            0 => b0,
            1 => Pt::new(a0.x, b0.y),
            2 => a0,
            3 => Pt::new(b0.x, a0.y),
            _ => return false,
        };
        let dw = (p.x - fixed.x).abs();
        let dh = (p.y - fixed.y).abs();
        // 取变化更明显的那个方向作为主导
        let scale = if dw / w0 >= dh / h0 {
            dw / w0
        } else {
            dh / h0
        };
        let sx = if p.x >= fixed.x { 1.0 } else { -1.0 };
        let sy = if p.y >= fixed.y { 1.0 } else { -1.0 };
        let newp = Pt::new(fixed.x + sx * w0 * scale, fixed.y + sy * h0 * scale);
        if let Shape::Rect { a, b } | Shape::Stamp { a, b, .. } = self {
            *a = fixed;
            *b = newp;
        }
        true
    }

    pub fn set_control_point(&mut self, idx: usize, p: Pt) -> bool {
        match self {
            // 矩形的四个角：移动某一个角 = 这个角走到 p，对角不动。
            // 矩形永远是轴对齐的 a/b 两个对角，所以只需改对应的 x / y。
            Shape::Rect { a, b } | Shape::Stamp { a, b, .. } => match idx {
                0 => {
                    *a = p;
                    true
                }
                1 => {
                    b.x = p.x;
                    a.y = p.y;
                    true
                }
                2 => {
                    *b = p;
                    true
                }
                3 => {
                    a.x = p.x;
                    b.y = p.y;
                    true
                }
                _ => false,
            },
            Shape::Ellipse { a, b }
            | Shape::Symbol { a, b, .. }
            | Shape::Image { a, b, .. }
            | Shape::Line { a, b, .. }
            | Shape::Arrow { a, b, .. } => match idx {
                0 => {
                    *a = p;
                    true
                }
                1 => {
                    *b = p;
                    true
                }
                _ => false,
            },
            Shape::Polyline { points, .. }
            | Shape::Polygon { points, .. }
            | Shape::Freehand { points } => {
                if idx < points.len() {
                    points[idx] = p;
                    true
                } else {
                    false
                }
            }
            Shape::Label { pos, anchor, .. } => match idx {
                0 => {
                    *pos = p;
                    true
                }
                1 => {
                    *anchor = p;
                    true
                }
                _ => false,
            },
            Shape::Dimension { a, b, gap } => match idx {
                0 => {
                    *a = p;
                    true
                }
                1 => {
                    *b = p;
                    true
                }
                2 => {
                    // 拖的是尺寸线：取点到 ab 的带符号垂距作为新的 gap
                    let dx = b.x - a.x;
                    let dy = b.y - a.y;
                    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                    let nrm = (-dy / len, dx / len);
                    let mx = (a.x + b.x) * 0.5;
                    let my = (a.y + b.y) * 0.5;
                    *gap = (p.x - mx) * nrm.0 + (p.y - my) * nrm.1;
                    true
                }
                _ => false,
            },
            Shape::Angle { a, b, c } => match idx {
                0 => { *a = p; true }
                1 => { *b = p; true }
                2 => { *c = p; true }
                _ => false,
            },
            Shape::Radius { center, on } => match idx {
                0 => { *center = p; true }
                1 => { *on = p; true }
                _ => false,
            },
            Shape::Coord { p: q } => {
                if idx == 0 { *q = p; true } else { false }
            }
            Shape::TextMark { .. } => false,
            Shape::Text { pos, .. } => {
                if idx == 0 {
                    *pos = p;
                    true
                } else {
                    false
                }
            }
            Shape::MeasureLen { points } | Shape::MeasureArea { points, .. } => {
                if idx < points.len() {
                    points[idx] = p;
                    true
                } else {
                    false
                }
            }
        }
    }

    // ===== 折线/多边形：边与弧线 =====

    /// 边数量（多边形含闭合边）。
    pub fn edge_count(&self) -> usize {
        match self {
            Shape::Polyline { points, .. } => points.len().saturating_sub(1),
            Shape::Polygon { points, .. } => points.len(),
            _ => 0,
        }
    }

    /// 返回边 i 的 (起点, 终点, 弧高)。
    pub fn edge(&self, i: usize) -> Option<(Pt, Pt, f32)> {
        match self {
            Shape::Polyline { points, bulges } => {
                if i + 1 < points.len() {
                    Some((points[i], points[i + 1], bulges.get(i).copied().unwrap_or(0.0)))
                } else {
                    None
                }
            }
            Shape::Polygon { points, bulges } => {
                let n = points.len();
                if n >= 2 && i < n {
                    Some((
                        points[i],
                        points[(i + 1) % n],
                        bulges.get(i).copied().unwrap_or(0.0),
                    ))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// 多边形是否自交（边互相穿过）。自交时填充会异常，UI 应提示。
    pub fn is_self_intersecting(&self) -> bool {
        let pts = match self {
            Shape::Polygon { points, .. } => points,
            _ => return false,
        };
        let n = pts.len();
        if n < 4 {
            return false;
        }
        for i in 0..n {
            for j in (i + 1)..n {
                let ni = (i + 1) % n;
                let nj = (j + 1) % n;
                if ni == j || nj == i {
                    continue;
                }
                if seg_intersect(pts[i], pts[ni], pts[j], pts[nj]) {
                    return true;
                }
            }
        }
        false
    }

    /// 多边形闭合轮廓的密集采样点（弧线边会展开为多段），用于正确填充。
    pub fn outline_points(&self) -> Vec<Pt> {
        match self {
            Shape::Polygon { .. } | Shape::Polyline { .. } => {
                let mut out: Vec<Pt> = Vec::new();
                let n = self.edge_count();
                for i in 0..n {
                    if let Some((a, b, bulge)) = self.edge(i) {
                        let mut k = 0usize;
                        Shape::for_each_arc_pt(a, b, bulge, |p| {
                            let idx = k;
                            k += 1;
                            // 从第二条边起跳过重复的首点
                            if i > 0 && idx == 0 {
                                return;
                            }
                            if out
                                .last()
                                .map(|q| q.dist(&p) > 1e-4)
                                .unwrap_or(true)
                            {
                                out.push(p);
                            }
                        });
                    }
                }
                // 闭合多边形最后的点会回到起点，去掉重复的首尾点
                if out.len() >= 2 {
                    if let (Some(first), Some(last)) = (out.first(), out.last()) {
                        if first.dist(last) < 1e-3 {
                            out.pop();
                        }
                    }
                }
                out
            }
            _ => self.control_points(),
        }
    }

    /// 点 `pt` 到边 i 的最近距离（弧线边会采样）。
    pub fn dist_to_edge(&self, i: usize, pt: Pt) -> Option<f32> {
        let (a, b, bulge) = self.edge(i)?;
        let pts = Shape::sample_arc(a, b, bulge);
        let mut min = f32::INFINITY;
        for w in pts.windows(2) {
            min = min.min(dist_point_segment(w[0], w[1], pt));
        }
        Some(min)
    }

    /// 边 i 是否为弧线。
    pub fn edge_is_curved(&self, i: usize) -> bool {
        self.edge(i).map(|(_, _, b)| b.abs() > 0.01).unwrap_or(false)
    }

    /// 边的中点（考虑弧线曲率）。
    pub fn edge_midpoint(&self, i: usize) -> Option<Pt> {
        let (a, b, bulge) = self.edge(i)?;
        let pts = Shape::sample_arc(a, b, bulge);
        // 直线边只采样到两个端点，中点需自行插值
        if pts.len() >= 3 {
            pts.get(pts.len() / 2).copied()
        } else {
            Some(a.lerp(&b, 0.5))
        }
    }

    /// 设置边 i 的弧高。
    pub fn set_edge_bulge(&mut self, i: usize, bulge: f32) -> bool {
        match self {
            Shape::Polyline { bulges, points } => {
                if i + 1 < points.len() && i < bulges.len() {
                    bulges[i] = bulge;
                    true
                } else {
                    false
                }
            }
            Shape::Polygon { bulges, points } => {
                if i < points.len() && i < bulges.len() {
                    bulges[i] = bulge;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// 根据手柄位置反算并设置边 i 的弧高。
    pub fn set_edge_bulge_from_handle(&mut self, i: usize, handle: Pt) -> bool {
        let Some((a, b, _)) = self.edge(i) else {
            return false;
        };
        let mid = a.lerp(&b, 0.5);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let nx = -dy / len;
        let ny = dx / len;
        let bulge = (handle.x - mid.x) * nx + (handle.y - mid.y) * ny;
        self.set_edge_bulge(i, bulge)
    }

    /// 在边 `edge` 中点插入一个新顶点，返回新顶点索引。
    pub fn insert_vertex_on_edge(&mut self, edge: usize) -> Option<usize> {
        let (a, b, bulge) = self.edge(edge)?;
        let mid = Shape::sample_arc(a, b, bulge)
            .get(Shape::ARC_SAMPLES / 2)
            .copied()
            .unwrap_or(a.lerp(&b, 0.5));

        match self {
            Shape::Polyline { points, bulges } => {
                let n = points.len();
                if edge + 1 < n {
                    // 先规整长度，避免历史数据里 bulges 短于 points 导致越界
                    if bulges.len() < n {
                        bulges.resize(n, 0.0);
                    }
                    points.insert(edge + 1, mid);
                    bulges[edge] = 0.0;
                    bulges.insert(edge + 1, 0.0);
                    bulges.resize(points.len(), 0.0);
                    Some(edge + 1)
                } else {
                    None
                }
            }
            Shape::Polygon { points, bulges } => {
                let n = points.len();
                if edge == n - 1 && n >= 3 {
                    if bulges.len() < n {
                        bulges.resize(n, 0.0);
                    }
                    points.push(mid);
                    bulges[edge] = 0.0;
                    bulges.push(0.0);
                    Some(points.len() - 1)
                } else if edge < n && n >= 3 {
                    if bulges.len() < n {
                        bulges.resize(n, 0.0);
                    }
                    points.insert(edge + 1, mid);
                    bulges[edge] = 0.0;
                    bulges.insert(edge + 1, 0.0);
                    bulges.resize(points.len(), 0.0);
                    Some(edge + 1)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// 删除第 `idx` 个顶点。
    pub fn remove_vertex(&mut self, idx: usize) -> bool {
        match self {
            Shape::Polyline { points, bulges } => {
                if points.len() > 2 && idx < points.len() {
                    if bulges.len() < points.len() {
                        bulges.resize(points.len(), 0.0);
                    }
                    points.remove(idx);
                    if idx < bulges.len() {
                        bulges.remove(idx);
                    }
                    bulges.resize(points.len(), 0.0);
                    true
                } else {
                    false
                }
            }
            Shape::Polygon { points, bulges } => {
                if points.len() > 3 && idx < points.len() {
                    if bulges.len() < points.len() {
                        bulges.resize(points.len(), 0.0);
                    }
                    points.remove(idx);
                    if idx < bulges.len() {
                        bulges.remove(idx);
                    }
                    bulges.resize(points.len(), 0.0);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    // ===== 单段弧线（线段/箭头） =====

    pub fn arc_handle(&self) -> Option<Pt> {
        match self {
            Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge } => {
                let mid = a.lerp(b, 0.5);
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                let nx = -dy / len;
                let ny = dx / len;
                Some(Pt::new(mid.x + nx * *bulge, mid.y + ny * *bulge))
            }
            _ => None,
        }
    }

    pub fn set_arc_from_handle(&mut self, handle: Pt) -> bool {
        match self {
            Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge } => {
                let mid = a.lerp(b, 0.5);
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                let nx = -dy / len;
                let ny = dx / len;
                *bulge = (handle.x - mid.x) * nx + (handle.y - mid.y) * ny;
                true
            }
            _ => false,
        }
    }

    pub const ARC_SAMPLES: usize = 32;

    /// 弧线采样的唯一样本生成点：逐个送出，不分配。直线边（bulge≈0）只给两个端点。
    pub fn for_each_arc_pt(a: Pt, b: Pt, bulge: f32, mut f: impl FnMut(Pt)) {
        if bulge.abs() < 1e-4 {
            f(a);
            f(b);
            return;
        }
        let n = Self::ARC_SAMPLES;
        let mid = a.lerp(&b, 0.5);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let nx = -dy / len;
        let ny = dx / len;
        let ctrl = Pt::new(mid.x + nx * bulge * 2.0, mid.y + ny * bulge * 2.0);
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let mt = 1.0 - t;
            f(Pt::new(
                mt * mt * a.x + 2.0 * mt * t * ctrl.x + t * t * b.x,
                mt * mt * a.y + 2.0 * mt * t * ctrl.y + t * t * b.y,
            ));
        }
    }

    /// 采样弧线（或直线）上的点。直线边（bulge≈0）只返回两个端点，避免无谓的密集采样。
    pub fn sample_arc(a: Pt, b: Pt, bulge: f32) -> Vec<Pt> {
        let cap = if bulge.abs() < 1e-4 {
            2
        } else {
            Self::ARC_SAMPLES + 1
        };
        let mut pts = Vec::with_capacity(cap);
        Self::for_each_arc_pt(a, b, bulge, |p| pts.push(p));
        pts
    }

}

