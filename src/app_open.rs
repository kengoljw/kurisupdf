//! 标签页与打开/换底图/页面尺寸与自带标注懒加载（11.7 第九批搬出）。

use crate::{
    annotations, diag, pdfguard, scale_mode_from_desc, search, sidebar, textsel, DocState, PwdDialog,
    PwdMode, Tab, WorkingDoc, PdfApp,
};
use eframe::egui;
use kurisupdf::annotations::AnnotStore;
use kurisupdf::mem;
use std::collections::HashMap;
use std::sync::Arc;

impl PdfApp {
    /// 标签页标题：优先文件名，没名字就用「新标签」。
    pub(crate) fn tab_title(path: &std::path::Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名".to_string())
    }

    /// 把当前活动的文档状态收进标签里（若它正"活着"）。
    pub(crate) fn park_active_tab(&mut self) {
        if self.tabs.is_empty() || self.active_tab >= self.tabs.len() {
            return;
        }
        if self.tabs[self.active_tab].state.is_some() {
            return;
        }
        let s = self.take_doc_state();
        self.tabs[self.active_tab].state = Some(s);
    }

    /// 把 `self` 里的文档字段整体取出。
    pub(crate) fn take_doc_state(&mut self) -> DocState {
        DocState {
            doc: self.doc.take(),
            doc_path: self.doc_path.take(),
            page_index: self.page_index,
            page_count: self.page_count,
            page_dims: std::mem::take(&mut self.page_dims),
            dims_known: std::mem::take(&mut self.dims_known),
            pdf_annots_scanned: std::mem::take(&mut self.pdf_annots_scanned),
            scale: self.scale,
            offset: self.offset,
            scroll_y: self.scroll_y,
            page_textures: std::mem::take(&mut self.page_textures),
            streaming_page: std::mem::take(&mut self.streaming_page),
            requested: std::mem::take(&mut self.requested),
            sidebar: std::mem::replace(&mut self.sidebar, sidebar::Sidebar::new()),
            continuous_mode: self.continuous_mode,
            search: std::mem::replace(&mut self.search, search::SearchState::new()),
            annot: std::mem::replace(&mut self.annot, AnnotStore::new()),
            text_editor: self.text_editor.take(),
            calib_first: self.calib_first.take(),
            scale_ref: self.scale_ref.take(),
            calib_dialog: self.calib_dialog.take(),
            save_path: self.save_path.take(),
            save_dirty: self.save_dirty.take(),
            saved_hash: self.saved_hash,
            dim_first: self.dim_first.take(),
            pending_pick: self.pending_pick.take(),
            snap_hint: self.snap_hint.take(),
            rotation: self.rotation,
            textsel: std::mem::take(&mut self.textsel),
            chars_cache: std::mem::take(&mut self.chars_cache),
            drag: self.drag.take(),
            password: self.password.take(),
            working: self.working.take(),
            forms: std::mem::take(&mut self.forms),
            forms_loaded: self.forms_loaded,
            forms_dirty: self.forms_dirty,
            form_selected: self.form_selected.take(),
        }
    }

    /// 把一份文档状态装回 `self`。
    pub(crate) fn put_doc_state(&mut self, d: DocState) {
        self.doc = d.doc;
        self.doc_path = d.doc_path;
        self.page_index = d.page_index;
        self.page_count = d.page_count;
        self.page_dims = d.page_dims;
        self.dims_known = d.dims_known;
        self.pdf_annots_scanned = d.pdf_annots_scanned;
        self.scale = d.scale;
        self.offset = d.offset;
        self.scroll_y = d.scroll_y;
        self.page_textures = d.page_textures;
        self.streaming_page = d.streaming_page;
        self.requested = d.requested;
        self.sidebar = d.sidebar;
        self.continuous_mode = d.continuous_mode;
        self.search = d.search;
        self.annot = d.annot;
        self.text_editor = d.text_editor;
        self.calib_first = d.calib_first;
        self.scale_ref = d.scale_ref;
        self.calib_dialog = d.calib_dialog;
        self.save_path = d.save_path;
        self.save_dirty = d.save_dirty;
        self.saved_hash = d.saved_hash;
        self.dim_first = d.dim_first;
        self.pending_pick = d.pending_pick;
        self.snap_hint = d.snap_hint;
        self.rotation = d.rotation;
        self.textsel = d.textsel;
        self.chars_cache = d.chars_cache;
        self.drag = d.drag;
        self.password = d.password;
        self.working = d.working;
        self.forms = d.forms;
        self.forms_loaded = d.forms_loaded;
        self.forms_dirty = d.forms_dirty;
        self.form_selected = d.form_selected;
        // 换了文档：旧的在途请求作废，浮动窗位置也重算
        self.doc_gen = self.doc_gen.wrapping_add(1);
        self.page_tops_cache.borrow_mut().take();
        self.props_rect = None;
        self.editor_rect = None;
        self.menu_rect = None;
        if let Some(doc) = &self.doc {
            self.renderer.set_doc(doc.clone());
        let src = self.region_src();
        self.renderer.set_src(src.clone());
        self.region_renderer.set_src(src.clone());
        self.loupe_renderer.set_src(src);
        }
    }

    /// 清空文档相关的字段（不碰标签列表）。
    pub(crate) fn reset_doc_state(&mut self) {
        let empty = DocState {
            doc: None,
            doc_path: None,
            page_index: 0,
            page_count: 0,
            page_dims: Vec::new(),
            dims_known: Vec::new(),
            pdf_annots_scanned: std::collections::HashSet::new(),
            scale: 1.0,
            offset: egui::Vec2::ZERO,
            scroll_y: 0.0,
            page_textures: HashMap::new(),
            streaming_page: HashMap::new(),
            requested: HashMap::new(),
            sidebar: sidebar::Sidebar::new(),
            continuous_mode: false,
            search: search::SearchState::new(),
            annot: AnnotStore::new(),
            text_editor: None,
            calib_first: None,
            scale_ref: None,
            calib_dialog: None,
            save_path: None,
            save_dirty: None,
            saved_hash: 0,
            dim_first: None,
            pending_pick: None,
            snap_hint: None,
            rotation: 0,
            textsel: textsel::TextSel::default(),
            chars_cache: HashMap::new(),
            drag: None,
            password: None,
            working: None,
            forms: Vec::new(),
            forms_loaded: false,
            forms_dirty: false,
            form_selected: None,
        };
        self.put_doc_state(empty);
    }

    /// 启动时用命令行参数打开（第一个标签页）。
    pub(crate) fn open_initial(&mut self, path: &std::path::Path, ctx: &egui::Context) {
        self.tabs.push(Tab {
            title: Self::tab_title(path),
            path: Some(path.to_path_buf()),
            state: None,
        });
        self.active_tab = self.tabs.len() - 1;
        self.open_pdf(path, ctx);
    }

    /// 在新标签页里打开 PDF（同一个文件已打开则直接切过去）。
    pub(crate) fn open_in_tab(&mut self, path: &std::path::Path, ctx: &egui::Context) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(path))
        {
            self.switch_tab(i);
            return;
        }
        self.park_active_tab();
        self.reset_doc_state();
        self.tabs.push(Tab {
            title: Self::tab_title(path),
            path: Some(path.to_path_buf()),
            state: None,
        });
        self.active_tab = self.tabs.len() - 1;
        self.open_pdf(path, ctx);
    }

    /// 切到第 i 个标签页。
    pub(crate) fn switch_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || i == self.active_tab && self.tabs[i].state.is_none() {
            return;
        }
        self.park_active_tab();
        self.active_tab = i;
        match self.tabs[i].state.take() {
            Some(d) => self.put_doc_state(d),
            None => self.reset_doc_state(),
        }
        self.request_render();
    }

    /// 这个标签有没有未保存的 PDF 改动。
    pub(crate) fn tab_dirty(&self, i: usize) -> bool {
        if i == self.active_tab {
            self.working.as_ref().map(|w| w.dirty).unwrap_or(false) || self.forms_dirty
        } else {
            self.tabs
                .get(i)
                .and_then(|t| t.state.as_ref())
                .map(|s| {
                    s.working.as_ref().map(|w| w.dirty).unwrap_or(false) || s.forms_dirty
                })
                .unwrap_or(false)
        }
    }

    /// 关闭标签：有未保存改动就先问一句。
    pub(crate) fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tab_dirty(i) {
            self.pending_close = Some(i);
            return;
        }
        self.close_tab_now(i);
    }

    /// 真正关掉标签（顺手删掉它的临时镜像）。
    pub(crate) fn close_tab_now(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if i == self.active_tab {
            if let Some(w) = self.working.take() {
                let _ = std::fs::remove_file(&w.temp);
                self.working = Some(WorkingDoc { dirty: false, ..w });
                self.working = None;
            }
        } else if let Some(t) = self.tabs.get_mut(i) {
            if let Some(st) = t.state.as_mut() {
                if let Some(w) = st.working.take() {
                    let _ = std::fs::remove_file(&w.temp);
                }
            }
        }
        let was_active = i == self.active_tab;
        if was_active {
            self.save_project_now();
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.active_tab = 0;
            self.reset_doc_state();
            return;
        }
        if was_active {
            let next = i.min(self.tabs.len() - 1);
            self.active_tab = next;
            match self.tabs[next].state.take() {
                Some(d) => self.put_doc_state(d),
                None => self.reset_doc_state(),
            }
            self.request_render();
        } else if i < self.active_tab {
            self.active_tab -= 1;
        }
    }

    pub(crate) fn open_pdf(&mut self, path: &std::path::Path, ctx: &egui::Context) {
        // 主线程绝不等 PDFium 锁：后台整页渲染/缩略图可能正占着几秒到几十秒。
        // 拿不到锁就记下来，下一帧再试（界面继续刷新，状态栏告诉用户在等）。
        let Some(open_guard) = pdfguard::try_lock() else {
            self.pending_open = Some(path.to_path_buf());
            self.status = "正在打开：等后台渲染让出…".to_owned();
            diag::stage("等待打开：PDFium 被后台任务占用");
            // 让后台缩略图/整页渲染让路，下一帧优先把锁抢回来
            pdfguard::set_urgent(true);
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
            return;
        };
        pdfguard::set_urgent(false);
        self.pending_open = None;
        diag::stage("打开文件");
        // KURISU_TIMING=1 时打印各阶段耗时（排查"打开慢"用）
        let timing = std::env::var("KURISU_TIMING").is_ok();
        let mut mark = std::time::Instant::now();
        let phase = |name: &str, mark: &mut std::time::Instant| {
            if timing {
                eprintln!("TIMING {name}: {}ms", mark.elapsed().as_millis());
                *mark = std::time::Instant::now();
            }
        };
        self.chars_cache.clear();
        self.textsel.clear();
        self.calib_first = None;
        self.pending_pick = None;
        self.calib_dialog = None;
        self.doc_path = Some(path.to_path_buf());
        self.save_path = None;
        self.save_dirty = None;
        // 项目文件（标注 + 比例尺）：与 PDF 同目录的 <同名>.kurisu.json
        // 也认旧的 <同名>.scrib.json，老用户的标注不会丢
        if let Some(dir) = path.parent() {
            if let Some(stem) = path.file_stem() {
                let proj = dir.join(format!("{}.kurisu.json", stem.to_string_lossy()));
                let legacy = dir.join(format!("{}.scrib.json", stem.to_string_lossy()));
                let proj = if proj.exists() {
                    proj
                } else if legacy.exists() {
                    legacy
                } else {
                    proj
                };
                match AnnotStore::load_project(&proj) {
                    Ok(store) => {
                        let n = store.items.len();
                        if n > 0 || store.scale != annotations::ScaleCal::default() {
                            self.annot = store;
                            if n > 0 {
                                self.status = format!("已恢复项目文件：{}（{} 个标注）", path.display(), n);
                            }
                        } else {
                            self.annot.scale = annotations::ScaleCal::default();
                        }
                        self.save_path = Some(proj);
                    }
                    Err(e) => {
                        // 没有项目文件是常态，不必吵
                        if !e.contains("os error 2") && !e.contains("找不到") {
                            eprintln!("加载项目文件失败 {proj:?}: {e}");
                        }
                    }
                }
            }
        }
        phase("侧车+比例尺", &mut mark);
        // 比例尺来源决定设置面板里选中哪一种方式
        self.scale_mode = scale_mode_from_desc(&self.annot.scale.desc);
        // 面板里显示的 1:N 要跟真实比例尺一致（侧车/标定过的文件也要对上）
        self.scale_ratio = (self.annot.scale.mm_per_pt / (25.4 / 72.0)).max(0.01);
        // 刚打开时的标注就是"已保存状态"：已存在的侧车内容 / PDF 自带标注都不该算未保存
        self.saved_hash = self.annot.user_hash();
        self.save_dirty = None;
        let Some(pdfium) = self.pdfium else {
            self.status = "PDFium 未绑定，无法打开文档".to_owned();
            diag::stage("界面主循环");
            return;
        };

        // 加密 PDF 用记着的密码开；没密码就弹输入框。
        // 只扫文件尾部：以前这里是 lopdf 整份解析，A0 图纸要几百毫秒
        let encrypted = kurisupdf::pdfedit::looks_encrypted(path);
        phase("加密检查", &mut mark);
        let pwd = self.password.clone();
        match pdfium.load_pdf_from_file(path, pwd.as_deref()) {
            Ok(doc) => {
                phase("pdfium 打开", &mut mark);
                // 内存工作副本延迟创建：打开时解析整份 PDF 要几百毫秒，
                // 而大多数时候用户只是看，不会改页面
                self.working = None;
                self.forms.clear();
                self.forms_loaded = false;
                self.forms_dirty = false;
                self.form_selected = None;
                self.page_count = doc.pages().len() as usize;

                // 页面尺寸：**只问第一页**，其余先按第一页填。
                // 图纸集几乎所有页同尺寸；真翻过去时再取准确的（ensure_page_dims）。
                // 全量取一遍会让 pdfium 逐页解析内容流，大图纸要好几百毫秒。
                self.page_dims.clear();
                self.dims_rev = self.dims_rev.wrapping_add(1);
                let first = match doc.pages().get(0) {
                    Ok(p) => (p.width().value, p.height().value),
                    Err(_) => (595.0, 842.0),
                };
                self.page_dims.resize(self.page_count, first);
                self.dims_known.clear();
                self.dims_known.resize(self.page_count, false);
                if self.page_count > 0 {
                    self.dims_known[0] = true;
                }
                drop(open_guard);

                phase("页面尺寸", &mut mark);
                self.page_index = 0;
                self.offset = egui::Vec2::ZERO;
                self.scroll_y = 0.0;
                self.page_textures.clear();
                self.streaming_page.clear();
        self.region_tex.clear();
        self.region_requested.clear();
        self.region_cache.clear();
        self.region_cache_hit = None;
        // 换文档：区域渲染的"不可用/超时"状态要重置，重新给一次机会
        self.region_unavailable = false;
        self.render_retry_at.clear();
        self.render_failed.clear();
        self.region_hard_fail = false;
        self.region_stall = 0;
        // 慢机上区域渲染可能要等整页/缩略图让出锁，一开始就把超时放宽
        self.region_wait_s = if mem::slow_machine() { 8.0 } else { 3.0 };
        self.region_sent_at = None;
                self.requested.clear();

                let doc = Arc::new(doc);
                self.renderer.set_doc(doc.clone());
                let src = self.region_src();
                self.renderer.set_src(src.clone());
                self.region_renderer.set_src(src.clone());
                self.loupe_renderer.set_src(src);
                self.sidebar.set_document(&doc, self.page_count, ctx);
                phase("侧栏(书签/缩略图初始化)", &mut mark);
                self.search.reset();
                // PDF 自带的标注**只读当前页**：逐页读会触发 pdfium 解析每页的
                // 内容流，20 页的图纸就是 600ms 起步（大图纸打开慢的主因）。
                // 其余页在真正显示时再补读（见 collect_render）。
                self.annot.items.clear();
                self.pdf_annots_scanned.clear();
                self.scan_page_annots(&doc, 0);
                phase("读 PDF 自带标注(首页)", &mut mark);
                self.annot.selected = None;
                self.annot.draft = None;
                self.drag = None;
                self.doc = Some(doc);
                self.opened_at = Some(std::time::Instant::now());
                self.toast(format!("已打开 {}", path.display()));
                self.request_render();
            }
            Err(e) => {
                if encrypted {
                    self.pwd_dialog = Some(PwdDialog {
                        path: path.to_path_buf(),
                        text: String::new(),
                        mode: PwdMode::Unlock,
                        message: if pwd.is_some() {
                            "密码不对，再试一次".to_string()
                        } else {
                            "这个 PDF 有密码".to_string()
                        },
                        batch: None,
                    });
                    self.status = format!("需要密码：{}", path.display());
                } else {
                    self.status = format!("打开失败: {e}");
                }
            }
        }
        diag::stage("界面主循环");
    }

    /// 替换底图：换一份 PDF 当底图，**标注留在原地**。
    ///
    /// 图纸改版的日常：新版图出来了，自己画的批注、序号、测量不想重画一遍。
    ///
    /// 刻意不做的事：
    /// - 不读新文件的侧车（那会把当前标注顶掉）
    /// - 不动当前页、缩放、偏移（用户正看着的那一处不该跳走）
    /// - 不动 `saved_hash`（标注内容没变，还是"已保存"状态）
    ///
    /// 尺寸对不上必须说话：标注按 PDF 点存，底图一缩整体错位，而且错得很"像那么回事"。
    pub(crate) fn replace_base(&mut self, path: &std::path::Path, ctx: &egui::Context) {
        let Some(pdfium) = self.pdfium else {
            self.toast("PDFium 未绑定");
            return;
        };
        let keep_index = self.page_index;
        let old_count = self.page_count;
        let old_dims = self.page_dims.clone();

        let pwd = self.password.clone();
        let Some(guard) = pdfguard::try_lock() else {
            self.pending_replace_base = Some(path.to_path_buf());
            self.status = "正在等待后台渲染完成，稍后替换底图…".to_owned();
            pdfguard::set_urgent(true);
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
            return;
        };
        pdfguard::set_urgent(false);
        let doc = match pdfium.load_pdf_from_file(path, pwd.as_deref()) {
            Ok(d) => d,
            Err(e) => {
                drop(guard);
                self.toast(format!("打开新底图失败：{e}"));
                return;
            }
        };
        let count = doc.pages().len() as usize;
        // 页数不同：直接拒绝。多一页少一页都不是"改版"，是"另一份图"
        if count != old_count {
            drop(guard);
            self.toast(format!(
                "页数不同（现在 {old_count} 页、新底图 {count} 页），不能这样换。\n                 要换请用「打开」新开一份，标注会按文件名找自己的项目文件。"
            ));
            return;
        }
        let first = match doc.pages().get(0) {
            Ok(p) => (p.width().value, p.height().value),
            Err(_) => (595.0, 842.0),
        };
        // 尺寸差超过 2%：能继续，但必须当面说清楚（标注会跟着缩放走形）
        let size_warn = old_dims
            .first()
            .map(|(w, h)| {
                let dw = (w - first.0).abs() / w.max(1.0);
                let dh = (h - first.1).abs() / h.max(1.0);
                dw > 0.02 || dh > 0.02
            })
            .unwrap_or(false);

        drop(guard);
        // ---- 从这里开始换：只动"底图"这一侧 ----
        self.doc_path = Some(path.to_path_buf());
        self.working = None; // 内存工作副本必须重建，否则 Ctrl+S 存的是旧页
        self.forms.clear();
        self.forms_loaded = false;
        self.forms_dirty = false;
        self.form_selected = None;
        self.page_count = count;
        self.page_dims.clear();
        self.page_dims.resize(count, first);
        self.dims_rev = self.dims_rev.wrapping_add(1);
        self.dims_known.clear();
        self.dims_known.resize(count, false);
        if count > 0 {
            self.dims_known[0] = true;
        }
        self.page_index = keep_index.min(count.saturating_sub(1));
        self.page_textures.clear();
        self.streaming_page.clear();
        self.region_tex.clear();
        self.region_requested.clear();
        self.region_cache.clear();
        self.region_cache_hit = None;
        self.render_retry_at.clear();
        self.render_failed.clear();
        self.requested.clear();
        self.region_unavailable = false;
        self.region_sent_at = None;
        self.region_hard_fail = false;
        self.region_stall = 0;
        self.region_wait_s = if mem::slow_machine() { 8.0 } else { 3.0 };
        self.pdf_annots_scanned.clear();
        self.pdf_annot_colors = None;
        self.chars_cache.clear();
        self.textsel.clear();
        self.doc_gen = self.doc_gen.wrapping_add(1);

        let doc = std::sync::Arc::new(doc);
        self.renderer.set_doc(doc.clone());
        let src = self.region_src();
        self.renderer.set_src(src.clone());
        self.region_renderer.set_src(src.clone());
        self.loupe_renderer.set_src(src);
        self.sidebar.set_document(&doc, count, ctx);
        self.doc = Some(doc);
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.title = Self::tab_title(path);
            tab.path = Some(path.to_path_buf());
        }
        // 保存落到新底图旁边（同名侧车）；那边已经有别人的项目文件就提醒一句
        let sidecar = path.with_extension("kurisu.json");
        let existed = sidecar.exists();
        self.save_path = Some(sidecar);
        self.save_dirty = None;

        if size_warn {
            self.toast(format!(
                "底图已替换，但页面尺寸和原来差了 {}%——标注会跟着缩放，检查一下位置",
                ((first.0 - old_dims[0].0).abs() / old_dims[0].0.max(1.0) * 100.0).round() as i32
            ));
        } else if existed {
            self.toast("底图已替换（注意：新文件旁边已有项目文件，保存会覆盖它）");
        } else {
            self.toast(format!("底图已替换：{}", path.display()));
        }
        self.request_render();
    }

    /// 取某页的**准确**尺寸（懒加载：打开时只问过第一页，其余按第一页估）。
    ///
    /// 全量问一遍会让 pdfium 逐页解析内容流——20 页的密集图纸要 600ms 以上，
    /// 这正是"打开图纸有点慢"的主因。
    pub(crate) fn ensure_page_dims(&mut self, page: usize) {
        if page >= self.page_count || self.dims_known.get(page).copied().unwrap_or(false) {
            return;
        }
        let Some(doc) = self.doc.clone() else { return };
        // 主线程**不能**等渲染线程放锁（会卡住界面），拿不到就下一帧再说
        let Some(_guard) = pdfguard::try_lock() else { return };
        if let Ok(p) = doc.pages().get(page as i32) {
            if page < self.page_dims.len() {
                self.page_dims[page] = (p.width().value, p.height().value);
                self.dims_rev = self.dims_rev.wrapping_add(1);
            }
        }
        if page < self.dims_known.len() {
            self.dims_known[page] = true;
        }
    }

    /// 懒加载某页的 PDF 自带标注（真正显示这一页时做一次）。
    pub(crate) fn scan_pdf_annots(&mut self, page: usize) {
        if page >= self.page_count || self.pdf_annots_scanned.contains(&page) {
            return;
        }
        let Some(doc) = self.doc.clone() else { return };
        self.scan_page_annots(&doc, page);
    }

    /// 读某一页的 PDF 自带标注（含颜色）。
    pub(crate) fn scan_page_annots(&mut self, doc: &std::sync::Arc<pdfium_render::prelude::PdfDocument<'static>>, page: usize) {
        // 先看这一页有没有标注：没有就不必解析整份文件（A0 图纸要几百毫秒）
        let count = {
            let Some(_guard) = pdfguard::try_lock() else {
                return;
            };
            doc.pages()
                .get(page as i32)
                .map(|p| p.annotations().iter().count())
                .unwrap_or(0)
        };
        if count == 0 {
            self.pdf_annots_scanned.insert(page);
            return;
        }
        let colors = self.annot_colors_for(page);
        let disp = self.page_dims.get(page).copied().unwrap_or((0.0, 0.0));
        if self
            .annot
            .load_page_from_pdf(doc, page, colors.as_ref(), disp)
        {
            self.pdf_annots_scanned.insert(page);
        }
    }

    /// 取某一页标注的 /C 颜色（整份文件只解析一次，按路径+修改时间+大小失效）。
    pub(crate) fn annot_colors_for(
        &mut self,
        page: usize,
    ) -> Option<annotations::PageAnnots> {
        let path = self.doc_path.clone()?;
        let md = std::fs::metadata(&path).ok()?;
        let mtime = md.modified().ok()?;
        let len = md.len();
        let fresh = matches!(
            &self.pdf_annot_colors,
            Some((p, m, l, _)) if *p == path && *m == mtime && *l == len
        );
        if !fresh {
            let t = std::time::Instant::now();
            let v = annotations::read_annot_info(&path)?;
            if std::env::var("KURISU_TIMING").is_ok() {
                eprintln!(
                    "TIMING 读标注信息 {}ms，{} 页",
                    t.elapsed().as_millis(),
                    v.len()
                );
            }
            self.pdf_annot_colors = Some((path, mtime, len, v));
        }
        self.pdf_annot_colors
            .as_ref()
            .and_then(|(_, _, _, v)| v.get(page).cloned())
    }


}
