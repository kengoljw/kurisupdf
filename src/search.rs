//! 文本搜索模块。

use eframe::egui;
use pdfium_render::prelude::*;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

use kurisupdf::textlayer::{FoldedText, PageText};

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
    /// 后台搜索在途（"搜索中…"）
    pub pending: bool,
    /// 最近发出去那一次搜索的 tag / 原文（过滤旧结果用）
    pub issued_tag: u64,
    pub issued_query: String,
    /// 上一帧见过的 query（检测"输入变了"用）
    pub prev_query: String,
    /// 这次搜索是什么时候发出去的（量"首次抽取 vs 二次命中"用）
    pub issued_at: Option<std::time::Instant>,
    tag_seq: u64,
}

impl SearchState {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            hits: Vec::new(),
            current_hit: 0,
            trigger_search: false,
            last_search: None,
            pending: false,
            issued_tag: 0,
            issued_query: String::new(),
            prev_query: String::new(),
            issued_at: None,
            tag_seq: 0,
        }
    }

    pub fn reset(&mut self) {
        self.query.clear();
        self.hits.clear();
        self.current_hit = 0;
        self.trigger_search = false;
        self.last_search = None;
        self.pending = false;
        self.issued_tag = 0;
        self.issued_query.clear();
    }

    /// 输入变了没有（viewer 每帧查一次）。
    pub fn query_changed(&mut self) -> bool {
        if self.query != self.prev_query {
            self.prev_query = self.query.clone();
            true
        } else {
            false
        }
    }

    /// 跳过防抖（截图/脚本里要立刻见到结果）。
    pub fn skip_debounce(&mut self) {
        self.last_search = None;
        self.trigger_search = true;
    }

    /// 300ms 防抖：太近就推迟到下一帧（`trigger_search` 会一直挂着）。
    pub fn should_run_now(&mut self) -> bool {
        let now = std::time::Instant::now();
        if let Some(last) = self.last_search {
            if now.duration_since(last).as_millis() < 300 {
                self.trigger_search = true;
                return false;
            }
        }
        self.last_search = Some(now);
        true
    }

    /// 记下这次发出的搜索；后台线程回来时，只有 (tag, query) 都对得上才采纳。
    pub fn mark_issued(&mut self, query: &str) {
        self.tag_seq += 1;
        self.issued_tag = self.tag_seq;
        self.issued_query = query.to_string();
        self.pending = true;
        self.trigger_search = false;
        self.issued_at = Some(std::time::Instant::now());
    }

    /// 最近一次发出搜索的 tag（给后台线程用来标识这一轮）。
    pub fn last_tag(&self) -> u64 {
        self.issued_tag
    }

    /// 应用一条后台搜索结果（过期的直接丢）。
    pub fn apply_reply(&mut self, reply: &SearchReply) {
        if reply.tag != self.issued_tag || reply.query != self.issued_query {
            return;
        }
        self.hits = reply.hits.clone();
        self.current_hit = 0;
        self.pending = false;
    }

    pub fn clear(&mut self) {
        self.hits.clear();
        self.current_hit = 0;
    }

    pub fn has_results(&self) -> bool {
        !self.hits.is_empty()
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

/// 后台搜索结果（线程 → 主线程）。
#[derive(Clone, Debug)]
pub struct SearchReply {
    pub gen: u64,
    pub tag: u64,
    pub query: String,
    pub hits: Vec<SearchHit>,
}

/// 把一页的 pdfium 文本抽成 `PageText`（字符 + 包围盒）。
///
/// 这是唯一碰 pdfium 的一步，也是"首次数秒"的来源；之后搜索全在内存里做。
pub fn extract_page(tp: &PdfPageText) -> PageText {
    let mut chars = String::new();
    let mut boxes: Vec<[f32; 4]> = Vec::new();
    for ch in tp.chars().iter() {
        let c = char::from_u32(ch.unicode_value()).unwrap_or('\u{FFFD}');
        chars.push(c);
        match ch.loose_bounds() {
            Ok(b) => boxes.push([
                b.left().value,
                b.top().value,
                b.right().value,
                b.bottom().value,
            ]),
            Err(_) => boxes.push([f32::NAN; 4]),
        }
    }
    PageText { chars, boxes }
}

// ===== 后台搜索线程 =====

#[derive(Clone)]
enum SearchCmd {
    /// 跑一次全文搜索：抽完缺的文本层（数秒，仅首次）+ 纯内存匹配。
    Run {
        doc: Option<Arc<PdfDocument<'static>>>,
        gen: u64,
        query: String,
        ci: bool,
        tag: u64,
    },
}

/// 后台搜索线程 + 文本层缓存（按 `gen` 失效，换文档/换标签就重新抽）。
pub struct SearchService {
    tx: mpsc::Sender<SearchCmd>,
    reply_rx: mpsc::Receiver<SearchReply>,
}

impl SearchService {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<SearchCmd>();
        let (reply_tx, reply_rx) = mpsc::channel::<SearchReply>();
        thread::Builder::new()
            .name("pdfium-search".into())
            .spawn(move || search_loop(&rx, reply_tx))
            .expect("spawn search thread failed");
        Self {
            tx,
            reply_rx,
        }
    }

    /// 发一次搜索请求。`gen` 变了线程就重抽文本层。
    pub fn run(&self, doc: Option<Arc<PdfDocument<'static>>>, gen: u64, query: String, ci: bool, tag: u64) {
        let _ = self.tx.send(SearchCmd::Run { doc, gen, query, ci, tag });
    }

    /// 取走已经完成的搜索结果（没有就 None）。
    pub fn poll(&mut self) -> Option<SearchReply> {
        self.reply_rx.try_recv().ok()
    }
}

fn search_loop(rx: &mpsc::Receiver<SearchCmd>, reply_tx: mpsc::Sender<SearchReply>) {
    let mut gen: u64 = u64::MAX;
    let mut layers: Vec<Option<PageLayer>> = Vec::new();
    for cmd in rx {
        match cmd {
            SearchCmd::Run {
                doc,
                gen: g,
                query,
                ci,
                tag,
            } => {
                if g != gen {
                    layers = Vec::new();
                    gen = g;
                }
                let hits = if let Some(d) = doc.as_ref() {
                    ensure_layers(d, &mut layers);
                    search_layers(&mut layers, &query, ci)
                } else {
                    Vec::new()
                };
                let _ = reply_tx.send(SearchReply {
                    gen: g,
                    tag,
                    query,
                    hits,
                });
            }
        }
    }
}

/// 一页的文本层，外加按需折出的小写副本。
///
/// `folded` 与 `text` 同生同改（只在这里造、只在 `text` 不变时留着），
/// 所以「换文档就整层丢掉重建」时缓存不会过期——`gen` 变就 `layers = Vec::new()`。
struct PageLayer {
    text: PageText,
    folded: Option<FoldedText>,
}

impl PageLayer {
    fn new(text: PageText) -> Self {
        Self {
            text,
            folded: None,
        }
    }

    /// 搜这一页；不区分大小写时第一次顺手折好整页，之后同页再搜直接用。
    fn search(&mut self, query: &str, ci: bool) -> Vec<[f32; 4]> {
        if ci && self.folded.is_none() && !self.text.is_empty() {
            self.folded = Some(self.text.fold());
        }
        self.text.search_in(query, ci, self.folded.as_ref())
    }
}

/// 保证每页的文本层都抽好（缺的抽，抽过跳过）。协作让路：渲染/区域图在忙就先歇。
fn ensure_layers(doc: &Arc<PdfDocument<'static>>, layers: &mut Vec<Option<PageLayer>>) {
    let page_count = {
        let _g = kurisupdf::pdfguard::lock();
        doc.pages().len() as usize
    };
    layers.resize_with(page_count, || None);
    for i in 0..page_count {
        if layers[i].is_some() {
            continue;
        }
        // 整页渲染/区域图在等锁（或用户刚在操作）：先让路，别把它们挤到后面
        while !kurisupdf::pdfguard::background_allowed(400) {
            thread::sleep(std::time::Duration::from_millis(20));
        }
        let _g = kurisupdf::pdfguard::lock();
        // 注意：`PdfPageText` 借用 page，所以抽取必须在闭包里做完，
        // 不能把 `text()` 的结果带出闭包。
        let pt = doc
            .pages()
            .get(i as i32)
            .ok()
            .map(|p| match p.text() {
                Ok(tp) => extract_page(&tp),
                Err(_) => PageText::default(),
            })
            .unwrap_or_default();
        layers[i] = Some(PageLayer::new(pt));
    }
}

/// 纯内存匹配：把每页文本层里的命中翻成 `SearchHit`（不碰 pdfium、不拿锁）。
fn search_layers(layers: &mut [Option<PageLayer>], query: &str, ci: bool) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    for (page, layer) in layers.iter_mut().enumerate() {
        if let Some(pl) = layer {
            for b in pl.search(query, ci) {
                // `b` 是 [left, top, right, bottom]，PDF 的 y 向上 → top > bottom。
                // 而 `egui::Rect` 要求 min ≤ max，所以 min 用 bottom、max 用 top，
                // 这样 `draw_search_highlights` 里那套换算（min.y 当下边）才对得上。
                hits.push(SearchHit {
                    page,
                    rect: egui::Rect::from_min_max(
                        egui::pos2(b[0], b[3]),
                        egui::pos2(b[2], b[1]),
                    ),
                    _context: String::new(),
                });
            }
        }
    }
    hits
}
