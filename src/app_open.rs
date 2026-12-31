//! 标签页与打开/换底图/页面尺寸与自带标注懒加载。

use crate::{
    annotations, diag, pdfguard, scale_mode_from_desc, search, sidebar, textsel, DocState, PwdDialog,
    PwdMode, Tab, WorkingDoc, PdfApp,
};
use eframe::egui;
use kurisupdf::annotations::AnnotStore;
use kurisupdf::mem;
use std::collections::HashMap;
use std::sync::Arc;

/// 文档状态的唯一字段清单：take/put 都由它生成，新增字段只改这一处，避免跨标签串状态。
macro_rules! doc_state_fields {
    ( $( $field:ident $(=> $take:expr)? ),* $(,)? ) => {
        fn take_doc_fields(&mut self) -> DocState {
            DocState {
                $( $field: doc_state_fields!(@take self, $field $(, $take)?), )*
            }
        }
        fn put_doc_fields(&mut self, d: DocState) {
            let DocState { $( $field, )* } = d;
            $( self.$field = $field; )*
        }
    };
    (@take $app:expr, $field:ident) => { $app.$field };
    (@take $app:expr, $field:ident, $take:expr) => { $take($app) };
}

impl PdfApp {
    doc_state_fields! {
        doc => |s: &mut PdfApp| s.doc.take(),
        doc_path => |s: &mut PdfApp| s.doc_path.take(),
        doc_bytes => |s: &mut PdfApp| s.doc_bytes.take(),
        page_count,
        page_index,
        page_dims => |s: &mut PdfApp| std::mem::take(&mut s.page_dims),
        dims_known => |s: &mut PdfApp| std::mem::take(&mut s.dims_known),
        pdf_annots_scanned => |s: &mut PdfApp| std::mem::take(&mut s.pdf_annots_scanned),
        scale,
        offset,
        scroll_y,
        page_textures => |s: &mut PdfApp| std::mem::take(&mut s.page_textures),
        streaming_page => |s: &mut PdfApp| std::mem::take(&mut s.streaming_page),
        requested => |s: &mut PdfApp| std::mem::take(&mut s.requested),
        sidebar => |s: &mut PdfApp| std::mem::replace(&mut s.sidebar, sidebar::Sidebar::new()),
        continuous_mode,
        search => |s: &mut PdfApp| std::mem::replace(&mut s.search, search::SearchState::new()),
        annot => |s: &mut PdfApp| std::mem::replace(&mut s.annot, AnnotStore::new()),
        text_editor => |s: &mut PdfApp| s.text_editor.take(),
        calib_first => |s: &mut PdfApp| s.calib_first.take(),
        scale_ref => |s: &mut PdfApp| s.scale_ref.take(),
        calib_dialog => |s: &mut PdfApp| s.calib_dialog.take(),
        save_path => |s: &mut PdfApp| s.save_path.take(),
        save_dirty => |s: &mut PdfApp| s.save_dirty.take(),
        saved_hash,
        dim_first => |s: &mut PdfApp| s.dim_first.take(),
        pending_pick => |s: &mut PdfApp| s.pending_pick.take(),
        snap_hint => |s: &mut PdfApp| s.snap_hint.take(),
        rotation,
        textsel => |s: &mut PdfApp| std::mem::take(&mut s.textsel),
        chars_cache => |s: &mut PdfApp| std::mem::take(&mut s.chars_cache),
        drag => |s: &mut PdfApp| s.drag.take(),
        password => |s: &mut PdfApp| s.password.take(),
        working => |s: &mut PdfApp| s.working.take(),
        forms => |s: &mut PdfApp| std::mem::take(&mut s.forms),
        forms_loaded,
        forms_dirty,
        form_selected => |s: &mut PdfApp| s.form_selected.take(),
    }

    /// 标签页标题：优先文件名，没名字就用「新标签」。
    pub(crate) fn tab_title(path: &std::path::Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名".to_string())
    }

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

    /// 把当前文档字段整体取出/装回 self。
    pub(crate) fn take_doc_state(&mut self) -> DocState {
        self.take_doc_fields()
    }

    pub(crate) fn put_doc_state(&mut self, d: DocState) {
        self.put_doc_fields(d);
        // 换了文档：旧的在途请求作废，浮动窗位置也重算
        self.doc_gen = self.doc_gen.wrapping_add(1);
        self.page_tops_cache.borrow_mut().take();
        self.reset_views_for_doc();
        self.props_rect = None;
        self.props_pos = None;
        self.editor_rect = None;
        self.menu_rect = None;
        // 换文档/关标签：旧的区域图、放大镜、缓存不能留给新文档（否则会盖在另一份图纸上）
        self.region_tex.clear();
        self.region_requested.clear();
        self.region_cache_hit = None;
        self.loupe_tex = None;
        self.loupe_requested = None;
        self.loupe_idle_since = None;
        self.color_refill = None;
        self.region_unavailable = self.doc_path.is_none();
        self.region_sent_at = None;
        self.region_stall = 0;
        self.region_hard_fail = false;
        self.render_retry_at.clear();
        self.render_failed.clear();
        self.requested.clear();
        if let Some(doc) = &self.doc {
            self.renderer.set_doc(doc.clone(), self.doc_gen);
        let src = self.region_src();
        self.renderer.set_src(src.clone(), self.doc_gen);
        self.region_renderer.set_src(src.clone());
        self.loupe_renderer.set_src(src);
        }
    }

    pub(crate) fn reset_doc_state(&mut self) {
        let empty = DocState {
            doc: None,
            doc_path: None,
            doc_bytes: None,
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
        self.reset_views_for_doc();
    }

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

    /// 真正关掉标签并删除临时镜像。
    pub(crate) fn close_tab_now(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        // 关闭图片新建的未命名标签页时，把对应临时 PDF 一起清掉
        let closing_path = if i == self.active_tab {
            self.doc_path.clone()
        } else {
            self.tabs.get(i).and_then(|t| t.path.clone())
        };
        if let Some(p) = closing_path {
            crate::app_files::remove_untitled_temp(&p);
        }
        if i == self.active_tab {
            if let Some(w) = self.working.take() {
                if let Some(t) = &w.temp {
                                let _ = std::fs::remove_file(t);
                            }
                self.working = Some(WorkingDoc { dirty: false, ..w });
                self.working = None;
            }
        } else if let Some(t) = self.tabs.get_mut(i) {
            if let Some(st) = t.state.as_mut() {
                if let Some(w) = st.working.take() {
                    if let Some(t) = &w.temp {
                                let _ = std::fs::remove_file(t);
                            }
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

    /// 在内存里新建标签页并打开 PDF 字节（图片新建用，不写任何临时文件）。
    pub(crate) fn open_in_memory_tab(&mut self, bytes: Vec<u8>, title: String, ctx: &egui::Context) {
        if !self.tabs.is_empty() {
            self.park_active_tab();
        }
        self.reset_doc_state();
        let tab_title = title.clone();
        self.tabs.push(Tab {
            title,
            path: None,
            state: None,
        });
        self.active_tab = self.tabs.len() - 1;
        self.open_pdf_bytes(bytes, tab_title, ctx);
    }

    /// 纯内存打开 PDF：pdfium 从字节读，工作副本/视图刷新也不落盘。
    pub(crate) fn open_pdf_bytes(&mut self, bytes: Vec<u8>, title: String, ctx: &egui::Context) {
        let Some(open_guard) = pdfguard::try_lock() else {
            self.pending_open_mem = Some((bytes, title));
            self.status = "正在打开：等后台渲染让出…".to_owned();
            pdfguard::set_urgent(true);
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
            return;
        };
        pdfguard::set_urgent(false);
        let Some(pdfium) = self.pdfium else {
            drop(open_guard);
            self.status = "PDFium 未绑定，无法打开文档".to_owned();
            return;
        };
        self.chars_cache.clear();
        self.textsel.clear();
        self.calib_first = None;
        self.pending_pick = None;
        self.calib_dialog = None;
        self.doc_path = None;
        self.view_pdf_path = None;
        self.doc_bytes = Some(bytes.clone());
        self.save_path = None;
        self.save_dirty = None;
        self.password = None;
        match pdfium.load_pdf_from_byte_vec(bytes, None) {
            Ok(doc) => {
                self.working = None;
                self.forms.clear();
                self.forms_loaded = false;
                self.forms_dirty = false;
                self.form_selected = None;
                self.page_count = doc.pages().len() as usize;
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
                self.page_index = 0;
                self.offset = egui::Vec2::ZERO;
                self.scroll_y = 0.0;
                self.page_textures.clear();
                self.streaming_page.clear();
                self.region_tex.clear();
                self.region_requested.clear();
                self.region_cache.clear();
                self.region_cache_hit = None;
                // 纯内存文档没有文件路径给区域渲染线程，停用深度放大（整页渲染足够清晰）
                self.region_unavailable = true;
                self.region_sent_at = None;
                self.loupe_tex = None;
                self.loupe_requested = None;
                self.render_retry_at.clear();
                self.render_failed.clear();
                self.requested.clear();
                self.drag = None;
                self.snap_hint = None;
                self.doc_gen = self.doc_gen.wrapping_add(1);
                let doc = Arc::new(doc);
                self.renderer.set_doc(doc.clone(), self.doc_gen);
                let src = self.region_src();
                self.renderer.set_src(src.clone(), self.doc_gen);
                self.region_renderer.set_src(src.clone());
                self.loupe_renderer.set_src(src);
                self.sidebar.set_document(&doc, self.page_count, ctx);
                self.search.reset();
                self.annot.selected = None;
                self.annot.draft = None;
                self.drag = None;
                self.doc = Some(doc.clone());
                self.opened_at = Some(std::time::Instant::now());
                // 图片页按 1px=1pt 建，尺寸远大于普通纸张；首屏直接适合页面，避免只看到图的一角。
                let vw = self.last_viewport.width();
                let vh = self.last_viewport.height();
                if vw >= 64.0 && vh >= 64.0 {
                    self.fit_page((vw - 40.0).max(100.0), (vh - 40.0).max(100.0));
                } else {
                    self.fit_page(960.0, 700.0);
                }
                self.request_render();
                self.toast(format!("已打开 {title}（内存文档，Ctrl+S 可另存）"));
                if !self.scan_page_annots(&doc, 0) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
            }
            Err(e) => {
                drop(open_guard);
                self.doc_bytes = None;
                self.toast(format!("打开失败：{e}"));
            }
        }
    }

    pub(crate) fn open_pdf(&mut self, path: &std::path::Path, ctx: &egui::Context) {
        // 主线程绝不等 PDFium 锁：拿不到锁就记下，下一帧再试，界面继续刷新。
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
        self.view_pdf_path = Some(path.to_path_buf());
        self.doc_bytes = None;
        self.save_path = None;
        self.save_dirty = None;
        // 项目文件（标注 + 比例尺）：与 PDF 同目录的 <同名>.kurisu.json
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
                            self.annot.touch();
                        }
                        self.save_path = Some(proj);
                    }
                    Err(e) => {
                        if !e.contains("os error 2") && !e.contains("找不到") {
                            // 坏文件先改名留存，否则随后的 autosave 会把它直接覆盖掉
                            match crate::app_files::backup_corrupt_sidecar(&proj) {
                                Some(bak) => self.toast(format!(
                                    "项目文件读不出来（{}），已备份为 {}（标注未恢复）",
                                    e,
                                    bak.file_name().unwrap_or_default().to_string_lossy()
                                )),
                                None => eprintln!("加载项目文件失败 {proj:?}: {e}"),
                            }
                        }
                    }
                }
            }
        }
        phase("侧车+比例尺", &mut mark);
        self.scale_mode = scale_mode_from_desc(&self.annot.scale.desc);
        // 面板里显示的 1:N 要跟真实比例尺一致（侧车/标定过的文件也要对上）
        self.scale_ratio = (self.annot.scale.mm_per_pt / (25.4 / 72.0)).max(0.01);
        // 刚打开时的标注就是"已保存状态"：已存在的侧车内容 / PDF 自带标注都不该算未保存
        self.saved_hash = self.annot.user_hash();
        self.save_dirty = None;
        // 记进最近文件（prefs_path 缺失/写失败都不阻塞打开）
        if let Some(conf) = crate::prefs_path() {
            let _ = kurisupdf::prefs::push_recent_file(&conf, path);
        }
        let Some(pdfium) = self.pdfium else {
            self.status = "PDFium 未绑定，无法打开文档".to_owned();
            diag::stage("界面主循环");
            return;
        };

        // 只扫文件尾部（整份解析会让 A0 图纸慢几百毫秒）。
        let encrypted = kurisupdf::pdfedit::looks_encrypted(path);
        phase("加密检查", &mut mark);
        let pwd = self.password.clone();
        match pdfium.load_pdf_from_file(path, pwd.as_deref()) {
            Ok(doc) => {
                phase("pdfium 打开", &mut mark);
                // 内存工作副本延迟创建：解析整份 PDF 要几百毫秒，多数时候只是查看。
                self.working = None;
                self.forms.clear();
                self.forms_loaded = false;
                self.forms_dirty = false;
                self.form_selected = None;
                self.page_count = doc.pages().len() as usize;

                // 页面尺寸只问第一页，其余先按第一页填；翻过去时再取准确值，避免逐页解析内容流。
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
                self.renderer.set_doc(doc.clone(), self.doc_gen);
                let src = self.region_src();
                self.renderer.set_src(src.clone(), self.doc_gen);
                self.region_renderer.set_src(src.clone());
                self.loupe_renderer.set_src(src);
                self.sidebar.set_document(&doc, self.page_count, ctx);
                phase("侧栏(书签/缩略图初始化)", &mut mark);
                self.search.reset();
                self.annot.selected = None;
                self.annot.draft = None;
                self.drag = None;
                // PDF 自带标注只懒加载当前页：逐页读会触发解析内容流；其余页显示时再补读。
                // 只清掉旧的 PDF 自带标注，保留侧车恢复出来的用户标注。
                self.annot.items.retain(|a| !a.from_pdf);
                self.pdf_annots_scanned.clear();
                // 打开后按图幅尺寸规范化标注与图库符号的显示大小（GB/T 50001 推荐字高）。
                self.auto_size_annotations_to_sheet();

                // 先把首屏渲染丢给后台线程：它和下面的标注扫描各占一条路径，
                // 旧顺序是「先扫标注再渲染」，两者串行，标注多的大图纸要多等一次整页渲染。
                self.doc = Some(doc.clone());
                self.opened_at = Some(std::time::Instant::now());
                self.reset_views_for_doc();
                self.request_render();
                phase("提交首屏渲染", &mut mark);
                self.toast(format!("已打开 {}", path.display()));
                if !self.scan_page_annots(&doc, 0) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                phase("读 PDF 自带标注(首页)", &mut mark);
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

    /// 替换底图：换一份 PDF 当底图，标注留在原地；不读新侧车、不动页/缩放/偏移和 saved_hash。
    /// 尺寸对不上必须提示：标注按 PDF 点存，底图缩放会整体错位。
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
        self.doc_path = Some(path.to_path_buf());
        self.view_pdf_path = Some(path.to_path_buf());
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
        self.renderer.set_doc(doc.clone(), self.doc_gen);
        let src = self.region_src();
        self.renderer.set_src(src.clone(), self.doc_gen);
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

    /// 取某页准确尺寸（懒加载；全量查询会让 pdfium 逐页解析内容流，拖慢打开）。
    /// 打开文件后按图幅尺寸规范化所有标注与图库符号的显示大小。
    /// 文字/标签字号 = 国标推荐字高（A4/A3=3.5mm，A2/A1=5mm，A0=7mm）换算成点；
    /// 图库符号按 GB/T 50001 自动放置框；锁定尺寸的符号不动。
    pub(crate) fn auto_size_annotations_to_sheet(&mut self) {
        use kurisupdf::annotations::{Pt, Shape};
        use kurisupdf::symbols::SymbolDef;
        // 只在首次打开时规范化一次；之后保留用户手动调整的大小。
        if self.annot.auto_sized {
            return;
        }
        let dims = &self.page_dims;
        let symbols = &self.symbols;
        let items = &mut self.annot.items;
        let mut touched = false;
        for a in items.iter_mut() {
            let (pw, ph) = dims.get(a.page).copied().unwrap_or((595.0, 842.0));
            let text_pt = SymbolDef::gb_text_mm_for_page(pw, ph) * 72.0 / 25.4;
            // 文字/标签：字号按规范
            if matches!(a.shape, Shape::Text { .. } | Shape::Label { .. })
                && (a.style.font_size - text_pt).abs() > 0.05
            {
                a.style.font_size = text_pt;
                touched = true;
            }
            // 图库符号：按图幅自动尺寸（锁定尺寸的不动）
            if let Shape::Symbol { id, a: sa, b: sb, .. } = &mut a.shape {
                if !a.symbol_size_locked {
                    if let Some((w, h)) = symbols.get(id).and_then(|d| d.auto_size_box(pw, ph)) {
                        let c = Pt::new((sa.x + sb.x) * 0.5, (sa.y + sb.y) * 0.5);
                        *sa = Pt::new(c.x - w * 0.5, c.y - h * 0.5);
                        *sb = Pt::new(c.x + w * 0.5, c.y + h * 0.5);
                        touched = true;
                    }
                }
            }
        }
        // 新建标注的默认字号也随图幅
        if let Some(&(w, h)) = dims.first() {
            self.annot.default_style.font_size =
                SymbolDef::gb_text_mm_for_page(w, h) * 72.0 / 25.4;
        }
        // 记录已规范化，随项目文件持久化；下次打开不再自动调整。
        self.annot.auto_sized = true;
        if touched {
            self.annot.touch();
        }
    }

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
    /// PDFium 被后台渲染占用时没读成：两帧后再试，否则刚打开的文件会永久漏掉自带标注。
    pub(crate) fn scan_pdf_annots(&mut self, page: usize, ctx: &egui::Context) {
        if page >= self.page_count || self.pdf_annots_scanned.contains(&page) {
            return;
        }
        let Some(doc) = self.doc.clone() else { return };
        if !self.scan_page_annots(&doc, page) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    /// 读某一页的 PDF 自带标注（含颜色）；返回 false 表示 PDFium 正忙，调用方稍后重试。
    pub(crate) fn scan_page_annots(
        &mut self,
        doc: &std::sync::Arc<pdfium_render::prelude::PdfDocument<'static>>,
        page: usize,
    ) -> bool {
        // 先看这一页有没有标注：没有就不必解析整份文件（A0 图纸要几百毫秒）
        let count = {
            let Some(_guard) = pdfguard::try_lock() else {
                return false;
            };
            doc.pages()
                .get(page as i32)
                .map(|p| p.annotations().iter().count())
                .unwrap_or(0)
        };
        if count == 0 {
            self.pdf_annots_scanned.insert(page);
            return true;
        }
        let colors = self.annot_colors_for(page);
        let disp = self.page_dims.get(page).copied().unwrap_or((0.0, 0.0));
        if self
            .annot
            .load_page_from_pdf(doc, page, colors.as_ref(), disp)
        {
            self.pdf_annots_scanned.insert(page);
            true
        } else {
            false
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
