//! kurisupdf — 绿色版 PDF 图纸批注与测量工具
//!
//! 阶段 2：浏览核心 —— 缩略图/书签侧栏、文本搜索、连续滚动模式。

// 发布版是 GUI 子系统：双击时不会先弹一个黑色命令行窗口。
// debug 版保留命令行（`cargo run` 时的日志、`--selftest` 的输出都在那儿）。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_canvas;
mod app_cmds;
mod app_dialogs;
mod app_files;
mod app_forms;
mod app_init;
mod app_geom;
mod app_input;
mod app_open;
mod app_props;
mod app_session;
mod app_render;
mod app_view;
mod app_paint;
mod app_ui;
mod clipboard;
mod console;
mod compare;
mod demo;
mod diag;
mod doc_state;
mod fonts;
mod icons;
mod icons_data;
mod theme;
mod titlebar;
mod winbar;
mod search;
mod shortcuts;
mod session;
mod sidebar;
mod textsel;

pub(crate) use app_geom::*;

use kurisupdf::annotations::{fmt_value, pt2_to_units, pt_to_units,
    self, AnnotStore, Pt, Shape, Style,
    Tool,
};
use kurisupdf::{layout, mem, pdfguard, pdfffi::Region, render};

use eframe::egui;
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// 连续模式下页面之间的间距（像素）。
pub(crate) const PAGE_GAP: f32 = 12.0;

/// 演示种子只种一次（`KURISU_CALIB_DEMO`）。
pub(crate) static CALIB_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 叠放候选列表演示（`KURISU_PICK_DEMO`）也只种一次。
pub(crate) static PICK_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 截图是否已落盘（存完下一帧就退出）。
pub(crate) static SNAP_SAVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 缩放演示也只种一次（`KURISU_ZOOM`）。
/// 图库符号演示 likewise（`KURISU_PLACE_SYMBOL`）。
pub(crate) static SYMBOL_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static ZOOM_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 折线演示也只种一次（`KURISU_POLY_DEMO`）。
pub(crate) static POLY_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// README 说明图的演示标注也只种一次（`KURISU_DEMO`，见 `demo.rs`）
pub(crate) static ANNOT_DEMO_SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 属性面板的高度估算（像素）。
///
/// 必须用常数而不是"上一帧量到的尺寸"：尺寸与位置互相影响会每帧抖动，
/// 背景框会有一行画到外面。每增加一行控件，这里要跟着加。
///
/// 组成：3 行样式（描边/线型/线宽 · α/字号/更多 · 旋转）+ 底部图标行 = 142；
/// 具体形状再按行加（文字/标签 +26、节点编辑 +30）。
pub(crate) fn props_panel_height(has_text_row: bool, is_poly: bool, more: bool, extra_line: bool) -> f32 {
    let mut h = if more { 198.0 } else { 168.0 };
    if has_text_row {
        h += 26.0;
        if more {
            // 「更多」里还多两行：细体/边框、行距
            h += 44.0;
        }
    }
    if extra_line {
        h += 20.0;
    }
    if is_poly {
        // 分隔线 + 「节点 插点 删点 成弧」一行
        h += 30.0;
    }
    h
}

/// 放大镜取图的 uv：以 `center`（PDF 点）为中心，覆盖 `ext` 个 PDF 点。
///
/// 纹理是"图像坐标"（v 向下），所以 v 要从 PDF 的 y 向上翻过来；
/// 这个映射必须和页面网格（`paint_page_texture`）完全一致，否则放大镜里的内容会错位。
pub(crate) fn loupe_uv(center: Pt, ext: f32, w_pt: f32, h_pt: f32) -> egui::Rect {
    let (w_pt, h_pt) = (w_pt.max(1e-3), h_pt.max(1e-3));
    let half = ext.abs() * 0.5;
    let u0 = ((center.x - half) / w_pt).clamp(0.0, 1.0);
    let u1 = ((center.x + half) / w_pt).clamp(0.0, 1.0);
    // v0 是"上边"（PDF 的 y 大）
    let v0 = (1.0 - (center.y + half) / h_pt).clamp(0.0, 1.0);
    let v1 = (1.0 - (center.y - half) / h_pt).clamp(0.0, 1.0);
    egui::Rect::from_min_max(egui::pos2(u0, v0.min(v1)), egui::pos2(u1, v1.max(v0)))
}

/// 放大镜里十字相对中心的像素偏移（吸附点 − 光标，放大后）。
pub(crate) fn loupe_cross_offset(raw: Pt, target: Pt, scale: f32, zoom: f32) -> egui::Vec2 {
    let s = scale * zoom * 0.5;
    egui::vec2(
        (target.x - raw.x) * s,
        // PDF 的 y 向上，屏幕向下
        -(target.y - raw.y) * s,
    )
}

/// 底图灰显：就地去色（亮度按 Rec.601 权重），alpha 原样保留。
///
/// 为什么在 CPU 上做：egui 的纹理上传就是一张 RGBA，没有着色器入口。
/// 代价是每张贴图多一遍 `w*h` 乘法——只在**上传时**做一次，翻页/缩放不受影响。
///
/// 注意：只动贴到屏幕上的那份。`PageTex::color` 里存的原始像素不碰——
/// 吸管要取真彩色，吸附算的是梯度，都不该被显示开关影响。
pub(crate) fn gray_in_place(img: &mut egui::ColorImage) {
    // ColorImage 的 pixels 在新版 egui 里是私有字段，只能整体换一份出来
    let w = img.width();
    let pixels: Vec<egui::Color32> = img
        .pixels()
        .iter()
        .map(|px| {
            let (r, g, b) = (px.r() as u32, px.g() as u32, px.b() as u32);
            let y = (r * 299 + g * 587 + b * 114) / 1000;
            // 稍微压暗一点点，白纸不至于刺眼；黑线依然黑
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

/// 自验收：不开窗口，直接跑一遍「跨系统边界」的功能，打印可被外部脚本核对的标记。
///
/// 这些检查点是踩过的坑：
///   * 剪贴板：曾经只用 `ctx.copy_text`，命令发了但系统剪贴板没变
///   * 默认样式文件：写盘失败会静默降级
/// 外部脚本（scripts/selftest.ps1）会用 Get-Clipboard / 读文件独立核对，
/// 避免「自己写自己读」这种假通过。
fn run_selftest() -> i32 {
    let mut ok = true;

    // 1) 剪贴板
    // 屏幕锁定 / 被别的程序独占时 Windows 干脆不让开剪贴板（连 PowerShell 的
    // Set-Clipboard 都会失败）。这属于环境不可用，标成 SKIPPED；真正"写没写进去"
    // 由脚本用 Get-Clipboard 独立核对，不靠自己读自己。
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

    // 2) 默认样式文件（写 → 读 → 解析）；用临时文件，别覆盖用户真正的默认样式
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

/// 应用图标（256×256 PNG，编进二进制）。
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
    // 单实例（12.7）：第二次启动（双击另一个 PDF）把文件交给已开窗口后直接退出。
    // 自动化模式（截图/压测）各跑各的，不参与；KURISU_NO_SINGLE=1 可关掉。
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
    // 窗口初始尺寸；KURISU_WIN=900x600 可在调试/截图时指定（顺便验证窄窗口布局）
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
        .with_title("KURISUpdf");
    // 截图模式是自动化的，不该打扰正在用电脑的人：
    // 窗口挪到屏幕外、不抢焦点，拍完立刻退出。
    // （非要看窗口就 KURISU_SNAPSHOT_ONSCREEN=1）
    // 截图模式、压测模式都是自动化跑的：窗口挪到屏幕外，别打扰正在用电脑的人
    let automated = std::env::var("KURISU_SNAPSHOT").is_ok()
        || std::env::var("KURISU_BENCH").is_ok();
    if automated && std::env::var("KURISU_SNAPSHOT_ONSCREEN").is_err() {
        viewport = viewport
            .with_position(egui::pos2(-30000.0, -30000.0))
            .with_active(false);
    }
    // 看门狗：截图模式万一卡住（比如 GPU 初始化失败），也要自己退出，
    // 绝不把窗口/进程留在用户屏幕上等人来 kill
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

    eframe::run_native(
        "KURISUpdf",
        options,
        Box::new(|cc| {
            let mut app = PdfApp::new(cc);
            // 支持命令行直接打开 PDF：kurisupdf.exe a.pdf b.pdf（各开一个标签）
            let files: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
            for (i, path) in files.iter().enumerate() {
                let p = std::path::Path::new(path);
                if i == 0 {
                    app.open_initial(p, &cc.egui_ctx);
                } else {
                    app.open_in_tab(p, &cc.egui_ctx);
                }
            }
            // 没带命令行文件时才恢复：双击一个 PDF 打开，用户要的是那个文件
            if files.is_empty() && std::env::var("KURISU_NO_RESTORE").is_err() {
                app.restore_session(&cc.egui_ctx);
            }
            // 监听交接目录：第二个实例丢进来的 PDF 自动开新标签
            start_inbox_watcher(cc.egui_ctx.clone());
            Ok(Box::new(app))
        }),
    )
}



/// 「按参考点缩放」的取点进度。
///
/// 三步：先给基点（缩放时这个点不动），再点参考点 1 和 2，
/// 它们之间的距离就是图**新的宽度**——图的宽度和自己比，得到缩放比。
/// 这就是 CAD 里 `SCALE → 基点 → 参照` 那套动作，只是"原长度"直接取图片当前宽度。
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

/// 「存进图库」弹窗：把选中的标注抽成一个符号。
pub(crate) struct CaptureSymbolDialog {
    pub id: String,
    pub name: String,
    pub category: kurisupdf::symbols::SymbolCategory,
}

/// 文字编辑弹窗状态。
pub(crate) struct TextEditor {
    id: u64,
    text: String,
}

/// 默认样式配置文件：放在 exe 同目录，绿色软件可直接带走。
pub(crate) fn defaults_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("annot_defaults.conf"))
}

/// 自定义快捷键配置文件（与 exe 同目录，绿色版不写 APPDATA）。
pub(crate) fn shortcuts_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("kurisupdf_keys.conf"))
}

/// 造一张 240×200 的"图章"图（白底 + 黑框 + 红圈），截图演示用。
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

/// 搜索演示的"发过一次/报过一次"标记。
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

/// 存进图库的演示只做一次（`KURISU_CAPTURE_DEMO`）。
pub(crate) static CAPTURE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 按参考点缩放的演示只做一次（`KURISU_SCALE_DEMO`）。
pub(crate) static SCALE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 插入图片的演示只做一次（`KURISU_IMAGE_DEMO`）。
pub(crate) static IMAGE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 替换底图的演示只做一次（`KURISU_REPLACE_DEMO`）。
pub(crate) static REPLACE_DEMO_SEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 性能自测状态（KURISU_BENCH=1 时启用）。
struct BenchState {
    started: bool,
    frames: u32,
    sum_ms: f64,
    max_ms: f64,
}

/// 临时文件名的唯一后缀。
pub(crate) fn temp_stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 页序变动后，某个标注原来所在的页 `p` 现在在第几页。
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

/// Hsva → Color32（保持不透明）。
fn hsv_to_color32(h: egui::ecolor::Hsva) -> egui::Color32 {
    let [r, g, b] = h.to_srgb();
    egui::Color32::from_rgb(r, g, b)
}

/// 紧凑取色器：预设色块 + 小色相条 + 小型 SV 方块（约 150×170，比 egui 自带的小一半）。
/// 返回颜色是否被改动。
pub(crate) fn compact_color_button(ui: &mut egui::Ui, id: egui::Id, color: &mut egui::Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 20.0), egui::Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect.shrink(1.0), 3.0, *color);
    painter.rect_stroke(
        rect.shrink(1.0),
        3.0,
        egui::Stroke::new(1.0, egui::Color32::from_gray(140)),
        egui::StrokeKind::Inside,
    );
    let _ = id;
    let mut changed = false;
    egui::Popup::from_toggle_button_response(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_max_width(152.0);
            ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
            // 预设色（两行）
            for row in 0..2 {
                ui.horizontal(|ui| {
                    for i in 0..12 {
                        let c = PRESET_COLORS[row * 12 + i];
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
                        if resp.clicked() {
                            *color = col;
                            changed = true;
                        }
                    }
                });
            }

            let mut hsva =
                egui::ecolor::Hsva::from_srgb([color.r(), color.g(), color.b()]);
            // SV 方块 96×80
            let (sv_rect, sv_resp) =
                ui.allocate_exact_size(egui::vec2(110.0, 80.0), egui::Sense::click_and_drag());
            {
                let p = ui.painter_at(sv_rect);
                let hue = hsva.h;
                let white = egui::Color32::WHITE;
                let hue_col = hsv_to_color32(egui::ecolor::Hsva::new(hue, 1.0, 1.0, 1.0));
                let black = egui::Color32::BLACK;
                let mut mesh = egui::Mesh::default();
                let v = |p: egui::Pos2, c: egui::Color32| egui::epaint::Vertex {
                    pos: p,
                    uv: egui::epaint::WHITE_UV,
                    color: c,
                };
                let (x0, y0, x1, y1) = (sv_rect.min.x, sv_rect.min.y, sv_rect.max.x, sv_rect.max.y);
                mesh.vertices = vec![
                    v(egui::pos2(x0, y0), white),
                    v(egui::pos2(x1, y0), hue_col),
                    v(egui::pos2(x1, y1), black),
                    v(egui::pos2(x0, y1), black),
                ];
                mesh.indices = vec![0, 1, 2, 0, 2, 3];
                p.add(egui::Shape::mesh(mesh));
                // 当前色小圈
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
            // 色相条 110×12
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
        });
    changed
}

/// 全部功能与快捷键（设置菜单里的「快捷键与全部功能」面板就渲染这张表）。
/// 只写实际存在的绑定；没有快捷键的写 "—"。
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

/// 取色目标。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickTarget {
    Stroke,
    Fill,
}

/// 填充/描边的预设颜色（常见标注色，按色相排列，两行）。
const PRESET_COLORS: [[u8; 3]; 24] = [
    [0, 0, 0],
    [64, 64, 64],
    [128, 128, 128],
    [192, 192, 192],
    [255, 255, 255],
    [255, 0, 0],
    [255, 102, 0],
    [255, 204, 0],
    [255, 255, 0],
    [153, 204, 0],
    [0, 204, 0],
    [0, 153, 102],
    [0, 204, 204],
    [0, 153, 255],
    [0, 0, 255],
    [102, 0, 204],
    [204, 0, 204],
    [255, 0, 102],
    [153, 51, 0],
    [222, 184, 135],
    [255, 230, 204],
    [204, 232, 255],
    [217, 255, 204],
    [255, 221, 221],
];

/// 1 毫米 = 多少 PDF pt（PDF 单位就是 1/72 英寸）。
pub(crate) const MM_TO_PT: f32 = 72.0 / 25.4;

/// 建筑制图标准的尺寸标注参数（GB/T 50001-2010、GB/T 50104、ISO 129-1），单位毫米。
pub mod dimstd {
    /// 尺寸数字字高（A3 图幅常用 3.5）
    pub const TEXT_MM: f32 = 3.5;
    /// 尺寸界线与被注图形的间隙
    pub const WITNESS_GAP_MM: f32 = 2.0;
    /// 尺寸界线越过尺寸线的长度
    pub const WITNESS_OVER_MM: f32 = 2.0;
    /// 45° 起止斜线的总长（2~3mm，取 2.5）
    pub const TICK_MM: f32 = 2.5;
    /// 数字与尺寸线的间距
    pub const TEXT_GAP_MM: f32 = 1.0;
    /// 尺寸线与被注图形的距离（折线/多边形的分段尺寸用）
    ///
    /// 太近会和图形轮廓并成"双线"，看不出是尺寸线；建筑图里相邻尺寸线一般隔 7~10mm。
    pub const DIM_LINE_GAP_MM: f32 = 8.0;
}

/// 预渲染的图标尺寸（每个都单独超采样生成，见 assets/make_app_icon.py）。
pub static APP_ICON_SIZES: &[u32] = &[16, 24, 32, 48, 64, 96, 128, 256];

/// 区域渲染的排障日志（`KURISU_REGION_LOG=1` 或 `KURISU_TIMING=1` 时打开）。
/// `KURISU_PAN_DEMO` 用到的帧计数。
pub(crate) static PAN_DEMO_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 区域图缓存被 `KURISU_NO_REGION_CACHE=1` 关掉时返回 false（做对照实验用）。
pub(crate) fn region_cache_enabled() -> bool {
    std::env::var("KURISU_NO_REGION_CACHE").is_err()
}

pub(crate) fn region_log() -> bool {
    std::env::var("KURISU_REGION_LOG").is_ok() || std::env::var("KURISU_TIMING").is_ok()
}

/// 取对应尺寸的图标 PNG 字节。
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

/// 由比例尺来源说明推断设置面板该选中哪一种方式。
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

/// 比例尺的两种确定方式。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScaleMode {
    /// 在图纸上量取两点 + 输入实际长度
    Measure,
    /// 直接选/填图纸比例 1:N
    Pick,
}

/// 数字输入框悬停时的光标。
/// egui 的 DragValue 默认给"左右箭头"（暗示可拖宽度），但这里是填数字/文本，
/// 统一改成 I 型光标，和文本框一致。
pub(crate) fn num_cursor(resp: &egui::Response) -> &egui::Response {
    if resp.hovered() {
        resp.ctx.set_cursor_icon(egui::CursorIcon::Text);
    }
    resp
}

/// 空画布上点一下，是不是应该弹"打开文件"。抽成纯函数方便测。
pub(crate) fn empty_click_opens(has_doc: bool, clicked: bool) -> bool {
    !has_doc && clicked
}

/// 关窗口时要不要弹"有未保存的改动"。抽成纯函数方便测。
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

/// 角度归一化到 (-π, π]。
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

/// 页面第一次出现时先按这个宽度快速渲染一版（小于此宽度直接按需要的来）。
/// 单页位图的宽度硬上限（像素）。
pub(crate) const MAX_RENDER_W: i32 = 8000;
/// 单页整页位图的像素上限 / 所有页面位图总和的像素上限。
///
/// 上限不是拍脑袋定的：只看宽度的话 A1 宽 8000 就是 90MP / 360MB；
/// 连续模式翻几十页时旧页不清又会把内存堆到几百 MB。
/// 数值按**物理内存**自动选档（见 `mem`），低内存机器减半：
/// 单页 16MP→10MP、缓存 40MP→16MP。`KURISU_RENDER_MP` / `KURISU_CACHE_MP` 可覆盖。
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
pub(crate) const FAST_PREVIEW_W: i32 = 900; // 仅用于"深度放大时先给一屏"的下限，见 first_render_width

/// 已有纹理够清就不重画：宽度达到需要的这个比例就算够用，避免轻微缩放反复渲染。
pub(crate) const REUSE_RATIO: f32 = 0.92;

/// 工具栏图标按钮的边长。
pub(crate) const ICON_BTN: f32 = 26.0;

/// 普通绘图工具（不含 选择/手型/选字，也不含测量类——它们各自成组）。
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

/// 工具栏按钮要执行的命令。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cmd {
    Open,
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
    /// 底图转灰度（写进新文件，别的阅读器打开也是灰的）
    GrayBase,
    /// 换一份底图，标注留在原地（图纸改版）
    ReplaceBase,
    /// 插入图片（存进 <pdf>.kurisu-assets，侧车只记哈希）
    InsertImage,
    Delete,
    Clear,
    Snap,
    List,
    /// 建筑图库面板（门窗等符号）
    Symbols,
    /// 图章与签名面板（文字章 / 图片章）
    Stamps,
    Csv,
    /// 导出标注清单 CSV（整改单）
    AnnotListCsv,
    Theme,
    Settings,
    Help,
    SaveAs,
    SaveAsEncrypted,
    ExportImages,
    /// 批量处理：合并 / 批量导出图片 / 批量写回标注 / 批量加密
    MergePdfs,
    BatchExportImages,
    BatchWriteBack,
    BatchEncrypt,
    ExtractPages,
    SplitPages,
    InsertBlankPage,
    InsertPagesFrom,
    DeletePage,
    RotatePage,
    /// 高亮 / 删除线：作用于当前选中的文字
    MarkText(annotations::TextMarkKind),
    /// 打开「快捷键与全部功能」面板
    Shortcuts,
    /// 两版图纸对比（A/B 两份 PDF）
    CompareVersions,
    /// 表单填写（AcroForm）面板
    Forms,
    /// 自定义快捷键窗口
    KeymapEditor,
    /// 可选的文件关联（写 HKCU）
    AssociatePdf,
    UnassociatePdf,
    CloseTab,
    NextTab,
    PrevTab,
    SelectAll,
    CopyAnnots,
    PasteAnnots,
}

/// 工具栏上的下拉菜单。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MenuKind {
    File,
    Edit,
    Pages,
    /// 设置：比例尺、快捷键一览、主题、帮助
    Settings,
}

/// 工具栏里的一个格子。
#[derive(Clone, Debug)]
pub(crate) enum TKind {
    Icon {
        icon: &'static str,
        tip: &'static str,
        cmd: Cmd,
        enabled: bool,
        active: Option<bool>,
    },
    /// 竖直分隔线（组间）
    Sep,
    /// 上一页 / 页码 / 下一页
    PageNav,
    /// 缩放百分比（点击出菜单）
    Zoom,
    /// 搜索框
    Search,
    /// 图标按钮 + 下拉菜单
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

/// 把分组折成若干行：先求最少行数，再按"每行尽量等宽"重排，
/// 避免出现「第一行挤满、第二行只剩几个」的难看结果。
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





/// 页面结构变化，用于把标注的页码跟着挪。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageChange {
    None,
    /// 在第 at 页之前插入了 n 页
    Insert { at: usize, n: usize },
    /// 删除了第 at 页
    Delete { at: usize },
    /// 第 from 页移动到了 to
    Move { from: usize, to: usize },
}

/// 「提取/拆分页面」的小对话框。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageDialogMode {
    Extract,
    Split,
}

pub(crate) struct PageDialog {
    mode: PageDialogMode,
    /// 页码范围，如 `1-3,5`
    range: String,
    /// 拆分时每个文件几页
    per_file: i32,
    error: Option<String>,
}

/// 密码输入框的用途。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PwdMode {
    /// 打开加密 PDF
    Unlock,
    /// 另存为一份加密 PDF
    NewPassword,
}

/// 密码输入框。
pub(crate) struct PwdDialog {
    path: std::path::PathBuf,
    text: String,
    message: String,
    mode: PwdMode,
    /// 批量加密：要加密的文件列表 + 输出目录（`Some` 时确定后走批量）
    batch: Option<(Vec<std::path::PathBuf>, std::path::PathBuf)>,
}


pub(crate) use doc_state::{DocState, LoupeTex, PageTex, RegionTex, Tab, WorkingDoc};

struct PdfApp {
    pdfium: Option<&'static Pdfium>,
    doc: Option<Arc<PdfDocument<'static>>>,
    page_index: usize,
    page_count: usize,
    /// 每页尺寸（PDF 点）：(宽, 高)
    page_dims: Vec<(f32, f32)>,
    /// 哪些页的尺寸是真问过 pdfium 的（其余按第一页估，翻到再取准）
    dims_known: Vec<bool>,
    /// 哪些页的 PDF 自带标注已经读过（懒加载：翻到哪页读哪页）
    pdf_annots_scanned: std::collections::HashSet<usize>,
    /// PDF 标注的颜色（/C）：key = (路径, 修改时间, 大小)。
    ///
    /// pdfium 对带外观流的高亮/FreeText 读不出 /C（会返回失败），
    /// pdfium-render 的回退又把标注当页面对象读，结果是黑色——用户看到"高亮全变灰"。
    /// 直接从对象字典读 /C，整份文件只解析一次。
    pdf_annot_colors: Option<(
        std::path::PathBuf,
        std::time::SystemTime,
        u64,
        Vec<annotations::PageAnnots>,
    )>,
    /// 渲染缩放比例，1.0 = 72 DPI
    scale: f32,
    /// 单页模式的平移偏移
    offset: egui::Vec2,
    /// 连续模式的滚动位置（文档顶部为 0）
    scroll_y: f32,
    /// 后台渲染器（整页）
    renderer: render::Renderer,
    /// 后台区域渲染器（独立线程：不排在整页渲染后面）
    region_renderer: render::RegionRenderer,
    /// 建筑图库（内置符号 + 用户目录）
    symbols: kurisupdf::symbols::SymbolLibrary,
    /// 已渲染页面纹理缓存
    page_textures: HashMap<usize, PageTex>,
    /// 流式分条渲染的暂存区（收齐整页后挪进 page_textures）
    streaming_page: HashMap<usize, PageTex>,
    /// 深度放大时的**区域图**：只画视口那一块，1:1 屏幕像素（见 pdfffi）
    region_tex: HashMap<usize, RegionTex>,
    /// 区域图缓存：深度放大时来回平移不用重渲（按像素总量设上限）
    region_cache: kurisupdf::regioncache::RegionCache,
    /// 这一帧要贴的缓存块（`region_request_if_needed` 记下，`collect_render` 里贴）
    region_cache_hit: Option<(usize, Region)>,
    /// 已发起但未完成的区域渲染请求：page -> (区域, 宽度)
    region_requested: HashMap<usize, (Region, i32)>,
    /// 放大镜专用的高分辨率小块（自己一条线程、自己一份文档句柄）
    loupe_renderer: render::RegionRenderer,
    /// 放大镜的小块纹理（只留最近一块）
    loupe_tex: Option<LoupeTex>,
    /// 已发出、还没回来的放大镜请求
    loupe_requested: Option<(usize, Region, i32)>,
    /// 本帧 `paint_loupe` 想要的放大镜区域（绘制是 `&self`，只能先记账）
    loupe_want: std::cell::Cell<Option<(usize, Region, i32)>>,
    /// 放大镜已经多久没出现了（多久没出现就把它那条线程的文档句柄放掉）
    loupe_idle_since: Option<std::time::Instant>,
    /// 当前页缺 CPU 像素（吸附/吸管要用）：需要补渲一次
    color_refill: Option<usize>,
    /// 区域渲染不可用（打不开第二份文档 / 一直没结果）：退回整页渲染
    region_unavailable: bool,
    /// 区域请求发出的时间，用来判断"等了太久"
    region_sent_at: Option<std::time::Instant>,
    /// 连续"等了太久又一条结果都没回"的次数。结果一回就清零
    region_stall: u32,
    /// 等多久算"太久"：按实测往返动态放宽，大图纸上 3 秒根本不够
    region_wait_s: f32,
    /// 硬失败（区域渲染明确返回失败：打不开第二份文档 / 页面带 /Rotate）。
    /// 这种才值得"整份文档都别试了"；单纯的慢不算
    region_hard_fail: bool,
    /// 最近一次区域图往返毫秒（只用于日志与放宽等待阈值）
    region_rtt_ms: u32,
    /// 上一次"自动重试区域渲染"的时间（兜底用，见 collect_render）
    region_retry_at: Option<std::time::Instant>,
    /// 同上，但吸附函数是 `&self`，只能先记在 Cell 里
    color_refill_cell: std::cell::Cell<Option<usize>>,
    /// 已发起但未完成的渲染请求：page -> 请求宽度
    requested: HashMap<usize, i32>,
    /// 整页渲染失败后的退避时间：(page, width) -> 下次允许重试的时刻
    render_retry_at: HashMap<(usize, i32), std::time::Instant>,
    /// 渲染失败过、还没成功过的页：画布上要看得见地说明，而不是一片空白
    render_failed: std::collections::HashSet<usize>,
    /// 底图灰显：把 PDF 页面去色，让自己画的红色标注跳出来
    gray_base: bool,
    /// 自动编号：每帧按当前设置算一遍（不存进标注，增删拖动自动接号）
    seq_nums: HashMap<u64, u32>,
    /// 插入图片的纹理缓存：`(内容哈希, 是否正片叠底)` → 贴图。
    /// 同一张图可能同时以两种叠加方式出现，所以按模式分开存。
    img_tex: HashMap<(String, bool), egui::TextureHandle>,
    /// 最近一次改缩放的时刻：正在缩放时不要一路重渲整页（见 request_single）
    zoom_at: Option<std::time::Instant>,
    /// 上一帧视口尺寸（用于发起渲染请求）
    last_viewport: egui::Rect,
    sidebar: sidebar::Sidebar,
    show_sidebar: bool,
    continuous_mode: bool,
    search: search::SearchState,
    /// 后台搜索线程（文本层缓存按 doc_gen 失效）
    search_service: search::SearchService,
    /// 标注集合与工具状态
    annot: AnnotStore,
    /// 交互临时状态
    drag: Option<DragState>,
    /// 性能自测（KURISU_BENCH=1）
    bench: Option<BenchState>,
    /// 文字编辑弹窗
    text_editor: Option<TextEditor>,
    /// 快照模式帧计数（KURISU_SNAPSHOT=<png 路径>）
    snap_frames: u32,
    /// 属性悬浮窗上一帧的屏幕矩形（用于判断指针是否落在窗上）
    props_rect: Option<egui::Rect>,
    /// 文字编辑窗上一帧的屏幕矩形
    editor_rect: Option<egui::Rect>,
    /// 右键菜单的屏幕矩形（本帧）
    menu_rect: Option<egui::Rect>,
    /// 是否叠加显示 PDF 自带的标注
    show_pdf_annots: bool,
    /// 标定时两点的第一点（等第二点）
    calib_first: Option<(usize, Pt)>,
    /// 按参考点缩放：正在点选的三个点
    scale_ref: Option<ScaleRefPick>,
    /// 「存进图库」弹窗
    capture_symbol: Option<CaptureSymbolDialog>,
    /// 正从图库面板拖出来的符号 id（松手即落位）
    drag_symbol: Option<String>,
    /// 已经写过"干净退出"标记（关窗那一帧只写一次）
    clean_exit_saved: bool,
    /// 上次写出去的会话 JSON（一样就不重复写盘）＋ 上次写盘时刻
    session_json: Option<String>,
    session_at: Option<std::time::Instant>,
    /// 标定弹窗
    calib_dialog: Option<(usize, Pt, Pt, String)>,
    /// 当前打开的 PDF 路径（写回用）
    doc_path: Option<std::path::PathBuf>,
    /// 标注自动保存状态
    save_path: Option<std::path::PathBuf>,
    save_dirty: Option<std::time::Instant>,
    /// 自动保存失败状态：指数退避的下一时刻 + 连续失败次数 + 常驻提示文字
    autosave_retry_at: Option<std::time::Instant>,
    autosave_failures: u32,
    autosave_error: Option<String>,
    /// 上次保存时的结构哈希
    saved_hash: u64,
    /// 尺寸标注的第一点
    dim_first: Option<(usize, Pt)>,
    /// 点选式测量（角度/半径/坐标）已经点下的点
    pending_pick: Option<(Tool, usize, Vec<Pt>)>,
    /// 吸附命中点（PDF 坐标），用于画反馈
    snap_hint: Option<(usize, Pt)>,
    /// 吸附开关
    snap_enabled: bool,
    /// 本帧修饰键（吸附/正交判断用）
    last_modifiers: egui::Modifiers,
    /// 「需要 PDFium」引导窗是否已被用户关掉
    pdfium_help_dismissed: bool,
    /// 视图旋转（0/90/180/270，顺时针）
    rotation: u16,
    /// 设置面板是否展开
    show_settings: bool,
    /// 建筑图库面板是否打开
    show_symbols: bool,
    /// 图章面板是否打开 / 输入框里的文字 / 等待在画布上落位的图章文字
    show_stamps: bool,
    stamp_text: String,
    pending_stamp: Option<String>,
    /// 已从图库选中、等待在画布上落位的符号 id
    pending_symbol: Option<String>,
    /// 图库面板当前分类筛选
    symbol_category: Option<kurisupdf::symbols::SymbolCategory>,
    /// 深色主题
    theme_dark: bool,
    /// 是否已把窗口标题推给系统（只推一次）
    title_sent: bool,
    /// 是否已经接管窗口边框（只做一次）
    frame_ready: bool,
    /// 设置面板里的「图纸比例 1:N」
    scale_ratio: f32,
    /// 比例尺用哪种方式确定（设置面板里的两个选项）
    scale_mode: ScaleMode,
    /// 打开文档的时刻（KURISU_TIMING 用来量首页出图耗时）
    opened_at: Option<std::time::Instant>,
    /// 吸管：点击画布取色后填到这里（None = 不在取色）
    pick_color: Option<PickTarget>,
    /// 打开对话框在后台线程跑（阻塞式对话框会把这一帧卡住：界面不重绘，
    /// 最大化过渡/对话框抢焦点时标题栏就会画出残帧）。
    open_dialog_rx: Option<std::sync::mpsc::Receiver<Option<std::path::PathBuf>>>,
    /// 应用图标纹理（按像素尺寸分档缓存，取最接近的预渲染版本，任何 DPI 都不糊）
    app_icon_tex: HashMap<u32, egui::TextureHandle>,
    /// 空画布被点了一下：本帧结束后弹"打开文件"
    open_requested: bool,
    /// 「快捷键与全部功能」面板
    show_shortcuts: bool,
    /// 该面板的搜索关键字
    shortcuts_filter: String,
    /// 文档代次：切换文件/标签时 +1，用来丢弃旧的渲染结果
    doc_gen: u64,
    /// 页面尺寸变化计数（缓存 page_tops 用；只在页尺寸/旋转/缩放/换文档时失效）
    dims_rev: u64,
    /// 连续模式页顶位置缓存：((doc_gen, dims_rev, rotation, scale_bits), tops)
    page_tops_cache: std::cell::RefCell<Option<((u64, u64, u16, u32), std::rc::Rc<Vec<f32>>)>>,
    /// 打开的标签页
    tabs: Vec<Tab>,
    /// 当前标签页下标
    active_tab: usize,
    /// 标注内部剪贴板（复制/粘贴标注用）
    annot_clip: Vec<(Shape, Style, usize)>,
    /// 加密 PDF 的密码（当前文档）
    password: Option<String>,
    /// 内存工作副本（当前文档）
    working: Option<WorkingDoc>,
    /// 关标签时「有未保存改动」要确认的标签下标
    pending_close: Option<usize>,
    /// 关窗口时「有未保存改动」要确认
    close_confirm: bool,
    /// 已经确认过，下一帧直接退出
    close_allowed: bool,
    /// 等 PDFium 锁空出来再打开的路径（不在 UI 线程等锁）
    pending_open: Option<PathBuf>,
    /// 用户一次拖进来多个 PDF：排队一个一个开
    pending_open_queue: std::collections::VecDeque<PathBuf>,
    /// 等锁重试的视图重载（页面编辑生成临时镜像后）
    pending_view_reload: Option<(PathBuf, Option<String>)>,
    /// 等锁重试的替换底图
    pending_replace_base: Option<PathBuf>,
    /// 关窗口时后台写盘的接收端（保存完自动退出，不卡 UI）
    close_save_rx: Option<
        std::sync::mpsc::Receiver<(Result<(), String>, Option<WorkingDoc>)>,
    >,
    /// 与保存线程共享的工作副本槽：线程 panic / spawn 失败时从这里捡回
    close_save_slot: Option<crate::app_files::SaveSlot>,
    /// 渲染线程启动失败的提示是否已经弹过
    render_spawn_warned: bool,
    /// 后台导出 PNG 的结果（导出大图纸时不能把 UI 卡住）
    export_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    /// 上次检查单实例交接目录的时刻
    inbox_poll_at: Option<std::time::Instant>,
    /// 两版图纸对比窗口状态
    compare: Option<compare::CompareState>,
    /// 自定义快捷键（默认 + 配置文件覆盖）
    shortcuts: shortcuts::ShortcutMap,
    /// 自定义快捷键窗口是否打开 / 正在等待按新键的动作
    show_keymap: bool,
    key_capture: Option<shortcuts::Action>,
    /// 加密 PDF 的密码输入框
    pwd_dialog: Option<PwdDialog>,
    /// 提取 / 拆分页面对话框
    page_dialog: Option<PageDialog>,
    /// 已应用的主题（避免每帧重设 visuals）
    theme_applied: Option<bool>,
    /// 界面缩放
    ui_scale: f32,
    /// 设备的像素比（每帧从 ctx 取一次，供 &self 的方法用）
    ppp: f32,
    /// 是否显示标注列表面板
    show_annot_list: bool,
    /// 表单填写窗口是否打开（表单字段懒加载，打开时才解析 AcroForm）
    show_forms: bool,
    /// 表单字段模型（当前文档）
    forms: Vec<kurisupdf::form::FormField>,
    /// 表单字段是否已经解析
    forms_loaded: bool,
    /// 表单模型有还没写回工作副本的改动
    forms_dirty: bool,
    /// 当前选中的表单字段下标
    form_selected: Option<usize>,
    /// 是否显示帮助浮层
    show_help: bool,
    /// 本帧指针位置/按下状态（用于在帧末统一设置光标）
    pointer_pos: Option<egui::Pos2>,
    pointer_down: bool,
    /// 叠在一起的候选列表（单击后弹出，选完关掉）
    pick_list: Option<PickList>,
    /// 这次按下命中的整叠标注（没拖动才转成 `pick_list`）
    pick_press: Option<PickList>,
    /// 候选列表里正被指着的那个：画布上要亮出来（否则列表里两个「矩形」分不清谁是谁）
    pick_hover: Option<u64>,
    /// 手型工具的自定义光标
    cursors: HandCursors,
    /// 状态提示的显示时间（用于淡出）
    status_time: Option<std::time::Instant>,
    /// 属性窗「更多」是否展开
    props_more: bool,
    /// 属性窗上次停在图形的哪一侧（0上 1下 2右 3左），用于防抖动
    props_slot: usize,
    /// 文字选中工具的状态
    textsel: textsel::TextSel,
    /// 每页字符边界缓存（文字选中用）
    chars_cache: HashMap<usize, std::sync::Arc<Vec<textsel::CharBox>>>,
    status: String,
}

/// 鼠标拖拽的临时状态。
pub(crate) struct DragState {
    kind: DragKind,
}

/// 「这里叠了好几个标注」时的候选列表。
///
/// `at` 是弹层锚点（按下时的屏幕位置），`ids` 是候选标注 id，**最上层在前**。
/// 按下时先存一份（`pick_press`），松开时没拖动才真的弹出来；
/// 所以拖动一个大框不会一路上被列表挡着。
pub(crate) struct PickList {
    pub(crate) at: egui::Pos2,
    pub(crate) ids: Vec<u64>,
    /// 按下时的 PDF 坐标：松开时靠它判断刚才到底是「单击」还是「拖了一下」
    pub(crate) press: Pt,
}

#[derive(Clone)]
pub(crate) enum DragKind {
    /// 正在拖出一个新形状
    Drawing,
    /// 正在移动选中的标注（可能多个）
    Moving { ids: Vec<u64>, last: Pt },
    /// 正在框选
    Band { page: usize, start: Pt, cur: Pt },
    /// 正在拖拽某个控制点（顶点编辑）
    Vertex { id: u64, idx: usize },
    /// 正在拖拽线段/箭头的单弧线手柄
    Arc { id: u64 },
    /// 正在拖拽折线/多边形某条边的中点（调曲率）
    EdgeBulge { id: u64, edge: usize },
    /// 正在拖旋转手柄
    Rotate {
        id: u64,
        base_ang: f32,
        base_rot: f32,
    },
    /// 正在拖测量/面积文字（调它相对图形的位置）
    LabelMove {
        id: u64,
        start_off: Pt,
        start_pt: Pt,
    },
}


#[cfg(test)]
mod dash_tests;
