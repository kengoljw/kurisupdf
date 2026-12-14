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
    /// 当前文档的页数：缩略图列表按它来铺，**不等渲染结果**
    /// （否则某页渲染失败或还没渲染完，这一页就从列表里凭空消失、页码也错位）
    page_count: usize,
    /// 每页的高宽比（h/w），给还没出图的页占位用。拿不到锁就留 None
    page_aspect: Vec<Option<f32>>,
    /// 页面尺寸还没采到（打开文档时渲染线程正握着锁，只能等它松手，见 tick）
    aspect_pending: bool,
    /// 书签还没解析（PDFium 忙时推迟，见 pdfguard）
    bookmarks_dirty: bool,
    /// 当前文档（书签延迟解析时要用）
    doc_ref: Option<Arc<PdfDocument<'static>>>,
    /// 正在拖动的缩略图（页码）
    drag_from: Option<usize>,
    /// 拖放结束后的「(从, 到)」，由主程序取走并真正改文件
    pending_move: Option<(usize, usize)>,
    /// 已经排过队的缩略图页号（避免每帧重复请求）
    thumb_requested: std::collections::HashSet<usize>,
    /// 主线程正在整页渲染的页号：这些页马上就有整页图，缩略图直接由它缩出来，
    /// 不要再排一次 PDFium 渲染（密集图纸一页要好几秒，重复渲一次等于翻页慢一倍）
    pending_pages: std::collections::HashSet<usize>,
    /// 缩略图也灰显（跟主画布的「底图灰显」联动）
    gray: bool,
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
            gray: std::env::var("KURISU_GRAY").is_ok(),
            page_count: 0,
            page_aspect: Vec::new(),
            aspect_pending: false,
            bookmarks_dirty: false,
            doc_ref: None,
            drag_from: None,
            pending_move: None,
            thumb_requested: std::collections::HashSet::new(),
            pending_pages: std::collections::HashSet::new(),
        }
    }

    /// 告诉侧栏：这些页主线程正在渲整页图，缩略图别再单独排一次渲染。
    pub fn set_pending_pages(&mut self, pages: impl IntoIterator<Item = usize>) {
        self.pending_pages.clear();
        self.pending_pages.extend(pages);
    }

    /// 用已经渲好的整页图直接生成缩略图（几毫秒，不碰 PDFium）。
    /// 切缩略图的灰显（底图灰显开关联动）：重新生成一遍。
    pub fn set_gray(&mut self, on: bool) {
        if self.gray == on {
            return;
        }
        self.gray = on;
        self.thumb_textures.clear();
        self.thumb_requested.clear();
        if let Some(doc) = self.doc_ref.clone() {
            for page in 0..self.page_count.min(3) {
                self.request_thumb(page, &doc);
            }
        }
    }

    pub fn provide_thumb(&mut self, ctx: &egui::Context, page: usize, image: &egui::ColorImage) {
        if self.thumb_textures.contains_key(&page) || self.thumb_requested.contains(&page) {
            return;
        }
        let (sw, sh) = (image.width(), image.height());
        if sw == 0 || sh == 0 {
            return;
        }
        // 缩到最长边 160（和缩略图线程一致）；按块取平均，线条不会闪
        let scale = (160.0 / sw.max(sh) as f32).min(1.0);
        let tw = ((sw as f32 * scale).round() as usize).max(1);
        let th = ((sh as f32 * scale).round() as usize).max(1);
        let mut pixels = Vec::with_capacity(tw * th);
        for y in 0..th {
            let sy0 = y * sh / th;
            let sy1 = ((y + 1) * sh / th).max(sy0 + 1);
            for x in 0..tw {
                let sx0 = x * sw / tw;
                let sx1 = ((x + 1) * sw / tw).max(sx0 + 1);
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                for yy in sy0..sy1 {
                    for xx in sx0..sx1 {
                        let c = image[(xx, yy)];
                        r += c.r() as u32;
                        g += c.g() as u32;
                        b += c.b() as u32;
                        n += 1;
                    }
                }
                let (mut r, mut g, mut b) = (
                    (r / n.max(1)) as u32,
                    (g / n.max(1)) as u32,
                    (b / n.max(1)) as u32,
                );
                if self.gray {
                    let y = (r * 299 + g * 587 + b * 114) / 1000;
                    r = y;
                    g = y;
                    b = y;
                }
                pixels.push(egui::Color32::from_rgb(r as u8, g as u8, b as u8));
            }
        }
        let thumb = egui::ColorImage::new([tw, th], pixels);
        let tex = ctx.load_texture(
            format!("thumb-{}", page),
            thumb,
            egui::TextureOptions::LINEAR,
        );
        self.thumb_textures.insert(page, tex);
        self.thumb_requested.insert(page);
    }

    /// `page_count` 由调用方在持 PDFium 锁时读好再传进来
    /// （这里再去 `doc.pages().len()` 就会在没有锁的情况下调 PDFium，
    /// 也可能被渲染线程卡住；旧版还在主线程同步解析书签，大图纸上会卡帧）。
    pub fn set_document(
        &mut self,
        doc: &Arc<PdfDocument<'static>>,
        page_count: usize,
        _ctx: &egui::Context,
    ) {
        self.thumb_textures.clear();
        self.thumb_requested.clear();
        self.bookmarks.clear();
        self.bookmarks_dirty = true;
        self.doc_ref = Some(doc.clone());
        // 页数在打开文档时就定下来：缩略图列表按它铺满，不等渲染结果
        self.page_count = page_count;
        // 页面尺寸/书签晚点再采：此刻渲染线程已经在画首页、锁肯定不在我们手上（见 tick）
        self.page_aspect = vec![None; self.page_count];
        self.aspect_pending = true;
        // 缩略图先攒着：等首页画出来再开始，不然会和首页渲染抢 PDFium（首屏会明显变慢）
        self.pending_doc = Some(doc.clone());
    }

    /// 每帧调一次：补上还欠的活（PDFium 忙时被推迟的书签解析）。
    pub fn tick(&mut self) {
        // 占位框要按真实页尺寸铺，才不会在缩略图出来时跳一下。
        // 采样要碰 PDFium，所以一直等到锁空出来（渲染线程休息的那一帧）。
        if self.aspect_pending {
            if let Some(doc) = self.doc_ref.clone() {
                if let Some(aspects) = sample_page_aspects(&doc, self.page_count) {
                    self.page_aspect = aspects;
                    self.aspect_pending = false;
                }
            }
        }
        if self.bookmarks_dirty {
            if let Some(doc) = self.doc_ref.clone() {
                // 拿不到锁就下一帧再试：绝不能为了书签让 UI 线程等渲染
                if let Some(_guard) = kurisupdf::pdfguard::try_lock() {
                    self.parse_bookmarks(&doc);
                    self.bookmarks_dirty = false;
                }
            }
        }
    }

    /// 还有没拿到锁、需要下一帧再试的后台初始化（书签/页面尺寸）。
    pub fn needs_work(&self) -> bool {
        self.aspect_pending || self.bookmarks_dirty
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
        // **只排前几页**：一张缩略图就是一次整页渲染（密集图纸 ~500ms，还要抢 PDFium 锁），
        // 50 页的图纸一次排满会把渲染线程占住十几秒，用户想翻页/放大都没反应。
        // 其余页在侧栏真正画到它（滚到可见区）时再排，见 show_thumbnails。
        // 慢机上只先排第 1 页，把 PDFium 留给用户当前要看的那页。
        let n = if kurisupdf::mem::slow_machine() { 1 } else { 3 };
        for page in 0..self.page_count.min(n) {
            self.request_thumb(page, &doc);
        }
    }

    /// 排一张缩略图（同一页只排一次）。
    fn request_thumb(&mut self, page: usize, doc: &Arc<PdfDocument<'static>>) {
        // 这一页主线程正在整页渲染：等它的图出来直接缩，别再抢 PDFium
        if self.pending_pages.contains(&page) {
            return;
        }
        if !self.thumb_requested.insert(page) {
            return;
        }
        if let Some(tx) = &self.req_tx {
            let _ = tx.send(ThumbRequest {
                page,
                max_size: 160,
                doc: doc.clone(),
            });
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

        // 列表按**页数**铺，不按“已生成的纹张”铺：
        // 后者会让还没渲染/渲染失败的页凭空消失，页码也跟着错位（拖动换页序会改错页）。
        let count = self.page_count;
        if count == 0 {
            ui.weak("（无可显示的页面）");
            return None;
        }
        let textures = self.thumb_textures.clone();
        // 占位框的默认比例：优先用文档自己的页尺寸，其次用已知纹张，最后猜一个 A 型横向
        let fallback_aspect = self
            .page_aspect
            .iter()
            .flatten()
            .next()
            .copied()
            .or_else(|| {
                textures
                    .values()
                    .next()
                    .map(|t| t.resolution_vec2().y / t.resolution_vec2().x.max(1.0))
            })
            .filter(|a| *a > 0.01)
            .unwrap_or(1.414);

        // 鼠标拖动默认不会滚屏（DragScroll::OnTouch），所以拖拽换页序不会和滚屏抢
        let mut want_thumb: Option<usize> = None;
        egui::ScrollArea::vertical()
            .id_salt("thumbs")
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    for page in 0..count {
                        let aspect = self
                            .page_aspect
                            .get(page)
                            .copied()
                            .flatten()
                            .unwrap_or(fallback_aspect);
                        let w = ui.available_width().min(200.0);
                        let h = w * aspect;

                        let resp = match textures.get(&page) {
                            Some(tex) => {
                                let size = tex.resolution_vec2();
                                let h = w * (size.y / size.x.max(1.0));
                                let resp = ui
                                    .add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(egui::vec2(w, h))
                                            .sense(egui::Sense::click_and_drag()),
                                    )
                                    .on_hover_text(format!("第 {} 页（拖动可调整页序）", page + 1));
                                resp
                            }
                            None => {
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(w, h),
                                    egui::Sense::click_and_drag(),
                                );
                                // 真的滚到可见了才去生成（一页 = 一次整页渲染）
                                if ui.is_rect_visible(rect) {
                                    want_thumb = Some(page);
                                }
                                let painter = ui.painter();
                                let visuals = ui.visuals();
                                painter.rect_filled(rect, 3.0, visuals.faint_bg_color);
                                painter.rect_stroke(
                                    rect,
                                    3.0,
                                    egui::Stroke::new(
                                        1.0,
                                        visuals.weak_text_color().gamma_multiply(0.45),
                                    ),
                                    egui::StrokeKind::Inside,
                                );
                                painter.text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    format!("{}", page + 1),
                                    egui::FontId::proportional(15.0),
                                    visuals.weak_text_color(),
                                );
                                resp.on_hover_text(format!(
                                    "第 {} 页（缩略图生成中，拖动可调整页序）",
                                    page + 1
                                ))
                            }
                        };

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

        if let (Some(page), Some(doc)) = (want_thumb, self.doc_ref.clone()) {
            self.request_thumb(page, &doc);
        }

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
    // 队列里存的是「还没做的页」。**绝不能丢弃请求**：一次 begin_thumbs 会把整份
    // 文档的每一页都排进来，丢掉一条就有整页永远没有缩略图（表现为「明明 2 页却只
    // 显示 1 个缩略图」，图纸越大、首页渲染越慢越容易撞上）。
    let mut queue: std::collections::VecDeque<ThumbRequest> = std::collections::VecDeque::new();
    loop {
        let Some(req) = next_request(&rx, &mut queue) else { break };

        // 缩略图是后台活儿：有区域图在等、或者用户刚在缩放/平移，就先让路。
        // （否则一张密集图纸的缩略图要解析整页，能把区域图压住好几秒）
        // 让路期间到达的请求只入队、不丢弃；当前这张做完再按顺序做。
        yield_to_foreground(&rx, &mut queue, || {
            kurisupdf::pdfguard::background_allowed(400)
        });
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

        if std::env::var("KURISU_TIMING").is_ok() {
            eprintln!("TIMING 缩略图 第{}页", req.page + 1);
        }
        let _ = tx.send(ThumbResult {
            page: req.page,
            image: color,
        });
    }
}

/// 取下一个要做的请求：队列里有就直接给，没有才阻塞等通道。
fn next_request<T>(rx: &mpsc::Receiver<T>, queue: &mut std::collections::VecDeque<T>) -> Option<T> {
    loop {
        if let Some(req) = queue.pop_front() {
            return Some(req);
        }
        // 阻塞之前先把已经排队的收干（避免把一条刚到的丢掉）
        drain_queue(rx, queue);
        if queue.is_empty() {
            match rx.recv() {
                Ok(req) => queue.push_back(req),
                Err(_) => return None,
            }
        }
    }
}

/// 把通道里此刻能拿到的请求全部搬进队列（一条都不丢）。
fn drain_queue<T>(rx: &mpsc::Receiver<T>, queue: &mut std::collections::VecDeque<T>) {
    while let Ok(req) = rx.try_recv() {
        queue.push_back(req);
    }
}

/// 让路：`allowed()` 为假期间小睡，**只把新请求入队、绝不丢弃**。
///
/// 老实现在这里用 `try_recv().is_ok()` 把排到队的一条请求吃掉了 ——
/// 一次 `begin_thumbs` 会把整份文档每页各排一条，于是被吃掉的那页
/// 永远不会有缩略图（用户看到的「明明 2 页却只有 1 个缩略图」）。
fn yield_to_foreground<T>(
    rx: &mpsc::Receiver<T>,
    queue: &mut std::collections::VecDeque<T>,
    allowed: impl Fn() -> bool,
) {
    while !allowed() {
        std::thread::sleep(std::time::Duration::from_millis(25));
        drain_queue(rx, queue);
    }
}

/// 采样每页的高宽比（h/w），给还没出图的页占位用。
///
/// 只读页面尺寸，不做光栅化；拿不到锁（渲染线程正在忙）就整份留空，
/// 由 `show_thumbnails` 用已知纹张或默认比例兑付——绝不阻塞 UI 线程。
fn sample_page_aspects(doc: &PdfDocument<'static>, count: usize) -> Option<Vec<Option<f32>>> {
    let mut out = vec![None; count];
    let _guard = kurisupdf::pdfguard::try_lock()?;
    // 图纸集的页尺寸几乎一致，采前 24 页足够，避免把 500 页文档全扫一遍
    for (i, slot) in out.iter_mut().enumerate().take(24) {
        if let Ok(page) = doc.pages().get(i as i32) {
            let (w, h) = (page.width().value, page.height().value);
            if w > 1.0 && h > 1.0 {
                *slot = Some(h / w);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// 让路期间到达的请求必须全部保留。
    ///
    /// 回归用例：老实现用 `try_recv().is_ok()` "看看有没有新请求"，
    /// 拿到的那一条就被吃掉了 —— 一次 begin_thumbs 把每页各排一条，
    /// 于是被吃掉的那页永远没有缩略图（表现为「2 页的文档只显示 1 个缩略图」）。
    #[test]
    fn yielding_never_drops_queued_requests() {
        let (tx, rx) = mpsc::channel::<usize>();
        let mut queue: VecDeque<usize> = VecDeque::new();

        // 第一页已经在手上（正在做），其余 3 页在通道里排队
        let ticks = std::cell::Cell::new(0);
        yield_to_foreground(&rx, &mut queue, || {
            ticks.set(ticks.get() + 1);
            if ticks.get() == 1 {
                // 让路的第一轮：3 条请求同时到达
                tx.send(1).unwrap();
                tx.send(2).unwrap();
                tx.send(3).unwrap();
            }
            // 让路 3 轮后放行
            ticks.get() >= 3
        });

        let kept: Vec<usize> = queue.iter().copied().collect();
        assert_eq!(kept, vec![1, 2, 3], "让路期间排队的请求一条都不能丢");
    }

    /// 队列非空时不该阻塞等通道（否则插入的请求会被卡住）。
    #[test]
    fn next_request_prefers_the_queue() {
        let (_tx, rx) = mpsc::channel::<usize>();
        let mut queue: VecDeque<usize> = VecDeque::from(vec![7, 8]);
        assert_eq!(next_request(&rx, &mut queue), Some(7));
        assert_eq!(next_request(&rx, &mut queue), Some(8));
        assert!(queue.is_empty());
    }

    /// 通道关闭且队列空了 → 线程该退出，而不是死等。
    #[test]
    fn next_request_ends_when_the_channel_closes() {
        let (tx, rx) = mpsc::channel::<usize>();
        drop(tx);
        let mut queue: VecDeque<usize> = VecDeque::new();
        assert_eq!(next_request(&rx, &mut queue), None);
    }
}
