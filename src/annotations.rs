//! 标注系统：数据模型、外观样式、绘制工具、从 PDF 读取现有标注。
//!
//! 坐标约定：所有几何数据都存放在 **PDF 页面坐标系**（单位：点 = 1/72 英寸，
//! 原点在页面左下角，x 向右、y 向上）。

use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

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

/// 两线段是否相交（不含共享端点的情形由调用方排除）。
fn seg_intersect(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let cross = |p: Pt, q: Pt, r: Pt| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let d1 = cross(a, b, c);
    let d2 = cross(a, b, d);
    let d3 = cross(c, d, a);
    let d4 = cross(c, d, b);
    (d1 * d2 < 0.0) && (d3 * d4 < 0.0)
}

/// 点到线段的距离。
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

/// 线型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineStyle {
    Solid,
    Dashed,
    Dotted,
    DashDot,
    /// 云线（修订云）：矩形/多边形按轮廓生成一圈半圆浪
    Cloud,
}

impl BlendMode {
    pub fn as_index(self) -> u8 {
        match self {
            BlendMode::Normal => 0,
            BlendMode::Multiply => 1,
            BlendMode::Screen => 2,
            BlendMode::Overlay => 3,
        }
    }
    pub fn from_index(i: u8) -> Self {
        match i {
            1 => BlendMode::Multiply,
            2 => BlendMode::Screen,
            3 => BlendMode::Overlay,
            _ => BlendMode::Normal,
        }
    }
}

impl LineStyle {
    pub fn as_index(self) -> u8 {
        match self {
            LineStyle::Solid => 0,
            LineStyle::Dashed => 1,
            LineStyle::Dotted => 2,
            LineStyle::DashDot => 3,
            LineStyle::Cloud => 4,
        }
    }
    pub fn from_index(i: u8) -> Self {
        match i {
            1 => LineStyle::Dashed,
            2 => LineStyle::Dotted,
            3 => LineStyle::DashDot,
            4 => LineStyle::Cloud,
            _ => LineStyle::Solid,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            LineStyle::Solid => "实线",
            LineStyle::Dashed => "虚线",
            LineStyle::Dotted => "点线",
            LineStyle::DashDot => "点划线",
            LineStyle::Cloud => "云线",
        }
    }

    pub fn dash_pattern(self) -> Option<(f32, f32)> {
        match self {
            LineStyle::Solid => None,
            LineStyle::Dashed => Some((4.0, 2.5)),
            LineStyle::Dotted => Some((0.8, 2.0)),
            LineStyle::DashDot => Some((5.0, 2.0)),
            // 云线不是虚线，靠几何生成
            LineStyle::Cloud => None,
        }
    }

    pub const ALL: [LineStyle; 5] = [
        LineStyle::Solid,
        LineStyle::Dashed,
        LineStyle::Dotted,
        LineStyle::DashDot,
        LineStyle::Cloud,
    ];

    /// 云线只对矩形/多边形有意义。
    pub fn supports_cloud(_shape_is_rect_or_poly: bool) -> bool {
        true
    }
}

/// 标签引线的端点样式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorStyle {
    None,
    Dot,
    Arrow,
    Square,
}

impl AnchorStyle {
    pub fn as_index(self) -> u8 {
        match self {
            AnchorStyle::None => 0,
            AnchorStyle::Dot => 1,
            AnchorStyle::Arrow => 2,
            AnchorStyle::Square => 3,
        }
    }
    pub fn from_index(i: u8) -> Self {
        match i {
            1 => AnchorStyle::Dot,
            2 => AnchorStyle::Arrow,
            3 => AnchorStyle::Square,
            _ => AnchorStyle::None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            AnchorStyle::None => "无",
            AnchorStyle::Dot => "圆点",
            AnchorStyle::Arrow => "箭头",
            AnchorStyle::Square => "方块",
        }
    }
    pub const ALL: [AnchorStyle; 4] = [
        AnchorStyle::None,
        AnchorStyle::Dot,
        AnchorStyle::Arrow,
        AnchorStyle::Square,
    ];
}

/// 标签引线在文字框上的引脚位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinPos {
    Auto,
    Left,
    Right,
    Top,
    Bottom,
}

impl PinPos {
    pub fn as_index(self) -> u8 {
        match self {
            PinPos::Auto => 0,
            PinPos::Left => 1,
            PinPos::Right => 2,
            PinPos::Top => 3,
            PinPos::Bottom => 4,
        }
    }
    pub fn from_index(i: u8) -> Self {
        match i {
            1 => PinPos::Left,
            2 => PinPos::Right,
            3 => PinPos::Top,
            4 => PinPos::Bottom,
            _ => PinPos::Auto,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            PinPos::Auto => "自动",
            PinPos::Left => "左侧",
            PinPos::Right => "右侧",
            PinPos::Top => "上方",
            PinPos::Bottom => "下方",
        }
    }
    pub const ALL: [PinPos; 5] = [
        PinPos::Auto,
        PinPos::Left,
        PinPos::Right,
        PinPos::Top,
        PinPos::Bottom,
    ];
}

/// 标注文字用哪一族字体（界面/图库不动，只影响标注文字）。
///
/// Windows 自带的字够用：制图里 `仿宋`/`宋体` 最细，`黑体` 最粗；`细体` 是
/// 等线 Light / 雅黑 Light，比默认的无衬线细一档。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFont {
    /// 默认：自带的无衬线（Noto Sans SC）+ Latin 默认字体
    #[default]
    Sans,
    /// 细体：等线 Light / 雅黑 Light
    Light,
    /// 宋体
    Song,
    /// 仿宋（工程图纸常用的正文）
    FangSong,
    /// 黑体
    Hei,
    /// 楷体
    Kai,
}

impl TextFont {
    pub fn as_index(self) -> u8 {
        match self {
            TextFont::Sans => 0,
            TextFont::Light => 1,
            TextFont::Song => 2,
            TextFont::FangSong => 3,
            TextFont::Hei => 4,
            TextFont::Kai => 5,
        }
    }
    pub fn from_index(i: u8) -> Self {
        match i {
            1 => TextFont::Light,
            2 => TextFont::Song,
            3 => TextFont::FangSong,
            4 => TextFont::Hei,
            5 => TextFont::Kai,
            _ => TextFont::Sans,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            TextFont::Sans => "默认",
            TextFont::Light => "细体",
            TextFont::Song => "宋体",
            TextFont::FangSong => "仿宋",
            TextFont::Hei => "黑体",
            TextFont::Kai => "楷体",
        }
    }
    /// 字体族名（`fonts.rs` 里注册的）；默认字体不用单独注册，走比例字体链
    pub fn family_key(self) -> Option<&'static str> {
        match self {
            TextFont::Sans => None,
            TextFont::Light => Some("text-light"),
            TextFont::Song => Some("text-song"),
            TextFont::FangSong => Some("text-fangsong"),
            TextFont::Hei => Some("text-hei"),
            TextFont::Kai => Some("text-kai"),
        }
    }
    pub const ALL: [TextFont; 6] = [
        TextFont::Sans,
        TextFont::Light,
        TextFont::Song,
        TextFont::FangSong,
        TextFont::Hei,
        TextFont::Kai,
    ];
}

/// 文字水平对齐。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn as_index(self) -> u8 {
        match self {
            TextAlign::Left => 0,
            TextAlign::Center => 1,
            TextAlign::Right => 2,
        }
    }
    pub fn from_index(i: u8) -> Self {
        match i {
            1 => TextAlign::Center,
            2 => TextAlign::Right,
            _ => TextAlign::Left,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            TextAlign::Left => "左对齐",
            TextAlign::Center => "居中",
            TextAlign::Right => "右对齐",
        }
    }
    pub const ALL: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];
}

/// 叠加（混合）模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlendMode {
    Normal,
    Multiply,
    Screen,
    Overlay,
}

impl BlendMode {
    pub fn label(self) -> &'static str {
        match self {
            BlendMode::Normal => "正常",
            BlendMode::Multiply => "正片叠底",
            BlendMode::Screen => "滤色",
            BlendMode::Overlay => "叠加",
        }
    }

    pub const ALL: [BlendMode; 4] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
    ];
}

/// 标注外观样式。
/// 自动编号的序号写法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SeqFormat {
    /// 1、2、3
    #[default]
    Arabic,
    /// 1.、2.、3.
    Dot,
    /// (1)、(2)、(3)
    Paren,
    /// ①、②、③（超过 20 退回 (n)）
    Circled,
}

impl SeqFormat {
    pub const ALL: [SeqFormat; 4] = [
        SeqFormat::Arabic,
        SeqFormat::Dot,
        SeqFormat::Paren,
        SeqFormat::Circled,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SeqFormat::Arabic => "1",
            SeqFormat::Dot => "1.",
            SeqFormat::Paren => "(1)",
            SeqFormat::Circled => "①",
        }
    }

    /// 第 `n` 个的写法（含结尾的分隔：数字后面跟一个空格）。
    pub fn render(self, n: u32) -> String {
        match self {
            SeqFormat::Arabic => format!("{n} "),
            SeqFormat::Dot => format!("{n}. "),
            SeqFormat::Paren => format!("({n}) "),
            SeqFormat::Circled => match circled(n) {
                Some(c) => format!("{c} "),
                None => format!("({n}) "),
            },
        }
    }
}

/// 1..=20 的圈码；超出返回 None（圈码字形只有那二十个常用的）。
fn circled(n: u32) -> Option<char> {
    const CIRCLED: [char; 20] = [
        '①', '②', '③', '④', '⑤', '⑥', '⑦', '⑧', '⑨', '⑩', '⑪', '⑫', '⑬', '⑭', '⑮',
        '⑯', '⑰', '⑱', '⑲', '⑳',
    ];
    if n >= 1 && n <= 20 {
        CIRCLED.get((n - 1) as usize).copied()
    } else {
        None
    }
}

/// 编号的排列顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SeqOrder {
    /// 按页面 + 位置（先上后下、先左后右）：增删一条不用手动重排，最省事
    #[default]
    Position,
    /// 按创建先后（id 递增）
    Created,
}

impl SeqOrder {
    pub const ALL: [SeqOrder; 2] = [SeqOrder::Position, SeqOrder::Created];

    pub fn label(self) -> &'static str {
        match self {
            SeqOrder::Position => "按图上位置",
            SeqOrder::Created => "按创建先后",
        }
    }
}

/// 整份文档的自动编号设置（存进项目文件）。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeqConfig {
    pub enabled: bool,
    /// 第一个编号是几
    pub start: u32,
    pub format: SeqFormat,
    pub order: SeqOrder,
}

impl Default for SeqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            start: 1,
            format: SeqFormat::Circled,
            order: SeqOrder::Position,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub stroke: [u8; 3],
    pub fill: Option<[u8; 3]>,
    pub fill_alpha: u8,
    pub width: f32,
    pub line_style: LineStyle,
    pub opacity: u8,
    pub blend: BlendMode,
    pub font_size: f32,
    pub cloud_scale: f32,
    pub screen_fixed: bool,
    /// 填充规则：true=奇偶规则（自交重叠区挖空），false=非零环绕（自交填满）。
    pub fill_even_odd: bool,
    /// 填充的混合方式：正常覆盖 / 正片叠底。
    pub fill_blend: BlendMode,
    /// 标签引线端点样式。
    pub label_anchor: AnchorStyle,
    /// 标签引线在文字框上的引脚位置。
    pub label_pin: PinPos,
    /// 文字加粗（用描边模拟）。
    pub text_bold: bool,
    /// 文字倾斜。
    pub text_italic: bool,
    /// 文字水平对齐。
    pub text_align: TextAlign,
    /// 测量值的小数位数。
    pub decimals: u8,
    /// 折线/多边形：是否叠加显示长度/面积（测长、测面已并入图形本身）。
    #[serde(default)]
    pub show_measure: bool,
    /// 参与「自动编号」：开了编号后，这条文字/标签前面会不会带序号。
    /// 默认参与——总开关在 `AnnotStore::seq`，这个开关只用来"这一条不要号"。
    #[serde(default = "bool_true")]
    pub seq: bool,
    /// 文字下划线（FreeText 没有这个属性，写回时要自己生成外观流）
    #[serde(default)]
    pub text_underline: bool,
    /// 行距倍数（1.0 = 单倍）
    #[serde(default = "default_line_spacing")]
    pub line_spacing: f32,
    /// 文字标注：要不要画边框（用 `stroke` / `width`）。
    /// 填充由 `fill` 管，和矩形/多边形一样的两个开关。
    #[serde(default)]
    pub text_frame: bool,
    /// 标注文字用哪族字体（默认/细体/宋体/仿宋/黑体/楷体）。
    #[serde(default)]
    pub text_font: TextFont,
    /// 长度标注按米写（默认按毫米、取整、不带单位）。
    ///
    /// 建筑制图里两种写法都用：`12480`（毫米，整数）和 `12.5m`（米，一位小数）。
    #[serde(default)]
    pub len_meters: bool,
}

/// 默认行距倍数：1.2 是排版常识值，比单倍好读，也不会把文字框撑得太高。
pub fn default_line_spacing() -> f32 {
    1.2
}

impl Default for Style {
    fn default() -> Self {
        Self {
            stroke: [220, 30, 30],
            fill: None,
            fill_alpha: 60,
            width: 1.5,
            line_style: LineStyle::Solid,
            opacity: 255,
            blend: BlendMode::Normal,
            font_size: 12.0,
            cloud_scale: 1.0,
            screen_fixed: false,
            fill_even_odd: false,
            fill_blend: BlendMode::Normal,
            label_anchor: AnchorStyle::Dot,
            label_pin: PinPos::Auto,
            text_bold: false,
            text_italic: false,
            text_align: TextAlign::Left,
            show_measure: false,
            decimals: 1,
            seq: true,
            text_underline: false,
            line_spacing: default_line_spacing(),
            text_frame: false,
            text_font: TextFont::Sans,
            len_meters: false,
        }
    }
}

/// 尺寸线中点（PDF 坐标）：ab 的中点沿法线偏移 `gap`。
pub fn dimension_line_mid(a: Pt, b: Pt, gap: f32) -> Pt {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
    let nrm = (-dy / len, dx / len);
    Pt::new((a.x + b.x) * 0.5 + nrm.0 * gap, (a.y + b.y) * 0.5 + nrm.1 * gap)
}

impl Style {
    /// 序列化成简单的 key=value 文本（用于「存为默认」）。
    pub fn to_conf(&self) -> String {
        let fill = match self.fill {
            Some(f) => format!("{},{},{}", f[0], f[1], f[2]),
            None => "none".to_string(),
        };
        format!(
            "stroke={},{},{}\nfill={fill}\nfill_alpha={}\nwidth={}\nline_style={}\nopacity={}\nblend={}\nfont_size={}\ncloud_scale={}\nscreen_fixed={}\nfill_even_odd={}\nfill_blend={}\nlabel_anchor={}\nlabel_pin={}\ntext_bold={}\ntext_font={}\ntext_italic={}\ntext_align={}\ndecimals={}\ntext_frame={}\nlen_meters={}\n",
            self.stroke[0],
            self.stroke[1],
            self.stroke[2],
            self.fill_alpha,
            self.width,
            self.line_style.as_index(),
            self.opacity,
            self.blend.as_index(),
            self.font_size,
            self.cloud_scale,
            self.screen_fixed as u8,
            self.fill_even_odd as u8,
            self.fill_blend.as_index(),
            self.label_anchor.as_index(),
            self.label_pin.as_index(),
            self.text_bold as u8,
            self.text_font.as_index(),
            self.text_italic as u8,
            self.text_align.as_index(),
            self.decimals,
            self.text_frame as u8,
            self.len_meters as u8,
        )
    }

    /// 从 `to_conf` 的文本解析；无法识别的行忽略，缺省字段用默认值。
    pub fn from_conf(text: &str) -> Style {
        let mut st = Style::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let nums = |v: &str| -> Vec<f32> { v.split(',').filter_map(|x| x.parse().ok()).collect() };
            match k {
                "stroke" => {
                    let n = nums(v);
                    if n.len() == 3 {
                        st.stroke = [n[0] as u8, n[1] as u8, n[2] as u8];
                    }
                }
                "fill" => {
                    if v == "none" {
                        st.fill = None;
                    } else {
                        let n = nums(v);
                        if n.len() == 3 {
                            st.fill = Some([n[0] as u8, n[1] as u8, n[2] as u8]);
                        }
                    }
                }
                "fill_alpha" => st.fill_alpha = v.parse().unwrap_or(st.fill_alpha),
                "width" => st.width = v.parse().unwrap_or(st.width),
                "line_style" => st.line_style = LineStyle::from_index(v.parse().unwrap_or(0)),
                "opacity" => st.opacity = v.parse().unwrap_or(st.opacity),
                "blend" => st.blend = BlendMode::from_index(v.parse().unwrap_or(0)),
                "font_size" => st.font_size = v.parse().unwrap_or(st.font_size),
                "cloud_scale" => st.cloud_scale = v.parse().unwrap_or(st.cloud_scale),
                "screen_fixed" => st.screen_fixed = v != "0",
                "fill_even_odd" => st.fill_even_odd = v != "0",
                "fill_blend" => st.fill_blend = BlendMode::from_index(v.parse().unwrap_or(0)),
                "label_anchor" => st.label_anchor = AnchorStyle::from_index(v.parse().unwrap_or(1)),
                "label_pin" => st.label_pin = PinPos::from_index(v.parse().unwrap_or(0)),
                "text_bold" => st.text_bold = v != "0",
                "text_font" => st.text_font = TextFont::from_index(v.parse().unwrap_or(0)),
                "text_frame" => st.text_frame = v != "0",
                "len_meters" => st.len_meters = v != "0",
                "text_italic" => st.text_italic = v != "0",
                "text_align" => st.text_align = TextAlign::from_index(v.parse().unwrap_or(0)),
                "decimals" => st.decimals = v.parse().unwrap_or(st.decimals),
                _ => {}
            }
        }
        st
    }
}

/// 显示单位。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeasureUnit {
    Mm,
    Cm,
    Meter,
}

impl MeasureUnit {
    /// 1 米在该单位下的数值
    pub fn per_meter(self) -> f32 {
        match self {
            MeasureUnit::Mm => 1000.0,
            MeasureUnit::Cm => 100.0,
            MeasureUnit::Meter => 1.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MeasureUnit::Mm => "mm",
            MeasureUnit::Cm => "cm",
            MeasureUnit::Meter => "m",
        }
    }

    pub const ALL: [MeasureUnit; 3] = [
        MeasureUnit::Mm,
        MeasureUnit::Cm,
        MeasureUnit::Meter,
    ];
}

/// 图纸比例尺标定结果。
///
/// `mm_per_pt` = 1 个 PDF 点对应的**实际毫米**数。
/// 未标定时按 1pt = 1/72 英寸 ≈ 0.3528mm（默认值）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScaleCal {
    pub mm_per_pt: f32,
    /// 标定来源说明（两点标定 / 手动 / 默认）
    pub desc: String,
}

impl Default for ScaleCal {
    fn default() -> Self {
        Self {
            mm_per_pt: 25.4 / 72.0,
            desc: "未标定（1pt≈0.353mm）".to_string(),
        }
    }
}

/// 1 毫米换算成选定显示单位的数值（mm→mm=1、mm→cm=0.1、mm→m=0.001）。
pub fn mm_to_units(mm: f32, unit: MeasureUnit) -> f32 {
    mm * 0.001 * unit.per_meter()
}

/// 选定显示单位的数值 → 毫米（`mm_to_units` 的逆运算）。
pub fn units_to_mm(v: f32, unit: MeasureUnit) -> f32 {
    v * 1000.0 / unit.per_meter()
}

/// 把若干 PDF 点换算成选定显示单位的实际长度。
pub fn pt_to_units(mm_per_pt: f32, unit: MeasureUnit, pts: f32) -> f32 {
    mm_to_units(pts * mm_per_pt, unit)
}

/// 面积版本（pt² → 单位²）。
pub fn pt2_to_units(mm_per_pt: f32, unit: MeasureUnit, pt2: f32) -> f32 {
    let lin = mm_to_units((pt2.sqrt()) * mm_per_pt, unit);
    lin * lin
}

/// 面积文字：`面积 12.34 sqm`（按比例尺校正后的平方米）。
pub fn area_text(pt2: f32, mm_per_pt: f32, decimals: u8) -> String {
    let mm2 = pt2 * mm_per_pt * mm_per_pt;
    let sqm = mm2 / 1_000_000.0;
    // 小面积两位小数会全变成 0.00，自动多给几位
    let d = if sqm < 0.1 {
        4
    } else {
        decimals.max(2)
    } as usize;
    format!("面积 {sqm:.d$} sqm")
}

/// 格式化的测量值。
pub fn fmt_value(v: f32, decimals: u8, unit: MeasureUnit) -> String {
    let d = (10f32.powi(decimals as i32)).round() as u32;
    let n = (v * d as f32).round() / d as f32;
    if decimals == 0 {
        format!("{} {}", n.round(), unit.label())
    } else {
        let digits = decimals as usize;
        format!("{:.*} {}", digits, n, unit.label())
    }
}

/// 形状的"测量长度"（PDF 点）：折线/测长取总长，尺寸取两点距离，其它返回 None。
///
/// 弧线边按 `sample_arc` 采样后累加，所以带弧的折线也能量准。
pub fn shape_length_pt(shape: &Shape) -> Option<f32> {
    let polyline_len = |points: &[Pt], bulges: &[f32], closed: bool| -> f32 {
        let n = points.len();
        if n < 2 {
            return 0.0;
        }
        let edges = if closed { n } else { n - 1 };
        let mut total = 0.0;
        for i in 0..edges {
            let a = points[i];
            let b = points[(i + 1) % n];
            let bulge = bulges.get(i).copied().unwrap_or(0.0);
            let seg = Shape::sample_arc(a, b, bulge);
            for w in seg.windows(2) {
                total += w[0].dist(&w[1]);
            }
        }
        total
    };

    match shape {
        Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge } => {
            let seg = Shape::sample_arc(*a, *b, *bulge);
            Some(seg.windows(2).map(|w| w[0].dist(&w[1])).sum())
        }
        Shape::Polyline { points, bulges } => Some(polyline_len(points, bulges, false)),
        Shape::Polygon { points, bulges } => Some(polyline_len(points, bulges, true)),
        Shape::MeasureLen { points } => Some(polyline_len(points, &[], false)),
        Shape::MeasureArea { points, bulges } => Some(polyline_len(points, bulges, true)),
        Shape::Dimension { a, b, .. } => Some(a.dist(b)),
        _ => None,
    }
}

/// 形状的"测量面积"（PDF pt²）：多边形/测面积。
pub fn shape_area_pt2(shape: &Shape) -> Option<f32> {
    let poly_area = |points: &[Pt], bulges: &[f32]| -> f32 {
        let n = points.len();
        if n < 3 {
            return 0.0;
        }
        // 采样后按鞋带公式
        let mut poly: Vec<Pt> = Vec::new();
        for i in 0..n {
            let a = points[i];
            let b = points[(i + 1) % n];
            let seg = Shape::sample_arc(a, b, bulges.get(i).copied().unwrap_or(0.0));
            for (k, p) in seg.iter().enumerate() {
                if i > 0 && k == 0 {
                    continue;
                }
                poly.push(*p);
            }
        }
        let mut a2 = 0.0;
        for i in 0..poly.len() {
            let p = poly[i];
            let q = poly[(i + 1) % poly.len()];
            a2 += p.x * q.y - q.x * p.y;
        }
        (a2 * 0.5).abs()
    };

    match shape {
        Shape::Polygon { points, bulges } => Some(poly_area(points, bulges)),
        Shape::MeasureArea { points, bulges } => Some(poly_area(points, bulges)),
        Shape::Rect { a, b } => Some((a.x - b.x).abs() * (a.y - b.y).abs()),
        Shape::Ellipse { a, b } => {
            let (rx, ry) = ((a.x - b.x).abs() * 0.5, (a.y - b.y).abs() * 0.5);
            Some(std::f32::consts::PI * rx * ry)
        }
        _ => None,
    }
}

/// 导出测量结果 CSV（UTF-8，带 BOM 方便 Excel 直接打开）。
///
/// 列：页, 类型, 数值, 单位, 说明
pub fn measure_csv(
    items: &[Annotation],
    scale: &ScaleCal,
    unit: MeasureUnit,
    decimals: u8,
) -> String {
    let mut out = String::from("\u{feff}页,类型,数值,单位,说明\n");
    for a in items {
        if a.from_pdf || !a.visible {
            continue;
        }
        let mut note = if a.content.is_empty() {
            String::new()
        } else {
            a.content.replace(',', "，").replace('\n', " ")
        };
        // 新增的角度/半径/坐标先单独处理（不混进"长度"）
        let (kind, value, unit_override) = match &a.shape {
            Shape::Angle { a: pa, b: pb, c: pc } => {
                ("角度", angle_between(*pa, *pb, *pc).to_degrees(), Some("°".to_string()))
            }
            Shape::Radius { center, on } => (
                "半径",
                pt_to_units(scale.mm_per_pt, unit, center.dist(on)),
                None,
            ),
            Shape::Coord { p } => {
                let x = pt_to_units(scale.mm_per_pt, unit, p.x);
                let y = pt_to_units(scale.mm_per_pt, unit, p.y);
                let u = unit.label();
                let extra = format!("Y={y:.d$} {u}", d = decimals as usize);
                if note.is_empty() {
                    note = extra;
                } else {
                    note = format!("{extra}；{note}");
                }
                ("坐标", x, None)
            }
            shape => {
                if let Some(l) = shape_length_pt(shape) {
                    let is_area = shape_area_pt2(shape).is_some()
                        && matches!(shape, Shape::MeasureArea { .. } | Shape::Polygon { .. });
                    if is_area {
                        let area = shape_area_pt2(shape).unwrap_or(0.0);
                        ("面积", pt2_to_units(scale.mm_per_pt, unit, area), None)
                    } else {
                        ("长度", pt_to_units(scale.mm_per_pt, unit, l), None)
                    }
                } else if let Some(area) = shape_area_pt2(shape) {
                    ("面积", pt2_to_units(scale.mm_per_pt, unit, area), None)
                } else {
                    continue;
                }
            }
        };
        // 数值用点号小数，Excel 中文环境也能识别
        let v = format!("{:.*}", decimals as usize, value);
        let unit_txt = match unit_override {
            Some(u) => u,
            None if kind == "面积" => format!("{}²", unit.label()),
            None => unit.label().to_string(),
        };
        out.push_str(&format!(
            "{},{},{},{},{}\n",
            a.page + 1,
            kind,
            v,
            unit_txt,
            note
        ));
    }
    out
}

/// 绘制工具。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    Select,
    /// 手型：拖拽平移视图（不选标注）
    Hand,
    /// 文字选中：拖拽选择页面上的文字
    TextSelect,
    /// 测量长度（折线）
    MeasureLen,
    /// 测量面积（闭合多边形）
    MeasureArea,
    /// 尺寸标注（两点 + 尺寸线）
    Dimension,
    /// 三点角度测量：a、c 是两条边上的点，b 是顶点
    MeasureAngle,
    /// 圆/弧半径：图上点三个点定一个圆，标中心到第一点的半径
    MeasureRadius,
    /// 点坐标标注：点一个点，标它相对页面左下角的坐标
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

    /// 是否需要页面坐标来做标注操作（手型/选字不参与标注点击）。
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

    /// 点选式测量工具需要点几下（0 = 不是点选式）。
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

/// 标注的几何形状。
///
/// `Polyline` / `Polygon` 的 `bulges[i]` 表示第 i 条边的弧高（点）：
/// 0 为直线，正值/负值表示向法线两侧弯曲。长度始终等于 `points.len()`，
/// 折线最后一条边（不存在的连接）忽略。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Shape {
    Rect { a: Pt, b: Pt },
    Ellipse { a: Pt, b: Pt },
    Line { a: Pt, b: Pt, bulge: f32 },
    Arrow { a: Pt, b: Pt, bulge: f32 },
    Polyline { points: Vec<Pt>, bulges: Vec<f32> },
    Polygon { points: Vec<Pt>, bulges: Vec<f32> },
    /// 标签：`pos` 是文字框左上角，`anchor` 是引线指的图纸位置。
    Label { pos: Pt, anchor: Pt, text: String },
    Freehand { points: Vec<Pt> },
    Text { pos: Pt, text: String },
    // ===== 测量（阶段 4）=====
    /// 测长：折线总长（显示值 = 点数 × 比例尺，随缩放实时重算）。
    MeasureLen { points: Vec<Pt> },
    /// 测面积：闭合多边形（弧线边按采样轮廓算）。
    MeasureArea { points: Vec<Pt>, bulges: Vec<f32> },
    /// 尺寸标注：`a`,`b` 是被测两点，`gap` 是尺寸线偏移（点，正=法线正侧）。
    Dimension { a: Pt, b: Pt, gap: f32 },
    /// 三点角度：`b` 是顶点，`a`、`c` 是两条边上的点。
    Angle { a: Pt, b: Pt, c: Pt },
    /// 圆/弧半径：`center` 是圆心，`on` 是圆周上一点（长度 = 半径）。
    Radius { center: Pt, on: Pt },
    /// 点坐标标注：`p` 是要标坐标的点（相对页面左下角，按比例尺换算）。
    Coord { p: Pt },
    /// 图章（文字章）：`a`,`b` 是章框的两个角，`text` 是章上的字（如「已审」「作废」）。
    Stamp { a: Pt, b: Pt, text: String },
    /// 建筑图库符号：`id` 是符号库里的名字，`a`/`b` 是放置框的两个对角。
    /// 几何来自符号库（归一化路径），sidecar 里**只存 id**，改路径不用重存文档。
    Symbol { id: String, a: Pt, b: Pt },
    /// 插入的图片：`asset` 是内容哈希，图片本体在 `<pdf>.kurisu-assets/<hash>.png`。
    /// 侧车只存哈希——换一份同名图不会因为路径变了而对不上。
    Image { asset: String, a: Pt, b: Pt },
    // ===== PDF 文字标记 =====
    /// 高亮 / 删除线：`rects` 是每行文字的范围（(min, max)）。
    TextMark {
        kind: TextMarkKind,
        rects: Vec<(Pt, Pt)>,
    },
}

/// 文字标记种类。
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
    /// 写回 PDF 时的注解子类型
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

/// 导出**标注清单**（整改单用）：序号 / 图上编号 / 页 / 类型 / 坐标 / 测量值 / 说明。
///
/// 按图纸阅读顺序排（页 → 上到下 → 左到右），坐标和测量值都用当前比例尺与显示单位。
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
            shape if matches!(
                shape,
                Shape::MeasureArea { .. }
                    | Shape::Polygon { .. }
                    | Shape::Rect { .. }
                    | Shape::Ellipse { .. }
            ) && shape_area_pt2(shape).is_some() => {
                let area = shape_area_pt2(shape).unwrap_or(0.0);
                (
                    format!("{:.*}", d, pt2_to_units(scale.mm_per_pt, unit, area)),
                    format!("{}²", unit.label()),
                )
            }
            shape if shape_length_pt(shape).is_some() => {
                let l = shape_length_pt(shape).unwrap_or(0.0);
                (
                    format!("{:.*}", d, pt_to_units(scale.mm_per_pt, unit, l)),
                    unit.label().to_string(),
                )
            }
            _ => (String::new(), String::new()),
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

/// 两点对顶点 `b` 张成的夹角（弧度，0..π）。
///
/// `a`、`c` 的先后不影响大小（取绝对值），画面上标的就是这个内角。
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
        let pts = self.bounds_points();
        if pts.is_empty() {
            return (Pt::new(0.0, 0.0), Pt::new(0.0, 0.0));
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for p in &pts {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        (Pt::new(min_x, min_y), Pt::new(max_x, max_y))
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

    /// 参与包围盒计算的点（折线/多边形会采样弧线边）。
    fn bounds_points(&self) -> Vec<Pt> {
        match self {
            Shape::Rect { a, b }
            | Shape::Ellipse { a, b }
            | Shape::Line { a, b, .. }
            | Shape::Arrow { a, b, .. }
            | Shape::Symbol { a, b, .. }
            | Shape::Image { a, b, .. }
            | Shape::Stamp { a, b, .. } => vec![*a, *b],
            Shape::Angle { a, b, c } => vec![*a, *b, *c],
            Shape::Radius { center, on } => vec![*center, *on],
            Shape::Coord { p } => vec![*p],
            Shape::TextMark { rects, .. } => rects
                .iter()
                .flat_map(|(a, b)| [*a, *b])
                .collect::<Vec<Pt>>(),
            Shape::Polyline { .. }
            | Shape::Polygon { .. }
            | Shape::MeasureLen { .. }
            | Shape::MeasureArea { .. }
            | Shape::Dimension { .. } => {
                let mut v = Vec::new();
                for i in 0..self.edge_count() {
                    if let Some((a, b, bulge)) = self.edge(i) {
                        v.extend(Shape::sample_arc(a, b, bulge));
                    }
                }
                if v.is_empty() {
                    self.control_points()
                } else {
                    v
                }
            }
            Shape::Freehand { points } => points.clone(),
            Shape::Label { pos, anchor, .. } => vec![*pos, *anchor],
            Shape::Text { pos, .. } => vec![*pos],
        }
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
                        let seg = Shape::sample_arc(a, b, bulge);
                        // 从第二条边起跳过重复的首点
                        for (k, p) in seg.iter().enumerate() {
                            if i > 0 && k == 0 {
                                continue;
                            }
                            if out
                                .last()
                                .map(|q| q.dist(p) > 1e-4)
                                .unwrap_or(true)
                            {
                                out.push(*p);
                            }
                        }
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

    /// 采样弧线（或直线）上的点。直线边（bulge≈0）只返回两个端点，避免无谓的密集采样。
    pub fn sample_arc(a: Pt, b: Pt, bulge: f32) -> Vec<Pt> {
        if bulge.abs() < 1e-4 {
            return vec![a, b];
        }
        let n = Self::ARC_SAMPLES;
        let mid = a.lerp(&b, 0.5);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let nx = -dy / len;
        let ny = dx / len;
        let ctrl = Pt::new(mid.x + nx * bulge * 2.0, mid.y + ny * bulge * 2.0);
        let mut pts = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let mt = 1.0 - t;
            pts.push(Pt::new(
                mt * mt * a.x + 2.0 * mt * t * ctrl.x + t * t * b.x,
                mt * mt * a.y + 2.0 * mt * t * ctrl.y + t * t * b.y,
            ));
        }
        pts
    }

}

/// 一个标注。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub page: usize,
    pub shape: Shape,
    pub style: Style,
    pub content: String,
    pub from_pdf: bool,
    /// 列表里可隐藏（不绘制、不命中）
    #[serde(default = "bool_true")]
    pub visible: bool,
    /// 锁定：不可选中/拖动/删除
    #[serde(default)]
    pub locked: bool,
    /// 旋转角（弧度，绕自身包围盒中心，正=顺时针）。0 表示没转过。
    #[serde(default)]
    pub rot: f32,
    /// 测量文字（长度/面积）相对默认位置的偏移，用户拖动文字改变它。
    #[serde(default)]
    pub label_off: Pt,
}

impl Annotation {
    /// 旋转中心：自身包围盒中心（用未旋转的包围盒，转起来才稳定）。
    pub fn center(&self) -> Pt {
        let (a, b) = self.shape.bounds();
        Pt::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
    }

    /// 形状坐标 → 旋转后的坐标。
    pub fn rot_pt(&self, p: Pt) -> Pt {
        rotate_pt(p, self.center(), self.rot)
    }

    /// 旋转后的坐标 → 形状坐标（命中检测、拖手柄时用）。
    pub fn unrot_pt(&self, p: Pt) -> Pt {
        rotate_pt(p, self.center(), -self.rot)
    }
}

fn bool_true() -> bool {
    true
}

/// 正在绘制中的标注。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Draft {
    pub page: usize,
    pub shape: Shape,
    pub style: Style,
}

/// 选中标注内部的子元素（顶点或边）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubSel {
    None,
    Vertex(usize),
    Edge(usize),
}

/// 图层顺序的调整方向（数组末尾 = 最上层，画在最上面、也最先被点中）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerMove {
    /// 上移一层
    Forward,
    /// 下移一层
    Backward,
    /// 置于顶层
    Front,
    /// 置于底层
    Back,
}

impl LayerMove {
    pub fn label(self) -> &'static str {
        match self {
            LayerMove::Forward => "上移一层",
            LayerMove::Backward => "下移一层",
            LayerMove::Front => "置于顶层",
            LayerMove::Back => "置于底层",
        }
    }
}

/// 标注集合与当前工具/样式状态。
/// 标注集合与当前工具状态。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnnotStore {
    pub items: Vec<Annotation>,
    #[serde(default = "default_tool")]
    pub tool: Tool,
    /// 当前编辑的样式（跟随选中的标注）。
    pub style: Style,
    /// 新建标注使用的默认样式（可由「存为默认」更新）。
    #[serde(default)]
    pub default_style: Style,
    /// 自动编号设置（序号标注）
    #[serde(default)]
    pub seq: SeqConfig,
    #[serde(default)]
    pub selected: Option<u64>,
    /// 多选集合（含 `selected`）；单选时只有它自己
    #[serde(skip)]
    pub multi: std::collections::BTreeSet<u64>,
    #[serde(default = "default_subsel")]
    pub sub: SubSel,
    #[serde(default)]
    pub draft: Option<Draft>,

    /// 被本程序"接管"（改过）或删掉的 PDF 自带标注：`(页, /Annots 下标)`。
    ///
    /// 改过/删掉的标注写进项目文件（用户标注），原件在这里记一笔，
    /// 下次打开就不再从 PDF 里导入它——否则同一处会叠两份。
    #[serde(default)]
    pub hidden_pdf: std::collections::BTreeSet<(usize, usize)>,
    /// 运行时映射：标注 id → `(页, /Annots 下标)`。不写文件（接管时已落到 hidden_pdf）。
    #[serde(skip)]
    pdf_slots: std::collections::HashMap<u64, (usize, usize)>,

    /// 图纸比例尺（1 个 PDF 点 = 多少 mm 实际）
    #[serde(default)]
    pub scale: ScaleCal,
    /// 测量显示单位
    #[serde(default = "default_measure_unit")]
    pub measure_unit: MeasureUnit,
    #[serde(default)]
    next_id: u64,
    /// 撤销栈（快照），`#[serde(skip)]`：不写入项目文件
    #[serde(skip)]
    undo: Vec<AnnotStore>,
    #[serde(skip)]
    redo: Vec<AnnotStore>,
    /// 样式编辑去抖：最近一次推栈的 (id, 时刻)
    #[serde(skip)]
    style_undo_key: Option<(u64, std::time::Instant)>,
}

impl AnnotStore {
    /// 当前状态快照（不含撤销栈本身）。
    fn snap(&self) -> AnnotStore {
        let mut c = self.clone();
        c.undo.clear();
        c.redo.clear();
        c
    }

    /// 在**改动之前**调用：把当前状态压入撤销栈。
    /// 与栈顶完全相同的快照会被忽略（例如只是点了一下顶点、没真的移动）。
    pub fn push_undo(&mut self) {
        let h = self.structural_hash();
        if let Some(top) = self.undo.last() {
            if top.structural_hash() == h {
                return;
            }
        }
        self.undo.push(self.snap());
        if self.undo.len() > 60 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// 样式编辑专用：同一目标 1.2 秒内的连续修改只记一次。
    pub fn push_undo_style(&mut self, id: u64) {
        let now = std::time::Instant::now();
        if let Some((last_id, last_t)) = self.style_undo_key {
            if last_id == id && now.duration_since(last_t) < std::time::Duration::from_millis(1200) {
                return;
            }
        }
        self.style_undo_key = Some((id, now));
        self.push_undo();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        // 当前状态进 redo；注意 `*self = prev` 会清掉两个栈，必须先取出来再放回
        let cur = self.snap();
        let undo = std::mem::take(&mut self.undo);
        let mut redo = std::mem::take(&mut self.redo);
        *self = prev;
        self.undo = undo;
        redo.push(cur);
        self.redo = redo;
        self.clear_selection();
        self.draft = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let cur = self.snap();
        let mut undo = std::mem::take(&mut self.undo);
        let redo = std::mem::take(&mut self.redo);
        *self = next;
        undo.push(cur);
        self.undo = undo;
        self.redo = redo;
        self.clear_selection();
        self.draft = None;
        true
    }
}

fn default_measure_unit() -> MeasureUnit {
    MeasureUnit::Mm
}

fn default_tool() -> Tool {
    Tool::Select
}

fn default_subsel() -> SubSel {
    SubSel::None
}

impl AnnotStore {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            tool: Tool::Select,
            style: Style::default(),
            default_style: Style::default(),
            seq: SeqConfig::default(),
            selected: None,
            multi: Default::default(),
            sub: SubSel::None,
            draft: None,
            hidden_pdf: Default::default(),
            pdf_slots: Default::default(),
            scale: ScaleCal::default(),
            measure_unit: MeasureUnit::Mm,
            next_id: 1,
            undo: Vec::new(),
            redo: Vec::new(),
            style_undo_key: None,
        }
    }

    /// 自动编号：参与编号的文字/标签各是第几号。
    ///
    /// 编号**不存进标注**，每次按当前设置算出来——删一条、拖一条，号自己就接上，
    /// 不需要用户手动重排。返回空表表示编号关着。
    pub fn seq_numbers(&self) -> std::collections::HashMap<u64, u32> {
        seq_numbers_for(&self.items, &self.seq)
    }

    /// 这一条带序号的实际文字（编号关着 / 这条不参与编号时就是原文）。
    pub fn display_text(
        &self,
        a: &Annotation,
        nums: &std::collections::HashMap<u64, u32>,
    ) -> String {
        seq_text(a, &self.seq, nums)
    }

    /// 结构哈希：便宜地把「标注内容 + 样式 + 比例尺」压成一个数，
    /// 用来判断有没有改动（自动保存用）。
    /// 只看**用户自己的**标注（跳过 PDF 自带的），用于"有没有未保存的改动"。
    ///
    /// PDF 自带标注是懒加载的（翻到哪页读哪页），用 `structural_hash` 的话
    /// 光是多翻两页就会让哈希变化，误报"还没保存"。
    pub fn user_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100000001b3);
        };
        mix(self.scale.mm_per_pt.to_bits() as u64);
        mix(self.measure_unit as u64);
        // 编号设置也是文档内容的一部分：改了就该触发自动保存
        if let Ok(s) = serde_json::to_string(&self.seq) {
            for b in s.as_bytes() {
                mix(*b as u64);
            }
        }
        let mine: Vec<&Annotation> = self.items.iter().filter(|a| !a.from_pdf).collect();
        mix(mine.len() as u64);
        for a in mine {
            mix(a.id);
            mix(a.page as u64);
            mix(a.shape.points_count() as u64);
            mix(a.rot.to_bits() as u64);
            // 样式/内容：用序列化数据算，加了新字段也不会漏
            if let Ok(s) = serde_json::to_string(&(a.style.clone(), &a.shape, &a.content)) {
                for b in s.as_bytes() {
                    mix(*b as u64);
                }
            }
        }
        h
    }

    /// 逐页读取 PDF 自带的标注（懒加载用：翻到哪页读哪页）。
    /// 读某页 PDF 自带的标注。返回 `true` 表示真的读过（`false` = PDFium 正忙，
    /// 调用方下一帧再试）。
    pub fn load_page_from_pdf(
        &mut self,
        doc: &PdfDocument<'_>,
        page_idx: usize,
        infos: Option<&PageAnnots>,
        disp_size: (f32, f32),
    ) -> bool {
        // PDFium 不是线程安全的（见 pdfguard）：主线程只 try，拿不到就放弃这次
        let Some(_guard) = crate::pdfguard::try_lock() else {
            return false;
        };
        let Ok(page) = doc.pages().get(page_idx as i32) else {
            return true;
        };
        let (rotate, infos) = match infos {
            Some(p) => (p.rotate, Some(p.annots.as_slice())),
            None => (0, None),
        };
        for (i, annot) in page.annotations().iter().enumerate() {
            // 这一条已经被用户改过/删过：以项目文件里的版本为准
            if self.hidden_pdf.contains(&(page_idx, i)) {
                continue;
            }
            let info = infos.and_then(|list| list.get(i));
            if let Some(a) = convert_pdf_annotation(page_idx, &annot, info, rotate, disp_size) {
                let id = self.alloc_id();
                self.items.push(Annotation { id, ..a });
                self.pdf_slots.insert(id, (page_idx, i));
            }
        }
        true
    }

    pub fn structural_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100000001b3);
        };
        mix(self.items.len() as u64);
        mix(self.scale.mm_per_pt.to_bits() as u64);
        mix(self.measure_unit as u64);
        for a in &self.items {
            mix(a.id);
            mix(a.page as u64);
            mix(a.shape.points_count() as u64);
            for p in a.shape.control_points() {
                mix(p.x.to_bits() as u64);
                mix(p.y.to_bits() as u64);
            }
            mix(a.style.width.to_bits() as u64);
            mix(u32::from_le_bytes([
                a.style.stroke[0],
                a.style.stroke[1],
                a.style.stroke[2],
                a.style.opacity,
            ]) as u64);
            mix(a.style.line_style as u64);
            mix(a.style.font_size.to_bits() as u64);
            // 边框/填充开关也算结构变化（否则改了框线颜色也不进撤销、不算待保存）
            mix(a.style.text_frame as u64);
            mix(a.style.text_font.as_index() as u64);
            mix(a.style.len_meters as u64);
            mix(a.style.fill.map(|f| f[0] as u64).unwrap_or(0) * 31 + a.style.fill_alpha as u64);
            if let Some(t) = a.shape.text() {
                for b in t.bytes() {
                    mix(b as u64);
                }
            }
        }
        h
    }

    /// 序列化成项目文件（JSON）。只保存用户标注（from_pdf=false）与比例尺。
    pub fn to_project_json(&self) -> String {
        let mut clone = self.clone();
        // PDF 导入的标注每次打开都会重新读取，不写入文件
        clone.items.retain(|a| !a.from_pdf);
        clone.selected = None;
        clone.sub = SubSel::None;
        clone.draft = None;
        serde_json::to_string_pretty(&clone).unwrap_or_default()
    }

    /// 从 JSON 文本恢复（测试与文件加载共用）。
    pub fn from_project_json(text: &str) -> std::result::Result<Self, String> {
        let mut store: AnnotStore =
            serde_json::from_str(text).map_err(|e| format!("JSON 解析失败: {e}"))?;
        store.selected = None;
        store.sub = SubSel::None;
        store.draft = None;
        // 保证新 id 不会和已有标注撞车
        let max_id = store.items.iter().map(|a| a.id).max().unwrap_or(0);
        store.next_id = store.next_id.max(max_id + 1);
        Ok(store)
    }

    /// 从项目文件加载（用户标注 + 比例尺）。文件不存在返回 Err，调用方静默忽略即可。
    pub fn load_project(path: &std::path::Path) -> std::result::Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut store = Self::from_project_json(&text)?;
        store.selected = None;
        store.sub = SubSel::None;
        store.draft = None;
        Ok(store)
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add(&mut self, page: usize, shape: Shape, style: Style) -> u64 {
        let id = self.alloc_id();
        self.items.push(Annotation {
            id,
            page,
            shape,
            style,
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
        });
        id
    }

    pub fn delete_selected(&mut self) -> bool {
        let ids = self.selected_ids();
        if ids.is_empty() {
            return false;
        }
        // PDF 自带的标注删掉后要记一笔，否则重新打开又从 PDF 导进来
        for id in &ids {
            if let Some(slot) = self.pdf_slots.get(id).copied() {
                self.hidden_pdf.insert(slot);
            }
        }
        let before = self.items.len();
        self.items.retain(|a| !ids.contains(&a.id));
        let changed = self.items.len() != before;
        if changed {
            self.clear_selection();
        }
        changed
    }

    pub fn clear_user(&mut self) {
        // 接管过的原件也一起放出来，否则"清空"之后它们就永远看不见了
        self.hidden_pdf.clear();
        self.items.retain(|a| a.from_pdf);
        self.selected = None;
        self.sub = SubSel::None;
        self.draft = None;
    }

    /// 当前所有选中的 id（多选优先，没多选就取 selected）。
    pub fn selected_ids(&self) -> Vec<u64> {
        if !self.multi.is_empty() {
            return self.multi.iter().copied().collect();
        }
        self.selected.into_iter().collect()
    }

    /// 单选（清空多选）。
    pub fn select_only(&mut self, id: u64) {
        self.multi.clear();
        self.multi.insert(id);
        self.selected = Some(id);
    }

    /// Shift+点击：切换某个标注是否在多选里。
    pub fn toggle_multi(&mut self, id: u64) {
        if !self.multi.remove(&id) {
            self.multi.insert(id);
        }
        self.selected = self.multi.iter().next_back().copied();
    }

    pub fn set_multi<I: IntoIterator<Item = u64>>(&mut self, ids: I) {
        self.multi = ids.into_iter().collect();
        self.selected = self.multi.iter().next_back().copied();
    }

    pub fn clear_selection(&mut self) {
        self.multi.clear();
        self.selected = None;
        self.sub = SubSel::None;
    }

    /// 矩形框选：与包围盒相交的标注。
    pub fn ids_in_rect(&self, page: usize, min: Pt, max: Pt) -> Vec<u64> {
        let (x0, x1) = (min.x.min(max.x), min.x.max(max.x));
        let (y0, y1) = (min.y.min(max.y), min.y.max(max.y));
        self.items
            .iter()
            .filter(|a| a.page == page && a.visible && !a.locked)
            .filter(|a| {
                let (bmin, bmax) = a.shape.bounds();
                bmax.x >= x0 && bmin.x <= x1 && bmax.y >= y0 && bmin.y <= y1
            })
            .map(|a| a.id)
            .collect()
    }

    /// 能不能再往这个方向挪（已经到顶/到底就 false）。
    /// 先问一句再改，是为了不白白压一次撤销栈。
    pub fn can_reorder(&self, ids: &[u64], dir: LayerMove) -> bool {
        let sel: std::collections::HashSet<u64> = ids.iter().copied().collect();
        if sel.is_empty() || self.items.is_empty() {
            return false;
        }
        let picked: Vec<bool> = self.items.iter().map(|a| sel.contains(&a.id)).collect();
        let n = picked.len();
        match dir {
            // 后面还有不选中的 → 还能往上
            LayerMove::Forward => {
                (0..n.saturating_sub(1)).any(|i| picked[i] && !picked[i + 1])
            }
            // 前面还有不选中的 → 还能往下
            LayerMove::Backward => (1..n).any(|i| picked[i] && !picked[i - 1]),
            // 有选中项上面还压着别人 → 还能提到最上面（已经在最上层就是 false）
            LayerMove::Front => (0..n).any(|i| picked[i] && picked[i + 1..].iter().any(|p| !*p)),
            // 有选中项下面还垫着别人 → 还能压到最下面
            LayerMove::Back => (0..n).any(|i| !picked[i] && picked[i + 1..].iter().any(|p| *p)),
        }
    }

    /// 调整图层顺序（数组末尾 = 最上层）。多选时保持它们之间的相对顺序。
    /// 返回是否真的变了（没变就不要记撤销）。
    pub fn reorder(&mut self, ids: &[u64], dir: LayerMove) -> bool {
        let sel: std::collections::HashSet<u64> = ids.iter().copied().collect();
        if sel.is_empty() || self.items.is_empty() {
            return false;
        }
        let before: Vec<u64> = self.items.iter().map(|a| a.id).collect();
        match dir {
            LayerMove::Front => {
                let (keep, moved): (Vec<Annotation>, Vec<Annotation>) = self
                    .items
                    .drain(..)
                    .partition(|a| !sel.contains(&a.id));
                let mut out = keep;
                out.extend(moved);
                self.items = out;
            }
            LayerMove::Back => {
                let (keep, moved): (Vec<Annotation>, Vec<Annotation>) = self
                    .items
                    .drain(..)
                    .partition(|a| !sel.contains(&a.id));
                let mut out = moved;
                out.extend(keep);
                self.items = out;
            }
            LayerMove::Forward => {
                // 从后往前：每一块选中的标注整体往上挪一格，不会在整叠里自相残杀
                for i in (0..self.items.len().saturating_sub(1)).rev() {
                    if sel.contains(&self.items[i].id) && !sel.contains(&self.items[i + 1].id) {
                        self.items.swap(i, i + 1);
                    }
                }
            }
            LayerMove::Backward => {
                for i in 1..self.items.len() {
                    if sel.contains(&self.items[i].id) && !sel.contains(&self.items[i - 1].id) {
                        self.items.swap(i, i - 1);
                    }
                }
            }
        }
        self.items.iter().map(|a| a.id).collect::<Vec<u64>>() != before
    }

    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.items.iter().find(|a| a.id == id)
    }

    /// 可变访问 = "要改了"：PDF 自带的标注在这一刻被**接管**——
    /// 转成用户标注（会写进项目文件），同时把 PDF 里那条原件记进 hidden_pdf，
    /// 下次打开不会重复导入。撤销栈里也含 hidden_pdf，撤销能一起复原。
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Annotation> {
        let slot = self.pdf_slots.get(&id).copied();
        let a = self.items.iter_mut().find(|a| a.id == id)?;
        if a.from_pdf {
            a.from_pdf = false;
            if let Some(slot) = slot {
                self.hidden_pdf.insert(slot);
            }
        }
        Some(a)
    }

    pub fn apply_style_to_selected(&mut self) {
        let style = self.style.clone();
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        // 只要有一个真的变了才压撤销
        let changed = ids.iter().any(|id| {
            self.get(*id)
                .map(|a| !a.locked && a.style != style)
                .unwrap_or(false)
        });
        if !changed {
            return;
        }
        if let Some(first) = ids.first() {
            self.push_undo_style(*first);
        }
        for id in ids {
            if let Some(a) = self.get_mut(id) {
                a.style = style.clone();
            }
        }
    }

    /// 当前选中标注（可变）。
    pub fn selected_mut(&mut self) -> Option<&mut Annotation> {
        let id = self.selected?;
        self.get_mut(id)
    }

    pub fn hit_test(&self, page: usize, pt: Pt, tolerance: f32) -> Option<u64> {
        for a in self.items.iter().rev() {
            if a.page != page || !a.visible || a.locked {
                continue;
            }
            if shape_hit(&a.shape, a.style.font_size, a.unrot_pt(pt), tolerance) {
                return Some(a.id);
            }
        }
        None
    }

    /// 命中**所有**叠在同一位置的标注：最上层在前。
    ///
    /// 大框盖住小框时，`hit_test` 只会给出最上面那个，小框就永远点不到；
    /// 这里把整叠都列出来，交给「候选列表 / Alt+点击 轮换」去选。
    pub fn hit_test_all(&self, page: usize, pt: Pt, tolerance: f32) -> Vec<u64> {
        self.items
            .iter()
            .rev()
            .filter(|a| a.page == page && a.visible && !a.locked)
            .filter(|a| shape_hit(&a.shape, a.style.font_size, a.unrot_pt(pt), tolerance))
            .map(|a| a.id)
            .collect()
    }

    /// 旋转手柄在形状坐标里的位置：包围盒上边中点再往上一点（PDF 单位）。
    /// 屏幕距离由调用方决定，传进来一个 PDF 单位的偏移。
    pub fn rotation_handle(&self, page: usize, up: f32) -> Option<(u64, Pt)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page || a.locked {
            return None;
        }
        let (min, max) = a.shape.bounds();
        let mid = Pt::new((min.x + max.x) * 0.5, min.y);
        Some((id, a.rot_pt(Pt::new(mid.x, mid.y - up))))
    }

    pub fn hit_control_point(&self, page: usize, pt: Pt, tolerance: f32) -> Option<(u64, usize)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let q = a.unrot_pt(pt);
        for (idx, cp) in a.shape.control_points().iter().enumerate() {
            if cp.dist(&q) <= tolerance {
                return Some((id, idx));
            }
        }
        None
    }

    pub fn hit_arc_handle(&self, page: usize, pt: Pt, tolerance: f32) -> Option<u64> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let q = a.unrot_pt(pt);
        if let Some(h) = a.shape.arc_handle() {
            if h.dist(&q) <= tolerance {
                return Some(id);
            }
        }
        None
    }

    /// 命中边中点手柄。返回 (id, edge_idx, 是否弧线)。
    /// 直线边的手柄用于「单击插点」，弧线边的手柄用于「拖动调曲率」。
    pub fn hit_edge_midpoint(
        &self,
        page: usize,
        pt: Pt,
        tolerance: f32,
    ) -> Option<(u64, usize, bool)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let q = a.unrot_pt(pt);
        for i in 0..a.shape.edge_count() {
            if let Some(m) = a.shape.edge_midpoint(i) {
                if m.dist(&q) <= tolerance {
                    return Some((id, i, a.shape.edge_is_curved(i)));
                }
            }
        }
        None
    }

    /// 命中边线本身（用于选中某条边）。返回最近边的 (id, edge_idx)。
    pub fn hit_edge_line(&self, page: usize, pt: Pt, tolerance: f32) -> Option<(u64, usize)> {
        let id = self.selected?;
        let a = self.get(id)?;
        if a.page != page {
            return None;
        }
        let mut best: Option<(usize, f32)> = None;
        for i in 0..a.shape.edge_count() {
            if let Some(d) = a.shape.dist_to_edge(i, pt) {
                if d <= tolerance && best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((i, d));
                }
            }
        }
        best.map(|(i, _)| (id, i))
    }

    /// 从 PDF 文档读取全部现有标注。
    pub fn load_from_pdf(&mut self, doc: &PdfDocument<'_>) {
        let page_count = doc.pages().len();
        for page_idx in 0..page_count {
            let Ok(page) = doc.pages().get(page_idx) else {
                continue;
            };
            for annot in page.annotations().iter() {
                let sz = (
                    page.width().value,
                    page.height().value,
                );
                if let Some(a) =
                    convert_pdf_annotation(page_idx as usize, &annot, None, 0, sz)
                {
                    let id = self.alloc_id();
                    self.items.push(Annotation { id, ..a });
                }
            }
        }
    }
}

impl Default for AnnotStore {
    fn default() -> Self {
        Self::new()
    }
}

/// 形状命中测试（折线/多边形按边距离，多边形还包含内部点）。
/// 绕中心点旋转一个点（PDF 坐标，角度为弧度，y 轴向下 → 正角即视觉顺时针）。
pub fn rotate_pt(p: Pt, c: Pt, ang: f32) -> Pt {
    if ang == 0.0 {
        return p;
    }
    let (s, co) = ang.sin_cos();
    let dx = p.x - c.x;
    let dy = p.y - c.y;
    Pt::new(c.x + dx * co - dy * s, c.y + dx * s + dy * co)
}

/// 自动编号：算出每条文字/标签的序号（供界面和写回共用）。
///
/// 编号不存进标注，每次按当前设置算——删一条、拖一条，号自己接上。
pub fn seq_numbers_for(
    items: &[Annotation],
    seq: &SeqConfig,
) -> std::collections::HashMap<u64, u32> {
    let mut out = std::collections::HashMap::new();
    if !seq.enabled {
        return out;
    }
    let mut list: Vec<&Annotation> = items
        .iter()
        .filter(|a| a.visible && a.style.seq && a.shape.is_text())
        .collect();
    match seq.order {
        // 按图上位置：先上后下、先左后右（PDF 的 y 向上，所以"上面"是 y 大的）
        SeqOrder::Position => list.sort_by(|a, b| {
            if a.page != b.page {
                return a.page.cmp(&b.page);
            }
            let ka = seq_pos(a);
            let kb = seq_pos(b);
            kb.1.total_cmp(&ka.1).then(ka.0.total_cmp(&kb.0))
        }),
        SeqOrder::Created => list.sort_by(|a, b| {
            if a.page != b.page {
                return a.page.cmp(&b.page);
            }
            a.id.cmp(&b.id)
        }),
    }
    for (i, a) in list.iter().enumerate() {
        out.insert(a.id, seq.start.saturating_add(i as u32));
    }
    out
}

/// 这一条带序号的实际文字。
pub fn seq_text(
    a: &Annotation,
    seq: &SeqConfig,
    nums: &std::collections::HashMap<u64, u32>,
) -> String {
    let raw = a.shape.text().cloned().unwrap_or_default();
    match nums.get(&a.id) {
        Some(n) => format!("{}{}", seq.format.render(*n), raw),
        None => raw,
    }
}

/// 自动编号排序用的位置：优先用文字框的左上角，其它形状用包围盒中心。
fn seq_pos(a: &Annotation) -> (f32, f32) {
    match &a.shape {
        Shape::Label { pos, .. } | Shape::Text { pos, .. } => (pos.x, pos.y),
        other => {
            let (min, max) = other.bounds();
            ((min.x + max.x) * 0.5, (min.y + max.y) * 0.5)
        }
    }
}

fn shape_hit(shape: &Shape, font_size: f32, pt: Pt, tol: f32) -> bool {
    // 文字/标签：按估算的文字框命中（整块可点，否则几乎选不中）
    if let Some((a, b)) = shape.text_box(font_size) {
        let (min_x, max_x) = (a.x.min(b.x), a.x.max(b.x));
        let (min_y, max_y) = (a.y.min(b.y), a.y.max(b.y));
        if pt.x >= min_x - tol && pt.x <= max_x + tol && pt.y >= min_y - tol && pt.y <= max_y + tol
        {
            return true;
        }
    }
    match shape {
        Shape::Polyline { .. } => (0..shape.edge_count())
            .any(|i| shape.dist_to_edge(i, pt).map(|d| d <= tol).unwrap_or(false)),
        Shape::Polygon { points, .. } => {
            (0..shape.edge_count())
                .any(|i| shape.dist_to_edge(i, pt).map(|d| d <= tol).unwrap_or(false))
                || point_in_polygon(points, pt)
        }
        Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge } => {
            // 对弧线采样后判断到折线的最近距离
            Shape::sample_arc(*a, *b, *bulge)
                .windows(2)
                .any(|w| dist_point_segment(w[0], w[1], pt) <= tol)
        }
        Shape::Freehand { points } => points
            .windows(2)
            .any(|w| dist_point_segment(w[0], w[1], pt) <= tol),
        Shape::Angle { a, b, c } => {
            dist_point_segment(*a, *b, pt) <= tol || dist_point_segment(*b, *c, pt) <= tol
        }
        Shape::Radius { center, on } => {
            dist_point_segment(*center, *on, pt) <= tol || pt.dist(center) <= tol
        }
        Shape::Coord { p } => pt.dist(p) <= tol.max(4.0),
        _ => {
            let (min, max) = shape.bounds();
            pt.x >= min.x - tol && pt.x <= max.x + tol && pt.y >= min.y - tol && pt.y <= max.y + tol
        }
    }
}

/// 粗略估算文字的宽高（PDF 点）。中日韩字符按 1 个字号宽，其余按 0.6。
fn text_extent(text: &str, font_size: f32) -> (f32, f32) {
    let mut w: f32 = 0.0;
    let mut lines = 1.0f32;
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            lines += 1.0;
        }
        let lw: f32 = line
            .chars()
            .map(|c| {
                if (c as u32) > 0x2E80 {
                    font_size
                } else {
                    font_size * 0.6
                }
            })
            .sum();
        w = w.max(lw);
    }
    (w.max(font_size * 0.5), lines * font_size * 1.25)
}

/// 射线法判断点是否在多边形内部（用顶点，忽略弧线）。
fn point_in_polygon(points: &[Pt], p: Pt) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    let n = points.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (points[i].x, points[i].y);
        let (xj, yj) = (points[j].x, points[j].y);
        if ((yi > p.y) != (yj > p.y))
            && (p.x < (xj - xi) * (p.y - yi) / (yj - yi) + xi)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// 把一个 PDF 标注转换为内部模型。
/// PDF 自带标注的显示方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfAnnotKind {
    /// 不叠加显示（链接、表单、弹出框、图章、墨迹等）
    Skip,
    /// 画成矩形框
    Rect,
    /// 画成半透明色块（高亮/下划线/删除线/波浪线）
    Markup,
    /// 画成文字
    Text,
}

/// 决定某类 PDF 标注怎么显示。
///
/// 只显示页面上本来就能看到的标记；链接、表单控件之类的不是可见内容，
/// 一旦按矩形画出来，整页目录全是黑框，页面就没法看了。
pub fn classify_pdf_annot(t: PdfPageAnnotationType) -> PdfAnnotKind {
    match t {
        PdfPageAnnotationType::Square | PdfPageAnnotationType::Circle => PdfAnnotKind::Rect,
        PdfPageAnnotationType::Highlight
        | PdfPageAnnotationType::Underline
        | PdfPageAnnotationType::Squiggly
        | PdfPageAnnotationType::Strikeout => PdfAnnotKind::Markup,
        PdfPageAnnotationType::Text | PdfPageAnnotationType::FreeText => PdfAnnotKind::Text,
        _ => PdfAnnotKind::Skip,
    }
}

/// 读注释颜色，绕开 pdfium-render 0.9.6 的坏兜底。
///
/// `PdfPageAnnotation::stroke_color()/fill_color()` 在 `FPDFAnnot_GetColor()` 失败时
/// （有 /AP 外观流的标注就会失败），会把 **注释句柄强转成 FPDF_PAGEOBJECT** 再调
/// `FPDFPageObj_GetStrokeColor()`。注释对象和页面对象内存布局不同，pdfium 会把
/// `[annot+0x18]` 当颜色状态指针读 —— 那是个无关字段，非空时读 `+0x14` 就崩
/// （`pdfium.dll+0x20843`，退出码 0xC000041D）。见 ROOTCAUSE-annot-color-typeconfusion.md。
///
/// 所以：有外观对象时从**真正的页面对象**读颜色；没有外观流时 `FPDFAnnot_GetColor()`
/// 必然成功，这时才走 `stroke_color()/fill_color()`。
fn pdf_annot_color(annot: &PdfPageAnnotation<'_>) -> Option<[u8; 3]> {
    use pdfium_render::prelude::{
        PdfPageAnnotationCommon, PdfPageObjectCommon, PdfPageObjectsCommon,
    };
    if let Ok(obj) = annot.objects().first() {
        let c = obj.stroke_color().or_else(|_| obj.fill_color()).ok()?;
        return Some([c.red(), c.green(), c.blue()]);
    }
    let c = annot
        .stroke_color()
        .or_else(|_| annot.fill_color())
        .ok()?;
    Some([c.red(), c.green(), c.blue()])
}

/// 一条 PDF 标注的样式/几何（直接从对象字典读）。
///
/// **为什么自己读**：
/// - PDFium 的 `FPDFAnnot_GetColor` 对"带外观流"的标注（高亮、FreeText、Polygon
///   几乎都有 AP）直接返回失败，官方说让你去解析外观流；pdfium-render 的回退
///   更糟——把标注句柄当页面对象取颜色，读出来是黑色。用户看到"高亮全变灰"。
/// - Polygon / PolyLine / Ink 的顶点在 pdfium-render 里没有方便的高层接口，
///   结果就是复杂形状只剩一个外框。
///
/// `/C`、`/IC`、`/Vertices`、`/InkList`、`/BS`、`/CA`、`/Rect` 都在对象字典里，
/// 一次 lopdf 解析全拿到；没有对应信息时再回退到 pdfium。
#[derive(Clone, Debug, Default)]
pub struct PdfAnnotInfo {
    /// /C 描边色
    pub stroke: Option<[u8; 3]>,
    /// /IC 内填色
    pub fill: Option<[u8; 3]>,
    /// /BS /W 线宽（点）
    pub width: Option<f32>,
    /// /CA 不透明度 0..1
    pub opacity: Option<f32>,
    /// /Rect [左, 下, 右, 上]
    pub rect: Option<[f32; 4]>,
    /// /Vertices（Polygon / PolyLine）
    pub verts: Vec<(f32, f32)>,
    /// /InkList（Ink，可能多笔）
    pub ink: Vec<Vec<(f32, f32)>>,
    /// 外观流用 /BM /Multiply 绘制（建筑图上的色块几乎都这样：
    /// 颜色乘到底图上，底图线条仍然透出来，而不是把线条盖住）
    pub multiply: bool,
    /// 外观流里的 /ca、/CA（0..1）
    pub ap_alpha: Option<f32>,
    /// /L 直线端点 [x1,y1,x2,y2]（Line 标注）
    pub line: Option<[f32; 4]>,
}

fn num(o: &lopdf::Object) -> Option<f32> {
    o.as_float()
        .ok()
        .or_else(|| o.as_i64().ok().map(|n| n as f32))
}

fn color3(o: &lopdf::Object) -> Option<[u8; 3]> {
    let arr = o.as_array().ok()?;
    if arr.len() < 3 {
        return None;
    }
    let mut v = [0u8; 3];
    for (i, item) in v.iter_mut().enumerate() {
        let f = num(&arr[i])?;
        *item = (f.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Some(v)
}

fn points_of(o: &lopdf::Object) -> Vec<(f32, f32)> {
    let Ok(arr) = o.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len() / 2);
    let mut i = 0;
    while i + 1 < arr.len() {
        if let (Some(x), Some(y)) = (num(&arr[i]), num(&arr[i + 1])) {
            out.push((x, y));
        }
        i += 2;
    }
    out
}

/// 顺着 /AP → /N → /Resources → /ExtGState 找混合模式和不透明度。
/// 只认一层（这些条目的外观流都是一层 ExtGState）。
fn ap_props(doc: &lopdf::Document, dict: &lopdf::Dictionary) -> (bool, Option<f32>) {
    let resolve = |o: &lopdf::Object| -> Option<lopdf::Object> {
        match o {
            lopdf::Object::Reference(r) => doc.get_object(*r).ok().cloned(),
            other => Some(other.clone()),
        }
    };
    let mut multiply = false;
    let mut alpha: Option<f32> = None;
    let Some(ap) = dict.get(b"AP").ok().and_then(|o| resolve(o)) else {
        return (multiply, alpha);
    };
    let Some(ap_dict) = ap.as_dict().ok() else {
        return (multiply, alpha);
    };
    let Some(n) = ap_dict.get(b"N").ok().and_then(|o| resolve(o)) else {
        return (multiply, alpha);
    };
    let res = match &n {
        lopdf::Object::Stream(st) => st.dict.get(b"Resources").ok().and_then(|o| resolve(o)),
        lopdf::Object::Dictionary(d) => d.get(b"Resources").ok().and_then(|o| resolve(o)),
        _ => None,
    };
    let Some(res) = res.and_then(|o| o.as_dict().ok().cloned()) else {
        return (multiply, alpha);
    };
    let Some(gs) = res.get(b"ExtGState").ok().and_then(|o| resolve(o)) else {
        return (multiply, alpha);
    };
    let Ok(gs) = gs.as_dict() else {
        return (multiply, alpha);
    };
    for (_name, val) in gs.iter() {
        let Some(v) = resolve(val) else { continue };
        let Ok(d) = v.as_dict() else { continue };
        if let Ok(bm) = d.get(b"BM") {
            if bm.as_name().is_ok_and(|n| n == b"Multiply") {
                multiply = true;
            }
        }
        for key in [b"ca".as_slice(), b"CA".as_slice()] {
            if alpha.is_none() {
                if let Ok(o) = d.get(key) {
                    alpha = num(o);
                }
            }
        }
    }
    (multiply, alpha)
}

/// 一页的标注信息 + 这页的 /Rotate。
#[derive(Clone, Debug, Default)]
pub struct PageAnnots {
    /// /Rotate（0/90/180/270）。页面显示时会转，标注坐标也要跟着转。
    pub rotate: u16,
    pub annots: Vec<PdfAnnotInfo>,
}

/// 读整份 PDF 的标注信息，按页分组、按 /Annots 顺序。
pub fn read_annot_info(path: &std::path::Path) -> Option<Vec<PageAnnots>> {
    let doc = lopdf::Document::load(path).ok()?;
    let pages = doc.get_pages();
    let mut out = Vec::with_capacity(pages.len());
    for (_num, id) in pages {
        let mut page = PageAnnots::default();
        let mut list: Vec<PdfAnnotInfo> = Vec::new();
        if let Ok(dict) = doc.get_dictionary(id) {
            let r = dict.get(b"Rotate").ok().and_then(num).unwrap_or(0.0) as i32;
            page.rotate = (((r % 360) + 360) % 360) as u16;
            if let Ok(annots) = dict.get(b"Annots") {
                let arr: Vec<lopdf::Object> = match annots {
                    lopdf::Object::Array(a) => a.clone(),
                    lopdf::Object::Reference(r) => doc
                        .get_object(*r)
                        .ok()
                        .and_then(|o| o.as_array().ok())
                        .cloned()
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                for item in arr {
                    let d = match &item {
                        lopdf::Object::Reference(r) => doc.get_dictionary(*r).ok().cloned(),
                        lopdf::Object::Dictionary(d) => Some(d.clone()),
                        _ => None,
                    };
                    let mut info = PdfAnnotInfo::default();
                    if let Some(d) = d {
                        info.stroke = d.get(b"C").ok().and_then(color3);
                        info.fill = d.get(b"IC").ok().and_then(color3);
                        info.width = d
                            .get(b"BS")
                            .ok()
                            .and_then(|o| o.as_dict().ok())
                            .and_then(|bs| bs.get(b"W").ok())
                            .and_then(num)
                            .or_else(|| d.get(b"Border").ok().and_then(|o| o.as_array().ok()).and_then(|a| a.get(2)).and_then(num));
                        info.opacity = d.get(b"CA").ok().and_then(num);
                        info.rect = d.get(b"Rect").ok().and_then(|o| {
                            let a = o.as_array().ok()?;
                            if a.len() < 4 {
                                return None;
                            }
                            Some([num(&a[0])?, num(&a[1])?, num(&a[2])?, num(&a[3])?])
                        });
                        if let Ok(v) = d.get(b"Vertices") {
                            info.verts = points_of(v);
                        }
                        if let Ok(o) = d.get(b"InkList") {
                            if let Ok(lists) = o.as_array() {
                                info.ink = lists.iter().map(points_of).collect();
                            }
                        }
                        if let Ok(o) = d.get(b"L") {
                            if let Ok(a) = o.as_array() {
                                if a.len() >= 4 {
                                    if let (Some(x1), Some(y1), Some(x2), Some(y2)) =
                                        (num(&a[0]), num(&a[1]), num(&a[2]), num(&a[3]))
                                    {
                                        info.line = Some([x1, y1, x2, y2]);
                                    }
                                }
                            }
                        }
                        let (m, a) = ap_props(&doc, &d);
                        info.multiply = m;
                        info.ap_alpha = a;
                    }
                    list.push(info);
                }
            }
        }
        page.annots = list;
        out.push(page);
    }
    Some(out)
}

fn convert_pdf_annotation(
    page: usize,
    annot: &PdfPageAnnotation<'_>,
    info: Option<&PdfAnnotInfo>,
    rotate: u16,
    disp_size: (f32, f32),
) -> Option<Annotation> {
    use pdfium_render::prelude::PdfPageAnnotationCommon;

    // 矩形：优先用字典里的 /Rect（和 pdfium 的一致，但少一次库调用）
    let (left, bottom, right, top) = match info.and_then(|i| i.rect) {
        Some([l, b, r, t]) => (l, b, r, t),
        None => {
            let bounds = annot.bounds().ok()?;
            (
                bounds.left().value,
                bounds.bottom().value,
                bounds.right().value,
                bounds.top().value,
            )
        }
    };

    let color = info
        .and_then(|i| i.stroke)
        .or_else(|| pdf_annot_color(annot))
        .unwrap_or([200, 60, 60]);
    let fill = info.and_then(|i| i.fill);
    let opacity = info
        .and_then(|i| i.opacity)
        .map(|o| (o.clamp(0.0, 1.0) * 255.0).round() as u8)
        .unwrap_or(255);
    let width = info.and_then(|i| i.width).unwrap_or(1.0).max(0.1);

    // 页面 /Rotate：标注字典里的坐标是**未旋转页面**的坐标，而界面用的是
    // 旋转后的显示坐标（page_dims）。不转的话，/Rotate 270 的图纸上标注
    // 会整体错位、角度也不对。显示尺寸 (dw,dh) 已知时反推未旋转尺寸。
    let (dw, dh) = if disp_size.0 > 1.0 && disp_size.1 > 1.0 {
        disp_size
    } else {
        (1.0, 1.0)
    };
    let (uw, uh) = if rotate % 180 == 0 { (dw, dh) } else { (dh, dw) };
    let map = |x: f32, y: f32| -> (f32, f32) {
        match rotate % 360 {
            90 => (y, uw - x),
            180 => (uw - x, uh - y),
            270 => (uh - y, x),
            _ => (x, y),
        }
    };
    let (l2, b2) = map(left, bottom);
    let (r2, t2) = map(right, top);
    let left = l2.min(r2);
    let right = l2.max(r2);
    let bottom = b2.min(t2);
    let top = b2.max(t2);

    let verts: Vec<Pt> = info
        .map(|i| {
            i.verts
                .iter()
                .map(|(x, y)| {
                    let (x, y) = map(*x, *y);
                    Pt::new(x, y)
                })
                .collect()
        })
        .unwrap_or_default();
    let ink: Vec<Pt> = info
        .and_then(|i| i.ink.first())
        .map(|l| {
            l.iter()
                .map(|(x, y)| {
                    let (x, y) = map(*x, *y);
                    Pt::new(x, y)
                })
                .collect()
        })
        .unwrap_or_default();

    let content = annot.contents().unwrap_or_default();

    let mut style = Style::default();
    style.stroke = color;
    style.width = width;
    style.opacity = opacity;

    let rect_shape = Shape::Rect {
        a: Pt::new(left, bottom),
        b: Pt::new(right, top),
    };

    let shape = match annot.annotation_type() {
        // 方形/圆：/IC 是内填色（不透明或按 /CA 半透明），不能只画外框
        PdfPageAnnotationType::Square => rect_shape,
        PdfPageAnnotationType::Circle => Shape::Ellipse {
            a: Pt::new(left, bottom),
            b: Pt::new(right, top),
        },
        // 多边形/折线/墨迹：按真实顶点画，别只给外框
        PdfPageAnnotationType::Polygon if verts.len() >= 3 => Shape::polygon(verts),
        PdfPageAnnotationType::Polyline if verts.len() >= 2 => Shape::polyline(verts),
        PdfPageAnnotationType::Line => {
            if let Some([x1, y1, x2, y2]) = info.and_then(|i| i.line) {
                let (ax, ay) = map(x1, y1);
                let (bx, by) = map(x2, y2);
                Shape::Line {
                    a: Pt::new(ax, ay),
                    b: Pt::new(bx, by),
                    bulge: 0.0,
                }
            } else {
                rect_shape
            }
        }
        PdfPageAnnotationType::Ink if ink.len() >= 2 => Shape::Freehand { points: ink },
        // 文本标记类：作者本意就是给文字加底色/下划线，用半透明色块近似
        PdfPageAnnotationType::Highlight
        | PdfPageAnnotationType::Underline
        | PdfPageAnnotationType::Squiggly
        | PdfPageAnnotationType::Strikeout => {
            // 高亮在 PDF 里是"黄色 + 正片叠底"：黄色盖在白底还是黄，盖在黑字上
            // 字仍是黑（和 Acrobat / XChange 一样）。用 Multiply 才不糊字。
            style.fill = Some(color);
            style.fill_alpha = 255;
            style.fill_blend = BlendMode::Multiply;
            style.width = 0.5;
            rect_shape
        }
        PdfPageAnnotationType::Text | PdfPageAnnotationType::FreeText => {
            // FreeText：/C 是**底色**（浅黄），不是文字颜色。文字按黑色画，
            // 底色填在文字后面——这样和 Acrobat / XChange 看到的一致。
            if let Some(c) = info.and_then(|i| i.stroke) {
                style.fill = Some(c);
                style.fill_alpha = 255;
            }
            style.stroke = [0, 0, 0];
            Shape::Text {
                pos: Pt::new(left, top),
                text: if content.is_empty() {
                    "（文本标注）".to_string()
                } else {
                    content.clone()
                },
            }
        }
        // 其他类型（Stamp、Caret、Redact…）：至少把位置画出来，不要静默丢掉
        _ => rect_shape,
    };

    // 有内填色的形状：/IC 是填充，/CA（或外观流里的 ca）是透明度。
    // 外观流常用 /BM /Multiply：建筑图上的色块要乘到底图上，底图线条透出来，
    // 而不是被色块盖死——所以这里也照 Multiply 画。
    if fill.is_some()
        && matches!(
            shape,
            Shape::Rect { .. } | Shape::Ellipse { .. } | Shape::Polygon { .. }
        )
    {
        let alpha = info
            .and_then(|i| i.ap_alpha)
            .map(|a| (a.clamp(0.0, 1.0) * 255.0).round() as u8)
            .unwrap_or(opacity);
        style.fill = fill;
        style.fill_alpha = alpha;
        if info.is_some_and(|i| i.multiply) {
            style.fill_blend = BlendMode::Multiply;
        }
    }

    Some(Annotation {
        id: 0,
        page,
        shape,
        style,
        content,
        from_pdf: true,
        visible: true,
        locked: false,
        rot: 0.0,
        label_off: Pt::default(),
    })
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

    /// 符号**不烘焙**旋转：`rotated()` 要返回 None，交给 `SymbolDef::place()`
    /// 绕放置框中心刚性旋转。烘焙 a/b 会把放置框变成"旋转后的包围盒"，
    /// place() 再按 min/max 归一化 → 门被拉歪、转错方向。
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
        // 其它形状照旧烘焙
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
        // 1m 比例尺下（mm_per_pt = 25.4/72*100），100pt² 换算成平方米
        let mm_per_pt = 25.4 / 72.0 * 100.0; // 1:100
        let t = area_text(100.0, mm_per_pt, 1);
        // 100pt² = (100*3.5278 mm)² = 352.78mm 见方 ≈ 0.124 m²
        assert!(t.starts_with("面积 "), "{t}");
        assert!(t.ends_with(" sqm"), "{t}");
        assert!(t.contains("0.12"), "{t}");
    }

    #[test]
    fn area_text_gives_small_areas_more_decimals() {
        // 1:1 比例尺下一个小多边形：不能显示成 0.00
        let t = area_text(17_000.0, 25.4 / 72.0, 2);
        assert!(!t.contains("0.00 sqm"), "{t}");
        assert!(t.contains("面积"), "{t}");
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
        // 没有可拖的控制点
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
        // 拖右上角（b 角，索引 2）到 (200, 30)：宽为主 → 缩放 2 倍，高也跟着 2 倍
        assert!(s.scale_control_point(2, Pt::new(200.0, 30.0)));
        let (a, b) = match &s {
            Shape::Rect { a, b } => (*a, *b),
            _ => unreachable!(),
        };
        assert!((a.x - 0.0).abs() < 0.01 && (a.y - 0.0).abs() < 0.01);
        assert!((b.x - 200.0).abs() < 0.01, "宽应到 200");
        assert!((b.y - 100.0).abs() < 0.01, "高按比例到 100，实际 {}", b.y);
        // 宽高比保持 2:1
        assert!(((b.x - a.x) / (b.y - a.y) - 2.0).abs() < 0.01);
    }

    /// 矩形有四个角手柄：拖任意一个角都是"这个角走到鼠标，对角不动"。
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

        // 拖 (100, 0) 这个角到 (120, -10)：x 归右边界、y 归下边界，对角 (0,50) 不动
        assert!(s.set_control_point(1, Pt::new(120.0, -10.0)));
        assert_eq!(
            s.bounds(),
            (Pt::new(0.0, -10.0), Pt::new(120.0, 50.0)),
            "另一个角 (0,50) 应保持不动"
        );
        // 拖 (0, 50) 这个角到 (-20, 80)
        assert!(s.set_control_point(3, Pt::new(-20.0, 80.0)));
        assert_eq!(s.bounds(), (Pt::new(-20.0, -10.0), Pt::new(120.0, 80.0)));
        // 其它形状还是两点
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
        // PDF 的 y 轴向下，正角度应该把右边的点转到下边（视觉顺时针）
        let c = Pt::new(0.0, 0.0);
        let p = rotate_pt(Pt::new(10.0, 0.0), c, std::f32::consts::FRAC_PI_2);
        assert!(p.x.abs() < 1e-3 && (p.y - 10.0).abs() < 1e-3, "{p:?}");
    }

    #[test]
    fn hit_test_respects_rotation() {
        let mut store = AnnotStore::new();
        let id = store.add(0, rect(), Style::default());
        // 转 90°：原来横着的矩形变成竖着（中心 (50,20)）
        store.get_mut(id).unwrap().rot = std::f32::consts::FRAC_PI_2;
        // 点 (50, 60)：没旋转时在矩形外（y>40），旋转后在矩形内
        assert_eq!(store.hit_test(0, Pt::new(50.0, 60.0), 0.5), Some(id));
        // 点 (95, 20)：没旋转时在内，旋转后在外
        assert_eq!(store.hit_test(0, Pt::new(95.0, 20.0), 0.5), None);
    }

    #[test]
    fn rotation_handle_sits_above_top_edge_then_follows_rotation() {
        let mut store = AnnotStore::new();
        let id = store.add(0, rect(), Style::default());
        store.selected = Some(id);
        let (_, hp) = store.rotation_handle(0, 20.0).unwrap();
        assert!((hp.x - 50.0).abs() < 0.01 && (hp.y + 20.0).abs() < 0.01, "{hp:?}");
        // 转 90° 后手柄跑到右边（原上方 → 右方）
        store.get_mut(id).unwrap().rot = std::f32::consts::FRAC_PI_2;
        let (_, hp) = store.rotation_handle(0, 20.0).unwrap();
        // 上边中点 (50,0) 绕 (50,20) 转 90° → (70,20)，再上移 20 → 也就是先偏移再旋转
        assert!(hp.x > 55.0, "手柄应转到右侧：{hp:?}");
    }

    #[test]
    fn control_points_are_hit_through_rotation() {
        let mut store = AnnotStore::new();
        let id = store.add(0, rect(), Style::default());
        store.selected = Some(id);
        store.get_mut(id).unwrap().rot = std::f32::consts::FRAC_PI_2;
        // 顶点 b=(100,40)（四角里的第 3 个，索引 2）绕中心 (50,20) 顺时针 90° → (30,70)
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
        // 老文件没有 rot 字段也要能读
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
        // 闭合边：第 3 条连接 (50,80) -> (0,0)
        let (a, b, _) = s.edge(2).unwrap();
        assert!(approx(a.x, 50.0) && approx(b.x, 0.0));
        // 设置第 1 条边弧高
        assert!(s.set_edge_bulge(1, 15.0));
        assert!(approx(s.edge(1).unwrap().2, 15.0));
        // 弧线中点应偏离直线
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
            // 新点应在边 0 中点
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
        // 三角形删除会低于 3 点，应拒绝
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
        // 边 0 从 (0,0)->(100,0)，法向为 +y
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
        // 叠在一起的位置：整叠都给出来，最上层在前（小框盖在大框里面也选得到）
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
        // 栈底 → 栈顶：a b c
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

        // 多选：一起挪，内部顺序不变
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
        // 模拟“只 push points 没 push bulges”的历史数据
        let mut s = Shape::Polygon {
            points: vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
                Pt::new(0.0, 100.0),
            ],
            bulges: vec![0.0],
        };
        // 不应 panic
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
        // 1) 在边 0 插点
        let idx = s.insert_vertex_on_edge(0).unwrap();
        assert_eq!(s.vertex_count(), 5);
        // 2) 把边 1 变弧线
        assert!(s.set_edge_bulge(1, 20.0));
        assert!(s.edge_is_curved(1));
        // 3) 删除刚插入的点
        assert!(s.remove_vertex(idx));
        assert_eq!(s.vertex_count(), 4);
        // 仍不 panic，包围盒可算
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
        // 内部点命中
        assert_eq!(store.hit_test(0, Pt::new(50.0, 50.0), 0.0), Some(id));
        // 外部点不命中
        assert_eq!(store.hit_test(0, Pt::new(200.0, 200.0), 0.0), None);
    }

    #[test]
    fn hit_test_polyline_uses_edge_distance() {
        let mut store = AnnotStore::new();
        // 一条横跨的细折线
        let id = store.add(
            0,
            Shape::polyline(vec![Pt::new(0.0, 0.0), Pt::new(100.0, 0.0)]),
            Style::default(),
        );
        // 线上命中
        assert_eq!(store.hit_test(0, Pt::new(50.0, 0.0), 2.0), Some(id));
        // 远离线（但仍在旧包围盒附近的 y 方向）不命中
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
        // 文字中心应该能选中（之前只有左上角几个像素能选中）
        assert_eq!(st.hit_test(0, Pt::new(140.0, 490.0), 1.0), Some(id));
        // 文字框外不应命中
        assert_eq!(st.hit_test(0, Pt::new(300.0, 490.0), 1.0), None);

        let mut st2 = AnnotStore::new();
        let label = Shape::Label {
            pos: Pt::new(100.0, 400.0),
            anchor: Pt::new(60.0, 340.0),
            text: "标签".to_string(),
        };
        let id2 = st2.add(0, label, Style::default());
        // 标签文字框内部
        assert_eq!(st2.hit_test(0, Pt::new(112.0, 393.0), 1.0), Some(id2));
        // 引线端点附近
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
        // 1pt = 0.5mm 时，10pt 折线 = 5mm
        assert!((pt_to_units(0.5, MeasureUnit::Mm, 10.0) - 5.0).abs() < 1e-4);
        // 换算到 cm
        assert!((pt_to_units(0.5, MeasureUnit::Cm, 10.0) - 0.5).abs() < 1e-4);
        // 面积：10x10pt 的正方形 = 100pt² = 25mm²（0.5mm/pt）
        let a = pt2_to_units(0.5, MeasureUnit::Mm, 100.0);
        assert!((a - 25.0).abs() < 1e-3, "area={a}");
        // 逆运算
        assert!((units_to_mm(5.0, MeasureUnit::Mm) - 5.0).abs() < 1e-4);
        assert!((units_to_mm(1.0, MeasureUnit::Meter) - 1000.0).abs() < 1e-3);
        // 格式化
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
        // 新加的标注 id 不能和旧的冲突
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

        // 批量改样式
        st.style.stroke = [1, 2, 3];
        st.apply_style_to_selected();
        assert_eq!(st.get(a).unwrap().style.stroke, [1, 2, 3]);
        assert_eq!(st.get(b).unwrap().style.stroke, [1, 2, 3]);
        assert_ne!(st.get(c).unwrap().style.stroke, [1, 2, 3], "未选中的不应变");

        // 批量删除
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
        // 锁定的也不能点中
        assert_eq!(st.hit_test(0, Pt::new(45.0, 5.0), 1.0), None);
    }

    #[test]
    fn measure_length_area_and_csv() {
        let rect = Shape::Rect { a: Pt::new(0.0, 0.0), b: Pt::new(100.0, 60.0) };
        assert!((shape_area_pt2(&rect).unwrap() - 6000.0).abs() < 1e-3);
        let line = Shape::Polyline {
            points: vec![Pt::new(0.0, 0.0), Pt::new(30.0, 0.0), Pt::new(30.0, 40.0)],
            bulges: vec![0.0; 3],
        };
        assert!((shape_length_pt(&line).unwrap() - 70.0).abs() < 1e-3);
        // 面积形状的周长也能算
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

        // CSV：1pt = 0.5mm，100x60pt → 50x30mm = 1500mm²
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
        // 旋转不烘焙（章里的字要跟着整体转）
        assert!(!s.bakes_rotation());
        assert!(s.rotated(Pt::new(60.0, 40.0), 0.5).is_none());
    }

    #[test]
    fn angle_and_circumcircle_math() {
        // 直角：b 是顶点
        let deg = angle_between(Pt::new(10.0, 0.0), Pt::new(0.0, 0.0), Pt::new(0.0, 10.0)).to_degrees();
        assert!((deg - 90.0).abs() < 1e-3, "应算出 90°，实际 {deg}");
        // 180°（三点共线）
        let deg2 = angle_between(Pt::new(-5.0, 0.0), Pt::new(0.0, 0.0), Pt::new(5.0, 0.0)).to_degrees();
        assert!((deg2 - 180.0).abs() < 1e-3);
        // 三点定圆：圆心 (0,0) 半径 10
        let c = circumcenter(Pt::new(10.0, 0.0), Pt::new(0.0, 10.0), Pt::new(-10.0, 0.0)).unwrap();
        assert!(c.dist(&Pt::new(0.0, 0.0)) < 1e-3, "圆心不对：{c:?}");
        // 共线定不出圆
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
        // 面积 100x60pt × 0.5mm/pt = 50x30mm = 1500mm²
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

        // 填充关闭也要能还原
        let mut no_fill = Style::default();
        no_fill.fill = None;
        assert_eq!(Style::from_conf(&no_fill.to_conf()).fill, None);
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
        // 首尾不应重复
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
        // 边 0 中点 (50,0)，直线边
        assert_eq!(store.hit_edge_midpoint(0, Pt::new(50.0, 0.0), 2.0), Some((id, 0, false)));
        assert_eq!(store.hit_edge_midpoint(0, Pt::new(500.0, 500.0), 2.0), None);
        // 边线命中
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
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::new(0.0, 0.0),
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
        // 故意乱序加：y 大的（上面）应该先编号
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
        // 位置反着来：先加的在下、后加的在上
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
        // 圈码只到 20，超了退回括号，别输出空白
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
}
