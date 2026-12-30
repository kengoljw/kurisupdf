//! 把标注写回 PDF（另存为新文件，绝不覆盖源文件）。
//! 用标准注解字典（带 /C、/CA、/Border），不生成 AP 外观流；认不出的形状跳过并计数。

use std::path::Path;

use lopdf::{dictionary, Document, Object, Stream};

use crate::annotations::{Annotation, Shape, Style};
use crate::pdfcjk::CjkFont;

/// 写回结果：成功写入的注解数 + 跳过的形状数。
#[derive(Debug, Default, Clone, Copy)]
pub struct WriteReport {
    pub written: usize,
    pub skipped: usize,
}

fn rgb(style: &Style) -> Vec<Object> {
    vec![
        Object::from(style.stroke[0] as f32 / 255.0),
        Object::from(style.stroke[1] as f32 / 255.0),
        Object::from(style.stroke[2] as f32 / 255.0),
    ]
}

/// 闭合几何标注的内填色 /IC：重新打开时据此恢复填充色与多重叠加。
fn set_fill_ic(d: &mut lopdf::Dictionary, style: &Style) {
    if let Some(f) = style.fill {
        d.set(
            "IC",
            Object::Array(vec![
                Object::from(f[0] as f32 / 255.0),
                Object::from(f[1] as f32 / 255.0),
                Object::from(f[2] as f32 / 255.0),
            ]),
        );
    }
}

/// PDF 文本串：非 ASCII 必须用 UTF-16BE 带 BOM，否则其他阅读器会按 PDFDocEncoding 显示成乱码。
pub(crate) fn pdf_text_obj(text: &str) -> Object {
    if text.is_ascii() {
        Object::string_literal(text)
    } else {
        let mut bytes = vec![0xFE, 0xFF];
        for u in text.encode_utf16() {
            bytes.extend_from_slice(&u.to_be_bytes());
        }
        Object::String(bytes, lopdf::StringFormat::Hexadecimal)
    }
}

fn rect_of(shape: &Shape) -> Vec<Object> {
    // 点坐标只有位置没有尺寸：给一个放得下文字的矩形
    if let Shape::Coord { p } = shape {
        return vec![
            Object::from(p.x - 2.0),
            Object::from(p.y - 8.0),
            Object::from(p.x + 70.0),
            Object::from(p.y + 8.0),
        ];
    }
    let (a, b) = shape.bounds();
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    vec![
        Object::from(x0),
        Object::from(y0),
        Object::from(x1.max(x0 + 0.1)),
        Object::from(y1.max(y0 + 0.1)),
    ]
}

fn verts(points: &[crate::annotations::Pt]) -> Vec<Object> {
    let mut v = Vec::with_capacity(points.len() * 2);
    for p in points {
        v.push(Object::from(p.x));
        v.push(Object::from(p.y));
    }
    v
}

/// 只保留 FreeText 需要的 Helvetica 字体资源。
#[allow(dead_code)]
fn ensure_font(doc: &mut Document) -> Object {
    use lopdf::Object::*;
    let font = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    };
    let id = doc.add_object(font);
    Reference(id)
}

/// Helvetica 字宽（千分之一 em，对应 ASCII 32..126），仅用于估算行宽；非 ASCII 按 1em 估。
const HELV_W: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, //
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, //
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, //
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, //
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, //
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// 一行文字的估算宽度（PDF 点）。
#[allow(dead_code)]
fn line_width(text: &str, size: f32) -> f32 {
    let mut em = 0.0f32;
    for ch in text.chars() {
        let c = ch as u32;
        em += if (32..=126).contains(&c) {
            HELV_W[(c - 32) as usize] as f32 / 1000.0
        } else if ch == '\t' {
            2.0
        } else {
            1.0
        };
    }
    em * size
}

/// 给文字/标签生成外观流（`/AP /N`）：逐行画字 + 可选下划线。
/// 使用嵌入的中文字体，其他阅读器无需依赖 Helvetica 的 CJK 回退。
#[allow(clippy::too_many_arguments)]
fn text_appearance(
    doc: &mut Document,
    text: &str,
    size: f32,
    spacing: f32,
    underline: bool,
    rgb: [u8; 3],
    rect: &[Object],
    cjk: &CjkFont,
) -> Option<Object> {
    let mut v = [0.0f32; 4];
    for (i, o) in rect.iter().take(4).enumerate() {
        v[i] = match o {
            Object::Real(f) => *f as f32,
            Object::Integer(n) => *n as f32,
            _ => return None,
        };
    }
    let (w, h) = ((v[2] - v[0]).abs().max(1.0), (v[3] - v[1]).abs().max(1.0));
    let size = size.clamp(4.0, 96.0);
    let lead = (size * spacing.clamp(0.8, 3.0)).max(1.0);
    let pad = 2.0f32;
    let (r, g, b) = (
        rgb[0] as f32 / 255.0,
        rgb[1] as f32 / 255.0,
        rgb[2] as f32 / 255.0,
    );

    let mut ops = String::new();
    ops.push_str("q\n");
    ops.push_str("BT\n");
    ops.push_str(&format!("/{} {size:.2} Tf\n", cjk.res_name));
    ops.push_str(&format!("{r:.3} {g:.3} {b:.3} rg\n"));
    let mut baseline = h - pad - size * 0.8;
    let mut first = true;
    for line in text.split('\n') {
        if first {
            ops.push_str(&format!("{pad:.2} {baseline:.2} Td\n"));
            first = false;
        } else {
            ops.push_str(&format!("0 -{lead:.2} Td\n"));
            baseline -= lead;
        }
        ops.push_str(&cjk.encode(line));
        ops.push_str(" Tj\n");
    }
    ops.push_str("ET\n");
    if underline {
        ops.push_str(&format!("{r:.3} {g:.3} {b:.3} rg\n"));
        let mut baseline = h - pad - size * 0.8;
        for line in text.split('\n') {
            if !line.is_empty() {
                let lw = cjk.text_width(line, size).min(w - pad * 2.0).max(1.0);
                let y = baseline - size * 0.12;
                ops.push_str(&format!("{pad:.2} {y:.2} {lw:.2} 1 re f\n"));
            }
            baseline -= lead;
        }
    }
    ops.push_str("Q\n");

    let id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), Object::from(w), Object::from(h)],
            "Resources" => dictionary! { "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() } },
        },
        ops.into_bytes(),
    ));
    Some(Object::Reference(id))
}

fn rect_vals(rect: &[Object]) -> (f32, f32, f32, f32) {
    let v: Vec<f32> = rect
        .iter()
        .take(4)
        .map(|o| match o {
            Object::Real(f) => *f as f32,
            Object::Integer(n) => *n as f32,
            _ => 0.0,
        })
        .collect();
    if v.len() == 4 {
        (v[0], v[1], v[2], v[3])
    } else {
        (0.0, 0.0, 1.0, 1.0)
    }
}

/// 给几何类标注生成显式 `/AP /N`（只描边，不填充，除非 style.fill 设置了填充色）。
/// 这样其他阅读器不会因缺 AP 把 /C 当成填充色而画成实心红块。
/// 带文本框（填充/边框）的普通文字外观流。
fn text_box_appearance(
    doc: &mut Document,
    text: &str,
    style: &crate::annotations::Style,
    rect: [f32; 4],
    cjk: &CjkFont,
) -> Object {
    let (w, h) = ((rect[2] - rect[0]).abs().max(1.0), (rect[3] - rect[1]).abs().max(1.0));
    let size = style.font_size.clamp(4.0, 96.0);
    let lead = (size * style.line_spacing.clamp(0.8, 3.0)).max(1.0);
    let pad = 2.0f32;
    let color = style.stroke;
    let (cr, cg, cb) = (
        color[0] as f32 / 255.0,
        color[1] as f32 / 255.0,
        color[2] as f32 / 255.0,
    );
    let mut ops = String::new();
    let fa = style.fill_alpha as f32 / 255.0;
    let has_fill = style.fill.is_some();
    if let Some(fc) = style.fill {
        ops.push_str(&format!(
            "q\n/GS0 gs {:.3} {:.3} {:.3} rg 0 0 {:.2} {:.2} re f\nQ\n",
            fc[0] as f32 / 255.0,
            fc[1] as f32 / 255.0,
            fc[2] as f32 / 255.0,
            w,
            h,
        ));
    }
    if style.text_frame {
        ops.push_str(&format!(
            "q\n{:.3} {:.3} {:.3} RG {:.2} w 0 0 {:.2} {:.2} re S\nQ\n",
            cr, cg, cb, style.width.max(0.1), w, h
        ));
    }
    ops.push_str("q\nBT\n");
    ops.push_str(&format!("/{} {size:.2} Tf\n", cjk.res_name));
    ops.push_str(&format!("{cr:.3} {cg:.3} {cb:.3} rg\n"));
    let mut baseline = h - pad - size * 0.8;
    let mut first = true;
    for line in text.split('\n') {
        if first {
            ops.push_str(&format!("{pad:.2} {baseline:.2} Td\n"));
            first = false;
        } else {
            ops.push_str(&format!("0 -{lead:.2} Td\n"));
            baseline -= lead;
        }
        ops.push_str(&cjk.encode(line));
        ops.push_str(" Tj\n");
    }
    ops.push_str("ET\n");
    if style.text_underline {
        let mut baseline = h - pad - size * 0.8;
        for line in text.split('\n') {
            if !line.is_empty() {
                let lw = cjk.text_width(line, size).min(w - pad * 2.0).max(1.0);
                let y = baseline - size * 0.12;
                ops.push_str(&format!("{:.3} {:.3} {:.3} rg {pad:.2} {y:.2} {lw:.2} 1 re f\n", cr, cg, cb));
            }
            baseline -= lead;
        }
    }
    ops.push_str("Q\n");
    let mut gs = dictionary! { "CA" => Object::from(1.0) };
    if has_fill {
        gs.set("ca", Object::from(fa));
    }
    if style.effective_blend() == crate::annotations::BlendMode::Multiply {
        gs.set("BM", "Multiply");
    }
    let ap_dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "BBox" => vec![0.into(), 0.into(), Object::from(w), Object::from(h)],
        "Resources" => dictionary! {
            "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() },
            "ExtGState" => dictionary! { "GS0" => gs },
        },
    };
    let id = doc.add_object(Stream::new(ap_dict, ops.into_bytes()));
    Object::Reference(id)
}

/// 标签（文字框 + 引线 + 锚点）的整体外观流。
fn label_appearance(
    doc: &mut Document,
    text: &str,
    style: &crate::annotations::Style,
    box_rect: [f32; 4],
    leader: &[[f32; 2]],
    cjk: &CjkFont,
) -> (Object, [f32; 4]) {
    let size = style.font_size.clamp(4.0, 96.0);
    let lead = (size * style.line_spacing.clamp(0.8, 3.0)).max(1.0);
    let pad = 2.0f32;
    let color = style.stroke;
    let (cr, cg, cb) = (
        color[0] as f32 / 255.0,
        color[1] as f32 / 255.0,
        color[2] as f32 / 255.0,
    );
    let lw = if style.text_frame {
        style.width.max(0.1)
    } else {
        1.0
    };
    let mut minx = box_rect[0];
    let mut miny = box_rect[1];
    let mut maxx = box_rect[2];
    let mut maxy = box_rect[3];
    for p in leader {
        minx = minx.min(p[0]);
        miny = miny.min(p[1]);
        maxx = maxx.max(p[0]);
        maxy = maxy.max(p[1]);
    }
    let margin = (style.width * 1.8).max(3.0) + 2.0;
    minx -= margin;
    miny -= margin;
    maxx += margin;
    maxy += margin;
    let (w, h) = ((maxx - minx).max(1.0), (maxy - miny).max(1.0));
    let tx = |x: f32| x - minx;
    let ty = |y: f32| y - miny;

    let mut ops = String::new();
    // 文字框底色（默认半透明白）
    let (fr, fg, fb, fa) = match style.fill {
        Some(c) => (
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            style.fill_alpha as f32 / 255.0,
        ),
        None => (1.0, 1.0, 1.0, 0.92),
    };
    ops.push_str(&format!(
        "q\n/GS0 gs {:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} {:.2} re f\nQ\n",
        fr, fg, fb,
        tx(box_rect[0]),
        ty(box_rect[1]),
        box_rect[2] - box_rect[0],
        box_rect[3] - box_rect[1],
    ));
    // 边框 + 引线
    ops.push_str("q\n");
    ops.push_str(&format!(
        "{:.3} {:.3} {:.3} RG {:.2} w 1 J 1 j\n",
        cr, cg, cb, lw
    ));
    ops.push_str(&format!(
        "{:.2} {:.2} {:.2} {:.2} re S\n",
        tx(box_rect[0]),
        ty(box_rect[1]),
        box_rect[2] - box_rect[0],
        box_rect[3] - box_rect[1],
    ));
    if leader.len() >= 2 {
        ops.push_str(&format!("{:.2} {:.2} m\n", tx(leader[0][0]), ty(leader[0][1])));
        for p in &leader[1..] {
            ops.push_str(&format!("{:.2} {:.2} l\n", tx(p[0]), ty(p[1])));
        }
        ops.push_str("S\n");
    }
    // 锚点样式
    let last = leader.last().copied().unwrap_or([box_rect[0], box_rect[1]]);
    let ax = tx(last[0]);
    let ay = ty(last[1]);
    match style.label_anchor {
        crate::annotations::AnchorStyle::Dot => {
            let r = margin * 0.6;
            let k = r * 0.5523;
            ops.push_str(&format!(
                "{:.3} {:.3} {:.3} rg {:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f\n",
                cr, cg, cb,
                ax + r, ay,
                ax + r, ay + k, ax + k, ay + r, ax, ay + r,
                ax - k, ay + r, ax - r, ay + k, ax - r, ay,
                ax - r, ay - k, ax - k, ay - r, ax, ay - r,
                ax + k, ay - r, ax + r, ay - k, ax + r, ay,
            ));
        }
        crate::annotations::AnchorStyle::Square => {
            let r = margin * 0.6;
            ops.push_str(&format!("{:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} {:.2} re f\n", cr, cg, cb, ax - r, ay - r, r * 2.0, r * 2.0));
        }
        _ => {}
    }
    ops.push_str("Q\n");
    // 文字
    ops.push_str("q\nBT\n");
    ops.push_str(&format!("/{} {size:.2} Tf\n", cjk.res_name));
    ops.push_str(&format!("{cr:.3} {cg:.3} {cb:.3} rg\n"));
    let bx = tx(box_rect[0]) + pad;
    let by = ty(box_rect[3]) - pad - size * 0.8;
    let mut first = true;
    let mut baseline = by;
    for line in text.split('\n') {
        if first {
            ops.push_str(&format!("{bx:.2} {baseline:.2} Td\n"));
            first = false;
        } else {
            ops.push_str(&format!("0 -{lead:.2} Td\n"));
            baseline -= lead;
        }
        ops.push_str(&cjk.encode(line));
        ops.push_str(" Tj\n");
    }
    ops.push_str("ET\n");
    if style.text_underline {
        ops.push_str(&format!("{cr:.3} {cg:.3} {cb:.3} rg\n"));
        let mut baseline = by;
        for line in text.split('\n') {
            if !line.is_empty() {
                let lw2 = cjk.text_width(line, size).min(box_rect[2] - box_rect[0] - pad * 2.0).max(1.0);
                let y = baseline - size * 0.12;
                ops.push_str(&format!("{bx:.2} {y:.2} {lw2:.2} 1 re f\n"));
            }
            baseline -= lead;
        }
    }
    ops.push_str("Q\n");
    let ap_dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "BBox" => vec![0.into(), 0.into(), Object::from(w), Object::from(h)],
        "Resources" => dictionary! {
            "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() },
            "ExtGState" => dictionary! {
                "GS0" => dictionary! { "ca" => Object::from(fa), "CA" => Object::from(1.0) },
            },
        },
    };
    let stream = Stream::new(ap_dict, ops.into_bytes());
    let id = doc.add_object(stream);
    (Object::Reference(id), [minx, miny, maxx, maxy])
}

fn pdf_line_end_name(kind: crate::annotations::AnchorStyle) -> &'static [u8] {
    use crate::annotations::AnchorStyle;
    match kind {
        AnchorStyle::None => b"None",
        AnchorStyle::Dot => b"Circle",
        AnchorStyle::Arrow => b"OpenArrow",
        AnchorStyle::Square => b"Square",
    }
}

fn geometry_appearance(
    doc: &mut Document,
    shape: &Shape,
    style: &Style,
    rect: &[Object],
    symbols: &crate::symbols::SymbolLibrary,
    cjk: &CjkFont,
) -> Option<Object> {
    let (x0, y0, x1, y1) = rect_vals(rect);
    let (w, h) = ((x1 - x0).abs().max(1.0), (y1 - y0).abs().max(1.0));
    let lx = |x: f32| x - x0;
    let ly = |y: f32| y - y0;
    let (r, g, b) = (
        style.stroke[0] as f32 / 255.0,
        style.stroke[1] as f32 / 255.0,
        style.stroke[2] as f32 / 255.0,
    );
    let multiply = style.effective_blend() == crate::annotations::BlendMode::Multiply;
    let fill = style.fill;
    let fill_alpha = style.fill_alpha as f32 / 255.0;
    let need_gs = multiply || fill.is_some();
    let mut ops = String::new();
    ops.push_str("q\n");
    if need_gs {
        ops.push_str("/GS0 gs\n");
    }
    ops.push_str(&format!("{:.3} {:.3} {:.3} RG\n", r, g, b));
    ops.push_str(&format!("{:.2} w\n", style.width.max(0.1)));
    ops.push_str("1 j 1 J\n");
    let mut path = String::new();
    let mut fill_path: Option<String> = None;
    let mut closed_path = false;
    let mut marker_ops = String::new();
    let marker_radius = (style.width as f32 * 1.6).max(2.5);
    let add_endpoint = |path: &mut String,
                        marker_ops: &mut String,
                        from: crate::annotations::Pt,
                        to: crate::annotations::Pt,
                        kind: crate::annotations::AnchorStyle| {
        use crate::annotations::AnchorStyle;
        match kind {
            AnchorStyle::None => {}
            AnchorStyle::Arrow => {
                let dx = to.x - from.x;
                let dy = to.y - from.y;
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1e-4 {
                    return;
                }
                let unit = (dx / len, dy / len);
                let perp = (-unit.1, unit.0);
                let head = (len * 0.18).clamp(6.0, 18.0);
                for sign in [1.0f32, -1.0] {
                    let wing = (
                        to.x - unit.0 * head + perp.0 * head * 0.5 * sign,
                        to.y - unit.1 * head + perp.1 * head * 0.5 * sign,
                    );
                    path.push_str(&format!(
                        "{:.2} {:.2} m {:.2} {:.2} l
",
                        lx(to.x),
                        ly(to.y),
                        lx(wing.0),
                        ly(wing.1)
                    ));
                }
            }
            AnchorStyle::Dot => {
                let k = marker_radius * 0.552_284_8;
                let p = |x: f32, y: f32| format!("{:.2} {:.2}", lx(x), ly(y));
                marker_ops.push_str(&format!("{r:.3} {g:.3} {b:.3} rg
"));
                marker_ops.push_str(&format!(
                    "{} m
{} {} {} c
{} {} {} c
{} {} {} c
{} {} {} c
f
",
                    p(to.x + marker_radius, to.y),
                    p(to.x + marker_radius, to.y + k),
                    p(to.x + k, to.y + marker_radius),
                    p(to.x, to.y + marker_radius),
                    p(to.x - k, to.y + marker_radius),
                    p(to.x - marker_radius, to.y + k),
                    p(to.x - marker_radius, to.y),
                    p(to.x - marker_radius, to.y - k),
                    p(to.x - k, to.y - marker_radius),
                    p(to.x, to.y - marker_radius),
                    p(to.x + k, to.y - marker_radius),
                    p(to.x + marker_radius, to.y - k),
                    p(to.x + marker_radius, to.y),
                ));
            }
            AnchorStyle::Square => {
                marker_ops.push_str(&format!("{r:.3} {g:.3} {b:.3} rg
"));
                marker_ops.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} re f
",
                    lx(to.x - marker_radius),
                    ly(to.y - marker_radius),
                    marker_radius * 2.0,
                    marker_radius * 2.0
                ));
            }
        }
    };

    match shape {
        Shape::Rect { a, b } => {
            closed_path = true;
            let (ax, bx) = (a.x.min(b.x), a.x.max(b.x));
            let (ay, by) = (a.y.min(b.y), a.y.max(b.y));
            path.push_str(&format!(
                "{:.2} {:.2} {:.2} {:.2} re\n",
                lx(ax),
                ly(ay),
                (bx - ax).max(0.1),
                (by - ay).max(0.1)
            ));
        }
        Shape::Ellipse { a, b } => {
            closed_path = true;
            let cx = (a.x + b.x) * 0.5;
            let cy = (a.y + b.y) * 0.5;
            let rx = ((a.x - b.x).abs() * 0.5).max(0.1);
            let ry = ((a.y - b.y).abs() * 0.5).max(0.1);
            let k = 0.552_284_8;
            let p = |x: f32, y: f32| format!("{:.2} {:.2}", lx(x), ly(y));
            path.push_str(&format!("{} m\n", p(cx + rx, cy)));
            path.push_str(&format!(
                "{} {} {} c\n",
                p(cx + rx, cy + ry * k),
                p(cx + rx * k, cy + ry),
                p(cx, cy + ry)
            ));
            path.push_str(&format!(
                "{} {} {} c\n",
                p(cx - rx * k, cy + ry),
                p(cx - rx, cy + ry * k),
                p(cx - rx, cy)
            ));
            path.push_str(&format!(
                "{} {} {} c\n",
                p(cx - rx, cy - ry * k),
                p(cx - rx * k, cy - ry),
                p(cx, cy - ry)
            ));
            path.push_str(&format!(
                "{} {} {} c\n",
                p(cx + rx * k, cy - ry),
                p(cx + rx, cy - ry * k),
                p(cx + rx, cy)
            ));
            path.push_str("h\n");
        }
        Shape::Line { a, b, .. } => {
            path.push_str(&format!("{:.2} {:.2} m\n{:.2} {:.2} l\n", lx(a.x), ly(a.y), lx(b.x), ly(b.y)));
        }
        Shape::Arrow { a, b, start_anchor, end_anchor, .. } => {
            path.push_str(&format!("{:.2} {:.2} m\n{:.2} {:.2} l\n", lx(a.x), ly(a.y), lx(b.x), ly(b.y)));
            add_endpoint(&mut path, &mut marker_ops, *b, *a, *start_anchor);
            add_endpoint(&mut path, &mut marker_ops, *a, *b, *end_anchor);
        }
        Shape::Polyline { points, start_anchor, end_anchor, .. } => {
            for (i, p) in points.iter().enumerate() {
                path.push_str(&format!(
                    "{:.2} {:.2} {}\n",
                    lx(p.x),
                    ly(p.y),
                    if i == 0 { "m" } else { "l" }
                ));
            }
            if points.len() >= 2 {
                let n = points.len();
                add_endpoint(&mut path, &mut marker_ops, points[1], points[0], *start_anchor);
                add_endpoint(&mut path, &mut marker_ops, points[n - 2], points[n - 1], *end_anchor);
            }
        }
        Shape::Polygon { points, .. } => {
            closed_path = true;
            for (i, p) in points.iter().enumerate() {
                path.push_str(&format!(
                    "{:.2} {:.2} {}\n",
                    lx(p.x),
                    ly(p.y),
                    if i == 0 { "m" } else { "l" }
                ));
            }
            path.push_str("h\n");
        }
        Shape::Freehand { points } | Shape::MeasureLen { points } | Shape::MeasureArea { points, .. } => {
            for (i, p) in points.iter().enumerate() {
                path.push_str(&format!(
                    "{:.2} {:.2} {}\n",
                    lx(p.x),
                    ly(p.y),
                    if i == 0 { "m" } else { "l" }
                ));
            }
            if matches!(shape, Shape::MeasureArea { .. }) {
                closed_path = true;
                path.push_str("h\n");
            }
        }
        Shape::Dimension { a, b, .. } | Shape::Radius { center: a, on: b } => {
            path.push_str(&format!("{:.2} {:.2} m\n{:.2} {:.2} l\n", lx(a.x), ly(a.y), lx(b.x), ly(b.y)));
        }
        Shape::Angle { a, b, c: cpt } => {
            path.push_str(&format!(
                "{:.2} {:.2} m\n{:.2} {:.2} l\n{:.2} {:.2} m\n{:.2} {:.2} l\n",
                lx(a.x), ly(a.y), lx(b.x), ly(b.y), lx(b.x), ly(b.y), lx(cpt.x), ly(cpt.y)
            ));
        }
        Shape::TextMark { rects, .. } => {
            let mut fops = String::new();
            for (a, b) in rects {
                let (ax, bx) = (a.x.min(b.x), a.x.max(b.x));
                let (ay, by) = (a.y.min(b.y), a.y.max(b.y));
                fops.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} re\n",
                    lx(ax),
                    ly(ay),
                    (bx - ax).max(0.1),
                    (by - ay).max(0.1)
                ));
            }
            fill_path = Some(fops);
        }
        Shape::Symbol { id, a, b } => {
            if let Some(def) = symbols.get(id) {
                for (pts, closed, filled) in def.place(*a, *b, 0.0) {
                    for (i, p) in pts.iter().enumerate() {
                        path.push_str(&format!(
                            "{:.2} {:.2} {}\n",
                            lx(p.x),
                            ly(p.y),
                            if i == 0 { "m" } else { "l" }
                        ));
                    }
                    if closed {
                        path.push_str("h\n");
                    }
                    if filled {
                        fill_path.get_or_insert_with(String::new);
                    }
                }
            } else {
                return None;
            }
        }
        _ => return None,
    }

    if fill_path.is_some() {
        if matches!(shape, Shape::TextMark { .. }) {
            // 高亮/删除线：半透明色块
            ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", r, g, b));
            if matches!(shape, Shape::TextMark { kind, .. } if crate::annotations::TextMarkKind::Strikeout == *kind) {
                // 删除线按每条矩形的中线画
                if let Shape::TextMark { rects, .. } = shape {
                    for (a, b) in rects {
                        let ay = (a.y + b.y) * 0.5;
                        ops.push_str(&format!(
                            "{:.2} {:.2} m {:.2} {:.2} l S\n",
                            lx(a.x.min(b.x)),
                            ly(ay),
                            lx(a.x.max(b.x)),
                            ly(ay)
                        ));
                    }
                }
            } else {
                let rect_list: &[(crate::annotations::Pt, crate::annotations::Pt)] = match shape {
                    Shape::TextMark { rects, .. } => rects.as_slice(),
                    _ => &[],
                };
                for (a, b) in rect_list {
                    let (ax, bx) = (a.x.min(b.x), a.x.max(b.x));
                    let (ay, by) = (a.y.min(b.y), a.y.max(b.y));
                    ops.push_str(&format!(
                        "{:.2} {:.2} {:.2} {:.2} re f\n",
                        lx(ax), ly(ay), (bx - ax).max(0.1), (by - ay).max(0.1)
                    ));
                }
            }
        } else if let Some(f) = fill {
            let (fr, fg, fb) = (f[0] as f32 / 255.0, f[1] as f32 / 255.0, f[2] as f32 / 255.0);
            ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", fr, fg, fb));
            ops.push_str(&path);
            ops.push_str(if style.fill_even_odd { "B*\n" } else { "B\n" });
            path.clear();
        }
    }
    if !closed_path && fill_path.is_none() {
        // 开放路径不填充。
    } else if let Some(f) = fill {
        if !path.is_empty() {
            let (fr, fg, fb) = (f[0] as f32 / 255.0, f[1] as f32 / 255.0, f[2] as f32 / 255.0);
            ops.push_str(&format!("{:.3} {:.3} {:.3} rg\n", fr, fg, fb));
            ops.push_str(&path);
            ops.push_str(if style.fill_even_odd { "B*\n" } else { "B\n" });
            path.clear();
        }
    }
    if !path.is_empty() {
        ops.push_str(&path);
        ops.push_str("S\n");
    }
    ops.push_str("Q\n");
    // 端点实心圆/方块是描边标记，不能跟着填充 alpha/混合模式变淡（单独一个图形状态）。
    if !marker_ops.is_empty() {
        ops.push_str("q\n");
        ops.push_str(&marker_ops);
        ops.push_str("Q\n");
    }
    let _ = (w, h, cjk);
    let resources = if need_gs {
        let mut gs = dictionary! {};
        if multiply {
            gs.set("BM", "Multiply");
        }
        if fill.is_some() {
            gs.set("ca", Object::from(fill_alpha));
        }
        dictionary! {
            "ExtGState" => dictionary! { "GS0" => gs },
        }
    } else {
        dictionary! {}
    };
    let id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), Object::from(w), Object::from(h)],
            "Resources" => resources,
        },
        ops.into_bytes(),
    ));
    Some(Object::Reference(id))
}

/// 页面显示旋转信息：把界面的“显示坐标”反变换回 PDF 页面的默认坐标系。
#[derive(Clone, Copy, Debug)]
struct PageRot {
    rot: u16,
    raw_w: f32,
    raw_h: f32,
}

impl PageRot {
    fn identity() -> Self {
        Self { rot: 0, raw_w: 0.0, raw_h: 0.0 }
    }

    /// 显示坐标（点，左下原点）→ 未旋转页面坐标。与 `annotations::pdfannot` 的读入映射互逆。
    fn to_raw(&self, x: f32, y: f32) -> (f32, f32) {
        match self.rot % 360 {
            90 => (self.raw_w - y, x),
            180 => (self.raw_w - x, self.raw_h - y),
            270 => (y, self.raw_h - x),
            _ => (x, y),
        }
    }
}

fn obj_num_f32(o: &Object) -> Option<f32> {
    match o {
        Object::Real(f) => Some(*f as f32),
        Object::Integer(n) => Some(*n as f32),
        _ => None,
    }
}

/// 取某页的 /Rotate 与未旋转页面尺寸（MediaBox/CropBox，单位点）。
fn page_rot_info(doc: &Document, page_id: lopdf::ObjectId) -> PageRot {
    let mut rot = 0u16;
    let mut raw_w = 0.0f32;
    let mut raw_h = 0.0f32;
    let mut cur = Some(page_id);
    for _ in 0..8 {
        let Some(id) = cur else { break };
        let Ok(d) = doc.get_dictionary(id) else { break };
        if rot == 0 {
            if let Some(r) = d.get(b"Rotate").ok().and_then(obj_num_f32) {
                rot = (((r as i32) % 360 + 360) % 360) as u16;
            }
        }
        if raw_w <= 0.0 || raw_h <= 0.0 {
            if let Some(arr) = d
                .get(b"CropBox")
                .or_else(|_| d.get(b"MediaBox"))
                .ok()
                .and_then(|o| o.as_array().ok())
            {
                if arr.len() >= 4 {
                    if let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
                        obj_num_f32(&arr[0]),
                        obj_num_f32(&arr[1]),
                        obj_num_f32(&arr[2]),
                        obj_num_f32(&arr[3]),
                    ) {
                        raw_w = (x1 - x0).abs();
                        raw_h = (y1 - y0).abs();
                    }
                }
            }
        }
        if raw_w > 0.0 && raw_h > 0.0 {
            break;
        }
        cur = d
            .get(b"Parent")
            .ok()
            .and_then(|o| o.as_reference().ok());
    }
    PageRot { rot, raw_w, raw_h }
}

/// 把 AP 外观流反向旋转，抵消页面的 /Rotate：
/// 外观流内容原本按“显示方向”（水平文字）在 [0,W]×[0,H] 的本地坐标里画，
/// 外面包一层 cm 把它映射成未旋转页面里的反旋转坐标，并把 BBox 换成转后的尺寸。
/// 这样阅读器再按页面 /Rotate 旋转显示时，文字和框正好回到水平原位。
fn undo_page_rotation_on_ap(doc: &mut Document, ap: &Object, rot: u16) {
    if rot % 360 == 0 {
        return;
    }
    let Ok(id) = ap.as_reference() else { return };
    let Ok(obj) = doc.get_object_mut(id) else { return };
    let Ok(stream) = obj.as_stream_mut() else { return };
    let Some(bbox) = stream
        .dict
        .get(b"BBox")
        .ok()
        .and_then(|o| o.as_array().ok())
        .map(|a| {
            if a.len() >= 4 {
                Some((
                    obj_num_f32(&a[0])?,
                    obj_num_f32(&a[1])?,
                    obj_num_f32(&a[2])?,
                    obj_num_f32(&a[3])?,
                ))
            } else {
                None
            }
        })
        .flatten()
    else {
        return;
    };
    let (bx0, by0, bx1, by1) = bbox;
    let (w, h) = (bx1 - bx0, by1 - by0);
    if w.abs() < 0.01 || h.abs() < 0.01 {
        return;
    }
    // 单条 cm 直接给出本地 (x,y) → 未旋转页面的反旋转本地坐标；
    // 同时抵消原 BBox 非零左下角，最终 BBox 统一从 (0,0) 开始。
    let (mat, nw, nh) = match rot % 360 {
        90 => (format!("0 1 -1 0 {:.4} {:.4}", h + by0, -bx0), h, w),
        180 => (format!("-1 0 0 -1 {:.4} {:.4}", w + bx0, h + by0), w, h),
        270 => (format!("0 -1 1 0 {:.4} {:.4}", -by0, w + bx0), h, w),
        _ => return,
    };
    let mut content = Vec::with_capacity(stream.content.len() + 64);
    content.extend_from_slice(format!("q\n{mat} cm\n").as_bytes());
    content.extend_from_slice(&stream.content);
    content.extend_from_slice(b"\nQ\n");
    stream.dict.set("Length", Object::Integer(content.len() as i64));
    stream.content = content;
    let _ = stream.dict.remove(b"Filter");
    stream.dict.set(
        "BBox",
        vec![0.into(), 0.into(), Object::from(nw), Object::from(nh)],
    );
}

/// 把标注字典里所有几何坐标从显示坐标转成未旋转页面坐标，并处理它的 /AP。
fn map_annot_dict_to_raw(doc: &mut Document, d: &mut lopdf::Dictionary, pr: &PageRot) {
    if pr.rot % 360 == 0 {
        return;
    }
    // 点数组：Vertices / L / QuadPoints，以及 InkList 的每条子数组
    let map_flat = |arr: &[Object]| -> Vec<Object> {
        let mut out = Vec::with_capacity(arr.len());
        let mut i = 0;
        while i + 1 < arr.len() {
            if let (Some(x), Some(y)) = (obj_num_f32(&arr[i]), obj_num_f32(&arr[i + 1])) {
                let (rx, ry) = pr.to_raw(x, y);
                out.push(Object::from(rx));
                out.push(Object::from(ry));
            }
            i += 2;
        }
        out
    };
    if let Ok(arr) = d.get(b"Vertices").and_then(|o| o.as_array()) {
        let arr = arr.clone();
        d.set("Vertices", Object::Array(map_flat(&arr)));
    }
    if let Ok(arr) = d.get(b"L").and_then(|o| o.as_array()) {
        let arr = arr.clone();
        d.set("L", Object::Array(map_flat(&arr)));
    }
    if let Ok(arr) = d.get(b"InkList").and_then(|o| o.as_array()) {
        let lists: Vec<Object> = arr
            .iter()
            .map(|sub| match sub.as_array() {
                Ok(a) => Object::Array(map_flat(a)),
                Err(_) => sub.clone(),
            })
            .collect();
        d.set("InkList", Object::Array(lists));
    }
    // QuadPoints 每 8 个数一个四边形；旋转后需要按未旋转坐标重新按 左上/右上/右下/左下 排序
    if let Ok(arr) = d.get(b"QuadPoints").and_then(|o| o.as_array()) {
        let arr = arr.clone();
        let mut quads = Vec::new();
        let mut i = 0;
        while i + 7 < arr.len() {
            let mut xs = [0.0f32; 4];
            let mut ys = [0.0f32; 4];
            let mut ok = true;
            for k in 0..4 {
                if let (Some(x), Some(y)) =
                    (obj_num_f32(&arr[i + k * 2]), obj_num_f32(&arr[i + k * 2 + 1]))
                {
                    let (rx, ry) = pr.to_raw(x, y);
                    xs[k] = rx;
                    ys[k] = ry;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                let (x0, x1) = (xs.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(f32::MIN, f32::max));
                let (y0, y1) = (ys.iter().cloned().fold(f32::MAX, f32::min), ys.iter().cloned().fold(f32::MIN, f32::max));
                quads.extend([
                    Object::from(x0), Object::from(y1),
                    Object::from(x1), Object::from(y1),
                    Object::from(x1), Object::from(y0),
                    Object::from(x0), Object::from(y0),
                ]);
            }
            i += 8;
        }
        d.set("QuadPoints", Object::Array(quads));
    }
    // Rect：两个角都反变换后重新取 min/max
    if let Ok(arr) = d.get(b"Rect").and_then(|o| o.as_array()) {
        if arr.len() >= 4 {
            if let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
                obj_num_f32(&arr[0]),
                obj_num_f32(&arr[1]),
                obj_num_f32(&arr[2]),
                obj_num_f32(&arr[3]),
            ) {
                let (ax, ay) = pr.to_raw(x0, y0);
                let (bx, by) = pr.to_raw(x1, y1);
                d.set(
                    "Rect",
                    Object::Array(vec![
                        Object::from(ax.min(bx)),
                        Object::from(ay.min(by)),
                        Object::from(ax.max(bx)),
                        Object::from(ay.max(by)),
                    ]),
                );
            }
        }
    }
    // KurisuLabel：[pos.x,pos.y, anchor.x,anchor.y, elbow.x,elbow.y, has_elbow]
    if let Ok(arr) = d.get(b"KurisuLabel").and_then(|o| o.as_array()) {
        if arr.len() >= 7 {
            let mut vals = [0.0f32; 7];
            let mut ok = true;
            for (i, o) in arr.iter().take(7).enumerate() {
                if let Some(v) = obj_num_f32(o) {
                    vals[i] = v;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                let (px, py) = pr.to_raw(vals[0], vals[1]);
                let (ax, ay) = pr.to_raw(vals[2], vals[3]);
                let (ex, ey) = pr.to_raw(vals[4], vals[5]);
                d.set(
                    "KurisuLabel",
                    Object::Array(vec![
                        Object::from(px),
                        Object::from(py),
                        Object::from(ax),
                        Object::from(ay),
                        Object::from(ex),
                        Object::from(ey),
                        Object::from(vals[6]),
                    ]),
                );
            }
        }
    }
    // 外观流
    if let Ok(ap) = d.get(b"AP").and_then(|o| o.as_dict()) {
        if let Ok(n) = ap.get(b"N") {
            let n = n.clone();
            undo_page_rotation_on_ap(doc, &n, pr.rot);
        }
    }
}

/// 把标注写到 `dst`（源文件 `src` 只读）。
/// 加密源需 `password`；`encrypt_with` 非空则重新加密，源文件加密但未给输出密码时报错，绝不产出明文。
pub fn write_annotations(
    src: &Path,
    dst: &Path,
    items: &[Annotation],
    hidden_pdf: &std::collections::BTreeSet<(usize, usize)>,
    password: Option<&str>,
    encrypt_with: Option<&str>,
    symbols: &crate::symbols::SymbolLibrary,
    seq: &crate::annotations::SeqConfig,
) -> Result<WriteReport, String> {
    write_annotations_with_inherited(
        src, dst, items, hidden_pdf, password, encrypt_with, symbols, seq, None,
    )
}

/// 同 `write_annotations`，但可显式传入原文件加密信息 `(权限位, /O)`，
/// 用于经明文暂存文件另存时保留原权限位（暂存文件本身不带加密字典）。
pub fn write_annotations_with_inherited(
    src: &Path,
    dst: &Path,
    items: &[Annotation],
    hidden_pdf: &std::collections::BTreeSet<(usize, usize)>,
    password: Option<&str>,
    encrypt_with: Option<&str>,
    symbols: &crate::symbols::SymbolLibrary,
    seq: &crate::annotations::SeqConfig,
    inherited_override: Option<(i32, Vec<u8>)>,
) -> Result<WriteReport, String> {
    write_annotations_opts(
        src, dst, items, hidden_pdf, password, encrypt_with, symbols, seq,
        inherited_override, false,
    )
}

/// 同 `write_annotations_with_inherited`，`gray=true` 时先把底图内容流/位图真正转成灰阶
/// 再写标注（标注外观保持原色）。
#[allow(clippy::too_many_arguments)]
pub fn write_annotations_opts(
    src: &Path,
    dst: &Path,
    items: &[Annotation],
    hidden_pdf: &std::collections::BTreeSet<(usize, usize)>,
    password: Option<&str>,
    encrypt_with: Option<&str>,
    symbols: &crate::symbols::SymbolLibrary,
    seq: &crate::annotations::SeqConfig,
    inherited_override: Option<(i32, Vec<u8>)>,
    gray: bool,
) -> Result<WriteReport, String> {
    // lopdf 对加密文件懒加载：必须在 load 时带密码，否则只能得到 0 对象文档
    let was_encrypted = crate::pdfedit::is_encrypted(src);
    if was_encrypted && !matches!(encrypt_with, Some(pw) if !pw.is_empty()) {
        return Err(String::from("源 PDF 有密码：写出时必须指定输出密码，不能生成明文副本"));
    }
    let inherited = match inherited_override {
        Some(info) => Some(info),
        None if was_encrypted => crate::pdfcrypt::read_encryption_info(src),
        None => None,
    };
    let mut doc = if was_encrypted {
        match password {
            Some(p) if !p.is_empty() => Document::load_with_password(src, p)
                .map_err(|e| format!("解密失败（密码不对？）：{e}"))?,
            _ => return Err("这个 PDF 有密码，需要先输入密码".to_string()),
        }
    } else {
        Document::load(src).map_err(|e| format!("读取 PDF 失败：{e}"))?
    };
    if gray {
        crate::graypdf::gray_document(&mut doc)?;
    }
    let pages = doc.get_pages();
    // 自动编号：和界面用同一套算法，屏幕上几号、导出就是几号
    let nums = crate::annotations::seq_numbers_for(items, seq);

    // 先摘掉被用户接管/删除的原标注，避免另存副本中同一处出现两份
    if !hidden_pdf.is_empty() {
        let mut by_page: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
        for (page, slot) in hidden_pdf {
            by_page.entry((*page + 1) as u32).or_default().push(*slot);
        }
        for (page_no, mut slots) in by_page {
            let Some(page_id) = pages.get(&page_no).copied() else {
                continue;
            };
            let existing = doc
                .get_object(page_id)
                .ok()
                .and_then(|o| o.as_dict().ok())
                .and_then(|d| d.get(b"Annots").ok())
                .cloned();
            let mut arr = match existing {
                Some(Object::Array(a)) => a,
                Some(Object::Reference(r)) => doc
                    .get_object(r)
                    .ok()
                    .and_then(|o| o.as_array().ok())
                    .cloned()
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            slots.sort_unstable();
            slots.dedup();
            for slot in slots.iter().rev() {
                if *slot < arr.len() {
                    arr.remove(*slot);
                }
            }
            if let Ok(dict) = doc.get_object_mut(page_id).and_then(|o| o.as_dict_mut()) {
                dict.set("Annots", Object::Array(arr));
            }
        }
    }

    let cjk = CjkFont::new(&mut doc);

    let mut report = WriteReport::default();
    // 按页收集新注解的引用
    let mut per_page: std::collections::BTreeMap<u32, Vec<Object>> = Default::default();

    for a in items {
        if !a.visible {
            continue;
        }
        // PDF 自带标注里能规范写出的类型一并重写（配合 hidden_pdf 去掉旧对象），
        // 这样另存/写回后的文件在其它阅读器里也能正常显示；其余未知类型保持原样不碰。
        if a.from_pdf
            && !matches!(
                a.shape,
                Shape::Text { .. }
                    | Shape::Label { .. }
                    | Shape::Rect { .. }
                    | Shape::Ellipse { .. }
                    | Shape::Line { .. }
                    | Shape::Freehand { .. }
                    | Shape::TextMark { .. }
            )
        {
            continue;
        }
        let page_no = (a.page + 1) as u32;
        if !pages.contains_key(&page_no) {
            report.skipped += 1;
            continue;
        }

        // 旋转过的标注：把旋转烘焙进几何（PDF 无通用旋转注解）
        let baked_shape;
        let shape: &Shape = if a.rot != 0.0 && a.shape.bakes_rotation() {
            match a.shape.rotated(a.center(), a.rot) {
                Some(s) => {
                    baked_shape = s;
                    &baked_shape
                }
                None => {
                    report.skipped += 1;
                    continue;
                }
            }
        } else {
            &a.shape
        };

        let mut rect = rect_of(shape);
        // 几何标注的描边有宽度，半线宽会超出几何包围盒；外观流 BBox 和 /Rect
        // 都留出余量，否则其他阅读器会在右/上边缘把线条或符号截掉一截。
        if matches!(
            shape,
            Shape::Rect { .. }
                | Shape::Ellipse { .. }
                | Shape::Line { .. }
                | Shape::Arrow { .. }
                | Shape::Polyline { .. }
                | Shape::Polygon { .. }
                | Shape::Freehand { .. }
                | Shape::Symbol { .. }
                | Shape::MeasureLen { .. }
                | Shape::MeasureArea { .. }
                | Shape::Dimension { .. }
                | Shape::Angle { .. }
                | Shape::Radius { .. }
                | Shape::Coord { .. }
        ) {
            let pad = a.style.width.max(0.1) * 0.5 + 0.5;
            for (i, o) in rect.iter_mut().take(4).enumerate() {
                if let Object::Real(v) = o {
                    let delta = if i < 2 { -pad } else { pad };
                    *v += delta as f64;
                }
            }
        }
        let mut d = dictionary! {
            "Type" => "Annot",
            "C" => Object::Array(rgb(&a.style)),
            "CA" => Object::from(a.style.opacity as f32 / 255.0),
            "Border" => Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::from(a.style.width.max(0.1)),
            ]),
            "F" => Object::Integer(4), // Print
            "Rect" => Object::Array(rect.clone()),
        };

        let mut extra_annots: Vec<lopdf::Dictionary> = Vec::new();
        let mut skip_main = false;
        let placed = match shape {
            // 文字标记：/Highlight 或 /StrikeOut，每行一个四边形（QuadPoints）
            Shape::TextMark { kind, rects } => {
                d.set("Subtype", Object::Name(kind.pdf_subtype().to_vec()));
                let mut quads = Vec::with_capacity(rects.len() * 8);
                for (a, b) in rects {
                    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
                    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
                    // 顺序：左上、右上、右下、左下（y 向上）
                    quads.extend([
                        Object::from(x0),
                        Object::from(y1),
                        Object::from(x1),
                        Object::from(y1),
                        Object::from(x1),
                        Object::from(y0),
                        Object::from(x0),
                        Object::from(y0),
                    ]);
                }
                d.set("QuadPoints", Object::Array(quads));
                d.set(
                    "IC",
                    Object::Array(vec![
                        Object::from(a.style.stroke[0] as f32 / 255.0),
                        Object::from(a.style.stroke[1] as f32 / 255.0),
                        Object::from(a.style.stroke[2] as f32 / 255.0),
                    ]),
                );
                true
            }
            Shape::Rect { .. } => {
                d.set("Subtype", Object::Name(b"Square".to_vec()));
                set_fill_ic(&mut d, &a.style);
                true
            }
            Shape::Ellipse { .. } => {
                d.set("Subtype", Object::Name(b"Circle".to_vec()));
                set_fill_ic(&mut d, &a.style);
                true
            }
            Shape::Line { a: p, b: q, .. } => {
                d.set("Subtype", Object::Name(b"Line".to_vec()));
                d.set(
                    "L",
                    Object::Array(vec![
                        Object::from(p.x),
                        Object::from(p.y),
                        Object::from(q.x),
                        Object::from(q.y),
                    ]),
                );
                true
            }
            Shape::Arrow { a: p, b: q, start_anchor, end_anchor, .. } => {
                d.set("Subtype", Object::Name(b"Line".to_vec()));
                d.set(
                    "L",
                    Object::Array(vec![
                        Object::from(p.x),
                        Object::from(p.y),
                        Object::from(q.x),
                        Object::from(q.y),
                    ]),
                );
                d.set(
                    "LE",
                    Object::Array(vec![
                        Object::Name(pdf_line_end_name(*start_anchor).to_vec()),
                        Object::Name(pdf_line_end_name(*end_anchor).to_vec()),
                    ]),
                );
                true
            }
            Shape::Polyline { points, start_anchor, end_anchor, .. } => {
                d.set("Subtype", Object::Name(b"PolyLine".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
                if !matches!(start_anchor, crate::annotations::AnchorStyle::None)
                    || !matches!(end_anchor, crate::annotations::AnchorStyle::None)
                {
                    d.set(
                        "LE",
                        Object::Array(vec![
                            Object::Name(pdf_line_end_name(*start_anchor).to_vec()),
                            Object::Name(pdf_line_end_name(*end_anchor).to_vec()),
                        ]),
                    );
                }
                true
            }
            Shape::Polygon { points, .. } => {
                d.set("Subtype", Object::Name(b"Polygon".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
                set_fill_ic(&mut d, &a.style);
                true
            }
            // 插入的图片：嵌成 Image XObject（带 SMask 透明），用 /Stamp 外观流绘制。
            Shape::Image { asset, a: p, b: q } => {
                let Some((iw, ih, rgba)) = crate::assets::load_rgba(src, asset) else {
                    // 图片丢了（拷走了 PDF 却没带 .kurisu-assets）：跳过并计数，不写半个坏注解
                    report.skipped += 1;
                    continue;
                };
                if iw == 0 || ih == 0 {
                    report.skipped += 1;
                    continue;
                }
                let (x0, x1) = (p.x.min(q.x), p.x.max(q.x));
                let (y0, y1) = (p.y.min(q.y), p.y.max(q.y));
                let (bw, bh) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));

                // 叠加模式不用 /BM /Multiply（各家渲染不一致）；改用白底透明，效果等同正片叠底。
                let rgba = if a.style.blend == crate::annotations::BlendMode::Multiply {
                    crate::assets::multiply_rgba(iw, ih, &rgba)
                } else {
                    rgba
                };
                // 拆成 RGB + 单独一张 alpha（SMask），PDF 的图片对象不支持 RGBA
                let mut rgb = Vec::with_capacity(iw * ih * 3);
                let mut alpha = Vec::with_capacity(iw * ih);
                for px in rgba.as_chunks::<4>().0 {
                    rgb.extend_from_slice(&px[0..3]);
                    alpha.push(px[3]);
                }
                let mut smask = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => iw as i64,
                        "Height" => ih as i64,
                        "ColorSpace" => "DeviceGray",
                        "BitsPerComponent" => 8,
                    },
                    alpha,
                );
                let _ = smask.compress();
                let smask_id = doc.add_object(smask);
                let mut img = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => iw as i64,
                        "Height" => ih as i64,
                        "ColorSpace" => "DeviceRGB",
                        "BitsPerComponent" => 8,
                        "SMask" => Object::Reference(smask_id),
                    },
                    rgb,
                );
                let _ = img.compress();
                let img_id = doc.add_object(img);

                // 外观流坐标在 BBox 空间，/Rect 与 BBox 等大时映射为纯平移
                let (cos, sin) = (a.rot.cos(), a.rot.sin());
                // 单位正方形绕 (0.5,0.5) 旋转再放大 bw×bh：M = S·T(0.5,0.5)·R·T(-0.5,0.5)；
                // 先平移再旋转，否则平移量会被缩放错位。
                let mat = [
                    bw * cos,
                    bh * sin,
                    -bw * sin,
                    bh * cos,
                    bw * (0.5 - 0.5 * cos + 0.5 * sin),
                    bh * (0.5 - 0.5 * sin - 0.5 * cos),
                ];
                let mut bx = [0.0f32; 4];
                let mut by = [0.0f32; 4];
                // mat 里已经含了缩放，四角按**单位**正方形取，不然会缩放两次
                for (i, (ux, uy)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
                    .into_iter()
                    .enumerate()
                {
                    bx[i] = mat[0] * ux + mat[2] * uy + mat[4];
                    by[i] = mat[1] * ux + mat[3] * uy + mat[5];
                }
                let (mx0, mx1) = (
                    bx.iter().cloned().fold(f32::MAX, f32::min),
                    bx.iter().cloned().fold(f32::MIN, f32::max),
                );
                let (my0, my1) = (
                    by.iter().cloned().fold(f32::MAX, f32::min),
                    by.iter().cloned().fold(f32::MIN, f32::max),
                );
                let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);

                let mut content = String::new();
                content.push_str(&format!(
                    "q\n{a:.4} {b:.4} {c:.4} {d:.4} {e:.4} {f:.4} cm\n/Im0 Do\nQ\n",
                    a = mat[0],
                    b = mat[1],
                    c = mat[2],
                    d = mat[3],
                    e = mat[4],
                    f = mat[5]
                ));
                let form = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Form",
                        "BBox" => vec![
                            Object::from(mx0),
                            Object::from(my0),
                            Object::from(mx1),
                            Object::from(my1),
                        ],
                        "Resources" => dictionary! {
                            "XObject" => dictionary! { "Im0" => Object::Reference(img_id) },
                        },
                    },
                    content.into_bytes(),
                );
                let form_id = doc.add_object(form);
                d.set("Subtype", Object::Name(b"Stamp".to_vec()));
                // /Rect 和 BBox 等大（同一个中心），映射才是纯平移
                let (rw, rh) = ((mx1 - mx0) * 0.5, (my1 - my0) * 0.5);
                d.set("Rect", Object::Array(vec![
                    Object::from(cx - rw),
                    Object::from(cy - rh),
                    Object::from(cx + rw),
                    Object::from(cy + rh),
                ]));
                d.set("AP", dictionary! { "N" => Object::Reference(form_id) });
                true
            }
            // 建筑符号：展开成矢量路径；闭合填充落成 /Polygon（带 /IC），
            // 其余落成 /PolyLine。
            Shape::Symbol { id, a: p, b: q } => {
                match symbols.get(id).map(|d| (d, d.place(*p, *q, a.rot.to_radians()))) {
                    // 符号库里没有（用户删了图库文件）或路径为空 → 跳过，报告里计一笔
                    None => false,
                    Some((def, placed)) if placed.is_empty() && def.texts.is_empty() => false,
                    Some((def, placed)) => {
                        // 纯文字符号（如标高）没有几何路径，只输出文字注解
                        if placed.is_empty() {
                            skip_main = true;
                        }
                        // 单个轮廓：闭合落 /Polygon，开放落 /PolyLine；
                        // 多个子路径用 /Ink（InkList 支持多条独立折线），避免被连线串起来。
                        if placed.is_empty() {
                            // 无几何，占位分支
                        } else if placed.len() > 1 {
                            d.set("Subtype", Object::Name(b"Ink".to_vec()));
                            d.set(
                                "InkList",
                                Object::Array(
                                    placed
                                        .iter()
                                        .map(|(pts, _, _)| Object::Array(verts(pts)))
                                        .collect(),
                                ),
                            );
                        } else {
                            let (pts, closed, filled) = &placed[0];
                            d.set(
                                "Subtype",
                                Object::Name(if *closed {
                                    b"Polygon".to_vec()
                                } else {
                                    b"PolyLine".to_vec()
                                }),
                            );
                            d.set("Vertices", Object::Array(verts(pts)));
                            if *filled {
                                d.set(
                                    "IC",
                                    Object::Array(vec![
                                        Object::from(a.style.stroke[0] as f32 / 255.0),
                                        Object::from(a.style.stroke[1] as f32 / 255.0),
                                        Object::from(a.style.stroke[2] as f32 / 255.0),
                                    ]),
                                );
                            }
                        }
                        let label = if def.name.is_empty() { id.as_str() } else { def.name.as_str() };
                        d.set("Contents", pdf_text_obj(label));
                        // 符号文字属性：按覆盖值（或默认值）写成 FreeText 注解，保证导出后可读可搜。
                        for (i, (pos, text, size)) in
                            def.place_texts(*p, *q, a.rot.to_radians()).into_iter().enumerate()
                        {
                            let shown = a
                                .symbol_texts
                                .get(i)
                                .filter(|t| !t.is_empty())
                                .cloned()
                                .unwrap_or(text);
                            if shown.is_empty() {
                                continue;
                            }
                            let font_size = size.clamp(4.0, 200.0);
                            let tw = cjk.text_width(&shown, font_size).max(font_size * 0.62);
                            let th = font_size * 1.25;
                            // 外观流文字从 left+2pt 起画，右/上也要预留 pad；
                            // 否则最后一个字（如 ±0.000 的最右 0）会被 BBox 裁掉。
                            let pad = 2.0f32;
                            let trect = vec![
                                Object::from(pos.x - tw * 0.5 - pad),
                                Object::from(pos.y - th * 0.5 - pad),
                                Object::from(pos.x + tw * 0.5 + pad),
                                Object::from(pos.y + th * 0.5 + pad),
                            ];
                            let mut td = dictionary! {
                                "Type" => "Annot",
                                "Subtype" => "FreeText",
                                "CA" => Object::from(a.style.opacity as f32 / 255.0),
                                "F" => Object::Integer(4),
                                "Rect" => Object::Array(trect.clone()),
                                "Contents" => pdf_text_obj(&shown),
                                "DA" => Object::string_literal(format!(
                                    "/{} {:.3} Tf {:.3} {:.3} {:.3} rg",
                                    cjk.res_name,
                                    font_size,
                                    a.style.stroke[0] as f32 / 255.0,
                                    a.style.stroke[1] as f32 / 255.0,
                                    a.style.stroke[2] as f32 / 255.0,
                                )),
                            };
                            td.set(
                                "DR",
                                dictionary! { "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() } },
                            );
                            if let Some(ap) = text_appearance(
                                &mut doc,
                                &shown,
                                font_size,
                                a.style.line_spacing,
                                false,
                                a.style.stroke,
                                &trect,
                                &cjk,
                            ) {
                                td.set("AP", dictionary! { "N" => ap });
                            }
                            extra_annots.push(td);
                        }
                        true
                    }
                }
            }
            Shape::MeasureLen { points } => {
                d.set("Subtype", Object::Name(b"PolyLine".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
                d.set("Contents", pdf_text_obj("长度测量"));
                true
            }
            Shape::MeasureArea { points, .. } => {
                d.set("Subtype", Object::Name(b"Polygon".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
                d.set("Contents", pdf_text_obj("面积测量"));
                true
            }
            Shape::Dimension { a: p, b: q, .. } => {
                d.set("Subtype", Object::Name(b"Line".to_vec()));
                d.set(
                    "L",
                    Object::Array(vec![
                        Object::from(p.x),
                        Object::from(p.y),
                        Object::from(q.x),
                        Object::from(q.y),
                    ]),
                );
                d.set("Contents", pdf_text_obj("尺寸标注"));
                true
            }
            Shape::Angle { a: p, b: q, c: r } => {
                // 两条边 = 顶点到两边上一点的折线
                d.set("Subtype", Object::Name(b"PolyLine".to_vec()));
                d.set("Vertices", Object::Array(verts(&[*p, *q, *r])));
                d.set("Contents", pdf_text_obj("角度测量"));
                true
            }
            Shape::Radius { center, on } => {
                d.set("Subtype", Object::Name(b"Line".to_vec()));
                d.set(
                    "L",
                    Object::Array(vec![
                        Object::from(center.x),
                        Object::from(center.y),
                        Object::from(on.x),
                        Object::from(on.y),
                    ]),
                );
                d.set("Contents", pdf_text_obj("半径测量"));
                true
            }
            // 图章：/Stamp + 自带外观流（双线框 + 居中文字），旋转烘进内容流矩阵
            Shape::Stamp { a: p, b: q, text } => {
                let (x0, x1) = (p.x.min(q.x), p.x.max(q.x));
                let (y0, y1) = (p.y.min(q.y), p.y.max(q.y));
                let (w, h) = ((x1 - x0).max(8.0), (y1 - y0).max(6.0));
                let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                let rot = a.rot;
                let (cos, sin) = rot.sin_cos();
                let bw = w * cos.abs() + h * sin.abs();
                let bh = w * sin.abs() + h * cos.abs();
                let rgb = a.style.stroke;
                let (r, g, b) = (
                    rgb[0] as f32 / 255.0,
                    rgb[1] as f32 / 255.0,
                    rgb[2] as f32 / 255.0,
                );
                // 字高按章框高度自适应，长文字按宽度收一点
                let n = text.chars().count().max(1) as f32;
                let size = (h * 0.46).min(w / (n * 1.12)).clamp(4.0, 96.0);
                let lw = (h * 0.05).clamp(0.8, 4.0);
                let inset = (w.min(h) * 0.10).max(1.2);
                let mut ops = String::new();
                ops.push_str("q\n");
                // 把章框中心放到旋转后 BBox 的中心，再绕中心旋转
                ops.push_str(&format!("1 0 0 1 {:.2} {:.2} cm\n", bw * 0.5, bh * 0.5));
                ops.push_str(&format!(
                    "{cos:.5} {sin:.5} {:.5} {cos:.5} 0 0 cm\n",
                    -sin
                ));
                ops.push_str(&format!("{r:.3} {g:.3} {b:.3} RG\n{lw:.2} w\n"));
                ops.push_str(&format!(
                    "{:.2} {:.2} {w:.2} {h:.2} re S\n",
                    -w * 0.5,
                    -h * 0.5
                ));
                ops.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} re S\n",
                    -w * 0.5 + inset,
                    -h * 0.5 + inset,
                    w - 2.0 * inset,
                    h - 2.0 * inset
                ));
                let tw = cjk.text_width(text, size);
                ops.push_str("BT\n");
                ops.push_str(&format!("/{} {size:.2} Tf\n{r:.3} {g:.3} {b:.3} rg\n", cjk.res_name));
                ops.push_str(&format!("{:.2} {:.2} Td\n", -tw * 0.5, -size * 0.35));
                ops.push_str(&cjk.encode(text));
                ops.push_str(" Tj\nET\nQ\n");
                let form = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Form",
                        "BBox" => vec![
                            0.into(),
                            0.into(),
                            Object::from(bw),
                            Object::from(bh),
                        ],
                        "Resources" => dictionary! {
                            "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() },
                        },
                    },
                    ops.into_bytes(),
                );
                let form_id = doc.add_object(form);
                d.set("Subtype", Object::Name(b"Stamp".to_vec()));
                d.set("Contents", pdf_text_obj(text));
                d.set(
                    "Rect",
                    Object::Array(vec![
                        Object::from(cx - bw * 0.5),
                        Object::from(cy - bh * 0.5),
                        Object::from(cx + bw * 0.5),
                        Object::from(cy + bh * 0.5),
                    ]),
                );
                d.set("AP", dictionary! { "N" => Object::Reference(form_id) });
                true
            }
            Shape::Coord { .. } => {
                d.set("Subtype", Object::Name(b"FreeText".to_vec()));
                let shown = "坐标标注";
                d.set("Contents", pdf_text_obj(shown));
                d.set(
                    "DA",
                    Object::string_literal(format!(
                        "/{} 10.000 Tf {:.3} {:.3} {:.3} rg",
                        cjk.res_name,
                        a.style.stroke[0] as f32 / 255.0,
                        a.style.stroke[1] as f32 / 255.0,
                        a.style.stroke[2] as f32 / 255.0,
                    )),
                );
                d.set(
                    "DR",
                    dictionary! { "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() } },
                );
                if let Some(ap) = text_appearance(
                    &mut doc,
                    shown,
                    10.0,
                    1.2,
                    false,
                    a.style.stroke,
                    &rect,
                    &cjk,
                ) {
                    d.set("AP", dictionary! { "N" => ap });
                }
                true
            }
            Shape::Freehand { points } => {
                d.set("Subtype", Object::Name(b"Ink".to_vec()));
                d.set("InkList", Object::Array(vec![Object::Array(verts(points))]));
                true
            }
            Shape::Text { text, pos } => {
                // 序号也要进 PDF：屏幕上看着是 ①、导出的 FreeText 里也得是 ①
                let shown = match nums.get(&a.id) {
                    Some(n) => format!("{}{}", seq.format.render(*n), text),
                    None => text.clone(),
                };
                let fs = a.style.font_size.max(4.0);
                let tw = shown
                    .split('\n')
                    .map(|l| cjk.text_width(l, fs))
                    .fold(0.0f32, f32::max)
                    .max(fs * 0.5);
                let lines = shown.split('\n').count() as f32;
                let th = lines * fs * a.style.line_spacing.clamp(0.8, 3.0) + 4.0;
                let trect = vec![
                    Object::from(pos.x),
                    Object::from(pos.y - th),
                    Object::from(pos.x + tw + 4.0),
                    Object::from(pos.y),
                ];
                d.set("Rect", Object::Array(trect.clone()));
                d.set("Subtype", Object::Name(b"FreeText".to_vec()));
                d.set("Contents", pdf_text_obj(&shown));
                // 始终生成外观流：嵌入中文字体，保证其他阅读器不会把 /C 当底色或写乱码。
                // 有文本框（边框/填充）时连框一起画进外观流，避免重新打开后文本框丢失。
                if a.style.text_frame || a.style.fill.is_some() {
                    let ap = text_box_appearance(
                        &mut doc,
                        &shown,
                        &a.style,
                        [pos.x, pos.y - th, pos.x + tw + 4.0, pos.y],
                        &cjk,
                    );
                    d.set("AP", dictionary! { "N" => ap });
                } else if let Some(ap) = text_appearance(
                    &mut doc,
                    &shown,
                    a.style.font_size,
                    a.style.line_spacing,
                    a.style.text_underline,
                    a.style.stroke,
                    &trect,
                    &cjk,
                ) {
                    d.set("AP", dictionary! { "N" => ap });
                }
                d.set(
                    "DA",
                    Object::string_literal(format!(
                        "/{} {:.3} Tf {:.3} {:.3} {:.3} rg",
                        cjk.res_name,
                        a.style.font_size.max(4.0),
                        a.style.stroke[0] as f32 / 255.0,
                        a.style.stroke[1] as f32 / 255.0,
                        a.style.stroke[2] as f32 / 255.0,
                    )),
                );
                d.set(
                    "DR",
                    dictionary! { "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() } },
                );
                // FreeText 不写 /C：标准阅读器会把 /C 当底色，导致整块变红；文字颜色由 /DA 与 /AP 控制。
                let _ = d.remove(b"C");
                if let Some(fc) = a.style.fill {
                    d.set(
                        "IC",
                        Object::Array(vec![
                            Object::from(fc[0] as f32 / 255.0),
                            Object::from(fc[1] as f32 / 255.0),
                            Object::from(fc[2] as f32 / 255.0),
                        ]),
                    );
                }
                // 边框：/BS 的宽度（颜色就是 DA/描边色，FreeText 没有单独的边框色）
                if a.style.text_frame {
                    d.set(
                        "BS",
                        dictionary! {
                            "S" => "S",
                            "W" => Object::from(a.style.width.max(0.1)),
                        },
                    );
                }
                true
            }
            Shape::Label { pos, anchor, text, elbow } => {
                // 标签整体（文字框 + 引线 + 锚点）画进同一个外观流，其他阅读器也能看到引线和文本框。
                let shown = match nums.get(&a.id) {
                    Some(n) => format!("{}{}", seq.format.render(*n), text),
                    None => text.clone(),
                };
                let fs = a.style.font_size.max(4.0);
                let tw = shown
                    .split('\n')
                    .map(|l| cjk.text_width(l, fs))
                    .fold(0.0f32, f32::max)
                    .max(fs * 0.5);
                let lines = shown.split('\n').count() as f32;
                let th = lines * fs * a.style.line_spacing.clamp(0.8, 3.0) + 4.0;
                let box_rect = [pos.x, pos.y - th, pos.x + tw + 4.0, pos.y];
                let shoulder = (fs * 1.2).clamp(10.0, 30.0);
                let leader: Vec<[f32; 2]> = if let Some(el) = elbow {
                    let right = anchor.x <= el.x;
                    let pin = [if right { box_rect[0] } else { box_rect[2] }, el.y];
                    vec![pin, [el.x, el.y], [anchor.x, anchor.y]]
                } else {
                    let cx = (box_rect[0] + box_rect[2]) * 0.5;
                    let cy = (box_rect[1] + box_rect[3]) * 0.5;
                    let dx = anchor.x - cx;
                    let dy = anchor.y - cy;
                    if dx.abs() > dy.abs() {
                        let sgn = if dx >= 0.0 { 1.0 } else { -1.0 };
                        let pin = [if sgn > 0.0 { box_rect[2] } else { box_rect[0] }, cy];
                        vec![pin, [pin[0] + sgn * shoulder, pin[1]], [anchor.x, anchor.y]]
                    } else {
                        let sgn = if dy >= 0.0 { 1.0 } else { -1.0 };
                        let pin = [cx, if sgn > 0.0 { box_rect[3] } else { box_rect[1] }];
                        vec![pin, [pin[0], pin[1] + sgn * shoulder], [anchor.x, anchor.y]]
                    }
                };
                let (ap, arect) = label_appearance(&mut doc, &shown, &a.style, box_rect, &leader, &cjk);
                d.set("Rect", Object::Array(arect.iter().map(|v| Object::from(*v)).collect()));
                d.set("Subtype", Object::Name(b"FreeText".to_vec()));
                d.set("Contents", pdf_text_obj(&shown));
                d.set("AP", dictionary! { "N" => ap });
                d.set(
                    "DA",
                    Object::string_literal(format!(
                        "/{} {:.3} Tf {:.3} {:.3} {:.3} rg",
                        cjk.res_name,
                        a.style.font_size.max(4.0),
                        a.style.stroke[0] as f32 / 255.0,
                        a.style.stroke[1] as f32 / 255.0,
                        a.style.stroke[2] as f32 / 255.0,
                    )),
                );
                d.set(
                    "DR",
                    dictionary! { "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() } },
                );
                let _ = d.remove(b"C");
                // 自定义数据：KurisuPDF 重新打开时恢复成可编辑的两次点击标签（引线 + 文本框）。
                let mut lbl = vec![
                    Object::from(pos.x),
                    Object::from(pos.y),
                    Object::from(anchor.x),
                    Object::from(anchor.y),
                ];
                if let Some(el) = elbow {
                    lbl.push(Object::from(el.x));
                    lbl.push(Object::from(el.y));
                    lbl.push(Object::Integer(1));
                } else {
                    lbl.push(Object::Integer(0));
                    lbl.push(Object::Integer(0));
                    lbl.push(Object::Integer(0));
                }
                d.set("KurisuLabel", Object::Array(lbl));
                true
            }
        };

        if !placed {
            report.skipped += 1;
            continue;
        }

        // 没有显式外观流的几何标注补一个 /AP，避免其他阅读器把颜色画成实心块。
        if d.get(b"AP").is_err() && !skip_main {
            if let Some(ap) = geometry_appearance(&mut doc, shape, &a.style, &rect, symbols, &cjk) {
                d.set("AP", dictionary! { "N" => ap });
            }
        }

        // 页面带 /Rotate 时：界面标注坐标是旋转后的显示坐标，写入 PDF 必须反变换回页面坐标，
        // 外观流也要反向旋转，否则其它阅读器会把水平标签转成竖排、位置也跑偏。
        let pr = if let Some(pid) = pages.get(&page_no).copied() {
            page_rot_info(&doc, pid)
        } else {
            PageRot::identity()
        };
        if pr.rot % 360 != 0 {
            map_annot_dict_to_raw(&mut doc, &mut d, &pr);
            for td in &mut extra_annots {
                map_annot_dict_to_raw(&mut doc, td, &pr);
            }
        }
        if !skip_main {
            let id = doc.add_object(Object::Dictionary(d));
            per_page
                .entry(page_no)
                .or_default()
                .push(Object::Reference(id));
            report.written += 1;
        }
        for td in extra_annots {
            let tid = doc.add_object(Object::Dictionary(td));
            per_page
                .entry(page_no)
                .or_default()
                .push(Object::Reference(tid));
            report.written += 1;
        }
    }

    // 挂到页面的 /Annots
    for (page_no, refs) in per_page {
        let page_id = pages[&page_no];
        let existing = doc
            .get_object(page_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"Annots").ok())
            .cloned();
        let mut arr = match existing {
            Some(Object::Array(a)) => a,
            Some(Object::Reference(r)) => doc
                .get_object(r)
                .ok()
                .and_then(|o| o.as_array().ok())
                .cloned()
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        arr.extend(refs);
        if let Ok(dict) = doc.get_object_mut(page_id).and_then(|o| o.as_dict_mut()) {
            dict.set("Annots", Object::Array(arr));
        }
    }

    cjk.finalize(&mut doc);
    save_pdf_atomic_with(&mut doc, dst, encrypt_with, inherited)?;
    Ok(report)
}

/// 启动清理：删除 `%TEMP%` 中超过 1 小时的 `kurisupdf-work-*.pdf`、
/// `kurisupdf-saveas-*.pdf` 与 `*.kurisu-tmp-*` 残留；返回删除个数。
pub fn cleanup_stale_work_copies() -> usize {
    cleanup_stale_work_copies_in(&std::env::temp_dir())
}

/// 可注入目录的版本，供测试使用。
pub fn cleanup_stale_work_copies_in(dir: &std::path::Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let residue = (name.starts_with("kurisupdf-work-")
            || name.starts_with("kurisupdf-saveas-"))
            && name.ends_with(".pdf");
        let tmp_residue = name.contains(".kurisu-tmp-")
            && (name.ends_with(".pdf") || name.ends_with(".json"));
        if !residue && !tmp_residue {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        if modified < cutoff && std::fs::remove_file(e.path()).is_ok() {
            n += 1;
        }
    }
    n
}

/// 生成同目录的写盘临时文件（同目录 rename 才是原子替换）。
fn atomic_tmp_path(dst: &Path) -> std::path::PathBuf {
    let dir = dst.parent().unwrap_or_else(|| Path::new("."));
    let stem = dst
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into());
    dir.join(format!(
        ".{stem}.kurisu-tmp-{}-{}.pdf",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

/// 把 PDF 写到 `dst`：`encrypt_with` 非空时输出加密文件，否则明文。
/// `keep` 是从原文件继承的 `(/P, /O)`；给出时权限位与 owner 密码保持不变。
pub fn save_document_with(
    doc: &Document,
    dst: &Path,
    encrypt_with: Option<&str>,
    keep: Option<(i32, Vec<u8>)>,
) -> Result<(), String> {
    match encrypt_with {
        Some(pw) if !pw.is_empty() => {
            crate::pdfcrypt::save_encrypted_with(doc, dst, pw, keep, None)
        }
        _ => doc
            .clone()
            .save(dst)
            .map(|_| ())
            .map_err(|e| format!("写出 PDF 失败：{e}")),
    }
}

pub fn save_document(doc: &Document, dst: &Path, encrypt_with: Option<&str>) -> Result<(), String> {
    save_document_with(doc, dst, encrypt_with, None)
}

/// 原子写盘：先写同目录临时文件 → `sync_all` → `rename` 覆盖。
/// 任何一步失败，原文件字节不变；临时文件一律清理。
pub fn save_pdf_atomic(doc: &mut Document, dst: &Path, encrypt_with: Option<&str>) -> Result<(), String> {
    save_pdf_atomic_via(doc, &atomic_tmp_path(dst), dst, encrypt_with)
}

/// 带原权限位继承的原子写盘。
pub fn save_pdf_atomic_with(
    doc: &mut Document,
    dst: &Path,
    encrypt_with: Option<&str>,
    keep: Option<(i32, Vec<u8>)>,
) -> Result<(), String> {
    let tmp = atomic_tmp_path(dst);
    let res = save_document_with(doc, &tmp, encrypt_with, keep);
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let synced = std::fs::OpenOptions::new()
        .write(true)
        .open(&tmp)
        .and_then(|f| f.sync_all());
    if let Err(e) = synced {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写盘同步失败：{e}"));
    }
    if let Err(e) = std::fs::rename(&tmp, dst) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("替换原文件失败：{e}"));
    }
    Ok(())
}

/// 可注入临时路径的版本，供「写失败时原文件不变」的回归测试使用。
pub fn save_pdf_atomic_via(
    doc: &mut Document,
    tmp: &Path,
    dst: &Path,
    encrypt_with: Option<&str>,
) -> Result<(), String> {
    let res = save_document(doc, tmp, encrypt_with);
    if let Err(e) = res {
        let _ = std::fs::remove_file(tmp);
        return Err(e);
    }
    // 落盘再替换，避免断电后原文件已是半成品
    let synced = std::fs::OpenOptions::new()
        .write(true)
        .open(tmp)
        .and_then(|f| f.sync_all());
    if let Err(e) = synced {
        let _ = std::fs::remove_file(tmp);
        return Err(format!("写盘同步失败：{e}"));
    }
    if let Err(e) = std::fs::rename(tmp, dst) {
        let _ = std::fs::remove_file(tmp);
        return Err(format!("替换原文件失败：{e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::{Pt, Style};
    /// 中文 FreeText/Square 导出：文字必须是 UTF-16BE 带 BOM，且每类标注都带显式 /AP，避免其他阅读器乱码/实心红块。
    #[test]
    fn chinese_annotations_export_utf16_and_appearance() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisu-utf16-ap-{}-{}.pdf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let items = vec![
            Annotation {
                id: 1,
                page: 0,
                shape: Shape::Text {
                    pos: Pt::new(60.0, 700.0),
                    text: "中文标注".into(),
                },
                style: Style::default(),
                content: String::new(),
                from_pdf: false,
                visible: true,
                locked: false,
                rot: 0.0,
                label_off: Pt::new(0.0, 0.0),
                symbol_texts: vec![],
                symbol_size_locked: false,
            },
            Annotation {
                id: 2,
                page: 0,
                shape: Shape::Rect {
                    a: Pt::new(60.0, 600.0),
                    b: Pt::new(200.0, 650.0),
                },
                style: Style::default(),
                content: String::new(),
                from_pdf: false,
                visible: true,
                locked: false,
                rot: 0.0,
                label_off: Pt::new(0.0, 0.0),
                symbol_texts: vec![],
                symbol_size_locked: false,
            },
        ];
        let lib = crate::symbols::SymbolLibrary::default();
        let seq = crate::annotations::SeqConfig::default();
        write_annotations(src, &dst, &items, &Default::default(), None, None, &lib, &seq)
            .expect("写标注");
        let doc = Document::load(&dst).expect("打开导出 PDF");
        let pages = doc.get_pages();
        let page = doc.get_dictionary(*pages.get(&1).unwrap()).unwrap();
        let annots = page.get(b"Annots").unwrap().as_array().unwrap();
        let mut saw_text = false;
        let mut saw_square = false;
        for a in annots {
            let d = doc.get_dictionary(a.as_reference().unwrap()).unwrap();
            let sub = d.get(b"Subtype").unwrap().as_name().unwrap();
            assert!(d.get(b"AP").is_ok(), "{:?} 必须带 /AP", String::from_utf8_lossy(sub));
            if sub == b"FreeText" {
                saw_text = true;
                let bytes = match d.get(b"Contents").unwrap() {
                    Object::String(b, _) => b,
                    _ => panic!("Contents 应为字符串"),
                };
                assert_eq!(&bytes[..2], &[0xFE, 0xFF], "中文文字串应为 UTF-16BE BOM");
                assert!(d.get(b"C").is_err(), "FreeText 不应写 /C（会被当成红底）");
            } else if sub == b"Square" {
                saw_square = true;
            }
        }
        assert!(saw_text && saw_square);
        let _ = std::fs::remove_file(&dst);
    }

    /// 标签导出：外观流里包含文字框、引线与锚点，并写入 /KurisuLabel 供再次打开恢复可编辑标签。
    #[test]
    fn label_export_keeps_frame_leader_and_geometry() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisu-label-export-{}.pdf",
            std::process::id()
        ));
        let item = Annotation {
            id: 1,
            page: 0,
            shape: Shape::Label {
                pos: Pt::new(300.0, 632.0),
                anchor: Pt::new(150.0, 560.0),
                text: "标高标注".into(),
                elbow: Some(Pt::new(260.0, 560.0)),
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::new(0.0, 0.0),
            symbol_texts: vec![],
            symbol_size_locked: false,
        };
        let lib = crate::symbols::SymbolLibrary::default();
        let seq = crate::annotations::SeqConfig::default();
        write_annotations(src, &dst, &[item], &Default::default(), None, None, &lib, &seq)
            .expect("写标签");
        let doc = Document::load(&dst).expect("打开导出 PDF");
        let pages = doc.get_pages();
        let page = doc.get_dictionary(*pages.get(&1).unwrap()).unwrap();
        let annots = page.get(b"Annots").unwrap().as_array().unwrap();
        let mut found = false;
        for a in annots {
            let d = doc.get_dictionary(a.as_reference().unwrap()).unwrap();
            if let Ok(lbl) = d.get(b"KurisuLabel") {
                found = true;
                let arr = lbl.as_array().expect("KurisuLabel 数组");
                assert_eq!(arr.len(), 7);
                assert!(d.get(b"AP").is_ok(), "标签必须带外观流");
                let ap = d.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap();
                let stream = match ap {
                    Object::Reference(r) => doc.get_object(*r).unwrap().as_stream().unwrap(),
                    Object::Stream(s) => s,
                    _ => panic!("AP 应为 Form XObject"),
                };
                let body = String::from_utf8_lossy(&stream.content);
                assert!(body.contains("re S"), "外观流应包含文字框描边: {body}");
                assert!(body.contains(" m\n") && body.contains(" l\n"), "外观流应包含引线: {body}");
            }
        }
        assert!(found, "应写出 KurisuLabel");
        let info = crate::annotations::read_annot_info(&dst).expect("读标注信息");
        let lbl = info[0]
            .annots
            .iter()
            .find_map(|a| a.label)
            .expect("读回 KurisuLabel");
        assert!((lbl[0] - 300.0).abs() < 0.01 && (lbl[1] - 632.0).abs() < 0.01);
        assert!((lbl[2] - 150.0).abs() < 0.01 && (lbl[6] - 1.0).abs() < 0.01);
        assert!(stream_has_embedded_font(&doc, page), "应嵌入子集字体");
        let _ = std::fs::remove_file(&dst);
    }

    /// 旋转页面（/Rotate 270）：界面显示坐标要反变换回未旋转页面坐标写入 PDF，
    /// 外观流也要反向旋转；否则其它阅读器会把水平标签转成竖排，重新打开位置也错。
    #[test]
    fn rotated_page_label_is_written_in_unrotated_coords_and_counter_rotated_ap() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let tag = format!("{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        let rot_src = std::env::temp_dir().join(format!("kurisu-rot-src-{tag}.pdf"));
        let dst = std::env::temp_dir().join(format!("kurisu-rot-label-{tag}.pdf"));
        let mut base = Document::load(src).expect("读测试 PDF");
        let pages = base.get_pages();
        let pid = *pages.get(&1).unwrap();
        base.get_dictionary_mut(pid).unwrap().set("Rotate", Object::Integer(270));
        base.save(&rot_src).expect("写旋转页测试 PDF");

        let item = Annotation {
            id: 1,
            page: 0,
            shape: Shape::Label {
                pos: Pt::new(400.0, 500.0),
                anchor: Pt::new(200.0, 300.0),
                text: "旋转页标签".into(),
                elbow: Some(Pt::new(350.0, 480.0)),
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::new(0.0, 0.0),
            symbol_texts: vec![],
            symbol_size_locked: false,
        };
        let lib = crate::symbols::SymbolLibrary::default();
        let seq = crate::annotations::SeqConfig::default();
        write_annotations(&rot_src, &dst, &[item], &Default::default(), None, None, &lib, &seq)
            .expect("写旋转页标签");

        // 原页面 595×842，/Rotate 270 后显示 842×595；显示坐标 (x,y) → 原始 (y, 842-x)
        let info = crate::annotations::read_annot_info(&dst).expect("读回标注");
        assert_eq!(info[0].rotate, 270);
        let lbl = info[0].annots[0].label.expect("KurisuLabel");
        assert!((lbl[0] - 500.0).abs() < 0.05 && (lbl[1] - 442.0).abs() < 0.05, "pos 应反变换回未旋转页面坐标: {lbl:?}");
        assert!((lbl[2] - 300.0).abs() < 0.05 && (lbl[3] - 642.0).abs() < 0.05, "anchor 应反变换: {lbl:?}");
        assert!((lbl[4] - 480.0).abs() < 0.05 && (lbl[5] - 492.0).abs() < 0.05, "elbow 应反变换: {lbl:?}");
        // 阅读器再按 /Rotate 映射回来，应恢复原来的显示坐标
        let back_x = 842.0 - lbl[1];
        let back_y = lbl[0];
        assert!((back_x - 400.0).abs() < 0.05 && (back_y - 500.0).abs() < 0.05);

        let doc = Document::load(&dst).expect("打开导出 PDF");
        let pages = doc.get_pages();
        let page = doc.get_dictionary(*pages.get(&1).unwrap()).unwrap();
        let annots = page.get(b"Annots").unwrap().as_array().unwrap();
        let d = doc.get_dictionary(annots[0].as_reference().unwrap()).unwrap();
        let rect = d.get(b"Rect").unwrap().as_array().unwrap();
        let rw = num_f32(&rect[2]) - num_f32(&rect[0]);
        let rh = num_f32(&rect[3]) - num_f32(&rect[1]);
        assert!(rh > rw, "未旋转页面里的 Rect 应横竖互换（显示框是横的，原始页里应为竖的）: {rw}×{rh}");
        let ap = d.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap();
        let stream = match ap {
            Object::Reference(r) => doc.get_object(*r).unwrap().as_stream().unwrap(),
            Object::Stream(s) => s,
            _ => panic!("AP 应为 Form XObject"),
        };
        let body = String::from_utf8_lossy(&stream.content);
        assert!(body.starts_with("q\n0 -1 1 0 "), "AP 应包一层反向旋转矩阵: {}", &body[..body.len().min(80)]);
        let bbox = stream.dict.get(b"BBox").unwrap().as_array().unwrap();
        let bw = num_f32(&bbox[2]);
        let bh = num_f32(&bbox[3]);
        assert!(bh > bw, "旋转后的 AP BBox 应横竖互换: {bw}×{bh}");
        let _ = std::fs::remove_file(&rot_src);
        let _ = std::fs::remove_file(&dst);
    }

    fn num_f32(o: &Object) -> f32 {
        obj_num_f32(o).unwrap_or(0.0)
    }

    fn stream_has_embedded_font(doc: &Document, page: &lopdf::Dictionary) -> bool {
        let Some(annots) = page.get(b"Annots").ok().and_then(|o| o.as_array().ok()) else {
            return false;
        };
        for a in annots {
            let Ok(aref) = a.as_reference() else { continue };
            let Ok(d) = doc.get_dictionary(aref) else { continue };
            let Ok(ap) = d.get(b"AP").and_then(|o| o.as_dict()) else { continue };
            let Ok(n) = ap.get(b"N") else { continue };
            let stream = match n {
                Object::Reference(r) => match doc.get_object(*r) {
                    Ok(Object::Stream(s)) => Some(s),
                    _ => None,
                },
                Object::Stream(s) => Some(s),
                _ => None,
            };
            let Some(stream) = stream else { continue };
            let Ok(res) = stream.dict.get(b"Resources") else { continue };
            let Ok(res) = res.as_dict() else { continue };
            let Ok(fonts) = res.get(b"Font") else { continue };
            let Ok(fonts) = fonts.as_dict() else { continue };
            for (_, f) in fonts.iter() {
                let Ok(fref) = f.as_reference() else { continue };
                let Ok(fd) = doc.get_dictionary(fref) else { continue };
                let Ok(desc) = fd.get(b"DescendantFonts") else { continue };
                let Ok(desc) = desc.as_array() else { continue };
                let Some(first) = desc.first() else { continue };
                let Ok(cref) = first.as_reference() else { continue };
                let Ok(cid) = doc.get_dictionary(cref) else { continue };
                let Ok(fref2) = cid.get(b"FontDescriptor") else { continue };
                let Ok(fref2) = fref2.as_reference() else { continue };
                if let Ok(fd) = doc.get_dictionary(fref2) {
                    if fd.get(b"FontFile2").is_ok() {
                        return true;
                    }
                }
            }
        }
        false
    }


    /// 只清理超时残留（work / saveas / kurisu-tmp），不碰新文件与普通文件。
    #[test]
    fn stale_work_copies_cleanup_only_old_ones() {
        let dir = std::env::temp_dir().join(format!("kurisu_work_p14_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let old = dir.join("kurisupdf-work-1-2.pdf");
        let old_saveas = dir.join("kurisupdf-saveas-1-2.pdf");
        let old_tmp_pdf = dir.join(".doc.kurisu-tmp-1-2.pdf");
        let old_tmp_json = dir.join(".doc.kurisu-tmp-1-2.json");
        let fresh = dir.join("kurisupdf-work-3-4.pdf");
        let other = dir.join("keep.pdf");
        for p in [&old, &old_saveas, &old_tmp_pdf, &old_tmp_json, &fresh, &other] {
            std::fs::write(p, b"%PDF-1.4").unwrap();
        }
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        for p in [&old, &old_saveas, &old_tmp_pdf, &old_tmp_json] {
            let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
            f.set_modified(long_ago).expect("设置旧修改时间");
        }
        assert_eq!(cleanup_stale_work_copies_in(&dir), 4);
        assert!(!old.exists() && !old_saveas.exists(), "超时的副本必须删掉");
        assert!(!old_tmp_pdf.exists() && !old_tmp_json.exists(), "超时的写盘临时文件必须删掉");
        assert!(fresh.exists() && other.exists(), "新副本和普通文件不能动");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 加密 PDF 加标注写回后产物仍加密，错密码打不开、正确密码可读出标注。
    #[test]
    fn write_annotations_keeps_encryption() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!(
            "kurisupdf-p0-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let encrypted = dir.join("src.pdf");
        let dst = dir.join("out.pdf");
        let mut plain = Document::with_version("1.4");
        let pages_id = plain.new_object_id();
        let page_id = plain.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
        });
        plain.objects.insert(pages_id, Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1i64,
        }));
        let catalog = plain.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        plain.trailer.set("Root", Object::Reference(catalog));
        crate::pdfcrypt::save_encrypted(&plain, &encrypted, "secret-123")
            .expect("生成加密样本");

        let item = Annotation {
            id: 1,
            page: 0,
            shape: Shape::Text {
                pos: Pt::new(80.0, 120.0),
                text: String::from("加密写回回归"),
            },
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
        let report = write_annotations(
            &encrypted,
            &dst,
            &[item],
            &Default::default(),
            Some("secret-123"),
            Some("secret-123"),
            &crate::symbols::SymbolLibrary::builtin(),
            &Default::default(),
        )
        .expect("加密写回应成功");
        assert_eq!(report.written, 1);

        let out = Document::load(&dst).expect("产物应存在");
        assert!(out.is_encrypted(), "产物必须仍然加密，不能是明文");
        assert!(Document::load_with_password(&dst, "wrong").is_err(), "错密码不能打开");
        let out = Document::load_with_password(&dst, "secret-123").expect("正确密码能解密");
        assert_eq!(out.get_pages().len(), plain.get_pages().len());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 加密 PDF 经明文暂存文件另存时，传入原文件加密信息应保留原 `/P` 与 `/O`；
    /// 不传则会落回默认权限位并重算 owner。
    #[test]
    fn save_as_from_plain_staging_keeps_original_permissions() {
        let dir = std::env::temp_dir().join(format!(
            "kurisupdf-r2-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let src = dir.join("orig.pdf");
        let staging = dir.join("staging.pdf");
        let dst = dir.join("out.pdf");
        let dst_old = dir.join("out-old.pdf");

        let mut plain = Document::with_version("1.4");
        let pages_id = plain.new_object_id();
        let page_id = plain.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
        });
        plain.objects.insert(pages_id, Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1i64,
        }));
        let catalog = plain.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        plain.trailer.set("Root", Object::Reference(catalog));
        crate::pdfcrypt::save_encrypted_with(&plain, &src, "pw", None, Some(-1028))
            .expect("生成加密样本");
        let inherited = crate::pdfcrypt::read_encryption_info(&src).expect("读出原加密信息");
        assert_eq!(inherited.0, -1028);
        plain.save(&staging).expect("落明文暂存");
        let symbols = crate::symbols::SymbolLibrary::builtin();

        write_annotations_with_inherited(
            &staging,
            &dst,
            &[],
            &Default::default(),
            Some("pw"),
            Some("pw"),
            &symbols,
            &Default::default(),
            Some(inherited.clone()),
        )
        .expect("带继承信息另存应成功");
        let out = crate::pdfcrypt::read_encryption_info(&dst).expect("产物加密信息");
        assert_eq!(out.0, -1028, "原权限位必须保留");
        assert_eq!(out.1, inherited.1, "/O 必须保留（owner 口令不变）");
        assert!(Document::load_with_password(&dst, "pw").is_ok());

        write_annotations(
            &staging,
            &dst_old,
            &[],
            &Default::default(),
            Some("pw"),
            Some("pw"),
            &symbols,
            &Default::default(),
        )
        .expect("无继承信息另存应成功");
        let old = crate::pdfcrypt::read_encryption_info(&dst_old).expect("旧产物加密信息");
        assert_eq!(
            old.0,
            crate::pdfcrypt::DEFAULT_PERMISSIONS,
            "不传继承信息会落回默认权限位"
        );
        assert_ne!(old.0, -1028);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 写盘失败时原文件字节不变，临时文件被清掉。
    #[test]
    fn atomic_save_failure_leaves_original_untouched() {
        let dir = std::env::temp_dir().join(format!(
            "kurisupdf-p0b-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let dst = dir.join("original.pdf");
        let sentinel = b"%PDF-1.4 ORIGINAL BYTES";
        std::fs::write(&dst, sentinel).expect("造原文件");
        let bad_tmp = dir.clone();
        let mut doc = Document::with_version("1.4");
        let err = save_pdf_atomic_via(&mut doc, &bad_tmp, &dst, None)
            .expect_err("注入写失败必须返回 Err");
        assert!(!err.is_empty());
        assert_eq!(std::fs::read(&dst).expect("原文件仍在"), sentinel);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 灰显开启后的保存路径：底图内容流真正转灰阶，而不是只在屏幕上过滤。
    #[test]
    fn write_annotations_opts_gray_converts_base_colors() {
        let src = std::path::Path::new("assets/demo_plan.pdf");
        let dst = std::env::temp_dir().join(format!(
            "kurisu_gray_write_{}.pdf",
            std::process::id()
        ));
        let hidden = std::collections::BTreeSet::new();
        let syms = crate::symbols::SymbolLibrary::builtin();
        let seq = crate::annotations::SeqConfig::default();
        write_annotations_opts(
            src, &dst, &[], &hidden, None, None, &syms, &seq, None, true,
        )
        .expect("灰度写回");
        let doc = Document::load(&dst).expect("读回产物");
        let mut color_ops = 0;
        for (_, page_id) in doc.get_pages() {
            for id in doc.get_page_contents(page_id) {
                if let Ok(stream) = doc.get_object(id).and_then(|o| o.as_stream()) {
                    if let Ok(data) = stream.decompressed_content() {
                        if let Ok(content) = lopdf::content::Content::decode(&data) {
                        for op in content.operations {
                            if matches!(
                                op.operator.as_str(),
                                "rg" | "RG" | "k" | "K" | "sc" | "scn" | "SC" | "SCN"
                            ) {
                                color_ops += 1;
                            }
                        }
                        }
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&dst);
        assert_eq!(color_ops, 0, "底图颜色算子应全部改成灰阶");
    }
}

#[cfg(test)]
mod clip_tests {
    use super::*;
    use crate::annotations::{Pt, Style};

    #[test]
    fn symbol_export_pads_rect_and_appearance_for_stroke_and_text() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisu-symbol-pad-{}-{}.pdf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let items = vec![Annotation {
            id: 1,
            page: 0,
            shape: Shape::Symbol {
                id: "yq-elevation".into(),
                a: Pt::new(110.15918, 376.22528),
                b: Pt::new(149.84082, 396.77473),
            },
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
            symbol_texts: vec!["±0.000".into()],
            symbol_size_locked: false,
        }];
        let lib = crate::symbols::SymbolLibrary::builtin();
        let rep = write_annotations(
            src,
            &dst,
            &items,
            &std::collections::BTreeSet::new(),
            None,
            None,
            &lib,
            &crate::annotations::SeqConfig::default(),
        )
        .expect("导出符号应成功");
        assert!(rep.written >= 2, "符号与文字都应写出");
        let doc = Document::load(&dst).expect("读取导出 PDF");
        let mut poly_w = None;
        let mut text_w = None;
        for obj in doc.objects.values() {
            let Ok(dict) = obj.as_dict() else { continue };
            let subtype = dict.get(b"Subtype").and_then(|o| o.as_name()).unwrap_or(b"");
            let Some(rect) = dict.get(b"Rect").ok().and_then(|o| o.as_array().ok()) else {
                continue;
            };
            if rect.len() != 4 {
                continue;
            }
            let num = |o: &Object| match o {
                Object::Real(v) => *v as f32,
                Object::Integer(v) => *v as f32,
                _ => 0.0,
            };
            let w = num(&rect[2]) - num(&rect[0]);
            if subtype == b"PolyLine" {
                // 几何本身宽 39.68164，描边必须额外留出半线宽余量
                assert!(w > 39.68164 + 1.0, "PolyLine Rect 应给描边留余量，实际宽 {w}");
                let ap = dict.get(b"AP").and_then(|o| o.as_dict()).ok();
                let n = ap.and_then(|d| d.get(b"N").ok()).and_then(|o| o.as_reference().ok());
                let stream = n.and_then(|id| doc.get_object(id).ok()).and_then(|o| o.as_stream().ok());
                let bbox = stream
                    .and_then(|s| s.dict.get(b"BBox").ok())
                    .and_then(|o| o.as_array().ok())
                    .expect("AP 应有 BBox");
                let bw = num(&bbox[2]) - num(&bbox[0]);
                assert!((bw - w).abs() < 0.05, "AP BBox 宽度应与 Rect 一致");
                poly_w = Some(w);
            } else if subtype == b"FreeText" {
                let contents = dict.get(b"Contents").ok();
                if contents.is_some() {
                    // 原符号文字宽约 34.72pt；右侧必须留出 2pt 以上，宽于 36pt
                    assert!(w > 36.0, "符号文字 FreeText 宽度应含右侧余量，实际 {w}");
                    text_w = Some(w);
                }
            }
        }
        assert!(poly_w.is_some() && text_w.is_some(), "应同时导出 PolyLine 与 FreeText");
        let _ = std::fs::remove_file(&dst);
    }
}

#[cfg(test)]
mod endpoint_export_tests {
    use super::*;
    use crate::annotations::{AnchorStyle, Annotation, Pt, Shape, Style};

    fn annot(id: u64, shape: Shape) -> Annotation {
        Annotation {
            id,
            page: 0,
            shape,
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
            symbol_texts: vec![],
            symbol_size_locked: false,
        }
    }

    #[test]
    fn arrow_and_polyline_endpoints_export_line_endings_and_markers() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisu-endpoint-export-{}-{}.pdf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let items = vec![
            annot(
                1,
                Shape::Arrow {
                    a: Pt::new(60.0, 600.0),
                    b: Pt::new(160.0, 640.0),
                    bulge: 0.0,
                    start_anchor: AnchorStyle::Dot,
                    end_anchor: AnchorStyle::Arrow,
                },
            ),
            annot(
                2,
                Shape::Polyline {
                    points: vec![Pt::new(60.0, 520.0), Pt::new(150.0, 540.0), Pt::new(220.0, 500.0)],
                    bulges: vec![0.0; 3],
                    start_anchor: AnchorStyle::Square,
                    end_anchor: AnchorStyle::Dot,
                },
            ),
        ];
        let lib = crate::symbols::SymbolLibrary::default();
        let seq = crate::annotations::SeqConfig::default();
        write_annotations(src, &dst, &items, &Default::default(), None, None, &lib, &seq)
            .expect("写端点标注");
        let doc = Document::load(&dst).expect("打开导出 PDF");
        let pages = doc.get_pages();
        let page = doc.get_dictionary(*pages.get(&1).unwrap()).unwrap();
        let annots = page.get(b"Annots").unwrap().as_array().unwrap();
        let mut le_lines: Vec<Vec<String>> = Vec::new();
        let mut saw_square_fill = false;
        let mut saw_dot_curve = false;
        for a in annots {
            let d = doc.get_dictionary(a.as_reference().unwrap()).unwrap();
            let sub = d.get(b"Subtype").unwrap().as_name().unwrap();
            if sub != b"Line" && sub != b"PolyLine" {
                continue;
            }
            if let Ok(le) = d.get(b"LE") {
                let names = le
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|o| String::from_utf8_lossy(o.as_name().unwrap()).into_owned())
                    .collect::<Vec<_>>();
                le_lines.push(names);
            }
            let ap = d.get(b"AP").unwrap().as_dict().unwrap();
            let n = ap.get(b"N").unwrap().as_reference().unwrap();
            if let Object::Stream(s) = doc.get_object(n).unwrap() {
                let ops = String::from_utf8_lossy(&s.content);
                if ops.contains("re f") {
                    saw_square_fill = true;
                }
                if ops.contains("c\n") && ops.contains("rg\n") {
                    saw_dot_curve = true;
                }
            }
        }
        assert!(le_lines.iter().any(|v| v == &["Circle", "OpenArrow"]), "箭头/端点 /LE 应写入：{le_lines:?}");
        assert!(le_lines.iter().any(|v| v == &["Square", "Circle"]), "折线端点 /LE 应写入：{le_lines:?}");
        assert!(saw_square_fill, "方块端点应在外观流里画成填充矩形");
        assert!(saw_dot_curve, "圆点端点应在外观流里画成填充圆");
        let _ = std::fs::remove_file(&dst);
    }

    #[test]
    fn filled_polygon_exports_multiply_fill_and_interior_color() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisu-multiply-export-{}-{}.pdf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let mut a = annot(
            1,
            Shape::Polygon {
                points: vec![
                    Pt::new(80.0, 560.0),
                    Pt::new(260.0, 560.0),
                    Pt::new(260.0, 680.0),
                    Pt::new(80.0, 680.0),
                ],
                bulges: vec![0.0; 4],
            },
        );
        a.style.fill = Some([240, 120, 80]);
        a.style.fill_alpha = 60;
        a.style.set_blend(crate::annotations::BlendMode::Multiply);
        let lib = crate::symbols::SymbolLibrary::default();
        let seq = crate::annotations::SeqConfig::default();
        write_annotations(
            src,
            &dst,
            &[a],
            &Default::default(),
            None,
            None,
            &lib,
            &seq,
        )
        .expect("写多重填充多边形");
        let doc = Document::load(&dst).expect("打开导出 PDF");
        let pages = doc.get_pages();
        let page = doc.get_dictionary(*pages.get(&1).unwrap()).unwrap();
        let annots = page.get(b"Annots").unwrap().as_array().unwrap();
        let d = doc
            .get_dictionary(annots[0].as_reference().unwrap())
            .unwrap();
        assert!(d.get(b"IC").is_ok(), "填充多边形应写入 /IC 供重新打开恢复填充");
        let ap = d.get(b"AP").unwrap().as_dict().unwrap();
        let n = ap.get(b"N").unwrap().as_reference().unwrap();
        let Object::Stream(stream) = doc.get_object(n).unwrap() else {
            panic!("外观流应是 Stream");
        };
        let ops = String::from_utf8_lossy(&stream.content);
        assert!(ops.contains("/GS0 gs"), "应引用 ExtGState：{ops}");
        assert!(ops.contains("B"), "闭合填充应使用填充+描边操作：{ops}");
        assert!(
            ops.contains("0.941 0.471 0.314 rg"),
            "外观流应画出填充色：{ops}"
        );
        let res = stream.dict.get(b"Resources").unwrap().as_dict().unwrap();
        let gs = res
            .get(b"ExtGState")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"GS0")
            .unwrap()
            .as_dict()
            .unwrap();
        assert_eq!(
            gs.get(b"BM").unwrap().as_name().unwrap(),
            b"Multiply",
            "ExtGState 应带 /BM /Multiply"
        );
        let ca = match gs.get(b"ca").unwrap() {
            Object::Real(v) => *v,
            _ => panic!("ca 应为实数"),
        };
        assert!((ca - 60.0 / 255.0).abs() < 0.01, "ca 应等于填充透明度：{ca}");
        // 重新读取时 /IC、/BM、/ca 能恢复填充色、多重模式和填充透明度。
        let pages = crate::annotations::read_annot_info(&dst).expect("重新读取导出 PDF");
        let info = pages
            .iter()
            .flat_map(|p| p.annots.iter())
            .find(|i| i.fill.is_some())
            .expect("重新读取应识别到 /IC 填充色");
        assert_eq!(info.fill, Some([240, 120, 80]));
        assert!(info.multiply, "重新读取应识别 /BM /Multiply");
        let ap_alpha = info.ap_alpha.expect("重新读取应识别 /ca");
        assert!(
            (ap_alpha - 60.0 / 255.0).abs() < 0.01,
            "重新读取应恢复填充透明度：{ap_alpha}"
        );
        let _ = std::fs::remove_file(&dst);
    }
}
