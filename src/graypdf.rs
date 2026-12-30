//! 底图转灰度：改写内容流颜色算子与位图颜色空间为灰阶，另存为新文件；不栅格化以保矢量缩放。
//! 认不出的颜色空间、渐变、标注、16 位/JPEG 位图原样保留并计入报告；亮度口径 Rec.601。

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::HashSet;
use std::path::Path;

/// 转换结果：界面据此告诉用户"转了多少、跳过了多少"。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub pages: usize,
    /// 改写的颜色算子数（`rg`→`g` 之类）
    pub color_ops: usize,
    /// 转换过的位图数
    pub images: usize,
    /// 没转的位图（索引色/JPEG/16 位深/认不出）
    pub images_skipped: usize,
    /// 遇到的渐变（`sh` 运算是另说的，这里是 ShadingType 图案）
    pub shadings_skipped: usize,
}

impl Report {
    /// 一句话摘要。
    pub fn summary(&self) -> String {
        let mut s = format!("{} 页，改颜色 {} 处", self.pages, self.color_ops);
        if self.images > 0 {
            s.push_str(&format!("，位图 {} 张", self.images));
        }
        let mut skipped = Vec::new();
        if self.images_skipped > 0 {
            skipped.push(format!("{} 张位图", self.images_skipped));
        }
        if self.shadings_skipped > 0 {
            skipped.push(format!("{} 处渐变", self.shadings_skipped));
        }
        if !skipped.is_empty() {
            s.push_str(&format!("（{}保持原色）", skipped.join("、")));
        }
        s
    }
}

/// 把 `src` 转成灰度写到 `dst`。加密文件要传密码。
pub fn gray_file(src: &Path, dst: &Path, password: Option<&str>) -> Result<Report, String> {
    let mut doc = crate::pdfedit::load_with_password(src, password)?;
    let report = gray_document(&mut doc)?;
    crate::pdfedit::save(&mut doc, dst)?;
    Ok(report)
}

/// 就地把整份文档的内容改成灰阶（不动标注）。
pub fn gray_document(doc: &mut Document) -> Result<Report, String> {
    let pages = doc.get_pages();
    let mut report = Report {
        pages: pages.len(),
        ..Default::default()
    };
    // 同一份 Form/图片可能被多页共用：只处理一次，避免重复计数和重复转换
    let mut done: HashSet<ObjectId> = HashSet::new();

    for (_num, page_id) in pages {
        let content_ids = doc.get_page_contents(page_id);
        for id in content_ids {
            gray_content_stream(doc, id, &mut report, &mut done)?;
        }
        let res = doc
            .get_object(page_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"Resources").ok())
            .and_then(|o| resolve(doc, o))
            .and_then(|o| o.as_dict().ok())
            .cloned();
        if let Some(res) = res {
            gray_resources(doc, &res, &mut report, &mut done)?;
        }
    }
    Ok(report)
}

/// 取一个对象，遇到引用就解开（只解一层：PDF 里资源很少多级套）。
fn resolve<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Object> {
    match obj {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

/// 重写一条内容流：颜色算子换成灰阶。
fn gray_content_stream(
    doc: &mut Document,
    id: ObjectId,
    report: &mut Report,
    done: &mut HashSet<ObjectId>,
) -> Result<(), String> {
    if !done.insert(id) {
        return Ok(());
    }
    let content = {
        let Ok(object) = doc.get_object(id) else {
            return Ok(());
        };
        let Ok(stream) = object.as_stream() else {
            return Ok(());
        };
        // 必须先解过滤器再解析内容流（lopdf 的 decode_content 只解析当前裸 content，不会解 FlateDecode）。
        // 解不开（加密/怪异编码）就跳过：宁可少转，也不把页面弄坏
        let data = match stream.decompressed_content() {
            Ok(d) => d,
            Err(_) => return Ok(()),
        };
        match Content::decode(&data) {
            Ok(c) => c,
            Err(_) => return Ok(()),
        }
    };

    let mut changed = false;
    let mut ops: Vec<Operation> = Vec::with_capacity(content.operations.len());
    for op in content.operations {
        match gray_operator(&op) {
            Some(new_op) => {
                report.color_ops += 1;
                changed = true;
                ops.push(new_op);
            }
            None => ops.push(op),
        }
    }
    if !changed {
        return Ok(());
    }
    let encoded = Content { operations: ops }.encode().map_err(|e| format!("重写内容流失败：{e}"))?;
    if let Ok(object) = doc.get_object_mut(id) {
        if let Ok(stream) = object.as_stream_mut() {
            // 先清掉旧 Filter/DecodeParms，否则新写进去的明文会被当成仍用旧 Flate 流
            stream.set_plain_content(encoded);
            // 统一压一遍，避免灰度化后文件变大
            let _ = stream.compress();
        }
    }
    Ok(())
}

/// 单个算子：是颜色就换成等亮度的灰阶算子，否则返回 `None`。
fn gray_operator(op: &Operation) -> Option<Operation> {
    let nums: Option<Vec<f32>> = op
        .operands
        .iter()
        .map(|o| match o {
            Object::Real(v) => Some(*v as f32),
            Object::Integer(v) => Some(*v as f32),
            _ => None,
        })
        .collect();
    let make = |name: &str, v: f32| {
        Some(Operation::new(
            name,
            vec![Object::from((v.clamp(0.0, 1.0) * 10000.0).round() / 10000.0)],
        ))
    };
    match op.operator.as_str() {
        "rg" | "RG" if op.operands.len() == 3 => {
            let n = nums?;
            let y = luma(n[0], n[1], n[2]);
            make(if op.operator == "rg" { "g" } else { "G" }, y)
        }
        "k" | "K" if op.operands.len() == 4 => {
            let n = nums?;
            let (r, g, b) = cmyk_to_rgb(n[0], n[1], n[2], n[3]);
            let y = luma(r, g, b);
            make(if op.operator == "k" { "g" } else { "G" }, y)
        }
        // 当前颜色空间下的分量：3/4 个数字说明是 RGB/CMYK
        "sc" | "scn" | "SC" | "SCN" => {
            let n = nums?;
            let (r, g, b) = match n.len() {
                3 => (n[0], n[1], n[2]),
                4 => cmyk_to_rgb(n[0], n[1], n[2], n[3]),
                // 1 个分量本来就是灰；带名字的是图案色，不碰
                _ => return None,
            };
            let y = luma(r, g, b);
            make(if op.operator.chars().next() == Some('s') { "g" } else { "G" }, y)
        }
        _ => None,
    }
}

fn luma(r: f32, g: f32, b: f32) -> f32 {
    (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0)
}

/// CMYK → RGB（PDF 里这些分量都是 0..1 的浓度）。
fn cmyk_to_rgb(c: f32, m: f32, y: f32, k: f32) -> (f32, f32, f32) {
    ((1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k))
}

/// 走一遍资源字典：Form 递归、Image 转灰、图案只记数。
fn gray_resources(
    doc: &mut Document,
    res: &Dictionary,
    report: &mut Report,
    done: &mut HashSet<ObjectId>,
) -> Result<(), String> {
    // 图案里的 Shading 会把颜色重新"上"回去，这里不动，只记录
    if let Some(patterns) = res.get(b"Pattern").ok().and_then(|o| resolve(doc, o)) {
        if let Ok(d) = patterns.as_dict() {
            report.shadings_skipped += d.len();
        }
    }

    let Some(xobjects) = res
        .get(b"XObject")
        .ok()
        .and_then(|o| resolve(doc, o))
        .and_then(|o| o.as_dict().ok())
        .cloned()
    else {
        return Ok(());
    };

    for (_name, value) in xobjects.iter() {
        let Object::Reference(id) = value else {
            continue;
        };
        let kind = doc
            .get_object(*id)
            .ok()
            .and_then(|o| o.as_stream().ok())
            .and_then(|s| s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()))
            .map(|n| n.to_vec());
        match kind.as_deref() {
            // 表单：里面有自己的一份内容流，也可能有颜色。
            // 注意：已处理判断交给 gray_content_stream 自己插入 done，这里不能先 insert，
            // 否则紧接着 gray_content_stream 会把它当成“已处理”直接跳过（整份图纸的颜色都在表单里）。
            Some(b"Form") => {
                if done.contains(id) {
                    continue;
                }
                let sub = doc
                    .get_object(*id)
                    .ok()
                    .and_then(|o| o.as_stream().ok())
                    .and_then(|s| s.dict.get(b"Resources").ok().and_then(|o| resolve(doc, o)))
                    .and_then(|o| o.as_dict().ok())
                    .cloned();
                gray_content_stream(doc, *id, report, done)?;
                if let Some(sub) = sub {
                    gray_resources(doc, &sub, report, done)?;
                }
            }
            Some(b"Image") => {
                if done.insert(*id) {
                    if gray_image(doc, *id) {
                        report.images += 1;
                    } else {
                        report.images_skipped += 1;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// 把一张位图转成灰阶。转不了（认不出/压缩格式特殊/位深不是 8）就原样留着。
fn gray_image(doc: &mut Document, id: ObjectId) -> bool {
    let Ok(object) = doc.get_object(id) else {
        return false;
    };
    let Ok(stream) = object.as_stream() else {
        return false;
    };
    let dict = &stream.dict;

    // 1-bit 蒙版（/ImageMask true）本来就是黑白的
    if dict.get(b"ImageMask").ok().and_then(|o| o.as_bool().ok()) == Some(true) {
        return false;
    }
    // 位深：只处理 8 位
    let bpc = dict
        .get(b"BitsPerComponent")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(8);
    if bpc != 8 {
        return false;
    }
    // 颜色空间：只认 DeviceRGB / DeviceCMYK / ICCBased(N=3|4) / CalRGB
    let components = match color_components(doc, dict) {
        Some(n) if n == 3 || n == 4 => n,
        _ => return false,
    };
    // 有 /Decode 数组的话，各分量排布可能被改过，判断不了就不动
    if dict.get(b"Decode").is_ok() {
        return false;
    }
    let (w, h) = (
        dict.get(b"Width").ok().and_then(|o| o.as_i64().ok()).unwrap_or(0),
        dict.get(b"Height").ok().and_then(|o| o.as_i64().ok()).unwrap_or(0),
    );
    if w <= 0 || h <= 0 {
        return false;
    }
    let pixels = (w as usize) * (h as usize);

    // JPEG（DCTDecode）：解出像素取亮度，重编码为单通道灰度 JPEG，并保持 DCTDecode。
    if stream_has_dct(dict) {
        let raw = stream.content.clone();
        let Ok(img) = image::load_from_memory(&raw) else {
            return false;
        };
        let gray = img.to_luma8();
        if gray.dimensions() != (w as u32, h as u32) {
            return false;
        }
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        if enc.encode_image(&gray).is_err() {
            return false;
        }
        if let Ok(object) = doc.get_object_mut(id) {
            if let Ok(stream) = object.as_stream_mut() {
                stream.dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
                stream.dict.set("BitsPerComponent", Object::Integer(8));
                stream.set_plain_content(out);
                stream.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
                return true;
            }
        }
        return false;
    }

    let data = match stream.decompressed_content() {
        Ok(d) => d,
        Err(_) => return false,
    };
    if data.len() < pixels * components {
        return false;
    }

    // 逐像素取亮度；predictor 已在 decompress 里解掉，这里按无行尾补齐处理。
    let mut out = Vec::with_capacity(pixels);
    for i in 0..pixels {
        let p = &data[i * components..i * components + components];
        let y = if components == 3 {
            (299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32) / 1000
        } else {
            // CMYK 存的是浓度，换算到 0..255
            let c = p[0] as u32;
            let m = p[1] as u32;
            let y_ = p[2] as u32;
            let k = p[3] as u32;
            let r = (255 - c) * (255 - k) / 255;
            let g = (255 - m) * (255 - k) / 255;
            let b = (255 - y_) * (255 - k) / 255;
            (299 * r + 587 * g + 114 * b) / 1000
        };
        out.push(y.min(255) as u8);
    }

    if let Ok(object) = doc.get_object_mut(id) {
        if let Ok(stream) = object.as_stream_mut() {
            // 换颜色空间 + 单通道数据；SMask 原样保留
            stream.dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
            stream.dict.set("BitsPerComponent", Object::Integer(8));
            stream.set_plain_content(out);
            let _ = stream.compress();
            return true;
        }
    }
    false
}

/// 图片流的 /Filter 是否含 DCTDecode（JPEG）。
fn stream_has_dct(dict: &Dictionary) -> bool {
    let Ok(filter) = dict.get(b"Filter") else {
        return false;
    };
    match filter {
        Object::Name(n) => n == b"DCTDecode",
        Object::Array(a) => a.iter().any(|o| {
            o.as_name().map(|n| n == b"DCTDecode").unwrap_or(false)
        }),
        _ => false,
    }
}

/// 这张位图每个像素几个分量（认不出返回 None）。
fn color_components(doc: &Document, dict: &Dictionary) -> Option<usize> {
    let cs = dict.get(b"ColorSpace").ok()?;
    let resolved = resolve(doc, cs)?;
    match resolved {
        Object::Name(name) => match name.as_slice() {
            b"DeviceRGB" | b"CalRGB" | b"RGB" => Some(3),
            b"DeviceCMYK" | b"CMYK" => Some(4),
            b"DeviceGray" | b"CalGray" | b"G" => Some(1),
            // Indexed / Separation / DeviceN / Pattern：不认
            _ => None,
        },
        Object::Array(items) => {
            let head = items.first()?.as_name().ok()?;
            match head {
                // [/ICCBased <stream>]：分量数在 ICC 流的 /N 里
                b"ICCBased" => {
                    let icc = items.get(1)?;
                    let s = resolve(doc, icc)?.as_stream().ok()?;
                    s.dict.get(b"N").ok()?.as_i64().ok().map(|n| n as usize)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// 统计内容流里的颜色算子数量（不解码页面，自测/排障用）。
pub fn count_color_ops(doc: &Document) -> (usize, usize) {
    let (mut color, mut gray) = (0usize, 0usize);
    for (_num, page_id) in doc.get_pages() {
        for id in doc.get_page_contents(page_id) {
            let Ok(stream) = doc.get_object(id).and_then(|o| o.as_stream()) else {
                continue;
            };
            let Ok(data) = stream.decompressed_content() else {
                continue;
            };
            let Ok(content) = Content::decode(&data) else {
                continue;
            };
            for op in content.operations {
                match op.operator.as_str() {
                    "rg" | "RG" | "k" | "K" => color += 1,
                    "sc" | "scn" | "SC" | "SCN" if op.operands.len() >= 3 => color += 1,
                    "g" | "G" => gray += 1,
                    _ => {}
                }
            }
        }
    }
    (color, gray)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Document, Object, Stream};

    /// 造一份"一眼能看出颜色"的测试 PDF：一个红方块、一个蓝色描边、一行 CMYK 填充。
    fn color_pdf() -> Document {
        let mut doc = Document::with_version("1.5");
        let content = b"1 0 0 rg 10 10 100 100 re f\n\
                        0 0 1 RG 2 w 10 200 m 200 200 l S\n\
                        0.1 0.9 0.2 0 k 20 300 80 40 re f\n"
            .to_vec();
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => Object::Reference(content_id),
            "Resources" => dictionary! {},
        });
        let pages_id = doc.add_object(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        });
        doc.get_object_mut(page_id)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("Parent", Object::Reference(pages_id));
        let cat = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        });
        doc.trailer.set("Root", Object::Reference(cat));
        doc
    }

    fn ops_of(doc: &Document, page: u32) -> Vec<Operation> {
        let page_id = doc.get_pages()[&page];
        let id = doc.get_page_contents(page_id)[0];
        let stream = doc.get_object(id).unwrap().as_stream().unwrap();
        Content::decode(&stream.decompressed_content().unwrap())
            .unwrap()
            .operations
    }

    fn num(o: &Object) -> f32 {
        match o {
            Object::Real(v) => *v as f32,
            Object::Integer(v) => *v as f32,
            _ => panic!("不是数字：{o:?}"),
        }
    }

    #[test]
    fn gray_operator_turns_rgb_into_luma() {
        let red = gray_operator(&Operation::new(
            "rg",
            vec![1.into(), 0.into(), 0.into()],
        ))
        .unwrap();
        assert_eq!(red.operator, "g");
        assert!((num(&red.operands[0]) - 0.299).abs() < 1e-3);

        let green = gray_operator(&Operation::new(
            "RG",
            vec![0.into(), 1.into(), 0.into()],
        ))
        .unwrap();
        assert_eq!(green.operator, "G");
        assert!((num(&green.operands[0]) - 0.587).abs() < 1e-3);
    }

    #[test]
    fn gray_operator_converts_cmyk() {
        let white = gray_operator(&Operation::new(
            "k",
            vec![0.into(), 0.into(), 0.into(), 0.into()],
        ))
        .unwrap();
        assert!((num(&white.operands[0]) - 1.0).abs() < 1e-3);
        let black = gray_operator(&Operation::new(
            "k",
            vec![0.into(), 0.into(), 0.into(), 1.into()],
        ))
        .unwrap();
        assert!((num(&black.operands[0])).abs() < 1e-3);
    }

    #[test]
    fn gray_operator_leaves_other_ops_alone() {
        assert!(gray_operator(&Operation::new("g", vec![0.5.into()])).is_none());
        assert!(gray_operator(&Operation::new("m", vec![0.into(), 0.into()])).is_none());
        assert!(gray_operator(&Operation::new(
            "scn",
            vec![Object::Name(b"P1".to_vec())]
        ))
        .is_none());
        assert!(gray_operator(&Operation::new("sc", vec![0.3.into()])).is_none());
    }

    #[test]
    fn gray_document_rewrites_all_pages() {
        let mut doc = color_pdf();
        let (before, _) = count_color_ops(&doc);
        assert_eq!(before, 3, "测试文件应该有 3 个彩色算子");

        let report = gray_document(&mut doc).unwrap();
        assert_eq!(report.pages, 1);
        assert_eq!(report.color_ops, 3);

        let ops = ops_of(&doc, 1);
        assert!(ops.iter().all(|o| !matches!(o.operator.as_str(), "rg" | "RG" | "k" | "K")));
        assert_eq!(ops.iter().filter(|o| o.operator == "g").count(), 2);
        assert_eq!(ops.iter().filter(|o| o.operator == "G").count(), 1);
        assert!(ops.iter().any(|o| o.operator == "re"));
        assert!(ops.iter().any(|o| o.operator == "m"));
        assert_eq!(count_color_ops(&doc).0, 0);
    }

    /// 真实图纸常见结构：颜色在 Flate 压缩的 Form XObject 内容流里，
    /// 旧实现既没先解压缩、又先把 Form 记进 done 导致内容流被跳过。
    #[test]
    fn compressed_form_colors_are_grayed() {
        let mut doc = Document::with_version("1.5");
        let mut body = Vec::new();
        for _ in 0..100 {
            body.extend_from_slice(
                b"0.9843137 0.1921569 0.2705882 sc 0 0 10 10 re f\n",
            );
        }
        let mut form = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                "Resources" => dictionary! {},
            },
            body,
        );
        form.compress().unwrap();
        assert_eq!(form.dict.get(b"Filter").unwrap().as_name().unwrap(), b"FlateDecode");
        let form_id = doc.add_object(form);
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"q /Fm1 Do Q".to_vec(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => Object::Reference(content_id),
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Fm1" => Object::Reference(form_id) },
            },
        });
        let pages_id = doc.add_object(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        });
        doc.get_object_mut(page_id)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("Parent", Object::Reference(pages_id));
        let cat = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        });
        doc.trailer.set("Root", Object::Reference(cat));

        let report = gray_document(&mut doc).unwrap();
        assert_eq!(report.color_ops, 100, "压缩 Form 里的彩色算子应被计数并改写");
        let stream = doc.get_object(form_id).unwrap().as_stream().unwrap();
        let data = stream.decompressed_content().unwrap();
        let text = String::from_utf8_lossy(&data);
        assert!(!text.contains(" sc"), "Form 内容流里不应再留三通道 sc：{text}");
        assert!(
            text.split_whitespace().any(|t| t == "g"),
            "应改写成灰度 g：{text}"
        );
    }

    #[test]
    fn gray_image_becomes_device_gray() {
        let mut doc = Document::with_version("1.5");
        let mut img = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 2,
                "Height" => 1,
                "BitsPerComponent" => 8,
                "ColorSpace" => "DeviceRGB",
            },
            vec![255, 0, 0, 0, 255, 0],
        );
        img.compress().unwrap();
        let img_id = doc.add_object(img);
        let content_id = doc.add_object(Stream::new(Dictionary::new(), b"q 2 0 0 1 0 0 cm /Im0 Do Q".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => Object::Reference(content_id),
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im0" => Object::Reference(img_id) },
            },
        });
        let pages_id = doc.add_object(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        });
        doc.get_object_mut(page_id)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("Parent", Object::Reference(pages_id));
        let cat = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        });
        doc.trailer.set("Root", Object::Reference(cat));

        let report = gray_document(&mut doc).unwrap();
        assert_eq!(report.images, 1);
        let s = doc.get_object(img_id).unwrap().as_stream().unwrap();
        assert_eq!(
            s.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
            b"DeviceGray"
        );
        let data = s.decompressed_content().unwrap();
        assert_eq!(data, vec![76, 149], "红→76，绿→149（Rec.601）");
    }
}
