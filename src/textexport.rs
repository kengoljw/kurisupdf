//! 页面文字结构化导出：把 `PageText` 的字符框聚成行/块，输出 Markdown 或带坐标的 JSON。
//! 纯数据 + 纯函数，不碰 pdfium，方便单测。

use crate::textlayer::PageText;
use serde_json::json;

/// 一个文字块（通常是一行/一段），bbox 为 PDF 坐标（点，y 向上）。
#[derive(Clone, Debug, PartialEq)]
pub struct TextBlock {
    pub text: String,
    pub bbox: [f32; 4],
}

/// 把一页的字符按位置聚成行，再把相邻行聚成块。
pub fn group_blocks(page: &PageText) -> Vec<TextBlock> {
    #[derive(Clone)]
    struct G {
        c: char,
        b: [f32; 4],
    }
    let mut glyphs: Vec<G> = Vec::new();
    let mut unplaced = String::new();
    for (i, c) in page.chars.chars().enumerate() {
        let Some(b) = page.boxes.get(i).copied() else {
            if !c.is_whitespace() {
                unplaced.push(c);
            }
            continue;
        };
        if !b.iter().all(|v| v.is_finite()) || b[2] <= b[0] || b[1] <= b[3] {
            if !c.is_whitespace() {
                unplaced.push(c);
            }
            continue;
        }
        if c == '\n' || c == '\r' {
            continue;
        }
        glyphs.push(G { c, b });
    }
    if glyphs.is_empty() {
        let mut out = Vec::new();
        if !unplaced.trim().is_empty() {
            out.push(TextBlock {
                text: unplaced.trim().to_string(),
                bbox: [0.0; 4],
            });
        }
        return out;
    }

    // y 向上的 PDF 坐标：先按垂直中心从高到低（从上到下）排，再按 x 从左到右。
    glyphs.sort_by(|a, b| {
        let ay = (a.b[1] + a.b[3]) * 0.5;
        let by = (b.b[1] + b.b[3]) * 0.5;
        by.total_cmp(&ay).then(a.b[0].total_cmp(&b.b[0]))
    });

    // 聚成行：垂直中心差不超过行高的一半就算同一行。
    struct Line {
        glyphs: Vec<G>,
        y: f32,
        h: f32,
    }
    let mut lines: Vec<Line> = Vec::new();
    for g in glyphs {
        let gy = (g.b[1] + g.b[3]) * 0.5;
        let gh = (g.b[1] - g.b[3]).max(1.0);
        let same = lines
            .last()
            .map(|l| (l.y - gy).abs() <= l.h.max(gh) * 0.5)
            .unwrap_or(false);
        match (same, lines.last_mut()) {
            (true, Some(l)) => {
                l.glyphs.push(g);
                l.h = l.h.max(gh);
                l.y = (l.y * (l.glyphs.len() - 1) as f32 + gy) / l.glyphs.len() as f32;
            }
            _ => lines.push(Line {
                glyphs: vec![g],
                y: gy,
                h: gh,
            }),
        }
    }

    // 行内排序拼字符串：字符间有明显空隙时补空格。
    struct Row {
        text: String,
        bbox: [f32; 4],
    }
    let mut rows: Vec<Row> = Vec::new();
    for mut line in lines {
        line.glyphs.sort_by(|a, b| a.b[0].total_cmp(&b.b[0]));
        let h = line.h.max(1.0);
        let mut text = String::new();
        let mut prev_r: Option<f32> = None;
        let mut bbox = [f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY];
        for g in &line.glyphs {
            if let Some(pr) = prev_r {
                if g.c != ' ' && g.b[0] - pr > h * 0.25 && !text.ends_with(' ') {
                    text.push(' ');
                }
            }
            text.push(g.c);
            if g.c != ' ' {
                bbox[0] = bbox[0].min(g.b[0]);
                bbox[1] = bbox[1].max(g.b[1]);
                bbox[2] = bbox[2].max(g.b[2]);
                bbox[3] = bbox[3].min(g.b[3]);
                prev_r = Some(g.b[2]);
            } else if let Some(pr) = prev_r {
                prev_r = Some(pr);
            }
        }
        let text = text.trim().to_string();
        if text.is_empty() || bbox[0].is_infinite() {
            continue;
        }
        rows.push(Row { text, bbox });
    }
    // 行按从上到下排列（同 y 再按 x）。
    rows.sort_by(|a, b| {
        let ay = (a.bbox[1] + a.bbox[3]) * 0.5;
        let by = (b.bbox[1] + b.bbox[3]) * 0.5;
        by.total_cmp(&ay).then(a.bbox[0].total_cmp(&b.bbox[0]))
    });

    // 相邻行聚成块：行距小、水平投影重合就算同一段。
    let mut blocks: Vec<TextBlock> = Vec::new();
    let mut prev_bottom: Option<f32> = None;
    let mut prev_h: Option<f32> = None;
    let mut cur_text = String::new();
    let mut cur_bbox = [0.0f32; 4];
    let flush = |text: &mut String, bbox: &mut [f32; 4], blocks: &mut Vec<TextBlock>| {
        let t = text.trim().to_string();
        if !t.is_empty() {
            blocks.push(TextBlock {
                text: t,
                bbox: *bbox,
            });
        }
        text.clear();
        *bbox = [0.0; 4];
    };
    for r in rows {
        let h = (r.bbox[1] - r.bbox[3]).max(1.0);
        let (yl, yr) = (r.bbox[1], r.bbox[3]);
        let same_block = match (prev_bottom, prev_h) {
            (Some(pb), Some(ph)) => {
                // 垂直空隙：上一行底部与这一行顶部的距离（y 向上，上一行在上方）
                let gap = pb - yl;
                let overlap_x = r.bbox[0] <= cur_bbox[2] + ph * 2.0
                    && r.bbox[2] >= cur_bbox[0] - ph * 2.0;
                gap <= h.max(ph) * 0.75 && overlap_x && gap >= -h * 0.5
            }
            _ => false,
        };
        if !same_block && !cur_text.is_empty() {
            flush(&mut cur_text, &mut cur_bbox, &mut blocks);
        }
        if cur_text.is_empty() {
            cur_bbox = r.bbox;
            cur_text = r.text.clone();
        } else {
            cur_text.push('\n');
            cur_text.push_str(&r.text);
            cur_bbox[0] = cur_bbox[0].min(r.bbox[0]);
            cur_bbox[1] = cur_bbox[1].max(r.bbox[1]);
            cur_bbox[2] = cur_bbox[2].max(r.bbox[2]);
            cur_bbox[3] = cur_bbox[3].min(yr);
        }
        prev_bottom = Some(yr);
        prev_h = Some(h);
    }
    flush(&mut cur_text, &mut cur_bbox, &mut blocks);

    if !unplaced.trim().is_empty() {
        blocks.push(TextBlock {
            text: unplaced.trim().to_string(),
            bbox: [0.0; 4],
        });
    }
    blocks
}

/// 把若干页页面文字导出成 Markdown。
pub fn to_markdown(title: &str, pages: &[PageText]) -> String {
    let mut out = String::new();
    let t = title.trim();
    if !t.is_empty() {
        out.push_str("# ");
        out.push_str(t);
        out.push_str("\n\n");
    }
    for (i, page) in pages.iter().enumerate() {
        let blocks = group_blocks(page);
        if blocks.is_empty() {
            continue;
        }
        out.push_str(&format!("## 第 {} 页\n\n", i + 1));
        for b in blocks {
            out.push_str(&b.text);
            out.push_str("\n\n");
        }
    }
    out
}

/// 把若干页页面文字导出成带坐标的 JSON。
pub fn to_json(title: &str, pages: &[PageText]) -> String {
    let pages_json: Vec<serde_json::Value> = pages
        .iter()
        .enumerate()
        .map(|(i, page)| {
            let blocks: Vec<serde_json::Value> = group_blocks(page)
                .into_iter()
                .map(|b| {
                    json!({
                        "text": b.text,
                        "bbox": [b.bbox[0], b.bbox[1], b.bbox[2], b.bbox[3]],
                    })
                })
                .collect();
            json!({ "page": i + 1, "blocks": blocks })
        })
        .collect();
    let mut v = json!({ "title": title, "pages": pages_json });
    if let Some(obj) = v.as_object_mut() {
        obj.insert("generator".into(), json!("kurisupdf"));
    }
    serde_json::to_string_pretty(&v).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(chars: &str, boxes: Vec<[f32; 4]>) -> PageText {
        PageText {
            chars: chars.to_string(),
            boxes,
        }
    }

    #[test]
    fn groups_two_lines_and_a_paragraph() {
        // 第一行 "Hello" 在 y=100，第二行 "World" 在 y=84（同一段），第三行 "Next" 在 y=40（新段）
        let chars = "HelloWorldNext";
        let mut boxes = Vec::new();
        for (i, _) in "Hello".chars().enumerate() {
            let x = 20.0 + i as f32 * 8.0;
            boxes.push([x, 112.0, x + 7.0, 100.0]);
        }
        for (i, _) in "World".chars().enumerate() {
            let x = 20.0 + i as f32 * 8.0;
            boxes.push([x, 96.0, x + 7.0, 84.0]);
        }
        for (i, _) in "Next".chars().enumerate() {
            let x = 20.0 + i as f32 * 8.0;
            boxes.push([x, 52.0, x + 7.0, 40.0]);
        }
        let blocks = group_blocks(&pt(chars, boxes));
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        assert_eq!(blocks[0].text, "Hello\nWorld");
        assert_eq!(blocks[1].text, "Next");
        assert!(blocks[0].bbox[1] > blocks[1].bbox[1]);
    }

    #[test]
    fn markdown_and_json_include_pages_and_bboxes() {
        let p = pt(
            "AB",
            vec![[10.0, 20.0, 16.0, 10.0], [17.0, 20.0, 23.0, 10.0]],
        );
        let md = to_markdown("图纸", std::slice::from_ref(&p));
        assert!(md.contains("# 图纸"));
        assert!(md.contains("## 第 1 页"));
        assert!(md.contains("AB"));
        let js = to_json("图纸", &[p]);
        let v: serde_json::Value = serde_json::from_str(&js).unwrap();
        assert_eq!(v["pages"][0]["blocks"][0]["text"], "AB");
        assert_eq!(v["pages"][0]["blocks"][0]["bbox"][0], 10.0);
    }

    #[test]
    fn whitespace_without_boxes_is_ignored() {
        let p = PageText {
            chars: "  ".into(),
            boxes: vec![[f32::NAN; 4], [f32::NAN; 4]],
        };
        assert!(group_blocks(&p).is_empty());
    }
}
