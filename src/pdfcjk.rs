//! 导出标注时用的中文字体：把系统黑体（simhei.ttf）按实际用到的字做子集后嵌进
//! PDF 的 Type0/CIDFontType2，保证任何阅读器都能正确显示中文，同时不显著增大文件；
//! 找不到可用系统字体时退回阅读器自带的 Adobe 中文字体（STSong-Light）。

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::Path;

use lopdf::{dictionary, Document, Object, Stream};

struct Ttf {
    data: Vec<u8>,
    cmap_off: usize,
    cmap_fmt: u16,
    tables: HashMap<[u8; 4], (usize, usize)>,
    units_per_em: u16,
    num_hmetrics: u16,
    num_glyphs: u16,
    bbox: [i16; 4],
    ascender: i16,
    descender: i16,
}

fn be16(b: &[u8], o: usize) -> Option<u16> {
    o.checked_add(2)?;
    Some(u16::from_be_bytes([*b.get(o)?, *b.get(o + 1)?]))
}
fn be16s(b: &[u8], o: usize) -> Option<i16> {
    be16(b, o).map(|v| v as i16)
}
fn be32(b: &[u8], o: usize) -> Option<u32> {
    o.checked_add(4)?;
    Some(u32::from_be_bytes([
        *b.get(o)?,
        *b.get(o + 1)?,
        *b.get(o + 2)?,
        *b.get(o + 3)?,
    ]))
}

fn font_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut i = 0;
    while i < data.len() {
        let a = *data.get(i).unwrap_or(&0) as u32;
        let b = *data.get(i + 1).unwrap_or(&0) as u32;
        let c = *data.get(i + 2).unwrap_or(&0) as u32;
        let d = *data.get(i + 3).unwrap_or(&0) as u32;
        sum = sum.wrapping_add((a << 24) | (b << 16) | (c << 8) | d);
        i += 4;
    }
    sum
}

impl Ttf {
    fn parse(data: Vec<u8>) -> Option<Self> {
        if be32(&data, 0)? != 0x0001_0000 {
            return None;
        }
        let n = be16(&data, 4)? as usize;
        let mut tables = HashMap::new();
        for i in 0..n {
            let rec = 12 + i * 16;
            let tag: [u8; 4] = data.get(rec..rec + 4)?.try_into().ok()?;
            let off = be32(&data, rec + 8)? as usize;
            let len = be32(&data, rec + 12)? as usize;
            tables.insert(tag, (off, len));
        }
        let (cmap, _) = *tables.get(b"cmap")?;
        let (head, _) = *tables.get(b"head")?;
        let (hhea, _) = *tables.get(b"hhea")?;
        let (maxp, _) = *tables.get(b"maxp")?;
        if !tables.contains_key(b"hmtx") {
            return None;
        }
        // 优先 cmap format 12（覆盖非 BMP），否则 format 4（BMP）
        let subtables = be16(&data, cmap + 2)? as usize;
        let mut best: Option<(usize, u16, u8)> = None;
        for i in 0..subtables {
            let rec = cmap + 4 + i * 8;
            let plat = be16(&data, rec)?;
            let enc = be16(&data, rec + 2)?;
            let off = cmap + be32(&data, rec + 4)? as usize;
            let fmt = be16(&data, off)?;
            let score = match (fmt, plat, enc) {
                (12, 3, 10) | (12, 0, _) => 4,
                (12, _, _) => 3,
                (4, 3, 1) | (4, 0, _) => 2,
                (4, _, _) => 1,
                _ => 0,
            };
            if score > 0 && best.map(|(_, _, s)| score > s).unwrap_or(true) {
                best = Some((off, fmt, score));
            }
        }
        let (cmap_off, cmap_fmt, _) = best?;
        let units_per_em = be16(&data, head + 18)?;
        let bbox = [
            be16s(&data, head + 36)?,
            be16s(&data, head + 38)?,
            be16s(&data, head + 40)?,
            be16s(&data, head + 42)?,
        ];
        let ascender = be16s(&data, hhea + 4)?;
        let descender = be16s(&data, hhea + 6)?;
        let num_hmetrics = be16(&data, hhea + 34)?;
        let num_glyphs = be16(&data, maxp + 4)?;
        Some(Self {
            data,
            cmap_off,
            cmap_fmt,
            tables,
            units_per_em,
            num_hmetrics,
            num_glyphs,
            bbox,
            ascender,
            descender,
        })
    }

    fn glyph_id(&self, ch: char) -> u16 {
        let cp = ch as u32;
        let d = &self.data;
        let off = self.cmap_off;
        let gid = match self.cmap_fmt {
            12 => {
                let groups = be16(d, off + 12).unwrap_or(0) as usize;
                let base = off + 16;
                let mut lo = 0usize;
                let mut hi = groups;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let p = base + mid * 12;
                    let start = be32(d, p).unwrap_or(0xFFFF_FFFF);
                    let end = be32(d, p + 4).unwrap_or(0);
                    if cp < start {
                        hi = mid;
                    } else if cp > end {
                        lo = mid + 1;
                    } else {
                        let g = be32(d, p + 8).unwrap_or(0);
                        return ((g + cp - start) as u16).min(self.num_glyphs);
                    }
                }
                0
            }
            4 => {
                if cp > 0xFFFF {
                    return 0;
                }
                let seg2 = be16(d, off + 6).unwrap_or(0) as usize;
                let seg = seg2 / 2;
                let end_off = off + 14;
                let start_off = end_off + seg2 + 2;
                let delta_off = start_off + seg2;
                let range_off = delta_off + seg2;
                let c = cp as u16;
                for i in 0..seg {
                    let end = be16(d, end_off + i * 2).unwrap_or(0xFFFF);
                    if c <= end {
                        let start = be16(d, start_off + i * 2).unwrap_or(0);
                        if c < start {
                            return 0;
                        }
                        let delta = be16(d, delta_off + i * 2).unwrap_or(0);
                        let ro = be16(d, range_off + i * 2).unwrap_or(0);
                        if ro == 0 {
                            return c.wrapping_add(delta);
                        }
                        let pos = range_off + i * 2 + ro as usize + (c - start) as usize * 2;
                        let g = be16(d, pos).unwrap_or(0);
                        if g == 0 {
                            return 0;
                        }
                        return g.wrapping_add(delta);
                    }
                }
                0
            }
            _ => 0,
        };
        if gid >= self.num_glyphs {
            0
        } else {
            gid
        }
    }

    fn advance(&self, gid: u16) -> u16 {
        let (hmtx, _) = self.tables[b"hmtx"];
        let n = self.num_hmetrics as usize;
        let idx = (gid as usize).min(n.saturating_sub(1));
        be16(&self.data, hmtx + idx * 4).unwrap_or(self.units_per_em)
    }

    fn glyph_slice(&self, gid: u16) -> Option<&[u8]> {
        let (loca, loca_len) = *self.tables.get(b"loca")?;
        let (glyf, glyf_len) = *self.tables.get(b"glyf")?;
        let (head, _) = *self.tables.get(b"head")?;
        let long = be16(&self.data, head + 50)? != 0;
        let g = gid as usize;
        let (a, b) = if long {
            if (g + 2) * 4 > loca_len {
                return None;
            }
            (
                be32(&self.data, loca + g * 4)? as usize,
                be32(&self.data, loca + (g + 1) * 4)? as usize,
            )
        } else {
            if (g + 2) * 2 > loca_len {
                return None;
            }
            (
                be16(&self.data, loca + g * 2)? as usize * 2,
                be16(&self.data, loca + (g + 1) * 2)? as usize * 2,
            )
        };
        if b <= a || b > glyf_len {
            return Some(&[]);
        }
        self.data.get(glyf + a..glyf + b)
    }

    /// 收集复合字形引用的组件字形。
    fn component_gids(glyph: &[u8]) -> Vec<u16> {
        let mut out = Vec::new();
        if glyph.len() < 10 || be16s(glyph, 0).unwrap_or(0) >= 0 {
            return out;
        }
        let mut p = 10usize;
        loop {
            let Some(flags) = be16(glyph, p) else { break };
            let Some(comp) = be16(glyph, p + 2) else { break };
            out.push(comp);
            p += 4;
            p += if flags & 0x0001 != 0 { 4 } else { 2 };
            if flags & 0x0008 != 0 {
                p += 2;
            } else if flags & 0x0040 != 0 {
                p += 4;
            } else if flags & 0x0080 != 0 {
                p += 8;
            }
            if flags & 0x0020 == 0 {
                break;
            }
        }
        out
    }

    /// 按用到的字形做子集，返回 (新 TTF 字节, 原 GID→新 GID 映射)。
    fn subset(&self, used: &HashMap<u16, u16>) -> Option<(Vec<u8>, HashMap<u16, u16>)> {
        let old_gids: BTreeSet<u16> = used.values().copied().collect();
        // 递归收起组件字形
        let mut needed: BTreeSet<u16> = BTreeSet::new();
        let mut stack: Vec<u16> = old_gids.iter().copied().collect();
        stack.push(0);
        while let Some(g) = stack.pop() {
            if g >= self.num_glyphs || !needed.insert(g) {
                continue;
            }
            if let Some(sl) = self.glyph_slice(g) {
                for c in Self::component_gids(sl) {
                    if !needed.contains(&c) {
                        stack.push(c);
                    }
                }
            }
        }
        let ordered: Vec<u16> = needed.into_iter().collect();
        // 保证 gid 0 固定排第一
        let mut new_of: HashMap<u16, u16> = HashMap::new();
        let mut order: Vec<u16> = Vec::with_capacity(ordered.len());
        order.push(0);
        new_of.insert(0, 0);
        for g in ordered {
            if g == 0 {
                continue;
            }
            let ng = order.len() as u16;
            order.push(g);
            new_of.insert(g, ng);
        }
        if order.len() > u16::MAX as usize {
            return None;
        }

        // glyf + loca
        let mut glyf = Vec::new();
        let mut loca: Vec<u32> = Vec::with_capacity(order.len() + 1);
        for (new_gid, old_gid) in order.iter().enumerate() {
            loca.push(glyf.len() as u32);
            let Some(sl) = self.glyph_slice(*old_gid) else {
                continue;
            };
            if sl.is_empty() {
                continue;
            }
            if be16s(sl, 0).unwrap_or(0) < 0 {
                // 复合字形：复制并替换组件 GID
                let mut patched = sl.to_vec();
                let mut p = 10usize;
                while p + 4 <= patched.len() {
                    let Some(flags) = be16(&patched, p) else { break };
                    let Some(comp) = be16(&patched, p + 2) else { break };
                    let ng = *new_of.get(&comp).unwrap_or(&0);
                    patched[p + 2..p + 4].copy_from_slice(&ng.to_be_bytes());
                    p += 4;
                    p += if flags & 0x0001 != 0 { 4 } else { 2 };
                    if flags & 0x0008 != 0 {
                        p += 2;
                    } else if flags & 0x0040 != 0 {
                        p += 4;
                    } else if flags & 0x0080 != 0 {
                        p += 8;
                    }
                    if flags & 0x0020 == 0 {
                        break;
                    }
                }
                glyf.extend_from_slice(&patched);
            } else {
                glyf.extend_from_slice(sl);
            }
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
            let _ = new_gid;
        }
        loca.push(glyf.len() as u32);
        let mut loca_bytes = Vec::with_capacity(loca.len() * 4);
        for off in &loca {
            loca_bytes.extend_from_slice(&off.to_be_bytes());
        }

        // hmtx：全部写成完整 long metric
        let (hmtx, _) = *self.tables.get(b"hmtx")?;
        let nhm = self.num_hmetrics as usize;
        let mut hmtx_bytes = Vec::with_capacity(order.len() * 4);
        for old_gid in &order {
            let g = *old_gid as usize;
            let (adv, lsb) = if g < nhm {
                (
                    be16(&self.data, hmtx + g * 4).unwrap_or(self.units_per_em),
                    be16s(&self.data, hmtx + g * 4 + 2).unwrap_or(0),
                )
            } else {
                let adv = if nhm > 0 {
                    be16(&self.data, hmtx + (nhm - 1) * 4).unwrap_or(self.units_per_em)
                } else {
                    self.units_per_em
                };
                let lsb = be16s(&self.data, hmtx + nhm * 4 + (g - nhm) * 2).unwrap_or(0);
                (adv, lsb)
            };
            hmtx_bytes.extend_from_slice(&adv.to_be_bytes());
            hmtx_bytes.extend_from_slice(&(lsb as u16).to_be_bytes());
        }

        // hhea / maxp / head 副本
        let (hhea_off, hhea_len) = *self.tables.get(b"hhea")?;
        let mut hhea = self.data.get(hhea_off..hhea_off + hhea_len)?.to_vec();
        hhea[34..36].copy_from_slice(&(order.len() as u16).to_be_bytes());
        let (maxp_off, maxp_len) = *self.tables.get(b"maxp")?;
        let mut maxp = self.data.get(maxp_off..maxp_off + maxp_len)?.to_vec();
        maxp[4..6].copy_from_slice(&(order.len() as u16).to_be_bytes());
        let (head_off, head_len) = *self.tables.get(b"head")?;
        let mut head = self.data.get(head_off..head_off + head_len)?.to_vec();
        head[8..12].copy_from_slice(&0u32.to_be_bytes()); // checkSumAdjustment
        head[50..52].copy_from_slice(&1u16.to_be_bytes()); // long loca

        // cmap：format 12，把实际用到的字符（CID=Unicode 码位）映射到新 GID
        let mut char_map: Vec<(u16, u16)> = used
            .iter()
            .map(|(cid, old)| (*cid, *new_of.get(old).unwrap_or(&0)))
            .collect();
        char_map.sort_unstable_by_key(|(cid, _)| *cid);
        let mut cmap_bytes = Vec::new();
        cmap_bytes.extend_from_slice(&0u16.to_be_bytes()); // version
        cmap_bytes.extend_from_slice(&1u16.to_be_bytes()); // numTables
        cmap_bytes.extend_from_slice(&3u16.to_be_bytes()); // platform 3
        cmap_bytes.extend_from_slice(&10u16.to_be_bytes()); // encoding 10
        cmap_bytes.extend_from_slice(&12u32.to_be_bytes()); // subtable offset
        let sub_len = 16u32 + char_map.len() as u32 * 12;
        cmap_bytes.extend_from_slice(&12u16.to_be_bytes()); // format 12
        cmap_bytes.extend_from_slice(&0u16.to_be_bytes()); // reserved
        cmap_bytes.extend_from_slice(&sub_len.to_be_bytes());
        cmap_bytes.extend_from_slice(&0u32.to_be_bytes()); // language
        cmap_bytes.extend_from_slice(&(char_map.len() as u32).to_be_bytes());
        for (cid, gid) in char_map {
            cmap_bytes.extend_from_slice(&(cid as u32).to_be_bytes());
            cmap_bytes.extend_from_slice(&(cid as u32).to_be_bytes());
            cmap_bytes.extend_from_slice(&(gid as u32).to_be_bytes());
        }

        let mut tables_out: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        tables_out.push((*b"cmap", cmap_bytes));
        tables_out.push((*b"glyf", glyf));
        tables_out.push((*b"head", head));
        tables_out.push((*b"hhea", hhea));
        tables_out.push((*b"hmtx", hmtx_bytes));
        tables_out.push((*b"loca", loca_bytes));
        tables_out.push((*b"maxp", maxp));
        for tag in [b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"prep", b"gasp"] {
            if let Some((off, len)) = self.tables.get(tag) {
                if let Some(sl) = self.data.get(*off..*off + *len) {
                    tables_out.push((*tag, sl.to_vec()));
                }
            }
        }
        tables_out.sort_by(|a, b| a.0.cmp(&b.0));

        let n = tables_out.len() as u16;
        let mut entry_selector = 0u16;
        while (1u16 << (entry_selector + 1)) <= n && entry_selector < 15 {
            entry_selector += 1;
        }
        let search_range = (1u16 << entry_selector) * 16;
        let range_shift = n * 16 - search_range;
        let mut out = Vec::new();
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&n.to_be_bytes());
        out.extend_from_slice(&search_range.to_be_bytes());
        out.extend_from_slice(&entry_selector.to_be_bytes());
        out.extend_from_slice(&range_shift.to_be_bytes());
        let dir_off = out.len();
        out.resize(dir_off + tables_out.len() * 16, 0);
        let mut offsets = Vec::new();
        for (i, (tag, data)) in tables_out.iter().enumerate() {
            while out.len() % 4 != 0 {
                out.push(0);
            }
            let off = out.len() as u32;
            offsets.push(off);
            out.extend_from_slice(data);
            let rec = dir_off + i * 16;
            out[rec..rec + 4].copy_from_slice(tag);
            out[rec + 4..rec + 8].copy_from_slice(&font_checksum(data).to_be_bytes());
            out[rec + 8..rec + 12].copy_from_slice(&off.to_be_bytes());
            out[rec + 12..rec + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        }
        while out.len() % 4 != 0 {
            out.push(0);
        }
        // 校验和修正
        let total = font_checksum(&out);
        let adj = 0xB1B0_AFBAu32.wrapping_sub(total);
        let head_idx = tables_out.iter().position(|(t, _)| *t == *b"head")?;
        let head_off_in_font = offsets[head_idx] as usize + 8;
        out[head_off_in_font..head_off_in_font + 4].copy_from_slice(&adj.to_be_bytes());

        Some((out, new_of))
    }
}

enum Mode {
    Embedded(Ttf),
    Standard,
}

pub struct CjkFont {
    pub res_name: &'static str,
    pub font_ref: Object,
    cid_id: Option<lopdf::ObjectId>,
    ff_id: Option<lopdf::ObjectId>,
    mode: Mode,
    /// cid(=字符 Unicode BMP 码位) -> 原字体 GID
    used: RefCell<HashMap<u16, u16>>,
}

/// 在字体目录里找可嵌入的单一 TTF（simhei 优先，其次 Deng）。
fn find_font() -> Option<Vec<u8>> {
    let dirs = [
        std::env::var_os("WINDIR")
            .map(|w| Path::new(&w).join("Fonts"))
            .unwrap_or_else(|| Path::new(r"C:\Windows\Fonts").to_path_buf()),
    ];
    for d in dirs {
        for name in ["simhei.ttf", "Deng.ttf", "simkai.ttf", "simfang.ttf"] {
            let p = d.join(name);
            if let Ok(data) = std::fs::read(&p) {
                if Ttf::parse(data.clone()).is_some() {
                    return Some(data);
                }
            }
        }
    }
    None
}

impl CjkFont {
    pub fn new(doc: &mut Document) -> Self {
        if let Some(data) = find_font() {
            if let Some(ttf) = Ttf::parse(data) {
                let ff_id = doc.add_object(Stream::new(
                    dictionary! { "Length1" => 0 },
                    Vec::new(),
                ));
                let scale = 1000.0 / ttf.units_per_em.max(1) as f32;
                let bbox = ttf.bbox.map(|v| (v as f32 * scale).round() as i64);
                let desc = dictionary! {
                    "Type" => "FontDescriptor",
                    "FontName" => "SimHei",
                    "Flags" => 4,
                    "FontBBox" => vec![bbox[0].into(), bbox[1].into(), bbox[2].into(), bbox[3].into()],
                    "ItalicAngle" => 0,
                    "Ascent" => ((ttf.ascender as f32) * scale).round() as i64,
                    "Descent" => ((ttf.descender as f32) * scale).round() as i64,
                    "CapHeight" => ((ttf.ascender as f32) * scale).round() as i64,
                    "StemV" => 80,
                    "FontFile2" => Object::Reference(ff_id),
                };
                let desc_id = doc.add_object(desc);
                let cid = dictionary! {
                    "Type" => "Font",
                    "Subtype" => "CIDFontType2",
                    "BaseFont" => "SimHei",
                    "CIDSystemInfo" => dictionary! {
                        "Registry" => Object::string_literal("Adobe"),
                        "Ordering" => Object::string_literal("Identity"),
                        "Supplement" => 0,
                    },
                    "FontDescriptor" => Object::Reference(desc_id),
                    "CIDToGIDMap" => Object::Reference(ff_id),
                    "DW" => 1000,
                };
                let cid_id = doc.add_object(cid);
                let type0 = dictionary! {
                    "Type" => "Font",
                    "Subtype" => "Type0",
                    "BaseFont" => "SimHei",
                    "Encoding" => "Identity-H",
                    "DescendantFonts" => vec![Object::Reference(cid_id)],
                };
                let type0_id = doc.add_object(type0);
                return Self {
                    res_name: "KurisuCN",
                    font_ref: Object::Reference(type0_id),
                    cid_id: Some(cid_id),
                    ff_id: Some(ff_id),
                    mode: Mode::Embedded(ttf),
                    used: RefCell::new(HashMap::new()),
                };
            }
        }
        // 没有可用系统字体：用阅读器自带的 Adobe 中文字体（STSong-Light）
        let cid_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "CIDFontType0",
            "BaseFont" => "STSong-Light",
            "CIDSystemInfo" => dictionary! {
                "Registry" => Object::string_literal("Adobe"),
                "Ordering" => Object::string_literal("GB1"),
                "Supplement" => 4,
            },
            "FontDescriptor" => dictionary! {
                "Type" => "FontDescriptor",
                "FontName" => "STSong-Light",
                "Flags" => 6,
                "FontBBox" => vec![(-25).into(), (-254).into(), 1000.into(), 880.into()],
                "ItalicAngle" => 0,
                "Ascent" => 880,
                "Descent" => -120,
                "CapHeight" => 880,
                "StemV" => 80,
            },
            "DW" => 1000,
        });
        let type0 = dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "BaseFont" => "STSong-Light",
            "Encoding" => "UniGB-UCS2-H",
            "DescendantFonts" => vec![Object::Reference(cid_id)],
        };
        let type0_id = doc.add_object(type0);
        Self {
            res_name: "KurisuCN",
            font_ref: Object::Reference(type0_id),
            cid_id: Some(cid_id),
            ff_id: None,
            mode: Mode::Standard,
            used: RefCell::new(HashMap::new()),
        }
    }

    /// 把文字编码成外观流里可直接 `Tj` 的十六进制字符串（Identity-H CIDs）。
    pub fn encode(&self, text: &str) -> String {
        let mut hex = String::with_capacity(2 + text.len() * 4);
        hex.push('<');
        match &self.mode {
            Mode::Embedded(ttf) => {
                for ch in text.chars() {
                    let c = if (ch as u32) <= 0xFFFF { ch } else { '?' };
                    let cid = c as u16;
                    let gid = ttf.glyph_id(c);
                    self.used.borrow_mut().insert(cid, gid);
                    hex.push_str(&format!("{cid:04X}"));
                }
            }
            Mode::Standard => {
                for u in text.encode_utf16() {
                    hex.push_str(&format!("{u:04X}"));
                }
            }
        }
        hex.push('>');
        hex
    }

    pub fn text_width(&self, text: &str, size: f32) -> f32 {
        match &self.mode {
            Mode::Embedded(ttf) => {
                let sum: f32 = text
                    .chars()
                    .map(|ch| ttf.advance(ttf.glyph_id(ch)) as f32 / ttf.units_per_em.max(1) as f32)
                    .sum();
                sum * size
            }
            Mode::Standard => text.chars().count() as f32 * size,
        }
    }

    /// 把实际用到的字形做成子集嵌入，并写 /CIDToGIDMap、/W。
    pub fn finalize(self, doc: &mut Document) {
        if let (Mode::Embedded(ttf), Some(cid_id), Some(ff_id)) = (&self.mode, self.cid_id, self.ff_id) {
            let used = self.used.borrow();
            let Some((font_bytes, new_of)) = ttf.subset(&used) else {
                return;
            };
            let max_cid = used.keys().copied().max().unwrap_or(0) as usize;
            let mut map = vec![0u8; (max_cid + 1) * 2];
            for (cid, old_gid) in used.iter() {
                let ng = *new_of.get(old_gid).unwrap_or(&0);
                let p = (*cid as usize) * 2;
                map[p..p + 2].copy_from_slice(&ng.to_be_bytes());
            }

            // 重新生成字体文件流（子集）
            let compressed = {
                let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(&font_bytes).ok();
                enc.finish().unwrap_or_default()
            };
            let mut font_stream = Stream::new(
                dictionary! { "Length1" => font_bytes.len() as i64 },
                compressed,
            );
            font_stream
                .dict
                .set("Filter", Object::Name(b"FlateDecode".to_vec()));
            doc.objects.insert(ff_id, Object::Stream(font_stream));

            // CIDToGIDMap 流
            let map_compressed = {
                let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(&map).ok();
                enc.finish().unwrap_or_default()
            };
            let mut map_stream = Stream::new(dictionary! {}, map_compressed);
            map_stream
                .dict
                .set("Filter", Object::Name(b"FlateDecode".to_vec()));
            let map_id = doc.add_object(map_stream);

            let scale = 1000.0 / ttf.units_per_em.max(1) as f32;
            let mut arr: Vec<Object> = Vec::with_capacity(used.len() * 3);
            let mut ids: Vec<u16> = used.keys().copied().collect();
            ids.sort_unstable();
            for cid in ids {
                let gid = *used.get(&cid).unwrap_or(&0);
                let w = ttf.advance(gid);
                arr.push(Object::Integer(cid as i64));
                arr.push(Object::Array(vec![Object::Integer(
                    (w as f32 * scale).round() as i64,
                )]));
            }
            if let Ok(obj) = doc.get_object_mut(cid_id) {
                if let Ok(d) = obj.as_dict_mut() {
                    d.set("CIDToGIDMap", Object::Reference(map_id));
                    if !arr.is_empty() {
                        d.set("W", Object::Array(arr));
                    }
                }
            }
        }
    }
}
