//! 轻量多格式导入：把 Word/PPT/Excel/TXT/Markdown 的文字抽出来，直接生成可批注的 PDF 字节。
//! 不依赖 Office / LibreOffice / 网络；DOCX/PPTX/XLSX 本质是 ZIP+XML，这里自己解最小子集。

use crate::pdfcjk::CjkFont;
use lopdf::{dictionary, Document, Object, Stream};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// 导入结果：按逻辑页切好的纯文本（PPT 每张幻灯片一页，Excel 每个工作表一页）。
#[derive(Clone, Debug)]
pub struct ImportedDoc {
    pub title: String,
    pub pages: Vec<String>,
}

/// 这个扩展名能不能走轻量导入。
pub fn can_import(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "txt" | "md" | "markdown" | "csv" | "tsv" | "log" | "json" | "docx" | "pptx" | "xlsx"
    )
}

/// 支持的文件类型列表（给文件选择框的 filter 用）。
pub const IMPORT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "log", "json", "docx", "pptx", "xlsx",
];

pub fn import_file(path: &Path) -> Result<ImportedDoc, String> {
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("导入文档")
        .to_string();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let data = std::fs::read(path).map_err(|e| format!("读取失败：{e}"))?;
    let pages = match ext.as_str() {
        "txt" | "md" | "markdown" | "csv" | "tsv" | "log" | "json" => {
            vec![String::from_utf8_lossy(&data).replace("\r\n", "\n")]
        }
        "docx" => vec![docx_text(&data)?],
        "pptx" => pptx_pages(&data)?,
        "xlsx" => xlsx_pages(&data)?,
        _ => return Err(format!("暂不支持 .{ext}：支持 {IMPORT_EXTS:?}")),
    };
    if pages.iter().all(|p| p.trim().is_empty()) {
        return Err("文件里没抽到文字（可能是扫描图片或空文档）".into());
    }
    Ok(ImportedDoc { title, pages })
}

// ===== 最小 ZIP 读取（store/deflate） =====

fn u16le(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(o)?, *b.get(o + 1)?]))
}
fn u32le(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(o)?,
        *b.get(o + 1)?,
        *b.get(o + 2)?,
        *b.get(o + 3)?,
    ]))
}

/// 读取 ZIP 里所有条目（只支持不加密的 store/deflate，够 Office 文档用）。
pub fn read_zip(data: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    if data.len() < 22 {
        return Err("不是有效的 ZIP/Office 文件".into());
    }
    // 从尾部找 EOCD（PK\x05\x06），允许最多 64KB 注释
    let search_start = data.len().saturating_sub(65557);
    let mut eocd = None;
    let mut i = data.len() - 22;
    loop {
        if data.get(i..i + 4) == Some(b"PK\x05\x06") {
            eocd = Some(i);
            break;
        }
        if i == search_start {
            break;
        }
        i -= 1;
    }
    let eocd = eocd.ok_or("ZIP 目录尾缺失（文件可能损坏）")?;
    let count = u16le(data, eocd + 10).ok_or("ZIP 目录损坏")? as usize;
    let mut off = u32le(data, eocd + 16).ok_or("ZIP 目录损坏")? as usize;
    let mut out = HashMap::new();
    const MAX_ENTRY: usize = 128 * 1024 * 1024;
    for _ in 0..count {
        if data.get(off..off + 4) != Some(b"PK\x01\x02") {
            break;
        }
        let flags = u16le(data, off + 8).ok_or("ZIP 目录损坏")?;
        if flags & 1 != 0 {
            return Err("文件已加密，暂不支持".into());
        }
        let method = u16le(data, off + 10).ok_or("ZIP 目录损坏")?;
        let comp_size = u32le(data, off + 20).ok_or("ZIP 目录损坏")? as usize;
        let name_len = u16le(data, off + 28).ok_or("ZIP 目录损坏")? as usize;
        let extra_len = u16le(data, off + 30).ok_or("ZIP 目录损坏")? as usize;
        let comment_len = u16le(data, off + 32).ok_or("ZIP 目录损坏")? as usize;
        let local_off = u32le(data, off + 42).ok_or("ZIP 目录损坏")? as usize;
        let name_bytes = data
            .get(off + 46..off + 46 + name_len)
            .ok_or("ZIP 目录损坏")?;
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        off += 46 + name_len + extra_len + comment_len;

        if data.get(local_off..local_off + 4) != Some(b"PK\x03\x04") {
            continue;
        }
        let l_name = u16le(data, local_off + 26).ok_or("ZIP 本地头损坏")? as usize;
        let l_extra = u16le(data, local_off + 28).ok_or("ZIP 本地头损坏")? as usize;
        let start = local_off + 30 + l_name + l_extra;
        let Some(comp) = data.get(start..start + comp_size) else {
            continue;
        };
        if comp_size > MAX_ENTRY {
            continue;
        }
        let bytes = match method {
            0 => comp.to_vec(),
            8 => {
                let mut d = flate2::read::DeflateDecoder::new(comp);
                let mut v = Vec::with_capacity(comp_size.min(1 << 20));
                let mut buf = [0u8; 16384];
                loop {
                    let n = d.read(&mut buf).map_err(|e| format!("解压 {name} 失败：{e}"))?;
                    if n == 0 {
                        break;
                    }
                    if v.len() + n > MAX_ENTRY {
                        return Err(format!("{name} 解压后过大"));
                    }
                    v.extend_from_slice(&buf[..n]);
                }
                v
            }
            m => return Err(format!("ZIP 压缩方式 {m} 暂不支持")),
        };
        out.insert(name, bytes);
    }
    Ok(out)
}

// ===== XML 文本抽取小工具 =====

pub fn decode_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(end) = rest.find(';') else {
            out.push_str(rest);
            rest = "";
            break;
        };
        let ent = &rest[1..end];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = ent.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(c) = decoded {
            out.push(c);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// 遍历 XML 标签和文本：回调 `(tag_name, closing, self_closing, 标签属性正文, 文本片段)`。
/// 只处理普通标签，忽略注释/CDATA/处理指令。
fn walk_xml(xml: &str, mut f: impl FnMut(&str, bool, bool, &str, &str)) {
    let mut rest = xml;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            f("", false, false, "", &decode_xml(rest));
            break;
        };
        if lt > 0 {
            f("", false, false, "", &decode_xml(&rest[..lt]));
        }
        rest = &rest[lt..];
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                rest = &rest[end + 3..];
            } else {
                break;
            }
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            if let Some(end) = rest.find("]]>") {
                f("", false, false, "", &rest[9..end]);
                rest = &rest[end + 3..];
            } else {
                break;
            }
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            if let Some(end) = rest.find('>') {
                rest = &rest[end + 1..];
            } else {
                break;
            }
            continue;
        }
        let Some(gt) = rest.find('>') else {
            break;
        };
        let tag = &rest[1..gt];
        let closing = tag.starts_with('/');
        let self_closing = tag.ends_with('/');
        let body = tag.trim_start_matches('/').trim_end_matches('/');
        let name = body
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("");
        f(name, closing, self_closing, body, "");
        rest = &rest[gt + 1..];
    }
}

/// 抽 `<tag>文本</tag>` 里的文字（可多次出现）。
fn collect_tag_text(xml: &str, tag: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    walk_xml(xml, |name, closing, self_closing, _attrs, text| {
        if name == tag && !closing && !self_closing {
            inside = true;
        } else if name == tag && closing {
            inside = false;
        } else if name.is_empty() && inside {
            out.push_str(text);
        }
    });
    out
}

/// 按标签名取一个属性值（属性值可用单/双引号）。
fn attr(tag_body: &str, key: &str) -> Option<String> {
    let mut rest = tag_body;
    let mut base = 0usize;
    while let Some(pos) = rest.find(key) {
        let abs = base + pos;
        let boundary = tag_body[..abs]
            .chars()
            .next_back()
            .map(|c| c.is_whitespace())
            .unwrap_or(true);
        let after = &rest[pos + key.len()..];
        let trimmed = after.trim_start();
        if boundary && trimmed.starts_with('=') {
            let v = trimmed[1..].trim_start();
            let quote = v.chars().next()?;
            if quote == '"' || quote == '\'' {
                let end = v[1..].find(quote)?;
                return Some(v[1..1 + end].to_owned());
            }
        }
        base += pos + key.len();
        rest = after;
    }
    None
}

// ===== DOCX =====

pub fn docx_text(data: &[u8]) -> Result<String, String> {
    let zip = read_zip(data)?;
    let xml = zip
        .get("word/document.xml")
        .ok_or("DOCX 里找不到 word/document.xml")?;
    let xml = String::from_utf8_lossy(xml);
    let mut out = String::new();
    let mut in_t = false;
    walk_xml(&xml, |name, closing, self_closing, _attrs, text| {
        if name.is_empty() {
            if in_t {
                out.push_str(text);
            }
            return;
        }
        match name {
            "w:t" if !closing && !self_closing => in_t = true,
            "w:t" if closing => in_t = false,
            "w:tab" if !closing => out.push('\t'),
            "w:br" | "w:cr" if !closing => out.push('\n'),
            "w:p" if closing => out.push('\n'),
            "w:tc" if closing => out.push('\t'),
            "w:tr" if closing => out.push('\n'),
            _ => {}
        }
    });
    Ok(out.replace('\r', "")
        .split('\n')
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n"))
}

// ===== PPTX =====

pub fn pptx_pages(data: &[u8]) -> Result<Vec<String>, String> {
    let zip = read_zip(data)?;
    let mut slides: Vec<(usize, String)> = Vec::new();
    for (name, bytes) in &zip {
        let Some(rest) = name.strip_prefix("ppt/slides/slide") else {
            continue;
        };
        let Some(num) = rest.strip_suffix(".xml").and_then(|s| s.parse::<usize>().ok()) else {
            continue;
        };
        let xml = String::from_utf8_lossy(bytes);
        let mut out = String::new();
        let mut in_t = false;
        walk_xml(&xml, |n, closing, self_closing, _attrs, text| {
            if n.is_empty() {
                if in_t {
                    out.push_str(text);
                }
                return;
            }
            match n {
                "a:t" if !closing && !self_closing => in_t = true,
                "a:t" if closing => in_t = false,
                "a:br" if !closing => out.push('\n'),
                "a:p" if closing => out.push('\n'),
                _ => {}
            }
        });
        slides.push((num, out));
    }
    if slides.is_empty() {
        return Err("PPTX 里没找到幻灯片文字".into());
    }
    slides.sort_by_key(|(n, _)| *n);
    Ok(slides
        .into_iter()
        .map(|(_, t)| {
            t.replace('\r', "")
                .split('\n')
                .map(|l| l.trim_end())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect())
}

// ===== XLSX =====

fn col_index(cell_ref: &str) -> Option<usize> {
    let mut n = 0usize;
    let mut any = false;
    for c in cell_ref.chars() {
        if c.is_ascii_alphabetic() {
            any = true;
            n = n * 26 + (c.to_ascii_uppercase() as u8 - b'A' + 1) as usize;
        } else {
            break;
        }
    }
    if any {
        Some(n - 1)
    } else {
        None
    }
}

pub fn xlsx_pages(data: &[u8]) -> Result<Vec<String>, String> {
    let zip = read_zip(data)?;
    // 共享字符串
    let mut shared: Vec<String> = Vec::new();
    if let Some(sst) = zip.get("xl/sharedStrings.xml") {
        let xml = String::from_utf8_lossy(sst);
        let mut in_si = false;
        let mut in_t = false;
        let mut cur = String::new();
        walk_xml(&xml, |n, closing, self_closing, _attrs, text| {
            if n.is_empty() {
                if in_t {
                    cur.push_str(text);
                }
                return;
            }
            match n {
                "si" if !closing && !self_closing => {
                    in_si = true;
                    cur.clear();
                }
                "si" if closing => {
                    if in_si {
                        shared.push(cur.clone());
                    }
                    in_si = false;
                }
                "t" if !closing && !self_closing => in_t = true,
                "t" if closing => in_t = false,
                _ => {}
            }
        });
    }
    let mut sheets: Vec<(usize, String)> = Vec::new();
    for (name, bytes) in &zip {
        let Some(rest) = name.strip_prefix("xl/worksheets/sheet") else {
            continue;
        };
        let Some(num) = rest.strip_suffix(".xml").and_then(|s| s.parse::<usize>().ok()) else {
            continue;
        };
        let xml = String::from_utf8_lossy(bytes);
        let mut rows: Vec<String> = Vec::new();
        let mut cells: Vec<String> = Vec::new();
        let mut cell_type = String::new();
        let mut cell_ref = String::new();
        let mut in_cell = false;
        let mut in_v = false;
        let mut in_is = false;
        let mut in_t = false;
        let mut value = String::new();
        let mut inline_text = String::new();
        let flush_cell = |cell_ref: &str,
                          cell_type: &str,
                          value: &str,
                          inline_text: &str,
                          cells: &mut Vec<String>| {
            let v = if cell_type == "inlineStr" {
                inline_text.to_string()
            } else if cell_type == "s" {
                value
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared.get(i).cloned())
                    .unwrap_or_default()
            } else {
                value.to_string()
            };
            let idx = col_index(cell_ref).unwrap_or(cells.len());
            let idx = idx.min(512);
            if cells.len() <= idx {
                cells.resize(idx + 1, String::new());
            }
            cells[idx] = v.replace(['\t', '\n', '\r'], " ").trim().to_string();
        };
        walk_xml(&xml, |n, closing, self_closing, attrs, text| {
            if n.is_empty() {
                if in_v {
                    value.push_str(text);
                }
                if in_t {
                    inline_text.push_str(text);
                }
                return;
            }
            match n {
                "c" if !closing => {
                    in_cell = true;
                    cell_type = attr(attrs, "t").unwrap_or_default();
                    cell_ref = attr(attrs, "r").unwrap_or_default();
                    value.clear();
                    inline_text.clear();
                }
                "c" if closing => {
                    if in_cell {
                        flush_cell(&cell_ref, &cell_type, &value, &inline_text, &mut cells);
                    }
                    in_cell = false;
                }
                "v" if !closing && !self_closing => in_v = true,
                "v" if closing => in_v = false,
                "is" if !closing && !self_closing => in_is = true,
                "is" if closing => in_is = false,
                "t" if !closing && !self_closing => in_t = true,
                "t" if closing => in_t = false,
                "row" if closing => {
                    while cells.last().map(|s| s.is_empty()).unwrap_or(false) {
                        cells.pop();
                    }
                    rows.push(cells.join("\t"));
                    cells.clear();
                }
                _ => {}
            }
            let _ = in_is;
        });
        let _ = &mut in_cell;
        while rows.last().map(|s| s.is_empty()).unwrap_or(false) {
            rows.pop();
        }
        sheets.push((num, rows.join("\n")));
    }
    if sheets.is_empty() {
        return Err("XLSX 里没找到工作表".into());
    }
    sheets.sort_by_key(|(n, _)| *n);
    Ok(sheets.into_iter().map(|(_, t)| t).collect())
}


// ===== 文字 → PDF =====

const A4_W: f32 = 595.0;
const A4_H: f32 = 842.0;
const MARGIN: f32 = 48.0;
const FONT_SIZE: f32 = 11.0;
const LINE_H: f32 = 16.0;
const MAX_PAGES: usize = 600;

/// 把逻辑页文字排成 A4 PDF 字节（内嵌系统中文字体子集，可直接用 kurisupdf 打开批注）。
pub fn text_pages_to_pdf(title: &str, logical_pages: &[String]) -> Result<Vec<u8>, String> {
    let mut doc = Document::with_version("1.7");
    let cjk = CjkFont::new(&mut doc);
    let max_w = A4_W - MARGIN * 2.0;
    let top_y = A4_H - MARGIN - FONT_SIZE;
    let lines_per_page = (((A4_H - MARGIN * 2.0) / LINE_H).floor() as usize).max(1);

    let mut pages_content: Vec<Vec<String>> = Vec::new();
    for logical in logical_pages {
        let mut wrapped: Vec<String> = Vec::new();
        for raw in logical.replace('\r', "").split('\n') {
            let line = raw.replace('\t', "    ");
            if line.trim().is_empty() {
                wrapped.push(String::new());
                continue;
            }
            let mut cur = String::new();
            let mut cur_w = 0.0f32;
            for ch in line.chars() {
                let cw = cjk.text_width(ch.encode_utf8(&mut [0u8; 4]), FONT_SIZE);
                if !cur.is_empty() && cur_w + cw > max_w {
                    wrapped.push(std::mem::take(&mut cur));
                    cur_w = 0.0;
                }
                cur.push(ch);
                cur_w += cw;
            }
            if !cur.is_empty() {
                wrapped.push(cur);
            }
        }
        if wrapped.is_empty() {
            wrapped.push(String::new());
        }
        for chunk in wrapped.chunks(lines_per_page) {
            if pages_content.len() >= MAX_PAGES {
                break;
            }
            pages_content.push(chunk.to_vec());
        }
    }
    if pages_content.is_empty() {
        pages_content.push(vec![String::new()]);
    }

    let mut page_ids = Vec::new();
    for lines in &pages_content {
        let mut ops = String::from("BT\n");
        let mut y = top_y;
        for line in lines {
            if !line.is_empty() {
                ops.push_str(&format!("/{} {FONT_SIZE:.2} Tf\n", cjk.res_name));
                ops.push_str(&format!("1 0 0 1 {MARGIN:.2} {y:.2} Tm\n"));
                ops.push_str(&cjk.encode(line));
                ops.push_str(" Tj\n");
            }
            y -= LINE_H;
        }
        ops.push_str("ET\n");
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            ops.into_bytes(),
        ));
        let at = crate::pdfedit::insert_blank_page(&mut doc, usize::MAX, A4_W, A4_H)
            .map_err(|e| format!("生成页面失败：{e}"))?;
        let ids = crate::pdfedit::page_ids(&doc);
        let page_id = *ids
            .get(at)
            .ok_or("生成页面失败：找不到刚插入的页")?;
        if let Ok(page) = doc.get_object_mut(page_id).and_then(|o| o.as_dict_mut()) {
            page.set("Contents", Object::Reference(content_id));
            page.set(
                "Resources",
                dictionary! {
                    "Font" => dictionary! { cjk.res_name => cjk.font_ref.clone() }
                },
            );
        }
        page_ids.push(page_id);
    }
    let _ = title;
    let _ = page_ids;
    cjk.finalize(&mut doc);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)
        .map_err(|e| format!("保存 PDF 失败：{e}"))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_entities_decode() {
        assert_eq!(decode_xml("a&amp;b &#x4e2d;&#25991; &lt;x&gt;"), "a&b 中文 <x>");
    }

    fn stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        // 造一个最小 stored ZIP（无压缩），用于测试解析器。
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let off = out.len() as u32;
            let nb = name.as_bytes();
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // store
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0u16.to_le_bytes()); // date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(nb);
            out.extend_from_slice(data);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes()); // store
            central.extend_from_slice(&0u16.to_le_bytes()); // time
            central.extend_from_slice(&0u16.to_le_bytes()); // date
            central.extend_from_slice(&0u32.to_le_bytes()); // crc
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(nb);
        }
        let c_off = out.len() as u32;
        let c_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&c_size.to_le_bytes());
        out.extend_from_slice(&c_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn docx_text_extracts_paragraphs() {
        let xml = br#"<w:document><w:body><w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t xml:space="preserve"> world</w:t></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:body></w:document>"#;
        let zip = stored_zip(&[("word/document.xml", xml)]);
        let text = docx_text(&zip).unwrap();
        assert!(text.contains("Hello world"));
        assert!(text.contains("Second"));
    }

    #[test]
    fn pdf_is_valid_and_contains_pages() {
        let pdf = text_pages_to_pdf("测试", &["第一行\n第二行".into(), "第二页".into()]).unwrap();
        assert_eq!(&pdf[..5], b"%PDF-");
        // 用 lopdf 重新打开确认页数
        let doc = Document::load_mem(&pdf).unwrap();
        assert_eq!(doc.get_pages().len(), 2);
    }

    #[test]
    fn xlsx_cells_extract() {
        let sheet = br#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42</v></c></row></sheetData></worksheet>"#;
        let sst = "<sst><si><t>名称</t></si></sst>".as_bytes();
        let zip = stored_zip(&[("xl/sharedStrings.xml", sst), ("xl/worksheets/sheet1.xml", sheet)]);
        let pages = xlsx_pages(&zip).unwrap();
        assert_eq!(pages.len(), 1);
        assert!(pages[0].contains("名称"));
        assert!(pages[0].contains("42"));
    }
}
