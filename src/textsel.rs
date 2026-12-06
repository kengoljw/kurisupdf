//! 页面文字选中：按字符矩形做选择，支持复制。

use eframe::egui;
use pdfium_render::prelude::*;
use std::sync::Arc;

/// 一个字符的边界（PDF 点，y 向上）。
#[derive(Clone, Debug)]
pub struct CharBox {
    pub ch: char,
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

impl CharBox {
    pub fn contains(&self, x: f32, y: f32, pad: f32) -> bool {
        x >= self.left - pad && x <= self.right + pad && y >= self.bottom - pad && y <= self.top + pad
    }

    fn dist2(&self, x: f32, y: f32) -> f32 {
        let cx = (self.left + self.right) * 0.5;
        let cy = (self.bottom + self.top) * 0.5;
        (cx - x).powi(2) + (cy - y).powi(2)
    }
}

/// 提取一页的所有字符及其边界（PDF 点）。
pub fn load_chars(doc: &Arc<PdfDocument<'static>>, page: usize) -> Vec<CharBox> {
    let Ok(p) = doc.pages().get(page as i32) else {
        return Vec::new();
    };
    let Ok(text) = p.text() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for c in text.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        if ch == '\r' {
            continue;
        }
        let Ok(b) = c.loose_bounds() else { continue };
        let q = b.to_quad_points();
        let (l, r) = (q.left().value, q.right().value);
        let (bt, tp) = (q.bottom().value, q.top().value);
        if !(r > l) || !(tp > bt) {
            continue;
        }
        out.push(CharBox {
            ch,
            left: l,
            bottom: bt,
            right: r,
            top: tp,
        });
    }
    out
}

/// 把选中的字符按行合并成矩形（PDF 点，y 向上）：返回每行的 (left, bottom, right, top)。
/// 行尾空格会去掉，避免高亮拖出多余的空白。
pub fn line_rects(chars: &[CharBox], a: usize, b: usize) -> Vec<(f32, f32, f32, f32)> {
    if a > b || b >= chars.len() {
        return Vec::new();
    }
    let sel = &chars[a..=b];
    if sel.is_empty() {
        return Vec::new();
    }
    // 按纵向中线分行：中线落在同一行的字归在一起
    let mut rows: Vec<Vec<&CharBox>> = Vec::new();
    for c in sel {
        let cy = (c.bottom + c.top) * 0.5;
        let mut placed = false;
        for row in rows.iter_mut() {
            let r0 = row[0];
            let rcy = (r0.bottom + r0.top) * 0.5;
            let h = (r0.top - r0.bottom).max(0.1);
            if (cy - rcy).abs() < h * 0.5 {
                row.push(c);
                placed = true;
                break;
            }
        }
        if !placed {
            rows.push(vec![c]);
        }
    }
    let mut out = Vec::new();
    for mut row in rows {
        row.sort_by(|x, y| x.left.partial_cmp(&y.left).unwrap_or(std::cmp::Ordering::Equal));
        // 去掉行首行尾的空白字符
        while row.first().map(|c| c.ch.is_whitespace()).unwrap_or(false) {
            row.remove(0);
        }
        while row.last().map(|c| c.ch.is_whitespace()).unwrap_or(false) {
            row.pop();
        }
        if row.is_empty() {
            continue;
        }
        let left = row.iter().fold(f32::INFINITY, |m, c| m.min(c.left));
        let right = row.iter().fold(f32::NEG_INFINITY, |m, c| m.max(c.right));
        let bottom = row.iter().fold(f32::INFINITY, |m, c| m.min(c.bottom));
        let top = row.iter().fold(f32::NEG_INFINITY, |m, c| m.max(c.top));
        if right > left && top > bottom {
            out.push((left, bottom, right, top));
        }
    }
    out
}

/// 文字选中状态。
#[derive(Default)]
pub struct TextSel {
    pub page: usize,
    pub anchor: Option<usize>,
    pub focus: Option<usize>,
}

impl TextSel {
    pub fn clear(&mut self) {
        self.anchor = None;
        self.focus = None;
    }

    pub fn is_active(&self) -> bool {
        self.range().is_some()
    }

    /// 选中范围（含两端）。
    pub fn range(&self) -> Option<(usize, usize)> {
        let (a, f) = (self.anchor?, self.focus?);
        Some((a.min(f), a.max(f)))
    }

    /// 命中某点处的字符下标（点不在字上时取最近的，且不超过 pad）。
    pub fn index_at(chars: &[CharBox], x: f32, y: f32, pad: f32) -> Option<usize> {
        // 1) 直接命中
        if let Some(i) = chars.iter().position(|c| c.contains(x, y, 0.0)) {
            return Some(i);
        }
        // 2) 最近的（限定 pad 范围内，按纵向重叠优先）
        let mut best: Option<(f32, usize)> = None;
        for (i, c) in chars.iter().enumerate() {
            if y < c.bottom - pad * 2.0 || y > c.top + pad * 2.0 {
                continue;
            }
            let d2 = c.dist2(x, y);
            if best.map(|(d, _)| d2 < d).unwrap_or(true) {
                best = Some((d2, i));
            }
        }
        if let Some((d2, i)) = best {
            if d2 <= (pad * 4.0).powi(2) {
                return Some(i);
            }
        }
        // 3) 全局最近
        chars
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.dist2(x, y).partial_cmp(&b.1.dist2(x, y)).unwrap())
            .filter(|(_, c)| c.dist2(x, y) <= (pad * 6.0).powi(2))
            .map(|(i, _)| i)
    }

    /// 选中文本（保留换行信息由字符本身携带）。
    pub fn text(&self, chars: &[CharBox]) -> String {
        let Some((a, b)) = self.range() else {
            return String::new();
        };
        let mut out = String::new();
        for c in chars.iter().take(b + 1).skip(a) {
            out.push(c.ch);
        }
        out.trim().to_string()
    }
}

/// 把文字选中区域画到画布上（需要 PDF→屏幕 的换算闭包）。
pub fn paint_selection(
    painter: &egui::Painter,
    chars: &[CharBox],
    sel: &TextSel,
    mut conv: impl FnMut(f32, f32) -> Option<egui::Pos2>,
) {
    let Some((a, b)) = sel.range() else { return };
    let color = egui::Color32::from_rgba_unmultiplied(70, 130, 230, 90);
    for c in chars.iter().take(b + 1).skip(a) {
        if c.ch.is_whitespace() {
            continue;
        }
        if let (Some(p0), Some(p1)) = (conv(c.left, c.top), conv(c.right, c.bottom)) {
            let r = egui::Rect::from_two_pos(p0, p1);
            painter.rect_filled(r, 1.0, color);
        }
    }
}
