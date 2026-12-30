//! 文件与页面操作：保存、另存为、加密保存、导出图片、提取/拆分页面。
//! 绝不直接写用户原文件：先备份/临时文件，再原子替换。

use crate::doc_state::WorkingDoc;
use crate::{
    annotations, console, defaults_path, fmt_value, normalize_angle, permute_index, pt2_to_units,
    pt_to_units, shape_kind_label, temp_stamp, textsel, PageChange,
};
use kurisupdf::annotations::{BlendMode, LayerMove, Pt, Shape, Tool};
use kurisupdf::pdfguard;
use kurisupdf::print::{choose_printer, print_pdf};
use pdfium_render::prelude::PdfRenderConfig;
use std::sync::Arc;
use eframe::egui;

use crate::PdfApp;

/// 「保存并退出」期间工作副本的共享槽：线程 panic / spawn 失败时 UI 还能把它捡回来。
pub(crate) type SaveSlot = std::sync::Arc<std::sync::Mutex<Option<WorkingDoc>>>;

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("保存线程异常：{s}")
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("保存线程异常：{s}")
    } else {
        String::from("保存线程异常退出")
    }
}

/// 在 panic 保护下执行保存闭包：成功/Err/panic 时 WorkingDoc 都留在槽里，成功后再清空，失败/异常交给 UI 归还。
pub(crate) fn guarded_save(
    slot: &SaveSlot,
    job: impl FnOnce(&mut WorkingDoc) -> Result<(), String>,
) -> Result<(), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(w) = guard.as_mut() else {
            return Err(String::from("工作副本已被取走，无法保存"));
        };
        job(w)
    }))
    .unwrap_or_else(|payload| Err(panic_message(&payload)))
}

/// 侧车读坏时改名留存（.corrupt-<unix秒>），避免下次自动保存覆盖坏文件；返回备份路径或 None。
pub(crate) fn backup_corrupt_sidecar(path: &std::path::Path) -> Option<std::path::PathBuf> {
    if !path.exists() {
        return None;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned())?;
    let backup = path.with_file_name(format!("{name}.corrupt-{stamp}"));
    std::fs::rename(path, &backup).ok()?;
    Some(backup)
}

/// 侧车 JSON 原子写：同目录临时文件 → 落盘 → rename 覆盖；返回最后一个错误。
pub(crate) fn write_sidecar_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    // 侧车名为 `<stem>.kurisu.json`：去掉 `.json` 与 `.kurisu` 后缀，临时名不再重复 kurisu
    let stem = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .map(|s| s.strip_suffix(".json").unwrap_or(&s).to_owned())
        .map(|s| s.strip_suffix(".kurisu").unwrap_or(&s).to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "project".into());
    let tmp = dir.join(format!(
        ".{stem}.kurisu-tmp-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let res = std::fs::write(&tmp, text)
        .map_err(|e| format!("{e}"))
        .and_then(|_| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&tmp)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())
        })
        .and_then(|_| std::fs::rename(&tmp, path).map_err(|e| e.to_string()));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// 从图片新建、尚未另存的临时 PDF（直接开在标签页里）；点保存时转「另存为」。
fn is_untitled_temp(path: &std::path::Path) -> bool {
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(|n| n.starts_with("kurisupdf-newpdf-"))
        .unwrap_or(false)
}

/// 删除未命名图片 PDF 的临时目录（文件 + 所在目录）。
/// PDFium 可能还占着文件句柄：第一次删不掉就后台重试最多 5 秒（文档释放后即删）。
pub(crate) fn remove_untitled_temp(path: &std::path::Path) {
    if !is_untitled_temp(path) {
        return;
    }
    let try_remove = |path: &std::path::Path| -> bool {
        let file_ok = std::fs::remove_file(path).is_ok() || !path.exists();
        if !file_ok {
            return false;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir(dir);
        }
        true
    };
    if try_remove(path) {
        return;
    }
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if !path.exists() {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
                break;
            }
        }
    });
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
    }
    let h = unsafe { OpenProcess(0x1000, 0, pid) };
    if h == 0 {
        false
    } else {
        unsafe {
            CloseHandle(h);
        }
        true
    }
}

#[cfg(not(windows))]
fn pid_alive(_pid: u32) -> bool {
    true
}

/// 清理本进程遗留的图片新建临时目录（退出时调用）。
pub(crate) fn cleanup_newpdf_temps_for_pid(pid: u32) {
    let prefix = format!("kurisupdf-newpdf-{pid}-");
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for ent in rd.flatten() {
        let name = ent.file_name();
        if name.to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_dir_all(ent.path());
        }
    }
}

/// 启动时清理上次异常退出残留的临时图片 PDF 目录：
/// 目录名带 pid，进程已不在的目录直接删；仍在运行的进程（多实例模式）保留。
pub(crate) fn cleanup_stale_newpdf_temps() {
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    let me = std::process::id();
    for ent in rd.flatten() {
        let name = ent.file_name();
        let s = name.to_string_lossy();
        let Some(rest) = s.strip_prefix("kurisupdf-newpdf-") else {
            continue;
        };
        let pid: Option<u32> = rest.split('-').next().and_then(|p| p.parse().ok());
        let removable = match pid {
            Some(p) if p == me => true,
            Some(p) => !pid_alive(p),
            None => ent
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| d.as_secs() > 24 * 3600)
                .unwrap_or(false),
        };
        if removable {
            let _ = std::fs::remove_dir_all(ent.path());
        }
    }
}

fn safe_temp_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let t = cleaned.trim().trim_matches('.');
    if t.is_empty() { String::from("图片") } else { t.to_string() }
}

/// 生成单页空白 PDF 的字节（指定页面宽高，PDF 点）。
pub(crate) fn build_blank_pdf_bytes(width_pt: f32, height_pt: f32) -> Result<Vec<u8>, String> {
    let mut doc = lopdf::Document::with_version("1.7");
    kurisupdf::pdfedit::insert_blank_page(&mut doc, 0, width_pt, height_pt)
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

impl PdfApp {

    /// 保存：内存里的页面改动写回原 PDF（先备份一次），再存标注侧车。
    pub(crate) fn save_all(&mut self) {
        let Some(path) = self.doc_path.clone() else {
            if self.doc_bytes.is_some() {
                self.save_as_with_annots();
            } else {
                self.toast("先打开一个 PDF");
            }
            return;
        };
        if is_untitled_temp(&path) {
            self.save_as_with_annots();
            return;
        }
        if self.forms_dirty {
            if let Err(e) = self.flush_forms_to_working() {
                self.toast(format!("保存表单失败：{e}"));
                return;
            }
        }
        let dirty = self.working.as_ref().map(|w| w.dirty).unwrap_or(false);
        if dirty {
            // 备份失败是硬失败：绝不冒着丢原文件的风险继续写盘
            let bak = match self.backup_once() {
                Ok(b) => b,
                Err(e) => {
                    self.toast(e);
                    return;
                }
            };
            let pw = self.password.clone();
            // 原文件带密码且密码没变：沿用 /P、/O，别把权限位和 owner 口令偷偷改掉
            let inherited = kurisupdf::pdfcrypt::read_encryption_info(&path);
            let gray_on = self.gray_base;
            if gray_on {
                let gray_res = {
                    let w = self.working.as_mut().unwrap();
                    kurisupdf::graypdf::gray_document(&mut w.doc)
                };
                if let Err(e) = gray_res {
                    self.toast(format!("转灰度失败：{e}"));
                    return;
                }
            }
            let res = {
                let w = self.working.as_mut().unwrap();
                kurisupdf::pdfwrite::save_pdf_atomic_with(
                    &mut w.doc,
                    &path,
                    pw.as_deref(),
                    inherited,
                )
                .map(|_| if gray_on { "（底图已写为灰度）" } else { "" })
            };
            match res {
                Ok(gray_note) => {
                    if let Some(w) = self.working.as_mut() {
                        w.dirty = false;
                    }
                    let extra = bak
                        .map(|b| {
                            format!(
                                "（原文件已备份为 {}）",
                                b.file_name().unwrap_or_default().to_string_lossy()
                            )
                        })
                        .unwrap_or_default();
                    self.toast(format!("已保存 PDF{gray_note}{extra}"));
                }
                Err(e) => {
                    self.toast(format!("保存失败：{e}"));
                    return;
                }
            }
        } else if self.gray_base {
            // 没有页面改动但开了底图灰显：Ctrl+S 也要把底图真正写成灰度 PDF
            let pw = self.password.clone();
            let inherited = kurisupdf::pdfcrypt::read_encryption_info(&path);
            let conv = (|| -> Result<bool, String> {
                let mut doc = kurisupdf::pdfedit::load_with_password(
                    &path,
                    pw.as_deref(),
                )?;
                let report = kurisupdf::graypdf::gray_document(&mut doc)?;
                if report.color_ops == 0 && report.images == 0 {
                    return Ok(false);
                }
                let bak = self.backup_once()?;
                kurisupdf::pdfwrite::save_pdf_atomic_with(
                    &mut doc,
                    &path,
                    pw.as_deref(),
                    inherited,
                )?;
                let _ = bak;
                Ok(true)
            })();
            match conv {
                Ok(true) => self.toast("已保存 PDF（底图已写为灰度）"),
                Ok(false) => {}
                Err(e) => {
                    self.toast(format!("保存失败：{e}"));
                    return;
                }
            }
        }
        if self.save_path.is_some() {
            self.save_project_now();
            self.saved_hash = self.annot.user_hash();
            self.save_dirty = None;
            if !dirty {
                self.toast("已保存");
            }
        }
    }

    fn backup_path_for(&self) -> Option<std::path::PathBuf> {
        let src = self.doc_path.as_ref()?;
        let dir = src.parent()?;
        let stem = src.file_stem()?.to_string_lossy().to_string();
        Some(dir.join(format!("{stem}.bak.pdf")))
    }

    /// 备份原文件为 <名字>.bak.pdf（已存在不覆盖）；失败必须返回 Err，调用方中止保存，原文件不能动。
    pub(crate) fn backup_once(&self) -> Result<Option<std::path::PathBuf>, String> {
        let Some(bak) = self.backup_path_for() else {
            return Ok(None);
        };
        if !bak.exists() {
            let Some(src) = self.doc_path.as_ref() else {
                return Ok(None);
            };
            std::fs::copy(src, &bak)
                .map_err(|e| format!("备份原文件失败：{e}；已中止保存，原文件未改动"))?;
        }
        Ok(Some(bak))
    }

    /// 「保存并退出」：侧车先写，PDF 写盘/备份放后台线程，写完由 ui_impl 关窗口；不阻塞 UI。
    pub(crate) fn begin_save_and_close(&mut self, ctx: &egui::Context) {
        crate::diag::stage("关闭：保存并退出");
        if self.save_path.is_some() {
            self.save_project_now();
            self.saved_hash = self.annot.user_hash();
            self.save_dirty = None;
        }
        if self.forms_dirty {
            if let Err(e) = self.flush_forms_to_working() {
                self.toast(format!("保存表单失败：{e}"));
                return;
            }
        }
        let pdf_dirty = self.working.as_ref().map(|w| w.dirty).unwrap_or(false);
        if pdf_dirty {
            let Some(path) = self.doc_path.clone() else { return };
            let Some(w) = self.working.take() else { return };
            let password = self.password.clone();
            let inherited = kurisupdf::pdfcrypt::read_encryption_info(&path);
            let gray_on = self.gray_base;
            let bak = self.backup_path_for();
            let slot: SaveSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(w)));
            let thread_slot = slot.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.close_save_rx = Some(rx);
            self.close_save_slot = Some(slot.clone());
            let spawned = std::thread::Builder::new()
                .name("save-on-exit".into())
                .spawn(move || {
                    let res = guarded_save(&thread_slot, |w| {
                        if let Some(bak) = &bak {
                            if !bak.exists() {
                                std::fs::copy(&path, bak)
                                    .map_err(|e| format!("备份失败：{e}"))?;
                            }
                        }
                        if gray_on {
                            kurisupdf::graypdf::gray_document(&mut w.doc)?;
                        }
                        kurisupdf::pdfwrite::save_pdf_atomic_with(
                            &mut w.doc,
                            &path,
                            password.as_deref(),
                            inherited.clone(),
                        )?;
                        w.dirty = false;
                        Ok(())
                    });
                    // 成功：清空槽并删临时镜像；失败/panic：把工作副本送回 UI。
                    let keep = {
                        let mut guard = thread_slot.lock().unwrap_or_else(|e| e.into_inner());
                        let w = guard.take();
                        if res.is_ok() {
                            if let Some(w) = &w {
                                if let Some(t) = &w.temp {
                                let _ = std::fs::remove_file(t);
                            }
                            }
                            None
                        } else {
                            w
                        }
                    };
                    let _ = tx.send((res, keep));
                });
            if let Err(e) = spawned {
                // spawn 失败也要把工作副本还回去，避免编辑丢失。
                self.close_save_rx = None;
                self.close_save_slot = None;
                self.working = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                self.toast(format!("启动保存线程失败：{e}"));
                self.close_allowed = false;
                return;
            }
            self.status = "正在保存 PDF，完成后自动退出…".to_owned();
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        self.close_allowed = true;
        self.close_confirm = false;
        self.mark_clean_exit();
        self.clean_exit_saved = true;
        crate::diag::stage("退出：关闭窗口");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// 页数变化后把标注的页码跟着挪（否则标注会跑到别的页上）。
    pub(crate) fn remap_annot_pages(&mut self, f: impl Fn(usize) -> Option<usize>) {
        let mut keep = Vec::new();
        for mut a in std::mem::take(&mut self.annot.items) {
            if let Some(p) = f(a.page) {
                a.page = p;
                keep.push(a);
            }
        }
        self.annot.items = keep;
        self.annot.selected = None;
        self.annot.multi.clear();
        self.annot.touch();
        self.save_dirty = Some(std::time::Instant::now());
    }

    /// 为某个 PDF 建一份内存工作副本（加密文档先解密）。
    pub(crate) fn make_working(path: &std::path::Path, password: Option<&str>) -> Option<WorkingDoc> {
        let doc = kurisupdf::pdfedit::load_with_password(path, password).ok()?;
        let temp = std::env::temp_dir().join(format!(
            "kurisupdf-work-{}-{}.pdf",
            std::process::id(),
            temp_stamp()
        ));
        Some(WorkingDoc {
            doc,
            temp: Some(temp),
            dirty: false,
        })
    }

    /// 纯内存文档建工作副本（不写任何临时文件）。
    pub(crate) fn make_working_from_bytes(bytes: &[u8]) -> Option<WorkingDoc> {
        let doc = lopdf::Document::load_mem(bytes).ok()?;
        Some(WorkingDoc {
            doc,
            temp: None,
            dirty: false,
        })
    }

    /// 把工作副本刷回视图：文件文档走临时镜像；纯内存文档直接序列化成字节喂给 pdfium。
    /// `reuse` 是页面编辑后的缩略图复用映射（新页号 -> 旧页号）；整份换文档传 None。
    pub(crate) fn sync_working_to_view(
        &mut self,
        ctx: &egui::Context,
        reuse: Option<Vec<Option<usize>>>,
    ) {
        let Some(w) = self.working.as_mut() else {
            return;
        };
        if let Some(temp) = w.temp.clone() {
            if let Err(e) = w.doc.save(&temp) {
                self.toast(format!("生成临时文件失败：{e}"));
                return;
            }
            self.load_view_from(&temp, None, ctx, reuse);
        } else {
            let mut bytes = Vec::new();
            if let Err(e) = w.doc.save_to(&mut bytes) {
                self.toast(format!("生成内存 PDF 失败：{e}"));
                return;
            }
            self.doc_bytes = Some(bytes.clone());
            self.load_view_from_bytes(bytes, ctx, reuse);
        }
    }

    /// 纯内存字节重建 pdfium 视图（等待锁时延后）。
    pub(crate) fn load_view_from_bytes(
        &mut self,
        bytes: Vec<u8>,
        ctx: &egui::Context,
        reuse: Option<Vec<Option<usize>>>,
    ) {
        let Some(pdfium) = self.pdfium else { return };
        let Some(_guard) = pdfguard::try_lock() else {
            self.pending_view_reload = Some(crate::ViewReload::Memory(bytes, reuse));
            self.status = "正在等待后台渲染完成，稍后刷新视图…".to_owned();
            pdfguard::set_urgent(true);
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
            return;
        };
        pdfguard::set_urgent(false);
        let doc = match pdfium.load_pdf_from_byte_vec(bytes.clone(), None) {
            Ok(d) => d,
            Err(e) => {
                self.toast(format!("重新打开失败：{e}"));
                return;
            }
        };
        self.page_count = doc.pages().len() as usize;
        self.page_dims.clear();
        for i in 0..self.page_count {
            let dims = match doc.pages().get(i as i32) {
                Ok(p) => (p.width().value, p.height().value),
                Err(_) => (595.0, 842.0),
            };
            self.page_dims.push(dims);
        }
        self.dims_rev = self.dims_rev.wrapping_add(1);
        drop(_guard);
        self.doc_bytes = Some(bytes);
        self.view_pdf_path = None;
        self.page_index = self.page_index.min(self.page_count.saturating_sub(1));
        self.page_textures.clear();
        self.streaming_page.clear();
        self.region_tex.clear();
        self.region_requested.clear();
        // 纯内存文档没有文件路径给区域渲染线程，直接停用深度放大请求（整页渲染照常）
        self.region_unavailable = true;
        self.loupe_tex = None;
        self.loupe_requested = None;
        self.requested.clear();
        self.render_failed.clear();
        self.render_retry_at.clear();
        self.loupe_tex = None;
        self.loupe_requested = None;
        self.drag = None;
        self.snap_hint = None;
        self.doc_gen = self.doc_gen.wrapping_add(1);
        let doc = Arc::new(doc);
        self.renderer.set_doc(doc.clone(), self.doc_gen);
        let src = self.region_src();
        self.renderer.set_src(src.clone(), self.doc_gen);
        self.region_renderer.set_src(src.clone());
        self.loupe_renderer.set_src(src);
        self.sidebar.set_reuse_map_for_next_document(reuse);
        self.sidebar.set_document(&doc, self.page_count, ctx);
        self.doc = Some(doc);
        self.request_render();
    }

    /// 让 pdfium 从指定文件重建视图（临时镜像，不碰原文件）。
    pub(crate) fn load_view_from(
        &mut self,
        path: &std::path::Path,
        password: Option<&str>,
        ctx: &egui::Context,
        reuse: Option<Vec<Option<usize>>>,
    ) {
        let Some(pdfium) = self.pdfium else { return };
        let Some(_guard) = pdfguard::try_lock() else {
            self.pending_view_reload = Some(crate::ViewReload::File(
                path.to_path_buf(),
                password.map(|s| s.to_owned()),
                reuse,
            ));
            self.status = "正在等待后台渲染完成，稍后刷新视图…".to_owned();
            pdfguard::set_urgent(true);
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
            return;
        };
        pdfguard::set_urgent(false);
        let doc = match pdfium.load_pdf_from_file(path, password) {
            Ok(d) => d,
            Err(e) => {
                self.toast(format!("重新打开失败：{e}"));
                return;
            }
        };
        self.page_count = doc.pages().len() as usize;
        self.page_dims.clear();
        for i in 0..self.page_count {
            let dims = match doc.pages().get(i as i32) {
                Ok(p) => (p.width().value, p.height().value),
                Err(_) => (595.0, 842.0),
            };
            self.page_dims.push(dims);
        }
        self.dims_rev = self.dims_rev.wrapping_add(1);
        drop(_guard);
        self.page_index = self.page_index.min(self.page_count.saturating_sub(1));
        self.page_textures.clear();
        self.streaming_page.clear();
        self.region_tex.clear();
        self.region_requested.clear();
        // 换文档：区域渲染 / 渲染失败 / 局部放大状态都要重置，重新给一次机会
        self.region_unavailable = false;
        self.region_hard_fail = false;
        self.region_stall = 0;
        self.region_sent_at = None;
        self.render_failed.clear();
        self.render_retry_at.clear();
        self.loupe_tex = None;
        self.loupe_requested = None;
        self.requested.clear();
        self.drag = None;
        self.snap_hint = None;
        self.doc_gen = self.doc_gen.wrapping_add(1);
        self.view_pdf_path = Some(path.to_path_buf());
        self.region_cache.clear();
        self.region_cache_hit = None;
        let doc = Arc::new(doc);
        self.renderer.set_doc(doc.clone(), self.doc_gen);
        let src = self.region_src();
        self.renderer.set_src(src.clone(), self.doc_gen);
        self.region_renderer.set_src(src.clone());
        self.loupe_renderer.set_src(src);
        self.sidebar.set_reuse_map_for_next_document(reuse);
        self.sidebar.set_document(&doc, self.page_count, ctx);
        self.doc = Some(doc);
        self.request_render();
    }

    /// 页面级编辑的统一入口：**只改内存工作副本**，提示用户按 Ctrl+S 保存。
    pub(crate) fn apply_page_edit(
        &mut self,
        ctx: &egui::Context,
        f: impl FnOnce(&mut lopdf::Document) -> Result<(String, PageChange), String>,
    ) {
        if self.forms_dirty {
            if let Err(e) = self.flush_forms_to_working() {
                self.toast(format!("保存表单失败：{e}"));
                return;
            }
        }
        if self.working.is_none() {
            let t0 = std::time::Instant::now();
            if let Some(path) = self.doc_path.clone() {
                self.working = Self::make_working(&path, self.password.as_deref());
            } else if let Some(bytes) = self.doc_bytes.clone() {
                self.working = Self::make_working_from_bytes(&bytes);
            } else {
                self.toast("先打开一个 PDF");
                return;
            }
            if std::env::var("KURISU_TIMING").is_ok() {
                eprintln!("TIMING 建工作副本 {}ms", t0.elapsed().as_millis());
            }
            if self.working.is_none() {
                self.toast("这个 PDF 无法编辑（内部解析失败）");
                return;
            }
        }
        let res = {
            let w = self.working.as_mut().unwrap();
            let r = f(&mut w.doc);
            if r.is_ok() {
                w.dirty = true;
            }
            r
        };
        match res {
            Ok((msg, delta)) => {
                let reuse_map = crate::sidebar::reuse_map_for_change(self.page_count, &delta);
                match delta {
                    PageChange::None => {}
                    PageChange::Insert { at, n } => {
                        self.remap_annot_pages(|p| Some(if p >= at { p + n } else { p }));
                    }
                    PageChange::Delete { at } => {
                        self.remap_annot_pages(|p| match p.cmp(&at) {
                            std::cmp::Ordering::Less => Some(p),
                            std::cmp::Ordering::Equal => None,
                            std::cmp::Ordering::Greater => Some(p - 1),
                        });
                    }
                    PageChange::DeleteMany { pages } => {
                        let set: std::collections::HashSet<usize> =
                            pages.iter().copied().collect();
                        self.remap_annot_pages(|p| {
                            if set.contains(&p) {
                                None
                            } else {
                                let removed_before = pages.iter().filter(|&&x| x < p).count();
                                Some(p - removed_before)
                            }
                        });
                    }
                    PageChange::Move { from, to } => {
                        self.remap_annot_pages(|p| Some(permute_index(p, from, to)));
                    }
                    PageChange::Reorder { new_order } => {
                        let mut inverse = vec![0usize; new_order.len()];
                        for (new_pos, &old_pos) in new_order.iter().enumerate() {
                            if old_pos < inverse.len() {
                                inverse[old_pos] = new_pos;
                            }
                        }
                        self.remap_annot_pages(|p| inverse.get(p).copied());
                    }
                    PageChange::Rotate { .. } => {}
                }
                // 页面结构/顺序变了：表单字段的页码索引作废，下次打开面板重新读取
                self.forms.clear();
                self.forms_loaded = false;
                self.forms_dirty = false;
                self.form_selected = None;
                self.sync_working_to_view(ctx, Some(reuse_map));
                self.toast(format!("{msg} · 改动只在内存里，Ctrl+S 保存"));
            }
            Err(e) => self.toast(e),
        }
    }

    pub(crate) fn insert_blank_page(&mut self, ctx: &egui::Context) {
        let (w, h) = self
            .page_dims
            .get(self.page_index)
            .copied()
            .unwrap_or((595.0, 842.0));
        let at = self.page_index + 1;
        let before = self.page_count;
        self.apply_page_edit(ctx, move |doc| {
            kurisupdf::pdfedit::insert_blank_page(doc, at, w, h)?;
            Ok((
                format!("已在第 {} 页后插入空白页", at),
                PageChange::Insert { at, n: 1 },
            ))
        });
        // 插入成功后直接跳到新页，让操作结果立即可见（缩略图也能跳回去）
        if self.page_count > before {
            self.goto_page(at.min(self.page_count.saturating_sub(1)));
        }
    }

    /// 选择图片（可多选）并解码；单张失败不影响其它图片，返回成功的 ImagePage 和错误说明。
    fn pick_image_pages(
        &mut self,
        title: &str,
    ) -> (Vec<kurisupdf::pdfedit::ImagePage>, Option<String>) {
        let Some(files) = rfd::FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg"])
            .set_title(title)
            .pick_files()
        else {
            return (Vec::new(), None);
        };
        let first_stem = files
            .first()
            .and_then(|f| f.file_stem())
            .and_then(|s| s.to_str())
            .map(safe_temp_stem);
        let mut pages = Vec::new();
        let mut errs: Vec<String> = Vec::new();
        for f in files {
            match std::fs::read(&f) {
                Ok(bytes) => match kurisupdf::pdfedit::decode_image_page(&bytes) {
                    Ok(p) => pages.push(p),
                    Err(e) => errs.push(format!("{}：{e}", f.display())),
                },
                Err(e) => errs.push(format!("{}：{e}", f.display())),
            }
        }
        if !errs.is_empty() {
            self.toast(format!("有 {} 张图片没读进来：{}", errs.len(), errs[0]));
        }
        (pages, first_stem)
    }

    /// 从图片新建一份 PDF：完全在内存里生成并作为新标签页打开，不写临时文件。
    pub(crate) fn new_pdf_from_images(&mut self, ctx: &egui::Context) {
        let (pages, first_stem) = self.pick_image_pages("选择图片（可多选，每张一页）");
        if pages.is_empty() {
            return;
        }
        let stem = first_stem.unwrap_or_else(|| String::from("图片"));
        let mut doc = lopdf::Document::with_version("1.7");
        for img in &pages {
            if let Err(e) = kurisupdf::pdfedit::insert_image_page(&mut doc, usize::MAX, img) {
                self.toast(format!("生成图片页失败：{e}"));
                return;
            }
        }
        let mut bytes = Vec::new();
        if let Err(e) = doc.save_to(&mut bytes) {
            self.toast(format!("生成内存 PDF 失败：{e}"));
            return;
        }
        let title = format!("{stem}.pdf");
        self.open_in_memory_tab(bytes, title.clone(), ctx);
        self.toast(format!("已用 {} 张图片新建标签页：{title}（未写磁盘，Ctrl+S 可另存）", pages.len()));
    }

    /// 新建空白 PDF：先弹出图幅/方向选择框；确认后内存生成一页空白 PDF 作为新标签页打开。
    pub(crate) fn new_blank_pdf(&mut self, _ctx: &egui::Context) {
        self.blank_pdf_dialog = Some(crate::BlankPdfDialog::default());
    }

    /// 按选定图幅/方向生成空白 PDF 并在新标签页打开（不写磁盘，Ctrl+S 另存）。
    pub(crate) fn create_blank_pdf(
        &mut self,
        ctx: &egui::Context,
        paper: crate::PaperSize,
        landscape: bool,
    ) {
        let (w, h) = paper.size_pt(landscape);
        let bytes = match build_blank_pdf_bytes(w, h) {
            Ok(b) => b,
            Err(e) => {
                self.toast(format!("生成空白 PDF 失败：{e}"));
                return;
            }
        };
        let orient = if landscape { "横向" } else { "纵向" };
        let title = format!("空白-{}-{orient}.pdf", paper.label());
        self.open_in_memory_tab(bytes, title.clone(), ctx);
        self.toast(format!(
            "已新建空白 PDF 标签页：{title}（{}×{}mm，{}×{}pt，未写磁盘，Ctrl+S 可另存）",
            if landscape { paper.portrait_mm().1 } else { paper.portrait_mm().0 },
            if landscape { paper.portrait_mm().0 } else { paper.portrait_mm().1 },
            w.round(),
            h.round()
        ));
    }

    /// 新建 PDF（模板）：Word/PPT/Excel/DWG 模板转换为 PDF —— 当前为占位实现。
    pub(crate) fn new_pdf_from_template(&mut self, ctx: &egui::Context) {
        let _ = ctx;
        // 模板转换依赖外部工具（LibreOffice / AutoCAD 等），后续版本接入。
        self.toast("模板新建 PDF 功能开发中：支持 Word/PPT/Excel/DWG 模板转换，敬请期待");
    }

    /// 用图片在当前页后新建页面（每张图片一页，内存工作副本，Ctrl+S 保存）。
    pub(crate) fn insert_image_pages(&mut self, ctx: &egui::Context) {
        if self.doc_path.is_none() {
            self.toast("先打开一个 PDF，或用「文件 → 从图片新建 PDF…」");
            return;
        }
        let (pages, _) = self.pick_image_pages("选择图片（可多选，每张一页）");
        if pages.is_empty() {
            return;
        }
        let at = self.page_index + 1;
        let n = pages.len();
        self.apply_page_edit(ctx, move |doc| {
            for (i, img) in pages.iter().enumerate() {
                kurisupdf::pdfedit::insert_image_page(doc, at + i, img)?;
            }
            Ok((
                format!("已用 {n} 张图片在第 {} 页后新建页面", at),
                PageChange::Insert { at, n },
            ))
        });
        if at < self.page_count {
            self.goto_page(at);
        }
    }

    pub(crate) fn insert_pages_from_pdf(&mut self, ctx: &egui::Context) {
        let Some(src_path) = rfd::FileDialog::new()
            .add_filter("PDF 文档", &["pdf"])
            .set_title("选择要插入的 PDF")
            .pick_file()
        else {
            return;
        };
        let src = match kurisupdf::pdfedit::load(&src_path) {
            Ok(d) => d,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        let at = self.page_index + 1;
        self.apply_page_edit(ctx, move |doc| {
            let n = kurisupdf::pdfedit::insert_pages_from(doc, at, &src, None)?;
            Ok((
                format!(
                    "已插入 {n} 页（来自 {}）",
                    src_path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                ),
                PageChange::Insert { at, n },
            ))
        });
    }

    pub(crate) fn delete_current_page(&mut self, ctx: &egui::Context) {
        let at = self.page_index;
        self.apply_page_edit(ctx, move |doc| {
            kurisupdf::pdfedit::delete_page(doc, at)?;
            Ok((
                format!("已删除第 {} 页", at + 1),
                PageChange::Delete { at },
            ))
        });
        self.page_index = self.page_index.min(self.page_count.saturating_sub(1));
    }

    pub(crate) fn rotate_current_page(&mut self, ctx: &egui::Context) {
        let at = self.page_index;
        self.apply_page_edit(ctx, move |doc| {
            let deg = kurisupdf::pdfedit::rotate_page(doc, at, 90)?;
            Ok((
                format!("第 {} 页已旋转到 {deg}°", at + 1),
                PageChange::Rotate { page: at },
            ))
        });
    }

    /// 文件 →「另存为加密 PDF」对话框（当前打开文档）。
    pub(crate) fn save_as_encrypted_dialog(&mut self) {
        if let Some(path) = self.doc_path.clone() {
            self.pwd_dialog = Some(crate::PwdDialog {
                path,
                text: String::new(),
                message: "给另存出来的 PDF 设一个打开密码".to_string(),
                mode: crate::PwdMode::NewPassword,
                batch: None,
            });
        } else {
            self.toast("先打开一个 PDF");
        }
    }

    /// 另存为一份加密 PDF（用内存里的工作副本，所以未保存的页面改动也会带上）。
    pub(crate) fn save_as_encrypted(&mut self, src: &std::path::Path, password: &str) {
        if password.is_empty() {
            self.toast("密码不能为空");
            return;
        }
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "document".into());
        let Some(dst) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}-encrypted.pdf"))
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        if self.forms_dirty {
            if let Err(e) = self.flush_forms_to_working() {
                self.toast(format!("保存表单失败：{e}"));
                return;
            }
        }
        let res = match &self.working {
            Some(w) => kurisupdf::pdfcrypt::save_encrypted(&w.doc, &dst, password),
            None => match kurisupdf::pdfedit::load_with_password(src, self.password.as_deref()) {
                Ok(doc) => kurisupdf::pdfcrypt::save_encrypted(&doc, &dst, password),
                Err(e) => Err(e),
            },
        };
        match res {
            Ok(_) => self.toast(format!(
                "已另存为加密 PDF（默认允许打印、复制、批注、填表）→ {}",
                dst.file_name().unwrap_or_default().to_string_lossy()
            )),
            Err(e) => self.toast(e),
        }
    }

    /// 插入图片：读进 <pdf>.kurisu-assets，在视口中心放一张，缩放/拖动跟其它标注一样。
    pub(crate) fn insert_image(&mut self, ctx: &egui::Context) {
        let Some(pdf) = self.doc_path.clone() else {
            self.toast("先打开一份 PDF");
            return;
        };
        let Some(src) = rfd::FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg", "bmp", "webp", "gif"])
            .pick_file()
        else {
            return;
        };
        let bytes = match std::fs::read(&src) {
            Ok(b) => b,
            Err(e) => {
                self.toast(format!("读不了这张图：{e}"));
                return;
            }
        };
        let hash = match kurisupdf::assets::store(&pdf, &bytes) {
            Ok(h) => h,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        let Some((iw, ih, _)) = kurisupdf::assets::load_rgba(&pdf, &hash) else {
            self.toast("图片存进去了但读不回来");
            return;
        };
        if iw == 0 || ih == 0 {
            self.toast("这张图是空的");
            return;
        }
        let page = self.page_index;
        let page_w = self
            .page_dims
            .get(page)
            .map(|d| d.0)
            .filter(|w| *w > 1.0)
            .unwrap_or(595.0);
        let (w, h) = if page_w > 1.0 {
            let w = page_w * 0.33;
            (w, w * ih as f32 / iw as f32)
        } else {
            (200.0, 200.0)
        };
        let center = self
            .screen_to_pdf(page, self.last_viewport.center(), self.last_viewport)
            .map(|p| (p.x, p.y))
            .unwrap_or((page_w * 0.5, 300.0));
        let a = Pt::new(center.0 - w * 0.5, center.1 - h * 0.5);
        let b = Pt::new(center.0 + w * 0.5, center.1 + h * 0.5);
        // 新插入图片默认正片叠底（图章/线稿乘上去才不盖住底图线条），用户可改。
        let mut style = self.annot.style.clone();
        style.blend = BlendMode::Multiply;
        style.fill = None;
        style.stroke = [200, 60, 60];
        self.annot.push_undo();
        let id = self.annot.add(page, Shape::Image { asset: hash, a, b }, style);
        self.annot.select_only(id);
        self.sync_image_textures(ctx);
        self.toast("图片已插入（拖动角点缩放；属性栏「更多」里可改叠加方式）");
    }

    /// 导入一个符号文件到图库，并拷进程序目录的 `symbols/`。
    pub(crate) fn import_symbol_file(&mut self) {
        let Some(src) = rfd::FileDialog::new()
            .add_filter("图库符号", &["json"])
            .pick_file()
        else {
            return;
        };
        match self.symbols.import_file(&src) {
            Ok(0) => self.toast("这个文件里的符号 id 都已经存在了"),
            Ok(n) => {
                // 拷一份到 symbols/：不然关了程序就没了（库是启动时从目录读的）
                if let Some(dir) = kurisupdf::symbols::SymbolLibrary::dir_near_exe() {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Some(name) = src.file_name() {
                        let _ = std::fs::copy(&src, dir.join(name));
                    }
                }
                self.toast(format!("已导入 {n} 个符号"));
            }
            Err(e) => self.toast(e),
        }
    }

    /// 「替换底图…」：选一份新的 PDF 当底图，标注留在原地。
    pub(crate) fn replace_base_dialog(&mut self, ctx: &egui::Context) {
        let dir = self
            .doc_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        let Some(path) = rfd::FileDialog::new()
            .set_directory(&dir)
            .add_filter("PDF", &["pdf"])
            .pick_file()
        else {
            return;
        };
        self.replace_base(&path, ctx);
    }

    /// 底图转灰度：颜色写进新 PDF，只处理底图、不动标注（标注是分开存的外观流）。
    /// 把当前文档（含未保存页面改动 + 我的标注）写到 `dst`；`gray` 为真时底图真正转灰阶。
    fn write_current_copy(&mut self, dst: &std::path::Path, gray: bool) -> Result<String, String> {
        let original = self.doc_path.clone();
        if let Some(o) = &original {
            if dst == o {
                return Err(String::from("不能覆盖正在打开的这份文件，换个名字"));
            }
        }
        let inherited = self
            .doc_path
            .as_deref()
            .and_then(kurisupdf::pdfcrypt::read_encryption_info);
        let hidden = self.annot.export_hidden_pdf();
        // 除自己的标注外，PDF 自带的可规范化标注也要写进新文件（旧乱码/红底会被修正）
        let has_normalized = hidden != self.annot.hidden_pdf;
        let mine: Vec<_> = self
            .annot
            .items
            .iter()
            .filter(|a| !a.from_pdf)
            .cloned()
            .collect();
        let name = dst
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let pw = self.password.clone();
        let keep_encrypted = pw.as_deref().is_some_and(|p| !p.is_empty());
        let mut staging: Option<std::path::PathBuf> = None;
        let src = if let Some(orig) = original {
            // 文件文档：有未保存的页面改动就先落一份临时明文，保证写出的副本带最新内容
            if let Some(w) = &self.working {
                if w.dirty {
                    let tmp = std::env::temp_dir().join(format!(
                        "kurisupdf-copy-{}-{}.pdf",
                        std::process::id(),
                        temp_stamp()
                    ));
                    let mut copy = w.doc.clone();
                    match copy.save(&tmp) {
                        Ok(_) => {
                            staging = Some(tmp.clone());
                            tmp
                        }
                        Err(_) => orig,
                    }
                } else {
                    orig
                }
            } else {
                orig
            }
        } else {
            // 纯内存文档：把当前内存 PDF 序列化
            let mut bytes = Vec::new();
            if let Some(w) = &self.working {
                let mut copy = w.doc.clone();
                copy.save_to(&mut bytes)
                    .map_err(|e| format!("生成 PDF 失败：{e}"))?;
            } else if let Some(b) = &self.doc_bytes {
                bytes = b.clone();
            } else {
                return Err(String::from("先打开一个 PDF"));
            }
            if mine.is_empty() && !keep_encrypted && !gray {
                std::fs::write(dst, &bytes).map_err(|e| format!("另存为失败：{e}"))?;
                return Ok(format!("已另存为 {name}"));
            }
            let tmp = std::env::temp_dir().join(format!(
                "kurisupdf-save-{}-{}.pdf",
                std::process::id(),
                temp_stamp()
            ));
            std::fs::write(&tmp, &bytes).map_err(|e| format!("生成临时文件失败：{e}"))?;
            staging = Some(tmp.clone());
            tmp
        };
        let res = if mine.is_empty() && !has_normalized && !keep_encrypted {
            if gray {
                match kurisupdf::graypdf::gray_file(&src, dst, pw.as_deref()) {
                    Ok(report) => Ok(format!("已生成灰度图纸：{name}（{}）", report.summary())),
                    Err(e) => Err(format!("转灰度失败：{e}")),
                }
            } else {
                match std::fs::copy(&src, dst) {
                    Ok(_) => Ok(format!("已另存为 {name}")),
                    Err(e) => Err(format!("另存为失败：{e}")),
                }
            }
        } else {
            match kurisupdf::pdfwrite::write_annotations_opts(
                &src,
                dst,
                &self.annot.items,
                &hidden,
                pw.as_deref(),
                pw.as_deref(),
                &self.symbols,
                &self.annot.seq,
                inherited,
                gray,
            ) {
                Ok(r) => {
                    let mut msg = format!("已另存为 {name}（含 {} 个标注", r.written);
                    if keep_encrypted {
                        msg.push_str("，保留原密码与权限");
                    }
                    if gray {
                        msg.push_str("，底图已转灰度");
                    }
                    msg.push('）');
                    Ok(msg)
                }
                Err(e) => Err(format!("另存为失败：{e}")),
            }
        };
        if let Some(tmp) = staging {
            let _ = std::fs::remove_file(tmp);
        }
        res
    }

    /// 文件 →「底图转灰度（另存新文件）…」：当前文档连同标注一起生成为灰度图纸并打开。
    pub(crate) fn gray_base_to_file(&mut self, ctx: &egui::Context) {
        let Some(src) = self.doc_path.clone() else {
            self.toast("先打开一份 PDF");
            return;
        };
        if self.forms_dirty {
            if let Err(e) = self.flush_forms_to_working() {
                self.toast(format!("保存表单失败：{e}"));
                return;
            }
        }
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("图纸");
        let name = format!("{stem}-灰度.pdf");
        let dir = src.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let Some(dst) = rfd::FileDialog::new()
            .set_directory(&dir)
            .set_file_name(&name)
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        match self.write_current_copy(&dst, true) {
            Ok(msg) => {
                self.toast(msg);
                self.status = format!("灰度版 → {}", dst.display());
                self.open_in_tab(&dst, ctx);
            }
            Err(e) => self.toast(e),
        }
    }

    /// 打印：弹系统打印对话框，逐页渲染输出到打印机；打印期间界面可继续操作。
    pub(crate) fn print_current(&mut self) {
        let Some(path) = self.doc_path.clone() else {
            self.toast("先打开一个 PDF");
            return;
        };
        let Some(pdfium) = self.pdfium else {
            self.toast("PDFium 未加载");
            return;
        };
        let Some(hdc) = choose_printer() else {
            return;
        };
        let pw = self.password.clone();
        std::thread::Builder::new()
            .name("print-pdf".into())
            .spawn(move || {
                let res = print_pdf(pdfium, &path, pw.as_deref(), hdc);
                match res {
                    Ok(msg) => eprintln!("打印：{msg}"),
                    Err(e) => eprintln!("打印失败：{e}"),
                }
                let _ = hdc;
            })
            .ok();
    }

    /// 另存为：把当前 PDF（含我的标注）写到新文件；开了底图灰显时底图写成灰度。
    pub(crate) fn save_as_with_annots(&mut self) {
        if self.doc_path.is_none() && self.doc_bytes.is_none() {
            self.toast("先打开一个 PDF");
            return;
        }
        if self.forms_dirty {
            if let Err(e) = self.flush_forms_to_working() {
                self.toast(format!("保存表单失败：{e}"));
                return;
            }
        }
        let mem_doc = self.doc_path.is_none();
        let src = self.doc_path.clone();
        let untitled = src.as_deref().map(is_untitled_temp).unwrap_or(false);
        let stem = if mem_doc {
            self.tabs
                .get(self.active_tab)
                .map(|t| t.title.trim_end_matches(".pdf").to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| String::from("图片图纸"))
        } else {
            src.as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| String::from("document"))
        };
        let default_name = if untitled || mem_doc {
            format!("{stem}.pdf")
        } else {
            format!("{stem}-copy.pdf")
        };
        let Some(dst) = rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        if src.as_deref() == Some(dst.as_path()) {
            self.toast("这就是原文件，请换个名字");
            return;
        }
        match self.write_current_copy(&dst, self.gray_base) {
            Ok(msg) => {
                if untitled || mem_doc {
                    // 纯内存/未命名文档第一次另存后，把当前标签切到这个真实文件
                    self.doc_path = Some(dst.clone());
                    self.doc_bytes = None;
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.path = Some(dst.clone());
                        tab.title = Self::tab_title(&dst);
                    }
                    self.working = None;
                    self.view_pdf_path = Some(dst.clone());
                    let view_src = self.region_src();
                    self.renderer.set_src(view_src.clone(), self.doc_gen);
                    self.region_renderer.set_src(view_src.clone());
                    self.loupe_renderer.set_src(view_src);
                    if let Some(old) = src {
                        remove_untitled_temp(&old);
                    }
                }
                self.toast(msg);
            }
            Err(e) => self.toast(e),
        }
    }

    /// 导出为图片：每页一张 PNG（2 倍分辨率）。
    pub(crate) fn export_images(&mut self) {
        let Some(path) = self.doc_path.clone() else {
            self.toast("先打开一个 PDF");
            return;
        };
        let Some(dir) = rfd::FileDialog::new()
            .set_title("选择导出目录")
            .pick_folder()
        else {
            return;
        };
        let Some(pdfium) = self.pdfium else {
            self.toast("PDFium 未加载");
            return;
        };
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "page".into());
        let pwd = self.password.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.export_rx = Some(rx);
        self.toast("正在导出图片…");
        std::thread::Builder::new()
            .name("export-png".into())
            .spawn(move || {
                let res: Result<String, String> = (|| {
                    let doc = {
                        let _guard = pdfguard::lock();
                        pdfium
                            .load_pdf_from_file(&path, pwd.as_deref())
                            .map_err(|e| format!("导出失败：{e}"))?
                    };
                    let n = {
                        let _guard = pdfguard::lock();
                        doc.pages().len()
                    };
                    let mut ok = 0usize;
                    for i in 0..n {
                        // 每页单独拿锁：导出期间用户仍然能缩放/翻页/拖新文件
                        let img = {
                            let _guard = pdfguard::lock();
                            let Ok(page) = doc.pages().get(i) else { continue };
                            let width = (page.width().value * 2.0).round().max(16.0) as i32;
                            let cfg = PdfRenderConfig::new().set_target_width(width);
                            page.render_with_config(&cfg)
                                .ok()
                                .and_then(|b| b.as_image().ok())
                        };
                        let Some(img) = img else { continue };
                        let out = dir.join(format!("{stem}-{:03}.png", i + 1));
                        if img.save(&out).is_ok() {
                            ok += 1;
                        }
                    }
                    {
                        let _guard = pdfguard::lock();
                        drop(doc);
                    }
                    if ok == 0 {
                        Err("导出失败：没有生成任何图片".to_owned())
                    } else {
                        Ok(format!("已导出 {ok} 张 PNG → {}", dir.display()))
                    }
                })();
                let _ = tx.send(res);
            })
            .ok();
    }

    /// 解析页码范围："1-3,5,8-10" ；空串表示全部。
    pub(crate) fn parse_page_range(text: &str, total: usize) -> Result<Vec<u32>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok((1..=total as u32).collect());
        }
        let mut out = Vec::new();
        for part in text.split([',', '，', ' ']).filter(|p| !p.trim().is_empty()) {
            let part = part.trim();
            if let Some((a, b)) = part.split_once('-') {
                let a: usize = a.trim().parse().map_err(|_| format!("看不懂：{part}"))?;
                let b: usize = b.trim().parse().map_err(|_| format!("看不懂：{part}"))?;
                if a == 0 || b < a || b > total {
                    return Err(format!("页码越界：{part}（共 {total} 页）"));
                }
                out.extend(a as u32..=b as u32);
            } else {
                let p: usize = part.parse().map_err(|_| format!("看不懂：{part}"))?;
                if p == 0 || p > total {
                    return Err(format!("页码越界：{part}（共 {total} 页）"));
                }
                out.push(p as u32);
            }
        }
        out.sort_unstable();
        out.dedup();
        if out.is_empty() {
            return Err("没有选中任何页".into());
        }
        Ok(out)
    }

    pub(crate) fn extract_pages_to(&mut self, pages: &[u32]) {
        let Some(src_path) = self.doc_path.clone() else {
            self.toast("先打开一个 PDF");
            return;
        };
        let src = match kurisupdf::pdfedit::load_with_password(&src_path, self.password.as_deref()) {
            Ok(d) => d,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        let stem = src_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "pages".into());
        let Some(dst) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}-提取.pdf"))
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        match kurisupdf::pdfedit::extract(&src, pages) {
            Ok(mut doc) => match kurisupdf::pdfedit::save(&mut doc, &dst) {
                Ok(_) => self.toast(format!(
                    "已提取 {} 页 → {}",
                    pages.len(),
                    dst.file_name().unwrap_or_default().to_string_lossy()
                )),
                Err(e) => self.toast(e),
            },
            Err(e) => self.toast(e),
        }
    }

    /// 把当前 PDF 按每 N 页拆成多个文件。
    pub(crate) fn split_pages(&mut self, per_file: usize) {
        let Some(src_path) = self.doc_path.clone() else {
            self.toast("先打开一个 PDF");
            return;
        };
        let src = match kurisupdf::pdfedit::load_with_password(&src_path, self.password.as_deref()) {
            Ok(d) => d,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        let Some(dir) = rfd::FileDialog::new()
            .set_title("选择拆分后的保存目录")
            .pick_folder()
        else {
            return;
        };
        let name = src_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "split.pdf".into());
        match kurisupdf::pdfedit::split_to_files(&src, &name, &dir, per_file) {
            Ok(files) => self.toast(format!("已拆成 {} 个文件 → {}", files.len(), dir.display())),
            Err(e) => self.toast(e),
        }
    }

    /// 把第 from 页移动到第 to 页（兼容旧调用）。
    #[allow(dead_code)]
    pub(crate) fn move_page(&mut self, from: usize, to: usize, ctx: &egui::Context) {
        if from == to || from >= self.page_count || to >= self.page_count {
            return;
        }
        let mut order: Vec<usize> = (0..self.page_count).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        self.reorder_pages(order, to, ctx);
    }

    /// 按新的页序重排（缩略图多选拖曳）。`order[new_pos] = old_page`。
    pub(crate) fn reorder_pages(
        &mut self,
        order: Vec<usize>,
        focus_new: usize,
        ctx: &egui::Context,
    ) {
        if order.len() != self.page_count {
            return;
        }
        let mut seen = vec![false; order.len()];
        for &p in &order {
            if p >= order.len() || seen[p] {
                return;
            }
            seen[p] = true;
        }
        if order.iter().enumerate().all(|(i, &p)| i == p) {
            return;
        }
        let new_order = order.clone();
        self.page_index = focus_new.min(self.page_count.saturating_sub(1));
        self.offset = egui::Vec2::ZERO;
        self.apply_page_edit(ctx, move |doc| {
            kurisupdf::pdfedit::reorder_pages(doc, &new_order)?;
            let msg = if new_order.len() == 1 {
                String::from("已调整页面顺序")
            } else {
                format!("已调整页面顺序（共 {} 页）", new_order.len())
            };
            Ok((msg, PageChange::Reorder { new_order }))
        });
    }

    /// 删除多页（缩略图多选删除）；至少保留一页。
    pub(crate) fn delete_pages(&mut self, pages: &[usize], ctx: &egui::Context) {
        let mut pages: Vec<usize> = pages
            .iter()
            .copied()
            .filter(|&p| p < self.page_count)
            .collect();
        pages.sort_unstable();
        pages.dedup();
        if pages.is_empty() {
            return;
        }
        if pages.len() >= self.page_count {
            self.toast("至少要保留一页");
            return;
        }
        // 删除后当前页落在原位置前最近的一页
        let cur = self.page_index;
        let removed_before_cur = pages.iter().filter(|&&p| p < cur).count();
        // 当前页被删时落到它后面的第一张保留页（没有就落到最后一张）
        let remaining = self.page_count - pages.len();
        let new_cur = (cur - removed_before_cur).min(remaining.saturating_sub(1));
        self.page_index = new_cur;
        self.offset = egui::Vec2::ZERO;
        let del = pages.clone();
        self.apply_page_edit(ctx, move |doc| {
            kurisupdf::pdfedit::delete_pages(doc, &del)?;
            let label = if del.len() <= 4 {
                del.iter()
                    .map(|p| format!("{}", p + 1))
                    .collect::<Vec<_>>()
                    .join("、")
            } else {
                format!("{} 页", del.len())
            };
            Ok((
                format!("已删除第 {} 页", label),
                PageChange::DeleteMany { pages: del },
            ))
        });
    }


    /// 合并多个 PDF：选文件 → 另存 → 后台合并。
    pub(crate) fn merge_pdfs_dialog(&mut self) {
        let Some(files) = rfd::FileDialog::new()
            .set_title("选择要合并的 PDF（按选择顺序追加）")
            .add_filter("PDF 文档", &["pdf"])
            .pick_files()
        else {
            return;
        };
        if files.len() < 2 {
            self.toast("至少选两个 PDF 才能合并");
            return;
        }
        let Some(dst) = rfd::FileDialog::new()
            .set_title("合并结果另存为")
            .set_file_name("merged.pdf")
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        if files.iter().any(|f| f == &dst) {
            self.toast("输出文件不能覆盖输入文件，换一个名字");
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.export_rx = Some(rx);
        let n = files.len();
        self.toast(format!("正在合并 {n} 个 PDF…"));
        std::thread::Builder::new()
            .name("merge-pdf".into())
            .spawn(move || {
                let res: Result<String, String> = (|| {
                    let mut doc = kurisupdf::pdfedit::merge_files(&files)?;
                    kurisupdf::pdfedit::save(&mut doc, &dst)?;
                    Ok(format!("已合并 {n} 个文件 → {}", dst.display()))
                })();
                let _ = tx.send(res);
            })
            .ok();
    }

    /// 批量导出图片：优先处理当前打开的 PDF；没有打开文档时才多选其它 PDF。
    pub(crate) fn batch_export_images_dialog(&mut self) {
        if self.doc_path.is_some() {
            // 与「导出为图片」共用同一路径：直接导出当前打开文件的每一页
            self.export_images();
            return;
        }
        let Some(files) = rfd::FileDialog::new()
            .set_title("选择要批量导出图片的 PDF")
            .add_filter("PDF 文档", &["pdf"])
            .pick_files()
        else {
            return;
        };
        if files.is_empty() {
            return;
        }
        let Some(dir) = rfd::FileDialog::new()
            .set_title("选择导出目录")
            .pick_folder()
        else {
            return;
        };
        let Some(pdfium) = self.pdfium else {
            self.toast("PDFium 未加载");
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.export_rx = Some(rx);
        let total_files = files.len();
        self.toast(format!("正在批量导出 {total_files} 个文件的图片…"));
        std::thread::Builder::new()
            .name("batch-png".into())
            .spawn(move || {
                let res: Result<String, String> = (|| {
                    let mut ok = 0usize;
                    let mut ok_files = 0usize;
                    let mut failed: Vec<String> = Vec::new();
                    for (fi, path) in files.iter().enumerate() {
                        let stem = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| format!("file{}", fi + 1));
                        let doc = match {
                            let _guard = pdfguard::lock();
                            pdfium.load_pdf_from_file(path, None)
                        } {
                            Ok(d) => d,
                            Err(_) => {
                                failed.push(format!("{}（打不开）", stem));
                                continue;
                            }
                        };
                        let n = {
                            let _guard = pdfguard::lock();
                            doc.pages().len() as usize
                        };
                        let mut file_ok = 0usize;
                        for i in 0..n {
                            let img = {
                                let _guard = pdfguard::lock();
                                match doc.pages().get(i as i32) {
                                    Ok(page) => {
                                        let width = (page.width().value * 2.0).round().max(16.0) as i32;
                                        let cfg = PdfRenderConfig::new().set_target_width(width);
                                        page.render_with_config(&cfg)
                                            .ok()
                                            .and_then(|b| b.as_image().ok())
                                    }
                                    Err(_) => None,
                                }
                            };
                            let Some(img) = img else { continue };
                            let out = dir.join(format!("{}-{}-{:03}.png", fi + 1, stem, i + 1));
                            if img.save(&out).is_ok() {
                                ok += 1;
                                file_ok += 1;
                            }
                        }
                        {
                            let _guard = pdfguard::lock();
                            drop(doc);
                        }
                        if file_ok > 0 {
                            ok_files += 1;
                        } else {
                            failed.push(format!("{stem}（没有出图）"));
                        }
                    }
                    if ok == 0 {
                        Err("批量导出失败：没有生成任何图片".to_owned())
                    } else {
                        let extra = if failed.is_empty() {
                            String::new()
                        } else {
                            format!("；跳过 {}", failed.join("、"))
                        };
                        Ok(format!(
                            "已导出 {ok} 张 PNG（{ok_files}/{total_files} 个文件）→ {}{extra}",
                            dir.display()
                        ))
                    }
                })();
                let _ = tx.send(res);
            })
            .ok();
    }

    /// 批量写回标注：优先处理当前打开的 PDF（用当前标注）；没有打开文档时才多选其它 PDF。
    pub(crate) fn batch_writeback_dialog(&mut self) {
        if self.doc_path.is_some() {
            // 当前文档用内存里的标注直接写回，不依赖磁盘上可能还没落盘的侧车
            self.write_back_pdf();
            return;
        }
        let Some(files) = rfd::FileDialog::new()
            .set_title("选择要批量写回标注的 PDF")
            .add_filter("PDF 文档", &["pdf"])
            .pick_files()
        else {
            return;
        };
        if files.is_empty() {
            return;
        }
        let Some(dir) = rfd::FileDialog::new()
            .set_title("写好的 PDF 存到哪个目录")
            .pick_folder()
        else {
            return;
        };
        let symbols = self.symbols.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.export_rx = Some(rx);
        let total = files.len();
        self.toast(format!("正在批量写回 {total} 个文件的标注…"));
        std::thread::Builder::new()
            .name("batch-writeback".into())
            .spawn(move || {
                let res: Result<String, String> = (|| {
                    let mut written_files = 0usize;
                    let mut written_annots = 0usize;
                    let mut skipped: Vec<String> = Vec::new();
                    for path in &files {
                        let stem = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "file".into());
                        let proj = path.with_file_name(format!("{stem}.kurisu.json"));
                        let legacy = path.with_file_name(format!("{stem}.scrib.json"));
                        let sidecar = if proj.exists() {
                            proj
                        } else if legacy.exists() {
                            legacy
                        } else {
                            skipped.push(format!("{stem}（没有标注文件）"));
                            continue;
                        };
                        let Ok(store) = kurisupdf::annotations::AnnotStore::load_project(&sidecar)
                        else {
                            skipped.push(format!("{stem}（标注文件读不了）"));
                            continue;
                        };
                        if store.items.iter().all(|a| a.from_pdf || !a.visible) {
                            skipped.push(format!("{stem}（没有可写回的标注）"));
                            continue;
                        }
                        let hidden = store.export_hidden_pdf();
                        let dst = dir.join(format!("{stem}-annotated.pdf"));
                        match kurisupdf::pdfwrite::write_annotations(
                            path,
                            &dst,
                            &store.items,
                            &hidden,
                            None,
                            None,
                            &symbols,
                            &store.seq,
                        ) {
                            Ok(r) => {
                                written_files += 1;
                                written_annots += r.written;
                            }
                            Err(e) => skipped.push(format!("{stem}（{e}）")),
                        }
                    }
                    if written_files == 0 {
                        let why = if skipped.is_empty() {
                            String::new()
                        } else {
                            format!("：{}", skipped.join("、"))
                        };
                        Err(format!("批量写回没有产出{why}"))
                    } else {
                        let extra = if skipped.is_empty() {
                            String::new()
                        } else {
                            format!("；跳过 {}", skipped.join("、"))
                        };
                        Ok(format!(
                            "已写回 {written_annots} 个标注（{written_files}/{total} 个文件）→ {}{extra}",
                            dir.display()
                        ))
                    }
                })();
                let _ = tx.send(res);
            })
            .ok();
    }

    /// 批量加密：后台逐文件另存 `<名字>-encrypted.pdf`。
    pub(crate) fn batch_encrypt_start(
        &mut self,
        files: Vec<std::path::PathBuf>,
        dir: std::path::PathBuf,
        password: String,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.export_rx = Some(rx);
        let total = files.len();
        self.toast(format!("正在加密 {total} 个文件…"));
        std::thread::Builder::new()
            .name("batch-encrypt".into())
            .spawn(move || {
                let res: Result<String, String> = (|| {
                    let mut ok = 0usize;
                    let mut skipped: Vec<String> = Vec::new();
                    for path in &files {
                        let stem = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "file".into());
                        let dst = dir.join(format!("{stem}-encrypted.pdf"));
                        match kurisupdf::pdfedit::load_with_password(path, None) {
                            Ok(doc) => match kurisupdf::pdfcrypt::save_encrypted(&doc, &dst, &password) {
                                Ok(()) => ok += 1,
                                Err(e) => skipped.push(format!("{stem}（{e}）")),
                            },
                            Err(_) => skipped.push(format!("{stem}（打不开或本身已加密）")),
                        }
                    }
                    if ok == 0 {
                        let why = if skipped.is_empty() {
                            String::new()
                        } else {
                            format!("：{}", skipped.join("、"))
                        };
                        Err(format!("批量加密没有产出{why}"))
                    } else {
                        let extra = if skipped.is_empty() {
                            String::new()
                        } else {
                            format!("；跳过 {}", skipped.join("、"))
                        };
                        Ok(format!("已加密 {ok}/{total} 个文件 → {}{extra}", dir.display()))
                    }
                })();
                let _ = tx.send(res);
            })
            .ok();
    }


    pub(crate) fn export_csv(&mut self) {
        let csv = kurisupdf::annotations::measure_csv(
            &self.annot.items,
            &self.annot.scale,
            self.annot.measure_unit,
            self.annot.style.decimals,
        );
        if csv.lines().count() <= 1 {
            self.toast("没有可导出的测量结果（先画测长/测面/角度/半径/坐标）");
            return;
        }
        let name = self
            .doc_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| format!("{}-测量.csv", s.to_string_lossy()))
            .unwrap_or_else(|| "测量.csv".to_string());
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&name)
            .add_filter("CSV", &["csv"])
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, csv) {
            Ok(_) => self.toast(format!("已导出：{}", path.display())),
            Err(e) => self.toast(format!("导出失败：{e}")),
        }
    }

    /// 导出标注清单 CSV（整改单）：序号 / 图上编号 / 页 / 类型 / 坐标 / 测量值 / 说明。
    pub(crate) fn export_annot_list_csv(&mut self) {
        let csv = kurisupdf::annotations::annot_list_csv(
            &self.annot.items,
            &self.annot.scale,
            self.annot.measure_unit,
            self.annot.style.decimals,
            &self.annot.seq,
        );
        if csv.lines().count() <= 1 {
            self.toast("还没有可导出的标注");
            return;
        }
        let name = self
            .doc_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| format!("{}-标注清单.csv", s.to_string_lossy()))
            .unwrap_or_else(|| "标注清单.csv".to_string());
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&name)
            .add_filter("CSV", &["csv"])
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, csv) {
            Ok(_) => self.toast(format!("已导出：{}", path.display())),
            Err(e) => self.toast(format!("导出失败：{e}")),
        }
    }

    /// 导出诊断报告（设置面板里那个按钮）。
    pub(crate) fn export_diagnostic(&mut self, pixels_per_point: f32) {
        let report = console::diagnostic_report(pixels_per_point);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&format!("kurisupdf-诊断-{stamp}.txt"))
            .add_filter("文本", &["txt"])
            .save_file()
        {
            match std::fs::write(&path, report) {
                Ok(_) => self.toast(format!("诊断报告已导出：{}", path.display())),
                Err(e) => self.toast(format!("导出失败：{e}")),
            }
        }
    }

    /// 右侧标注列表：显示/锁定/跳转。
    pub(crate) fn annot_list_panel(&mut self, ui: &mut egui::Ui) {
        if !self.show_annot_list || self.doc.is_none() {
            return;
        }
        egui::Panel::right("annot_list")
            .resizable(true)
            .default_size(240.0)
            .size_range(180.0..=380.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("标注");
                    ui.label(
                        egui::RichText::new(format!("{} 个", self.annot.items.len()))
                            .small()
                            .weak(),
                    );
                });
                // 图层顺序与列表一致：上面 = 压在上面，第一条最上层。
                let mut layer: Option<LayerMove> = None;
                ui.horizontal(|ui| {
                    let can = self.annot.selected.is_some();
                    for (dir, text, tip) in [
                        (LayerMove::Front, "置顶", "把选中的提到最上层"),
                        (LayerMove::Forward, "上移", "选中项往上叠一层  Ctrl+]"),
                        (LayerMove::Backward, "下移", "选中项往下叠一层  Ctrl+["),
                        (LayerMove::Back, "置底", "把选中的压到最下层"),
                    ] {
                        if ui
                            .add_enabled(can, egui::Button::new(text).small())
                            .on_hover_text(tip)
                            .clicked()
                        {
                            layer = Some(dir);
                        }
                    }
                });
                ui.separator();

                let mut jump: Option<(usize, u64)> = None;
                let mut set_visible: Option<(u64, bool)> = None;
                let mut set_locked: Option<(u64, bool)> = None;
                let scale = self.annot.scale.clone();
                let unit = self.annot.measure_unit;
                let decimals = self.annot.style.decimals;
                let selected = self.annot.selected;

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for a in self.annot.items.iter().rev() {
                        ui.horizontal(|ui| {
                            let mut vis = a.visible;
                            if ui
                                .add(egui::Checkbox::without_text(&mut vis))
                                .on_hover_text("显示 / 隐藏")
                                .changed()
                            {
                                set_visible = Some((a.id, vis));
                            }
                            let mut lk = a.locked;
                            if ui
                                .add(egui::Checkbox::without_text(&mut lk))
                                .on_hover_text("锁定后不可选中/编辑")
                                .changed()
                            {
                                set_locked = Some((a.id, lk));
                            }
                            let kind = shape_kind_label(&a.shape);
                            let mut extra = String::new();
                            if let Some(v) = kurisupdf::annotations::shape_length_pt(&a.shape) {
                                if let Some(area) =
                                    kurisupdf::annotations::shape_area_pt2(&a.shape)
                                {
                                    if matches!(
                                        a.shape,
                                        Shape::MeasureArea { .. } | Shape::Polygon { .. }
                                    ) {
                                        extra = format!(
                                            " {}²",
                                            fmt_value(
                                                pt2_to_units(scale.mm_per_pt, unit, area),
                                                decimals,
                                                unit
                                            )
                                        );
                                    } else {
                                        extra = format!(
                                            " {}",
                                            fmt_value(
                                                pt_to_units(scale.mm_per_pt, unit, v),
                                                decimals,
                                                unit
                                            )
                                        );
                                    }
                                }
                            }
                            let label = format!("P{} {kind}{extra}", a.page + 1);
                            if ui
                                .selectable_label(selected == Some(a.id), label)
                                .clicked()
                            {
                                jump = Some((a.page, a.id));
                            }
                        });
                    }
                });

                if let Some((page, id)) = jump {
                    let style = self.annot.get(id).map(|a| a.style.clone());
                    self.annot.selected = Some(id);
                    if let Some(st) = style {
                        self.annot.style = st;
                    }
                    if self.page_index != page {
                        self.goto_page(page);
                    }
                }
                if let Some((id, v)) = set_visible {
                    if let Some(a) = self.annot.items.iter_mut().find(|a| a.id == id) {
                        a.visible = v;
                    }
                    self.annot.touch();
                    self.mark_annotations_dirty();
                }
                if let Some((id, l)) = set_locked {
                    if let Some(a) = self.annot.items.iter_mut().find(|a| a.id == id) {
                        a.locked = l;
                    }
                    self.annot.touch();
                    self.mark_annotations_dirty();
                }
                if let Some(dir) = layer {
                    self.move_layer(dir);
                }
            });
    }

    /// 把标注写回 PDF（另存为新文件，绝不覆盖源文件）。
    pub(crate) fn write_back_pdf(&mut self) {
        let Some(src) = self.doc_path.clone() else {
            self.toast("先打开一个 PDF");
            return;
        };
        let hidden = self.annot.export_hidden_pdf();
        let has_own = self.annot.items.iter().any(|a| a.visible && !a.from_pdf);
        if !has_own && hidden.is_empty() {
            self.toast("还没有自己的标注，没什么可写回的");
            return;
        }
        let default_name = format!(
            "{}-annotated.pdf",
            src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
        );
        let Some(dst) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        // 不允许覆盖源文件（写坏了原件找不回来）
        if dst == src {
            self.toast("请不要覆盖原始 PDF，另存一个新文件名");
            return;
        }
        match kurisupdf::pdfwrite::write_annotations_opts(
                &src,
                &dst,
                &self.annot.items,
                &hidden,
                self.password.as_deref(),
                self.password.as_deref(), // 写回产物保持加密语义
                &self.symbols,
                &self.annot.seq,
                None,
                self.gray_base,
            ) {
            Ok(r) => self.toast(format!(
                "已写回 {} 个标注{} → {}{}",
                r.written,
                if r.skipped > 0 {
                    format!("（{} 个形状不支持，已跳过）", r.skipped)
                } else {
                    String::new()
                },
                dst.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                if self.gray_base { "（底图已转灰度）" } else { "" }
            )),
            Err(e) => self.toast(format!("写回失败：{e}")),
        }
    }

    /// 开始一次可撤销的改动：压栈 + 标记待保存。
    /// 给当前选中的文字加高亮 / 删除线（用"选字模式"拖选出来的范围）。
    pub(crate) fn mark_text_selection(&mut self, kind: annotations::TextMarkKind) {
        let Some((a, b)) = self.textsel.range() else {
            self.toast("先用「选字」模式拖选一段文字");
            return;
        };
        let page = self.textsel.page;
        let chars = self.page_chars(page);
        let rows = textsel::line_rects(&chars, a, b);
        if rows.is_empty() {
            self.toast("这段文字取不到位置，换个范围试试");
            return;
        }
        let rects: Vec<(Pt, Pt)> = rows
            .iter()
            .map(|(l, b, r, t)| (Pt::new(*l, *b), Pt::new(*r, *t)))
            .collect();
        let mut style = self.annot.default_style.clone();
        style.stroke = match kind {
            annotations::TextMarkKind::Highlight => [255, 224, 0],
            annotations::TextMarkKind::Strikeout => [230, 40, 40],
        };
        style.fill = None;
        style.opacity = 255;
        self.begin_edit();
        let id = self
            .annot
            .add(page, annotations::Shape::text_mark(kind, rects), style);
        self.annot.selected = Some(id);
        self.annot.tool = Tool::Select;
        self.toast(format!(
            "已加{}（{} 行）",
            kind.label(),
            self.annot
                .get(id)
                .map(|a| a.shape.mark_rects().len())
                .unwrap_or(0)
        ));
    }

    /// 把选中的标注（或全部选中项）设成同一个旋转角。
    pub(crate) fn rotate_selected(&mut self, rad: f32) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            return;
        }
        self.begin_edit();
        for id in ids {
            if let Some(a) = self.annot.get_mut(id) {
                a.rot = normalize_angle(rad);
            }
        }
    }

    pub(crate) fn begin_edit(&mut self) {
        self.annot.push_undo();
        self.mark_annotations_dirty();
    }

    /// 标注内容变了：标记待自动保存。
    pub(crate) fn mark_annotations_dirty(&mut self) {
        if self.save_path.is_some() {
            self.save_dirty = Some(std::time::Instant::now());
        }
    }

    /// 立即保存项目文件（标注 + 比例尺）：先写同目录临时文件再原子替换。
    pub(crate) fn save_project_now(&mut self) {
        if let Some(path) = &self.save_path.clone() {
            let text = self.annot.to_project_json();
            match write_sidecar_atomic(path, &text) {
                Ok(_) => {
                    self.save_dirty = None;
                    self.autosave_error = None;
                    self.autosave_retry_at = None;
                    self.autosave_failures = 0;
                }
                Err(e) => {
                    self.status = format!("保存项目失败：{e}");
                }
            }
        } else if let Some(doc) = &self.doc {
            eprintln!("保存项目失败：没有项目文件路径");
            let _ = doc;
        }
    }

    /// 自动保存：用结构哈希判断有没有改动（这样拖动顶点、改样式也能捕获）
    pub(crate) fn autosave_tick(&mut self, ctx: &egui::Context) {
        let Some(path) = self.save_path.clone() else { return };
        let h = self.annot.user_hash();
        if h == self.saved_hash {
            self.save_dirty = None;
            return;
        }
        // 失败后指数退避：2s → 4s → 8s … 上限 60s，避免频繁提示。
        if let Some(t) = self.autosave_retry_at {
            if std::time::Instant::now() < t {
                return;
            }
        }
        match self.save_dirty {
            None => {
                self.save_dirty = Some(std::time::Instant::now());
                return;
            }
            Some(t) if t.elapsed() < std::time::Duration::from_millis(1500) => return,
            _ => {}
        }
        let text = self.annot.to_project_json();
        match write_sidecar_atomic(&path, &text) {
            Ok(_) => {
                self.saved_hash = h;
                self.save_dirty = None;
                self.autosave_error = None;
                self.autosave_retry_at = None;
                self.autosave_failures = 0;
            }
            Err(e) => {
                self.autosave_failures = self.autosave_failures.saturating_add(1);
                // 首次失败 2s，之后 4/8/16/32/60s 封顶
                let secs = 1u64 << self.autosave_failures.min(6);
                let wait = std::time::Duration::from_secs(secs.min(60));
                self.autosave_retry_at = Some(std::time::Instant::now() + wait);
                // 失败后也要安排下一次唤醒，不能等用户碰窗口才重试
                ctx.request_repaint_after(wait);
                self.autosave_error = Some(format!("自动保存失败：{e}"));
                self.save_dirty = None;
                // 只提示一次；之后由底部状态行常驻显示。
                if self.autosave_failures == 1 {
                    self.toast(self.autosave_error.clone().unwrap_or_default());
                }
            }
        }
    }

    /// 把当前样式保存为新建标注的默认样式（写入 exe 同目录）。
    pub(crate) fn save_style_as_default(&mut self) {
        self.annot.default_style = self.annot.style.clone();
        match defaults_path() {
            Some(path) => match std::fs::write(&path, self.annot.style.to_conf()) {
                Ok(_) => self.toast(format!("已存为默认样式：{}", path.display())),
                Err(e) => self.toast(format!("已存为默认样式（写文件失败：{e}）")),
            },
            None => self.toast("已存为默认样式（仅本次运行有效）"),
        }
    }

}
