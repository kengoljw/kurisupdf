//! PDF 页面级编辑：插入/提取/删除/旋转/合并页面，另存为新文件；不碰原始文件。
//! 页面树拍平为扁平 /Kids；跨文档复制深拷贝可达对象图，/Parent 不复制，由 `rewrite_page_tree` 补上。

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::HashMap;
use std::path::Path;

/// 页面操作的统一错误类型（字符串即可，界面直接显示）。
pub type Res<T> = Result<T, String>;

fn err<E: std::fmt::Display>(what: &str, e: E) -> String {
    format!("{what}：{e}")
}

pub fn load(path: &Path) -> Res<Document> {
    Document::load(path).map_err(|e| err("读取 PDF 失败", e))
}

/// 这个 PDF 是不是加密的（读不动也当"不是"，交给后面报错）。
pub fn is_encrypted(path: &Path) -> bool {
    Document::load(path).map(|d| d.is_encrypted()).unwrap_or(false)
}

/// 快速判断"可能是加密 PDF"：只扫文件尾部 64KB 找 `/Encrypt`（不整份解析）。
/// 返回 false 也可能其实是加密的，调用方仍需用打不开的事实兜底。
pub fn looks_encrypted(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    const TAIL: u64 = 64 * 1024;
    if len > TAIL {
        let _ = f.seek(SeekFrom::Start(len - TAIL));
    }
    let mut buf = Vec::with_capacity(TAIL as usize);
    if f.take(TAIL).read_to_end(&mut buf).is_err() {
        return false;
    }
    buf.windows(8).any(|w| w == b"/Encrypt")
}

/// 读取 PDF；加密文档用密码解开（解开后是明文对象，保存出来就不再加密）。
pub fn load_with_password(path: &Path, password: Option<&str>) -> Res<Document> {
    let mut doc = load(path)?;
    if doc.is_encrypted() {
        match password {
            Some(p) if !p.is_empty() => {
                doc.decrypt(p)
                    .map_err(|e| err("解密失败（密码不对？）", e))?;
            }
            _ => {
                return Err("这个 PDF 有密码，需要先输入密码".to_string());
            }
        }
    }
    Ok(doc)
}

/// 沿 `/Parent` 把页面继承的属性（Resources/MediaBox/CropBox/Rotate）补进页面字典，
/// 否则跨文档复制/提取出的页面会缺资源。
fn fill_inherited(doc: &Document, page_id: ObjectId, page: &mut Dictionary) {
    let keys: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
    let mut cur = Some(page_id);
    let mut guard = 0;
    while let Some(id) = cur {
        guard += 1;
        if guard > 32 {
            break;
        }
        let Ok(d) = doc.get_object(id).and_then(|o| o.as_dict()) else {
            break;
        };
        for key in keys {
            if page.get(key).is_err() {
                if let Ok(v) = d.get(key) {
                    page.set(key.to_vec(), v.clone());
                }
            }
        }
        cur = d.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
}

pub fn save(doc: &mut Document, path: &Path) -> Res<()> {
    doc.save(path).map_err(|e| err("保存 PDF 失败", e))?;
    Ok(())
}

/// 当前页面顺序（对象 id 列表）。
pub fn page_ids(doc: &Document) -> Vec<ObjectId> {
    doc.get_pages().values().copied().collect()
}

pub fn page_size(doc: &Document, index: usize) -> (f32, f32) {
    let ids = page_ids(doc);
    let Some(&id) = ids.get(index) else {
        return (595.0, 842.0);
    };
    match media_box(doc, id) {
        Some([x0, y0, x1, y1]) => ((x1 - x0).abs().max(1.0), (y1 - y0).abs().max(1.0)),
        None => (595.0, 842.0),
    }
}

/// 读一页的 MediaBox（沿 /Parent 往上找继承值）。
fn media_box(doc: &Document, id: ObjectId) -> Option<[f32; 4]> {
    let mut cur = id;
    for _ in 0..16 {
        let dict = doc.get_object(cur).ok()?.as_dict().ok()?;
        if let Ok(mb) = dict.get(b"MediaBox") {
            if let Ok(arr) = mb.as_array() {
                if arr.len() == 4 {
                    let v: Vec<f32> = arr.iter().filter_map(|o| o.as_float().ok()).collect();
                    if v.len() == 4 {
                        return Some([v[0], v[1], v[2], v[3]]);
                    }
                }
            }
        }
        cur = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// 把页面树重建成"扁平 Kids"，并把每页的 `/Parent` 指回根 `/Pages`。
fn rewrite_page_tree(doc: &mut Document, ids: &[ObjectId]) -> Res<()> {
    let pages_ref = doc
        .catalog()
        .and_then(|c| c.get(b"Pages"))
        .and_then(|o| o.as_reference())
        .map_err(|e| err("找不到页面树", e))?;

    {
        let pages = doc
            .get_object_mut(pages_ref)
            .and_then(|o| o.as_dict_mut())
            .map_err(|e| err("页面树不是字典", e))?;
        pages.set(
            "Kids",
            Object::Array(ids.iter().map(|&id| Object::Reference(id)).collect()),
        );
        pages.set("Count", Object::Integer(ids.len() as i64));
        pages.set("Type", Object::Name(b"Pages".to_vec()));
    }

    for &id in ids {
        if let Ok(page) = doc.get_object_mut(id).and_then(|o| o.as_dict_mut()) {
            page.set("Parent", Object::Reference(pages_ref));
            page.set("Type", Object::Name(b"Page".to_vec()));
        }
    }
    Ok(())
}

/// 在第 `at` 页之前插入一张空白页（`at == 页数` 表示追加到最后）。
pub fn insert_blank_page(
    doc: &mut Document,
    at: usize,
    width_pt: f32,
    height_pt: f32,
) -> Res<usize> {
    ensure_page_tree(doc)?;
    let mut ids = page_ids(doc);
    let at = at.min(ids.len());

    let content_id = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set(
        "MediaBox",
        Object::Array(vec![
            0.into(),
            0.into(),
            Object::from(width_pt.max(1.0)),
            Object::from(height_pt.max(1.0)),
        ]),
    );
    page.set("Resources", Object::Dictionary(Dictionary::new()));
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));

    ids.insert(at, page_id);
    rewrite_page_tree(doc, &ids)?;
    Ok(at)
}

/// 一张已解码的图片页：RGB 像素 + 由图片 DPI 推算的页面尺寸（PDF 点）。
pub struct ImagePage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub page_w: f32,
    pub page_h: f32,
}

fn png_dpi_bytes(b: &[u8]) -> Option<f32> {
    if !b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return None;
    }
    let mut i = 8usize;
    while i + 12 <= b.len() {
        let len = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
        let typ = &b[i + 4..i + 8];
        if i + 12 + len > b.len() {
            break;
        }
        if typ == b"pHYs" && len >= 9 && b[i + 8 + 8] == 1 {
            let ppu = u32::from_be_bytes([b[i + 8], b[i + 9], b[i + 10], b[i + 11]]);
            if ppu > 0 {
                return Some(ppu as f32 * 0.0254);
            }
        }
        if typ == b"IEND" {
            break;
        }
        i += 12 + len;
    }
    None
}

fn jpeg_dpi_bytes(b: &[u8]) -> Option<f32> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            break;
        }
        let marker = b[i + 1];
        if marker == 0xDA {
            break;
        }
        if (0xD0..=0xD9).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if len < 2 || i + 2 + len > b.len() {
            break;
        }
        let d = &b[i + 4..i + 2 + len];
        if marker == 0xE0 && d.starts_with(b"JFIF\0") && d.len() >= 12 {
            let units = d[7];
            let x = u16::from_be_bytes([d[8], d[9]]);
            if x > 0 {
                match units {
                    1 => return Some(x as f32),
                    2 => return Some(x as f32 * 2.54),
                    _ => {}
                }
            }
        }
        i += 2 + len;
    }
    None
}

/// 解码一张图片为可写入 PDF 页面的 RGB 数据；有透明通道的按白底合成。
/// 页面按 **1 像素 = 1 PDF 点** 建，100% 缩放时与原图逐像素一致；
/// 像素数据无损 Flate 嵌入，不采样、不压缩掉清晰度。
pub fn decode_image_page(bytes: &[u8]) -> Res<ImagePage> {
    let img = image::load_from_memory(bytes).map_err(|e| err("这张图片读不出来", e))?;
    let rgba = img.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    if width == 0 || height == 0 {
        return Err(String::from("图片尺寸为 0"));
    }
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for px in rgba.pixels() {
        let a = px[3] as u32;
        let inv = 255 - a;
        for c in 0..3 {
            let v = (px[c] as u32 * a + 255 * inv + 127) / 255;
            rgb.push(v as u8);
        }
    }
    let _ = (png_dpi_bytes(bytes), jpeg_dpi_bytes(bytes));
    let page_w = (width as f32).clamp(1.0, 14400.0);
    let page_h = (height as f32).clamp(1.0, 14400.0);
    Ok(ImagePage {
        width,
        height,
        rgb,
        page_w,
        page_h,
    })
}

/// 确保文档有页面树（新建空文档时也适用）。
fn ensure_page_tree(doc: &mut Document) -> Res<()> {
    if let Ok(cat) = doc.catalog() {
        if cat.get(b"Pages").and_then(|o| o.as_reference()).is_ok() {
            return Ok(());
        }
    }
    let pages_id = doc.new_object_id();
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(Vec::new()));
    pages.set("Count", Object::Integer(0));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(Object::Dictionary({
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"Catalog".to_vec()));
        d.set("Pages", Object::Reference(pages_id));
        d
    }));
    doc.trailer.set("Root", Object::Reference(catalog_id));
    Ok(())
}

/// 用一张图片新建一页并插到第 `at` 页之前（空文档/`at == 页数` 追加到最后）。
/// 图片以 FlateDecode RGB Image XObject 嵌入，铺满整页（页面长宽比与图片一致）。
pub fn insert_image_page(doc: &mut Document, at: usize, img: &ImagePage) -> Res<usize> {
    if img.width == 0 || img.height == 0 || img.rgb.len() < img.width as usize * img.height as usize * 3 {
        return Err("图片像素数据不完整".into());
    }
    ensure_page_tree(doc)?;
    let mut ids = page_ids(doc);
    let at = at.min(ids.len());

    let mut img_dict = Dictionary::new();
    img_dict.set("Type", Object::Name(b"XObject".to_vec()));
    img_dict.set("Subtype", Object::Name(b"Image".to_vec()));
    img_dict.set("Width", Object::Integer(img.width as i64));
    img_dict.set("Height", Object::Integer(img.height as i64));
    img_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    img_dict.set("BitsPerComponent", Object::Integer(8));
    img_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    // 用快速档 zlib（level 1）：大扫描件也不卡 UI，仍是无损 RGB。
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    use std::io::Write as _;
    enc.write_all(&img.rgb)
        .map_err(|e| err("压缩图片数据失败", e))?;
    let packed = enc.finish().map_err(|e| err("压缩图片数据失败", e))?;
    img_dict.set("Length", Object::Integer(packed.len() as i64));
    let stream = Stream::new(img_dict, packed);
    let img_id = doc.add_object(Object::Stream(stream));

    let content = format!(
        "q {:.3} 0 0 {:.3} 0 0 cm /Im0 Do Q",
        img.page_w.max(1.0),
        img.page_h.max(1.0)
    );
    let content_id = doc.add_object(Stream::new(Dictionary::new(), content.into_bytes()));

    let mut xobj = Dictionary::new();
    xobj.set("Im0", Object::Reference(img_id));
    let mut resources = Dictionary::new();
    resources.set("XObject", Object::Dictionary(xobj));

    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set(
        "MediaBox",
        Object::Array(vec![
            0.into(),
            0.into(),
            Object::from(img.page_w.max(1.0)),
            Object::from(img.page_h.max(1.0)),
        ]),
    );
    page.set("Resources", Object::Dictionary(resources));
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));

    ids.insert(at, page_id);
    rewrite_page_tree(doc, &ids)?;
    Ok(at)
}

/// 跨文档深拷贝一个对象（含它引用的整棵子图）。
fn copy_object(
    dst: &mut Document,
    src: &Document,
    id: ObjectId,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> Res<ObjectId> {
    if let Some(&new_id) = map.get(&id) {
        return Ok(new_id);
    }
    let obj = src
        .get_object(id)
        .map_err(|e| err("源 PDF 对象缺失", e))?
        .clone();
    // 先占位，防止循环引用无限递归
    let placeholder = dst.add_object(Object::Null);
    map.insert(id, placeholder);
    let copied = copy_value(dst, src, &obj, map)?;
    *dst.get_object_mut(placeholder)
        .map_err(|e| err("写入目标 PDF 失败", e))? = copied;
    Ok(placeholder)
}

fn copy_value(
    dst: &mut Document,
    src: &Document,
    obj: &Object,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> Res<Object> {
    Ok(match obj {
        Object::Reference(r) => Object::Reference(copy_object(dst, src, *r, map)?),
        Object::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(copy_value(dst, src, it, map)?);
            }
            Object::Array(out)
        }
        Object::Dictionary(d) => Object::Dictionary(copy_dict(dst, src, d, map)?),
        Object::Stream(s) => {
            let mut ns = Stream::new(copy_dict(dst, src, &s.dict, map)?, s.content.clone());
            ns.allows_compression = s.allows_compression;
            Object::Stream(ns)
        }
        other => other.clone(),
    })
}

fn copy_dict(
    dst: &mut Document,
    src: &Document,
    d: &Dictionary,
    map: &mut HashMap<ObjectId, ObjectId>,
) -> Res<Dictionary> {
    let mut out = Dictionary::new();
    for (k, v) in d.iter() {
        out.set(k.clone(), copy_value(dst, src, v, map)?);
    }
    Ok(out)
}

/// 从另一个 PDF 把页面插到第 `at` 页之前（`at` 从 0 开始）；
/// `pages` 是 1 基页码，`None` 表示全部；返回实际插入页数。
pub fn insert_pages_from(
    doc: &mut Document,
    at: usize,
    src: &Document,
    pages: Option<&[u32]>,
) -> Res<usize> {
    let src_pages = src.get_pages();
    if src_pages.is_empty() {
        return Err("源 PDF 没有页面".into());
    }
    let mut ids = page_ids(doc);
    if ids.is_empty() {
        return Err("目标 PDF 没有页面".into());
    }
    let at = at.min(ids.len());

    let wanted: Vec<ObjectId> = match pages {
        None => src_pages.values().copied().collect(),
        Some(list) => {
            let mut v = Vec::new();
            for &p in list {
                let id = src_pages
                    .get(&p)
                    .copied()
                    .ok_or_else(|| format!("源 PDF 没有第 {p} 页"))?;
                v.push(id);
            }
            v
        }
    };

    let mut map: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut new_ids = Vec::new();
    for src_id in wanted {
        let page_obj = src
            .get_object(src_id)
            .map_err(|e| err("源页面缺失", e))?
            .as_dict()
            .map_err(|e| err("源页面不是字典", e))?
            .clone();
        // 不复制 /Parent；继承的 Resources/MediaBox 先落到页面自身，否则复制出来是空白页
        let mut page_dict = page_obj;
        fill_inherited(src, src_id, &mut page_dict);
        page_dict.remove(b"Parent");
        let copied = copy_value(
            doc,
            src,
            &Object::Dictionary(page_dict),
            &mut map,
        )?;
        let new_id = match copied {
            Object::Reference(_) => unreachable!(),
            Object::Dictionary(d) => doc.add_object(Object::Dictionary(d)),
            other => doc.add_object(other),
        };
        new_ids.push(new_id);
    }

    let n = new_ids.len();
    for (k, id) in new_ids.into_iter().enumerate() {
        ids.insert(at + k, id);
    }
    rewrite_page_tree(doc, &ids)?;
    Ok(n)
}


/// 按给定顺序把多个 PDF 合并成一份（不写盘）；加密文件需先解锁，避免悄悄写出解密副本。
pub fn merge_files(paths: &[std::path::PathBuf]) -> Res<Document> {
    if paths.is_empty() {
        return Err("没有要合并的 PDF".into());
    }
    let mut doc = load_with_password(&paths[0], None)
        .map_err(|e| format!("第 1 个文件（{}）：{e}", paths[0].display()))?;
    for (i, p) in paths.iter().enumerate().skip(1) {
        let src = load_with_password(p, None)
            .map_err(|e| format!("第 {} 个文件（{}）：{e}", i + 1, p.display()))?;
        let at = doc.get_pages().len();
        insert_pages_from(&mut doc, at, &src, None)
            .map_err(|e| format!("第 {} 个文件（{}）：{e}", i + 1, p.display()))?;
    }
    Ok(doc)
}

/// 把指定页（**1 基**）抽出来生成一个新文档；`pages` 为空则取全部。
pub fn extract(src: &Document, pages: &[u32]) -> Res<Document> {
    let src_pages = src.get_pages();
    if src_pages.is_empty() {
        return Err("源 PDF 没有页面".into());
    }
    let wanted: Vec<u32> = if pages.is_empty() {
        src_pages.keys().copied().collect()
    } else {
        pages.to_vec()
    };

    let mut out = Document::with_version("1.7");
    let pages_id = out.new_object_id();
    let mut map: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut kids: Vec<Object> = Vec::new();

    for p in wanted {
        let src_id = *src_pages
            .get(&p)
            .ok_or_else(|| format!("源 PDF 没有第 {p} 页"))?;
        let mut dict = src
            .get_object(src_id)
            .and_then(|o| o.as_dict())
            .map_err(|e| err("源页面不是字典", e))?
            .clone();
        fill_inherited(src, src_id, &mut dict);
        dict.remove(b"Parent");
        let copied = copy_value(&mut out, src, &Object::Dictionary(dict), &mut map)?;
        let new_id = match copied {
            Object::Dictionary(d) => out.add_object(Object::Dictionary(d)),
            other => out.add_object(other),
        };
        kids.push(Object::Reference(new_id));
    }

    let count = kids.len() as i64;
    let mut pnode = Dictionary::new();
    pnode.set("Type", Object::Name(b"Pages".to_vec()));
    pnode.set("Kids", Object::Array(kids.clone()));
    pnode.set("Count", Object::Integer(count));
    out.objects.insert(pages_id, Object::Dictionary(pnode));

    for kid in &kids {
        if let Object::Reference(id) = kid {
            if let Ok(d) = out.get_object_mut(*id).and_then(|o| o.as_dict_mut()) {
                d.set("Parent", Object::Reference(pages_id));
                d.set("Type", Object::Name(b"Page".to_vec()));
            }
        }
    }

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = out.add_object(Object::Dictionary(catalog));
    out.trailer.set("Root", Object::Reference(catalog_id));
    Ok(out)
}

/// 把一整个 PDF 按每 `per_file` 页拆成多个文件，写到 `out_dir`。
/// 返回生成的文件路径。
pub fn split_to_files(
    src: &Document,
    src_name: &str,
    out_dir: &Path,
    per_file: usize,
) -> Res<Vec<std::path::PathBuf>> {
    let total = src.get_pages().len();
    if total == 0 {
        return Err("源 PDF 没有页面".into());
    }
    let per = per_file.max(1);
    let stem = std::path::Path::new(src_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "split".into());
    let mut made = Vec::new();
    let mut start = 1u32;
    let mut idx = 1usize;
    while (start as usize) <= total {
        let end = ((start as usize + per - 1).min(total)) as u32;
        let pages: Vec<u32> = (start..=end).collect();
        let mut part = extract(src, &pages)?;
        let out = out_dir.join(format!("{stem}-{idx:02}.pdf"));
        save(&mut part, &out)?;
        made.push(out);
        start = end + 1;
        idx += 1;
    }
    Ok(made)
}

/// 删除第 `index` 页（至少保留一页）。
pub fn delete_page(doc: &mut Document, index: usize) -> Res<()> {
    delete_pages(doc, &[index]).map(|_| ())
}

/// 删除多页（缩略图多选删除）；`pages` 是旧页号，顺序任意、可重复。至少保留一页。
/// 返回实际删除的页数。
pub fn delete_pages(doc: &mut Document, pages: &[usize]) -> Res<usize> {
    let mut ids = page_ids(doc);
    if ids.len() <= 1 {
        return Err("至少要保留一页".into());
    }
    let mut sorted: Vec<usize> = pages.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() {
        return Err("没有选中要删除的页面".into());
    }
    if sorted.last().copied().unwrap_or(0) >= ids.len() {
        return Err("页码超范围".into());
    }
    if sorted.len() >= ids.len() {
        return Err("至少要保留一页".into());
    }
    let set: std::collections::HashSet<usize> = sorted.iter().copied().collect();
    let kept: Vec<ObjectId> = ids
        .iter()
        .enumerate()
        .filter(|(i, _)| !set.contains(i))
        .map(|(_, &id)| id)
        .collect();
    rewrite_page_tree(doc, &kept)?;
    // 页面对象本身留着（可能有别的对象引用它），只是不再在页面树里
    Ok(sorted.len())
}

/// 页面额外旋转 `delta` 度（加在 PDF 自己的 `/Rotate` 上，是真正的文件改动）。
pub fn rotate_page(doc: &mut Document, index: usize, delta: i64) -> Res<i64> {
    let ids = page_ids(doc);
    let id = *ids.get(index).ok_or("页码超范围")?;
    let cur = doc
        .get_object(id)
        .and_then(|o| o.as_dict())
        .ok()
        .and_then(|d| d.get(b"Rotate").ok())
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    let next = (((cur + delta) % 360) + 360) % 360;
    let page = doc
        .get_object_mut(id)
        .and_then(|o| o.as_dict_mut())
        .map_err(|e| err("页面不是字典", e))?;
    page.set("Rotate", Object::Integer(next));
    Ok(next)
}

/// 顺序调整：把第 `from` 页移到第 `to` 页的位置。
pub fn move_page(doc: &mut Document, from: usize, to: usize) -> Res<()> {
    let mut ids = page_ids(doc);
    if from >= ids.len() || to >= ids.len() {
        return Err("页码超范围".into());
    }
    let id = ids.remove(from);
    ids.insert(to, id);
    rewrite_page_tree(doc, &ids)?;
    Ok(())
}

/// 按给定顺序重排页面：`new_order[new_pos] = old_page_index`，必须是 0..len 的排列。
pub fn reorder_pages(doc: &mut Document, new_order: &[usize]) -> Res<()> {
    let ids = page_ids(doc);
    if new_order.len() != ids.len() {
        return Err("页面顺序与页数不一致".into());
    }
    let mut seen = vec![false; ids.len()];
    for &p in new_order {
        if p >= ids.len() || seen[p] {
            return Err("页面顺序无效".into());
        }
        seen[p] = true;
    }
    let ordered: Vec<ObjectId> = new_order.iter().map(|&p| ids[p]).collect();
    rewrite_page_tree(doc, &ordered)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    /// 造一个 n 页的最小 PDF（每页 200×300）。
    fn tiny_doc(n: usize) -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for i in 0..n {
            let content = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), (200 + i as i64).into(), 300.into()],
                "Contents" => content,
            });
            kids.push(Object::Reference(page_id));
        }
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => n as i64,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", Object::Reference(catalog_id));
        doc
    }

    #[test]
    fn merge_files_keeps_order_and_counts() {
        let dir = std::env::temp_dir().join(format!("kurisu_merge_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let a = dir.join("a.pdf");
        let b = dir.join("b.pdf");
        let mut da = tiny_doc(2);
        let mut db = tiny_doc(3);
        save(&mut da, &a).unwrap();
        save(&mut db, &b).unwrap();
        let merged = merge_files(&[a.clone(), b.clone()]).expect("合并应成功");
        let ids = page_ids(&merged);
        assert_eq!(ids.len(), 5, "2 + 3 = 5 页");
        assert_eq!(page_size(&merged, 0).0, 200.0);
        assert_eq!(page_size(&merged, 4).0, 202.0);
        assert!(merge_files(&[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_blank_page_keeps_order() {
        let mut doc = tiny_doc(3);
        let at = insert_blank_page(&mut doc, 1, 100.0, 150.0).unwrap();
        assert_eq!(at, 1);
        let ids = page_ids(&doc);
        assert_eq!(ids.len(), 4);
        assert_eq!(page_size(&doc, 1), (100.0, 150.0));
        assert_eq!(page_size(&doc, 2).0, 201.0);
        let pages_ref = doc.catalog().unwrap().get(b"Pages").unwrap().as_reference().unwrap();
        let count = doc
            .get_object(pages_ref)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"Count")
            .unwrap()
            .as_i64()
            .unwrap();
        assert_eq!(count, 4);
    }

    /// 新建空白 PDF：空文档（还没有页面树）也能插入第一页。
    #[test]
    fn insert_blank_page_into_empty_doc() {
        let mut doc = Document::with_version("1.7");
        assert_eq!(page_ids(&doc).len(), 0);
        let at = insert_blank_page(&mut doc, 0, 595.0, 842.0).unwrap();
        assert_eq!(at, 0);
        let ids = page_ids(&doc);
        assert_eq!(ids.len(), 1, "空文档应生成 1 页");
        assert_eq!(page_size(&doc, 0), (595.0, 842.0));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let reloaded = Document::load_mem(&bytes).expect("空白 PDF 应可重新载入");
        assert_eq!(page_ids(&reloaded).len(), 1);
    }

    #[test]
    fn delete_page_rewrites_tree() {
        let mut doc = tiny_doc(3);
        delete_page(&mut doc, 1).unwrap();
        let ids = page_ids(&doc);
        assert_eq!(ids.len(), 2);
        assert_eq!(page_size(&doc, 0).0, 200.0);
        assert_eq!(page_size(&doc, 1).0, 202.0);
        assert!(delete_page(&mut doc, 0).is_ok());
        assert!(delete_page(&mut doc, 0).is_err(), "只剩一页时必须拒绝");
    }

    #[test]
    fn insert_pages_from_other_document() {
        let mut dst = tiny_doc(2);
        let src = tiny_doc(3);
        let n = insert_pages_from(&mut dst, 1, &src, None).unwrap();
        assert_eq!(n, 3);
        let ids = page_ids(&dst);
        assert_eq!(ids.len(), 5);
        assert_eq!(page_size(&dst, 0).0, 200.0);
        assert_eq!(page_size(&dst, 1).0, 200.0);
        assert_eq!(page_size(&dst, 3).0, 202.0);
        assert_eq!(page_size(&dst, 4).0, 201.0);
        let parents: Vec<_> = page_ids(&dst)
            .iter()
            .map(|&id| {
                dst.get_object(id)
                    .unwrap()
                    .as_dict()
                    .unwrap()
                    .get(b"Parent")
                    .unwrap()
                    .as_reference()
                    .unwrap()
            })
            .collect();
        assert!(parents.iter().all(|p| *p == parents[0]));
    }

    #[test]
    fn insert_selected_pages_only() {
        let mut dst = tiny_doc(1);
        let src = tiny_doc(4);
        let n = insert_pages_from(&mut dst, 1, &src, Some(&[3])).unwrap();
        assert_eq!(n, 1);
        assert_eq!(page_ids(&dst).len(), 2);
        assert_eq!(page_size(&dst, 1).0, 202.0);
    }

    /// 真实文件往返：读真 PDF → 插空白页 → 存盘 → 重新读，页数真的变了。
    #[test]
    fn real_pdf_roundtrip_on_disk() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !src.exists() {
            eprintln!("跳过：缺少 test_bookmarks.pdf");
            return;
        }
        let mut doc = load(&src).expect("应能读取");
        let before = page_ids(&doc).len();
        assert!(before >= 2);

        insert_blank_page(&mut doc, 1, 300.0, 400.0).expect("插入空白页");
        rotate_page(&mut doc, 0, 90).expect("旋转首页");

        let out = std::env::temp_dir().join(format!("kurisupdf_pageedit_{}.pdf", std::process::id()));
        save(&mut doc, &out).expect("保存");

        let again = load(&out).expect("重新读取");
        assert_eq!(page_ids(&again).len(), before + 1, "页数应该 +1");
        assert_eq!(page_size(&again, 1), (300.0, 400.0));
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn extract_pages_builds_new_document() {
        let src = tiny_doc(4);
        let out = extract(&src, &[2, 4]).unwrap();
        let ids = page_ids(&out);
        assert_eq!(ids.len(), 2);
        assert_eq!(page_size(&out, 0).0, 201.0);
        assert_eq!(page_size(&out, 1).0, 203.0);
        let root = out.trailer.get(b"Root").unwrap().as_reference().unwrap();
        assert!(out.get_object(root).is_ok());
        let p0 = out.get_object(ids[0]).unwrap().as_dict().unwrap()
            .get(b"Parent").unwrap().as_reference().unwrap();
        let p1 = out.get_object(ids[1]).unwrap().as_dict().unwrap()
            .get(b"Parent").unwrap().as_reference().unwrap();
        assert_eq!(p0, p1);
    }

    #[test]
    fn extract_empty_means_all_pages() {
        let src = tiny_doc(3);
        let out = extract(&src, &[]).unwrap();
        assert_eq!(page_ids(&out).len(), 3);
    }

    #[test]
    fn split_writes_one_file_per_chunk() {
        let src = tiny_doc(5);
        let dir = std::env::temp_dir().join(format!("kurisupdf_split_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = split_to_files(&src, "drawing.pdf", &dir, 2).unwrap();
        assert_eq!(files.len(), 3, "5 页按 2 页一组应拆成 3 个文件");
        let counts: Vec<usize> = files
            .iter()
            .map(|p| page_ids(&load(p).unwrap()).len())
            .collect();
        assert_eq!(counts, vec![2, 2, 1]);
        assert!(files[0].file_name().unwrap().to_string_lossy().starts_with("drawing-"));
        for f in &files {
            let _ = std::fs::remove_file(f);
        }
        let _ = std::fs::remove_dir(&dir);
    }

    /// 跨文档复制必须把继承的 /Resources /MediaBox 落到页面上，否则页面空白。
    #[test]
    fn inherited_attributes_are_materialized() {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content = doc.add_object(Stream::new(Dictionary::new(), b"0 0 m".to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content,
        });
        let mut res = Dictionary::new();
        res.set("ProcSet", Object::Array(vec!["PDF".into()]));
        let mut pnode = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1i64,
        };
        pnode.set("MediaBox", vec![0.into(), 0.into(), 500.into(), 700.into()]);
        pnode.set("Resources", Object::Dictionary(res));
        doc.objects.insert(pages_id, Object::Dictionary(pnode));
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", Object::Reference(catalog));

        let out = extract(&doc, &[1]).unwrap();
        let id = page_ids(&out)[0];
        let d = out.get_object(id).unwrap().as_dict().unwrap();
        assert!(d.get(b"Resources").is_ok(), "Resources 应该被继承下来");
        assert!(d.get(b"MediaBox").is_ok(), "MediaBox 应该被继承下来");
        assert_eq!(page_size(&out, 0), (500.0, 700.0));
    }

    #[test]
    fn plain_pdf_is_not_encrypted() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !src.exists() {
            return;
        }
        assert!(!is_encrypted(&src));
        assert!(load_with_password(&src, None).is_ok());
    }

    /// 带 /Encrypt 的文档必须要求密码，密码不对要报「解密失败」。
    #[test]
    fn encrypted_document_requires_password() {
        use lopdf::{StringFormat, dictionary};
        let mut doc = tiny_doc(2);
        let o = Object::String(vec![7u8; 32], StringFormat::Literal);
        let u = Object::String(vec![9u8; 32], StringFormat::Literal);
        let enc = doc.add_object(dictionary! {
            "Filter" => "Standard",
            "V" => 1i64,
            "R" => 2i64,
            "O" => o,
            "U" => u,
            "P" => -4i64,
            "Length" => 40i64,
        });
        doc.trailer.set("Encrypt", Object::Reference(enc));

        let path = std::env::temp_dir().join(format!("kurisupdf_enc_{}.pdf", std::process::id()));
        save(&mut doc, &path).unwrap();
        assert!(is_encrypted(&path), "应识别为加密文档");

        let e = load_with_password(&path, None).unwrap_err();
        assert!(e.contains("密码"), "未给密码时应提示需要密码：{e}");
        let e2 = load_with_password(&path, Some("wrong-password")).unwrap_err();
        assert!(e2.contains("解密失败"), "密码错时应提示解密失败：{e2}");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rotate_page_accumulates() {
        let mut doc = tiny_doc(1);
        assert_eq!(rotate_page(&mut doc, 0, 90).unwrap(), 90);
        assert_eq!(rotate_page(&mut doc, 0, 90).unwrap(), 180);
        assert_eq!(rotate_page(&mut doc, 0, -90).unwrap(), 90);
        assert_eq!(rotate_page(&mut doc, 0, 270).unwrap(), 0);
    }

    #[test]
    fn move_page_reorders() {
        let mut doc = tiny_doc(3);
        move_page(&mut doc, 0, 2).unwrap();
        assert_eq!(page_size(&doc, 0).0, 201.0);
        assert_eq!(page_size(&doc, 2).0, 200.0);
    }

    fn tiny_png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 40]));
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    }

    #[test]
    fn image_bytes_become_a_page_in_existing_or_new_document() {
        let png = tiny_png(240, 180);
        let img = decode_image_page(&png).unwrap();
        assert_eq!((img.width, img.height), (240, 180));
        // 1 像素 = 1 PDF 点：240×180px → 240×180pt，100% 缩放逐像素对应
        assert!((img.page_w - 240.0).abs() < 0.01, "w {}", img.page_w);
        assert!((img.page_h - 180.0).abs() < 0.01, "h {}", img.page_h);

        let mut doc = tiny_doc(2);
        let at = insert_image_page(&mut doc, 1, &img).unwrap();
        assert_eq!(at, 1);
        assert_eq!(page_ids(&doc).len(), 3);
        assert!((page_size(&doc, 1).0 - 240.0).abs() < 0.01);
        assert!((page_size(&doc, 1).1 - 180.0).abs() < 0.01);

        // 空文档直接用图片新建第一页
        let mut fresh = Document::with_version("1.7");
        insert_image_page(&mut fresh, 0, &img).unwrap();
        let dir = std::env::temp_dir().join(format!("kurisu_imgpage_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("out.pdf");
        save(&mut fresh, &path).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(page_ids(&loaded).len(), 1);
        assert!((page_size(&loaded, 0).1 - 180.0).abs() < 0.01);
        // 重新渲染/解析能读到图片流
        let page_id = page_ids(&loaded)[0];
        let page = loaded.get_object(page_id).unwrap().as_dict().unwrap();
        assert!(page.get(b"Resources").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_pages_removes_multiple_and_keeps_rest_order() {
        let mut doc = tiny_doc(4);
        let n = delete_pages(&mut doc, &[2, 0]).unwrap();
        assert_eq!(n, 2);
        let ids = page_ids(&doc);
        assert_eq!(ids.len(), 2);
        // 删掉旧第 1、3 页后，剩下旧第 2、4 页（宽度 201, 203）
        assert_eq!(page_size(&doc, 0).0, 201.0);
        assert_eq!(page_size(&doc, 1).0, 203.0);
        // 不允许把页删光
        assert!(delete_pages(&mut doc, &[0, 1]).is_err());
    }

    #[test]
    fn reorder_pages_applies_arbitrary_permutation() {
        let mut doc = tiny_doc(4);
        reorder_pages(&mut doc, &[2, 0, 3, 1]).unwrap();
        let widths: Vec<f32> = (0..4).map(|i| page_size(&doc, i).0).collect();
        assert_eq!(widths, vec![202.0, 200.0, 203.0, 201.0]);
        // 非排列必须拒绝
        assert!(reorder_pages(&mut doc, &[0, 0, 1, 2]).is_err());
        assert!(reorder_pages(&mut doc, &[0, 1]).is_err());
    }
}
