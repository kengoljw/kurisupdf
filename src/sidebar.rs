//! 侧边栏：缩略图 + 书签大纲。

use eframe::egui;
use pdfium_render::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

struct ThumbRequest {
    page: usize,
    max_size: i32,
    doc: Arc<PdfDocument<'static>>,
    /// 文档代号：换文档（页面增删/重新加载）后旧请求和旧结果一律作废。
    gen: usize,
}

struct ThumbResult {
    page: usize,
    image: egui::ColorImage,
    gen: usize,
}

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
    /// 当前文档页数：缩略图列表按它铺，不等渲染结果，否则失败/未渲染页会消失、页码错位。
    page_count: usize,
    /// 每页的高宽比（h/w），给还没出图的页占位用。拿不到锁就留 None
    page_aspect: Vec<Option<f32>>,
    /// 页面尺寸还没采到（打开文档时渲染线程正握着锁，只能等它松手，见 tick）
    aspect_pending: bool,
    /// 书签还没解析（PDFium 忙时推迟，见 pdfguard）
    bookmarks_dirty: bool,
    doc_ref: Option<Arc<PdfDocument<'static>>>,
    /// 缩略图多选（PPT 式）：Ctrl 点选、Shift 连选；与当前查看页独立。
    selected_pages: std::collections::BTreeSet<usize>,
    select_anchor: Option<usize>,
    /// 正在拖动的页（按下拖动那一刻的多选快照，按旧页号升序）。
    drag_pages: Vec<usize>,
    /// 拖曳排序请求：(新的页序 old_page 列表, 让视图停留的旧页号)。
    pending_reorder: Option<(Vec<usize>, usize)>,
    /// 多选删除请求。
    pending_delete: Option<Vec<usize>>,
    /// 缩略图在途时持续请求重绘（收到结果才上传纹理），超时后放弃以免失败页永久空转。
    thumb_poll_until: Option<std::time::Instant>,
    thumb_requested: std::collections::HashSet<usize>,
    /// 主线程正在整页渲染的页号：缩略图直接由整页图缩出来，别再排一次 PDFium 渲染（密集图纸很慢）。
    pending_pages: std::collections::HashSet<usize>,
    gray: bool,
    /// 当前文档代号；与缩略图线程共享，用于丢弃旧文档的在途请求/结果。
    doc_version: Arc<AtomicUsize>,
    doc_gen: usize,
    /// 页面编辑后下一次 set_document 要复用的旧缩略图映射：新页号 -> 旧页号。
    /// None 表示整份新文档，缩略图全部重来；Some 里没映射的页（新页/被旋转页）才重新生成。
    pending_reuse_map: Option<Vec<Option<usize>>>,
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
        let doc_version = Arc::new(AtomicUsize::new(0));

        let worker_version = doc_version.clone();
        let handle = thread::Builder::new()
            .name("thumb-gen".into())
            .spawn(move || thumb_loop(req_rx, result_tx, worker_version))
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
            selected_pages: std::collections::BTreeSet::new(),
            select_anchor: None,
            drag_pages: Vec::new(),
            pending_reorder: None,
            pending_delete: None,
            thumb_poll_until: None,
            thumb_requested: std::collections::HashSet::new(),
            pending_pages: std::collections::HashSet::new(),
            doc_version,
            doc_gen: 0,
            pending_reuse_map: None,
        }
    }

    pub fn set_pending_pages(&mut self, pages: impl IntoIterator<Item = usize>) {
        self.pending_pages.clear();
        self.pending_pages.extend(pages);
    }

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

    /// 页面编辑（插入/删除/重排/旋转）后，告诉下一次 set_document 哪些旧缩略图可以直接复用。
    pub fn set_reuse_map_for_next_document(&mut self, map: Option<Vec<Option<usize>>>) {
        self.pending_reuse_map = map;
    }

    /// page_count 由调用方持 PDFium 锁时读好传入，避免无锁调用 PDFium 或被渲染线程卡住。
    pub fn set_document(
        &mut self,
        doc: &Arc<PdfDocument<'static>>,
        page_count: usize,
        _ctx: &egui::Context,
    ) {
        self.selected_pages.clear();
        self.select_anchor = None;
        self.drag_pages.clear();
        self.pending_reorder = None;
        self.pending_delete = None;
        self.doc_gen = self.doc_version.fetch_add(1, Ordering::SeqCst) + 1;
        self.thumb_poll_until = None;
        let reuse = self.pending_reuse_map.take();
        let old_tex = std::mem::take(&mut self.thumb_textures);
        let old_aspect = std::mem::take(&mut self.page_aspect);
        self.thumb_requested.clear();
        if let Some(map) = reuse {
            // 页面编辑只重载视图：没改动的页纹理直接搬到新页号，不重新渲染；
            // 新插入/被旋转的页（映射为 None）才走正常按需生成。
            self.thumb_textures = remap_thumb_textures(&old_tex, &map);
            for &p in self.thumb_textures.keys() {
                self.thumb_requested.insert(p);
            }
            self.page_aspect = vec![None; page_count];
            for (new_page, old_page) in map.iter().enumerate().take(page_count) {
                if let Some(old_page) = old_page {
                    if let Some(Some(aspect)) = old_aspect.get(*old_page) {
                        self.page_aspect[new_page] = Some(*aspect);
                    }
                }
            }
        } else {
            self.thumb_textures.clear();
            self.page_aspect = vec![None; page_count];
        }
        self.bookmarks.clear();
        self.bookmarks_dirty = true;
        self.doc_ref = Some(doc.clone());
        self.page_count = page_count;
        // 页面尺寸/书签晚点再采：此刻渲染线程已经在画首页、锁肯定不在我们手上（见 tick）
        self.aspect_pending = true;
        // 缩略图先攒着：等首页画出来再开始，不然会和首页渲染抢 PDFium（首屏会明显变慢）
        self.pending_doc = Some(doc.clone());
    }

    pub fn tick(&mut self) {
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

    pub fn needs_work(&self) -> bool {
        self.aspect_pending || self.bookmarks_dirty
    }

    pub fn begin_thumbs(&mut self) {
        // 排障开关：KURISU_NO_THUMBS=1 时不生成缩略图（怀疑并发时用）
        if std::env::var("KURISU_NO_THUMBS").is_ok() {
            self.pending_doc = None;
            return;
        }
        let Some(doc) = self.pending_doc.take() else {
            return;
        };
        // 只先排前几页（一张缩略图=一次整页渲染并抢 PDFium 锁，50页会占十几秒）；其余滚到可见时再排。
        let n = if kurisupdf::mem::slow_machine() { 1 } else { 3 };
        for page in 0..self.page_count.min(n) {
            self.request_thumb(page, &doc);
        }
    }

    fn request_thumb(&mut self, page: usize, doc: &Arc<PdfDocument<'static>>) {
        // 这一页主线程正在整页渲染：等它的图出来直接缩，别再抢 PDFium
        if self.pending_pages.contains(&page) {
            return;
        }
        if !self.thumb_requested.insert(page) {
            return;
        }
        if let Some(tx) = &self.req_tx {
            if tx
                .send(ThumbRequest {
                    page,
                    max_size: 160,
                    doc: doc.clone(),
                    gen: self.doc_gen,
                })
                .is_ok()
            {
                self.thumb_poll_until =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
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

            if let Some(child) = bm.first_child() {
                self.collect_siblings(Some(child), level + 1, items);
            }

            current = bm.next_sibling();
        }
    }

    pub fn collect_thumbs(&mut self, ctx: &egui::Context) {
        let mut latest: std::collections::HashMap<usize, egui::ColorImage> = std::collections::HashMap::new();
        while let Ok(result) = self.result_rx.try_recv() {
            if result.gen != self.doc_gen {
                continue;
            }
            latest.insert(result.page, result.image);
        }
        for (page, color) in latest {
            let tex = ctx.load_texture(
                format!("thumb-{}-{}", self.doc_gen, page),
                color,
                egui::TextureOptions::LINEAR,
            );
            self.thumb_textures.insert(page, tex);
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
        // 列表按页数铺，不按已生成纹张铺：否则未渲染/失败页消失、页码错位（改页序会改错页）。
        let count = self.page_count;
        if count == 0 {
            ui.weak("（无可显示的页面）");
            return None;
        }
        self.selected_pages.retain(|&p| p < count);
        if let Some(a) = self.select_anchor {
            if a >= count {
                self.select_anchor = None;
            }
        }

        let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
        let released = ui.ctx().input(|i| i.pointer.any_released());
        let count = self.page_count;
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
                                let resp = ui.add(
                                    egui::Image::new(tex)
                                        .fit_to_exact_size(egui::vec2(w, h))
                                        .sense(egui::Sense::click_and_drag()),
                                );
                                let resp = kurisupdf::icons::on_hover_text_lazy(resp, || {
                                    format!(
                                        "第 {} 页（点击查看，Ctrl/Shift 多选，拖动可调整页序）",
                                        page + 1
                                    )
                                });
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
                                let resp = kurisupdf::icons::on_hover_text_lazy(resp, || {
                                    format!(
                                        "第 {} 页（缩略图生成中，点击查看，Ctrl/Shift 多选，拖动可调整页序）",
                                        page + 1
                                    )
                                });
                                resp
                            }
                        };
                        let rect = resp.rect;

                        // 单击 / Ctrl 点 / Shift 连选（PPT 式多选）
                        let mods = ui.input(|i| i.modifiers);
                        let toggle = mods.command || mods.ctrl;
                        if resp.clicked() {
                            if apply_thumb_click(
                                &mut self.selected_pages,
                                &mut self.select_anchor,
                                page,
                                toggle,
                                mods.shift,
                            ) {
                                selected = Some(page);
                            }
                        }
                        // 右键：未选中的缩略图先单选它，再弹出删除菜单
                        if resp.secondary_clicked() {
                            if !self.selected_pages.contains(&page) {
                                self.selected_pages.clear();
                                self.selected_pages.insert(page);
                                self.select_anchor = Some(page);
                            } else if self.select_anchor.is_none() {
                                self.select_anchor = Some(page);
                            }
                        }

                        // 开始拖动：拖的是当前多选集合；若按在未选中页上则只拖这一页
                        if resp.drag_started() {
                            if !self.selected_pages.contains(&page) {
                                self.selected_pages.clear();
                                self.selected_pages.insert(page);
                                self.select_anchor = Some(page);
                            }
                            if self.select_anchor.is_none() {
                                self.select_anchor = Some(page);
                            }
                            self.drag_pages = self.selected_pages.iter().copied().collect();
                        }

                        if self.selected_pages.contains(&page) {
                            ui.painter().rect_stroke(
                                rect,
                                2.0,
                                egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
                                egui::StrokeKind::Inside,
                            );
                        }

                        // 右键菜单：删除此页 / 删除所选多页
                        let targets: Vec<usize> = if self.selected_pages.contains(&page) {
                            self.selected_pages.iter().copied().collect()
                        } else {
                            vec![page]
                        };
                        let delete_label = if targets.len() > 1 {
                            format!("删除所选 {} 页", targets.len())
                        } else {
                            format!("删除第 {} 页", page + 1)
                        };
                        let mut menu_delete = false;
                        let _ = resp.context_menu(|ui| {
                            if ui.button(&delete_label).clicked() {
                                menu_delete = true;
                                ui.close();
                            }
                        });
                        if menu_delete {
                            self.pending_delete = Some(targets);
                        }

                        rects.push((page, rect));
                        ui.add_space(4.0);
                    }

                    // 拖曳时画插入线：指示松手后会插到哪两页之间
                    if !self.drag_pages.is_empty() {
                        if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                            if !rects.is_empty() {
                                let slot = drop_slot_at(&rects, pos.y);
                                let order = reorder_with_slot(count, &self.drag_pages, slot);
                                let noop = order.iter().enumerate().all(|(i, &p)| i == p);
                                if !noop {
                                    let y = if slot == 0 {
                                        rects[0].1.top() - 2.0
                                    } else if slot >= rects.len() {
                                        rects[rects.len() - 1].1.bottom() + 2.0
                                    } else {
                                        rects[slot].1.top() - 2.0
                                    };
                                    ui.painter().hline(
                                        rects[0].1.x_range(),
                                        y,
                                        egui::Stroke::new(3.0, ui.visuals().selection.bg_fill),
                                    );
                                }
                            }
                        }
                    }
                });
            });

        if let (Some(page), Some(doc)) = (want_thumb, self.doc_ref.clone()) {
            self.request_thumb(page, &doc);
        }

        if !self.drag_pages.is_empty() {
            if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if released {
                    let slot = drop_slot_at(&rects, pos.y);
                    let order = reorder_with_slot(self.page_count, &self.drag_pages, slot);
                    let changed = order.iter().enumerate().any(|(i, &p)| i != p);
                    if changed {
                        let focus_old = self.drag_pages[0];
                        let focus_new = order
                            .iter()
                            .position(|&p| p == focus_old)
                            .unwrap_or(0);
                        self.pending_reorder = Some((order, focus_new));
                    }
                }
            }
            if released {
                self.drag_pages.clear();
            }
        }

        // 缩略图线程在后台渲，完成后结果放在通道里；UI 空闲时不会自动出帧去收，
        // 这里在还有在途缩略图时定时催一帧，否则新页的缩略图会一直停在页号占位。
        let pending_thumb = self
            .thumb_requested
            .iter()
            .any(|p| !self.thumb_textures.contains_key(p));
        if pending_thumb
            && self
                .thumb_poll_until
                .map(|t| std::time::Instant::now() < t)
                .unwrap_or(false)
        {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(120));
        }

        selected
    }

    pub fn selected_pages(&self) -> Vec<usize> {
        self.selected_pages.iter().copied().collect()
    }

    pub fn has_selection(&self) -> bool {
        !self.selected_pages.is_empty()
    }

    pub fn clear_selection(&mut self) {
        self.selected_pages.clear();
        self.select_anchor = None;
        self.drag_pages.clear();
    }

    pub fn take_pending_reorder(&mut self) -> Option<(Vec<usize>, usize)> {
        self.pending_reorder.take()
    }

    pub fn take_pending_delete(&mut self) -> Option<Vec<usize>> {
        self.pending_delete.take()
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

                    let label = ui.selectable_label(false, &title);
                    let label = kurisupdf::icons::on_hover_text_lazy(label, || {
                        format!("第 {} 页", page + 1)
                    });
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

/// 页面编辑后的缩略图复用映射：新页号 -> 旧页号（None 表示该页需要重新生成）。
pub(crate) fn reuse_map_for_change(old_count: usize, change: &crate::PageChange) -> Vec<Option<usize>> {
    use crate::PageChange;
    match change {
        PageChange::None => (0..old_count).map(Some).collect(),
        PageChange::Rotate { page } => (0..old_count)
            .map(|p| if p == *page { None } else { Some(p) })
            .collect(),
        PageChange::Insert { at, n } => {
            let at = (*at).min(old_count);
            let n = *n;
            (0..old_count + n)
                .map(|p| {
                    if p < at {
                        Some(p)
                    } else if p < at + n {
                        None
                    } else {
                        Some(p - n)
                    }
                })
                .collect()
        }
        PageChange::Delete { at } => (0..old_count.saturating_sub(1))
            .map(|p| Some(if p < *at { p } else { p + 1 }))
            .collect(),
        PageChange::DeleteMany { pages } => {
            let set: std::collections::HashSet<usize> = pages.iter().copied().collect();
            (0..old_count)
                .filter(|p| !set.contains(p))
                .map(Some)
                .collect()
        }
        PageChange::Move { from, to } => {
            let mut order: Vec<usize> = (0..old_count).collect();
            if *from < old_count && *to < old_count {
                let moved = order.remove(*from);
                order.insert(*to, moved);
            }
            order.into_iter().map(Some).collect()
        }
        PageChange::Reorder { new_order } => new_order
            .iter()
            .map(|&p| if p < old_count { Some(p) } else { None })
            .collect(),
    }
}

/// 按 old->new 页号映射搬移已有缩略图；映射缺失或旧页不存在的页留空，交给按需生成。
fn remap_thumb_textures(
    old: &std::collections::HashMap<usize, egui::TextureHandle>,
    map: &[Option<usize>],
) -> std::collections::HashMap<usize, egui::TextureHandle> {
    let mut out = std::collections::HashMap::new();
    for (new_page, old_page) in map.iter().enumerate() {
        if let Some(old_page) = old_page {
            if let Some(tex) = old.get(old_page) {
                out.insert(new_page, tex.clone());
            }
        }
    }
    out
}

/// 缩略图单击/多选规则（PPT 式）：普通点击单选并跳页；Ctrl 切换选中；Shift 连选范围。
/// 返回 true 表示应跳到这一页查看。
fn apply_thumb_click(
    selected: &mut std::collections::BTreeSet<usize>,
    anchor: &mut Option<usize>,
    page: usize,
    toggle: bool,
    shift: bool,
) -> bool {
    if shift {
        let a = anchor.unwrap_or(page);
        if !toggle {
            selected.clear();
        }
        let (lo, hi) = if a <= page { (a, page) } else { (page, a) };
        for p in lo..=hi {
            selected.insert(p);
        }
        if anchor.is_none() {
            *anchor = Some(page);
        }
        true
    } else if toggle {
        let removed = selected.remove(&page);
        if !removed {
            selected.insert(page);
        }
        *anchor = Some(page);
        !removed
    } else {
        selected.clear();
        selected.insert(page);
        *anchor = Some(page);
        true
    }
}

/// 指针在 y 处对应“插到第几页之前”；返回 0..=rects.len()（len 表示插到最后）。
fn drop_slot_at(rects: &[(usize, egui::Rect)], y: f32) -> usize {
    for (idx, (_, rect)) in rects.iter().enumerate() {
        if y < rect.center().y {
            return idx;
        }
    }
    rects.len()
}

/// 计算多选拖曳后的新页序：把 `selected`（旧页号，按升序形成一个连续块）插到原始 `slot` 位置。
fn reorder_with_slot(count: usize, selected: &[usize], slot: usize) -> Vec<usize> {
    let mut picked: Vec<usize> = selected
        .iter()
        .copied()
        .filter(|&p| p < count)
        .collect();
    picked.sort_unstable();
    picked.dedup();
    let set: std::collections::HashSet<usize> = picked.iter().copied().collect();
    let remaining: Vec<usize> = (0..count).filter(|p| !set.contains(p)).collect();
    let removed_before = picked.iter().filter(|&&p| p < slot).count();
    let insert_at = slot.saturating_sub(removed_before).min(remaining.len());
    let mut out = Vec::with_capacity(count);
    out.extend_from_slice(&remaining[..insert_at]);
    out.extend_from_slice(&picked);
    out.extend_from_slice(&remaining[insert_at..]);
    out
}

fn thumb_loop(
    rx: mpsc::Receiver<ThumbRequest>,
    tx: mpsc::Sender<ThumbResult>,
    current_gen: Arc<AtomicUsize>,
) {
    // 队列里是还没做的页，绝不能丢弃请求：一次 begin_thumbs 排整份文档，丢一条就有整页永远没缩略图。
    let mut queue: std::collections::VecDeque<ThumbRequest> = std::collections::VecDeque::new();
    loop {
        let Some(req) = next_request(&rx, &mut queue) else { break };
        // 旧文档的排队任务直接跳过，别占着 PDFium 锁拖慢新文档
        if req.gen != current_gen.load(Ordering::SeqCst) {
            continue;
        }

        // 缩略图是后台活儿：有区域图等待或用户刚缩放/平移时先让路；让路期间请求只入队、不丢弃。
        yield_to_foreground(&rx, &mut queue, || {
            kurisupdf::pdfguard::background_allowed(400)
        });
        // PDFium 非线程安全，所有调用都必须经过全局锁。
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
            gen: req.gen,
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

fn drain_queue<T>(rx: &mpsc::Receiver<T>, queue: &mut std::collections::VecDeque<T>) {
    while let Ok(req) = rx.try_recv() {
        queue.push_back(req);
    }
}

/// 让路：allowed() 为假期间小睡，只把新请求入队、绝不丢弃。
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

/// 采样每页高宽比 h/w 给占位用；只读尺寸不栅格化，拿不到锁就留空，绝不阻塞 UI。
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

    /// 让路期间到达的请求必须全部保留（try_recv 不能吃掉已入队请求）。
    #[test]
    fn yielding_never_drops_queued_requests() {
        let (tx, rx) = mpsc::channel::<usize>();
        let mut queue: VecDeque<usize> = VecDeque::new();

        let ticks = std::cell::Cell::new(0);
        yield_to_foreground(&rx, &mut queue, || {
            ticks.set(ticks.get() + 1);
            if ticks.get() == 1 {
                tx.send(1).unwrap();
                tx.send(2).unwrap();
                tx.send(3).unwrap();
            }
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

    /// 换文档后旧文档迟到的缩略图结果必须丢弃，不能顶到新文档的页号上。
    #[test]
    fn stale_thumb_results_are_discarded_after_doc_change() {
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel::<ThumbResult>();
        let mut sb = Sidebar::new();
        sb.result_rx = rx;
        sb.doc_gen = 2;
        let img = egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]);
        tx.send(ThumbResult { page: 1, image: img.clone(), gen: 1 }).unwrap();
        tx.send(ThumbResult { page: 0, image: img.clone(), gen: 2 }).unwrap();
        sb.collect_thumbs(&ctx);
        assert!(!sb.thumb_textures.contains_key(&1), "旧文档的缩略图不能留在新文档里");
        assert!(sb.thumb_textures.contains_key(&0), "当前文档的结果应正常收下");
    }

    /// 通道关闭且队列空了 → 线程该退出，而不是死等。
    #[test]
    fn next_request_ends_when_the_channel_closes() {
        let (tx, rx) = mpsc::channel::<usize>();
        drop(tx);
        let mut queue: VecDeque<usize> = VecDeque::new();
        assert_eq!(next_request(&rx, &mut queue), None);
    }

    /// 多选拖曳：一次移动多页，且落点按原列表的插入槽换算正确。
    #[test]
    fn reorder_with_slot_moves_multiple_pages() {
        // 选 1、2 两页，拖到最后一页之后（slot=4）
        assert_eq!(reorder_with_slot(4, &[1, 2], 4), vec![0, 3, 1, 2]);
        // 选 1、2 拖到最前（slot=0）
        assert_eq!(reorder_with_slot(4, &[1, 2], 0), vec![1, 2, 0, 3]);
        // 拖到自身块内 = 顺序不变
        assert_eq!(reorder_with_slot(4, &[1, 2], 2), vec![0, 1, 2, 3]);
        // 非连续多选（1、3）保持原相对顺序插到页 2 前（slot=2）
        assert_eq!(reorder_with_slot(5, &[1, 3], 2), vec![0, 1, 3, 2, 4]);
        // 单选下移一位：拖到页 2 之后（slot=3）
        assert_eq!(reorder_with_slot(4, &[1], 3), vec![0, 2, 1, 3]);
        // 空选择/非法页号不炸
        assert_eq!(reorder_with_slot(3, &[], 1), vec![0, 1, 2]);
        assert_eq!(reorder_with_slot(3, &[9], 1), vec![0, 1, 2]);
    }

    #[test]
    fn drop_slot_uses_thumbnail_centers() {
        let rects = vec![
            (0usize, egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0))),
            (1usize, egui::Rect::from_min_size(egui::pos2(0.0, 104.0), egui::vec2(100.0, 100.0))),
            (2usize, egui::Rect::from_min_size(egui::pos2(0.0, 208.0), egui::vec2(100.0, 100.0))),
        ];
        assert_eq!(drop_slot_at(&rects, 10.0), 0);
        assert_eq!(drop_slot_at(&rects, 60.0), 1, "过第一张中线后插到第 2 页前");
        assert_eq!(drop_slot_at(&rects, 160.0), 2);
        assert_eq!(drop_slot_at(&rects, 400.0), 3, "最后一张之后追加");
    }

    #[test]
    fn thumbnail_click_selection_supports_ctrl_and_shift_like_ppt() {
        use std::collections::BTreeSet;
        let mut sel = BTreeSet::new();
        let mut anchor = None;

        // 普通点击：单选并跳页
        assert!(apply_thumb_click(&mut sel, &mut anchor, 2, false, false));
        assert_eq!(sel.iter().copied().collect::<Vec<_>>(), vec![2]);
        assert_eq!(anchor, Some(2));

        // Ctrl 加选：追加且跳页
        assert!(apply_thumb_click(&mut sel, &mut anchor, 0, true, false));
        assert_eq!(sel.iter().copied().collect::<Vec<_>>(), vec![0, 2]);
        // Ctrl 再点取消：从集合移除且不跳页
        assert!(!apply_thumb_click(&mut sel, &mut anchor, 0, true, false));
        assert_eq!(sel.iter().copied().collect::<Vec<_>>(), vec![2]);

        // Shift 连选：以锚点（2）到 4 的范围替换选择
        let mut sel = BTreeSet::new();
        let mut anchor = None;
        apply_thumb_click(&mut sel, &mut anchor, 2, false, false);
        assert!(apply_thumb_click(&mut sel, &mut anchor, 4, false, true));
        assert_eq!(sel.iter().copied().collect::<Vec<_>>(), vec![2, 3, 4]);
        // 反向 Shift 连选同样覆盖范围
        assert!(apply_thumb_click(&mut sel, &mut anchor, 0, false, true));
        assert_eq!(sel.iter().copied().collect::<Vec<_>>(), vec![0, 1, 2]);
    }

    #[test]
    fn page_edit_reuses_unchanged_thumbnails_only() {
        use crate::PageChange;
        // 插入空白页：旧页全部保留并平移，只有新空白页需要生成
        let m = reuse_map_for_change(3, &PageChange::Insert { at: 1, n: 1 });
        assert_eq!(m, vec![Some(0), None, Some(1), Some(2)]);
        // 删除多页：剩余页按原顺序搬过去，没有需要重新生成的
        let m = reuse_map_for_change(4, &PageChange::DeleteMany { pages: vec![1, 3] });
        assert_eq!(m, vec![Some(0), Some(2)]);
        // 重排：按新顺序复用
        let m = reuse_map_for_change(3, &PageChange::Reorder { new_order: vec![2, 0, 1] });
        assert_eq!(m, vec![Some(2), Some(0), Some(1)]);
        // 旋转：只有被旋转的页失效，其余页复用
        let m = reuse_map_for_change(3, &PageChange::Rotate { page: 1 });
        assert_eq!(m, vec![Some(0), None, Some(2)]);
    }

    #[test]
    fn remap_thumb_textures_follows_page_mapping() {
        use crate::PageChange;
        let ctx = egui::Context::default();
        let make = |name: &str| {
            ctx.load_texture(
                name,
                egui::ColorImage::new([2, 2], vec![egui::Color32::WHITE; 4]),
                egui::TextureOptions::LINEAR,
            )
        };
        let mut old = std::collections::HashMap::new();
        old.insert(0, make("old-0"));
        old.insert(1, make("old-1"));
        old.insert(2, make("old-2"));
        let map = reuse_map_for_change(3, &PageChange::Insert { at: 1, n: 1 });
        let out = remap_thumb_textures(&old, &map);
        assert!(out.contains_key(&0));
        assert!(!out.contains_key(&1), "新插入页不能拿旧页的缩略图充数");
        assert!(out.contains_key(&2));
        assert!(out.contains_key(&3));
        assert_eq!(out.len(), 3);
    }
}
