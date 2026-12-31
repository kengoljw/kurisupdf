use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineStyle {
    Solid,
    Dashed,
    Dotted,
    DashDot,
    /// 云线：矩形/多边形沿轮廓生成半圆浪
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

}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorStyle {
    #[default]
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

/// 标签引线引脚位置。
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

/// 标注文字字体族（只影响标注文字，不动界面/图库）；默认自带 Noto Sans SC。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFont {
    /// 默认无衬线（Noto Sans SC + Latin）
    #[default]
    Sans,
    Light,
    Song,
    /// 仿宋（工程图常用正文）
    FangSong,
    Hei,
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
    /// 字体族名（`fonts.rs` 注册）；默认可走比例字体链。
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

    /// 第 n 个的写法（含结尾分隔：数字后跟空格）。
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

/// 1..=20 的圈码；超出返回 None。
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SeqOrder {
    /// 按页面+位置（先上后下、先左后右）
    #[default]
    Position,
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
    /// 填充规则：true=奇偶（重叠挖空），false=非零环绕（重叠填满）。
    pub fill_even_odd: bool,
    /// 填充混合：正常覆盖 / 正片叠底。
    pub fill_blend: BlendMode,
    pub label_anchor: AnchorStyle,
    pub label_pin: PinPos,
    /// 加粗（描边模拟）。
    pub text_bold: bool,
    pub text_italic: bool,
    pub text_align: TextAlign,
    pub decimals: u8,
    /// 折线/多边形是否叠加显示长度/面积。
    #[serde(default)]
    pub show_measure: bool,
    /// 参与自动编号（总开关在 `AnnotStore::seq`）。
    #[serde(default = "bool_true")]
    pub seq: bool,
    /// 文字下划线（FreeText 无此属性，写回时需生成外观流）。
    #[serde(default)]
    pub text_underline: bool,
    /// 直排文字（竖排）：文字从上到下、列从右到左。
    #[serde(default)]
    pub text_vertical: bool,
    /// 行距倍数（1.0 = 单倍）。
    #[serde(default = "default_line_spacing")]
    pub line_spacing: f32,
    /// 文字标注边框开关（用 `stroke`/`width`）与填充开关。
    #[serde(default)]
    pub text_frame: bool,
    #[serde(default)]
    pub text_font: TextFont,
    /// 长度标注按米写（默认毫米取整）；建筑图两种写法：`12480` / `12.5m`。
    #[serde(default)]
    pub len_meters: bool,
    /// 长度尺寸标注（折线/线段）的尺寸线偏移，毫米。默认 10mm（GB/T 50001）。
    #[serde(default = "default_dim_offset_mm")]
    pub dim_offset_mm: f32,
}

/// 长度尺寸标注默认偏移（毫米，GB/T 50001：图样轮廓线以外的尺寸线距轮廓线不宜小于 10mm）。
pub fn default_dim_offset_mm() -> f32 {
    10.0
}

/// 默认行距倍数。
pub fn default_line_spacing() -> f32 {
    1.2
}

/// 文字列表类型：有序（1. 2. 3.）/ 无序（•）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextListKind {
    Ordered,
    Unordered,
}

const LIST_BULLET: &str = "•";

/// 拆出行首缩进、去掉列表标记后的正文，以及已有标记类型（无标记为 None）。
fn parse_list_line(line: &str) -> (&str, &str, Option<TextListKind>) {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let (indent, rest) = line.split_at(indent_len);
    if let Some(r) = rest.strip_prefix(LIST_BULLET) {
        return (indent, r.strip_prefix(' ').unwrap_or(r), Some(TextListKind::Unordered));
    }
    for prefix in ["- ", "* "] {
        if let Some(r) = rest.strip_prefix(prefix) {
            return (indent, r, Some(TextListKind::Unordered));
        }
    }
    // 有序标记：行首数字后跟 . / 、 / )，再接空格（或到行尾）。
    let digits_end = rest
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit())
        .last()
        .map(|(i, c)| i + c.len_utf8());
    if let Some(end) = digits_end {
        let after = &rest[end..];
        for sep in [".", "、", ")"] {
            if let Some(r) = after.strip_prefix(sep) {
                if sep == "、" || r.is_empty() || r.starts_with(' ') || r.starts_with('\t') {
                    return (
                        indent,
                        r.strip_prefix(' ').unwrap_or(r),
                        Some(TextListKind::Ordered),
                    );
                }
            }
        }
    }
    (indent, rest, None)
}

/// 当前文字是否所有非空行都已经是 `kind` 列表（按钮高亮 / 再次点击取消）。
pub fn list_kind_active(text: &str, kind: TextListKind) -> bool {
    let mut any = false;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            continue;
        }
        any = true;
        if parse_list_line(line).2 != Some(kind) {
            return false;
        }
    }
    any
}

/// 切换列表：未全部是目标列表时先去掉旧标记再加目标标记（有序自动 1..n）；
/// 已全部是目标列表时去掉标记。空行与缩进保留。
pub fn toggle_list(text: &str, kind: TextListKind) -> String {
    let active = list_kind_active(text, kind);
    let mut out: Vec<String> = Vec::new();
    let mut n = 0usize;
    for raw in text.split('\n') {
        let cr = raw.ends_with('\r');
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() {
            out.push(raw.to_string());
            continue;
        }
        let (indent, content, _) = parse_list_line(line);
        let body = if active {
            format!("{indent}{content}")
        } else {
            n += 1;
            let marker = match kind {
                TextListKind::Ordered => format!("{n}."),
                TextListKind::Unordered => LIST_BULLET.to_string(),
            };
            if content.is_empty() {
                format!("{indent}{marker}")
            } else {
                format!("{indent}{marker} {content}")
            }
        };
        out.push(if cr { format!("{body}\r") } else { body });
    }
    out.join("\n")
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
            text_vertical: false,
            text_frame: false,
            text_font: TextFont::Sans,
            len_meters: false,
            dim_offset_mm: default_dim_offset_mm(),
        }
    }
}

/// 尺寸线中点：ab 中点沿法线偏移 `gap`。
pub fn dimension_line_mid(a: Pt, b: Pt, gap: f32) -> Pt {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
    let nrm = (-dy / len, dx / len);
    Pt::new((a.x + b.x) * 0.5 + nrm.0 * gap, (a.y + b.y) * 0.5 + nrm.1 * gap)
}

impl Style {
    /// 面板“叠加”行显示/生效的混合模式：整体叠加或填充叠加任一为 Multiple 就按多重处理，
    /// 兼容 PDF 导入的高亮/填充只设了 `fill_blend` 的情况。
    pub fn effective_blend(&self) -> BlendMode {
        if self.blend == BlendMode::Multiply || self.fill_blend == BlendMode::Multiply {
            BlendMode::Multiply
        } else {
            BlendMode::Normal
        }
    }

    /// 切换整体叠加模式时同步填充混合，避免整体“常规”而填充仍“多重”的冲突。
    pub fn set_blend(&mut self, mode: BlendMode) {
        self.blend = mode;
        self.fill_blend = mode;
    }

    /// 序列化成 key=value 文本（用于「存为默认」）。
    pub fn to_conf(&self) -> String {
        let fill = match self.fill {
            Some(f) => format!("{},{},{}", f[0], f[1], f[2]),
            None => "none".to_string(),
        };
        format!(
            "stroke={},{},{}\nfill={fill}\nfill_alpha={}\nwidth={}\nline_style={}\nopacity={}\nblend={}\nfont_size={}\ncloud_scale={}\nscreen_fixed={}\nfill_even_odd={}\nfill_blend={}\nlabel_anchor={}\nlabel_pin={}\ntext_bold={}\ntext_font={}\ntext_italic={}\ntext_align={}\ndecimals={}\ntext_frame={}\nlen_meters={}\ndim_offset_mm={}\n",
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
            self.dim_offset_mm,
        )
    }

    /// 从 key=value 文本解析；未知行忽略，缺省用默认值。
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
                "dim_offset_mm" => st.dim_offset_mm = v.parse().unwrap_or(st.dim_offset_mm),
                "text_italic" => st.text_italic = v != "0",
                "text_align" => st.text_align = TextAlign::from_index(v.parse().unwrap_or(0)),
                "decimals" => st.decimals = v.parse().unwrap_or(st.decimals),
                _ => {}
            }
        }
        st
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeasureUnit {
    Mm,
    Cm,
    Meter,
}

impl MeasureUnit {
    /// 1 米对应的该单位数值。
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

/// 图纸比例尺标定结果；`mm_per_pt` 为 1 PDF 点对应的实际毫米数，
/// 未标定时默认 1pt = 1/72 英寸 ≈ 0.3528mm。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScaleCal {
    pub mm_per_pt: f32,
    /// 标定来源（两点标定/手动/默认）。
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

/// 1 毫米换算为显示单位（mm=1、cm=0.1、m=0.001）。
pub fn mm_to_units(mm: f32, unit: MeasureUnit) -> f32 {
    mm * 0.001 * unit.per_meter()
}

/// 显示单位数值 → 毫米。
pub fn units_to_mm(v: f32, unit: MeasureUnit) -> f32 {
    v * 1000.0 / unit.per_meter()
}

/// PDF 点 → 显示单位长度。
pub fn pt_to_units(mm_per_pt: f32, unit: MeasureUnit, pts: f32) -> f32 {
    mm_to_units(pts * mm_per_pt, unit)
}

/// 面积换算（pt² → 单位²）。
pub fn pt2_to_units(mm_per_pt: f32, unit: MeasureUnit, pt2: f32) -> f32 {
    let lin = mm_to_units((pt2.sqrt()) * mm_per_pt, unit);
    lin * lin
}

/// 面积文字：`12.34 sqm`（只显示数值，不带“面积”前缀）。
pub fn area_text(pt2: f32, mm_per_pt: f32, decimals: u8) -> String {
    let mm2 = pt2 * mm_per_pt * mm_per_pt;
    let sqm = mm2 / 1_000_000.0;
    // 小面积自动多给小数位，避免显示成 0.00
    let d = if sqm < 0.1 {
        4
    } else {
        decimals.max(2)
    } as usize;
    format!("{sqm:.d$} sqm")
}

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

/// 形状测量长度（PDF 点）：弧线边按 `sample_arc` 采样累加；无法测量返回 None。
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
        Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge, .. } => {
            let seg = Shape::sample_arc(*a, *b, *bulge);
            Some(seg.windows(2).map(|w| w[0].dist(&w[1])).sum())
        }
        Shape::Polyline { points, bulges, .. } => Some(polyline_len(points, bulges, false)),
        Shape::Polygon { points, bulges } => Some(polyline_len(points, bulges, true)),
        Shape::MeasureLen { points } => Some(polyline_len(points, &[], false)),
        Shape::MeasureArea { points, bulges } => Some(polyline_len(points, bulges, true)),
        Shape::Dimension { a, b, .. } => Some(a.dist(b)),
        _ => None,
    }
}

/// 形状测量面积（PDF pt²）：多边形/测面积。
pub fn shape_area_pt2(shape: &Shape) -> Option<f32> {
    let poly_area = |points: &[Pt], bulges: &[f32]| -> f32 {
        let n = points.len();
        if n < 3 {
            return 0.0;
        }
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

/// 导出测量结果 CSV（UTF-8 带 BOM，方便 Excel）；列为 页,类型,数值,单位,说明。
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
        // 角度/半径/坐标单独处理，不混进长度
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
        // 用点号小数，Excel 中文环境也能识别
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_list_adds_and_removes_markers() {
        let t = "第一行\n\n第二行";
        let ord = toggle_list(t, TextListKind::Ordered);
        assert_eq!(ord, "1. 第一行\n\n2. 第二行");
        assert!(list_kind_active(&ord, TextListKind::Ordered));
        // 再次点击取消，回到原文
        assert_eq!(toggle_list(&ord, TextListKind::Ordered), t);

        // 有序切无序：去掉旧编号重新加 •，编号重新从 1 开始
        let un = toggle_list(&ord, TextListKind::Unordered);
        assert_eq!(un, "• 第一行\n\n• 第二行");
        assert!(list_kind_active(&un, TextListKind::Unordered));
        assert!(!list_kind_active(&un, TextListKind::Ordered));

        // 手写的 "- " / "1、" 也识别并统一成目标格式
        let hand = "  - 甲\n2、乙";
        assert_eq!(toggle_list(hand, TextListKind::Ordered), "  1. 甲\n2. 乙");
        assert_eq!(toggle_list(hand, TextListKind::Unordered), "  • 甲\n• 乙");
    }

    #[test]
    fn list_toggle_preserves_crlf() {
        let t = "A\r\nB";
        assert_eq!(toggle_list(t, TextListKind::Ordered), "1. A\r\n2. B");
    }
}
