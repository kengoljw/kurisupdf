//! AcroForm 表单读取、填写与写回（12.6）。
//!
//! 为什么自己解析而不用 pdfium 的表单接口：本程序只读渲染走的是
//! `FPDF_RenderPageBitmapWithMatrix`（flags=0，不画 Widget 注释），而且页面编辑/
//! 保存本来就是基于 lopdf 内存工作副本；顺手解析 `/AcroForm` 的字段树可以
//! **完全不碰 PDFium 锁**，慢机（T450）上也不会因为初始化表单环境卡住渲染线程。
//!
//! 支持范围（v1）：
//! - 文本域 `/Tx`（单行/多行/密码/只读/最大长度）
//! - 复选框 `/Btn`、单选组 `/Btn`（按 `/AS`/`/AP` 里的开状态识别）
//! - 下拉框 `/Ch`（Combo）与列表框（List，选项支持 `/Opt` 的 `[导出值, 显示值]`）
//! - 按钮/签名域只读展示
//!
//! 写回时同时更新字段 `/V`、Widget `/AS` 并生成标准 Form XObject 外观流
//! （`/AP /N`），这样 Acrobat / pdfium 等阅读器打开保存后的 PDF 也能看到新值。
//! 本程序画布上则用 egui 覆盖层绘制字段（中文也能正常显示）。

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use std::collections::HashMap;

/// 表单字段类型。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormKind {
    Text {
        multiline: bool,
        max_len: Option<u32>,
        password: bool,
    },
    Checkbox,
    Radio,
    Combo {
        editable: bool,
    },
    List {
        multiselect: bool,
    },
    PushButton,
    Signature,
    Unknown,
}

impl FormKind {
    pub fn label(&self) -> &'static str {
        match self {
            FormKind::Text { multiline: true, .. } => "多行文本",
            FormKind::Text { password: true, .. } => "密码文本",
            FormKind::Text { .. } => "文本",
            FormKind::Checkbox => "复选框",
            FormKind::Radio => "单选",
            FormKind::Combo { .. } => "下拉框",
            FormKind::List { .. } => "列表框",
            FormKind::PushButton => "按钮",
            FormKind::Signature => "签名",
            FormKind::Unknown => "未知",
        }
    }

    /// 是否支持在本程序里修改。
    pub fn editable(&self) -> bool {
        matches!(
            self,
            FormKind::Text { .. }
                | FormKind::Checkbox
                | FormKind::Radio
                | FormKind::Combo { .. }
                | FormKind::List { .. }
        )
    }
}

/// 下拉/列表选项：`value` 写回 `/V`，`label` 给人看。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormOption {
    pub value: String,
    pub label: String,
}

/// 一个 Widget 注释（同一字段可以有多块，如单选组的各个选项）。
#[derive(Clone, Debug)]
pub struct FormWidget {
    pub id: ObjectId,
    /// 0 起的页码
    pub page: usize,
    /// PDF 坐标 `[x0, y0, x1, y1]`（左下原点，单位点）
    pub rect: [f32; 4],
    /// 复选/单选在该 Widget 上的开状态名（关闭永远叫 `Off`）
    pub on_state: Option<String>,
}

/// 一个表单字段。值统一用字符串保存：
/// - 文本/下拉/列表：文本值（列表多选用换行分隔）
/// - 复选框：开状态名或 `Off`
/// - 单选：选中的开状态名或 `Off`
#[derive(Clone, Debug)]
pub struct FormField {
    pub field_id: ObjectId,
    pub name: String,
    pub kind: FormKind,
    pub widgets: Vec<FormWidget>,
    pub value: String,
    pub options: Vec<FormOption>,
    pub readonly: bool,
    pub required: bool,
}

impl FormField {
    /// 复选框当前是否勾上。
    pub fn is_checked(&self) -> bool {
        !self.value.is_empty()
            && !self.value.eq_ignore_ascii_case("off")
            && self.value != "0"
    }

    /// 该字段出现在哪些页（升序、去重）。
    pub fn pages(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.widgets.iter().map(|w| w.page).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// 当前值对应的显示文字（下拉/列表用 label）。
    pub fn display_value(&self) -> String {
        if let Some(o) = self.options.iter().find(|o| o.value == self.value) {
            o.label.clone()
        } else {
            self.value.clone()
        }
    }
}

// ===== PDF 对象小工具 =====

fn resolve<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Object> {
    doc.dereference(obj).ok().map(|(_, o)| o)
}

fn dict_of<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Dictionary> {
    resolve(doc, obj)?.as_dict().ok()
}

fn name_of<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    resolve(doc, dict.get(key).ok()?).and_then(|o| o.as_name().ok())
}

/// PDF 文本字符串（单字节 PDFDoc/UTF-8 或 UTF-16）解码成 Rust 字符串。
fn decode_text_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes
            .iter()
            .map(|&b| char::from_u32(b as u32).unwrap_or('?'))
            .collect(),
    }
}

fn object_text(doc: &Document, obj: &Object) -> String {
    let Some(o) = resolve(doc, obj) else {
        return String::new();
    };
    match o {
        Object::String(bytes, _) => decode_text_bytes(bytes),
        Object::Name(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        Object::Integer(i) => i.to_string(),
        Object::Real(r) => r.to_string(),
        Object::Boolean(b) => b.to_string(),
        Object::Array(items) => items
            .iter()
            .map(|it| object_text(doc, it))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// 值写成 PDF 文本字符串：纯 ASCII 直接用字面串，非 ASCII 用 UTF-16BE + BOM。
fn text_object(s: &str) -> Object {
    if s.is_ascii() {
        Object::string_literal(s.as_bytes().to_vec())
    } else {
        let mut b = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            b.extend_from_slice(&u.to_be_bytes());
        }
        Object::String(b, StringFormat::Literal)
    }
}

fn parse_rect(doc: &Document, obj: &Object) -> Option<[f32; 4]> {
    let arr = resolve(doc, obj)?.as_array().ok()?;
    if arr.len() < 4 {
        return None;
    }
    let mut v = [0.0f32; 4];
    for (i, slot) in v.iter_mut().enumerate() {
        let o = resolve(doc, &arr[i])?;
        *slot = o.as_float().ok()?;
    }
    let (x0, x1) = (v[0].min(v[2]), v[0].max(v[2]));
    let (y0, y1) = (v[1].min(v[3]), v[1].max(v[3]));
    Some([x0, y0, x1, y1])
}

/// 从 Widget 的 `/AP /N` 字典里取开状态名（不是 `Off` 的第一个键）。
fn widget_on_state(doc: &Document, wdict: &Dictionary) -> Option<String> {
    let ap = dict_of(doc, wdict.get(b"AP").ok()?)?;
    let n = dict_of(doc, ap.get(b"N").ok()?)?;
    for (k, _) in n.iter() {
        if k.as_slice() != b"Off" {
            return Some(String::from_utf8_lossy(k).into_owned());
        }
    }
    None
}

fn widget_as(doc: &Document, wdict: &Dictionary) -> Option<String> {
    let as_obj = wdict.get(b"AS").ok()?;
    let name = resolve(doc, as_obj)?.as_name().ok()?;
    Some(String::from_utf8_lossy(name).into_owned())
}

fn parse_options(doc: &Document, obj: &Object) -> Vec<FormOption> {
    let Some(arr) = resolve(doc, obj).and_then(|o| o.as_array().ok()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(o) = resolve(doc, item) else { continue };
        if let Ok(pair) = o.as_array() {
            if pair.is_empty() {
                continue;
            }
            let value = object_text(doc, &pair[0]);
            let label = if pair.len() > 1 {
                object_text(doc, &pair[1])
            } else {
                value.clone()
            };
            out.push(FormOption { value, label });
        } else {
            let s = object_text(doc, o);
            if !s.is_empty() {
                out.push(FormOption {
                    value: s.clone(),
                    label: s,
                });
            }
        }
    }
    out
}

// ===== 读取 =====

/// 从文档中提取全部表单字段（按页面注释出现顺序）。
pub fn extract_fields(doc: &Document) -> Vec<FormField> {
    let pages = doc.get_pages();
    // 页面对象 id → 0 起页码
    let page_index: HashMap<ObjectId, usize> = pages
        .iter()
        .enumerate()
        .map(|(i, (_no, id))| (*id, i))
        .collect();

    let mut order: Vec<ObjectId> = Vec::new();
    let mut by_id: HashMap<ObjectId, FormField> = HashMap::new();

    for (page_no, page_id) in pages.values().enumerate() {
        let page_id = *page_id;
        let Some(page_dict) = doc.get_object(page_id).ok().and_then(|o| o.as_dict().ok()) else {
            continue;
        };
        let Some(annots_obj) = page_dict.get(b"Annots").ok() else {
            continue;
        };
        let Some(annots) = resolve(doc, annots_obj).and_then(|o| o.as_array().ok()) else {
            continue;
        };
        for annot in annots {
            let wid = match annot {
                Object::Reference(id) => *id,
                _ => continue,
            };
            let Some(wdict) = doc.get_object(wid).ok().and_then(|o| o.as_dict().ok()) else {
                continue;
            };
            if wdict
                .get(b"Subtype")
                .ok()
                .and_then(|o| resolve(doc, o))
                .and_then(|o| o.as_name().ok())
                != Some(b"Widget")
            {
                continue;
            }
            let Some(rect) = wdict.get(b"Rect").ok().and_then(|o| parse_rect(doc, o)) else {
                continue;
            };

            // 沿 /Parent 向上找到字段根；chain[0] 是 Widget，最后一个是最上层字段
            let mut chain: Vec<(Option<ObjectId>, &Dictionary)> = vec![(Some(wid), wdict)];
            let mut cur = wdict;
            for _ in 0..32 {
                let Some(parent_obj) = cur.get(b"Parent").ok() else {
                    break;
                };
                let pid = parent_obj.as_reference().ok();
                let Some(parent) = dict_of(doc, parent_obj) else {
                    break;
                };
                chain.push((pid, parent));
                cur = parent;
            }
            let field_id = chain
                .last()
                .and_then(|(id, _)| *id)
                .filter(|id| *id != wid)
                .unwrap_or(wid);

            // 全名：root → widget 各层的 /T 用 . 连接
            let mut parts: Vec<String> = Vec::new();
            for (_, d) in chain.iter().rev() {
                if let Some(t) = d.get(b"T").ok() {
                    let s = object_text(doc, t);
                    if !s.is_empty() {
                        parts.push(s);
                    }
                }
            }
            let name = if parts.is_empty() {
                format!("字段_{}_{}", wid.0, wid.1)
            } else {
                parts.join(".")
            };

            // 继承属性：root → widget，子层有就用子层的
            let mut ft: Option<Vec<u8>> = None;
            let mut ff: i64 = 0;
            let mut v_obj: Option<&Object> = None;
            let mut opt_obj: Option<&Object> = None;
            let mut max_len: Option<u32> = None;
            for (_, d) in chain.iter().rev() {
                if let Some(n) = name_of(doc, d, b"FT") {
                    ft = Some(n.to_vec());
                }
                if let Some(f) = d
                    .get(b"Ff")
                    .ok()
                    .and_then(|o| resolve(doc, o))
                    .and_then(|o| o.as_i64().ok())
                {
                    ff = f;
                }
                if let Some(v) = d.get(b"V").ok() {
                    v_obj = Some(v);
                }
                if let Some(o) = d.get(b"Opt").ok() {
                    opt_obj = Some(o);
                }
                if let Some(m) = d
                    .get(b"MaxLen")
                    .ok()
                    .and_then(|o| resolve(doc, o))
                    .and_then(|o| o.as_i64().ok())
                {
                    if m > 0 {
                        max_len = Some(m as u32);
                    }
                }
            }

            let kind = match ft.as_deref() {
                Some(b"Tx") => FormKind::Text {
                    multiline: ff & (1 << 12) != 0,
                    max_len,
                    password: ff & (1 << 13) != 0,
                },
                Some(b"Btn") => {
                    if ff & (1 << 16) != 0 {
                        FormKind::PushButton
                    } else if ff & (1 << 15) != 0 {
                        FormKind::Radio
                    } else {
                        FormKind::Checkbox
                    }
                }
                Some(b"Ch") => {
                    if ff & (1 << 17) != 0 {
                        FormKind::Combo {
                            editable: ff & (1 << 18) != 0,
                        }
                    } else {
                        FormKind::List {
                            multiselect: ff & (1 << 21) != 0,
                        }
                    }
                }
                Some(b"Sig") => FormKind::Signature,
                _ => FormKind::Unknown,
            };
            let options = opt_obj.map(|o| parse_options(doc, o)).unwrap_or_default();
            let on_state = widget_on_state(doc, wdict);
            let as_state = widget_as(doc, wdict);
            let raw_value = v_obj.map(|o| object_text(doc, o)).unwrap_or_default();
            let value = match &kind {
                FormKind::Checkbox | FormKind::Radio => {
                    if raw_value.is_empty() {
                        as_state
                            .filter(|s| s != "Off")
                            .unwrap_or_else(|| "Off".to_owned())
                    } else if raw_value.eq_ignore_ascii_case("off") {
                        "Off".to_owned()
                    } else {
                        raw_value
                    }
                }
                _ => raw_value,
            };

            let widget = FormWidget {
                id: wid,
                page: page_no,
                rect,
                on_state,
            };
            if let Some(f) = by_id.get_mut(&field_id) {
                if !f.widgets.iter().any(|w| w.id == wid) {
                    f.widgets.push(widget);
                }
                // 单选组：/V 缺失时可能从后面的 widget /AS 才知道选中项
                if matches!(f.kind, FormKind::Radio | FormKind::Checkbox)
                    && (f.value.is_empty() || f.value == "Off")
                    && !value.is_empty()
                    && value != "Off"
                {
                    f.value = value;
                }
                continue;
            }
            let f = FormField {
                field_id,
                name,
                kind,
                widgets: vec![widget],
                value,
                options,
                readonly: ff & 1 != 0,
                required: ff & 2 != 0,
            };
            order.push(field_id);
            by_id.insert(field_id, f);
        }
    }

    // 只在页面注释里找不到时，退回 /AcroForm /Fields 里的字段根（没有 Widget 的跳过）
    if order.is_empty() {
        if let Some(acro) = doc
            .catalog()
            .ok()
            .and_then(|c| c.get(b"AcroForm").ok())
            .and_then(|o| dict_of(doc, o))
        {
            if let Some(fields) = acro
                .get(b"Fields")
                .ok()
                .and_then(|o| resolve(doc, o))
                .and_then(|o| o.as_array().ok())
            {
                for fobj in fields {
                    let fid = match fobj {
                        Object::Reference(id) => *id,
                        _ => continue,
                    };
                    if by_id.contains_key(&fid) {
                        continue;
                    }
                    let Some(fd) = doc.get_object(fid).ok().and_then(|o| o.as_dict().ok()) else {
                        continue;
                    };
                    // 字段根作为 Widget 自身（合并型），页面从 /P 找
                    let page = fd
                        .get(b"P")
                        .ok()
                        .and_then(|o| o.as_reference().ok())
                        .and_then(|pid| page_index.get(&pid).copied())
                        .unwrap_or(0);
                    let ft = name_of(doc, fd, b"FT").map(|v| v.to_vec());
                    let ff = fd
                        .get(b"Ff")
                        .ok()
                        .and_then(|o| resolve(doc, o))
                        .and_then(|o| o.as_i64().ok())
                        .unwrap_or(0);
                    let kind = match ft.as_deref() {
                        Some(b"Tx") => FormKind::Text {
                            multiline: ff & (1 << 12) != 0,
                            max_len: None,
                            password: ff & (1 << 13) != 0,
                        },
                        Some(b"Btn") => {
                            if ff & (1 << 16) != 0 {
                                FormKind::PushButton
                            } else if ff & (1 << 15) != 0 {
                                FormKind::Radio
                            } else {
                                FormKind::Checkbox
                            }
                        }
                        Some(b"Ch") => FormKind::Combo { editable: false },
                        Some(b"Sig") => FormKind::Signature,
                        _ => FormKind::Unknown,
                    };
                    let rect = fd
                        .get(b"Rect")
                        .ok()
                        .and_then(|o| parse_rect(doc, o))
                        .unwrap_or([0.0, 0.0, 0.0, 0.0]);
                    let value = fd
                        .get(b"V")
                        .ok()
                        .map(|o| object_text(doc, o))
                        .unwrap_or_default();
                    let options = fd
                        .get(b"Opt")
                        .ok()
                        .map(|o| parse_options(doc, o))
                        .unwrap_or_default();
                    let name = fd
                        .get(b"T")
                        .ok()
                        .map(|o| object_text(doc, o))
                        .unwrap_or_else(|| format!("字段_{}_{}", fid.0, fid.1));
                    if !name.is_empty() {
                        order.push(fid);
                        by_id.insert(
                            fid,
                            FormField {
                                field_id: fid,
                                name,
                                kind,
                                widgets: vec![FormWidget {
                                    id: fid,
                                    page,
                                    rect,
                                    on_state: widget_on_state(doc, fd),
                                }],
                                value,
                                options,
                                readonly: ff & 1 != 0,
                                required: ff & 2 != 0,
                            },
                        );
                    }
                }
            }
        }
    }

    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}

// ===== 写回 =====

/// 把可打印 ASCII 转义成 PDF 字面字符串内容（非 ASCII 在标准 Helvetica 外观里退化成 `?`；
/// 原值仍完整保存在 `/V` 的 UTF-16 字符串里，Acrobat 会按 NeedAppearances 重新排版）。
fn escape_pdf_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\\' => out.push_str("\\\\"),
            c if c.is_ascii() && (' '..='~').contains(&c) => out.push(c),
            // Helvetica + WinAnsi 的拉丁扩展（≤ 255）直接按单字节输出
            c if (c as u32) >= 0xA0 && (c as u32) <= 0xFF => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

/// 按大概字宽折行（只用于生成外观流，够用即可）。
fn wrap_lines(text: &str, size: f32, max_w: f32) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        if raw.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut w = 0.0f32;
        for ch in raw.chars() {
            let cw = if ch.is_ascii() { size * 0.55 } else { size };
            if w + cw > max_w && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                w = 0.0;
            }
            cur.push(ch);
            w += cw;
        }
        out.push(cur);
    }
    out
}

fn text_appearance_stream(
    value: &str,
    w: f32,
    h: f32,
    multiline: bool,
    password: bool,
    font_ref: &Object,
) -> Stream {
    let w = w.max(4.0);
    let h = h.max(4.0);
    let shown = if password {
        "*".repeat(value.chars().count())
    } else {
        value.to_owned()
    };
    let lines = if multiline {
        wrap_lines(&shown, 9.0, (w - 4.0).max(4.0))
    } else {
        vec![shown.replace('\n', " ")]
    };
    let n = lines.len().max(1) as f32;
    let size = if multiline {
        ((h - 4.0) / (n * 1.25)).clamp(4.0, 11.0)
    } else {
        (h * 0.55).clamp(6.0, 12.0)
    };
    let mut ops = String::new();
    // 白底 + 浅灰边框：覆盖原字段外观，打开别的阅读器也能看到清楚的填写结果
    ops.push_str(&format!(
        "q 1 1 1 rg 0 0 {w:.2} {h:.2} re f 0.55 0.55 0.55 RG 0.7 w 0 0 {w:.2} {h:.2} re S Q\n"
    ));
    let x = 2.0;
    let top = if multiline {
        (h - size - 2.0).max(1.0)
    } else {
        ((h - size) * 0.5 + size * 0.15).max(1.0)
    };
    for (i, line) in lines.iter().enumerate() {
        let y = (top - i as f32 * size * 1.25).max(0.0);
        let esc = escape_pdf_text(line);
        ops.push_str(&format!(
            "q BT /Helv {size:.2} Tf 0 0 0 rg 1 0 0 1 {x:.2} {y:.2} Tm ({esc}) Tj ET Q\n"
        ));
    }
    Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "FormType" => 1,
            "BBox" => vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)],
            "Resources" => dictionary! {
                "Font" => dictionary! { "Helv" => font_ref.clone() },
            },
        },
        ops.into_bytes(),
    )
}

fn check_appearance_stream(w: f32, h: f32, on: bool, radio: bool) -> Stream {
    let w = w.max(6.0);
    let h = h.max(6.0);
    let mut ops = String::new();
    ops.push_str(&format!(
        "q 1 1 1 rg 0 0 {w:.2} {h:.2} re f 0.45 0.45 0.45 RG 1 w "
    ));
    if radio {
        let (cx, cy) = (w * 0.5, h * 0.5);
        let r = (w.min(h) * 0.42).max(1.0);
        let k = r * 0.5523;
        ops.push_str(&format!(
            "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c S Q\n",
            cx + r, cy,
            cx + r, cy + k, cx + k, cy + r, cx, cy + r,
            cx - k, cy + r, cx - r, cy + k, cx - r, cy,
            cx - r, cy - k, cx - k, cy - r, cx, cy - r,
            cx + k, cy - r, cx + r, cy - k, cx + r, cy,
        ));
        if on {
            let ri = r * 0.5;
            let k2 = ri * 0.5523;
            ops.push_str(&format!(
                "q 0 0 0 rg {:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f Q\n",
                cx + ri, cy,
                cx + ri, cy + k2, cx + k2, cy + ri, cx, cy + ri,
                cx - k2, cy + ri, cx - ri, cy + k2, cx - ri, cy,
                cx - ri, cy - k2, cx - k2, cy - ri, cx, cy - ri,
                cx + k2, cy - ri, cx + ri, cy - k2, cx + ri, cy,
            ));
        }
    } else {
        ops.push_str(&format!(
            "0 0 {w:.2} {h:.2} re S Q\n"
        ));
        if on {
            let sw = (w.min(h) * 0.14).clamp(1.0, 2.5);
            ops.push_str(&format!(
                "q 0 0 0 RG {sw:.2} w 1 J 1 j {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
                w * 0.20,
                h * 0.50,
                w * 0.42,
                h * 0.26,
                w * 0.82,
                h * 0.76,
            ));
        }
    }
    Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "FormType" => 1,
            "BBox" => vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)],
        },
        ops.into_bytes(),
    )
}

fn widget_ap_n<'a>(doc: &'a Document, wid: ObjectId) -> Option<&'a Dictionary> {
    let wd = doc.get_object(wid).ok()?.as_dict().ok()?;
    let ap = dict_of(doc, wd.get(b"AP").ok()?)?;
    dict_of(doc, ap.get(b"N").ok()?)
}

fn set_widget_ap_n(doc: &mut Document, wid: ObjectId, ap_n: Object) -> bool {
    let Ok(obj) = doc.get_object_mut(wid) else {
        return false;
    };
    let Ok(d) = obj.as_dict_mut() else {
        return false;
    };
    let mut ap = Dictionary::new();
    ap.set("N", ap_n);
    d.set("AP", Object::Dictionary(ap));
    true
}

fn set_dict_field(doc: &mut Document, id: ObjectId, key: &str, val: Object) -> bool {
    let Ok(obj) = doc.get_object_mut(id) else {
        return false;
    };
    let Ok(d) = obj.as_dict_mut() else {
        return false;
    };
    d.set(key, val);
    true
}

fn acroform_id(doc: &Document) -> Option<ObjectId> {
    match doc.catalog().ok()?.get(b"AcroForm").ok()? {
        Object::Reference(id) => Some(*id),
        _ => None,
    }
}

fn set_need_appearances(doc: &mut Document, need: bool) {
    if let Some(id) = acroform_id(doc) {
        if let Ok(obj) = doc.get_object_mut(id) {
            if let Ok(d) = obj.as_dict_mut() {
                d.set("NeedAppearances", Object::Boolean(need));
            }
        }
    } else if let Ok(cat) = doc.catalog_mut() {
        if let Ok(Object::Dictionary(af)) = cat.get_mut(b"AcroForm") {
            af.set("NeedAppearances", Object::Boolean(need));
        }
    }
}

fn ensure_acroform_font(doc: &mut Document, font_ref: &Object) {
    let Some(id) = acroform_id(doc) else {
        return;
    };
    let Ok(obj) = doc.get_object_mut(id) else {
        return;
    };
    let Ok(d) = obj.as_dict_mut() else {
        return;
    };
    let mut dr = d
        .get(b"DR")
        .ok()
        .and_then(|o| o.as_dict().ok().cloned())
        .unwrap_or_default();
    let mut fonts = dr
        .get(b"Font")
        .ok()
        .and_then(|o| o.as_dict().ok().cloned())
        .unwrap_or_default();
    if fonts.get(b"Helv").is_err() {
        fonts.set("Helv", font_ref.clone());
    }
    dr.set("Font", Object::Dictionary(fonts));
    d.set("DR", Object::Dictionary(dr));
}

/// 把表单模型里的值写回文档：更新 `/V`、Widget `/AS`，并生成 `/AP /N` 外观流。
///
/// 返回实际更新的字段数。调用方负责把文档标记为 dirty 并保存。
pub fn apply_to_document(doc: &mut Document, fields: &[FormField]) -> Result<usize, String> {
    // 所有可见/可填字段共用一个 Helvetica 字体对象
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });
    let font_ref = Object::Reference(font_id);
    ensure_acroform_font(doc, &font_ref);

    let mut updated = 0usize;
    let mut any_non_ascii = false;

    for field in fields {
        // 字段根可能被合并进 Widget 自己，所以没有单独字段对象时也能写 widget
        let field_dict_exists = doc
            .get_object(field.field_id)
            .ok()
            .and_then(|o| o.as_dict().ok())
            .is_some();
        if !field_dict_exists {
            return Err("表单字段对象已失效，请重新打开表单面板".to_owned());
        }
        if field.value.chars().any(|c| !c.is_ascii()) {
            any_non_ascii = true;
        }
        match &field.kind {
            FormKind::Text { .. } | FormKind::Combo { .. } | FormKind::List { .. } => {
                let multiline = matches!(field.kind, FormKind::Text { multiline: true, .. });
                let password = matches!(field.kind, FormKind::Text { password: true, .. });
                // 文本/下拉/列表的字段根和 Widget 常常是同一个对象：先统一写 /V
                let v = text_object(&field.value);
                if field.field_id != field.widgets.first().map(|w| w.id).unwrap_or(field.field_id)
                    || field.widgets.len() > 1
                {
                    set_dict_field(doc, field.field_id, "V", v.clone());
                }
                for w in &field.widgets {
                    let width = (w.rect[2] - w.rect[0]).abs();
                    let height = (w.rect[3] - w.rect[1]).abs();
                    let stream =
                        text_appearance_stream(&field.value, width, height, multiline, password, &font_ref);
                    let sid = doc.add_object(stream);
                    // 合并型字段：/V 写在 widget 上
                    if w.id == field.field_id {
                        set_dict_field(doc, w.id, "V", v.clone());
                    }
                    set_widget_ap_n(doc, w.id, Object::Reference(sid));
                }
                updated += 1;
            }
            FormKind::Checkbox => {
                let on_default = field
                    .widgets
                    .first()
                    .and_then(|w| w.on_state.clone())
                    .unwrap_or_else(|| "Yes".to_owned());
                let checked = field.is_checked();
                let field_state = if checked && (field.value.is_empty() || field.value == "Off") {
                    on_default.clone()
                } else {
                    field.value.clone()
                };
                let v_name = if checked {
                    if field_state.is_empty() || field_state == "Off" {
                        on_default.clone()
                    } else {
                        field_state.clone()
                    }
                } else {
                    "Off".to_owned()
                };
                set_dict_field(
                    doc,
                    field.field_id,
                    "V",
                    Object::Name(v_name.clone().into_bytes()),
                );
                for w in &field.widgets {
                    let on = w.on_state.clone().unwrap_or_else(|| on_default.clone());
                    let selected = checked && (v_name == on || v_name == on_default || w.on_state.is_none());
                    let width = (w.rect[2] - w.rect[0]).abs();
                    let height = (w.rect[3] - w.rect[1]).abs();
                    let off_id = doc.add_object(check_appearance_stream(width, height, false, false));
                    let on_id = doc.add_object(check_appearance_stream(width, height, true, false));
                    let mut ap_n = Dictionary::new();
                    ap_n.set("Off", Object::Reference(off_id));
                    if on != "Off" {
                        ap_n.set(on.clone(), Object::Reference(on_id));
                    }
                    set_widget_ap_n(doc, w.id, Object::Dictionary(ap_n));
                    set_dict_field(
                        doc,
                        w.id,
                        "AS",
                        Object::Name(if selected { on } else { "Off".to_owned() }.into_bytes()),
                    );
                }
                updated += 1;
            }
            FormKind::Radio => {
                let selected = if field.value.eq_ignore_ascii_case("off") {
                    String::new()
                } else {
                    field.value.clone()
                };
                let v = if selected.is_empty() {
                    "Off".to_owned()
                } else {
                    selected.clone()
                };
                set_dict_field(
                    doc,
                    field.field_id,
                    "V",
                    Object::Name(v.into_bytes()),
                );
                for w in &field.widgets {
                    let on = w.on_state.clone().unwrap_or_else(|| "Yes".to_owned());
                    let is_on = !selected.is_empty() && on == selected;
                    let width = (w.rect[2] - w.rect[0]).abs();
                    let height = (w.rect[3] - w.rect[1]).abs();
                    let off_id = doc.add_object(check_appearance_stream(width, height, false, true));
                    let on_id = doc.add_object(check_appearance_stream(width, height, true, true));
                    let mut ap_n = Dictionary::new();
                    ap_n.set("Off", Object::Reference(off_id));
                    if on != "Off" {
                        ap_n.set(on.clone(), Object::Reference(on_id));
                    }
                    set_widget_ap_n(doc, w.id, Object::Dictionary(ap_n));
                    set_dict_field(
                        doc,
                        w.id,
                        "AS",
                        Object::Name(if is_on { on } else { "Off".to_owned() }.into_bytes()),
                    );
                }
                updated += 1;
            }
            FormKind::PushButton | FormKind::Signature | FormKind::Unknown => {}
        }
    }
    set_need_appearances(doc, any_non_ascii);
    Ok(updated)
}

// ===== 测试素材/回归 =====
#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Document};

    fn empty_stream() -> Stream {
        Stream::new(dictionary! {}, Vec::new())
    }

    /// 构造一份包含文本、复选框、单选组、下拉框的迷你 AcroForm PDF。
    fn sample_form_pdf() -> Document {
        let mut doc = Document::with_version("1.5");
        // 字体 + 空外观流
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });
        let off = doc.add_object(empty_stream());
        let on = doc.add_object(empty_stream());

        let pages_id = doc.new_object_id();
        let page_id = doc.new_object_id();
        let text_id = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "FT" => "Tx",
            "T" => "UserName",
            "Rect" => vec![50.into(), 700.into(), 250.into(), 724.into()],
            "V" => Object::string_literal("Alice"),
            "DA" => Object::string_literal("/Helv 12 Tf 0 g"),
            "P" => page_id,
        });
        let cb_id = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "FT" => "Btn",
            "T" => "Agree",
            "Rect" => vec![50.into(), 660.into(), 70.into(), 680.into()],
            "V" => Object::Name(b"Yes".to_vec()),
            "AS" => Object::Name(b"Yes".to_vec()),
            "AP" => dictionary! { "N" => dictionary! { "Yes" => on, "Off" => off } },
            "P" => page_id,
        });
        let placeholder_kid = doc.new_object_id();
        let radio_parent = doc.add_object(dictionary! {
            "FT" => "Btn",
            "Ff" => 32768,
            "T" => "Color",
            "V" => Object::Name(b"A".to_vec()),
            "Kids" => vec![Object::Reference(placeholder_kid)], // 占位，下面替换
        });
        let r_a = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "Parent" => radio_parent,
            "Rect" => vec![50.into(), 620.into(), 70.into(), 640.into()],
            "AS" => Object::Name(b"A".to_vec()),
            "AP" => dictionary! { "N" => dictionary! { "A" => on, "Off" => off } },
            "P" => page_id,
        });
        let r_b = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "Parent" => radio_parent,
            "Rect" => vec![80.into(), 620.into(), 100.into(), 640.into()],
            "AS" => Object::Name(b"Off".to_vec()),
            "AP" => dictionary! { "N" => dictionary! { "B" => on, "Off" => off } },
            "P" => page_id,
        });
        if let Ok(Object::Dictionary(d)) = doc.get_object_mut(radio_parent) {
            d.set("Kids", vec![Object::Reference(r_a), Object::Reference(r_b)]);
        }
        let combo_id = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "FT" => "Ch",
            "Ff" => 131072, // Combo
            "T" => "Dept",
            "Rect" => vec![50.into(), 580.into(), 200.into(), 604.into()],
            "Opt" => vec![
                Object::string_literal("eng"),
                Object::Array(vec![Object::string_literal("qa"), Object::string_literal("Quality")]),
            ],
            "V" => Object::string_literal("eng"),
            "P" => page_id,
        });
        let page = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 800.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "Helv" => font } },
            "Annots" => vec![
                Object::Reference(text_id),
                Object::Reference(cb_id),
                Object::Reference(r_a),
                Object::Reference(r_b),
                Object::Reference(combo_id),
            ],
            "Contents" => Object::Reference(off),
        };
        doc.set_object(page_id, Object::Dictionary(page));
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let acro_id = doc.add_object(dictionary! {
            "Fields" => vec![
                Object::Reference(text_id),
                Object::Reference(cb_id),
                Object::Reference(radio_parent),
                Object::Reference(combo_id),
            ],
            "DR" => dictionary! { "Font" => dictionary! { "Helv" => font } },
            "DA" => Object::string_literal("/Helv 12 Tf 0 g"),
        });
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
            "AcroForm" => acro_id,
        });
        doc.trailer.set("Root", Object::Reference(catalog_id));
        doc
    }

    #[test]
    fn extract_fields_finds_all_common_types() {
        let doc = sample_form_pdf();
        let fields = extract_fields(&doc);
        assert_eq!(fields.len(), 4, "应排除占位的 radio parent，只留 4 个字段");
        assert_eq!(fields[0].name, "UserName");
        assert!(matches!(fields[0].kind, FormKind::Text { multiline: false, .. }));
        assert_eq!(fields[0].value, "Alice");
        assert_eq!(fields[0].widgets[0].page, 0);
        assert_eq!(fields[0].widgets[0].rect, [50.0, 700.0, 250.0, 724.0]);

        assert_eq!(fields[1].name, "Agree");
        assert_eq!(fields[1].kind, FormKind::Checkbox);
        assert!(fields[1].is_checked());
        assert_eq!(fields[1].widgets[0].on_state.as_deref(), Some("Yes"));

        assert_eq!(fields[2].name, "Color");
        assert_eq!(fields[2].kind, FormKind::Radio);
        assert_eq!(fields[2].widgets.len(), 2);
        assert_eq!(fields[2].value, "A");

        assert_eq!(fields[3].name, "Dept");
        assert!(matches!(fields[3].kind, FormKind::Combo { .. }));
        assert_eq!(fields[3].options.len(), 2);
        assert_eq!(fields[3].options[1].value, "qa");
        assert_eq!(fields[3].options[1].label, "Quality");
        assert_eq!(fields[3].value, "eng");
    }

    #[test]
    fn apply_updates_values_and_generates_appearances() {
        let mut doc = sample_form_pdf();
        let mut fields = extract_fields(&doc);
        fields[0].value = "Bob".into();
        fields[1].value = "Off".into();
        fields[2].value = "B".into();
        fields[3].value = "qa".into();

        let n = apply_to_document(&mut doc, &fields).unwrap();
        assert_eq!(n, 4);

        // 从改后的文档重新提取：值、勾选状态、AP 都必须对得上
        // （先 clone 是因为 apply 后同对象重新解析）
        let after = extract_fields(&doc);
        assert_eq!(after[0].value, "Bob");
        assert!(!after[1].is_checked());
        assert_eq!(after[2].value, "B");
        assert_eq!(after[3].value, "qa");

        // 文本字段有可见外观流（/AP /N 直接指向 Form XObject 流）
        let text_w = &after[0].widgets[0];
        let wd = doc.get_object(text_w.id).unwrap().as_dict().unwrap();
        let n_ref = dict_of(&doc, wd.get(b"AP").unwrap())
            .unwrap()
            .get(b"N")
            .unwrap()
            .as_reference()
            .unwrap();
        let stream = doc.get_object(n_ref).unwrap().as_stream().unwrap();
        let content = String::from_utf8_lossy(&stream.content);
        assert!(content.contains("(Bob)"), "外观流应画出新值: {content}");

        // 复选框：/AS 变 Off，AP/N 两个状态都在
        let cb = &after[1].widgets[0];
        let cb_d = doc.get_object(cb.id).unwrap().as_dict().unwrap();
        let as_name = resolve(&doc, cb_d.get(b"AS").unwrap())
            .unwrap()
            .as_name()
            .unwrap()
            .to_vec();
        assert_eq!(as_name, b"Off");
        let cb_n = widget_ap_n(&doc, cb.id).unwrap();
        assert!(cb_n.get(b"Off").is_ok());
        assert!(cb_n.get(b"Yes").is_ok());

        // 单选组：A 关、B 开
        assert_eq!(
            resolve(&doc, doc.get_object(after[2].widgets[0].id).unwrap().as_dict().unwrap().get(b"AS").unwrap())
                .unwrap()
                .as_name()
                .unwrap(),
            b"Off"
        );
        assert_eq!(
            resolve(&doc, doc.get_object(after[2].widgets[1].id).unwrap().as_dict().unwrap().get(b"AS").unwrap())
                .unwrap()
                .as_name()
                .unwrap(),
            b"B"
        );
    }

    #[test]
    fn non_ascii_values_roundtrip_as_utf16_and_set_need_appearances() {
        let mut doc = sample_form_pdf();
        let mut fields = extract_fields(&doc);
        fields[0].value = "张三".into();
        apply_to_document(&mut doc, &fields).unwrap();
        let after = extract_fields(&doc);
        assert_eq!(after[0].value, "张三", "UTF-16BE /V 应原样读回");
        let af = doc.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
        let afd = doc.get_object(af).unwrap().as_dict().unwrap();
        assert_eq!(
            resolve(&doc, afd.get(b"NeedAppearances").unwrap()).unwrap().as_bool().unwrap(),
            true,
            "含非 ASCII 值时让阅读器重新生成外观（可用中文替换字体）"
        );
    }

    #[test]
    fn missing_field_object_reports_error() {
        let mut doc = sample_form_pdf();
        let mut fields = extract_fields(&doc);
        fields[0].field_id = (9999, 0);
        assert!(apply_to_document(&mut doc, &fields).is_err());
    }
}
