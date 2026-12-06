//! 文本搜索模块。

use eframe::egui;
use pdfium_render::prelude::*;
use std::sync::Arc;

/// 单个搜索结果。
#[derive(Clone, Debug)]
pub struct SearchHit {
    pub page: usize,
    pub rect: egui::Rect, // PDF 坐标系（点）
    pub _context: String,
}

/// 搜索状态。
pub struct SearchState {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub current_hit: usize,
    pub trigger_search: bool,
    /// 防抖：上次搜索时间
    last_search: Option<std::time::Instant>,
}

impl SearchState {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            hits: Vec::new(),
            current_hit: 0,
            trigger_search: false,
            last_search: None,
        }
    }

    pub fn reset(&mut self) {
        self.query.clear();
        self.hits.clear();
        self.current_hit = 0;
        self.trigger_search = false;
        self.last_search = None;
    }

    pub fn clear(&mut self) {
        self.hits.clear();
        self.current_hit = 0;
    }

    pub fn has_results(&self) -> bool {
        !self.hits.is_empty()
    }

    /// 执行搜索（同步，主线程分片执行）。
    pub fn perform_search(&mut self, doc: &Arc<PdfDocument<'static>>, ctx: &egui::Context) {
        if self.query.trim().is_empty() {
            self.hits.clear();
            self.current_hit = 0;
            return;
        }

        let now = std::time::Instant::now();
        if let Some(last) = self.last_search {
            if now.duration_since(last) < std::time::Duration::from_millis(300) {
                self.trigger_search = true;
                return;
            }
        }
        self.last_search = Some(now);
        self.trigger_search = false;

        let query = self.query.clone();
        let options = PdfSearchOptions::new();

        let mut hits = Vec::new();
        // PDFium 不是线程安全的：每页取一次锁，别整段占着（否则渲染会停好几秒）
        let page_count = {
            let Some(_g) = kurisupdf::pdfguard::try_lock() else {
                // 后台正在渲染：这一帧先不搜，下一帧再来
                self.trigger_search = true;
                return;
            };
            doc.pages().len() as usize
        };

        for page_idx in 0..page_count {
            let Some(_g) = kurisupdf::pdfguard::try_lock() else {
                self.trigger_search = true;
                return;
            };
            let Ok(page) = doc.pages().get(page_idx as i32) else {
                continue;
            };

            let Ok(text_page) = page.text() else {
                continue;
            };

            let Ok(search) = text_page.search(&query, &options) else {
                continue;
            };

            // 使用 find_next 循环代替 iter(SearchDirection)
            loop {
                let Some(segments) = search.find_next() else {
                    break;
                };
                for seg in segments.iter() {
                    let bounds = seg.bounds();
                    hits.push(SearchHit {
                        page: page_idx,
                        rect: egui::Rect::from_min_max(
                            egui::pos2(bounds.left().value, bounds.top().value),
                            egui::pos2(bounds.right().value, bounds.bottom().value),
                        ),
                        _context: format!("第 {} 页", page_idx + 1),
                    });
                }
            }
        }

        self.hits = hits;
        self.current_hit = 0;
        ctx.request_repaint();
    }

    pub fn next_hit(&mut self, forward: bool) -> Option<&SearchHit> {
        if self.hits.is_empty() {
            return None;
        }
        if forward {
            self.current_hit = (self.current_hit + 1) % self.hits.len();
        } else {
            self.current_hit = (self.current_hit + self.hits.len() - 1) % self.hits.len();
        }
        Some(&self.hits[self.current_hit])
    }
}

impl Default for SearchState {
    fn default() -> Self {
        Self::new()
    }
}
