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

use lopdf::{dictionary, Document, Object};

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
        let shape: &Shape = if a.rot != 0.0 {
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
            "Rect" => Object::Array(rect_of(shape)),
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
                d.set("DA", Object::string_literal("/Helv 12 Tf 0 0 0 rg"));
                d.set(
                    "DR",
                    dictionary! { "Font" => dictionary! { "Helv" => font_ref.clone() } },
                );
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
