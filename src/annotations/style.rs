use super::*;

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
