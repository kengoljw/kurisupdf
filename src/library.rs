//! 图纸库：跨 PDF 的离线全文搜索（索引缓存在 exe 旁 `kurisupdf-library.json`）。
//! 抽字只做一次，按 路径+大小+mtime 复用；搜索纯内存子串匹配，不开网络。

use crate::search::extract_page;
use eframe::egui;
use kurisupdf::pdfguard;
use kurisupdf::textexport::group_blocks;
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Instant, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DocEntry {
    size: u64,
    mtime_ms: u64,
    pages: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct LibraryIndex {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    docs: HashMap<String, DocEntry>,
}

/// 一条跨文件搜索命中。
#[derive(Clone, Debug)]
pub struct LibHit {
    pub path: PathBuf,
    pub page: usize,
    pub context: String,
}

enum LibCmd {
    /// 扫描/更新文件夹索引，然后按 query 搜索。
    SearchFolder {
        folder: PathBuf,
        query: String,
        pdfium: Option<&'static Pdfium>,
    },
    /// 文件夹未变，只按新 query 搜已有索引。
    Search { query: String },
}

enum LibMsg {
    Progress { done: usize, total: usize, name: String },
    Results {
        query: String,
        hits: Vec<LibHit>,
        docs: usize,
        pages: usize,
        elapsed_ms: u128,
        indexed: usize,
    },
    Error(String),
}

fn index_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("kurisupdf-library.json");
            // exe 目录只读时退回临时目录
            if std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&p)
                .is_ok()
            {
                return p;
            }
        }
    }
    std::env::temp_dir().join("kurisupdf-library.json")
}

fn canonical_key(p: &Path) -> String {
    let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = c.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        // Windows 路径大小写不敏感；统一小写做前缀过滤
        return s.to_lowercase();
    }
    #[cfg(not(windows))]
    {
        s
    }
}

fn mtime_ms(md: &std::fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 递归收集 PDF（限制深度，避免符号链接环）。
fn collect_pdfs(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 8 || out.len() >= 2000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        let Ok(ft) = ent.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_pdfs(&p, out, depth + 1);
        } else if ft.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("pdf"))
                .unwrap_or(false)
        {
            out.push(p);
        }
    }
}

fn load_index(path: &Path) -> LibraryIndex {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<LibraryIndex>(&t).ok())
        .unwrap_or_default()
}

fn save_index(path: &Path, idx: &LibraryIndex) {
    let Ok(text) = serde_json::to_string(idx) else {
        return;
    };
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::rename(&tmp, path);
    }
}

/// 抽一份 PDF 每页的文字（聚成块后按行拼接，给搜索上下文用）。
fn extract_pdf_pages(doc: &PdfDocument<'static>) -> Vec<String> {
    let page_count = {
        let _g = pdfguard::lock();
        doc.pages().len() as usize
    };
    let mut pages = Vec::with_capacity(page_count);
    for i in 0..page_count {
        while !pdfguard::background_allowed(300) {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let _g = pdfguard::lock();
        let pt = doc
            .pages()
            .get(i as i32)
            .ok()
            .map(|p| match p.text() {
                Ok(tp) => {
                    let pt = extract_page(&tp);
                    group_blocks(&pt)
                        .into_iter()
                        .map(|b| b.text)
                        .collect::<Vec<_>>()
                        .join("\n")
                }
                Err(_) => String::new(),
            })
            .unwrap_or_default();
        pages.push(pt);
    }
    pages
}

/// 纯内存搜索：返回命中文件/页/上下文。
pub fn search_hits(
    index: &LibraryIndex,
    folder: Option<&Path>,
    query: &str,
    limit: usize,
) -> Vec<LibHit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let q_lower = q.to_lowercase();
    let folder_prefix = folder.map(canonical_key);
    let mut keys: Vec<&String> = index
        .docs
        .keys()
        .filter(|k| match &folder_prefix {
            Some(f) => k.starts_with(f.as_str()),
            None => true,
        })
        .collect();
    keys.sort();
    let mut hits = Vec::new();
    for key in keys {
        let Some(entry) = index.docs.get(key) else {
            continue;
        };
        for (pi, page) in entry.pages.iter().enumerate() {
            if hits.len() >= limit {
                return hits;
            }
            let lower = page.to_lowercase();
            let mut from = 0usize;
            let mut per_page = 0usize;
            while per_page < 5 && hits.len() < limit {
                let Some(off) = lower[from..].find(&q_lower) else {
                    break;
                };
                let abs = from + off;
                let chars: Vec<char> = page.chars().collect();
                let lower_chars: Vec<char> = lower.chars().collect();
                // 字节偏移 → 字符下标
                let ci = lower_chars.len().min(lower[..abs].chars().count());
                let n = q_lower.chars().count();
                let start = ci.saturating_sub(28);
                let end = (ci + n + 36).min(chars.len());
                let mut ctx: String = chars[start..end].iter().collect();
                ctx = ctx.replace(['\n', '\r', '\t'], " ");
                ctx = ctx.split_whitespace().collect::<Vec<_>>().join(" ");
                if start > 0 {
                    ctx.insert(0, '…');
                }
                if end < chars.len() {
                    ctx.push('…');
                }
                hits.push(LibHit {
                    path: PathBuf::from(key),
                    page: pi,
                    context: ctx,
                });
                per_page += 1;
                from = abs + q_lower.len().max(1);
                if from >= lower.len() {
                    break;
                }
                // 防止 UTF-8 边界被切在字符中
                while from < lower.len() && !lower.is_char_boundary(from) {
                    from += 1;
                }
            }
        }
    }
    hits
}

fn worker(rx: Receiver<LibCmd>, tx: Sender<LibMsg>, index_path: PathBuf) {
    let mut index = load_index(&index_path);
    let mut current_folder: Option<PathBuf> = None;
    let mut last_query = String::new();
    while let Ok(cmd) = rx.recv() {
        match cmd {
            LibCmd::SearchFolder { folder, query, pdfium } => {
                let folder_key = canonical_key(&folder);
                current_folder = Some(folder.clone());
                last_query = query.clone();
                let mut pdfs = Vec::new();
                collect_pdfs(&folder, &mut pdfs, 0);
                let total = pdfs.len();
                let mut indexed = 0usize;
                let mut dirty = false;
                for (i, p) in pdfs.iter().enumerate() {
                    let key = canonical_key(p);
                    let md = match std::fs::metadata(p) {
                        Ok(m) => m,
                        Err(_) => continue,
                    };
                    let size = md.len();
                    let mtime = mtime_ms(&md);
                    let _ = tx.send(LibMsg::Progress {
                        done: i,
                        total,
                        name: p
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    });
                    let fresh = index
                        .docs
                        .get(&key)
                        .map(|e| e.size == size && e.mtime_ms == mtime)
                        .unwrap_or(false);
                    if fresh {
                        continue;
                    }
                    let Some(pdfium) = pdfium else {
                        continue;
                    };
                    let doc = {
                        let _g = pdfguard::lock();
                        pdfium.load_pdf_from_file(p, None).ok()
                    };
                    let Some(doc) = doc else {
                        continue;
                    };
                    let doc = doc.into();
                    let pages = extract_pdf_pages(&doc);
                    index.docs.insert(
                        key,
                        DocEntry {
                            size,
                            mtime_ms: mtime,
                            pages,
                        },
                    );
                    dirty = true;
                    indexed += 1;
                }
                // 清理该文件夹下已不存在的旧条目
                let prefix = format!("{folder_key}{}", std::path::MAIN_SEPARATOR);
                index
                    .docs
                    .retain(|k, _| !k.starts_with(&folder_key + &std::path::MAIN_SEPARATOR.to_string()) && !(k == &folder_key) );
                let _ = prefix;
                if dirty {
                    save_index(&index_path, &index);
                }
                emit_results(&index, Some(&folder), &query, &tx, indexed);
                let _ = &mut last_query;
            }
            LibCmd::Search { query } => {
                last_query = query.clone();
                emit_results(&index, current_folder.as_deref(), &query, &tx, 0);
            }
        }
    }
}

fn emit_results(
    index: &LibraryIndex,
    folder: Option<&Path>,
    query: &str,
    tx: &Sender<LibMsg>,
    indexed: usize,
) {
    let t0 = Instant::now();
    let hits = search_hits(index, folder, query, 300);
    let folder_prefix = folder.map(canonical_key);
    let docs = index
        .docs
        .keys()
        .filter(|k| match &folder_prefix {
            Some(f) => k.starts_with(f.as_str()),
            None => true,
        })
        .count();
    let pages = index
        .docs
        .iter()
        .filter(|(k, _)| match &folder_prefix {
            Some(f) => k.starts_with(f.as_str()),
            None => true,
        })
        .map(|(_, e)| e.pages.len())
        .sum();
    let _ = tx.send(LibMsg::Results {
        query: query.to_string(),
        hits,
        docs,
        pages,
        elapsed_ms: t0.elapsed().as_millis(),
        indexed,
    });
}

/// 图纸库搜索窗口状态。
pub struct LibraryState {
    pub show: bool,
    pub folder: Option<PathBuf>,
    pub query: String,
    pub status: String,
    pub hits: Vec<LibHit>,
    pub busy: bool,
    pub progress: Option<(usize, usize, String)>,
    indexed_folder: Option<PathBuf>,
    prefilled_query: Option<String>,
    tx: Sender<LibCmd>,
    rx: Receiver<LibMsg>,
    last_query_change: Option<Instant>,
    issued_query: String,
}

impl LibraryState {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<LibCmd>();
        let (msg_tx, msg_rx) = mpsc::channel::<LibMsg>();
        let ip = index_path();
        let _ = std::thread::Builder::new()
            .name("kurisu-library".into())
            .spawn(move || worker(cmd_rx, msg_tx, ip));
        Self {
            show: false,
            folder: None,
            query: String::new(),
            status: String::new(),
            hits: Vec::new(),
            busy: false,
            progress: None,
            indexed_folder: None,
            prefilled_query: None,
            tx: cmd_tx,
            rx: msg_rx,
            last_query_change: None,
            issued_query: String::new(),
        }
    }

    /// 带关键词打开窗口（从菜单进来时默认空）。
    pub fn open(&mut self, query: Option<String>) {
        self.show = true;
        if let Some(q) = query {
            self.query = q;
            self.last_query_change = Some(Instant::now());
        }
    }

    fn issue_search(&mut self, pdfium: Option<&'static Pdfium>, debounce: bool) {
        let folder = self.folder.clone();
        let query = self.query.to_string();
        if let Some(f) = &folder {
            let same = self.indexed_folder.as_ref() == Some(f);
            if same && !debounce {
                self.busy = true;
                let _ = self.tx.send(LibCmd::Search {
                    query: query.to_string(),
                });
                self.issued_query = query;
            } else if !same {
                self.busy = true;
                self.progress = Some((0, 0, String::new()));
                let _ = self.tx.send(LibCmd::SearchFolder {
                    folder: f.clone(),
                    query: query.to_string(),
                    pdfium,
                });
                self.issued_query = query;
            } else if query != self.issued_query {
                self.busy = true;
                let _ = self.tx.send(LibCmd::Search {
                    query: query.to_string(),
                });
                self.issued_query = query;
            }
        }
    }

    fn poll(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(LibMsg::Progress { done, total, name }) => {
                    self.busy = true;
                    self.progress = Some((done, total, name));
                }
                Ok(LibMsg::Results {
                    query: _,
                    hits,
                    docs,
                    pages,
                    elapsed_ms,
                    indexed,
                }) => {
                    self.hits = hits;
                    self.busy = false;
                    self.progress = None;
                    let extra = if indexed > 0 {
                        format!("，新索引 {indexed} 个文件")
                    } else {
                        String::new()
                    };
                    self.status = format!(
                        "{} 个文件 / {} 页，命中 {} 条（{} ms）{}",
                        docs,
                        pages,
                        self.hits.len(),
                        elapsed_ms,
                        extra
                    );
                }
                Ok(LibMsg::Error(e)) => {
                    self.busy = false;
                    self.progress = None;
                    self.status = e;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.busy = false;
                    break;
                }
            }
        }
    }

    /// 画窗口；点到某条结果时返回它。
    pub fn window(&mut self, ctx: &egui::Context, pdfium: Option<&'static Pdfium>) -> Option<LibHit> {
        if !self.show {
            return None;
        }
        self.poll();
        let mut chosen: Option<LibHit> = None;
        let mut issue: Option<bool> = None; // Some(true)=强制重扫, Some(false)=只搜
        let prefill = self.prefilled_query.take();
        egui::Window::new("图纸库搜索")
            .open(&mut self.show)
            .default_width(460.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("选择文件夹…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_title("选择要索引的图纸文件夹")
                            .pick_folder()
                        {
                            self.folder = Some(dir);
                            self.indexed_folder = None;
                            issue = Some(true);
                        }
                    }
                    match &self.folder {
                        Some(f) => ui.label(
                            egui::RichText::new(f.display().to_string()).small(),
                        ),
                        None => ui.label(egui::RichText::new("还没选文件夹").weak()),
                    };
                });
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text("搜图纸里的文字（支持中文）…")
                            .desired_width(300.0),
                    );
                    if resp.changed() {
                        self.last_query_change = Some(Instant::now());
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        issue = Some(false);
                    }
                    if ui.button("搜索").clicked() {
                        issue = Some(false);
                    }
                });
                if let Some((done, total, name)) = &self.progress {
                    if *total > 0 {
                        ui.add(
                            egui::ProgressBar::new(*done as f32 / *total as f32)
                                .text(format!("{}/{}  {name}", done, total)),
                        );
                    } else {
                        ui.label("正在扫描文件夹…");
                    }
                }
                if !self.status.is_empty() {
                    ui.label(egui::RichText::new(&self.status).small().weak());
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        if self.hits.is_empty() && !self.busy {
                            ui.label(
                                egui::RichText::new("没有命中（索引只在本地，不联网）")
                                    .weak(),
                            );
                        }
                        for (i, h) in self.hits.iter().enumerate() {
                            let name = h
                                .path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let dir = h
                                .path
                                .parent()
                                .map(|d| d.display().to_string())
                                .unwrap_or_default();
                            let resp = ui
                                .push_id(i, |ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{name}  ·  第 {} 页",
                                                h.page + 1
                                            ))
                                            .strong(),
                                        );
                                        ui.label(
                                            egui::RichText::new(&h.context).small(),
                                        );
                                        ui.label(
                                            egui::RichText::new(dir)
                                                .small()
                                                .weak(),
                                        );
                                    });
                                })
                                .response
                                .interact(egui::Sense::click());
                            if resp.clicked() {
                                chosen = Some(h.clone());
                            }
                        }
                    });
                if let Some(pre) = prefill {
                    self.query = pre;
                    self.last_query_change = Some(Instant::now());
                }
                // 查询防抖 300ms；选文件夹/回车/点搜索立刻触发
                if let Some(force) = issue {
                    if force {
                        self.indexed_folder = None;
                    }
                    self.last_query_change = None;
                    self.issue_search(pdfium, false);
                } else if let Some(t) = self.last_query_change {
                    if t.elapsed().as_millis() >= 300 {
                        self.last_query_change = None;
                        self.issue_search(pdfium, false);
                    } else {
                        ctx.request_repaint_after(std::time::Duration::from_millis(80));
                    }
                }
            });
        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
        chosen
    }
}

impl Default for LibraryState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx() -> LibraryIndex {
        let mut docs = HashMap::new();
        docs.insert(
            "c:\\draw\\a.pdf".to_string(),
            DocEntry {
                size: 1,
                mtime_ms: 1,
                pages: vec!["一层平面图 楼梯间 防火门".into(), "二层说明".into()],
            },
        );
        docs.insert(
            "c:\\draw\\b.pdf".to_string(),
            DocEntry {
                size: 1,
                mtime_ms: 1,
                pages: vec!["配电箱 防火门".into()],
            },
        );
        LibraryIndex { version: 1, docs }
    }

    #[test]
    fn searches_across_files_and_pages() {
        let i = idx();
        let hits = search_hits(&i, Some(Path::new("C:\\draw")), "防火门", 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].page, 0);
        assert!(hits[0].context.contains("防火门"));
    }

    #[test]
    fn empty_query_returns_nothing() {
        let i = idx();
        assert!(search_hits(&i, None, "  ", 10).is_empty());
    }

    #[test]
    fn context_is_bounded_and_marks_ellipsis() {
        let mut docs = HashMap::new();
        let long = format!("{}目标{}", "前".repeat(60), "后".repeat(60));
        docs.insert(
            "c:\\x.pdf".into(),
            DocEntry {
                size: 1,
                mtime_ms: 1,
                pages: vec![long],
            },
        );
        let i = LibraryIndex { version: 1, docs };
        let hits = search_hits(&i, None, "目标", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].context.starts_with('…'));
        assert!(hits[0].context.ends_with('…'));
        assert!(hits[0].context.chars().count() < 90);
    }
}
