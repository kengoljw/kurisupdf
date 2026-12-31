//! kurisupdf — 绿色版 PDF 图纸批注与测量工具

// 发布版是 GUI 子系统（双击不弹黑窗）；debug 版保留命令行以便日志与 --selftest 输出。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_canvas;
mod app_cmds;
mod app_dialogs;
mod app_files;
mod app_forms;
mod app_init;
mod app_geom;
mod app_input;
mod app_mesh_cache;
mod app_open;
mod app_props;
mod app_props_kind;
mod app_session;
mod app_render;
mod app_view;
mod app_paint;
mod app_ui;
mod clipboard;
mod console;
mod multiply_gl;
mod compare;
mod demo;
mod diag;
mod doc_state;
mod fonts;
mod titlebar;
mod winbar;
mod search;
mod shortcuts;
mod session;
mod sidebar;
mod textsel;
mod view_state;

pub(crate) use app_geom::*;

use kurisupdf::annotations::{fmt_value, pt2_to_units, pt_to_units,
    self, AnnotStore, Pt, Shape, Style,
    Tool,
};
use kurisupdf::{layout, mem, pdfguard, pdfffi::Region, render};
// 图标/主题只在库里编译一次，bin 复用（原来 bin 和 lib 各编一份，测试也重复跑）。
pub(crate) use kurisupdf::{icons, theme};

use eframe::egui;
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) const PAGE_GAP: f32 = 12.0;

pub(crate) static CALIB_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static PICK_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static SNAP_SAVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static SYMBOL_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static ZOOM_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static POLY_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static ANNOT_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 属性面板高度估算（像素）：必须用常数，否则尺寸↔位置互相影响会每帧抖动、背景框画到外面；每加一行控件要同步。
pub(crate) fn props_panel_height(has_text_row: bool, extra_line: bool) -> f32 {
    // 基础行：线宽、不透明、旋转、底部命令按钮（颜色/线型/叠加/填充规则/端点/图层等图标）；
    // 文字/标签另有字号行与文字属性行；节点操作浮条在画布节点旁，不算进主面板高度。
    let mut h = 230.0;
    if has_text_row {
        // 行距滑竿行 + 文字样式行（加粗/倾斜/编号/下划线/列表/字体/边框）；标签另有一行锚点/钉位
        h += 76.0;
    }
    if extra_line {
        h += 20.0;
    }
    h
}

/// 放大镜取图 uv：以 center 为中心覆盖 ext PDF 点；纹理 v 向下需翻 PDF y，映射必须与 paint_page_texture 完全一致，否则错位。
pub(crate) fn loupe_uv(center: Pt, ext: f32, w_pt: f32, h_pt: f32) -> egui::Rect {
    let (w_pt, h_pt) = (w_pt.max(1e-3), h_pt.max(1e-3));
    let half = ext.abs() * 0.5;
    let u0 = ((center.x - half) / w_pt).clamp(0.0, 1.0);
    let u1 = ((center.x + half) / w_pt).clamp(0.0, 1.0);
    let v0 = (1.0 - (center.y + half) / h_pt).clamp(0.0, 1.0);
    let v1 = (1.0 - (center.y - half) / h_pt).clamp(0.0, 1.0);
    egui::Rect::from_min_max(egui::pos2(u0, v0.min(v1)), egui::pos2(u1, v1.max(v0)))
}

/// 放大镜里十字相对中心的像素偏移（吸附点 − 光标，放大后）。
pub(crate) fn loupe_cross_offset(raw: Pt, target: Pt, scale: f32, zoom: f32) -> egui::Vec2 {
    let s = scale * zoom * 0.5;
    egui::vec2(
        (target.x - raw.x) * s,
        -(target.y - raw.y) * s,
    )
}

/// 底图灰显（Rec.601 去色，CPU 上传时做，保留 alpha）；只动显示贴图，PageTex::color 原始像素不碰（吸管取真彩、吸附算梯度）。
pub(crate) fn gray_in_place(img: &mut egui::ColorImage) {
    let w = img.width();
    let pixels: Vec<egui::Color32> = img
        .pixels()
        .iter()
        .map(|px| {
            let (r, g, b) = (px.r() as u32, px.g() as u32, px.b() as u32);
            let y = (r * 299 + g * 587 + b * 114) / 1000;
            let v = (y * 245 / 255) as u8;
            egui::Color32::from_rgba_unmultiplied(v, v, v, px.a())
        })
        .collect();
    let h = pixels.len() / w.max(1);
    *img = egui::ColorImage::new([w, h], pixels);
}

pub(crate) fn locate_pdfium() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("PDFIUM_LIB_PATH") {
        let path = PathBuf::from(p);
        if path.exists() {
            return Some(path);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let adjacent = dir.join("pdfium.dll");
            if adjacent.exists() {
                return Some(adjacent);
            }
            let subdir = dir.join("lib/bin/pdfium.dll");
            if subdir.exists() {
                return Some(subdir);
            }
        }
    }

    let dev = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lib/bin/pdfium.dll");
    if dev.exists() {
        return Some(dev);
    }

    None
}

/// 自验收：不开窗口直接跑跨系统边界功能，打印可被外部脚本核对的标记（如 scripts/selftest.ps1 用 Get-Clipboard/读文件独立核对，避免自己写自己读）。
fn run_selftest() -> i32 {
    let mut ok = true;

    // 屏幕锁定/被独占时剪贴板打不开属环境不可用，标 SKIPPED；实际写入由脚本独立核对。
    let marker = "KURISU_SELFTEST_OK";
    if clipboard::set_text(marker) {
        let back = clipboard::get_text().unwrap_or_default();
        if back == marker {
            println!("SELFTEST clipboard: OK ({marker})");
        } else {
            println!("SELFTEST clipboard: MISMATCH (got {back:?})");
            ok = false;
        }
    } else {
        println!("SELFTEST clipboard: SKIPPED (系统剪贴板不可访问：屏幕锁定或被独占)");
    }

    {
        let path = std::env::temp_dir().join("kurisupdf_selftest.conf");
        {
            let style = Style::default();
            let write = std::fs::write(&path, style.to_conf());
            let read = std::fs::read_to_string(&path);
            match (write, read) {
                (Ok(_), Ok(text)) => {
                    let parsed = Style::from_conf(&text);
                    if parsed.stroke == style.stroke {
                        println!("SELFTEST defaults: OK ({})", path.display());
                    } else {
                        println!("SELFTEST defaults: PARSE MISMATCH");
                        ok = false;
                    }
                }
                (w, r) => {
                    println!("SELFTEST defaults: FAILED (write={w:?} read={r:?})");
                    ok = false;
                }
            }
        }
        let _ = std::fs::remove_file(&path);
    }

    println!("SELFTEST {}", if ok { "PASS" } else { "FAIL" });
    if ok {
        0
    } else {
        1
    }
}

fn app_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()?
        .to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    })
}

/// 后台监听交接目录：只在有文件时唤醒 UI，空闲时 500ms 一次目录检查（不刷界面）。
fn start_inbox_watcher(ctx: egui::Context) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    std::thread::Builder::new()
        .name("inbox-watch".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if kurisupdf::instance::inbox_has_files() {
                ctx.request_repaint();
            }
        })
        .ok();
}

fn main() -> eframe::Result {
    if std::env::args().any(|a| a == "--selftest") {
        // release 是 GUI 子系统，可能没有控制台可写；先挂到父控制台（有的话）
        console::attach_parent();
        std::process::exit(run_selftest());
    }
    // kurisupdf --gray <源> <目标>：把底图转成灰度 PDF（脚本/支持流程用）
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--gray") {
        console::attach_parent();
        let rest: Vec<&String> = args.iter().skip_while(|a| *a != "--gray").skip(1).collect();
        if rest.len() < 2 {
            eprintln!("用法：kurisupdf.exe --gray <源.pdf> <目标.pdf>");
            std::process::exit(2);
        }
        match kurisupdf::graypdf::gray_file(
            std::path::Path::new(rest[0]),
            std::path::Path::new(rest[1]),
            None,
        ) {
            Ok(r) => {
                println!("GRAY OK {}", r.summary());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("GRAY FAIL {e}");
                std::process::exit(1);
            }
        }
    }
    if std::env::args().any(|a| a == "--diag") {
        console::attach_parent();
        print!("{}", console::diagnostic_report(1.0));
        std::process::exit(0);
    }
    // 单实例：第二次启动把文件交给已开窗口后退出；截图/压测自动化不参与，KURISU_NO_SINGLE=1 可关闭。
    let automated_run = std::env::var("KURISU_SNAPSHOT").is_ok()
        || std::env::var("KURISU_BENCH").is_ok();
    if !automated_run && std::env::var("KURISU_NO_SINGLE").is_err() {
        if !kurisupdf::instance::acquire_single_instance() {
            let files: Vec<String> = args
                .iter()
                .skip(1)
                .filter(|a| !a.starts_with("--"))
                .cloned()
                .collect();
            for f in &files {
                let _ = kurisupdf::instance::handoff(std::path::Path::new(f));
            }
            std::process::exit(0);
        }
        kurisupdf::instance::clear_inbox();
    }
    console::install_panic_log();
    console::install_crash_log();
    diag::start();
    // 窗口初始尺寸；KURISU_WIN=900x600 可在调试/截图时指定（也用于验证窄窗口布局）。
    let mut size = [1280.0f32, 860.0];
    if let Ok(v) = std::env::var("KURISU_WIN") {
        if let Some((w, h)) = v.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.trim().parse::<f32>(), h.trim().parse::<f32>()) {
                if w >= 420.0 && h >= 320.0 {
                    size = [w, h];
                }
            }
        }
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        // 标题栏自己画（浅栗色）；窗口边框由 titlebar 模块接管
        .with_decorations(false)
        // 拖文件进来走自己的 WM_DROPFILES：winit 的 OLE 拖放会在拖曳悬停期间持续重绘，低配机上像卡死
        .with_drag_and_drop(false)
        .with_title("KURISUpdf");
    // 截图/压测模式自动化：窗口移到屏幕外、不抢焦点，拍完立刻退出（KURISU_SNAPSHOT_ONSCREEN=1 可让可见）。
    let automated = std::env::var("KURISU_SNAPSHOT").is_ok()
        || std::env::var("KURISU_BENCH").is_ok();
    if automated && std::env::var("KURISU_SNAPSHOT_ONSCREEN").is_err() {
        viewport = viewport
            .with_position(egui::pos2(-30000.0, -30000.0))
            .with_active(false);
    }
    // 看门狗：截图模式卡住（如 GPU 初始化失败）也要自动退出，绝不把进程留在屏幕上。
    if std::env::var("KURISU_SNAPSHOT").is_ok() {
        let secs: u64 = std::env::var("KURISU_SNAPSHOT_TIMEOUT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(secs.max(3)));
            eprintln!("SNAPSHOT: 超时 {secs}s，强制退出");
            std::process::exit(3);
        });
    }
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let run_result = eframe::run_native(
        "KURISUpdf",
        options,
        Box::new(|cc| {
            let mut app = PdfApp::new(cc);
            // 命令行直接打开 PDF（各开一个标签）；没带文件时才恢复上次会话；监听交接目录自动开新标签。
            let files: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
            for (i, path) in files.iter().enumerate() {
                let p = std::path::Path::new(path);
                if i == 0 {
                    app.open_initial(p, &cc.egui_ctx);
                } else {
                    app.open_in_tab(p, &cc.egui_ctx);
                }
            }
            if files.is_empty() && std::env::var("KURISU_NO_RESTORE").is_err() {
                app.restore_session(&cc.egui_ctx);
            }
            start_inbox_watcher(cc.egui_ctx.clone());
            Ok(Box::new(app))
        }),
    );
    // 窗口/文档都已销毁，清理本进程的图片新建临时目录（退出后不留垃圾）
    crate::app_files::cleanup_newpdf_temps_for_pid(std::process::id());
    run_result
}



/// 「按参考点缩放」取点进度：基点（不动）→ 参考点1/2；两点距离即图的新宽度（CAD SCALE 参照）。
#[derive(Clone, Debug)]
pub(crate) struct ScaleRefPick {
    pub id: u64,
    pub base: Option<Pt>,
    pub p1: Option<Pt>,
}

impl ScaleRefPick {
    pub fn hint(&self) -> &'static str {
        if self.base.is_none() {
            "指定基点（缩放时这个点不动）"
        } else if self.p1.is_none() {
            "指定参考点 1"
        } else {
            "指定参考点 2（这段距离＝图片新宽度）"
        }
    }
}

/// 把名字压成文件名友好的 slug（只留字母数字、短横线），并避免和已有 id 撞。
fn new_symbol_slug(name: &str, lib: &kurisupdf::symbols::SymbolLibrary) -> String {
    let mut base: String = name
        .chars()
        // 只留 ASCII：编号会变成文件名，换到别的系统/工具链上也别出乱码
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect::<String>()
        .to_lowercase();
    if base.is_empty() {
        base = "sym".to_string();
    }
    let mut n = 1;
    let mut id = base.clone();
    while lib.get(&id).is_some() {
        n += 1;
        id = format!("{base}-{n}");
    }
    id
}

pub(crate) struct CaptureSymbolDialog {
    pub id: String,
    pub name: String,
    pub category: kurisupdf::symbols::SymbolCategory,
}

pub(crate) struct TextEditor {
    id: u64,
    text: String,
    /// 打开编辑框时的原文；Esc 取消时恢复。
    original: String,
    /// 是否已为这次编辑压入撤销快照（只在第一次改动时压一次）。
    undo_pushed: bool,
}

impl TextEditor {
    pub(crate) fn new(id: u64, text: String) -> Self {
        Self {
            id,
            original: text.clone(),
            text,
            undo_pushed: false,
        }
    }
}

/// 默认样式与自定义快捷键配置都放 exe 同目录（绿色版不写 APPDATA/注册表）。
pub(crate) fn defaults_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("annot_defaults.conf"))
}

pub(crate) fn shortcuts_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("kurisupdf_keys.conf"))
}

pub(crate) fn prefs_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("kurisupdf.conf"))
}

pub(crate) fn demo_stamp_png() -> Result<Vec<u8>, String> {
    let (w, h) = (240u32, 200u32);
    let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]));
    for x in 0..w {
        for y in [2u32, 3, h - 4, h - 3] {
            img.put_pixel(x, y, image::Rgba([20, 20, 20, 255]));
        }
    }
    for y in 0..h {
        for x in [2u32, 3, w - 4, w - 3] {
            img.put_pixel(x, y, image::Rgba([20, 20, 20, 255]));
        }
    }
    let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.5);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            if (58.0..66.0).contains(&d) {
                img.put_pixel(x, y, image::Rgba([200, 30, 30, 255]));
            }
        }
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

struct SearchDemo(std::sync::atomic::AtomicU8);
impl SearchDemo {
    const fn new() -> Self {
        Self(std::sync::atomic::AtomicU8::new(0))
    }
    fn done(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed) & 1 == 1
    }
    fn set_done(&self) {
        self.0.fetch_or(1, std::sync::atomic::Ordering::Relaxed);
    }
    fn reported(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed) & 2 == 2
    }
    fn set_reported(&self) {
        self.0.fetch_or(2, std::sync::atomic::Ordering::Relaxed);
    }
}
pub(crate) static SEARCH_DEMO: SearchDemo = SearchDemo::new();

pub(crate) static CAPTURE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) static SCALE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) static IMAGE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) static REPLACE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

struct BenchState {
    started: bool,
    frames: u32,
    sum_ms: f64,
    max_ms: f64,
}

pub(crate) fn temp_stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub(crate) fn permute_index(p: usize, from: usize, to: usize) -> usize {
    if p == from {
        to
    } else if from < to && p > from && p <= to {
        p - 1
    } else if to < from && p >= to && p < from {
        p + 1
    } else {
        p
    }
}

fn hsv_to_color32(h: egui::ecolor::Hsva) -> egui::Color32 {
    let [r, g, b] = h.to_srgb();
    egui::Color32::from_rgb(r, g, b)
}

/// 紧凑取色按钮的结果：没动 / 改了颜色 / 点了“无填充”。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorPick {
    None,
    Changed,
    Cleared,
}

/// 紧凑取色器（预设色块+色相条+SV方块，约 150×170）。
/// `empty`：色块画斜线表示“无填充”；`clearable`：弹窗给“无填充”按钮。
pub(crate) fn compact_color_button(
    ui: &mut egui::Ui,
    id: egui::Id,
    color: &mut egui::Color32,
    empty: bool,
    clearable: bool,
    eyedrop: impl FnOnce(&mut egui::Ui),
) -> ColorPick {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 20.0), egui::Sense::click());
    let painter = ui.painter();
    let inner = rect.shrink(1.0);
    if empty {
        painter.rect_filled(inner, 3.0, egui::Color32::from_gray(250));
        let p = inner.shrink(2.5);
        painter.line_segment(
            [p.left_bottom(), p.right_top()],
            egui::Stroke::new(1.2, egui::Color32::from_gray(160)),
        );
    } else {
        painter.rect_filled(inner, 3.0, *color);
    }
    painter.rect_stroke(
        inner,
        3.0,
        egui::Stroke::new(1.0, egui::Color32::from_gray(140)),
        egui::StrokeKind::Inside,
    );
    let _ = id;
    let mut changed = false;
    let mut cleared = false;
    egui::Popup::from_toggle_button_response(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_max_width(152.0);
            ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
            if clearable {
                if ui
                    .add_sized(
                        egui::vec2(146.0, 18.0),
                        egui::Button::new(egui::RichText::new("无填充").small()),
                    )
                    .on_hover_text("去掉填充，只保留边框")
                    .clicked()
                {
                    cleared = true;
                    egui::Popup::close_all(ui.ctx());
                }
            }
            for row in 0..2 {
                ui.horizontal(|ui| {
                    for i in 0..12 {
                        let (c, name) = PRESET_COLORS[row * 12 + i];
                        let col = egui::Color32::from_rgb(c[0], c[1], c[2]);
                        let (r, resp) =
                            ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::click());
                        ui.painter().rect_filled(r, 2.0, col);
                        if resp.hovered() {
                            ui.painter().rect_stroke(
                                r.expand(1.0),
                                2.0,
                                egui::Stroke::new(1.0, egui::Color32::from_gray(90)),
                                egui::StrokeKind::Outside,
                            );
                        }
                        resp.clone().on_hover_text(name);
                        if resp.clicked() {
                            *color = col;
                            changed = true;
                        }
                    }
                });
            }

            let mut hsva =
                egui::ecolor::Hsva::from_srgb([color.r(), color.g(), color.b()]);
            let (sv_rect, sv_resp) =
                ui.allocate_exact_size(egui::vec2(110.0, 80.0), egui::Sense::click_and_drag());
            {
                let p = ui.painter_at(sv_rect);
                let hue = hsva.h;
                let mut mesh = egui::Mesh::default();
                let (x0, y0, x1, y1) = (sv_rect.min.x, sv_rect.min.y, sv_rect.max.x, sv_rect.max.y);
                // 用细分网格采样真实 HSV 公式，避免四角三角形插值把左下角整片画成灰。
                let (cols, rows) = (10usize, 8usize);
                for j in 0..=rows {
                    let tv = j as f32 / rows as f32;
                    let value = 1.0 - tv;
                    for i in 0..=cols {
                        let s = i as f32 / cols as f32;
                        let c = hsv_to_color32(egui::ecolor::Hsva::new(hue, s, value, 1.0));
                        mesh.vertices.push(egui::epaint::Vertex {
                            pos: egui::pos2(x0 + s * (x1 - x0), y0 + tv * (y1 - y0)),
                            uv: egui::epaint::WHITE_UV,
                            color: c,
                        });
                    }
                }
                let stride = cols + 1;
                for j in 0..rows {
                    for i in 0..cols {
                        let a = (j * stride + i) as u32;
                        let b = a + 1;
                        let c = a + stride as u32;
                        let d = c + 1;
                        mesh.indices.extend_from_slice(&[a, b, d, a, d, c]);
                    }
                }
                p.add(egui::Shape::mesh(mesh));
                let cur = egui::pos2(
                    x0 + hsva.s * (x1 - x0),
                    y0 + (1.0 - hsva.v) * (y1 - y0),
                );
                p.circle_stroke(cur, 3.5, egui::Stroke::new(1.4, egui::Color32::WHITE));
                p.circle_stroke(cur, 4.5, egui::Stroke::new(1.0, egui::Color32::BLACK));
            }
            if sv_resp.clicked() || sv_resp.dragged() {
                if let Some(pos) = sv_resp.interact_pointer_pos() {
                    hsva.s = ((pos.x - sv_rect.min.x) / sv_rect.width()).clamp(0.0, 1.0);
                    hsva.v = 1.0 - ((pos.y - sv_rect.min.y) / sv_rect.height()).clamp(0.0, 1.0);
                    *color = hsv_to_color32(hsva);
                    changed = true;
                }
            }
            let (h_rect, h_resp) =
                ui.allocate_exact_size(egui::vec2(110.0, 12.0), egui::Sense::click_and_drag());
            {
                let p = ui.painter_at(h_rect);
                let n = 12;
                for i in 0..n {
                    let t0 = i as f32 / n as f32;
                    let t1 = (i + 1) as f32 / n as f32;
                    let c = hsv_to_color32(egui::ecolor::Hsva::new(t0, 1.0, 1.0, 1.0));
                    p.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(h_rect.min.x + t0 * h_rect.width(), h_rect.min.y),
                            egui::pos2(h_rect.min.x + t1 * h_rect.width(), h_rect.max.y),
                        ),
                        0.0,
                        c,
                    );
                }
                let x = h_rect.min.x + hsva.h * h_rect.width();
                p.line_segment(
                    [egui::pos2(x, h_rect.min.y), egui::pos2(x, h_rect.max.y)],
                    egui::Stroke::new(1.6, egui::Color32::WHITE),
                );
                p.line_segment(
                    [egui::pos2(x, h_rect.min.y), egui::pos2(x, h_rect.max.y)],
                    egui::Stroke::new(0.8, egui::Color32::BLACK),
                );
            }
            if h_resp.clicked() || h_resp.dragged() {
                if let Some(pos) = h_resp.interact_pointer_pos() {
                    hsva.h = ((pos.x - h_rect.min.x) / h_rect.width()).clamp(0.0, 1.0);
                    *color = hsv_to_color32(hsva);
                    changed = true;
                }
            }
            ui.label(
                egui::RichText::new(format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b()))
                    .small()
                    .weak(),
            );
            // 吸管放在取色弹窗最底部、右对齐，作为「从图纸取色」的入口，不打断上面的色块/色域。
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    eyedrop(ui);
                });
            });
        });
    if cleared {
        ColorPick::Cleared
    } else if changed {
        ColorPick::Changed
    } else {
        ColorPick::None
    }
}

/// 全部功能与快捷键表（设置面板渲染）；只列实际绑定，无绑定写 "—"。
pub static KEYMAP: &[(&str, &[(&str, &str)])] = &[
    (
        "文件",
        &[
            ("打开 PDF（新标签）", "Ctrl+O"),
            ("保存（页面改动 + 标注侧车）", "Ctrl+S"),
            ("另存为（含标注）", "Ctrl+Shift+S"),
            ("另存为加密 PDF", "—"),
            ("导出为图片（每页 PNG）", "—"),
            ("写回 PDF（标准注解）", "—"),
            ("关闭当前标签", "Ctrl+W"),
            ("新建空白标签", "—"),
            ("合并多个 PDF", "—"),
            ("批量导出图片 / 批量写回标注 / 批量加密", "—"),
            ("两版图纸对比（A/B 叠加 / 分屏 / 差异）", "—"),
            ("打印当前文档（发到系统打印机）", "Ctrl+P"),
        ],
    ),
    (
        "编辑",
        &[
            ("撤销", "Ctrl+Z"),
            ("重做", "Ctrl+Shift+Z / Ctrl+Y"),
            ("复制选中标注", "Ctrl+C（选中时）"),
            ("粘贴标注", "Ctrl+V"),
            ("全选标注", "Ctrl+A"),
            ("原地复制一份", "Ctrl+D"),
            ("置于顶层", "Ctrl+Shift+]"),
            ("上移一层", "Ctrl+]"),
            ("下移一层", "Ctrl+["),
            ("置于底层", "Ctrl+Shift+["),
            ("删除选中标注", "Delete"),
            ("微调选中标注位置", "方向键（Shift = 10px）"),
            ("清空我的标注", "—"),
            ("选择全部 PDF 文字", "Ctrl+A（选字模式）"),
            ("复制选中的文字", "Ctrl+C（选字模式）"),
        ],
    ),
    (
        "视图",
        &[
            ("放大", "Ctrl+= / +"),
            ("缩小", "Ctrl+- / -"),
            ("实际大小 100%", "Ctrl+0"),
            ("适应宽度", "Ctrl+1"),
            ("适合整页", "Ctrl+2"),
            ("旋转视图 90°", "R"),
            ("连续滚动模式", "—"),
            ("侧边栏（缩略图 / 大纲）", "—"),
            ("上一页 / 下一页", "← / →"),
            ("上翻一屏 / 下翻一屏", "PgUp / PgDn"),
            ("第一页 / 最后一页", "Home / End"),
            ("切换标签页", "Ctrl+Tab"),
            ("搜索文本", "—"),
        ],
    ),
    (
        "标注",
        &[
            ("标注模式（选择 / 画图）", "G"),
            ("手型模式（拖页面）", "H"),
            ("文字模式（选字 / 复制）", "F"),
            ("画矩形 / 椭圆 / 线 / 箭头", "—"),
            ("折线 / 多边形", "—"),
            ("文字标注", "—"),
            ("标签（引线标注）", "—"),
            ("自由绘制", "—"),
            ("尺寸标注", "—"),
            ("角度测量（三点）", "—"),
            ("半径测量（三点定圆）", "—"),
            ("点坐标标注", "—"),
            ("校准比例", "—"),
            ("吸附开关", "—"),
            ("临时关闭吸附 / 正交", "Alt（拖动时）"),
            ("叠放处轮换选中（大框盖小框）", "Alt+点击"),
            ("叠放处候选列表 / 图层顺序", "—"),
            ("等比例缩放（拖角点）", "Shift（拖动时）"),
            ("旋转吸附 15°", "Shift（拖旋转手柄时）"),
            ("文字编辑确认", "Ctrl+Enter / 点画布"),
            ("文字编辑取消", "Esc"),
            ("删除折线/多边形顶点", "Delete（选中顶点时）"),
            ("高亮选中的 PDF 文字", "—"),
            ("给选中文字加删除线", "—"),
            ("测量结果导出 CSV", "—"),
            ("标注清单导出 CSV（整改单）", "—"),
            ("图章与签名（文字章 / 图片章）", "—"),
        ],
    ),
    (
        "其它",
        &[
            ("帮助浮层", "F1"),
            ("取消当前操作 / 清除选择", "Esc"),
            ("设置（比例尺 / 单位 / 界面缩放）", "—"),
            ("切换深浅主题", "—"),
            ("标注列表", "—"),
            ("自定义快捷键…", "—"),
        ],
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickTarget {
    Stroke,
    Fill,
}

/// 常用索引色：DIC 色卡 24 色（公开近似 sRGB，元组第二项为悬停说明文字）。
const PRESET_COLORS: [([u8; 3], &str); 24] = [
    // 中性 + 暖色
    ([239, 235, 232], "DIC 583s 米白"),
    ([201, 204, 206], "DIC 621s 浅灰"),
    ([151, 154, 156], "DIC 652s 中灰"),
    ([115, 117, 120], "DIC 654s 深灰"),
    ([79, 74, 70], "DIC 582s 墨黑"),
    ([250, 210, 186], "DIC 1s 浅桃"),
    ([255, 174, 176], "DIC 4s 珊瑚粉"),
    ([255, 108, 70], "DIC 2511s 橘红"),
    ([255, 190, 60], "DIC 124s 琥珀"),
    ([251, 228, 0], "DIC 568s 明黄"),
    ([193, 134, 109], "DIC 2267s 驼棕"),
    ([111, 83, 72], "DIC 310s 深棕"),
    // 红/紫/蓝/绿
    ([200, 76, 69], "DIC 2490s 砖红"),
    ([211, 43, 146], "DIC 648s 洋红"),
    ([247, 166, 209], "DIC 2237s 粉"),
    ([133, 67, 139], "DIC 148s 紫"),
    ([135, 146, 187], "DIC 436s 蓝紫"),
    ([54, 114, 183], "DIC 221s 蓝"),
    ([0, 178, 220], "DIC 99s 青"),
    ([0, 120, 145], "DIC 253s 蓝绿"),
    ([0, 182, 129], "DIC 174s 碧绿"),
    ([16, 156, 77], "DIC 2555s 绿"),
    ([126, 173, 73], "DIC 2547s 橄榄绿"),
    ([80, 150, 123], "DIC 395s 灰绿"),
];

/// 1 毫米 = 多少 PDF pt（PDF 单位就是 1/72 英寸）。
pub(crate) const MM_TO_PT: f32 = 72.0 / 25.4;

/// 建筑制图标准的尺寸标注参数（GB/T 50001-2010、GB/T 50104、ISO 129-1），单位毫米。
pub mod dimstd {
    pub const TEXT_MM: f32 = 3.5;
    pub const WITNESS_GAP_MM: f32 = 2.0;
    pub const WITNESS_OVER_MM: f32 = 2.0;
    pub const TICK_MM: f32 = 2.5;
    pub const TEXT_GAP_MM: f32 = 1.0;
    /// 图样轮廓线以外的尺寸线距轮廓线不宜小于 10mm（GB/T 50001）；
    /// 平行排列的尺寸线间距宜为 7~10mm，并保持一致。
    pub const DIM_LINE_GAP_MM: f32 = 10.0;
    /// 尺寸线偏移允许范围（mm）：首道尺寸线不小于 10mm；上限留给复杂图纸手动避让。
    pub const DIM_LINE_MIN_MM: f32 = 10.0;
    pub const DIM_LINE_MAX_MM: f32 = 50.0;
}

/// 预渲染的图标尺寸（每个都单独超采样生成，见 assets/make_app_icon.py）。
pub static APP_ICON_SIZES: &[u32] = &[16, 24, 32, 48, 64, 96, 128, 256];

/// 区域渲染的排障日志（`KURISU_REGION_LOG=1` 或 `KURISU_TIMING=1` 时打开）。
pub(crate) static PAN_DEMO_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 区域图缓存被 `KURISU_NO_REGION_CACHE=1` 关掉时返回 false（做对照实验用）。
pub(crate) fn region_cache_enabled() -> bool {
    std::env::var("KURISU_NO_REGION_CACHE").is_err()
}

pub(crate) fn region_log() -> bool {
    std::env::var("KURISU_REGION_LOG").is_ok() || std::env::var("KURISU_TIMING").is_ok()
}

pub(crate) fn app_icon_bytes(size: u32) -> &'static [u8] {
    match size {
        16 => include_bytes!("../assets/icon_16.png"),
        24 => include_bytes!("../assets/icon_24.png"),
        32 => include_bytes!("../assets/icon_32.png"),
        48 => include_bytes!("../assets/icon_48.png"),
        64 => include_bytes!("../assets/icon_64.png"),
        96 => include_bytes!("../assets/icon_96.png"),
        128 => include_bytes!("../assets/icon_128.png"),
        _ => include_bytes!("../assets/icon_256.png"),
    }
}

/// 建筑图纸的常用比例（设置面板里直接选）。
pub static STANDARD_SCALES: [f32; 20] = [
    1.0, 2.0, 2.5, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 50.0, 75.0, 100.0, 150.0, 200.0, 250.0,
    300.0, 400.0, 500.0, 1000.0, 2000.0,
];

pub(crate) fn scale_mode_from_desc(desc: &str) -> ScaleMode {
    if desc.contains("标定") {
        ScaleMode::Measure
    } else {
        ScaleMode::Pick
    }
}

/// 去掉多余的零：100.0 → "100"，2.5 → "2.5"。
pub(crate) fn trim_num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.').to_owned();
    if s.is_empty() { "0".to_owned() } else { s }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScaleMode {
    Measure,
    Pick,
}

/// 数字输入框悬停光标：统一 I 型（不用 DragValue 默认左右箭头）。
pub(crate) fn num_cursor(resp: &egui::Response) -> &egui::Response {
    if resp.hovered() {
        resp.ctx.set_cursor_icon(egui::CursorIcon::Text);
    }
    resp
}

pub(crate) fn empty_click_opens(has_doc: bool, clicked: bool) -> bool {
    !has_doc && clicked
}

pub(crate) fn needs_close_confirm(doc_open: bool, annotations_pending: bool, pdf_dirty: bool) -> bool {
    doc_open && (annotations_pending || pdf_dirty)
}

/// 三种浏览模式的快捷键：G = 标注（选择/画图）、H = 手型、F = 文字（选字）。
#[allow(dead_code)]
fn mode_shortcut(key: egui::Key) -> Option<Tool> {
    match key {
        egui::Key::G => Some(Tool::Select),
        egui::Key::H => Some(Tool::Hand),
        egui::Key::F => Some(Tool::TextSelect),
        _ => None,
    }
}

pub(crate) fn normalize_angle(a: f32) -> f32 {
    let two_pi = std::f32::consts::TAU;
    let mut r = a % two_pi;
    if r > std::f32::consts::PI {
        r -= two_pi;
    } else if r <= -std::f32::consts::PI {
        r += two_pi;
    }
    r
}

/// 单页位图的宽度硬上限（像素）。
pub(crate) const MAX_RENDER_W: i32 = 8000;
/// 整页位图像素上限（单页/总和）：按物理内存自动选档，低内存减半；KURISU_RENDER_MP/KURISU_CACHE_MP 可覆盖。
pub(crate) fn max_render_pixels() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(mem::max_render_pixels)
}

pub(crate) fn cache_pixel_budget() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(mem::cache_pixel_budget)
}
/// 区域图的像素上限（只画视口那一块，所以这个数就是"一屏"的上限，4K 屏也够）
pub(crate) const MAX_REGION_PIXELS: f32 = 12_000_000.0;
pub(crate) const FAST_PREVIEW_W: i32 = 900;

/// 已有纹理够清就不重画：宽度达到需要的这个比例就算够用，避免轻微缩放反复渲染。
pub(crate) const REUSE_RATIO: f32 = 0.92;

pub(crate) const ICON_BTN: f32 = 26.0;

pub(crate) const ORDINARY_TOOLS: &[(Tool, &str, &str)] = &[
    (Tool::Rect, "rect", "矩形"),
    (Tool::Ellipse, "ellipse", "椭圆"),
    (Tool::Line, "line", "线段"),
    (Tool::Arrow, "arrow", "箭头"),
    (Tool::Polyline, "polyline", "折线：单击加点，双击结束"),
    (Tool::Polygon, "polygon", "多边形：单击加点，双击闭合"),
    (Tool::Label, "label", "标签：引线 + 文字"),
    (Tool::Freehand, "freehand", "自由绘制"),
    (Tool::Text, "text", "文字"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cmd {
    Open,
    OpenRecent(usize),
    ClearRecent,
    ToggleSplit,
    Sidebar,
    ZoomIn,
    ZoomOut,
    FitWidth,
    FitPage,
    Rotate,
    Continuous,
    Tool(Tool),
    Undo,
    Redo,
    Save,
    Export,
    GrayBase,
    ReplaceBase,
    InsertImage,
    Delete,
    Clear,
    Snap,
    List,
    Symbols,
    Stamps,
    Csv,
    AnnotListCsv,
    Theme,
    Settings,
    Help,
    SaveAs,
    SaveAsEncrypted,
    ExportImages,
    MergePdfs,
    BatchExportImages,
    BatchWriteBack,
    BatchEncrypt,
    ExtractPages,
    SplitPages,
    InsertBlankPage,
    NewPdfFromImage,
    NewBlankPdf,
    NewPdfFromTemplate,
    InsertImagePage,
    InsertPagesFrom,
    DeletePage,
    RotatePage,
    MarkText(annotations::TextMarkKind),
    Shortcuts,
    CompareVersions,
    Forms,
    KeymapEditor,
    AssociatePdf,
    UnassociatePdf,
    CloseTab,
    NextTab,
    PrevTab,
    SelectAll,
    CopyAnnots,
    PasteAnnots,
    Print,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MenuKind {
    File,
    Edit,
    Pages,
    Settings,
}

#[derive(Clone, Debug)]
pub(crate) enum TKind {
    Icon {
        icon: &'static str,
        tip: &'static str,
        cmd: Cmd,
        enabled: bool,
        active: Option<bool>,
    },
    Sep,
    PageNav,
    Zoom,
    Search,
    Menu {
        icon: &'static str,
        tip: &'static str,
        menu: MenuKind,
    },
}

impl TKind {
    fn btn(
        icon: &'static str,
        tip: &'static str,
        cmd: Cmd,
        enabled: bool,
        active: Option<bool>,
    ) -> Self {
        TKind::Icon {
            icon,
            tip,
            cmd,
            enabled,
            active,
        }
    }

    /// 估算宽度（用于折行；宁可算大一点，避免按钮贴边溢出）。
    fn width(&self) -> f32 {
        match self {
            TKind::Icon { .. } => ICON_BTN + 3.0,
            TKind::Sep => 10.0,
            TKind::PageNav => ICON_BTN * 2.0 + 76.0,
            TKind::Zoom => 66.0,
            TKind::Search => 158.0,
            TKind::Menu { .. } => ICON_BTN + 6.0,
        }
    }
}

/// 按给定行宽把分组折行（组不会被拆开）。
fn pack_groups_with(groups: &[Vec<TKind>], max_w: f32) -> Vec<Vec<TKind>> {
    let mut rows: Vec<Vec<TKind>> = Vec::new();
    let mut cur: Vec<TKind> = Vec::new();
    let mut w = 0.0f32;
    for g in groups {
        let gw: f32 = g.iter().map(|i| i.width()).sum();
        let sep = if cur.is_empty() { 0.0 } else { 10.0 };
        if !cur.is_empty() && w + sep + gw > max_w {
            rows.push(std::mem::take(&mut cur));
            w = 0.0;
        } else if !cur.is_empty() {
            cur.push(TKind::Sep);
            w += sep;
        }
        w += gw;
        cur.extend(g.iter().cloned());
    }
    if !cur.is_empty() {
        rows.push(cur);
    }
    rows
}

/// 把分组折成若干行：先求最少行数，再尽量等宽，避免第一行挤满第二行几个。
pub(crate) fn pack_groups(groups: Vec<Vec<TKind>>, max_w: f32) -> Vec<Vec<TKind>> {
    let min_rows = pack_groups_with(&groups, max_w).len().max(1);
    if min_rows == 1 {
        return pack_groups_with(&groups, max_w);
    }
    let total: f32 = groups.iter().map(|g| g.iter().map(|i| i.width()).sum::<f32>()).sum::<f32>()
        + 10.0 * (groups.len().saturating_sub(1)) as f32;
    let target = total / min_rows as f32;
    for f in [1.0f32, 1.04, 1.1, 1.18, 1.3, 1.45] {
        let rows = pack_groups_with(&groups, (target * f).min(max_w));
        if rows.len() <= min_rows {
            return rows;
        }
    }
    pack_groups_with(&groups, max_w)
}





#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PageChange {
    None,
    Insert { at: usize, n: usize },
    Delete { at: usize },
    DeleteMany { pages: Vec<usize> },
    Move { from: usize, to: usize },
    Reorder { new_order: Vec<usize> },
    Rotate { page: usize },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageDialogMode {
    Extract,
    Split,
}

pub(crate) struct PageDialog {
    mode: PageDialogMode,
    range: String,
    per_file: i32,
    error: Option<String>,
}

/// 新建空白 PDF 可选图幅（GB/T 50001 常用 A0~A4，毫米）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaperSize {
    A0,
    A1,
    A2,
    A3,
    A4,
}

impl PaperSize {
    pub const ALL: [PaperSize; 5] = [
        PaperSize::A0,
        PaperSize::A1,
        PaperSize::A2,
        PaperSize::A3,
        PaperSize::A4,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PaperSize::A0 => "A0",
            PaperSize::A1 => "A1",
            PaperSize::A2 => "A2",
            PaperSize::A3 => "A3",
            PaperSize::A4 => "A4",
        }
    }

    /// 纵向尺寸（宽, 高），毫米。
    pub fn portrait_mm(self) -> (f32, f32) {
        match self {
            PaperSize::A0 => (841.0, 1189.0),
            PaperSize::A1 => (594.0, 841.0),
            PaperSize::A2 => (420.0, 594.0),
            PaperSize::A3 => (297.0, 420.0),
            PaperSize::A4 => (210.0, 297.0),
        }
    }

    /// 页面尺寸（PDF 点），按方向交换宽高。
    pub fn size_pt(self, landscape: bool) -> (f32, f32) {
        let (w, h) = self.portrait_mm();
        let (w, h) = if landscape { (h, w) } else { (w, h) };
        (w * 72.0 / 25.4, h * 72.0 / 25.4)
    }
}

pub(crate) struct BlankPdfDialog {
    pub(crate) paper: PaperSize,
    pub(crate) landscape: bool,
}

impl Default for BlankPdfDialog {
    fn default() -> Self {
        Self {
            paper: PaperSize::A4,
            landscape: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PwdMode {
    Unlock,
    NewPassword,
}

pub(crate) struct PwdDialog {
    path: std::path::PathBuf,
    text: String,
    message: String,
    mode: PwdMode,
    /// 批量加密：要加密的文件列表 + 输出目录（`Some` 时确定后走批量）
    batch: Option<(Vec<std::path::PathBuf>, std::path::PathBuf)>,
}


pub(crate) use doc_state::{DocState, LoupeTex, PageTex, RegionTex, Tab, WorkingDoc};

/// 后台视图重载请求（等 PDFium 锁时暂存）：文件镜像或纯内存字节。
pub(crate) enum ViewReload {
    File(PathBuf, Option<String>, Option<Vec<Option<usize>>>),
    Memory(Vec<u8>, Option<Vec<Option<usize>>>),
}

/// 标注剪贴板条目：复制完整标注属性，粘贴后不只是几何，符号文字/旋转/内容也都保留。
#[derive(Clone)]
pub(crate) struct AnnotClip {
    pub(crate) shape: Shape,
    pub(crate) style: Style,
    pub(crate) rot: f32,
    pub(crate) content: String,
    pub(crate) label_off: Pt,
    pub(crate) symbol_texts: Vec<String>,
    pub(crate) symbol_size_locked: bool,
}

struct PdfApp {
    pdfium: Option<&'static Pdfium>,
    doc: Option<Arc<PdfDocument<'static>>>,
    /// 纯内存文档的 PDF 字节（不写临时文件）；普通文件打开时为 None。
    doc_bytes: Option<Vec<u8>>,
    page_index: usize,
    page_count: usize,
    /// 每页尺寸（PDF 点）：(宽, 高)
    page_dims: Vec<(f32, f32)>,
    /// 哪些页的尺寸是真问过 pdfium 的（其余按第一页估，翻到再取准）
    dims_known: Vec<bool>,
    pdf_annots_scanned: std::collections::HashSet<usize>,
    /// PDF 自带标注颜色（/C）：直接从对象字典读，整份文件只解析一次；pdfium 读不到带外观流标注的颜色。
    pdf_annot_colors: Option<(
        std::path::PathBuf,
        std::time::SystemTime,
        u64,
        Vec<annotations::PageAnnots>,
    )>,
    scale: f32,
    offset: egui::Vec2,
    scroll_y: f32,
    renderer: render::Renderer,
    region_renderer: render::RegionRenderer,
    symbols: kurisupdf::symbols::SymbolLibrary,
    /// 多视口时按 (视口, 页) 存纹理，避免两视口同页不同缩放互相顶掉。
    page_textures: HashMap<(usize, usize), PageTex>,
    streaming_page: HashMap<(usize, usize), PageTex>,
    region_tex: HashMap<(usize, usize), RegionTex>,
    region_cache: kurisupdf::regioncache::RegionCache,
    region_cache_hit: Option<(usize, usize, Region)>,
    region_requested: HashMap<(usize, usize), (Region, i32)>,
    loupe_renderer: render::RegionRenderer,
    loupe_tex: Option<LoupeTex>,
    loupe_requested: Option<(usize, Region, i32)>,
    loupe_want: std::cell::Cell<Option<(usize, Region, i32)>>,
    loupe_idle_since: Option<std::time::Instant>,
    color_refill: Option<(usize, usize)>,
    region_unavailable: bool,
    region_sent_at: Option<std::time::Instant>,
    region_stall: u32,
    region_wait_s: f32,
    /// 硬失败（打不开第二份文档/页面带 /Rotate）才整份文档停止尝试区域渲染；单纯慢不算。
    region_hard_fail: bool,
    region_rtt_ms: u32,
    region_retry_at: Option<std::time::Instant>,
    color_refill_cell: std::cell::Cell<Option<(usize, usize)>>,
    requested: HashMap<(usize, usize), i32>,
    render_retry_at: HashMap<(usize, i32), std::time::Instant>,
    /// 渲染失败过、还没成功过的页：画布上要看得见地说明，而不是一片空白
    render_failed: std::collections::HashSet<usize>,
    gray_base: bool,
    /// 自动编号：每帧按当前设置算一遍（不存进标注，增删拖动自动接号）
    seq_nums: HashMap<u64, u32>,
    /// 页面局部坐标的矢量网格缓存（R4-2/R4-11）：标注 id → 预三角化网格
    mesh_cache: std::cell::RefCell<app_mesh_cache::ShapeMeshCache>,
    /// 同一张图可能同时以两种叠加方式出现，所以按模式分开存。
    /// 键用 `&str` 查（每帧不再为查阅复制一份 String）：资源名 → (模式 → 纹理)。
    img_tex: HashMap<String, HashMap<bool, egui::TextureHandle>>,
    /// 最近一次改缩放的时刻：正在缩放时不要一路重渲整页（见 request_single）
    zoom_at: Option<std::time::Instant>,
    last_viewport: egui::Rect,
    sidebar: sidebar::Sidebar,
    show_sidebar: bool,
    continuous_mode: bool,
    search: search::SearchState,
    search_service: search::SearchService,
    annot: AnnotStore,
    drag: Option<DragState>,
    bench: Option<BenchState>,
    text_editor: Option<TextEditor>,
    snap_frames: u32,
    props_rect: Option<egui::Rect>,
    props_pos: Option<egui::Pos2>,
    editor_rect: Option<egui::Rect>,
    menu_rect: Option<egui::Rect>,
    /// 鼠标悬停在折线/线段上时的总长浮签（3 秒后自动消失）。
    hover_len_hint: Option<HoverLenHint>,
    hover_len_hovered: Option<u64>,
    show_pdf_annots: bool,
    calib_first: Option<(usize, Pt)>,
    scale_ref: Option<ScaleRefPick>,
    capture_symbol: Option<CaptureSymbolDialog>,
    drag_symbol: Option<String>,
    clean_exit_saved: bool,
    session_json: Option<String>,
    session_at: Option<std::time::Instant>,
    calib_dialog: Option<(usize, Pt, Pt, String)>,
    doc_path: Option<std::path::PathBuf>,
    /// 当前视图实际加载的 PDF 路径：原件，或页面编辑后的临时镜像。
    /// 渲染线程/区域渲染必须读它，不能读 doc_path（否则页面增删后还按原件页码渲染）。
    view_pdf_path: Option<std::path::PathBuf>,
    save_path: Option<std::path::PathBuf>,
    save_dirty: Option<std::time::Instant>,
    /// 自动保存失败状态：指数退避的下一时刻 + 连续失败次数 + 常驻提示文字
    autosave_retry_at: Option<std::time::Instant>,
    autosave_failures: u32,
    autosave_error: Option<String>,
    saved_hash: u64,
    dim_first: Option<(usize, Pt)>,
    pending_pick: Option<(Tool, usize, Vec<Pt>)>,
    snap_hint: Option<(usize, Pt)>,
    snap_enabled: bool,
    last_modifiers: egui::Modifiers,
    pdfium_help_dismissed: bool,
    rotation: u16,
    /// 视口列表：views[0] 与下方平铺字段双写同步（迁移期）；views[1..] 目前只渲染不交互。
    views: Vec<view_state::ViewState>,
    /// 当前交互视口（最近一次有输入的）；views[1..] 暂不接受交互。
    active_view: usize,
    /// 当前正在绘制的视口（绘制期间临时切换，纹理/区域缓存按它隔离）。
    draw_view: usize,
    show_settings: bool,
    show_search_results: bool,
    zoom_presets: Vec<f32>,
    zoom_presets_text: String,
    /// 符号默认放置尺寸（pt）：用户点“设为默认”后写入 kurisupdf.conf。
    symbol_defaults: std::collections::HashMap<String, (f32, f32)>,
    show_symbols: bool,
    show_stamps: bool,
    stamp_text: String,
    pending_stamp: Option<String>,
    pending_symbol: Option<String>,
    symbol_category: Option<kurisupdf::symbols::SymbolCategory>,
    theme_dark: bool,
    title_sent: bool,
    frame_ready: bool,
    scale_ratio: f32,
    scale_mode: ScaleMode,
    opened_at: Option<std::time::Instant>,
    pick_color: Option<PickTarget>,
    /// 打开对话框放后台线程：阻塞式对话框会卡住当前帧，标题栏画出残帧。
    open_dialog_rx: Option<std::sync::mpsc::Receiver<Option<std::path::PathBuf>>>,
    /// 应用图标纹理（按像素尺寸分档缓存，取最接近的预渲染版本，任何 DPI 都不糊）
    app_icon_tex: HashMap<u32, egui::TextureHandle>,
    open_requested: bool,
    show_shortcuts: bool,
    shortcuts_filter: String,
    /// 文档代次：切换文件/标签时 +1，用来丢弃旧的渲染结果
    doc_gen: u64,
    /// 页面尺寸变化计数（缓存 page_tops 用；只在页尺寸/旋转/缩放/换文档时失效）
    dims_rev: u64,
    page_tops_cache: std::cell::RefCell<Option<((u64, u64, u16, u32), std::rc::Rc<Vec<f32>>)>>,
    tabs: Vec<Tab>,
    active_tab: usize,
    annot_clip: Vec<AnnotClip>,
    password: Option<String>,
    working: Option<WorkingDoc>,
    pending_close: Option<usize>,
    close_confirm: bool,
    close_allowed: bool,
    pending_open: Option<PathBuf>,
    pending_open_mem: Option<(Vec<u8>, String)>,
    pending_open_queue: std::collections::VecDeque<PathBuf>,
    pending_view_reload: Option<ViewReload>,
    pending_replace_base: Option<PathBuf>,
    close_save_rx: Option<
        std::sync::mpsc::Receiver<(Result<(), String>, Option<WorkingDoc>)>,
    >,
    close_save_slot: Option<crate::app_files::SaveSlot>,
    render_spawn_warned: bool,
    export_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    inbox_poll_at: Option<std::time::Instant>,
    compare: Option<compare::CompareState>,
    shortcuts: shortcuts::ShortcutMap,
    show_keymap: bool,
    key_capture: Option<shortcuts::Action>,
    pwd_dialog: Option<PwdDialog>,
    page_dialog: Option<PageDialog>,
    blank_pdf_dialog: Option<BlankPdfDialog>,
    theme_applied: Option<bool>,
    ui_scale: f32,
    ppp: f32,
    show_annot_list: bool,
    show_forms: bool,
    forms: Vec<kurisupdf::form::FormField>,
    forms_loaded: bool,
    forms_dirty: bool,
    form_selected: Option<usize>,
    show_help: bool,
    pointer_pos: Option<egui::Pos2>,
    pointer_down: bool,
    pick_list: Option<PickList>,
    pick_press: Option<PickList>,
    pick_hover: Option<u64>,
    cursors: HandCursors,
    status_time: Option<std::time::Instant>,
    props_slot: usize,
    textsel: textsel::TextSel,
    chars_cache: HashMap<usize, std::sync::Arc<Vec<textsel::CharBox>>>,
    status: String,
    // —— Task 6：水印 / 右上角固定标签 / 页码（placeholder 占位，后续接入）——
    watermark_enabled: bool,
    watermark_text: String,
    fixed_label_text: String,
    page_number_enabled: bool,
}

pub(crate) struct HoverLenHint {
    pub(crate) text: String,
    pub(crate) pos: egui::Pos2,
    pub(crate) entered: std::time::Instant,
}

pub(crate) struct DragState {
    kind: DragKind,
}

/// 叠放标注的候选列表：at 为锚点屏幕位置，ids 最上层在前；按下时先存 pick_press，未拖动才弹出，避免拖动大框被挡。
pub(crate) struct PickList {
    pub(crate) at: egui::Pos2,
    pub(crate) ids: Vec<u64>,
    pub(crate) press: Pt,
}

#[derive(Clone)]
pub(crate) enum DragKind {
    Drawing,
    Moving { ids: Vec<u64>, last: Pt },
    Band { page: usize, start: Pt, cur: Pt },
    Vertex { id: u64, idx: usize },
    Arc { id: u64 },
    EdgeBulge { id: u64, edge: usize },
    Rotate {
        id: u64,
        base_ang: f32,
        base_rot: f32,
    },
    LabelMove {
        id: u64,
        start_off: Pt,
        start_pt: Pt,
    },
}


#[cfg(test)]
mod dash_tests;
