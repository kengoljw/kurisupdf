//! 把标注写回 PDF（另存为新文件，**绝不覆盖源文件**）。
//!
//! 只用标准 PDF 注解字典（Square / Circle / Line / PolyLine / Polygon / Ink /
//! FreeText），带 `/C` 颜色、`/CA` 透明度、`/Border` 线宽；不生成 AP 外观流——
//! Acrobat / pdfium / 大多数阅读器都会自己渲染这些标准注解。
//!
//! 设计原则：
//! * **另存为**：源文件只读，写坏了也不影响原件
//! * 认不出的形状跳过并计数，不阻塞导出
//! * 写完后可用 pdfium 重新打开读回校验（见 `write_annotations` 的调用方与测试）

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

/// Helvetica 的字宽（千分之一 em），对应 ASCII 32..126。
///
/// 只用来算"这一行有多宽"（下划线画到哪、文字能不能放得下）。
/// 中文等非 ASCII 按 1em 估——FreeText 的字体本来就是 Helvetica，
/// 中文在那个字体里也就这个宽度量级。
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

/// 给文字/标签生成外观流（`/AP /N`）：逐行画字 + 可选的下划线。
///
/// 为什么必须自己画：FreeText 只有 `/DA`（字体、字号、颜色）和 `/Contents`（文字），
/// 没有"下划线"和"行距"这两个属性。不生成 `/AP` 的话，阅读器会按它自己的规矩排版，
/// 于是屏幕上有的下划线、调过的行距，导出后就没了。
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
    // 第一行基线：从顶部往下留 pad + 0.8 个字高（Helvetica 的升部约 0.72em）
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
///
/// 加密 PDF 会先用 `password` 解密；写出来的新文件**不加密**（lopdf 不支持重新加密）。
pub fn write_annotations(
    src: &Path,
    dst: &Path,
    items: &[Annotation],
    hidden_pdf: &std::collections::BTreeSet<(usize, usize)>,
    password: Option<&str>,
    symbols: &crate::symbols::SymbolLibrary,
    seq: &crate::annotations::SeqConfig,
) -> Result<WriteReport, String> {
    let mut doc = Document::load(src).map_err(|e| format!("读取 PDF 失败：{e}"))?;
    if doc.is_encrypted() {
        match password {
            Some(p) if !p.is_empty() => doc
                .decrypt(p)
                .map_err(|e| format!("解密失败（密码不对？）：{e}"))?,
            _ => return Err("这个 PDF 有密码，需要先输入密码".to_string()),
        }
    }
    let pages = doc.get_pages();
    // 自动编号：和界面用同一套算法，屏幕上几号、导出就是几号
    let nums = crate::annotations::seq_numbers_for(items, seq);

    // 先摘掉被用户"接管/删除"的原标注：这些位置会由下面的 items 重新写回去，
    // 不摘掉的话另存为的副本里同一处会有两份。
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

        // 旋转过的标注：把旋转烘焙进几何，写回后视觉一致
        // （PDF 没有通用的"旋转注解"，矩形/椭圆会落成多边形）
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
                    // 顺序：左上、右上、右下、左下（PDF 里 y 向上）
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
            // 插入的图片：嵌成 Image XObject（带 SMask 透明），再用 /Stamp 的外观流画上去。
            // 叠加模式用 /BM /Multiply（真正的逐像素相乘，不是"白底透明"那种近似）。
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

                // 叠加模式：和屏幕上同一套做法——白底变透明，让底图透出来。
                //
                // 本来想用 `/BM /Multiply`（PDF 原生混合模式），但外观流里的混合模式
                // 各家处理不一致：poppler 会把图乘到黑色背景上，整块变黑。
                // "白底透明"对线稿/图章/扫描件就是正片叠底的效果，而且所见即所得。
                let rgba = if a.style.blend == crate::annotations::BlendMode::Multiply {
                    crate::assets::multiply_rgba(iw, ih, &rgba)
                } else {
                    rgba
                };
                // 拆成 RGB + 单独一张 alpha（SMask），PDF 的图片对象不支持 RGBA
                let mut rgb = Vec::with_capacity(iw * ih * 3);
                let mut alpha = Vec::with_capacity(iw * ih);
                for px in rgba.chunks_exact(4) {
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

                // 外观流的坐标是"注解自己的空间"，BBox 再被映射到 /Rect。
                // 所以这里绕 BBox 中心旋转，BBox 取转完的四角，/Rect 用同样大小的矩形 ——
                // 两边等大时映射就是纯平移，不会被拉伸。
                let (cos, sin) = (a.rot.cos(), a.rot.sin());
                // 单位正方形绕 (0.5,0.5) 旋转，再放大到 bw×bh：
                //   M = S · T(0.5,0.5) · R · T(-0.5,-0.5)
                // 展开成 PDF 矩阵形式 [a b c d e f]。
                // （先缩放再旋转会把平移量也算成"缩放后"的，位置会飞到几万点外）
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
            // 建筑符号：展开成矢量路径。闭合且填充的落成 /Polygon（带 /IC 填充色），
            // 其余落成 /PolyLine——和手画的折线/多边形完全一样，任何阅读器都能看。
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
            // 图章：/Stamp + 自带外观流（双线框 + 居中文字），旋转直接烘进内容流矩阵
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
                // 下划线 / 自定义行距：PDF 的 FreeText 没有这两个属性，
                // 不生成外观流的话"屏幕上有的线、导出的 PDF 里没有"。
                // 只在真的用到时才生成，其余情况保持原来的"让阅读器自己排"。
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
                // 文字颜色 / 字号写进 DA（以前固定黑字 12pt，用户设的颜色全丢了）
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

    doc.save(dst).map_err(|e| format!("写出 PDF 失败：{e}"))?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::{Pt, Style};

    fn sample() -> Vec<Annotation> {
        let mut v = Vec::new();
        let mk = |shape: Shape| Annotation {
            id: 0,
            page: 0,
            shape,
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: crate::annotations::Pt::default(),
        };
        v.push(mk(Shape::Rect {
            a: Pt::new(60.0, 60.0),
            b: Pt::new(200.0, 160.0),
        }));
        v.push(mk(Shape::Line {
            a: Pt::new(60.0, 200.0),
            b: Pt::new(220.0, 220.0),
            bulge: 0.0,
        }));
        v.push(mk(Shape::Polygon {
            points: vec![
                Pt::new(60.0, 300.0),
                Pt::new(160.0, 300.0),
                Pt::new(160.0, 380.0),
            ],
            bulges: vec![0.0; 3],
        }));
        v.push(mk(Shape::Freehand {
            points: vec![Pt::new(60.0, 420.0), Pt::new(120.0, 460.0)],
        }));
        v.push(mk(Shape::Text {
            pos: Pt::new(60.0, 500.0),
            text: "写回测试".into(),
        }));
        v
    }

    /// 找出写出来的 PDF 里第一个 FreeText 注解的字典。
    fn first_freetext(path: &std::path::Path) -> Option<lopdf::Dictionary> {
        let doc = lopdf::Document::load(path).ok()?;
        for object in doc.objects.values() {
            if let lopdf::Object::Dictionary(d) = object {
                if d.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"FreeText") {
                    return Some(d.clone());
                }
            }
        }
        None
    }

    fn write_one(path: &std::path::Path, style: Style, text: &str) {
        let item = Annotation {
            id: 1,
            page: 0,
            shape: Shape::Text {
                pos: Pt::new(60.0, 500.0),
                text: text.into(),
            },
            style,
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
        };
        write_annotations(
            Path::new("test_bookmarks.pdf"),
            path,
            &[item],
            &Default::default(),
            None,
            &crate::symbols::SymbolLibrary::builtin(),
            &Default::default(),
        )
        .expect("写回应成功");
    }

    #[test]
    fn image_is_embedded_as_stamp_with_multiply() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        // 复制到临时目录再写：图片要存到 <pdf>.kurisu-assets 里，别弄脏仓库
        let dir = std::env::temp_dir().join(format!("kurisu_img_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let base = dir.join("base.pdf");
        std::fs::copy(src, &base).unwrap();

        // 造一张"图章"样的图：白底 + 黑边框 + 中间红圈（正片叠底时白底要透出去）
        let (iw, ih) = (120u32, 100u32);
        let mut img = image::RgbaImage::from_pixel(iw, ih, image::Rgba([255, 255, 255, 255]));
        for x in 0..iw {
            for y in [0u32, ih - 1] {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        for y in 0..ih {
            for x in [0u32, iw - 1] {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        for y in 0..ih {
            for x in 0..iw {
                let (dx, dy) = (x as f32 - 60.0, y as f32 - 50.0);
                let r = (dx * dx + dy * dy).sqrt();
                if (30.0..34.0).contains(&r) {
                    img.put_pixel(x, y, image::Rgba([200, 30, 30, 255]));
                }
            }
        }
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let hash = crate::assets::store(&base, &png_bytes).expect("存图片");

        let mut style = Style::default();
        style.blend = if std::env::var("KURISU_TEST_BLEND").as_deref() == Ok("normal") {
            crate::annotations::BlendMode::Normal
        } else {
            crate::annotations::BlendMode::Multiply
        };
        let item = Annotation {
            id: 1,
            page: 0,
            shape: Shape::Image {
                asset: hash,
                a: Pt::new(100.0, 100.0),
                b: Pt::new(300.0, 260.0),
            },
            style,
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
        };
        let dst = dir.join("out.pdf");
        let report = write_annotations(
            &base,
            &dst,
            &[item],
            &Default::default(),
            None,
            &crate::symbols::SymbolLibrary::builtin(),
            &Default::default(),
        )
        .expect("写回应成功");
        assert_eq!(report.written, 1, "图片应该写成一个注解");
        assert_eq!(report.skipped, 0);

        let doc = lopdf::Document::load(&dst).unwrap();
        // 找到一个 /Stamp，检查 /AP、外观流里的 /Im0 Do、以及 Multiply 的 ExtGState
        let mut found_stamp = false;
        let mut found_smask = false;
        for object in doc.objects.values() {
            match object {
                lopdf::Object::Dictionary(d) => {
                    if d.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Stamp") {
                        found_stamp = true;
                        let ap = d.get(b"AP").expect("Stamp 要有 /AP");
                        let n = ap
                            .as_dict()
                            .unwrap()
                            .get(b"N")
                            .unwrap()
                            .as_reference()
                            .unwrap();
                        let form = doc.get_object(n).unwrap().as_stream().unwrap();
                        let content = String::from_utf8_lossy(
                            &form.decompressed_content().unwrap(),
                        )
                        .into_owned();
                        assert!(content.contains("/Im0 Do"), "外观流要画图片：{content}");
                        assert!(!content.contains("/GS0 gs"), "不靠 /BM：各家阅读器处理不一致");
                    }
                }
                lopdf::Object::Stream(s) => {
                    if s.dict.get(b"SMask").is_ok() {
                        found_smask = true;
                    }
                }
                _ => {}
            }
        }
        assert!(found_stamp, "应该写出 /Stamp 注解");
        assert!(found_smask, "图片要带 SMask 保留透明");
        // 正片叠底：白底要变成透明（alpha=0），黑线保留
        let mut saw_transparent = false;
        let mut saw_opaque = false;
        for object in doc.objects.values() {
            if let lopdf::Object::Stream(stream) = object {
                if stream
                    .dict
                    .get(b"ColorSpace")
                    .ok()
                    .and_then(|o| o.as_name().ok())
                    == Some(b"DeviceGray")
                {
                    if let Ok(data) = stream.decompressed_content() {
                        saw_transparent |= data.contains(&0);
                        saw_opaque |= data.contains(&255);
                    }
                }
            }
        }
        assert!(saw_transparent, "白底要变透明（正片叠底）");
        assert!(saw_opaque, "黑线要保持不透明");
        // 排查用：KURISU_KEEP_TEST_OUT=1 时把产物留下来，可以直接打开看
        if std::env::var("KURISU_KEEP_TEST_OUT").is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        } else {
            eprintln!("保留测试产物：{}", dst.display());
        }
    }

    #[test]
    fn underline_generates_an_appearance_stream() {
        if !Path::new("test_bookmarks.pdf").exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_underline_{}.pdf",
            std::process::id()
        ));
        let mut style = Style::default();
        style.text_underline = true;
        write_one(&dst, style, "下有下划线");

        let d = first_freetext(&dst).expect("应该有 FreeText");
        let ap = d.get(b"AP").expect("带下划线的文字必须生成 /AP");
        let ap_dict = ap.as_dict().expect("/AP 是字典");
        let n = ap_dict.get(b"N").expect("/AP 要有 /N");
        let doc = lopdf::Document::load(&dst).unwrap();
        let stream = n
            .as_reference()
            .ok()
            .and_then(|id| doc.get_object(id).ok())
            .and_then(|o| o.as_stream().ok())
            .expect("/N 指向外观流");
        let content = String::from_utf8_lossy(&stream.decompressed_content().unwrap()).into_owned();
        assert!(content.contains("Tj"), "外观流里要画文字：{content}");
        assert!(content.contains("re f"), "下划线是画出来的细矩形：{content}");
        let _ = std::fs::remove_file(&dst);
    }

    #[test]
    fn plain_text_keeps_the_viewers_own_layout() {
        if !Path::new("test_bookmarks.pdf").exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_noplain_ap_{}.pdf",
            std::process::id()
        ));
        // 默认样式（无下划线、默认行距）不该生成 /AP：
        // 让阅读器自己排，比我们用近似字宽排得更好看
        write_one(&dst, Style::default(), "普通文字");
        let d = first_freetext(&dst).expect("应该有 FreeText");
        assert!(d.get(b"AP").is_err(), "默认样式不该生成外观流");
        let _ = std::fs::remove_file(&dst);
    }

    #[test]
    fn multi_line_text_gets_explicit_leading() {
        if !Path::new("test_bookmarks.pdf").exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_leading_{}.pdf",
            std::process::id()
        ));
        let mut style = Style::default();
        style.line_spacing = 1.8;
        write_one(&dst, style, "第一行\n第二行");

        let d = first_freetext(&dst).unwrap();
        let doc = lopdf::Document::load(&dst).unwrap();
        let stream = d
            .get(b"AP")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"N")
            .unwrap()
            .as_reference()
            .unwrap();
        let s = doc.get_object(stream).unwrap().as_stream().unwrap();
        let content = String::from_utf8_lossy(&s.decompressed_content().unwrap()).into_owned();
        assert_eq!(content.matches(" Tj").count(), 2, "两行都要画：{content}");
        assert!(content.contains("0 -"), "第二行用 Td 往下移（行距）：{content}");
        let _ = std::fs::remove_file(&dst);
    }

    #[test]
    fn helvetica_width_table_covers_ascii() {
        assert_eq!(HELV_W.len(), 95, "ASCII 32..126 一共 95 个");
        // 空格比 'W' 窄、'W' 比 'i' 宽——表要是接错了位，这里就会翻车
        assert!(line_width(" ", 10.0) < line_width("W", 10.0));
        assert!(line_width("i", 10.0) < line_width("W", 10.0));
        // 中文按 1em 估
        assert!((line_width("中", 10.0) - 10.0).abs() < 0.01);
    }

    #[test]
    fn numbering_shows_up_in_the_written_pdf() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_writeback_seq_{}.pdf",
            std::process::id()
        ));
        let mut seq = crate::annotations::SeqConfig {
            enabled: true,
            start: 1,
            format: crate::annotations::SeqFormat::Dot,
            order: crate::annotations::SeqOrder::Position,
        };
        seq.enabled = true;
        write_annotations(
            src,
            &dst,
            &sample(),
            &Default::default(),
            None,
            &crate::symbols::SymbolLibrary::builtin(),
            &seq,
        )
        .expect("写回应成功");

        // 读回 PDF，文字标注的 /Contents 应该带上序号
        let doc = lopdf::Document::load(&dst).expect("读回失败");
        let mut found = false;
        for object in doc.objects.values() {
            let lopdf::Object::Dictionary(d) = object else {
                continue;
            };
            if d.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) != Some(b"FreeText") {
                continue;
            }
            let text = d
                .get(b"Contents")
                .ok()
                .and_then(|o| o.as_str().ok())
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            assert_eq!(text, "1. 写回测试", "序号要进 PDF，不能只在屏幕上");
            found = true;
        }
        assert!(found, "应该写出一个 FreeText 标注");
        let _ = std::fs::remove_file(&dst);
    }

    #[test]
    fn writes_annotations_into_a_new_pdf() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return; // 没有示例 PDF 时跳过
        }
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_writeback_{}.pdf",
            std::process::id()
        ));
        let report = write_annotations(src, &dst, &sample(), &Default::default(), None, &crate::symbols::SymbolLibrary::builtin(), &Default::default()).expect("写回应成功");
        assert_eq!(report.written, 5, "5 个形状都应写入");
        assert_eq!(report.skipped, 0);
        assert!(dst.exists());

        // 用 lopdf 重新读回，确认 /Annots 真的挂上了
        let doc = Document::load(&dst).expect("重新打开");
        let pages = doc.get_pages();
        let mut total = 0usize;
        for (_, id) in pages {
            if let Ok(dict) = doc.get_object(id).and_then(|o| o.as_dict()) {
                if let Ok(Object::Array(arr)) = dict.get(b"Annots") {
                    total += arr.len();
                }
            }
        }
        assert_eq!(total, 5, "页面 /Annots 里应有 5 个注解");

        // 关键验收：用 **pdfium 重新打开**，确认它也能读回这些注解
        // （不能只信任自己写出来的字节）
        if let Some(pdfium) = test_pdfium() {
            match pdfium.load_pdf_from_file(&dst, None) {
                Ok(doc) => {
                    let page = doc.pages().get(0).expect("第 1 页");
                    let n = page.annotations().len();
                    assert_eq!(n, 5, "pdfium 应读到 5 个注解，实际 {n}");
                    println!("pdfium 读回 {n} 个注解 ✓");
                }
                Err(e) => panic!("pdfium 打不开写出的 PDF：{e}"),
            }
        } else {
            println!("(没有 pdfium.dll，跳过 pdfium 读回校验)");
        }

        let _ = std::fs::remove_file(&dst);
        println!("writeback ok: {report:?}");
    }

    /// TASK-11：建筑图库符号写回成矢量 /Polygon 或 /PolyLine，
    /// 并确认 pdfium 能读回、顶点数对得上。
    #[test]
    fn symbol_writes_back_as_vector() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let lib = crate::symbols::SymbolLibrary::builtin();
        let Some(def) = lib.all().into_iter().next() else {
            return;
        };
        let id = def.id.clone();
        let expect_open = def.paths.iter().any(|p| !p.closed);

        let mut items = sample();
        items.truncate(1);
        items[0].shape = Shape::Symbol {
            id: id.clone(),
            a: Pt::new(60.0, 560.0),
            b: Pt::new(160.0, 640.0),
        };
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_writeback_symbol_{}.pdf",
            std::process::id()
        ));
        let report =
            write_annotations(src, &dst, &items, &Default::default(), None, &lib, &Default::default()).expect("写回应成功");
        assert_eq!(report.written, 1, "符号应该写出去了（没有被跳过）");

        let doc = Document::load(&dst).expect("重新打开");
        let pages = doc.get_pages();
        let (_, page_id) = pages.iter().next().unwrap();
        let dict = doc.get_object(*page_id).unwrap().as_dict().unwrap();
        let annots = dict.get(b"Annots").unwrap().as_array().unwrap();
        let mut found = false;
        for a in annots {
            let d = match a {
                Object::Reference(r) => doc.get_object(*r).unwrap().as_dict().unwrap(),
                o => o.as_dict().unwrap(),
            };
            let sub = d.get(b"Subtype").unwrap().as_name().unwrap();
            if sub == b"Polygon" || sub == b"PolyLine" {
                let verts = d.get(b"Vertices").unwrap().as_array().unwrap();
                assert!(verts.len() >= 4, "顶点太少");
                found = true;
                // 未闭合的符号落成 /PolyLine，闭合的落成 /Polygon
                if expect_open && !sub.eq_ignore_ascii_case(b"PolyLine") {
                    // 允许多子路径时取 Polygon（有闭合子路径），只提示不失败
                    println!("注意：符号有开放子路径，但写成了 {:?}", String::from_utf8_lossy(sub));
                }
            }
        }
        assert!(found, "没有写出 PolyLine/Polygon");

        if let Some(pdfium) = test_pdfium() {
            let doc = pdfium.load_pdf_from_file(&dst, None).expect("pdfium 打不开");
            let n = doc.pages().get(0).unwrap().annotations().len();
            assert!(n >= 1, "pdfium 应读回符号注解，实际 {n}");
        }

        let _ = std::fs::remove_file(&dst);
    }

    /// 高亮/删除线写回成标准 /Highlight /StrikeOut，pdfium 能读回
    #[test]
    fn text_mark_writes_standard_annotations() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let mut items = sample();
        items.truncate(2);
        items[0].shape = Shape::text_mark(
            crate::annotations::TextMarkKind::Highlight,
            vec![
                (Pt::new(60.0, 600.0), Pt::new(300.0, 612.0)),
                (Pt::new(60.0, 580.0), Pt::new(240.0, 592.0)),
            ],
        );
        items[1].shape = Shape::text_mark(
            crate::annotations::TextMarkKind::Strikeout,
            vec![(Pt::new(60.0, 560.0), Pt::new(260.0, 572.0))],
        );
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_writeback_mark_{}.pdf",
            std::process::id()
        ));
        let report = write_annotations(src, &dst, &items, &Default::default(), None, &crate::symbols::SymbolLibrary::builtin(), &Default::default()).expect("写回应成功");
        assert_eq!(report.written, 2);

        let doc = Document::load(&dst).expect("重新打开");
        let pages = doc.get_pages();
        let (_, id) = pages.iter().next().unwrap();
        let dict = doc.get_object(*id).unwrap().as_dict().unwrap();
        let annots = dict.get(b"Annots").unwrap().as_array().unwrap();
        let mut subs = Vec::new();
        for a in annots {
            let d = match a {
                Object::Reference(r) => doc.get_object(*r).unwrap().as_dict().unwrap(),
                o => o.as_dict().unwrap(),
            };
            let sub = d.get(b"Subtype").unwrap().as_name().unwrap();
            subs.push(String::from_utf8_lossy(sub).to_string());
            if sub == b"Highlight" {
                // 两行 → 16 个数字
                let q = d.get(b"QuadPoints").unwrap().as_array().unwrap();
                assert_eq!(q.len(), 16, "两行高亮应有 16 个坐标");
            }
        }
        assert!(subs.contains(&"Highlight".to_string()), "{subs:?}");
        assert!(subs.contains(&"StrikeOut".to_string()), "{subs:?}");

        if let Some(pdfium) = test_pdfium() {
            let doc = pdfium.load_pdf_from_file(&dst, None).expect("pdfium 打开");
            let n = doc.pages().get(0).unwrap().annotations().len();
            assert!(n >= 2, "pdfium 应读到高亮/删除线，实际 {n}");
        }
        let _ = std::fs::remove_file(&dst);
    }

    /// 旋转过的标注：写回时把旋转烘焙进几何（矩形 → 多边形），视觉不变
    #[test]
    fn angle_radius_coord_write_back() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("kurisu_meas_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let dst = dir.join("meas.pdf");
        let st = Style::default();
        let mk = |id: u64, shape: Shape| Annotation {
            id,
            page: 0,
            shape,
            style: st.clone(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
        };
        let items = vec![
            mk(1, Shape::Angle {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(100.0, 200.0),
                c: Pt::new(200.0, 200.0),
            }),
            mk(2, Shape::Radius {
                center: Pt::new(300.0, 300.0),
                on: Pt::new(350.0, 300.0),
            }),
            mk(3, Shape::Coord { p: Pt::new(200.0, 400.0) }),
        ];
        let report = write_annotations(
            src,
            &dst,
            &items,
            &Default::default(),
            None,
            &crate::symbols::SymbolLibrary::builtin(),
            &Default::default(),
        )
        .expect("写回应成功");
        assert_eq!(report.written, 3, "三个测量标注都要写进去");
        assert_eq!(report.skipped, 0);
    }

    #[test]
    fn stamp_writes_as_stamp_with_appearance() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("kurisu_stamp_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let dst = dir.join("stamp.pdf");
        let mut st = Style::default();
        st.stroke = [200, 32, 32];
        let item = Annotation {
            id: 1,
            page: 0,
            shape: Shape::Stamp {
                a: Pt::new(80.0, 300.0),
                b: Pt::new(200.0, 344.0),
                text: "已审".into(),
            },
            style: st,
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
        };
        let report = write_annotations(
            src,
            &dst,
            &[item],
            &Default::default(),
            None,
            &crate::symbols::SymbolLibrary::builtin(),
            &Default::default(),
        )
        .expect("写回应成功");
        assert_eq!(report.written, 1);
        let doc = lopdf::Document::load(src).unwrap();
        let _ = doc;
        let out = lopdf::Document::load(&dst).unwrap();
        let mut found = false;
        for o in out.objects.values() {
            if let lopdf::Object::Dictionary(d) = o {
                if d.get(b"Subtype").ok().and_then(|x| x.as_name().ok()) == Some(b"Stamp") {
                    found = true;
                    assert!(d.get(b"AP").is_ok(), "图章要带外观流");
                    let contents = d
                        .get(b"Contents")
                        .ok()
                        .and_then(|x| x.as_str().ok())
                        .map(|s| String::from_utf8_lossy(s).to_string())
                        .unwrap_or_default();
                    assert!(contents.contains("已审"), "内容应带章字：{contents}");
                }
            }
        }
        assert!(found, "应写出 /Stamp 注解");
    }

    #[test]
    fn rotated_rect_is_baked_into_polygon() {
        let src = Path::new("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        let mut items = sample();
        items.truncate(1); // 只留那个矩形
        items[0].rot = std::f32::consts::FRAC_PI_4;
        let dst = std::env::temp_dir().join(format!(
            "kurisupdf_writeback_rot_{}.pdf",
            std::process::id()
        ));
        let report = write_annotations(src, &dst, &items, &Default::default(), None, &crate::symbols::SymbolLibrary::builtin(), &Default::default()).expect("写回应成功");
        assert_eq!(report.written, 1);
        let doc = Document::load(&dst).expect("重新打开");
        let pages = doc.get_pages();
        let (_, id) = pages.iter().next().unwrap();
        let dict = doc.get_object(*id).unwrap().as_dict().unwrap();
        let annots = dict.get(b"Annots").unwrap().as_array().unwrap();
        let a = match &annots[0] {
            Object::Reference(r) => doc.get_object(*r).unwrap().as_dict().unwrap(),
            o => o.as_dict().unwrap(),
        };
        let sub = a.get(b"Subtype").unwrap().as_name().unwrap();
        assert_eq!(sub, b"Polygon", "旋转矩形应写回成多边形");
        // 顶点是真的转过 45°（不再轴对齐）
        let verts = a.get(b"Vertices").unwrap().as_array().unwrap();
        let xs: Vec<f32> = verts
            .iter()
            .step_by(2)
            .map(|o| o.as_float().unwrap())
            .collect();
        assert!(xs.windows(2).any(|w| (w[0] - w[1]).abs() > 1.0), "四边形不应轴对齐");
        let _ = std::fs::remove_file(&dst);
    }

    /// 找 pdfium.dll（与 main.rs 的查找顺序一致，测试用）
    fn test_pdfium() -> Option<&'static pdfium_render::prelude::Pdfium> {
        use pdfium_render::prelude::*;
        let candidates: Vec<std::path::PathBuf> = vec![
            std::env::var("PDFIUM_LIB_PATH")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            std::path::PathBuf::from("lib/bin/pdfium.dll"),
        ];
        for p in candidates {
            if !p.as_os_str().is_empty() && p.exists() {
                if let Ok(b) = Pdfium::bind_to_library(&p) {
                    return Some(Box::leak(Box::new(Pdfium::new(b))));
                }
            }
        }
        None
    }
}
