//! PDF 页面级编辑：插入空白页、从别的 PDF 插入页面、删除页、旋转页、另存为。
//!
//! 设计取舍：
//! - **不碰原始文件**：所有写操作都落到调用方给的路径上，界面层负责"另存为"或原地改写前的确认。
//! - **页面树拍平**：插入/删除后把 `/Pages /Kids` 重建成一个扁平的页对象列表。
//!   嵌套的旧 `Pages` 节点会被留在对象表里（没人引用，不影响显示），换来的是简单可靠。
//! - **跨文档复制走深拷贝**：从源文档里把页面可达的对象图整棵搬到目标文档并重新编号，
//!   `/Parent` 不跟着复制（否则会把源文档整棵页面树拖进来），最后由 `rewrite_page_tree` 补上。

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

/// 快速判断"可能是加密 PDF"：只扫文件**尾部** 64KB 找 `/Encrypt`。
///
/// 不整份解析 lopdf——打开图纸时那要几百毫秒，而加密 PDF 的 `/Encrypt`
/// 一定写在尾部 trailer（或 xref 流）里。返回 false 也可能其实是加密的，
/// 所以调用方仍要用"pdfium 打不开"这个事实兜底。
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

/// 沿 `/Parent` 往上，把页面**继承**的属性（Resources/MediaBox/CropBox/Rotate）补进页面字典。
///
/// 不补的话：跨文档复制/提取出来的页面会因为丢掉继承的 `/Resources` 而渲染成空白。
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
    let mut ids = page_ids(doc);
    if ids.is_empty() {
        return Err("目标 PDF 没有页面".into());
    }
    let at = at.min(ids.len());

    let content_id = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set(
        "MediaBox",
        Object::Array(vec![
            0.into(),
            0.into(),
            Object::Real(width_pt.max(1.0)),
            Object::Real(height_pt.max(1.0)),
        ]),
    );
    page.set("Resources", Object::Dictionary(Dictionary::new()));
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
/// `pages` 是**PDF 页码（从 1 开始）**，`None` 表示全部。
/// 返回实际插入的页数。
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
        // 不复制 /Parent：不然会把源文档整棵页面树拖进来；
        // 但继承来的 Resources/MediaBox 要先落到页面自己身上，否则复制出来是空白页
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


/// 按给定顺序把多个 PDF 合并成一份（不写盘，调用方 `save`）。
///
/// 加密文件目前要求调用方先提供解锁后的文档；这里直接报错，避免悄悄写出解密副本。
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
    let mut ids = page_ids(doc);
    if ids.len() <= 1 {
        return Err("至少要保留一页".into());
    }
    if index >= ids.len() {
        return Err("页码超范围".into());
    }
    let removed = ids.remove(index);
    rewrite_page_tree(doc, &ids)?;
    // 页面对象本身留着（可能有别的对象引用它），只是不再在页面树里
    let _ = removed;
    Ok(())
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
        // 空列表要报错，而不是 panic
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
        // 新页在第 2 位，尺寸是插入时给的
        assert_eq!(page_size(&doc, 1), (100.0, 150.0));
        // 原来的第 2 页被挤到第 3 位（宽度 201）
        assert_eq!(page_size(&doc, 2).0, 201.0);
        // /Count 同步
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

    #[test]
    fn delete_page_rewrites_tree() {
        let mut doc = tiny_doc(3);
        delete_page(&mut doc, 1).unwrap();
        let ids = page_ids(&doc);
        assert_eq!(ids.len(), 2);
        // 删掉第 2 页后，剩下的宽是 200 和 202
        assert_eq!(page_size(&doc, 0).0, 200.0);
        assert_eq!(page_size(&doc, 1).0, 202.0);
        // 最后一页不能删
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
        // 插入的页保留源尺寸
        assert_eq!(page_size(&dst, 1).0, 200.0);
        assert_eq!(page_size(&dst, 3).0, 202.0);
        // 原第 2 页仍在最后
        assert_eq!(page_size(&dst, 4).0, 201.0);
        // 每页 /Parent 都指向同一棵页面树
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
        // 源 PDF 的第 3 页（1 基）宽度是 202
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

        // 换一个渠道核对：重新从磁盘读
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
        // 抽的是第 2、4 页（1 基）：宽 201、203
        assert_eq!(page_size(&out, 0).0, 201.0);
        assert_eq!(page_size(&out, 1).0, 203.0);
        // 必须有 Catalog/Root 和自己的页面树
        let root = out.trailer.get(b"Root").unwrap().as_reference().unwrap();
        assert!(out.get_object(root).is_ok());
        // 两个页面都挂在同一个 Pages 上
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
        // 每个文件页数：2 / 2 / 1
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

    /// 跨文档复制必须把继承的 /Resources /MediaBox 落到页面上，
    /// 否则搬过去的页会渲染成空白。
    #[test]
    fn inherited_attributes_are_materialized() {
        // 造一个把 MediaBox/Resources 放在 Pages 节点上的文档（继承式）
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
        // 不加密的文件，不给密码也能读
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
}
