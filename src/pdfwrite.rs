//! 把标注写回 PDF（另存为新文件，绝不覆盖源文件）。
//! 用标准注解字典（带 /C、/CA、/Border），不生成 AP 外观流；认不出的形状跳过并计数。

use std::path::Path;

use lopdf::{dictionary, Document, Object, Stream};

use crate::annotations::{Annotation, Pt, Shape, Style};

/// 写回结果：成功写入的注解数 + 跳过的形状数。
#[derive(Debug, Default, Clone, Copy)]
pub struct WriteReport {
    pub written: usize,
    pub skipped: usize,
}

fn rgb(style: &Style) -> Vec<Object> {
    vec![
        Object::Real(style.stroke[0] as f32 / 255.0),
        Object::Real(style.stroke[1] as f32 / 255.0),
        Object::Real(style.stroke[2] as f32 / 255.0),
    ]
}

fn rect_of(shape: &Shape) -> Vec<Object> {
    // 点坐标只有位置没有尺寸：给一个放得下文字的矩形
    if let Shape::Coord { p } = shape {
        return vec![
            Object::Real(p.x - 2.0),
            Object::Real(p.y - 8.0),
            Object::Real(p.x + 70.0),
            Object::Real(p.y + 8.0),
        ];
    }
    let (a, b) = shape.bounds();
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    vec![
        Object::Real(x0),
        Object::Real(y0),
        Object::Real(x1.max(x0 + 0.1)),
        Object::Real(y1.max(y0 + 0.1)),
    ]
}

fn verts(points: &[crate::annotations::Pt]) -> Vec<Object> {
    let mut v = Vec::with_capacity(points.len() * 2);
    for p in points {
        v.push(Object::Real(p.x));
        v.push(Object::Real(p.y));
    }
    v
}

/// 只保留 FreeText 需要的 Helvetica 字体资源。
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
/// FreeText 无下划线/行距属性，不生成 `/AP` 则导出的阅读器排版会丢失这些效果。
#[allow(clippy::too_many_arguments)]
fn text_appearance(
    doc: &mut Document,
    text: &str,
    size: f32,
    spacing: f32,
    underline: bool,
    rgb: [u8; 3],
    rect: &[Object],
    font: Object,
) -> Option<Object> {
    // Rect：界面写进来的一定是 4 个数
    let mut v = [0.0f32; 4];
    for (i, o) in rect.iter().take(4).enumerate() {
        v[i] = match o {
            Object::Real(f) => *f,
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
    ops.push_str(&format!("/Helv {size:.2} Tf\n"));
    ops.push_str(&format!("{r:.3} {g:.3} {b:.3} rg\n"));
    // 第一行基线：顶部向下留 pad + 0.8 字高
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
        // 文字里的 ( ) \ 要转义，否则内容流会解析错
        let mut esc = String::new();
        for ch in line.chars() {
            match ch {
                '(' => esc.push_str("\\("),
                ')' => esc.push_str("\\)"),
                '\\' => esc.push_str("\\\\"),
                _ => esc.push(ch),
            }
        }
        ops.push_str(&format!("({esc}) Tj\n"));
    }
    ops.push_str("ET\n");
    if underline {
        ops.push_str(&format!("{r:.3} {g:.3} {b:.3} rg\n"));
        let mut baseline = h - pad - size * 0.8;
        for line in text.split('\n') {
            if !line.is_empty() {
                let lw = line_width(line, size).min(w - pad * 2.0).max(1.0);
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
            "BBox" => vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)],
            "Resources" => dictionary! { "Font" => dictionary! { "Helv" => font } },
        },
        ops.into_bytes(),
    ));
    Some(Object::Reference(id))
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

    let font_ref = ensure_font(&mut doc);

    let mut report = WriteReport::default();
    // 按页收集新注解的引用
    let mut per_page: std::collections::BTreeMap<u32, Vec<Object>> = Default::default();

    for a in items {
        if a.from_pdf || !a.visible {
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

        let rect = rect_of(shape);
        let mut d = dictionary! {
            "Type" => "Annot",
            "C" => Object::Array(rgb(&a.style)),
            "CA" => Object::Real(a.style.opacity as f32 / 255.0),
            "Border" => Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Real(a.style.width.max(0.1)),
            ]),
            "F" => Object::Integer(4), // Print
            "Rect" => Object::Array(rect.clone()),
        };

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
                        Object::Real(x0),
                        Object::Real(y1),
                        Object::Real(x1),
                        Object::Real(y1),
                        Object::Real(x1),
                        Object::Real(y0),
                        Object::Real(x0),
                        Object::Real(y0),
                    ]);
                }
                d.set("QuadPoints", Object::Array(quads));
                d.set(
                    "IC",
                    Object::Array(vec![
                        Object::Real(a.style.stroke[0] as f32 / 255.0),
                        Object::Real(a.style.stroke[1] as f32 / 255.0),
                        Object::Real(a.style.stroke[2] as f32 / 255.0),
                    ]),
                );
                true
            }
            Shape::Rect { .. } => {
                d.set("Subtype", Object::Name(b"Square".to_vec()));
                true
            }
            Shape::Ellipse { .. } => {
                d.set("Subtype", Object::Name(b"Circle".to_vec()));
                true
            }
            Shape::Line { a: p, b: q, .. } | Shape::Arrow { a: p, b: q, .. } => {
                d.set("Subtype", Object::Name(b"Line".to_vec()));
                d.set(
                    "L",
                    Object::Array(vec![
                        Object::Real(p.x),
                        Object::Real(p.y),
                        Object::Real(q.x),
                        Object::Real(q.y),
                    ]),
                );
                if matches!(shape, Shape::Arrow { .. }) {
                    d.set(
                        "LE",
                        Object::Array(vec![
                            Object::Name(b"None".to_vec()),
                            Object::Name(b"ClosedArrow".to_vec()),
                        ]),
                    );
                }
                true
            }
            Shape::Polyline { points, .. } => {
                d.set("Subtype", Object::Name(b"PolyLine".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
                true
            }
            Shape::Polygon { points, .. } => {
                d.set("Subtype", Object::Name(b"Polygon".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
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
                            Object::Real(mx0),
                            Object::Real(my0),
                            Object::Real(mx1),
                            Object::Real(my1),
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
                    Object::Real(cx - rw),
                    Object::Real(cy - rh),
                    Object::Real(cx + rw),
                    Object::Real(cy + rh),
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
                    Some((def, placed)) if placed.is_empty() => {
                        let _ = def;
                        false
                    }
                    Some((def, placed)) => {
                        // 多个子路径拼成一条折线（PDF 单个注解只表达一条轮廓）
                        let mut all: Vec<Pt> = Vec::new();
                        let mut any_closed = false;
                        let mut any_filled = false;
                        for (pts, closed, filled) in &placed {
                            all.extend(pts.iter().copied());
                            any_closed |= *closed;
                            any_filled |= *filled;
                        }
                        d.set(
                            "Subtype",
                            Object::Name(if any_closed {
                                b"Polygon".to_vec()
                            } else {
                                b"PolyLine".to_vec()
                            }),
                        );
                        d.set("Vertices", Object::Array(verts(&all)));
                        if any_filled {
                            d.set(
                                "IC",
                                Object::Array(vec![
                                    Object::Real(a.style.stroke[0] as f32 / 255.0),
                                    Object::Real(a.style.stroke[1] as f32 / 255.0),
                                    Object::Real(a.style.stroke[2] as f32 / 255.0),
                                ]),
                            );
                        }
                        let label = if def.name.is_empty() { id.as_str() } else { def.name.as_str() };
                        d.set("Contents", Object::string_literal(label));
                        true
                    }
                }
            }
            Shape::MeasureLen { points } => {
                d.set("Subtype", Object::Name(b"PolyLine".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
                d.set("Contents", Object::string_literal("长度测量"));
                true
            }
            Shape::MeasureArea { points, .. } => {
                d.set("Subtype", Object::Name(b"Polygon".to_vec()));
                d.set("Vertices", Object::Array(verts(points)));
                d.set("Contents", Object::string_literal("面积测量"));
                true
            }
            Shape::Dimension { a: p, b: q, .. } => {
                d.set("Subtype", Object::Name(b"Line".to_vec()));
                d.set(
                    "L",
                    Object::Array(vec![
                        Object::Real(p.x),
                        Object::Real(p.y),
                        Object::Real(q.x),
                        Object::Real(q.y),
                    ]),
                );
                d.set("Contents", Object::string_literal("尺寸标注"));
                true
            }
            Shape::Angle { a: p, b: q, c: r } => {
                // 两条边 = 顶点到两边上一点的折线
                d.set("Subtype", Object::Name(b"PolyLine".to_vec()));
                d.set("Vertices", Object::Array(verts(&[*p, *q, *r])));
                d.set("Contents", Object::string_literal("角度测量"));
                true
            }
            Shape::Radius { center, on } => {
                d.set("Subtype", Object::Name(b"Line".to_vec()));
                d.set(
                    "L",
                    Object::Array(vec![
                        Object::Real(center.x),
                        Object::Real(center.y),
                        Object::Real(on.x),
                        Object::Real(on.y),
                    ]),
                );
                d.set("Contents", Object::string_literal("半径测量"));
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
                let mut esc = String::new();
                for ch in text.chars() {
                    match ch {
                        '(' => esc.push_str("\\("),
                        ')' => esc.push_str("\\)"),
                        '\\' => esc.push_str("\\\\"),
                        _ => esc.push(ch),
                    }
                }
                let tw = line_width(text, size);
                ops.push_str("BT\n");
                ops.push_str(&format!("/Helv {size:.2} Tf\n{r:.3} {g:.3} {b:.3} rg\n"));
                ops.push_str(&format!("{:.2} {:.2} Td\n", -tw * 0.5, -size * 0.35));
                ops.push_str(&format!("({esc}) Tj\nET\nQ\n"));
                let form = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Form",
                        "BBox" => vec![
                            0.into(),
                            0.into(),
                            Object::Real(bw),
                            Object::Real(bh),
                        ],
                        "Resources" => dictionary! {
                            "Font" => dictionary! { "Helv" => font_ref.clone() },
                        },
                    },
                    ops.into_bytes(),
                );
                let form_id = doc.add_object(form);
                d.set("Subtype", Object::Name(b"Stamp".to_vec()));
                d.set("Contents", Object::string_literal(text.as_str()));
                d.set(
                    "Rect",
                    Object::Array(vec![
                        Object::Real(cx - bw * 0.5),
                        Object::Real(cy - bh * 0.5),
                        Object::Real(cx + bw * 0.5),
                        Object::Real(cy + bh * 0.5),
                    ]),
                );
                d.set("AP", dictionary! { "N" => Object::Reference(form_id) });
                true
            }
            Shape::Coord { .. } => {
                d.set("Subtype", Object::Name(b"FreeText".to_vec()));
                d.set("Contents", Object::string_literal("坐标标注"));
                d.set(
                    "DA",
                    Object::string_literal(format!(
                        "/Helv 10.000 Tf {:.3} {:.3} {:.3} rg",
                        a.style.stroke[0] as f32 / 255.0,
                        a.style.stroke[1] as f32 / 255.0,
                        a.style.stroke[2] as f32 / 255.0,
                    )),
                );
                d.set(
                    "DR",
                    dictionary! { "Font" => dictionary! { "Helv" => font_ref.clone() } },
                );
                true
            }
            Shape::Freehand { points } => {
                d.set("Subtype", Object::Name(b"Ink".to_vec()));
                d.set("InkList", Object::Array(vec![Object::Array(verts(points))]));
                true
            }
            Shape::Text { text, .. } | Shape::Label { text, .. } => {
                // 序号也要进 PDF：屏幕上看着是 ①、导出的 FreeText 里也得是 ①
                let shown = match nums.get(&a.id) {
                    Some(n) => format!("{}{}", seq.format.render(*n), text),
                    None => text.clone(),
                };
                d.set("Subtype", Object::Name(b"FreeText".to_vec()));
                d.set("Contents", Object::string_literal(shown.as_str()));
                // 下划线/自定义行距需生成外观流（FreeText 无此属性）；仅用到时生成，其余让阅读器排版。
                if a.style.text_underline || (a.style.line_spacing - 1.2).abs() > 0.01 {
                    if let Some(ap) = text_appearance(
                        &mut doc,
                        &shown,
                        a.style.font_size,
                        a.style.line_spacing,
                        a.style.text_underline,
                        a.style.stroke,
                        &rect,
                        font_ref.clone(),
                    ) {
                        d.set("AP", dictionary! { "N" => ap });
                    }
                }
                // 文字颜色/字号写进 DA
                d.set(
                    "DA",
                    Object::string_literal(format!(
                        "/Helv {:.3} Tf {:.3} {:.3} {:.3} rg",
                        a.style.font_size.max(4.0),
                        a.style.stroke[0] as f32 / 255.0,
                        a.style.stroke[1] as f32 / 255.0,
                        a.style.stroke[2] as f32 / 255.0,
                    )),
                );
                d.set(
                    "DR",
                    dictionary! { "Font" => dictionary! { "Helv" => font_ref.clone() } },
                );
                // FreeText 的 /C 是"底色"（便签）：有填充色才写
                if let Some(f) = a.style.fill {
                    d.set(
                        "C",
                        Object::Array(vec![
                            Object::Real(f[0] as f32 / 255.0),
                            Object::Real(f[1] as f32 / 255.0),
                            Object::Real(f[2] as f32 / 255.0),
                        ]),
                    );
                }
                // 边框：/BS 的宽度（颜色就是 DA/描边色，FreeText 没有单独的边框色）
                if a.style.text_frame {
                    d.set(
                        "BS",
                        dictionary! {
                            "S" => "S",
                            "W" => Object::Real(a.style.width.max(0.1)),
                        },
                    );
                }
                true
            }
        };

        if !placed {
            report.skipped += 1;
            continue;
        }

        let id = doc.add_object(Object::Dictionary(d));
        per_page
            .entry(page_no)
            .or_default()
            .push(Object::Reference(id));
        report.written += 1;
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
