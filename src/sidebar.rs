//! 侧边栏：缩略图 + 书签大纲。
//!
//! 用法：
//! - 在主循环调用 `sidebar.show(ui, ctx, &mut app_state)` 显示左侧可折叠面板
//! - 面板内有两个 Tab：缩略图 / 书签

use eframe::egui;
use pdfium_render::prelude::*;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

/// 缩略图生成请求。
struct ThumbRequest {
    page: usize,
    max_size: i32,
    doc: Arc<PdfDocument<'static>>,
}

/// 缩略图生成结果。
struct ThumbResult {
    page: usize,
    image: egui::ColorImage,
}

/// 侧边栏状态。
pub struct Sidebar {
    thumb_textures: std::collections::HashMap<usize, egui::TextureHandle>,
    req_tx: Option<mpsc::Sender<ThumbRequest>>,
    result_rx: mpsc::Receiver<ThumbResult>,
    active_tab: SidebarTab,
    bookmarks: Vec<BookmarkItem>,
    bookmarks_expanded: bool,
    _thumb_thread: Option<thread::JoinHandle<()>>,
    /// 尚未开始生成的缩略图任务（等首页画完再发，避免和首页渲染抢 pdfium）
    pending_doc: Option<Arc<PdfDocument<'static>>>,
    /// 书签还没解析（PDFium 忙时推迟，见 pdfguard）
    bookmarks_dirty: bool,
    /// 当前文档（书签延迟解析时要用）
    doc_ref: Option<Arc<PdfDocument<'static>>>,
    /// 正在拖动的缩略图（页码）
    drag_from: Option<usize>,
    /// 拖放结束后的「(从, 到)」，由主程序取走并真正改文件
    pending_move: Option<(usize, usize)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Thumbnails,
    Bookmarks,
}

#[derive(Clone, Debug)]
struct BookmarkItem {
    title: String,
    page: usize,
    level: usize,
    has_children: bool,
    expanded: bool,
}

impl Sidebar {
    pub fn new() -> Self {
        let (req_tx, req_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();

        let handle = thread::Builder::new()
            .name("thumb-gen".into())
            .spawn(move || thumb_loop(req_rx, result_tx))
            .ok();

        Self {
            thumb_textures: std::collections::HashMap::new(),
            req_tx: Some(req_tx),
            result_rx,
            active_tab: SidebarTab::Thumbnails,
            bookmarks: Vec::new(),
            bookmarks_expanded: true,
            _thumb_thread: handle,
            pending_doc: None,
            bookmarks_dirty: false,
            doc_ref: None,
            drag_from: None,
            pending_move: None,
        }
    }

    pub fn set_document(&mut self, doc: &Arc<PdfDocument<'static>>, _ctx: &egui::Context) {
        self.thumb_textures.clear();
        self.bookmarks.clear();
        self.bookmarks_dirty = true;
        self.doc_ref = Some(doc.clone());
        self.parse_bookmarks(doc);
        // 缩略图先攒着：等首页画出来再开始，不然会和首页渲染抢 PDFium（首屏会明显变慢）
        self.pending_doc = Some(doc.clone());
    }

    /// 每帧调一次：补上还欠的活（PDFium 忙时被推迟的书签解析）。
    pub fn tick(&mut self) {
        if self.bookmarks_dirty {
            if let Some(doc) = self.doc_ref.clone() {
                self.parse_bookmarks(&doc);
            }
        }
    }

    /// 首页已经画完，可以开始生成缩略图了。
    pub fn begin_thumbs(&mut self) {
        // 排障开关：KURISU_NO_THUMBS=1 时不生成缩略图（怀疑并发时用）
        if std::env::var("KURISU_NO_THUMBS").is_ok() {
            self.pending_doc = None;
            return;
        }
        let Some(doc) = self.pending_doc.take() else {
            return;
        };
        if let Some(tx) = &self.req_tx {
            let page_count = doc.pages().len() as usize;
            for page in 0..page_count {
                let _ = tx.send(ThumbRequest {
                    page,
                    max_size: 160,
                    doc: doc.clone(),
                });
            }
        }
    }

    fn parse_bookmarks(&mut self, doc: &PdfDocument<'static>) {
        if let Some(root) = doc.bookmarks().root() {
            let mut items = Vec::new();
            self.collect_siblings(Some(root), 0, &mut items);
            self.bookmarks = items;
        }
    }

    /// 递归遍历同级链 + 每个节点的子节点。
    fn collect_siblings(
        &self,
        first: Option<PdfBookmark<'_>>,
        level: usize,
        items: &mut Vec<BookmarkItem>,
    ) {
        let mut current = first;
        while let Some(bm) = current {
            let title = bm.title().unwrap_or_else(|| "（无标题）".to_string());
            let page = bm
                .destination()
                .and_then(|d| d.page_index().ok())
                .map(|i| i as usize)
                .unwrap_or(0);
            let has_children = bm.children_len() > 0;

            items.push(BookmarkItem {
                title,
                page,
                level,
                has_children,
                expanded: self.bookmarks_expanded,
            });

            // 先递归子节点（深度优先，保持层级顺序）
            if let Some(child) = bm.first_child() {
                self.collect_siblings(Some(child), level + 1, items);
            }

            // 再处理同级下一个
            current = bm.next_sibling();
        }
    }

    pub fn collect_thumbs(&mut self, ctx: &egui::Context) {
        while let Ok(result) = self.result_rx.try_recv() {
            let color = result.image;
            let tex = ctx.load_texture(
                format!("thumb-{}", result.page),
                color,
                egui::TextureOptions::LINEAR,
            );
            self.thumb_textures.insert(result.page, tex);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> Option<usize> {
        self.collect_thumbs(ctx);

        let mut selected_page = None;

        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(220.0)
            .size_range(180.0..=360.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let thumbnails_selected = self.active_tab == SidebarTab::Thumbnails;
                    if ui.selectable_label(thumbnails_selected, " 缩略图").clicked() {
                        self.active_tab = SidebarTab::Thumbnails;
                    }
                    let bookmarks_selected = self.active_tab == SidebarTab::Bookmarks;
                    if ui.selectable_label(bookmarks_selected, "大纲").clicked() {
                        self.active_tab = SidebarTab::Bookmarks;
                    }
                });
                ui.separator();

                match self.active_tab {
                    SidebarTab::Thumbnails => {
                        selected_page = self.show_thumbnails(ui);
                    }
                    SidebarTab::Bookmarks => {
                        selected_page = self.show_bookmarks(ui);
                    }
                }
            });

        selected_page
    }

    fn show_thumbnails(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let mut selected = None;
        let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
        let pointer = ui.ctx().input(|i| i.pointer.hover_pos());
        let released = ui.ctx().input(|i| i.pointer.any_released());
        let mut dragging = self.drag_from.is_some();

        // 鼠标拖动默认不会滚屏（DragScroll::OnTouch），所以拖拽换页序不会和滚屏抢
        egui::ScrollArea::vertical()
            .id_salt("thumbs")
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    let mut ordered: Vec<(usize, egui::TextureHandle)> = self
                        .thumb_textures
                        .iter()
                        .map(|(p, t)| (*p, t.clone()))
                        .collect();
                    ordered.sort_by_key(|(p, _)| *p);
                    for (page, tex) in ordered {
                        let size = tex.resolution_vec2();
                        let aspect = size.y / size.x.max(1.0);
                        let w = ui.available_width().min(200.0);
                        let h = w * aspect;

                        let resp = ui
                            .add(
                                egui::Image::new(&tex)
                                    .fit_to_exact_size(egui::vec2(w, h))
                                    .sense(egui::Sense::click_and_drag()),
                            )
                            .on_hover_text(format!("第 {} 页（拖动可调整页序）", page + 1));

                        if resp.drag_started() {
                            self.drag_from = Some(page);
                            dragging = true;
                        }
                        if resp.clicked() {
                            selected = Some(page);
                        }
                        // 落点提示：拖动时，指针所在的缩略图上沿画一条线
                        if dragging && self.drag_from != Some(page) {
                            if let Some(p) = pointer {
                                if resp.rect.contains(p) {
                                    ui.painter().hline(
                                        resp.rect.x_range(),
                                        resp.rect.top(),
                                        egui::Stroke::new(3.0, ui.visuals().selection.bg_fill),
                                    );
                                }
                            }
                        }
                        rects.push((page, resp.rect));
                        ui.add_space(4.0);
                    }
                });
            });

        if dragging {
            if let Some(p) = pointer {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if let Some((to, _)) = rects.iter().find(|(_, r)| r.contains(p)) {
                    if self.drag_from != Some(*to) && released {
                        self.pending_move = Some((self.drag_from.unwrap(), *to));
                    }
                }
            }
            if released {
                self.drag_from = None;
            }
        }

        selected
    }

    /// 取走「拖拽换页序」的请求。
    pub fn take_pending_move(&mut self) -> Option<(usize, usize)> {
        self.pending_move.take()
    }

    fn show_bookmarks(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let mut selected = None;

        ui.horizontal(|ui| {
            if ui.button(if self.bookmarks_expanded { "全部折叠" } else { "全部展开" }).clicked() {
                self.bookmarks_expanded = !self.bookmarks_expanded;
                for item in &mut self.bookmarks {
                    item.expanded = self.bookmarks_expanded;
                }
            }
        });
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut i = 0;
            while i < self.bookmarks.len() {
                let has_children = self.bookmarks[i].has_children;
                let current_level = self.bookmarks[i].level;
                let title = self.bookmarks[i].title.clone();
                let page = self.bookmarks[i].page;
                let expanded = self.bookmarks[i].expanded;

                let mut arrow_clicked = false;
                let mut label_clicked = false;

                ui.horizontal(|ui| {
                    ui.add_space((self.bookmarks[i].level as f32) * 14.0);

                    if has_children {
                        let arrow = if expanded { "▼" } else { "▶" };
                        if ui.small_button(arrow).clicked() {
                            arrow_clicked = true;
                        }
                    } else {
                        ui.add_space(16.0);
                    }

                    let label = ui
                        .selectable_label(false, &title)
                        .on_hover_text(format!("第 {} 页", page + 1));
                    if label.clicked() {
                        label_clicked = true;
                    }
                });

                if arrow_clicked {
                    self.bookmarks[i].expanded = !expanded;
                }
                if label_clicked {
                    selected = Some(page);
                }

                if has_children && !self.bookmarks[i].expanded {
                    i += 1;
                    while i < self.bookmarks.len() && self.bookmarks[i].level > current_level {
                        i += 1;
                    }
                    continue;
                }

                i += 1;
            }
        });

        selected
    }
}

fn thumb_loop(rx: mpsc::Receiver<ThumbRequest>, tx: mpsc::Sender<ThumbResult>) {
    while let Ok(req) = rx.recv() {
        // 缩略图是后台活儿：有区域图在等、或者用户刚在缩放/平移，就先让路。
        // （否则一张密集图纸的缩略图要解析整页，能把区域图压住好几秒）
        while !kurisupdf::pdfguard::background_allowed(400) {
            std::thread::sleep(std::time::Duration::from_millis(25));
            // 期间放弃这一张也没关系：下次打开还会再请求
            if rx.try_recv().is_ok() {
                // 有新请求进来就直接切到它，免得卡在旧的上面
                break;
            }
        }
        // 缩略图和页面渲染同时调用 PDFium 会崩（PDFium 不是线程安全的库），
        // 所以所有 PDFium 调用都要经过这把全局锁。
        let _guard = kurisupdf::pdfguard::lock();
        let page = match req.doc.pages().get(req.page as i32) {
            Ok(p) => p,
            Err(_) => continue,
        };

        let pw = page.width().value;
        let ph = page.height().value;
        let scale = (req.max_size as f32 / pw.max(ph)).min(1.0);
        let tw = (pw * scale).max(1.0).round() as i32;
        let th = (ph * scale).max(1.0).round() as i32;

        let config = PdfRenderConfig::new()
            .set_target_width(tw)
            .set_maximum_height(th)
            .render_annotations(false)
            .render_form_data(false)
            .use_print_quality(false);

        let Ok(img) = page.render_with_config(&config).and_then(|b| b.as_image()) else {
            continue;
        };

        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width() as usize, rgba.height() as usize);
        let color = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba.into_raw());

        let _ = tx.send(ThumbResult {
            page: req.page,
            image: color,
        });
    }
}
