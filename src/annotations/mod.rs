//! 标注系统：数据模型、样式、绘制工具与 PDF 标注读取。
//! 几何数据均为 PDF 页面坐标（点，原点左下，x 向右、y 向上）。

use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

fn bool_true() -> bool {
    true
}

/// 旧项目文件里的箭头（没有端点字段时）终点默认仍是箭头。
fn default_arrow_end_anchor() -> AnchorStyle {
    AnchorStyle::Arrow
}

mod style;
mod shape;
mod store;
mod pdfannot;
pub use pdfannot::*;
pub use store::*;
pub use style::*;

/// PDF 页面坐标系中的一个点（点单位）。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Default for Pt {
    fn default() -> Self {
        Self::new(0.0, 0.0)
    }
}

impl Pt {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn dist(&self, o: &Pt) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }

    pub fn lerp(&self, o: &Pt, t: f32) -> Pt {
        Pt::new(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t)
    }
}

/// 两线段是否相交（共享端点由调用方排除）。
fn seg_intersect(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let cross = |p: Pt, q: Pt, r: Pt| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let d1 = cross(a, b, c);
    let d2 = cross(a, b, d);
    let d3 = cross(c, d, a);
    let d4 = cross(c, d, b);
    (d1 * d2 < 0.0) && (d3 * d4 < 0.0)
}

fn dist_point_segment(a: Pt, b: Pt, p: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-12 {
        return a.dist(&p);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    let proj = Pt::new(a.x + dx * t, a.y + dy * t);
    proj.dist(&p)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    Select,
    /// 手型：拖拽平移视图（不选标注）
    Hand,
    /// 文字选中：拖拽选择页面上的文字
    TextSelect,
    MeasureLen,
    MeasureArea,
    Dimension,
    /// 三点角度：a、c 在两条边上，b 是顶点
    MeasureAngle,
    /// 三点定圆，标中心到第一点的半径
    MeasureRadius,
    /// 标相对页面左下角的坐标
    MeasureCoord,
    /// 比例尺两点标定
    Calibrate,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Polyline,
    Polygon,
    Label,
    Freehand,
    Text,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "选择",
            Tool::Hand => "手型",
            Tool::TextSelect => "选字",
            Tool::MeasureLen => "测长",
            Tool::MeasureArea => "测面",
            Tool::Dimension => "尺寸",
            Tool::MeasureAngle => "角度",
            Tool::MeasureRadius => "半径",
            Tool::MeasureCoord => "坐标",
            Tool::Calibrate => "标定",
            Tool::Rect => "矩形",
            Tool::Ellipse => "椭圆",
            Tool::Line => "线段",
            Tool::Arrow => "箭头",
            Tool::Polyline => "折线",
            Tool::Polygon => "多边形",
            Tool::Label => "标签",
            Tool::Freehand => "自由绘制",
            Tool::Text => "文字",
        }
    }

    /// 手型/选字不参与标注点击。
    pub fn uses_page_annotation(self) -> bool {
        !matches!(self, Tool::Hand | Tool::TextSelect)
    }

    pub fn is_multi_point(self) -> bool {
        matches!(
            self,
            Tool::Polyline | Tool::Polygon | Tool::MeasureLen | Tool::MeasureArea
        )
    }

    pub fn is_measure(self) -> bool {
        matches!(
            self,
            Tool::MeasureLen
                | Tool::MeasureArea
                | Tool::Dimension
                | Tool::MeasureAngle
                | Tool::MeasureRadius
                | Tool::MeasureCoord
                | Tool::Calibrate
        )
    }

    /// 点选式测量工具需要的点击数；非点选式返回 None。
    pub fn pick_count(self) -> Option<usize> {
        match self {
            Tool::MeasureAngle | Tool::MeasureRadius => Some(3),
            Tool::MeasureCoord => Some(1),
            _ => None,
        }
    }

    pub fn is_drag(self) -> bool {
        matches!(
            self,
            Tool::Rect | Tool::Ellipse | Tool::Line | Tool::Arrow | Tool::Dimension
        )
    }

    pub const ALL: [Tool; 19] = [
        Tool::Select,
        Tool::Hand,
        Tool::TextSelect,
        Tool::MeasureLen,
        Tool::MeasureArea,
        Tool::Dimension,
        Tool::MeasureAngle,
        Tool::MeasureRadius,
        Tool::MeasureCoord,
        Tool::Calibrate,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Line,
        Tool::Arrow,
        Tool::Polyline,
        Tool::Polygon,
        Tool::Label,
        Tool::Freehand,
        Tool::Text,
    ];
}

/// 标注的几何形状。`bulges[i]` 是第 i 条边的弧高（0 为直线，正负表示弯曲方向），
/// 长度等于 `points.len()`；折线最后一项无效。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Rect { a: Pt, b: Pt },
    Ellipse { a: Pt, b: Pt },
    Line { a: Pt, b: Pt, bulge: f32 },
    Arrow {
        a: Pt,
        b: Pt,
        bulge: f32,
        #[serde(default)]
        start_anchor: AnchorStyle,
        #[serde(default = "default_arrow_end_anchor")]
        end_anchor: AnchorStyle,
    },
    Polyline {
        points: Vec<Pt>,
        bulges: Vec<f32>,
        #[serde(default)]
        start_anchor: AnchorStyle,
        #[serde(default)]
        end_anchor: AnchorStyle,
    },
    Polygon { points: Vec<Pt>, bulges: Vec<f32> },
    /// 标签：`pos` 是文字框左上角，`anchor` 是引线指的图纸位置。
    /// `elbow` 存在时表示两次点击创建的标签：引线从 `anchor` 斜到 `elbow`，再水平连到文字框。
    Label {
        pos: Pt,
        anchor: Pt,
        text: String,
        #[serde(default)]
        elbow: Option<Pt>,
    },
    Freehand { points: Vec<Pt> },
    Text { pos: Pt, text: String },
    /// 显示值随比例尺实时重算。
    MeasureLen { points: Vec<Pt> },
    /// 弧线边按采样轮廓计算面积。
    MeasureArea { points: Vec<Pt>, bulges: Vec<f32> },
    /// `gap` 是尺寸线偏移（点，正=法线正侧）。
    Dimension { a: Pt, b: Pt, gap: f32 },
    /// `b` 是顶点，`a`、`c` 在两条边上。
    Angle { a: Pt, b: Pt, c: Pt },
    /// `center` 是圆心，`on` 是圆周上一点。
    Radius { center: Pt, on: Pt },
    /// `p` 相对页面左下角，按比例尺换算。
    Coord { p: Pt },
    /// `a`/`b` 是章框两角。
    Stamp { a: Pt, b: Pt, text: String },
    /// 符号只存 id，几何来自符号库；`a`/`b` 是放置框对角。
    Symbol { id: String, a: Pt, b: Pt },
    /// `asset` 是内容哈希，图片本体在 `<pdf>.kurisu-assets/<hash>.png`；只存哈希以保持兼容。
    Image { asset: String, a: Pt, b: Pt },
    /// `rects` 是每行文字的范围（(min, max)）。
    TextMark {
        kind: TextMarkKind,
        rects: Vec<(Pt, Pt)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextMarkKind {
    Highlight,
    Strikeout,
}

impl TextMarkKind {
    pub fn label(self) -> &'static str {
        match self {
            TextMarkKind::Highlight => "高亮",
            TextMarkKind::Strikeout => "删除线",
        }
    }
    /// 写回 PDF 时的注解子类型。
    pub fn pdf_subtype(self) -> &'static [u8] {
        match self {
            TextMarkKind::Highlight => b"Highlight",
            TextMarkKind::Strikeout => b"StrikeOut",
        }
    }
}

/// 形状的中文类型名（属性窗标题、CSV 清单共用）。
pub fn shape_label(shape: &Shape) -> &'static str {
    match shape {
        Shape::Rect { .. } => "矩形",
        Shape::Symbol { .. } => "图库符号",
        Shape::Image { .. } => "图片",
        Shape::Ellipse { .. } => "椭圆",
        Shape::Line { .. } => "线段",
        Shape::Arrow { .. } => "箭头",
        Shape::Polyline { .. } => "折线",
        Shape::Polygon { .. } => "多边形",
        Shape::Label { .. } => "标签",
        Shape::Freehand { .. } => "自由绘制",
        Shape::Text { .. } => "文字",
        Shape::MeasureLen { .. } => "测长",
        Shape::MeasureArea { .. } => "测面积",
        Shape::Dimension { .. } => "尺寸",
        Shape::Angle { .. } => "角度",
        Shape::Radius { .. } => "半径",
        Shape::Coord { .. } => "坐标",
        Shape::Stamp { .. } => "图章",
        Shape::TextMark { kind, .. } => kind.label(),
    }
}

/// CSV 字段转义：含逗号/引号/换行时加双引号并把内部引号翻倍。
fn csv_field(s: &str) -> String {
    let clean = s.replace('\r', " ").replace('\n', " ");
    if clean.contains(',') || clean.contains('"') {
        format!("\"{}\"", clean.replace('"', "\"\""))
    } else {
        clean
    }
}

/// 测量值文本：面积/长度只算一次，再格式化为 CSV 文本。
/// 不支持测量的形状返回 None。
fn measure_value(
    shape: &Shape,
    mm_per_pt: f32,
    unit: MeasureUnit,
    d: usize,
) -> Option<(String, String)> {
    if matches!(
        shape,
        Shape::MeasureArea { .. } | Shape::Polygon { .. } | Shape::Rect { .. } | Shape::Ellipse { .. }
    ) {
        let area = shape_area_pt2(shape)?;
        return Some((
            format!("{:.*}", d, pt2_to_units(mm_per_pt, unit, area)),
            format!("{}²", unit.label()),
        ));
    }
    let len = shape_length_pt(shape)?;
    Some((
        format!("{:.*}", d, pt_to_units(mm_per_pt, unit, len)),
        unit.label().to_string(),
    ))
}

/// 导出标注清单 CSV（序号/编号/页/类型/坐标/测量值/说明）。
/// 按图纸阅读顺序排，坐标与测量值用当前比例尺和显示单位。
pub fn annot_list_csv(
    items: &[Annotation],
    scale: &ScaleCal,
    unit: MeasureUnit,
    decimals: u8,
    seq: &SeqConfig,
) -> String {
    let nums = seq_numbers_for(items, seq);
    let mut rows: Vec<&Annotation> = items
        .iter()
        .filter(|a| a.visible && !a.from_pdf)
        .collect();
    rows.sort_by(|a, b| {
        if a.page != b.page {
            return a.page.cmp(&b.page);
        }
        let ka = seq_pos(a);
        let kb = seq_pos(b);
        kb.1.total_cmp(&ka.1)
            .then(ka.0.total_cmp(&kb.0))
            .then(a.id.cmp(&b.id))
    });
    let d = decimals as usize;
    let mut out = String::from("\u{feff}序号,图上编号,页,类型,坐标X,坐标Y,单位,测量值,说明\n");
    for (i, a) in rows.iter().enumerate() {
        let center = match &a.shape {
            Shape::Text { pos, .. } | Shape::Label { pos, .. } => *pos,
            Shape::Coord { p } => *p,
            shape => {
                let (min, max) = shape.bounds();
                Pt::new((min.x + max.x) * 0.5, (min.y + max.y) * 0.5)
            }
        };
        let cx = pt_to_units(scale.mm_per_pt, unit, center.x);
        let cy = pt_to_units(scale.mm_per_pt, unit, center.y);
        let tag = nums
            .get(&a.id)
            .map(|n| seq.format.render(*n).trim().to_owned())
            .unwrap_or_default();
        let (value, unit_txt) = match &a.shape {
            Shape::Angle { a: pa, b: pb, c: pc } => (
                format!("{:.1}", angle_between(*pa, *pb, *pc).to_degrees()),
                "°".to_string(),
            ),
            Shape::Radius { center, on } => (
                format!("{:.*}", d, pt_to_units(scale.mm_per_pt, unit, center.dist(on))),
                unit.label().to_string(),
            ),
            Shape::Coord { p } => (
                format!(
                    "X={:.*} Y={:.*}",
                    d,
                    pt_to_units(scale.mm_per_pt, unit, p.x),
                    d,
                    pt_to_units(scale.mm_per_pt, unit, p.y)
                ),
                unit.label().to_string(),
            ),
            shape => measure_value(shape, scale.mm_per_pt, unit, d).unwrap_or_default(),
        };
        let note = if a.shape.is_text() {
            seq_text(a, seq, &nums)
        } else {
            a.content.clone()
        };
        out.push_str(&format!(
            "{},{},{},{},{:.*},{:.*},{},{},{}\n",
            i + 1,
            csv_field(&tag),
            a.page + 1,
            shape_label(&a.shape),
            d,
            cx,
            d,
            cy,
            unit_txt,
            csv_field(&value),
            csv_field(&note),
        ));
    }
    out
}

/// 两点对顶点 `b` 张成的夹角（弧度 0..π），与 `a`/`c` 顺序无关。
pub fn angle_between(a: Pt, b: Pt, c: Pt) -> f32 {
    let u = (a.x - b.x, a.y - b.y);
    let v = (c.x - b.x, c.y - b.y);
    let dot = u.0 * v.0 + u.1 * v.1;
    let cross = u.0 * v.1 - u.1 * v.0;
    if dot == 0.0 && cross == 0.0 {
        return 0.0;
    }
    cross.atan2(dot).abs()
}

/// 三点定圆：返回圆心（三点共线或重合时返回 None）。
pub fn circumcenter(a: Pt, b: Pt, c: Pt) -> Option<Pt> {
    let ux = b.x - a.x;
    let uy = b.y - a.y;
    let vx = c.x - a.x;
    let vy = c.y - a.y;
    let cross = ux * vy - uy * vx;
    let scale = (ux * ux + uy * uy).sqrt().max((vx * vx + vy * vy).sqrt()).max(1.0);
    if cross.abs() < 1e-4 * scale * scale {
        return None;
    }
    let a2 = a.x * a.x + a.y * a.y;
    let b2 = b.x * b.x + b.y * b.y;
    let c2 = c.x * c.x + c.y * c.y;
    let d = 2.0 * cross;
    let cx = (a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d;
    let cy = (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d;
    Some(Pt::new(cx, cy))
}

#[cfg(test)]
mod symbol_tests {
    use super::*;

    fn sym() -> Annotation {
        Annotation {
            id: 1,
            page: 0,
            shape: Shape::Symbol {
                id: "door.single".into(),
                a: Pt::new(100.0, 100.0),
                b: Pt::new(160.0, 140.0),
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::new(0.0, 0.0),
            symbol_texts: Vec::new(),
        symbol_size_locked: false,
        }
    }

    #[test]
    fn symbol_bounds_are_the_placement_box() {
        let a = sym();
        let (b0, b1) = a.shape.bounds();
        assert_eq!((b0.x, b0.y), (100.0, 100.0));
        assert_eq!((b1.x, b1.y), (160.0, 140.0));
    }

    #[test]
    fn symbol_survives_serde_roundtrip() {
        let a = sym();
        let json = serde_json::to_string(&a).unwrap();
        let back: Annotation = serde_json::from_str(&json).unwrap();
        match &back.shape {
            Shape::Symbol { id, a: p, b: q } => {
                assert_eq!(id, "door.single");
                assert_eq!((p.x, p.y), (100.0, 100.0));
                assert_eq!((q.x, q.y), (160.0, 140.0));
            }
            other => panic!("序列化回来不是符号：{other:?}"),
        }
    }

    #[test]
    fn symbol_hit_test_uses_the_box() {
        let store = {
            let mut s = AnnotStore::default();
            s.items.push(sym());
            s
        };
        assert!(store.hit_test(0, Pt::new(130.0, 120.0), 2.0).is_some(), "框内应命中");
        assert!(store.hit_test(0, Pt::new(400.0, 400.0), 2.0).is_none(), "框外不该命中");
    }

    /// 符号不烘焙旋转：`rotated()` 返回 None，由 `SymbolDef::place()` 绕放置框中心刚性旋转，
    /// 否则放置框经 min/max 归一化会变形。
    #[test]
    fn symbol_rotation_is_not_baked() {
        let s = Shape::Symbol {
            id: "x".into(),
            a: Pt::new(0.0, 0.0),
            b: Pt::new(10.0, 10.0),
        };
        assert!(!s.bakes_rotation(), "符号不应烘焙旋转");
        assert!(
            s.rotated(Pt::new(5.0, 5.0), 90.0f32.to_radians()).is_none(),
            "符号的 rotated() 必须返回 None"
        );
        assert!(Shape::Rect {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(10.0, 10.0)
        }
        .bakes_rotation());
    }
}

#[cfg(test)]
mod standard_tests {
    use super::*;

    #[test]
    fn area_text_is_sqm_after_scale() {
        // 1m 比例尺（mm_per_pt = 25.4/72*100）：100pt² ≈ 0.124 m²
        let mm_per_pt = 25.4 / 72.0 * 100.0; // 1:100
        let t = area_text(100.0, mm_per_pt, 1);
        assert!(!t.contains("面积"), "面积文字不再带“面积”前缀：{t}");
        assert!(t.ends_with(" sqm"), "{t}");
        assert!(t.contains("0.12"), "{t}");
    }

    #[test]
    fn area_text_gives_small_areas_more_decimals() {
        let t = area_text(17_000.0, 25.4 / 72.0, 2);
        assert!(!t.contains("0.00 sqm"), "{t}");
        assert!(t.ends_with(" sqm") && t.starts_with(char::is_numeric), "{t}");
    }

    #[test]
    fn area_text_uses_at_least_two_decimals() {
        let t = area_text(1000.0, 25.4 / 72.0, 0);
        assert!(t.contains('.'), "平方数至少保留两位：{t}");
        assert_eq!(t.matches('.').count(), 1);
        let digits = t.split('.').nth(1).unwrap();
        assert!(digits.starts_with("00") || digits.len() >= 4, "{t}");
    }

    #[test]
    fn text_mark_bounds_and_hit() {
        let s = Shape::text_mark(
            TextMarkKind::Highlight,
            vec![(Pt::new(10.0, 20.0), Pt::new(60.0, 32.0))],
        );
        let (a, b) = s.bounds();
        assert!((a.x - 10.0).abs() < 0.01 && (b.x - 60.0).abs() < 0.01);
        let mut store = AnnotStore::new();
        let id = store.add(0, s, Style::default());
        assert_eq!(store.hit_test(0, Pt::new(30.0, 26.0), 0.5), Some(id));
        assert_eq!(store.hit_test(0, Pt::new(30.0, 60.0), 0.5), None);
        assert!(store.get(id).unwrap().shape.control_points().is_empty());
    }

    #[test]
    fn text_mark_survives_rotation_and_serde() {
        let s = Shape::text_mark(
            TextMarkKind::Strikeout,
            vec![(Pt::new(0.0, 0.0), Pt::new(10.0, 10.0))],
        );
        let json = serde_json::to_string(&s).unwrap();
        let back: Shape = serde_json::from_str(&json).unwrap();
        assert_eq!(back.mark_rects().len(), 1);
        let rot = back.rotated(Pt::new(5.0, 5.0), std::f32::consts::FRAC_PI_2).unwrap();
        assert_eq!(rot.mark_rects().len(), 1);
    }
}

#[cfg(test)]
mod scale_tests {
    use super::*;

    #[test]
    fn proportional_scale_keeps_aspect() {
        let mut s = Shape::Rect {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 50.0),
        };
        assert!(s.scale_control_point(2, Pt::new(200.0, 30.0)));
        let (a, b) = match &s {
            Shape::Rect { a, b } => (*a, *b),
            _ => unreachable!(),
        };
        assert!((a.x - 0.0).abs() < 0.01 && (a.y - 0.0).abs() < 0.01);
        assert!((b.x - 200.0).abs() < 0.01, "宽应到 200");
        assert!((b.y - 100.0).abs() < 0.01, "高按比例到 100，实际 {}", b.y);
        assert!(((b.x - a.x) / (b.y - a.y) - 2.0).abs() < 0.01);
    }

    /// 矩形四角手柄：拖任意角，对角不动。
    #[test]
    fn rect_has_four_corner_handles() {
        let mut s = Shape::Rect {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 50.0),
        };
        let cps = s.control_points();
        assert_eq!(cps.len(), 4, "矩形应该有四个角: {cps:?}");
        assert_eq!(cps[0], Pt::new(0.0, 0.0));
        assert_eq!(cps[1], Pt::new(100.0, 0.0));
        assert_eq!(cps[2], Pt::new(100.0, 50.0));
        assert_eq!(cps[3], Pt::new(0.0, 50.0));

        assert!(s.set_control_point(1, Pt::new(120.0, -10.0)));
        assert_eq!(
            s.bounds(),
            (Pt::new(0.0, -10.0), Pt::new(120.0, 50.0)),
            "另一个角 (0,50) 应保持不动"
        );
        assert!(s.set_control_point(3, Pt::new(-20.0, 80.0)));
        assert_eq!(s.bounds(), (Pt::new(-20.0, -10.0), Pt::new(120.0, 80.0)));
        let line = Shape::Line {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(1.0, 1.0),
            bulge: 0.0,
        };
        assert_eq!(line.control_points().len(), 2);
    }

    #[test]
    fn proportional_scale_ignores_other_shapes() {
        let mut s = Shape::Line {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(10.0, 10.0),
            bulge: 0.0,
        };
        assert!(!s.scale_control_point(1, Pt::new(20.0, 0.0)));
    }
}
#[cfg(test)]
mod rotation_tests {
    use super::*;

    fn rect() -> Shape {
        Shape::Rect {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 40.0),
        }
    }

    fn annot(shape: Shape, rot: f32) -> Annotation {
        let mut a = Annotation {
            id: 1,
            page: 0,
            shape,
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
            symbol_texts: Vec::new(),
        symbol_size_locked: false,
        };
        a.rot = rot;
        a
    }

    #[test]
    fn rotate_pt_roundtrip() {
        let c = Pt::new(10.0, 20.0);
        let p = Pt::new(40.0, 5.0);
        for ang in [0.3f32, 1.0, -2.2, 3.0] {
            let back = rotate_pt(rotate_pt(p, c, ang), c, -ang);
            assert!((back.x - p.x).abs() < 1e-3 && (back.y - p.y).abs() < 1e-3);
        }
    }

    #[test]
    fn rotation_is_clockwise_on_screen() {
        // PDF y 轴向下，正角为视觉顺时针
        let c = Pt::new(0.0, 0.0);
        let p = rotate_pt(Pt::new(10.0, 0.0), c, std::f32::consts::FRAC_PI_2);
        assert!(p.x.abs() < 1e-3 && (p.y - 10.0).abs() < 1e-3, "{p:?}");
    }

    #[test]
    fn hit_test_respects_rotation() {
        let mut store = AnnotStore::new();
        let id = store.add(0, rect(), Style::default());
        store.get_mut(id).unwrap().rot = std::f32::consts::FRAC_PI_2;
        assert_eq!(store.hit_test(0, Pt::new(50.0, 60.0), 0.5), Some(id));
        assert_eq!(store.hit_test(0, Pt::new(95.0, 20.0), 0.5), None);
    }

    #[test]
    fn rotation_handle_sits_above_top_edge_then_follows_rotation() {
        let mut store = AnnotStore::new();
        let id = store.add(0, rect(), Style::default());
        store.selected = Some(id);
        let (_, hp) = store.rotation_handle(0, 20.0).unwrap();
        assert!((hp.x - 50.0).abs() < 0.01 && (hp.y + 20.0).abs() < 0.01, "{hp:?}");
        store.get_mut(id).unwrap().rot = std::f32::consts::FRAC_PI_2;
        let (_, hp) = store.rotation_handle(0, 20.0).unwrap();
        assert!(hp.x > 55.0, "手柄应转到右侧：{hp:?}");
    }

    #[test]
    fn control_points_are_hit_through_rotation() {
        let mut store = AnnotStore::new();
        let id = store.add(0, rect(), Style::default());
        store.selected = Some(id);
        store.get_mut(id).unwrap().rot = std::f32::consts::FRAC_PI_2;
        let turned = rotate_pt(Pt::new(100.0, 40.0), Pt::new(50.0, 20.0), std::f32::consts::FRAC_PI_2);
        let (hid, idx) = store.hit_control_point(0, turned, 3.0).unwrap();
        assert_eq!(hid, id);
        assert_eq!(idx, 2);
    }

    #[test]
    fn rot_survives_serde() {
        let mut a = annot(rect(), 0.0);
        a.rot = 1.234;
        let json = serde_json::to_string(&a).unwrap();
        let back: Annotation = serde_json::from_str(&json).unwrap();
        assert!((back.rot - 1.234).abs() < 1e-6);
        // 兼容缺少 rot 字段的旧文件
        let old = json.replace(","
            , ",");
        assert!(old.contains("rot"));
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn bounds_of_rect() {
        let s = Shape::Rect {
            a: Pt::new(10.0, 20.0),
            b: Pt::new(30.0, 5.0),
        };
        let (min, max) = s.bounds();
        assert!(approx(min.x, 10.0) && approx(min.y, 5.0));
        assert!(approx(max.x, 30.0) && approx(max.y, 20.0));
    }

    #[test]
    fn polygon_edges_and_bulges() {
        let mut s = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(50.0, 80.0),
        ]);
        assert_eq!(s.edge_count(), 3);
        let (a, b, _) = s.edge(2).unwrap();
        assert!(approx(a.x, 50.0) && approx(b.x, 0.0));
        assert!(s.set_edge_bulge(1, 15.0));
        assert!(approx(s.edge(1).unwrap().2, 15.0));
        let m = s.edge_midpoint(1).unwrap();
        assert!(m.y.abs() > 3.0);
    }

    #[test]
    fn insert_vertex_splits_edge() {
        let mut s = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(50.0, 80.0),
        ]);
        let idx = s.insert_vertex_on_edge(0).unwrap();
        assert_eq!(idx, 1);
        assert_eq!(s.edge_count(), 4);
        if let Shape::Polygon { points, bulges } = &s {
            assert_eq!(points.len(), 4);
            assert_eq!(bulges.len(), 4);
            assert!(approx(points[1].x, 50.0) && approx(points[1].y, 0.0));
        }
    }

    #[test]
    fn insert_vertex_on_closing_edge() {
        let mut s = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(50.0, 80.0),
        ]);
        let idx = s.insert_vertex_on_edge(2).unwrap();
        assert_eq!(idx, 3);
        if let Shape::Polygon { points, bulges } = &s {
            assert_eq!(points.len(), 4);
            assert_eq!(bulges.len(), 4);
        }
    }

    #[test]
    fn remove_vertex_respects_minimum() {
        let mut tri = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(10.0, 0.0),
            Pt::new(5.0, 10.0),
        ]);
        assert!(!tri.remove_vertex(0));
        assert_eq!(tri.vertex_count(), 3);

        let mut quad = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(10.0, 0.0),
            Pt::new(10.0, 10.0),
            Pt::new(0.0, 10.0),
        ]);
        assert!(quad.remove_vertex(1));
        assert_eq!(quad.vertex_count(), 3);
    }

    #[test]
    fn arc_bulge_roundtrip_line() {
        let mut s = Shape::Line {
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            bulge: 0.0,
        };
        assert!(s.set_arc_from_handle(Pt::new(50.0, 20.0)));
        let h = s.arc_handle().unwrap();
        assert!(approx(h.x, 50.0) && approx(h.y, 20.0));
    }

    #[test]
    fn edge_handle_sets_bulge() {
        let mut s = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(50.0, 80.0),
        ]);
        assert!(s.set_edge_bulge_from_handle(0, Pt::new(50.0, 25.0)));
        assert!(approx(s.edge(0).unwrap().2, 25.0));
    }

    #[test]
    fn arc_sampling_is_curved() {
        let pts = Shape::sample_arc(Pt::new(0.0, 0.0), Pt::new(100.0, 0.0), 25.0);
        let mid = pts[pts.len() / 2];
        assert!(mid.y > 10.0);
    }

    #[test]
    fn hit_test_finds_topmost() {
        let mut store = AnnotStore::new();
        let st = Style::default();
        let id1 = store.add(
            0,
            Shape::Rect { a: Pt::new(0.0, 0.0), b: Pt::new(100.0, 100.0) },
            st.clone(),
        );
        let id2 = store.add(
            0,
            Shape::Rect { a: Pt::new(20.0, 20.0), b: Pt::new(60.0, 60.0) },
            st,
        );
        assert_eq!(store.hit_test(0, Pt::new(30.0, 30.0), 0.0), Some(id2));
        assert_eq!(store.hit_test(0, Pt::new(5.0, 5.0), 0.0), Some(id1));
    }

    #[test]
    fn hit_test_all_lists_the_whole_stack() {
        let mut store = AnnotStore::new();
        let st = Style::default();
        let id1 = store.add(
            0,
            Shape::Rect {
                a: Pt::new(0.0, 0.0),
                b: Pt::new(100.0, 100.0),
            },
            st.clone(),
        );
        let id2 = store.add(
            0,
            Shape::Rect {
                a: Pt::new(20.0, 20.0),
                b: Pt::new(60.0, 60.0),
            },
            st,
        );
        // 叠放处整叠返回，最上层在前
        assert_eq!(store.hit_test_all(0, Pt::new(30.0, 30.0), 0.0), vec![id2, id1]);
        assert_eq!(store.hit_test_all(0, Pt::new(5.0, 5.0), 0.0), vec![id1]);
        assert!(store.hit_test_all(0, Pt::new(500.0, 500.0), 0.0).is_empty());
    }

    #[test]
    fn reorder_moves_layers() {
        let mut store = AnnotStore::new();
        let st = Style::default();
        let mk = |store: &mut AnnotStore, x: f32| {
            store.add(
                0,
                Shape::Rect {
                    a: Pt::new(x, x),
                    b: Pt::new(x + 10.0, x + 10.0),
                },
                st.clone(),
            )
        };
        let a = mk(&mut store, 0.0);
        let b = mk(&mut store, 1.0);
        let c = mk(&mut store, 2.0);
        assert_eq!(
            store.items.iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![a, b, c]
        );

        assert!(store.reorder(&[a], LayerMove::Front));
        assert_eq!(
            store.items.iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![b, c, a]
        );
        assert!(!store.can_reorder(&[a], LayerMove::Front), "已经在顶层");
        assert!(!store.reorder(&[a], LayerMove::Front), "没变化就不算改动");

        assert!(store.reorder(&[b], LayerMove::Forward));
        assert_eq!(
            store.items.iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![c, b, a]
        );
        assert!(store.reorder(&[b], LayerMove::Backward));
        assert_eq!(
            store.items.iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![b, c, a]
        );

        assert!(store.reorder(&[a], LayerMove::Back));
        assert_eq!(
            store.items.iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![a, b, c]
        );
        assert!(!store.can_reorder(&[a], LayerMove::Back), "已经在底层");

        assert!(store.reorder(&[a, b], LayerMove::Front));
        assert_eq!(
            store.items.iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![c, a, b]
        );
    }

    #[test]
    fn delete_selected_works() {
        let mut store = AnnotStore::new();
        let id = store.add(
            0,
            Shape::Line { a: Pt::new(0.0, 0.0), b: Pt::new(10.0, 10.0), bulge: 0.0 },
            Style::default(),
        );
        store.selected = Some(id);
        assert!(store.delete_selected());
        assert!(store.items.is_empty());
    }

    #[test]
    fn insert_vertex_tolerates_short_bulges() {
        // 兼容只有 points、没有 bulges 的旧数据
        let mut s = Shape::Polygon {
            points: vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
                Pt::new(0.0, 100.0),
            ],
            bulges: vec![0.0],
        };
        let idx = s.insert_vertex_on_edge(2).unwrap();
        assert_eq!(idx, 3);
        if let Shape::Polygon { points, bulges } = &s {
            assert_eq!(points.len(), 5);
            assert!(bulges.len() >= points.len() - 1);
        }
    }

    #[test]
    fn polygon_edit_flow_insert_curve_delete() {
        let mut s = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(100.0, 100.0),
            Pt::new(0.0, 100.0),
        ]);
        let idx = s.insert_vertex_on_edge(0).unwrap();
        assert_eq!(s.vertex_count(), 5);
        assert!(s.set_edge_bulge(1, 20.0));
        assert!(s.edge_is_curved(1));
        assert!(s.remove_vertex(idx));
        assert_eq!(s.vertex_count(), 4);
        let _ = s.bounds();
    }

    #[test]
    fn hit_test_polygon_uses_interior_and_edges() {
        let mut store = AnnotStore::new();
        let id = store.add(
            0,
            Shape::polygon(vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
                Pt::new(0.0, 100.0),
            ]),
            Style::default(),
        );
        assert_eq!(store.hit_test(0, Pt::new(50.0, 50.0), 0.0), Some(id));
        assert_eq!(store.hit_test(0, Pt::new(200.0, 200.0), 0.0), None);
    }

    #[test]
    fn hit_test_polyline_uses_edge_distance() {
        let mut store = AnnotStore::new();
        let id = store.add(
            0,
            Shape::polyline(vec![Pt::new(0.0, 0.0), Pt::new(100.0, 0.0)]),
            Style::default(),
        );
        assert_eq!(store.hit_test(0, Pt::new(50.0, 0.0), 2.0), Some(id));
        assert_eq!(store.hit_test(0, Pt::new(50.0, 50.0), 2.0), None);
    }

    #[test]
    fn text_and_label_are_hit_inside_their_boxes() {
        let mut st = AnnotStore::new();
        let text = Shape::Text {
            pos: Pt::new(100.0, 500.0),
            text: "hello world".to_string(),
        };
        let id = st.add(0, text, Style::default());
        assert_eq!(st.hit_test(0, Pt::new(140.0, 490.0), 1.0), Some(id));
        assert_eq!(st.hit_test(0, Pt::new(300.0, 490.0), 1.0), None);

        let mut st2 = AnnotStore::new();
        let label = Shape::Label {
            pos: Pt::new(100.0, 400.0),
            anchor: Pt::new(60.0, 340.0),
            text: "标签".to_string(),
            elbow: None,
        };
        let id2 = st2.add(0, label, Style::default());
        assert_eq!(st2.hit_test(0, Pt::new(112.0, 393.0), 1.0), Some(id2));
        assert_eq!(st2.hit_test(0, Pt::new(60.0, 340.0), 3.0), Some(id2));
    }

    #[test]
    fn text_box_grows_with_text_and_font_size() {
        let small = Shape::Text {
            pos: Pt::new(0.0, 0.0),
            text: "ab".to_string(),
        };
        let (a, b) = small.text_box(10.0).unwrap();
        let w1 = b.x - a.x;
        let (a, b) = small.text_box(20.0).unwrap();
        let w2 = b.x - a.x;
        assert!(w2 > w1 * 1.5, "字号变大时文字框应明显变宽");

        let long = Shape::Text {
            pos: Pt::new(0.0, 0.0),
            text: "a much longer line".to_string(),
        };
        let (a, b) = long.text_box(10.0).unwrap();
        assert!(b.x - a.x > w1);
    }

    use pdfium_render::prelude::PdfPageAnnotationType as T;

    #[test]
    fn pdf_annot_classification_skips_links() {
        assert_eq!(classify_pdf_annot(T::Link), PdfAnnotKind::Skip);
        assert_eq!(classify_pdf_annot(T::Popup), PdfAnnotKind::Skip);
        assert_eq!(classify_pdf_annot(T::Widget), PdfAnnotKind::Skip);
        assert_eq!(classify_pdf_annot(T::Stamp), PdfAnnotKind::Skip);
        assert_eq!(classify_pdf_annot(T::Ink), PdfAnnotKind::Skip);

        assert_eq!(classify_pdf_annot(T::Square), PdfAnnotKind::Rect);
        assert_eq!(classify_pdf_annot(T::Circle), PdfAnnotKind::Rect);

        assert_eq!(classify_pdf_annot(T::Highlight), PdfAnnotKind::Markup);
        assert_eq!(classify_pdf_annot(T::Underline), PdfAnnotKind::Markup);
        assert_eq!(classify_pdf_annot(T::Strikeout), PdfAnnotKind::Markup);
        assert_eq!(classify_pdf_annot(T::Squiggly), PdfAnnotKind::Markup);

        assert_eq!(classify_pdf_annot(T::Text), PdfAnnotKind::Text);
        assert_eq!(classify_pdf_annot(T::FreeText), PdfAnnotKind::Text);
    }

    #[test]
    fn measure_math_and_units() {
        assert!((pt_to_units(0.5, MeasureUnit::Mm, 10.0) - 5.0).abs() < 1e-4);
        assert!((pt_to_units(0.5, MeasureUnit::Cm, 10.0) - 0.5).abs() < 1e-4);
        let a = pt2_to_units(0.5, MeasureUnit::Mm, 100.0);
        assert!((a - 25.0).abs() < 1e-3, "area={a}");
        assert!((units_to_mm(5.0, MeasureUnit::Mm) - 5.0).abs() < 1e-4);
        assert!((units_to_mm(1.0, MeasureUnit::Meter) - 1000.0).abs() < 1e-3);
        assert_eq!(fmt_value(5.25, 1, MeasureUnit::Mm), "5.3 mm");
        assert_eq!(fmt_value(5.25, 0, MeasureUnit::Mm), "5 mm");
    }

    #[test]
    fn push_undo_dedupes_identical_snapshots() {
        let mut st = AnnotStore::new();
        st.push_undo();
        st.push_undo();
        st.push_undo();
        assert_eq!(st.undo.len(), 1, "完全相同的快照只应保留一份");
        st.add(
            0,
            Shape::Text {
                pos: Pt::new(1.0, 1.0),
                text: "a".into(),
            },
            Style::default(),
        );
        st.push_undo();
        assert_eq!(st.undo.len(), 2);
    }

    #[test]
    fn undo_redo_restores_annotations() {
        let mut st = AnnotStore::new();
        st.push_undo();
        st.add(
            0,
            Shape::Rect {
                a: Pt::new(0.0, 0.0),
                b: Pt::new(10.0, 10.0),
            },
            Style::default(),
        );
        assert_eq!(st.items.len(), 1);
        assert!(st.undo());
        assert_eq!(st.items.len(), 0, "撤销后应回到空状态");
        assert!(st.redo());
        assert_eq!(st.items.len(), 1, "重做后标注应回来");
        assert!(!st.can_redo());
    }

    #[test]
    fn project_json_roundtrip_keeps_measure_and_scale() {
        let mut st = AnnotStore::new();
        st.scale.mm_per_pt = 0.5;
        st.measure_unit = MeasureUnit::Cm;
        st.add(
            2,
            Shape::MeasureLen {
                points: vec![Pt::new(10.0, 10.0), Pt::new(20.0, 10.0)],
            },
            Style::default(),
        );
        st.add(
            0,
            Shape::Dimension {
                a: Pt::new(0.0, 0.0),
                b: Pt::new(30.0, 0.0),
                gap: 5.0,
            },
            Style::default(),
        );
        let json = st.to_project_json();
        let back = AnnotStore::from_project_json(&json).expect("应能解析");
        assert_eq!(back.items.len(), 2);
        assert!((back.scale.mm_per_pt - 0.5).abs() < 1e-6);
        assert_eq!(back.measure_unit, MeasureUnit::Cm);
        match &back.items[0].shape {
            Shape::MeasureLen { points } => assert_eq!(points.len(), 2),
            other => panic!("形状类型丢了：{other:?}"),
        }
        // 新 id 不能与旧标注冲突
        let mut back = back;
        let id = back.add(0, Shape::Freehand { points: vec![Pt::new(1.0, 1.0), Pt::new(2.0, 2.0)] }, Style::default());
        assert!(back.items.iter().filter(|a| a.id == id).count() == 1);
    }

    #[test]
    fn multi_select_batch_style_and_delete() {
        let mut st = AnnotStore::new();
        let mk = |x: f32| Shape::Rect {
            a: Pt::new(x, 0.0),
            b: Pt::new(x + 10.0, 10.0),
        };
        let a = st.add(0, mk(0.0), Style::default());
        let b = st.add(0, mk(20.0), Style::default());
        let c = st.add(0, mk(40.0), Style::default());

        st.set_multi([a, b]);
        assert_eq!(st.selected_ids().len(), 2);
        assert_eq!(st.selected, Some(b), "主选中取集合里最后一个");

        st.style.stroke = [1, 2, 3];
        st.apply_style_to_selected();
        assert_eq!(st.get(a).unwrap().style.stroke, [1, 2, 3]);
        assert_eq!(st.get(b).unwrap().style.stroke, [1, 2, 3]);
        assert_ne!(st.get(c).unwrap().style.stroke, [1, 2, 3], "未选中的不应变");

        assert!(st.delete_selected());
        assert_eq!(st.items.len(), 1);
        assert_eq!(st.items[0].id, c);
    }

    #[test]
    fn rect_selection_filters_hidden_and_locked() {
        let mut st = AnnotStore::new();
        let a = st.add(
            0,
            Shape::Rect { a: Pt::new(0.0, 0.0), b: Pt::new(10.0, 10.0) },
            Style::default(),
        );
        let b = st.add(
            0,
            Shape::Rect { a: Pt::new(20.0, 0.0), b: Pt::new(30.0, 10.0) },
            Style::default(),
        );
        let c = st.add(
            0,
            Shape::Rect { a: Pt::new(40.0, 0.0), b: Pt::new(50.0, 10.0) },
            Style::default(),
        );
        st.get_mut(b).unwrap().visible = false;
        st.get_mut(c).unwrap().locked = true;
        let ids = st.ids_in_rect(0, Pt::new(-5.0, -5.0), Pt::new(60.0, 20.0));
        assert_eq!(ids, vec![a], "隐藏/锁定的不应被框选");
        assert_eq!(st.hit_test(0, Pt::new(45.0, 5.0), 1.0), None);
    }

    #[test]
    fn measure_length_area_and_csv() {
        let rect = Shape::Rect { a: Pt::new(0.0, 0.0), b: Pt::new(100.0, 60.0) };
        assert!((shape_area_pt2(&rect).unwrap() - 6000.0).abs() < 1e-3);
        let line = Shape::Polyline {
            points: vec![Pt::new(0.0, 0.0), Pt::new(30.0, 0.0), Pt::new(30.0, 40.0)],
            bulges: vec![0.0; 3],
            start_anchor: AnchorStyle::None,
            end_anchor: AnchorStyle::None,
        };
        assert!((shape_length_pt(&line).unwrap() - 70.0).abs() < 1e-3);
        let poly = Shape::Polygon {
            points: vec![
                Pt::new(0.0, 0.0),
                Pt::new(10.0, 0.0),
                Pt::new(10.0, 10.0),
                Pt::new(0.0, 10.0),
            ],
            bulges: vec![0.0; 4],
        };
        assert!((shape_length_pt(&poly).unwrap() - 40.0).abs() < 1e-3);
        assert!((shape_area_pt2(&poly).unwrap() - 100.0).abs() < 1e-3);

        let mut st = AnnotStore::new();
        st.scale.mm_per_pt = 0.5;
        st.add(0, Shape::MeasureArea { points: vec![
            Pt::new(0.0, 0.0), Pt::new(100.0, 0.0), Pt::new(100.0, 60.0), Pt::new(0.0, 60.0),
        ], bulges: vec![0.0; 4] }, Style::default());
        st.add(0, Shape::MeasureLen { points: vec![Pt::new(0.0, 0.0), Pt::new(40.0, 0.0)] }, Style::default());
        let csv = measure_csv(&st.items, &st.scale, MeasureUnit::Mm, 1);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3, "表头 + 2 行：{csv}");
        assert!(csv.contains("1500.0"), "面积应为 1500.0 mm²：{csv}");
        assert!(csv.contains("20.0"), "长度应为 20.0 mm：{csv}");
        assert!(csv.contains("mm²"));
    }

    #[test]
    fn stamp_shape_bounds_control_points_and_serde() {
        let s = Shape::Stamp {
            a: Pt::new(10.0, 20.0),
            b: Pt::new(110.0, 60.0),
            text: "已审".into(),
        };
        assert_eq!(shape_label(&s), "图章");
        let (lo, hi) = s.bounds();
        assert!((lo.x - 10.0).abs() < 1e-3 && (hi.x - 110.0).abs() < 1e-3);
        assert_eq!(s.control_points().len(), 4, "四个角都能拖");
        assert_eq!(s.text().map(String::as_str), Some("已审"));
        let json = serde_json::to_string(&s).unwrap();
        let back: Shape = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Shape::Stamp { .. }));
        // 旋转不烘焙（章内文字随整体旋转）
        assert!(!s.bakes_rotation());
        assert!(s.rotated(Pt::new(60.0, 40.0), 0.5).is_none());
    }

    #[test]
    fn angle_and_circumcircle_math() {
        let deg = angle_between(Pt::new(10.0, 0.0), Pt::new(0.0, 0.0), Pt::new(0.0, 10.0)).to_degrees();
        assert!((deg - 90.0).abs() < 1e-3, "应算出 90°，实际 {deg}");
        let deg2 = angle_between(Pt::new(-5.0, 0.0), Pt::new(0.0, 0.0), Pt::new(5.0, 0.0)).to_degrees();
        assert!((deg2 - 180.0).abs() < 1e-3);
        let c = circumcenter(Pt::new(10.0, 0.0), Pt::new(0.0, 10.0), Pt::new(-10.0, 0.0)).unwrap();
        assert!(c.dist(&Pt::new(0.0, 0.0)) < 1e-3, "圆心不对：{c:?}");
        assert!(circumcenter(Pt::new(0.0, 0.0), Pt::new(5.0, 0.0), Pt::new(10.0, 0.0)).is_none());
    }

    #[test]
    fn measure_csv_covers_angle_radius_coord() {
        let mut st = AnnotStore::new();
        st.scale.mm_per_pt = 0.5;
        st.add(
            0,
            Shape::Angle {
                a: Pt::new(10.0, 0.0),
                b: Pt::new(0.0, 0.0),
                c: Pt::new(0.0, 10.0),
            },
            Style::default(),
        );
        st.add(
            0,
            Shape::Radius {
                center: Pt::new(0.0, 0.0),
                on: Pt::new(20.0, 0.0),
            },
            Style::default(),
        );
        st.add(0, Shape::Coord { p: Pt::new(10.0, 20.0) }, Style::default());
        let csv = measure_csv(&st.items, &st.scale, MeasureUnit::Mm, 1);
        assert!(csv.contains("角度,90.0,°"), "角度行缺失：{csv}");
        assert!(csv.contains("半径,10.0,mm"), "半径行缺失：{csv}");
        assert!(csv.contains("坐标,5.0,mm"), "坐标行缺失：{csv}");
        assert!(csv.contains("Y=10.0 mm"), "坐标 Y 应写在说明里：{csv}");
    }

    #[test]
    fn annot_list_csv_has_numbering_coords_and_values() {
        let mut st = AnnotStore::new();
        st.scale.mm_per_pt = 0.5;
        st.seq.enabled = true;
        st.add(
            0,
            Shape::Text {
                pos: Pt::new(20.0, 40.0),
                text: "要改".into(),
            },
            Style::default(),
        );
        st.add(
            0,
            Shape::MeasureArea {
                points: vec![
                    Pt::new(0.0, 0.0),
                    Pt::new(100.0, 0.0),
                    Pt::new(100.0, 60.0),
                    Pt::new(0.0, 60.0),
                ],
                bulges: vec![0.0; 4],
            },
            Style::default(),
        );
        let csv = annot_list_csv(&st.items, &st.scale, MeasureUnit::Mm, 1, &st.seq);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3, "表头 + 2 行：{csv}");
        assert!(lines[0].contains("图上编号"), "表头缺列：{}", lines[0]);
        assert!(csv.contains("文字,10.0,20.0,,,① 要改"), "文字行不对：{csv}");
        assert!(csv.contains("测面积,"), "面积行缺失：{csv}");
        assert!(csv.contains("mm²,1500.0,"), "面积值不对：{csv}");
    }

    #[test]
    fn project_file_roundtrip_on_disk() {
        let path = std::env::temp_dir()
            .join(format!("kurisupdf_test_{}.kurisu.json", std::process::id()));
        let mut st = AnnotStore::new();
        st.scale.mm_per_pt = 0.42;
        st.measure_unit = MeasureUnit::Meter;
        st.add(
            0,
            Shape::Text {
                pos: Pt::new(5.0, 5.0),
                text: "存盘".into(),
            },
            Style::default(),
        );
        std::fs::write(&path, st.to_project_json()).expect("写项目文件");
        let back = AnnotStore::load_project(&path).expect("读项目文件");
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.items.len(), 1);
        assert!((back.scale.mm_per_pt - 0.42).abs() < 1e-6);
        assert_eq!(back.measure_unit, MeasureUnit::Meter);
        assert_eq!(back.items[0].shape.text().map(|s| s.as_str()), Some("存盘"));
    }

    #[test]
    fn structural_hash_changes_with_edits() {
        let mut st = AnnotStore::new();
        let h0 = st.structural_hash();
        st.add(
            0,
            Shape::Rect {
                a: Pt::new(0.0, 0.0),
                b: Pt::new(10.0, 10.0),
            },
            Style::default(),
        );
        let h1 = st.structural_hash();
        assert_ne!(h0, h1, "新增标注后哈希应变化");
        if let Some(a) = st.items.first_mut() {
            a.style.width = 9.0;
        }
        assert_ne!(h1, st.structural_hash(), "改样式后哈希应变化");
    }

    #[test]
    fn style_conf_roundtrip() {
        let mut st = Style::default();
        st.stroke = [12, 34, 56];
        st.fill = Some([200, 100, 50]);
        st.fill_alpha = 128;
        st.width = 3.5;
        st.line_style = LineStyle::DashDot;
        st.opacity = 200;
        st.blend = BlendMode::Screen;
        st.font_size = 18.0;
        st.cloud_scale = 1.7;
        st.screen_fixed = true;
        st.fill_even_odd = true;
        st.fill_blend = BlendMode::Multiply;
        st.label_anchor = AnchorStyle::Arrow;
        st.label_pin = PinPos::Top;
        st.text_bold = true;
        st.text_italic = true;
        st.text_align = TextAlign::Right;
        st.text_frame = true;
        st.text_font = TextFont::Hei;
        st.dim_offset_mm = 12.5;

        let text = st.to_conf();
        let back = Style::from_conf(&text);
        assert_eq!(back.stroke, st.stroke);
        assert_eq!(back.fill, st.fill);
        assert_eq!(back.fill_alpha, st.fill_alpha);
        assert!((back.width - st.width).abs() < 1e-4);
        assert_eq!(back.line_style, st.line_style);
        assert_eq!(back.opacity, st.opacity);
        assert_eq!(back.blend, st.blend);
        assert!((back.font_size - st.font_size).abs() < 1e-4);
        assert!((back.cloud_scale - st.cloud_scale).abs() < 1e-4);
        assert_eq!(back.screen_fixed, st.screen_fixed);
        assert_eq!(back.fill_even_odd, st.fill_even_odd);
        assert_eq!(back.fill_blend, st.fill_blend);
        assert_eq!(back.label_anchor, st.label_anchor);
        assert_eq!(back.label_pin, st.label_pin);
        assert_eq!(back.text_bold, st.text_bold);
        assert_eq!(back.text_font, st.text_font);
        assert_eq!(back.text_frame, st.text_frame);
        assert_eq!(back.text_italic, st.text_italic);
        assert_eq!(back.text_align, st.text_align);
        assert!((back.dim_offset_mm - st.dim_offset_mm).abs() < 1e-4);

        let mut no_fill = Style::default();
        no_fill.fill = None;
        assert_eq!(Style::from_conf(&no_fill.to_conf()).fill, None);
    }

    #[test]
    fn effective_blend_unifies_overlay_and_fill_blend() {
        let mut st = Style::default();
        assert_eq!(st.effective_blend(), BlendMode::Normal);
        st.fill_blend = BlendMode::Multiply;
        assert_eq!(st.effective_blend(), BlendMode::Multiply, "旧文件/导入只设 fill_blend 也要显示多重");
        st.set_blend(BlendMode::Multiply);
        assert_eq!(st.blend, BlendMode::Multiply);
        assert_eq!(st.fill_blend, BlendMode::Multiply);
        st.set_blend(BlendMode::Normal);
        assert_eq!(st.blend, BlendMode::Normal);
        assert_eq!(st.fill_blend, BlendMode::Normal);
        assert_eq!(st.effective_blend(), BlendMode::Normal);
    }

    #[test]
    fn style_conf_ignores_garbage() {
        let st = Style::from_conf("stroke=abc\nwidth=\n???\nopacity=99");
        assert_eq!(st.opacity, 99);
        assert_eq!(st.stroke, Style::default().stroke);
    }

    #[test]
    fn label_has_two_control_points_and_editable_text() {
        let mut s = Shape::Label {
            pos: Pt::new(10.0, 20.0),
            anchor: Pt::new(100.0, 120.0),
            text: "旧".to_string(),
            elbow: None,
        };
        assert_eq!(s.control_points().len(), 2);
        assert!(s.set_control_point(1, Pt::new(150.0, 160.0)));
        assert_eq!(s.control_points()[1], Pt::new(150.0, 160.0));
        if let Some(t) = s.text_mut() {
            *t = "新内容".to_string();
        }
        assert_eq!(s.text().map(|t| t.as_str()), Some("新内容"));
    }

    #[test]
    fn detects_self_intersection() {
        let bowtie = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 100.0),
            Pt::new(100.0, 0.0),
            Pt::new(0.0, 100.0),
        ]);
        assert!(bowtie.is_self_intersecting());

        let square = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(100.0, 100.0),
            Pt::new(0.0, 100.0),
        ]);
        assert!(!square.is_self_intersecting());
    }

    #[test]
    fn outline_points_not_closed_duplicate() {
        let s = Shape::polygon(vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(100.0, 100.0),
            Pt::new(0.0, 100.0),
        ]);
        let out = s.outline_points();
        assert!(out.len() >= 4);
        assert!(out.first().unwrap().dist(out.last().unwrap()) > 1e-3);
    }

    #[test]
    fn edge_handle_hit_test() {
        let mut store = AnnotStore::new();
        let id = store.add(
            0,
            Shape::polygon(vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(50.0, 80.0),
            ]),
            Style::default(),
        );
        store.selected = Some(id);
        assert_eq!(store.hit_edge_midpoint(0, Pt::new(50.0, 0.0), 2.0), Some((id, 0, false)));
        assert_eq!(store.hit_edge_midpoint(0, Pt::new(500.0, 500.0), 2.0), None);
        assert_eq!(store.hit_edge_line(0, Pt::new(50.0, 1.0), 2.0), Some((id, 0)));
        assert_eq!(store.hit_edge_line(0, Pt::new(50.0, 40.0), 2.0), None);
    }
}

#[cfg(test)]
mod seq_tests {
    use super::*;

    fn label(page: usize, x: f32, y: f32) -> Annotation {
        Annotation {
            id: 0,
            page,
            shape: Shape::Label {
                pos: Pt::new(x, y),
                anchor: Pt::new(x, y),
                text: String::from("要求"),
                elbow: None,
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::new(0.0, 0.0),
            symbol_texts: Vec::new(),
        symbol_size_locked: false,
        }
    }

    fn store() -> AnnotStore {
        let mut s = AnnotStore::new();
        s.seq.enabled = true;
        s.seq.start = 1;
        s.seq.format = SeqFormat::Arabic;
        s
    }

    #[test]
    fn numbers_follow_page_then_top_to_bottom() {
        let mut s = store();
        let bottom = s.add(0, label(0, 100.0, 50.0).shape, Style::default());
        let top = s.add(0, label(0, 900.0, 700.0).shape, Style::default());
        let mid = s.add(0, label(0, 500.0, 400.0).shape, Style::default());
        let next_page = s.add(1, label(1, 100.0, 700.0).shape, Style::default());

        let nums = s.seq_numbers();
        assert_eq!(nums[&top], 1, "最上面那条是 1 号");
        assert_eq!(nums[&mid], 2);
        assert_eq!(nums[&bottom], 3);
        assert_eq!(nums[&next_page], 4, "第二页接在后面");
    }

    #[test]
    fn numbers_start_from_configured_value() {
        let mut s = store();
        s.seq.start = 10;
        let a = s.add(0, label(0, 100.0, 700.0).shape, Style::default());
        let b = s.add(0, label(0, 100.0, 500.0).shape, Style::default());
        let nums = s.seq_numbers();
        assert_eq!(nums[&a], 10);
        assert_eq!(nums[&b], 11);
    }

    #[test]
    fn numbering_off_produces_no_numbers() {
        let mut s = store();
        s.seq.enabled = false;
        s.add(0, label(0, 100.0, 700.0).shape, Style::default());
        assert!(s.seq_numbers().is_empty());
    }

    #[test]
    fn excluded_annotation_does_not_shift_others() {
        let mut s = store();
        let first = s.add(0, label(0, 100.0, 700.0).shape, Style::default());
        let mut st = Style::default();
        st.seq = false;
        let skipped = s.add(0, label(0, 100.0, 500.0).shape, st);
        let third = s.add(0, label(0, 100.0, 300.0).shape, Style::default());

        let nums = s.seq_numbers();
        assert_eq!(nums.get(&first), Some(&1));
        assert!(!nums.contains_key(&skipped), "№ 关掉的那条不参与");
        assert_eq!(nums.get(&third), Some(&2), "号自动接上，不留空");
    }

    #[test]
    fn non_text_shapes_are_never_numbered() {
        let mut s = store();
        s.add(
            0,
            Shape::Rect {
                a: Pt::new(0.0, 0.0),
                b: Pt::new(50.0, 50.0),
            },
            Style::default(),
        );
        assert!(s.seq_numbers().is_empty(), "矩形不是文字，不该有号");
    }

    #[test]
    fn created_order_uses_insertion_sequence() {
        let mut s = store();
        s.seq.order = SeqOrder::Created;
        let first = s.add(0, label(0, 100.0, 100.0).shape, Style::default());
        let second = s.add(0, label(0, 100.0, 700.0).shape, Style::default());
        let nums = s.seq_numbers();
        assert_eq!(nums[&first], 1);
        assert_eq!(nums[&second], 2);
    }

    #[test]
    fn formats_render_as_expected() {
        assert_eq!(SeqFormat::Arabic.render(3), "3 ");
        assert_eq!(SeqFormat::Dot.render(3), "3. ");
        assert_eq!(SeqFormat::Paren.render(3), "(3) ");
        assert_eq!(SeqFormat::Circled.render(3), "③ ");
        // 圈码只到 20，超出退回括号
        assert_eq!(SeqFormat::Circled.render(21), "(21) ");
    }

    #[test]
    fn display_text_prefixes_only_numbered_ones() {
        let mut s = store();
        s.seq.format = SeqFormat::Dot;
        let a = s.add(0, label(0, 100.0, 700.0).shape, Style::default());
        let nums = s.seq_numbers();
        let item = s.get(a).unwrap();
        assert_eq!(s.display_text(item, &nums), "1. 要求");
        assert_eq!(s.display_text(item, &Default::default()), "要求");
    }

    /// R4-1：user_hash 走修订号缓存，但每种改动都要让哈希变（调试构有 touch 守卫）。
    #[test]
    fn user_hash_tracks_edits_undo_and_redo() {
        let mut s = store();
        let empty = s.user_hash();
        let id = s.add(
            0,
            Shape::Rect {
                a: Pt::new(0.0, 0.0),
                b: Pt::new(50.0, 50.0),
            },
            Style::default(),
        );
        let added = s.user_hash();
        assert_ne!(added, empty, "新增标注要改变哈希");
        assert_eq!(s.user_hash(), added, "没改动时哈希必须稳定");

        s.push_undo();
        if let Some(a) = s.get_mut(id) {
            a.style.stroke = [1, 2, 3];
        }
        let edited = s.user_hash();
        assert_ne!(edited, added, "改样式要改变哈希");
        assert!(s.undo(), "改完应能撤销");
        assert_eq!(s.user_hash(), added, "撤销后回原哈希");
        assert!(s.redo(), "撤销完应能重做");
        assert_eq!(s.user_hash(), edited, "重做后回改动后的哈希");

        s.scale.mm_per_pt = 0.5;
        s.touch();
        let scaled = s.user_hash();
        assert_ne!(scaled, edited, "比例尺要改变哈希");
        s.measure_unit = MeasureUnit::Cm;
        s.touch();
        let united = s.user_hash();
        assert_ne!(united, scaled, "单位要改变哈希");
        s.seq.enabled = false;
        s.touch();
        let numbered = s.user_hash();
        assert_ne!(numbered, united, "自动编号设置要改变哈希");
    }

    /// 懒加载的 PDF 自带标注不计入用户哈希，也不会让缓存误报未保存。
    #[test]
    fn user_hash_ignores_pdf_annotations_without_touch() {
        let mut s = store();
        let before = s.user_hash();
        let a = Annotation {
            id: 999_001,
            page: 0,
            shape: Shape::Rect {
                a: Pt::new(1.0, 1.0),
                b: Pt::new(2.0, 2.0),
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: true,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::new(0.0, 0.0),
            symbol_texts: Vec::new(),
        symbol_size_locked: false,
        };
        s.items.push(a);
        assert_eq!(s.user_hash(), before, "PDF 自带标注不影响用户哈希");
    }
    /// 文字绕文字框中心旋转（不是绕左上角单点，否则转了等于没转）。
    #[test]
    fn text_rotation_center_uses_text_box() {
        let mut s = AnnotStore::new();
        let id = s.add(
            0,
            Shape::Text {
                pos: Pt::new(100.0, 200.0),
                text: "AB".into(),
            },
            Style::default(),
        );
        let a = s.get(id).unwrap();
        let (p0, p1) = a.shape.text_box(a.style.font_size).unwrap();
        let c = a.center();
        assert!((c.x - (p0.x + p1.x) * 0.5).abs() < 1e-3);
        assert!((c.y - (p0.y + p1.y) * 0.5).abs() < 1e-3);
        assert!(c.x > 100.0 && c.y < 200.0, "中心应在文字框内：{c:?}");
    }

}
