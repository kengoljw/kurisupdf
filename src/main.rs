//! kurisupdf — 绿色版 PDF 图纸批注与测量工具
//!
//! 阶段 2：浏览核心 —— 缩略图/书签侧栏、文本搜索、连续滚动模式。

// 发布版是 GUI 子系统：双击时不会先弹一个黑色命令行窗口。
// debug 版保留命令行（`cargo run` 时的日志、`--selftest` 的输出都在那儿）。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_cmds;
mod app_dialogs;
mod app_files;
mod app_input;
mod app_props;
mod app_render;
mod app_view;
mod app_ui;
mod clipboard;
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

use kurisupdf::annotations::{fmt_value, pt2_to_units, pt_to_units,
    self, AnchorStyle, AnnotStore, BlendMode, LayerMove, LineStyle, PinPos, Pt, Shape, Style, SubSel,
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
static SNAP_SAVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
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
fn loupe_uv(center: Pt, ext: f32, w_pt: f32, h_pt: f32) -> egui::Rect {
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
fn loupe_cross_offset(raw: Pt, target: Pt, scale: f32, zoom: f32) -> egui::Vec2 {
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

fn locate_pdfium() -> Option<PathBuf> {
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

/// 控制台相关。
///
/// 发布版用 `windows_subsystem = "windows"`（GUI 子系统），双击 exe 不会先弹一个
/// 黑框；代价是程序没有控制台，`println!` 无处可去、panic 也看不见。
/// 这里补两件事：
///
/// - `attach_parent()`：以命令行方式跑（`kurisupdf.exe --selftest`）时挂回父控制台，
///   输出照旧能看见/被管道抓走（PowerShell 重定向时句柄本来就有，直接返回）
/// - `install_panic_log()`：panic 追加写到 `%TEMP%\kurisupdf-panic.log`，
///   重启后还能查为什么崩了（绿色软件不往注册表/程序目录写东西）
mod console {
    #[cfg(all(windows, not(debug_assertions)))]
    mod imp {
        use std::ffi::c_void;

        type Handle = *mut c_void;
        const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
        const STD_ERROR_HANDLE: u32 = -12i32 as u32;
        const ATTACH_PARENT_PROCESS: u32 = -1i32 as u32;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        const OPEN_EXISTING: u32 = 3;

        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(which: u32) -> Handle;
            fn SetStdHandle(which: u32, handle: Handle) -> i32;
            fn AttachConsole(pid: u32) -> i32;
            fn CreateFileW(
                name: *const u16,
                access: u32,
                share: u32,
                sa: *mut c_void,
                disposition: u32,
                flags: u32,
                template: Handle,
            ) -> Handle;
        }

        fn invalid(h: Handle) -> bool {
            h.is_null() || h as isize == -1
        }

        pub fn attach_parent() {
            unsafe {
                // 句柄已经有效（从控制台启动，或被 PowerShell 重定向到管道）就不用管
                if !invalid(GetStdHandle(STD_OUTPUT_HANDLE)) {
                    return;
                }
                if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                    return; // 没有父控制台（双击），安静退出
                }
                let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
                let h = CreateFileW(
                    name.as_ptr(),
                    GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                );
                if invalid(h) {
                    return;
                }
                // Rust 的 stdout/stderr 每次写入都重新取句柄，所以 SetStdHandle 立刻生效
                SetStdHandle(STD_OUTPUT_HANDLE, h);
                SetStdHandle(STD_ERROR_HANDLE, h);
            }
        }
    }

    #[cfg(not(all(windows, not(debug_assertions))))]
    mod imp {
        /// debug 版本来就是命令行子系统，控制台现成的。
        pub fn attach_parent() {}
    }

    pub use imp::attach_parent;

    /// 装一个"上一次机会"异常过滤器：崩的时候把异常码、出错地址、模块+偏移写进
    /// `%TEMP%\kurisupdf-crash.log`，然后照常让系统处理。
    ///
    /// 为什么需要：pdfium 里的 `CHECK` 失败是直接 `__debugbreak()`，
    /// 表现成"程序突然没了"，Rust 的 panic 钩子抓不到，release 版又没有控制台。
    pub fn install_crash_log() {
        #[cfg(windows)]
        {
            #[repr(C)]
            struct ExceptionRecord {
                code: u32,
                flags: u32,
                record: *mut std::ffi::c_void,
                address: *mut std::ffi::c_void,
                number_parameters: u32,
                _pad: u32,
                information: [usize; 15],
            }
            #[repr(C)]
            struct ExceptionPointers {
                record: *mut ExceptionRecord,
                context: *mut std::ffi::c_void,
            }

            type Handler = unsafe extern "system" fn(*mut ExceptionPointers) -> i32;

            #[link(name = "kernel32")]
            extern "system" {
                fn AddVectoredExceptionHandler(first: u32, handler: Handler) -> *mut std::ffi::c_void;
                fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut isize) -> i32;
                fn GetModuleFileNameW(module: isize, buf: *mut u16, size: u32) -> u32;
                fn RtlCaptureStackBackTrace(frames_to_skip: u32, frames_to_capture: u32, frames: *mut usize, hash: *mut u32) -> u16;
            }

            /// 地址 → 「模块名+偏移」，崩了以后能看出是哪个 dll、哪一段。
            unsafe fn where_is(addr: usize) -> String {
                let mut module: isize = 0;
                if unsafe { GetModuleHandleExW(0x4, addr as *const u16, &mut module) } == 0
                    || module == 0
                {
                    return format!("0x{addr:x}");
                }
                let mut buf = [0u16; 260];
                let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) };
                let path = if n > 0 {
                    String::from_utf16_lossy(&buf[..n as usize])
                } else {
                    String::from("?")
                };
                let name = std::path::Path::new(&path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or(path);
                format!("{name}+0x{:x}", addr.wrapping_sub(module as usize))
            }

            unsafe extern "system" fn handler(info: *mut ExceptionPointers) -> i32 {
                const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
                if info.is_null() {
                    return EXCEPTION_CONTINUE_SEARCH;
                }
                let record = unsafe { &*(*info).record };
                // 只看真正会弄死进程的那几类（C++ 异常之类每次都有一堆）
                const FATAL: [u32; 5] = [
                    0xc000_0005, // 访问冲突
                    0x8000_0003, // 断点（pdfium 的 CHECK 失败走这个）
                    0xc000_0409, // 快速失败 / 堆检查
                    0xc000_001d, // 非法指令
                    0xc000_00fd, // 栈溢出
                ];
                if !FATAL.contains(&record.code) {
                    return EXCEPTION_CONTINUE_SEARCH;
                }
                let addr = record.address as usize;
                // 出错的地址属于哪个模块？（比只给一个地址有用得多）
                let mut module: isize = 0;
                let mut name = String::from("?");
                let mut offset = 0usize;
                unsafe {
                    if GetModuleHandleExW(0x4, addr as *const u16, &mut module) != 0 && module != 0 {
                        let mut buf = [0u16; 260];
                        let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32);
                        if n > 0 {
                            let path = String::from_utf16_lossy(&buf[..n as usize]);
                            name = std::path::Path::new(&path)
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or(path);
                        }
                        offset = addr.wrapping_sub(module as usize);
                    }
                }
                use std::io::Write;
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                // 调用栈：不看栈就不知道是"我们调用的方式不对"还是"它自己内部炸了"
                let mut frames = [0usize; 40];
                let n = unsafe { RtlCaptureStackBackTrace(0, 40, frames.as_mut_ptr(), std::ptr::null_mut()) };
                let mut stack = String::new();
                for f in frames.iter().take(n as usize) {
                    stack.push_str("\n    ");
                    stack.push_str(&unsafe { where_is(*f) });
                }
                let path = std::env::temp_dir().join("kurisupdf-crash.log");
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path)
                {
                    let _ = writeln!(
                        f,
                        "[unix {stamp}] code=0x{:08x} addr=0x{:x} module={} +0x{:x} params={:?}\n  stack:{stack}",
                        record.code,
                        addr,
                        name,
                        offset,
                        &record.information[..(record.number_parameters.min(15) as usize)]
                    );
                }
                EXCEPTION_CONTINUE_SEARCH
            }

            unsafe {
                // 1 = 最先调用（除了调试器），这样我们自己先看到
                AddVectoredExceptionHandler(1, handler);
            }
        }
    }

    /// panic 写进 `%TEMP%\kurisupdf-panic.log`（带时间戳），再交给默认钩子。
    pub fn install_panic_log() {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            use std::io::Write;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let path = std::env::temp_dir().join("kurisupdf-panic.log");
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = writeln!(f, "[unix {stamp}] {info}");
            }
            // 有控制台（debug 版 / 命令行启动）时照旧打到 stderr
            eprintln!("{info}");
            default(info);
        }));
    }

    /// 崩溃日志放哪（和 `install_crash_log` 里写的是同一个文件）。
    pub fn log_path() -> std::path::PathBuf {
        std::env::temp_dir().join("kurisupdf-crash.log")
    }

    /// 当前进程里已经加载的同名模块，返回它们的完整路径。
    ///
    /// 为什么要有这个：一个进程里出现**两份 pdfium** 就是未定义行为——
    /// 用 A 建出来的对象交给 B 的函数用，B 的全局表是空的，读出来是空指针，
    /// 于是崩在 `pdfium.dll+0x…` 里一串莫名其妙的地方。T450 那次 0xc0000005
    /// 就怀疑是这个。这里按文件名数一遍，有几份一目了然。
    #[cfg(windows)]
    pub fn loaded_modules_named(want: &str) -> Vec<String> {
        #[repr(C)]
        struct ModuleEntry32W {
            size: u32,
            module_id: u32,
            process_id: u32,
            global_usage: u32,
            process_usage: u32,
            base: *mut u8,
            base_size: u32,
            module: isize,
            name: [u16; 256],
            path: [u16; 260],
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
            fn Module32FirstW(snap: isize, entry: *mut ModuleEntry32W) -> i32;
            fn Module32NextW(snap: isize, entry: *mut ModuleEntry32W) -> i32;
            fn CloseHandle(h: isize) -> i32;
            fn GetCurrentProcessId() -> u32;
        }
        const TH32CS_SNAPMODULE: u32 = 0x0000_0008;
        const TH32CS_SNAPMODULE32: u32 = 0x0000_0010;

        let mut found = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(
                TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32,
                GetCurrentProcessId(),
            );
            if snap == -1 {
                return found;
            }
            let mut entry: ModuleEntry32W = std::mem::zeroed();
            entry.size = std::mem::size_of::<ModuleEntry32W>() as u32;
            let mut ok = Module32FirstW(snap, &mut entry) != 0;
            while ok {
                let n = entry
                    .name
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.name.len());
                let name = String::from_utf16_lossy(&entry.name[..n]);
                if name.eq_ignore_ascii_case(want) {
                    let m = entry
                        .path
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(entry.path.len());
                    found.push(String::from_utf16_lossy(&entry.path[..m]));
                }
                entry.size = std::mem::size_of::<ModuleEntry32W>() as u32;
                ok = Module32NextW(snap, &mut entry) != 0;
            }
            CloseHandle(snap);
        }
        found
    }

    #[cfg(not(windows))]
    pub fn loaded_modules_named(_want: &str) -> Vec<String> {
        Vec::new()
    }

    /// 打开崩溃日志。没有这个文件就先建一个空的——用户点了"查看日志"却没反应
    /// 比看不到日志更让人困惑。
    pub fn open_log() -> bool {
        let path = log_path();
        if !path.exists() {
            let _ = std::fs::write(&path, b"");
        }
        #[cfg(windows)]
        {
            // 用记事本打开：不依赖用户装了别的编辑器
            std::process::Command::new("notepad")
                .arg(&path)
                .spawn()
                .is_ok()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Windows 版本号（`RtlGetVersion`，不受兼容性清单影响，比 `GetVersionEx` 可靠）。
    #[cfg(windows)]
    fn windows_version() -> String {
        #[repr(C)]
        struct OsVersionInfoW {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            csd: [u16; 128],
        }
        #[link(name = "ntdll")]
        extern "system" {
            fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
        }
        let mut info: OsVersionInfoW = unsafe { std::mem::zeroed() };
        info.size = std::mem::size_of::<OsVersionInfoW>() as u32;
        let r = unsafe { RtlGetVersion(&mut info) };
        if r != 0 {
            return String::from("?");
        }
        format!("{}.{}.{}", info.major, info.minor, info.build)
    }

    #[cfg(not(windows))]
    fn windows_version() -> String {
        std::env::consts::OS.to_string()
    }

    /// 诊断报告：用户出问题时点一下就能把这一份发出去，不用自己找日志。
    ///
    /// 只放**判断问题必需**的东西：版本、系统、内存档位、pdfium 在哪/几份、
    /// 有没有崩溃记录。不放文件内容、不放路径以外的任何用户数据。
    pub fn diagnostic_report(pixels_per_point: f32) -> String {
        let mut out = String::new();
        out.push_str(&format!("kurisupdf {}\n", env!("CARGO_PKG_VERSION")));
        out.push_str(&format!("Windows {}\n", windows_version()));
        out.push_str(&format!(
            "CPU: {}\n",
            std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| String::from("?"))
        ));
        let total = kurisupdf::mem::total_ram_mb();
        let avail = kurisupdf::mem::avail_ram_mb();
        out.push_str(&format!(
            "内存: 总 {} MB / 可用 {} MB（低内存档={} 慢机档={}）\n",
            total,
            avail,
            kurisupdf::mem::low_memory(),
            kurisupdf::mem::slow_machine()
        ));
        out.push_str(&format!("逻辑核数: {}\n", kurisupdf::mem::cpu_cores()));
        if !crate::diag::gl_info().is_empty() {
            out.push_str(&format!("{}\n", crate::diag::gl_info()));
        }
        out.push_str(&format!("界面缩放: {pixels_per_point:.2}x\n"));
        match crate::locate_pdfium() {
            Some(p) => {
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                out.push_str(&format!("pdfium: {}（{size} 字节）\n", p.display()));
            }
            None => out.push_str("pdfium: 没找到\n"),
        }
        let mods = loaded_modules_named("pdfium.dll");
        out.push_str(&format!("pdfium 已加载: {} 份", mods.len()));
        if mods.is_empty() {
            out.push_str("（本进程还没打开文档，或还没加载）");
        }
        if mods.len() > 1 {
            out.push_str("  ← 异常！两份 pdfium 会互相踩，务必只留一份");
            for m in &mods {
                out.push_str(&format!("\n  - {m}"));
            }
        }
        out.push('\n');
        let log = log_path();
        out.push_str(&format!("\n崩溃日志: {}\n", log.display()));
        match std::fs::read_to_string(&log) {
            Ok(text) => {
                let lines: Vec<&str> = text.lines().collect();
                let skip = lines.len().saturating_sub(120);
                out.push_str(&format!("（共 {} 行，取最后 120 行）\n", lines.len()));
                for l in &lines[skip..] {
                    out.push_str(l);
                    out.push('\n');
                }
            }
            Err(_) => out.push_str("（没有崩溃记录）\n"),
        }
        let hang = crate::diag::hang_log_path();
        out.push_str(&format!("\n卡顿日志（UI 主线程 4s 不出帧时记录）: {}\n", hang.display()));
        match std::fs::read_to_string(&hang) {
            Ok(text) => {
                let lines: Vec<&str> = text.lines().collect();
                let skip = lines.len().saturating_sub(20);
                for l in &lines[skip..] {
                    out.push_str(l);
                    out.push('\n');
                }
            }
            Err(_) => out.push_str("（没有卡顿记录）\n"),
        }
        out
    }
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
fn defaults_path() -> Option<PathBuf> {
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
fn app_icon_bytes(size: u32) -> &'static [u8] {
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
fn scale_mode_from_desc(desc: &str) -> ScaleMode {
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
fn empty_click_opens(has_doc: bool, clicked: bool) -> bool {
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
const MAX_RENDER_W: i32 = 8000;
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

impl PdfApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        fonts::setup_chinese_fonts(&_cc.egui_ctx);
        // 记下显卡/驱动，卡顿日志里能看到（老 Intel 驱动 / 软件渲染一目了然）
        if let Some(gl) = &_cc.gl {
            use eframe::glow::HasContext as _;
            let (r, v, ver) = unsafe {
                (
                    gl.get_parameter_string(eframe::glow::RENDERER),
                    gl.get_parameter_string(eframe::glow::VENDOR),
                    gl.get_parameter_string(eframe::glow::VERSION),
                )
            };
            diag::set_gl(&r, &v, &ver);
        }

        // 读取用户保存的默认标注样式
        let mut annot = AnnotStore::new();
        if let Some(path) = defaults_path() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let st = Style::from_conf(&text);
                annot.default_style = st.clone();
                annot.style = st;
            }
        }

        let pdfium = match locate_pdfium() {
            Some(path) => match Pdfium::bind_to_library(&path) {
                Ok(bindings) => {
                    let p = Pdfium::new(bindings);
                    Some(Box::leak(Box::new(p)) as &'static Pdfium)
                }
                Err(e) => {
                    eprintln!("PDFium 绑定失败 ({path:?}): {e}");
                    None
                }
            },
            None => {
                eprintln!("未找到 pdfium.dll：请设置 PDFIUM_LIB_PATH 或将 DLL 放到可执行文件旁");
                None
            }
        };

        Self {
            status: match pdfium {
                Some(_) => "就绪：点击「打开」选择 PDF".to_owned(),
                None => "PDFium 绑定失败，无法继续".to_owned(),
            },
            pdfium,
            doc: None,
            page_index: 0,
            page_count: 0,
            page_dims: Vec::new(),
            dims_known: Vec::new(),
            pdf_annots_scanned: std::collections::HashSet::new(),
            pdf_annot_colors: None,
            open_dialog_rx: None,
            scale: 1.0,
            offset: egui::Vec2::ZERO,
            scroll_y: 0.0,
            renderer: render::Renderer::new(),
            region_renderer: render::RegionRenderer::new(),
            symbols: {
                // 内置几个当示例，再叠加程序目录 symbols/ 里的（用户存进去的）
                let mut lib = kurisupdf::symbols::SymbolLibrary::builtin();
                if let Some(dir) = kurisupdf::symbols::SymbolLibrary::dir_near_exe() {
                    if let Ok(n) = lib.load_dir(&dir) {
                        if n > 0 && std::env::var("KURISU_TIMING").is_ok() {
                            eprintln!("TIMING 图库载入 {n} 个符号：{}", dir.display());
                        }
                    }
                }
                lib
            },
            page_textures: HashMap::new(),
            streaming_page: HashMap::new(),
            region_tex: HashMap::new(),
            region_cache: kurisupdf::regioncache::RegionCache::new(
                // 和整页纹理缓存同一个量级：低内存机 16MP，大内存 40MP
                (kurisupdf::mem::cache_pixel_budget() * 1024.0 * 1024.0) as usize,
            ),
            region_cache_hit: None,
            region_requested: HashMap::new(),
            loupe_renderer: render::RegionRenderer::new(),
            loupe_tex: None,
            loupe_requested: None,
            loupe_want: std::cell::Cell::new(None),
            loupe_idle_since: None,
            color_refill: None,
            color_refill_cell: std::cell::Cell::new(None),
            region_unavailable: false,
            region_sent_at: None,
            region_stall: 0,
            region_wait_s: 3.0,
            region_hard_fail: false,
            region_rtt_ms: 0,
            region_retry_at: None,
            requested: HashMap::new(),
            render_retry_at: HashMap::new(),
            render_failed: std::collections::HashSet::new(),
            gray_base: std::env::var("KURISU_GRAY").is_ok(),
            seq_nums: HashMap::new(),
            img_tex: HashMap::new(),
            zoom_at: None,
            last_viewport: egui::Rect::NOTHING,
            sidebar: sidebar::Sidebar::new(),
            show_sidebar: true,
            // 可用 KURISU_CONTINUOUS=1 强制以连续模式启动（调试用）
            continuous_mode: std::env::var("KURISU_CONTINUOUS").map(|v| v == "1").unwrap_or(false),
            search: search::SearchState::new(),
            search_service: search::SearchService::new(),
            annot,
            drag: None,
            text_editor: None,
            snap_frames: 0,
            props_rect: None,
            editor_rect: None,
            menu_rect: None,
            show_pdf_annots: true,
            calib_first: None,
            scale_ref: None,
            capture_symbol: None,
            drag_symbol: None,
            clean_exit_saved: false,
            session_json: None,
            session_at: None,
            calib_dialog: None,
            saved_hash: 0,
            dim_first: None,
            pending_pick: None,
            snap_hint: None,
            snap_enabled: true,
            last_modifiers: egui::Modifiers::default(),
            pdfium_help_dismissed: false,
            rotation: 0,
            // 截图核对用：KURISU_SHOW_SETTINGS=1 启动就打开设置面板
            show_settings: std::env::var("KURISU_SHOW_SETTINGS").is_ok(),
            show_symbols: std::env::var("KURISU_SYMBOLS").is_ok(),
            show_stamps: std::env::var("KURISU_STAMPS").is_ok(),
            stamp_text: "已审".to_string(),
            pending_stamp: None,
            pending_symbol: None,
            symbol_category: None,
            theme_dark: false,
            title_sent: false,
            frame_ready: false,
            scale_ratio: 100.0,
            scale_mode: ScaleMode::Pick,
            opened_at: None,
            pick_color: None,
            app_icon_tex: HashMap::new(),
            open_requested: false,
            show_shortcuts: false,
            shortcuts_filter: String::new(),
            doc_gen: 0,
            dims_rev: 0,
            page_tops_cache: std::cell::RefCell::new(None),
            tabs: Vec::new(),
            active_tab: 0,
            annot_clip: Vec::new(),
            password: None,
            working: None,
            pending_close: None,
            close_confirm: false,
            close_allowed: false,
            pwd_dialog: None,
            page_dialog: None,
            theme_applied: None,
            ui_scale: 1.0,
            ppp: 1.0,
            show_annot_list: false,
            show_help: false,
            doc_path: None,
            save_path: None,
            save_dirty: None,
            pointer_pos: None,
            pointer_down: false,
            pick_list: None,
            pick_press: None,
            pick_hover: None,
            cursors: HandCursors::load(),
            status_time: None,
            props_more: false,
            props_slot: 0,
            textsel: textsel::TextSel::default(),
            chars_cache: HashMap::new(),
            pending_open: None,
            pending_open_queue: std::collections::VecDeque::new(),
            pending_view_reload: None,
            pending_replace_base: None,
            close_save_rx: None,
            export_rx: None,
            inbox_poll_at: None,
            compare: None,
            shortcuts: shortcuts::ShortcutMap::load(shortcuts_path().as_deref()),
            show_keymap: false,
            key_capture: None,
            bench: std::env::var("KURISU_BENCH")
                .map(|v| v == "1")
                .unwrap_or(false)
                .then(|| BenchState {
                    started: false,
                    frames: 0,
                    sum_ms: 0.0,
                    max_ms: 0.0,
                }),
        }
    }

    /// 取走第二个实例交来的文件并打开（最多 250ms 查一次目录）。
    fn poll_inbox(&mut self, ctx: &egui::Context) {
        let now = std::time::Instant::now();
        if let Some(t) = self.inbox_poll_at {
            if now.duration_since(t).as_millis() < 250 {
                return;
            }
        }
        self.inbox_poll_at = Some(now);
        for path in kurisupdf::instance::take_inbox() {
            if path.exists() {
                self.open_in_tab(&path, ctx);
            }
        }
    }

    /// 性能自测：塞入若干点线标注，并估算旧参数下每帧要画的虚线小段数量。
    fn bench_seed(&mut self) {
        // 云线线型的截图演示
        if std::env::var("KURISU_CLOUD_DEMO")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            let mut st = self.annot.default_style.clone();
            st.stroke = [220, 40, 40];
            st.width = 1.5;
            st.line_style = LineStyle::Cloud;
            self.annot.add(
                0,
                Shape::Rect {
                    a: Pt::new(340.0, 640.0),
                    b: Pt::new(560.0, 740.0),
                },
                st.clone(),
            );
            self.annot.add(
                0,
                Shape::Polygon {
                    points: vec![
                        Pt::new(600.0, 620.0),
                        Pt::new(730.0, 640.0),
                        Pt::new(700.0, 740.0),
                    ],
                    bulges: vec![0.0; 3],
                },
                st,
            );
        }
        if std::env::var("KURISU_SHOW_SHORTCUTS")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.show_shortcuts = true;
        }
        if std::env::var("KURISU_SCALE_PICK")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.apply_scale_ratio(100.0);
            self.show_settings = true;
        }
        if std::env::var("KURISU_CLOSE_CONFIRM")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.close_confirm = true;
        }
        if let Ok(f) = std::env::var("KURISU_SHORTCUTS_FILTER") {
            self.show_shortcuts = true;
            self.shortcuts_filter = f;
        }
        // 制图标准的截图演示（放在 NO_SEED 之前，单独核对用）
        // 截图核对制图标准：一条水平尺寸 + 一条垂直尺寸 + 一个面积
        if std::env::var("KURISU_STD_DEMO")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            let mut st = self.annot.default_style.clone();
            st.width = 0.8;
            st.stroke = [0, 0, 0];
            let d1 = self.annot.add(
                0,
                Shape::Dimension {
                    a: Pt::new(380.0, 560.0),
                    b: Pt::new(690.0, 560.0),
                    gap: 46.0,
                },
                st.clone(),
            );
            self.annot.add(
                0,
                Shape::Dimension {
                    a: Pt::new(720.0, 470.0),
                    b: Pt::new(720.0, 700.0),
                    gap: 46.0,
                },
                st,
            );
            let mut ast = self.annot.default_style.clone();
            ast.stroke = [0, 90, 200];
            self.annot.add(
                0,
                Shape::MeasureArea {
                    points: vec![
                        Pt::new(430.0, 620.0),
                        Pt::new(600.0, 620.0),
                        Pt::new(560.0, 720.0),
                        Pt::new(430.0, 700.0),
                    ],
                    bulges: vec![0.0; 4],
                },
                ast,
            );
            self.annot.selected = Some(d1);
        }

        if let Ok(t) = std::env::var("KURISU_BENCH_TOOL") {
            self.annot.tool = match t.as_str() {
                "hand" => Tool::Hand,
                "text" => Tool::TextSelect,
                _ => Tool::Select,
            };
        }
        // 只看页面本身（不塞示例标注）时用 KURISU_NO_SEED=1
        if std::env::var("KURISU_NO_SEED").map(|v| v == "1").unwrap_or(false) {
            return;
        }
        if let Ok(r) = std::env::var("KURISU_BENCH_ROTATE") {
            self.rotation = r.parse::<u16>().unwrap_or(0) % 360;
        }
        // 截图时指定主题：浅栗（默认）/ 深栗
        if std::env::var("KURISU_BENCH_DARK")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.theme_dark = true;
        }
        if std::env::var("KURISU_BENCH_LIGHT")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.theme_dark = false;
        }
        if std::env::var("KURISU_SHOW_SETTINGS")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.show_settings = true;
        }
        // 截图用：直接把某个对话框打开
        match std::env::var("KURISU_BENCH_DIALOG").as_deref() {
            Ok("extract") => {
                self.page_dialog = Some(PageDialog {
                    mode: PageDialogMode::Extract,
                    range: "1-2".into(),
                    per_file: 1,
                    error: None,
                });
            }
            Ok("split") => {
                self.page_dialog = Some(PageDialog {
                    mode: PageDialogMode::Split,
                    range: String::new(),
                    per_file: 2,
                    error: None,
                });
            }
            Ok("pwd") => {
                self.pwd_dialog = Some(PwdDialog {
                    mode: PwdMode::Unlock,
                    path: std::path::PathBuf::from(r"C:\图纸\加密图纸.pdf"),
                    text: String::new(),
                    message: "这个 PDF 有密码".to_string(),
                    batch: None,
                });
            }
            _ => {}
        }
        if std::env::var("KURISU_BENCH_LIST")
            .map(|v| v == "1")
            .unwrap_or(false)
        {
            self.show_annot_list = true;
        }
        let n: usize = std::env::var("KURISU_BENCH_N")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20);
        let mut style = Style::default();
        style.line_style = LineStyle::Dotted;
        style.width = 1.0;
        style.screen_fixed = false;
        style.fill = None;

        // 旧实现：间隔 = off * max(w,1) * scale.min... 实际会缩到 0.4px 以下
        let old_w = 0.5f32;
        let old_period = (0.8 * old_w.max(1.0) + 2.0 * old_w.max(1.0) * 0.2).max(1e-3);
        let mut legacy_segments = 0usize;

        for i in 0..n {
            let cx = 150.0 + (i % 4) as f32 * 120.0;
            let cy = 150.0 + (i / 4) as f32 * 120.0;
            let mut pts: Vec<Pt> = Vec::new();
            let mut perimeter = 0.0f32;
            for k in 0..40 {
                let a = k as f32 / 40.0 * std::f32::consts::TAU;
                let p = Pt::new(cx + 70.0 * a.cos(), cy + 55.0 * a.sin());
                if let Some(last) = pts.last() {
                    perimeter += last.dist(&p);
                }
                pts.push(p);
            }
            perimeter += pts.last().unwrap().dist(&pts[0]);
            legacy_segments += (perimeter / old_period) as usize;
            self.annot.add(0, Shape::polygon(pts), style.clone());
        }
        // 顺带覆盖其它形状的绘制路径（云线 / 标签 / 文字 / 正片叠底填充）
        let mut cloud_style = style.clone();
        cloud_style.line_style = LineStyle::Solid;
        cloud_style.width = 1.5;
        // 标签：箭头端点 + 引脚在下方，方便目视验证
        cloud_style.label_anchor = AnchorStyle::Arrow;
        cloud_style.label_pin = PinPos::Bottom;
        cloud_style.line_style = LineStyle::Cloud;
        self.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(380.0, 600.0),
                b: Pt::new(500.0, 700.0),
            },
            cloud_style.clone(),
        );
        let label_id = self.annot.add(
            0,
            Shape::Label {
                pos: Pt::new(310.0, 660.0),
                anchor: Pt::new(470.0, 560.0),
                text: "标签引线".to_string(),
            },
            cloud_style.clone(),
        );
        let mut text_style = cloud_style.clone();
        text_style.text_bold = true;
        text_style.text_italic = true;
        text_style.font_size = 16.0;
        self.annot.add(
            0,
            Shape::Text {
                pos: Pt::new(320.0, 736.0),
                text: "文字内容".to_string(),
            },
            text_style,
        );
        let mut mul_style = cloud_style.clone();
        mul_style.fill = Some([220, 80, 40]);
        mul_style.fill_alpha = 160;
        mul_style.fill_blend = BlendMode::Multiply;
        let rect_id = self.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(330.0, 560.0),
                b: Pt::new(470.0, 620.0),
            },
            mul_style.clone(),
        );
        if std::env::var("KURISU_BENCH_EDIT").map(|v| v == "1").unwrap_or(false) {
            if let Some(text) = self.annot.get(label_id).and_then(|a| a.shape.text().cloned()) {
                self.text_editor = Some(TextEditor { id: label_id, text });
            }
        }
        // 普通填充（半透明）对照
        let mut norm_style = cloud_style.clone();
        norm_style.fill = Some([40, 120, 220]);
        norm_style.fill_alpha = 80;
        norm_style.fill_blend = BlendMode::Normal;
        self.annot.add(
            0,
            Shape::Rect {
                a: Pt::new(330.0, 660.0),
                b: Pt::new(470.0, 720.0),
            },
            norm_style,
        );

        // 测量示例：长度 / 面积 / 尺寸标注（阶段 4 的目视核对）
        let mut measure_style = cloud_style.clone();
        measure_style.line_style = LineStyle::Solid;
        measure_style.decimals = 1;
        self.annot.scale.mm_per_pt = 0.5; // 1pt = 0.5mm，数值好看一点
        self.annot.scale.desc = "示例：1pt = 0.5mm".to_string();
        self.annot.add(
            0,
            Shape::MeasureLen {
                points: vec![
                    Pt::new(300.0, 700.0),
                    Pt::new(420.0, 700.0),
                    Pt::new(420.0, 660.0),
                ],
            },
            measure_style.clone(),
        );
        self.annot.add(
            0,
            Shape::MeasureArea {
                points: vec![
                    Pt::new(300.0, 620.0),
                    Pt::new(400.0, 620.0),
                    Pt::new(400.0, 560.0),
                    Pt::new(300.0, 560.0),
                ],
                bulges: vec![0.0; 4],
            },
            measure_style.clone(),
        );
        self.annot.add(
            0,
            Shape::Dimension {
                a: Pt::new(300.0, 520.0),
                b: Pt::new(430.0, 520.0),
                gap: 26.0,
            },
            measure_style,
        );

        // 截图核对旋转：把示例矩形转到 30°，并选中它（能看到旋转手柄）
        match std::env::var("KURISU_ROT_DEMO").as_deref() {
            Ok("1") => {
                if let Some(a) = self.annot.get_mut(rect_id) {
                    a.rot = 30.0f32.to_radians();
                }
                self.annot.selected = Some(rect_id);
            }
            // 选中一个标签，核对属性面板高度够不够装下文字样式那几行
            Ok("label") => {
                if let Some(a) = self
                    .annot
                    .items
                    .iter()
                    .find(|a| matches!(a.shape, Shape::Label { .. }))
                {
                    self.annot.selected = Some(a.id);
                }
            }
            _ => {}
        }
        // 快照时可以顺便把属性悬浮窗也打开
        if std::env::var("KURISU_BENCH_SELECT").map(|v| v == "1").unwrap_or(false) {
            self.annot.selected = Some(rect_id);
            self.annot.style = mul_style;
            // 顺便演示「选字」高亮
            let chars = self.page_chars(0);
            if chars.len() > 300 {
                self.textsel.page = 0;
                self.textsel.anchor = Some(200);
                self.textsel.focus = Some(280);
                // 顺带把「复制成功」提示也展示出来，方便截图核对
                self.toast("已复制 81 个字");
            }
        }

        eprintln!(
            "BENCH: 默认样式 stroke={:?} width={} line={:?}",
            self.annot.default_style.stroke,
            self.annot.default_style.width,
            self.annot.default_style.line_style
        );
        eprintln!(
            "BENCH: 注入 {n} 个点线标注 + 云线/标签/文字/正片叠底矩形；旧参数每帧约 {legacy_segments} 个虚线小段，新参数上限 {}",
            n * 600
        );
    }

    /// 标签页标题：优先文件名，没名字就用「新标签」。
    fn tab_title(path: &std::path::Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名".to_string())
    }

    /// 把当前活动的文档状态收进标签里（若它正"活着"）。
    fn park_active_tab(&mut self) {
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
    fn take_doc_state(&mut self) -> DocState {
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
        }
    }

    /// 把一份文档状态装回 `self`。
    fn put_doc_state(&mut self, d: DocState) {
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
    fn reset_doc_state(&mut self) {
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
        };
        self.put_doc_state(empty);
    }

    /// 启动时用命令行参数打开（第一个标签页）。
    fn open_initial(&mut self, path: &std::path::Path, ctx: &egui::Context) {
        self.tabs.push(Tab {
            title: Self::tab_title(path),
            path: Some(path.to_path_buf()),
            state: None,
        });
        self.active_tab = self.tabs.len() - 1;
        self.open_pdf(path, ctx);
    }

    /// 在新标签页里打开 PDF（同一个文件已打开则直接切过去）。
    fn open_in_tab(&mut self, path: &std::path::Path, ctx: &egui::Context) {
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
    fn switch_tab(&mut self, i: usize) {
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
    fn tab_dirty(&self, i: usize) -> bool {
        if i == self.active_tab {
            self.working.as_ref().map(|w| w.dirty).unwrap_or(false)
        } else {
            self.tabs
                .get(i)
                .and_then(|t| t.state.as_ref())
                .and_then(|s| s.working.as_ref())
                .map(|w| w.dirty)
                .unwrap_or(false)
        }
    }

    /// 关闭标签：有未保存改动就先问一句。
    fn close_tab(&mut self, i: usize) {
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
    fn close_tab_now(&mut self, i: usize) {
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

    fn open_pdf(&mut self, path: &std::path::Path, ctx: &egui::Context) {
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
    fn replace_base(&mut self, path: &std::path::Path, ctx: &egui::Context) {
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
    fn ensure_page_dims(&mut self, page: usize) {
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
    fn scan_pdf_annots(&mut self, page: usize) {
        if page >= self.page_count || self.pdf_annots_scanned.contains(&page) {
            return;
        }
        let Some(doc) = self.doc.clone() else { return };
        self.scan_page_annots(&doc, page);
    }

    /// 读某一页的 PDF 自带标注（含颜色）。
    fn scan_page_annots(&mut self, doc: &std::sync::Arc<pdfium_render::prelude::PdfDocument<'static>>, page: usize) {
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
    fn annot_colors_for(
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

    /// 首次显示某页时要渲染的宽度。
    ///
    /// 常见情况（按窗口宽度看整页）直接按需要的宽度画到位，不先给一张缩小的
    /// 模糊图——以前固定先渲 900px，窄窗口上就是一糊一闪。
    /// 只有放大到远超窗口（`need` 比窗口宽 15% 以上）时才先给一张屏幕宽的图顶上，
    /// 否则首帧要等太久。
    fn first_render_width(&self, need: i32) -> i32 {
        // 还没跑过一帧（刚 open，视口尺寸未知）：直接按需要的宽度画，
        // 猜错宽度会先出一张糊图、再多跑一次渲染
        if self.last_viewport.width() < 64.0 {
            return need;
        }
        let viewport_px = (self.last_viewport.width().max(320.0)) as i32;
        if need <= (viewport_px as f32 * 1.15) as i32 {
            need
        } else {
            need.min(viewport_px.max(FAST_PREVIEW_W))
        }
    }

    /// 某页**渲染纹理**的像素宽度（未旋转；渲染请求与纹理校验都用它）。
    fn page_width_px(&self, page: usize) -> i32 {
        let (w_pts, h_pts) = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
        let want = w_pts * self.scale;
        // 三条上限：绝对宽度、总像素（宽 × 高，按页面长宽比推算）、**屏幕的两倍**。
        // 超过就按上限渲、显示时拉伸；放大到需要更清的时候由区域图接手。
        //
        // 为什么还要加"屏幕两倍"这条：一个 1200 宽的窗口去渲 4764 像素宽的整页
        // （16M 像素），要好几秒，而多出来的分辨率**屏幕上根本显示不出来**——
        // 用户感觉到的"首次放大很慢"就是它。整页图只要够铺满窗口、放大时不至于糊，
        // 剩下的清晰度交给区域图。
        let aspect = if w_pts > 0.0 { h_pts / w_pts } else { 1.0 };
        let by_pixels = if aspect > 0.0 {
            (max_render_pixels() / aspect).sqrt()
        } else {
            MAX_RENDER_W as f32
        };
        let by_screen = (self.last_viewport.width().max(320.0) * 2.0).max(1600.0);
        want.min(MAX_RENDER_W as f32)
            .min(by_pixels)
            .min(by_screen)
            .max(1.0)
            .round() as i32
    }

    /// 旋转后的页面尺寸（PDF 点）。90/270 时宽高互换，布局算法不用改。
    fn view_dims(&self, page: usize) -> (f32, f32) {
        let (w, h) = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
        if self.rotation % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// 旋转后在当前缩放下占的像素尺寸。
    fn view_size_px(&self, page: usize) -> egui::Vec2 {
        let (w, h) = self.view_dims(page);
        egui::vec2(w * self.scale, h * self.scale)
    }

    /// 某页在屏幕上占的矩形（与绘制页面时用的完全一致）。
    fn page_screen_rect(&self, page: usize, avail: egui::Rect) -> Option<egui::Rect> {
        if page >= self.page_dims.len() {
            return None;
        }
        let size = self.view_size_px(page);
        let (w, h) = (size.x, size.y);
        let origin = if self.continuous_mode {
            let tops = self.page_tops();
            let top = *tops.get(page)?;
            egui::pos2(
                avail.center().x - w * 0.5 + self.offset.x,
                avail.top() - self.scroll_y + top,
            )
        } else {
            if page != self.page_index {
                return None;
            }
            avail.min + self.offset
        };
        Some(egui::Rect::from_min_size(origin, egui::vec2(w, h)))
    }

    /// 某页**渲染纹理**的像素高度（未旋转）。
    fn page_height_px(&self, page: usize) -> f32 {
        let (w_pts, h_pts) = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
        if w_pts <= 0.0 {
            return h_pts * self.scale;
        }
        // **从 page_width_px 推**：两者共用同一套上限，长宽比永远和页面一致
        self.page_width_px(page) as f32 * h_pts / w_pts
    }

    /// 连续模式下每页顶部相对文档顶部的 y 偏移（像素）。
    ///
    /// 缓存按（文档代次、页尺寸修订、视图旋转、缩放）失效：绘制每帧都要查它，
    /// 页多时反复分配/装满 Vec 是纯浪费（11.4）。
    fn page_tops(&self) -> std::rc::Rc<Vec<f32>> {
        let key = (self.doc_gen, self.dims_rev, self.rotation, self.scale.to_bits());
        if let Some((k, v)) = &*self.page_tops_cache.borrow() {
            if *k == key {
                return v.clone();
            }
        }
        // 布局用"旋转后"的页面尺寸，这样 90° 旋转时页面高度自动变成原宽度
        let dims: Vec<(f32, f32)> = (0..self.page_dims.len())
            .map(|p| self.view_dims(p))
            .collect();
        let tops = std::rc::Rc::new(layout::page_tops(&dims, self.scale, PAGE_GAP));
        *self.page_tops_cache.borrow_mut() = Some((key, tops.clone()));
        tops
    }

    /// 连续模式文档总高度（像素）。
    fn doc_height(&self) -> f32 {
        layout::doc_height(&self.page_dims, self.scale, PAGE_GAP)
    }

    fn set_scale(&mut self, scale: f32) {
        let new = scale.clamp(0.05, 32.0);
        if (new - self.scale).abs() < f32::EPSILON {
            return;
        }
        self.scale = new;
        self.zoom_at = Some(std::time::Instant::now());
        // 换了个缩放级别 = 换了一块要渲染的区域：之前"太慢"的判断不该跨级别沿用。
        // 硬失败（打不开第二份文档 / 页面带 /Rotate）才继续不试。
        self.retry_region_after_slow();
        // 旧纹理**不丢**：新图还没出来之前，先把旧的拉伸顶上，
        // 比"清空 → 一片白 → 等新图"好得多（以前这里会闪白屏）
        self.requested.clear();
        self.request_render();
    }

    fn goto_page(&mut self, index: usize) {
        // 换页了，指针旁边的候选列表就没意义了
        self.pick_list = None;
        self.pick_press = None;
        let index = index.min(self.page_count.saturating_sub(1));
        self.ensure_page_dims(index);
        self.page_index = index;
        self.offset = egui::Vec2::ZERO;
        self.retry_region_after_slow();
        if self.continuous_mode {
            // 滚动到该页顶部
            let tops = self.page_tops();
            self.scroll_y = tops.get(index).copied().unwrap_or(0.0);
        } else {
            self.request_render();
        }
    }

    fn fit_width(&mut self, avail_width: f32) {
        let page = self.page_index.min(self.page_dims.len().saturating_sub(1));
        // 注意用"旋转后"的宽度，否则转 90° 后适应宽度会算错
        let w_pts = self.view_dims(page).0;
        if w_pts > 0.0 {
            self.set_scale(avail_width / w_pts);
        }
    }

    /// 整页塞进视口。
    fn fit_page(&mut self, avail_width: f32, avail_height: f32) {
        let page = self.page_index.min(self.page_dims.len().saturating_sub(1));
        let (w_pts, h_pts) = self.view_dims(page);
        if w_pts <= 0.0 || h_pts <= 0.0 {
            return;
        }
        let s = (avail_width / w_pts).min(avail_height / h_pts);
        self.set_scale(s.max(0.05));
    }

    /// 页面高度塞进视口。
    fn fit_height(&mut self, avail_height: f32) {
        let page = self.page_index.min(self.page_dims.len().saturating_sub(1));
        let h_pts = self.view_dims(page).1;
        if h_pts > 0.0 {
            self.set_scale(avail_height / h_pts);
        }
    }

    /// 顺时针旋转 90°，并把滚动位置夹回范围内。
    fn rotate_view(&mut self) {
        // 0 → 90 → 180 → 270 → 0（u8 上不能用 % 360）
        self.rotation = match self.rotation {
            0 => 90,
            90 => 180,
            180 => 270,
            _ => 0,
        };
        self.request_render();
        if self.continuous_mode {
            let h = self.last_viewport.height();
            self.clamp_scroll(h);
        }
        self.toast(format!("视图旋转 {}°", self.rotation));
    }

    fn zoom_at(&mut self, factor: f32, anchor: Option<egui::Pos2>, panel_min: egui::Pos2) {
        let old = self.scale;
        let new = (old * factor).clamp(0.05, 32.0);
        if (new - old).abs() < f32::EPSILON {
            return;
        }

        if self.continuous_mode {
            // 保持鼠标下方的文档位置不动
            if let Some(pos) = anchor {
                let doc_y = self.scroll_y + (pos.y - panel_min.y);
                self.scroll_y = doc_y * (new / old) - (pos.y - panel_min.y);
            }
        } else if let Some(pos) = anchor {
            let rel = pos - panel_min.to_vec2();
            let page_pt = (rel - self.offset) / old;
            self.offset = rel - page_pt * new;
        }

        self.scale = new;
        if region_log() {
            eprintln!("CLR requested (set_scale -> {new:.3})");
        }
        // **不清纹理**：旧位图先拉伸顶着，区域图等新的到了再换。
        // （以前每滚一格都清空，结果"缩放到 900% 之后很久都没有清晰结果"）
        self.requested.clear();
        self.request_render();
    }

    /// 按当前模式发起渲染请求。
    fn request_render(&mut self) {
        if self.doc.is_none() {
            return;
        }
        if self.continuous_mode {
            self.request_continuous();
        } else {
            self.request_single();
        }
    }

    /// 单页模式：只渲染当前页。
    /// 收到一条区域渲染结果之后记一笔。
    ///
    /// 只要有一条结果回到主线程（哪怕是被下一帧顶掉的那条），就说明这条管道是活的：
    /// 清掉"卡住"计数，并把等待阈值按实测往返放宽 —— 大图纸一次要一两秒很正常，
    /// 固定 3 秒会误判。抽成方法是为了能单测。
    fn region_result_arrived(&mut self, is_current: bool, has_image: bool, round_trip_ms: u128) {
        self.region_stall = 0;
        if is_current && has_image && round_trip_ms > 0 {
            self.region_rtt_ms = round_trip_ms as u32;
            self.region_wait_s = (3.0f32)
                .max(4.0 * round_trip_ms as f32 / 1000.0)
                .min(30.0);
        }
        self.region_sent_at = if self.region_requested.is_empty() {
            None
        } else {
            Some(std::time::Instant::now())
        };
    }

    /// 等区域图等超时了：重新发一次；连续几次都没有任何结果才算走不通。
    ///
    /// 抽成方法是为了能单测（`collect_render` 要 egui 上下文）。
    fn region_wait_timeout(&mut self) {
        self.region_stall += 1;
        self.region_requested.clear();
        self.region_sent_at = None;
        if region_log() {
            eprintln!(
                "REGION 超过 {:.1}s 没有结果（第 {} 次），重新发一次",
                self.region_wait_s, self.region_stall
            );
        }
        // 连着几次都一条结果都没有，才认定这条路真的卡死
        if self.region_stall >= 3 {
            self.region_unavailable = true;
            if region_log() {
                eprintln!("REGION 连续无结果，本次退回整页渲染（换缩放/翻页会重试）");
            }
        }
        self.requested.clear();
        self.request_render();
    }

    /// 允许"上次因为慢而放弃"的区域渲染再试一次。
    ///
    /// 硬失败（区域渲染明确返回失败）不在此列：那种重试也是白试。
    fn retry_region_after_slow(&mut self) {
        if self.region_unavailable && !self.region_hard_fail {
            self.region_unavailable = false;
            self.region_stall = 0;
            self.region_sent_at = None;
        }
    }

    /// 区域渲染需要的信息（dll 路径 + PDF 路径 + 密码）。
    fn region_src(&self) -> Option<render::RegionSrc> {
        Some(render::RegionSrc {
            dll: locate_pdfium()?,
            pdf: self.doc_path.clone()?,
            password: self.password.clone(),
        })
    }

    /// 是否"整页渲染已经被像素上限压过"（= 深度放大，整页图必然是糊的）
    fn deep_zoom(&self, page: usize) -> bool {
        // 排障开关：KURISU_NO_REGION=1 时完全不走区域渲染（怀疑它有问题时用）
        if self.region_unavailable || std::env::var("KURISU_NO_REGION").is_ok() {
            // 区域渲染用不了（打不开/一直没结果）：当作普通放大，让整页图顶到上限
            return false;
        }
        let Some((w_pts, _)) = self.page_dims.get(page).copied() else {
            return false;
        };
        w_pts * self.scale > self.page_width_px(page) as f32 * 1.02
    }

    /// 视口里能看到的页面区域（点，左上原点、未旋转页面坐标），外加一圈余量。
    ///
    /// 只要整页渲染被像素上限压过（深度放大），就靠这块区域图来保证清晰。
    fn visible_page_region(&self, page: usize, avail: egui::Rect) -> Option<(Region, i32)> {
        let (w_pts, h_pts) = self.page_dims.get(page).copied()?;
        if w_pts <= 0.0 || h_pts <= 0.0 {
            return None;
        }
        let view = self.page_screen_rect(page, avail)?;
        if !view.is_positive() || !avail.is_positive() {
            return None;
        }
        let mut vis = view.intersect(avail);
        if !vis.is_positive() {
            return None;
        }
        // 留 45% 余量：小幅平移、拖动标注时都不用重新渲。
        // 区域渲染现在很便宜（实测一张 A2 图纸 900×640 只要 ~20ms，
        // 因为页面句柄缓存住了，不再每次 FPDF_LoadPage），多渲一圈完全不亏。
        let grow = egui::vec2(vis.width() * 0.45, vis.height() * 0.45);
        vis = vis.expand2(grow).intersect(view);

        // 屏幕矩形 -> 未旋转页面坐标（0..1）-> 点
        let mut lo = egui::pos2(f32::MAX, f32::MAX);
        let mut hi = egui::pos2(f32::MIN, f32::MIN);
        for c in [
            vis.left_top(),
            vis.right_top(),
            vis.right_bottom(),
            vis.left_bottom(),
        ] {
            let local = unrot_in_page(view.size(), self.rotation, (c - view.min).to_pos2());
            let u = (local.x / view.width()).clamp(0.0, 1.0);
            let v = (local.y / view.height()).clamp(0.0, 1.0);
            lo.x = lo.x.min(u);
            lo.y = lo.y.min(v);
            hi.x = hi.x.max(u);
            hi.y = hi.y.max(v);
        }
        let region = Region {
            x: lo.x * w_pts,
            y: lo.y * h_pts,
            w: (hi.x - lo.x) * w_pts,
            h: (hi.y - lo.y) * h_pts,
        }
        .clamp_to(w_pts, h_pts)?;

        // 输出宽度 = 这块区域在屏幕上的**物理**像素宽（1 纹理像素对 1 物理像素；
        // 高 DPI 屏上 ppp 是 1.25/1.5/2，不乘就会软），再按总像素上限收一下。
        let ppp = self.ppp.max(1.0);
        let screen_w = region.w * view.width() / w_pts * ppp;
        let screen_h = region.h * view.height() / h_pts * ppp;
        let mut out_w = screen_w.round().max(16.0);
        let budget = (MAX_REGION_PIXELS / (screen_h.max(1.0) / screen_w.max(1.0))).sqrt();
        out_w = out_w.min(budget).min(8192.0);
        Some((region, out_w as i32))
    }

    /// 深度放大时生成一块区域图的请求；不深度放大（或已经够用）就返回 `None`。
    ///
    /// **必须和整页请求放进同一个批次**：渲染线程只保留最新一批，
    /// 分两次发的话后发的那批会把区域请求顶掉。
    fn region_request_if_needed(
        &mut self,
        page: usize,
        avail: egui::Rect,
    ) -> Option<render::RenderReq> {
        let Some((w_pts, _)) = self.page_dims.get(page).copied() else {
            return None;
        };
        let want = w_pts * self.scale;
        let capped = self.page_width_px(page) as f32;
        // 整页没被上限压过 -> 整页图本身就是清晰的，不需要区域图
        if want <= capped * 1.02 {
            self.region_requested.remove(&page);
            return None;
        }
        let (region, out_w) = self.visible_page_region(page, avail)?;
        let (w_pts_page, h_pts_page) = self.page_dims.get(page).copied()?;
        // 这一档缩放需要"每 PDF 点多少纹理像素"
        let need_per_pt = out_w as f32 / region.w.max(1e-6);
        // 请求**对齐到网格**再渲：这样小幅平移还能命中同一块缓存。
        // 对齐只会往外扩，不会露边；再按页边界夹住。
        let snapped =
            kurisupdf::regioncache::snap_region(region, need_per_pt, w_pts_page, h_pts_page);
        let want_w = (snapped.w * need_per_pt).round().clamp(16.0, 8192.0);
        // 单块像素上限：高而窄的区域别把预算烧光
        let cap = (MAX_REGION_PIXELS / (snapped.h.max(1.0) / snapped.w.max(1.0))).sqrt();
        let snapped_w = want_w.min(cap).max(16.0) as i32;
        let snapped_per_pt = snapped_w as f32 / snapped.w.max(1e-6);

        // ① 屏幕上已经贴着这块（而且够清）→ 什么都不用做。
        //    这条必须排在缓存查询前面：否则每帧都会"命中缓存"再贴一遍同一张图。
        if let Some(rt) = self.region_tex.get(&page) {
            let have_per_pt = rt.width_px as f32 / rt.region.w.max(1e-6);
            if rt.region.covers(&snapped, 2.0) && have_per_pt >= snapped_per_pt * 0.95 {
                return None;
            }
        }

        // ② 缓存命中：记下来，等有 `ctx` 的地方（collect_render）贴上去即可，
        //    一次 PDFium 都不用调。这里没有 ctx，不能直接传纹理。
        if region_cache_enabled()
            && self
                .region_cache
                .find(page, snapped, snapped_per_pt)
                .is_some()
        {
            self.region_cache_hit = Some((page, snapped));
            self.region_requested.remove(&page);
            return None;
        }

        // ③ 都没命中：按对齐后的区域请求
        let (region, out_w) = (snapped, snapped_w);
        self.region_requested.insert(page, (region, out_w));
        if region_log() {
            eprintln!(
                "REGION 请求 页{} 区域 {:.0},{:.0} {:.0}×{:.0} → {}px（每点 {:.2}px）",
                page + 1,
                region.x,
                region.y,
                region.w,
                region.h,
                out_w,
                snapped_per_pt
            );
        }
        self.region_sent_at = Some(std::time::Instant::now());
        self.region_renderer.request(vec![render::RenderReq {
            page,
            width_px: out_w,
            gen: self.doc_gen,
            region: Some(region),
        }]);
        None
    }

    /// 按需把插入的图片读成纹理（同一张图只读一次）。
    fn sync_image_textures(&mut self, ctx: &egui::Context) {
        let Some(pdf) = self.doc_path.clone() else {
            return;
        };
        let needed: Vec<(String, bool)> = self
            .annot
            .items
            .iter()
            .filter_map(|a| match &a.shape {
                Shape::Image { asset, .. } => {
                    Some((asset.clone(), a.style.blend == BlendMode::Multiply))
                }
                _ => None,
            })
            .collect();
        for (asset, mult) in needed {
            if self.img_tex.contains_key(&(asset.clone(), mult)) {
                continue;
            }
            let Some((w, h, rgba)) = kurisupdf::assets::load_rgba(&pdf, &asset) else {
                continue; // 文件丢了：画的时候会显示"图片丢失"
            };
            let pixels = if mult {
                kurisupdf::assets::multiply_rgba(w, h, &rgba)
            } else {
                rgba
            };
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels);
            let tex = ctx.load_texture(
                format!("img-{asset}-{mult}"),
                img,
                egui::TextureOptions::LINEAR,
            );
            self.img_tex.insert((asset, mult), tex);
        }
    }

    /// 取一张插入图片的纹理（没有 = 还没读出来，或文件丢了）。
    fn image_texture(&self, asset: &str, blend: BlendMode) -> Option<&egui::TextureHandle> {
        self.img_tex
            .get(&(String::from(asset), blend == BlendMode::Multiply))
    }

    /// 切底图灰显：已经贴上去的纹理要重做一遍。
    /// 整页图有磁盘缓存，重做只是重新去色 + 上传，不会再调 PDFium；
    /// 区域图要重渲一次（0.1~0.3s），所以别做成跟随鼠标变化的开关。
    fn set_gray_base(&mut self, on: bool) {
        if self.gray_base == on {
            return;
        }
        self.gray_base = on;
        self.page_textures.clear();
        self.streaming_page.clear();
        self.region_tex.clear();
        self.requested.clear();
        self.region_requested.clear();
        // 缓存里的图是原图，清掉纹理就行；下次贴的时候按新的显示方式重新上传
        self.region_cache.drop_textures();
        self.sidebar.set_gray(on);
        self.toast(if on { "底图灰显：开" } else { "底图灰显：关" });
    }

    /// 把当前界面状态攒成一份会话快照（前台标签用活着的状态，其余用存着的）。
    fn session_snapshot(&self) -> session::Session {
        let mut tabs = Vec::with_capacity(self.tabs.len());
        for (i, tab) in self.tabs.iter().enumerate() {
            let Some(path) = tab.path.as_ref() else {
                continue;
            };
            let live = i == self.active_tab;
            // 前台标签的状态在 PdfApp 自己的字段里；后台的在 tab.state 里
            let (page, zoom, scroll_y, offset, rotation) = if live {
                (
                    self.page_index,
                    self.scale,
                    self.scroll_y,
                    (self.offset.x, self.offset.y),
                    self.rotation,
                )
            } else if let Some(d) = tab.state.as_ref() {
                (
                    d.page_index,
                    d.scale,
                    d.scroll_y,
                    (d.offset.x, d.offset.y),
                    d.rotation,
                )
            } else {
                (0, 0.0, 0.0, (0.0, 0.0), 0)
            };
            // tab 的索引和 tabs 数组可能因为"没路径的标签"而不一致，按实际收进来的算
            let _ = i;
            tabs.push(session::SessionTab {
                path: path.display().to_string(),
                page,
                zoom,
                scroll_y,
                offset,
                rotation: rotation as i16,
            });
        }
        // 活动标签在收窄之后的位置
        let active = self
            .tabs
            .iter()
            .take(self.active_tab.saturating_add(1))
            .filter(|t| t.path.is_some())
            .count()
            .saturating_sub(1);
        session::Session {
            clean: false,
            tabs,
            active,
        }
    }

    /// 每帧调用：状态变了才写盘，且最多 2 秒写一次（写盘是 IO，不能每帧做）。
    fn save_session_throttled(&mut self, force: bool) {
        let due = self
            .session_at
            .map(|t| t.elapsed().as_millis() >= 2000)
            .unwrap_or(true);
        if !due && !force {
            return;
        }
        let snap = self.session_snapshot();
        let Ok(json) = serde_json::to_string(&snap) else {
            return;
        };
        if self.session_json.as_deref() == Some(json.as_str()) {
            return;
        }
        if session::save(&snap).is_ok() {
            self.session_json = Some(json);
            self.session_at = Some(std::time::Instant::now());
        }
    }

    /// 正常退出：把会话标成干净的（下次启动就不提示"上次异常退出"）。
    fn mark_clean_exit(&mut self) {
        let mut snap = self.session_snapshot();
        snap.clean = true;
        let _ = session::save(&snap);
    }

    /// 开一页并把页码/缩放/滚动/旋转摆到上次的样子。
    fn restore_tab(&mut self, t: &session::SessionTab, ctx: &egui::Context, first: bool) {
        let path = std::path::PathBuf::from(&t.path);
        if first {
            self.open_initial(&path, ctx);
        } else {
            self.open_in_tab(&path, ctx);
        }
        // 打开失败（文件损坏/需要密码）时 page_count 还是 0，别硬套
        if self.doc.is_none() || self.page_count == 0 {
            return;
        }
        if t.zoom > 0.01 {
            self.scale = t.zoom.clamp(0.05, 40.0);
        }
        self.page_index = t.page.min(self.page_count.saturating_sub(1));
        self.scroll_y = t.scroll_y.max(0.0);
        self.offset = egui::vec2(t.offset.0, t.offset.1);
        self.rotation = match t.rotation {
            90 => 90,
            180 => 180,
            270 => 270,
            _ => 0,
        };
        self.request_render();
    }

    /// 启动时：上次没正常退出就把标签页带回来。
    fn restore_session(&mut self, ctx: &egui::Context) {
        let Some(sess) = session::recoverable() else {
            return;
        };
        let n = sess.tabs.len();
        for (i, t) in sess.tabs.iter().enumerate() {
            self.restore_tab(t, ctx, i == 0);
        }
        let active = sess.active.min(self.tabs.len().saturating_sub(1));
        if active != self.active_tab && !self.tabs.is_empty() {
            self.switch_tab(active);
        }
        self.toast(format!("上次没有正常退出，已恢复 {n} 个标签页"));
    }

    /// 在 `pt` 处落一个图库符号（默认放置框 48pt 见方）。
    fn place_symbol(&mut self, id: &str, page: usize, pt: Pt) {
        // 默认放置框：48pt 见方，跟着吸附走
        let size = 48.0f32;
        self.begin_edit();
        let shape = Shape::Symbol {
            id: id.to_string(),
            a: Pt::new(pt.x - size * 0.5, pt.y - size * 0.5),
            b: Pt::new(pt.x + size * 0.5, pt.y + size * 0.5),
        };
        let style = self.annot.style.clone();
        let new_id = self.annot.add(page, shape, style);
        self.annot.select_only(new_id);
        self.annot.sub = SubSel::None;
        self.toast("已放置符号（Esc 结束）");
    }

    /// 打开「存进图库」：把选中的标注（多选也行）抽成一个符号。
    fn begin_capture_symbol(&mut self) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            self.toast("先选中要存成符号的图形（可多选）");
            return;
        }
        // 默认值：用第一段文字当名字，没有就叫「符号 N」
        let n = self.symbols.len() + 1;
        let name = ids
            .iter()
            .filter_map(|id| self.annot.get(*id))
            .find_map(|a| {
                a.shape
                    .text()
                    .filter(|t| !t.trim().is_empty())
                    .map(|t| t.trim().to_string())
            })
            .unwrap_or_else(|| format!("符号 {n}"));
        let id = format!("user-{}", new_symbol_slug(&name, &self.symbols));
        self.capture_symbol = Some(CaptureSymbolDialog {
            id,
            name,
            category: kurisupdf::symbols::SymbolCategory::Other,
        });
    }

    /// 把弹窗里确认的符号真的存进图库（程序目录的 symbols/）。
    fn commit_capture_symbol(&mut self) {
        let Some(dlg) = self.capture_symbol.take() else {
            return;
        };
        let ids = self.annot.selected_ids();
        let items: Vec<&kurisupdf::annotations::Annotation> =
            ids.iter().filter_map(|id| self.annot.get(*id)).collect();
        if items.is_empty() {
            self.toast("选中的图形已经不在了");
            return;
        }
        let id = if dlg.id.trim().is_empty() {
            format!("user-{}", new_symbol_slug(&dlg.name, &self.symbols))
        } else {
            dlg.id.trim().to_string()
        };
        let name = if dlg.name.trim().is_empty() {
            id.clone()
        } else {
            dlg.name.trim().to_string()
        };
        let (def, skipped) = kurisupdf::symbols::SymbolDef::from_annotations(
            &items,
            id.clone(),
            name,
            dlg.category,
        );
        if def.paths.is_empty() && def.texts.is_empty() {
            self.toast("这些图形抽不出符号（测量/尺寸/图片不能进图库）");
            return;
        }
        // 存到程序目录的 symbols/：绿色版跟着 exe 走，换机器拷走就还在
        let dir = kurisupdf::symbols::SymbolLibrary::dir_near_exe()
            .unwrap_or_else(|| std::path::PathBuf::from("symbols"));
        match def.save_to_dir(&dir) {
            Ok(path) => {
                let added = self.symbols.add(def);
                self.pending_symbol = Some(id.clone());
                self.show_symbols = true;
                self.toast(if added {
                    format!("已存进图库：{id}{}（点画布即可放置）", if skipped > 0 {
                        format!("，跳过 {skipped} 个不适合的图形")
                    } else {
                        String::new()
                    })
                } else {
                    format!("这个 id 已经有符号了，换一个名字")
                });
                let _ = path;
            }
            Err(e) => self.toast(e),
        }
    }

    /// 把当前搜索词投给后台线程（空词直接清空结果）。
    pub(crate) fn search_submit(&mut self, ctx: &egui::Context) {
        let query = self.search.query.trim().to_string();
        if query.is_empty() {
            self.search.clear();
            self.search.pending = false;
            self.search.trigger_search = false;
            return;
        }
        self.search.mark_issued(&query);
        let tag = self.search.last_tag();
        let gen = self.doc_gen;
        let ci = true; // 大小写不敏感：图纸编号、图名经常大小写混着写
        let doc = self.doc.clone();
        self.search_service.run(doc, gen, query, ci, tag);
        ctx.request_repaint();
    }

    /// 收后台搜索结果（过期代次/过期搜索词自动丢）。
    fn poll_search(&mut self, ctx: &egui::Context) {
        while let Some(reply) = self.search_service.poll() {
            if reply.gen != self.doc_gen {
                continue;
            }
            let ms = self
                .search
                .issued_at
                .map(|t| t.elapsed().as_millis())
                .unwrap_or(0);
            self.search.apply_reply(&reply);
            self.search.trigger_search = false;
            if std::env::var("KURISU_TIMING").is_ok() {
                eprintln!("SEARCH 「{}」{}ms，命中 {} 处", reply.query, ms, reply.hits.len());
            }
            ctx.request_repaint();
        }
    }

    /// 开始「按参考点缩放」：先要求点基点，再点两个参考点。
    fn begin_scale_ref(&mut self, id: u64) {
        let Some(a) = self.annot.get(id) else { return };
        if !matches!(a.shape, Shape::Image { .. }) {
            self.toast("只有插入的图片能按参考点缩放");
            return;
        }
        self.annot.select_only(id);
        self.annot.tool = Tool::Select;
        self.annot.draft = None;
        let pick = ScaleRefPick {
            id,
            base: None,
            p1: None,
        };
        let hint = pick.hint();
        self.scale_ref = Some(pick);
        self.toast(hint);
    }

    /// 取点：基点 → 参考点 1 → 参考点 2，第三下落定时立即缩放。
    fn scale_ref_click(&mut self, page: usize, pt: Pt) {
        let Some(mut pick) = self.scale_ref.clone() else {
            return;
        };
        let Some(a) = self.annot.get(pick.id) else {
            self.scale_ref = None;
            return;
        };
        // 跨页取点没有几何意义（图片只属于一页）
        if a.page != page {
            self.toast("三下都要点在同一页上");
            return;
        }
        if pick.base.is_none() {
            pick.base = Some(pt);
            let hint = pick.hint();
            self.scale_ref = Some(pick);
            self.toast(hint);
        } else if pick.p1.is_none() {
            pick.p1 = Some(pt);
            let hint = pick.hint();
            self.scale_ref = Some(pick);
            self.toast(hint);
        } else {
            let (base, p1) = (pick.base.unwrap_or(pt), pick.p1.unwrap_or(pt));
            self.scale_ref = None;
            self.apply_scale_ref(pick.id, base, p1, pt);
        }
    }

    /// 缩放：绕基点把图片放大/缩小，使**宽度**等于参考点 1→2 的距离。
    fn apply_scale_ref(&mut self, id: u64, base: Pt, p1: Pt, p2: Pt) {
        let target = p1.dist(&p2);
        let Some(a) = self.annot.get(id) else { return };
        let (w, h) = match &a.shape {
            Shape::Image { a: c0, b: c1, .. } => (
                (c1.x - c0.x).abs(),
                (c1.y - c0.y).abs(),
            ),
            _ => return,
        };
        if w < 0.5 || h < 0.5 {
            self.toast("这张图片的放置框太小，先拖大一点再缩放");
            return;
        }
        if target < 0.5 {
            self.toast("两个参考点重合了，再点一次");
            return;
        }
        let s = (target / w).clamp(0.01, 100.0);
        // 绕基点缩放：基点不动，其余点按比例外扩/内收
        let scaled = |p: &Pt| Pt::new(base.x + (p.x - base.x) * s, base.y + (p.y - base.y) * s);
        self.annot.push_undo();
        let Some(item) = self.annot.get_mut(id) else { return };
        if let Shape::Image { a: c0, b: c1, .. } = &mut item.shape {
            *c0 = scaled(c0);
            *c1 = scaled(c1);
        }
        let (nw, nh) = (w * s, h * s);
        self.annot.select_only(id);
        self.toast(format!(
            "已按参考点缩放 {s:.3}×（宽 {w:.1} → {nw:.1} pt，高 {nh:.1} pt）"
        ));
    }

    fn clamp_scroll(&mut self, avail_height: f32) {
        let max = (self.doc_height() - avail_height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }

    // ===== 坐标换算（PDF 点 <-> 屏幕像素） =====

    /// 某页左上角在屏幕上的坐标。
    fn page_origin(&self, page: usize, avail: egui::Rect) -> Option<egui::Pos2> {
        let w = self.view_size_px(page).x;
        if self.continuous_mode {
            let tops = self.page_tops();
            let top = *tops.get(page)?;
            let screen_y = avail.top() - self.scroll_y + top;
            let x = avail.center().x - w * 0.5 + self.offset.x;
            Some(egui::pos2(x, screen_y))
        } else {
            if page != self.page_index {
                return None;
            }
            Some(avail.min + self.offset)
        }
    }

    fn pdf_to_screen(&self, page: usize, pt: Pt, avail: egui::Rect) -> Option<egui::Pos2> {
        let origin = self.page_origin(page, avail)?;
        let (w_pt, h_pt) = self.page_dims.get(page).copied()?;
        // 先算未旋转的页面内坐标，再按视图旋转
        let local = egui::pos2(pt.x * self.scale, (h_pt - pt.y) * self.scale);
        let rotated = rot_in_page(
            egui::vec2(w_pt * self.scale, h_pt * self.scale),
            self.rotation,
            local,
        );
        Some(origin + rotated.to_vec2())
    }

    fn screen_to_pdf(&self, page: usize, pos: egui::Pos2, avail: egui::Rect) -> Option<Pt> {
        let origin = self.page_origin(page, avail)?;
        let (w_pt, h_pt) = self.page_dims.get(page).copied()?;
        let local = egui::pos2(pos.x - origin.x, pos.y - origin.y);
        let unrot = unrot_in_page(
            egui::vec2(w_pt * self.scale, h_pt * self.scale),
            self.rotation,
            local,
        );
        Some(Pt::new(
            unrot.x / self.scale,
            h_pt - unrot.y / self.scale,
        ))
    }

    /// 屏幕位置落在哪一页上。
    fn page_at_screen(&self, pos: egui::Pos2, avail: egui::Rect) -> Option<usize> {
        if !self.continuous_mode {
            return Some(self.page_index);
        }
        let tops = self.page_tops();
        for page in 0..self.page_dims.len() {
            let size = self.view_size_px(page);
            let w = size.x;
            let h = size.y;
            let screen_y = avail.top() - self.scroll_y + tops[page];
            let x = avail.center().x - w * 0.5 + self.offset.x;
            let rect = egui::Rect::from_min_size(egui::pos2(x, screen_y), egui::vec2(w, h));
            if rect.contains(pos) {
                return Some(page);
            }
        }
        None
    }

    /// 删除当前选中的顶点（折线/多边形）。
    fn delete_selected_vertex(&mut self) {
        if let SubSel::Vertex(v) = self.annot.sub {
            let mut ok = false;
            self.begin_edit();
            if let Some(a) = self.annot.selected_mut() {
                ok = a.shape.remove_vertex(v);
            }
            if ok {
                self.annot.sub = SubSel::None;
            }
        }
    }

    /// 在选中的边中点插一个节点（和画布上双击边等价）。
    fn insert_vertex_on_edge(&mut self, edge: usize) {
        self.begin_edit();
        let mut new_idx = None;
        if let Some(a) = self.annot.selected_mut() {
            new_idx = a.shape.insert_vertex_on_edge(edge);
        }
        // 插完把新节点选中，方便接着拖它
        if let Some(i) = new_idx {
            self.annot.sub = SubSel::Vertex(i);
        }
    }

    /// 按重心极角重排多边形顶点（消除自交，把随手点的点变成简单多边形）。
    fn reorder_polygon(&mut self) {
        if self.annot.selected.is_none() {
            return;
        }
        self.begin_edit();
        let Some(a) = self.annot.selected_mut() else { return };
        if let Shape::Polygon { points, bulges } = &mut a.shape {
            let n = points.len();
            if n < 3 {
                return;
            }
            let cx = points.iter().map(|p| p.x).sum::<f32>() / n as f32;
            let cy = points.iter().map(|p| p.y).sum::<f32>() / n as f32;
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|&i, &j| {
                let ai = (points[i].y - cy).atan2(points[i].x - cx);
                let aj = (points[j].y - cy).atan2(points[j].x - cx);
                ai.partial_cmp(&aj).unwrap_or(std::cmp::Ordering::Equal)
            });
            let new_points: Vec<Pt> = order.iter().map(|&i| points[i]).collect();
            let new_bulges: Vec<f32> = order
                .iter()
                .map(|&i| bulges.get(i).copied().unwrap_or(0.0))
                .collect();
            *points = new_points;
            *bulges = new_bulges;
        }
    }

    /// 将选中的边设为弧线（默认曲率）或直线。
    fn set_edge_curved(&mut self, edge: usize, curved: bool) {
        let Some(id) = self.annot.selected else { return };
        self.begin_edit();
        let Some(a) = self.annot.get_mut(id) else { return };
        if curved {
            if let Some((p, q, _)) = a.shape.edge(edge) {
                let len = p.dist(&q);
                // 默认弧高约为边长的 15%
                a.shape.set_edge_bulge(edge, len * 0.15);
            }
        } else {
            a.shape.set_edge_bulge(edge, 0.0);
        }
    }

    /// 切换工具（清掉草稿和选中，避免旧工具的半成品状态泄漏）。
    fn set_tool(&mut self, t: Tool) {
        self.annot.draft = None;
        self.annot.selected = None;
        self.annot.tool = t;
        self.pending_pick = None;
        self.pending_stamp = None;
        self.dim_first = None;
        self.textsel.clear();
    }

    fn toggle_continuous(&mut self) {
        self.continuous_mode = !self.continuous_mode;
        self.page_textures.clear();
        self.streaming_page.clear();
        self.region_tex.clear();
        self.region_requested.clear();
        self.region_cache.clear();
        self.region_cache_hit = None;
        // 换文档：区域渲染的"不可用/超时"状态要重置，重新给一次机会
        self.region_unavailable = false;
        self.region_sent_at = None;
        self.requested.clear();
        self.offset = egui::Vec2::ZERO;
        if self.continuous_mode {
            let tops = self.page_tops();
            self.scroll_y = tops.get(self.page_index).copied().unwrap_or(0.0);
        }
        self.request_render();
    }

    // ===== 标注复制/粘贴 =====

    fn copy_annots(&mut self) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            self.toast("先选中标注");
            return;
        }
        let mut clip = Vec::new();
        for id in ids {
            if let Some(a) = self.annot.get(id) {
                if !a.from_pdf {
                    clip.push((a.shape.clone(), a.style.clone(), a.page));
                }
            }
        }
        if clip.is_empty() {
            self.toast("选中的是 PDF 自带标注，不能复制");
            return;
        }
        let n = clip.len();
        self.annot_clip = clip;
        self.toast(format!("已复制 {n} 个标注（Ctrl+V 粘贴）"));
    }

    fn paste_annots(&mut self) {
        if self.annot_clip.is_empty() {
            return;
        }
        let page = self.page_index;
        let offset = 10.0 / self.scale.max(0.05);
        let clip = self.annot_clip.clone();
        self.begin_edit();
        self.annot.multi.clear();
        let mut first = None;
        for (mut shape, style, _src_page) in clip {
            translate_shape(&mut shape, offset, -offset);
            let id = self.annot.add(page, shape, style);
            first.get_or_insert(id);
        }
        self.annot.selected = first;
        let n = self.annot_clip.len();
        self.toast(format!("已粘贴 {n} 个标注"));
    }

    /// 原地复制一份选中标注（偏移一点，方便看出复制成功）。
    fn duplicate_selected(&mut self) {
        let Some(id) = self.annot.selected else { return };
        let (mut shape, style, page) = match self.annot.get(id) {
            Some(a) if !a.from_pdf => (a.shape.clone(), a.style.clone(), a.page),
            _ => return,
        };
        let d = 8.0 / self.scale.max(0.05);
        translate_shape(&mut shape, d, -d);
        self.begin_edit();
        let nid = self.annot.add(page, shape, style);
        self.annot.selected = Some(nid);
        self.toast("已复制一份 (Ctrl+D)");
    }

    /// 调整选中标注的图层顺序（数组末尾 = 最上层）。
    ///
    /// 先问一句「还能不能再挪」，不能就只提示一下：直接压上去再改成空，
    /// 会把撤销栈白占一格（而且 undo 会顺手清掉选中，看着像"按坏了"）。
    fn move_layer(&mut self, dir: LayerMove) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            self.toast("先选中一个标注");
            return;
        }
        if !self.annot.can_reorder(&ids, dir) {
            let msg = match dir {
                LayerMove::Front => "已经压在最上面了",
                LayerMove::Forward => "再往上就没有了",
                LayerMove::Backward => "再往下就没有了",
                LayerMove::Back => "已经压在最下面了",
            };
            self.toast(msg);
            return;
        }
        self.begin_edit();
        self.annot.reorder(&ids, dir);
        self.toast(dir.label());
    }

    /// 标定比例尺时，把尺寸标注的两个端点画出来。
    ///
    /// 尺寸线离它被测的两个点偏了一个 `gap`，图上**没有任何可见标记**落在 a/b 上，
    /// 不给提示根本点不准；这里画空心圈，吸上了就实心 + 光圈。
    fn paint_calibrate_targets(&self, painter: &egui::Painter, avail: egui::Rect) {
        let accent = egui::Color32::from_rgb(240, 160, 40);
        let hit = self.snap_hint;
        for a in &self.annot.items {
            if !a.visible || !matches!(a.shape, Shape::Dimension { .. }) {
                continue;
            }
            for cp in a.shape.control_points().into_iter().take(2) {
                let cp = a.rot_pt(cp);
                let Some(sp) = self.pdf_to_screen(a.page, cp, avail) else {
                    continue;
                };
                let on = hit.map(|(p, h)| p == a.page && h.dist(&cp) < 1e-3).unwrap_or(false);
                if on {
                    painter.circle_filled(sp, 3.5, accent);
                    painter.circle_stroke(sp, 7.0, egui::Stroke::new(1.0, accent));
                } else {
                    painter.circle_stroke(sp, 3.5, egui::Stroke::new(1.2, accent));
                }
            }
        }
    }

    /// 放大镜：标定比例尺时看清落点（6 倍）。
    ///
    /// 内容取自页面纹理的 `uv` 子区域，所以视图旋转、缩放都不影响；
    /// 十字画在**吸附后**的位置上——看到的十字就是最终落点。
    /// 吸附放大镜要不要出现：只要吸上了就出（任何工具下，便于确认顶点/线中心），
    /// 标定比例尺时全程出（没吸上也要看准落点）。
    fn loupe_wanted(&self) -> bool {
        self.snap_hint.is_some() || self.annot.tool == Tool::Calibrate
    }

    fn paint_loupe(&self, painter: &egui::Painter, avail: egui::Rect, cursor: egui::Pos2) {
        if std::env::var("KURISU_NO_LOUPE").is_ok() {
            return;
        }
        let Some(page) = self.page_at_screen(cursor, avail) else {
            return;
        };
        let Some((w_pt, h_pt)) = self.page_dims.get(page).copied() else {
            return;
        };
        let Some(raw) = self.screen_to_pdf(page, cursor, avail) else {
            return;
        };
        let target = self
            .snap_hint
            .filter(|(p, _)| *p == page)
            .map(|(_, p)| p)
            .unwrap_or(raw);

        const SIZE: f32 = 138.0;
        const ZOOM: f32 = 6.0;
        let half = SIZE * 0.5;
        // 放大镜**不能压住属性条**：属性条就贴在选中图形旁边，放大镜默认也在光标旁，
        // 两个浮层一叠就看不清了。八个候选方位逐一打分：既不压属性条、也不出画布的
        // 直接用；都不行就挑"压得最少 + 出界最少"的那个。
        let gap = 30.0;
        let g = half + gap;
        let props = self.props_rect;
        let offsets = [
            egui::vec2(-g, -g),
            egui::vec2(g, -g),
            egui::vec2(-g, g),
            egui::vec2(g, g),
            egui::vec2(0.0, -g),
            egui::vec2(0.0, g),
            egui::vec2(-g, 0.0),
            egui::vec2(g, 0.0),
        ];
        let overlap = |a: egui::Rect, b: egui::Rect| -> f32 {
            let w = (a.right().min(b.right()) - a.left().max(b.left())).max(0.0);
            let h = (a.bottom().min(b.bottom()) - a.top().max(b.top())).max(0.0);
            w * h
        };
        let mut best: Option<(f32, egui::Rect)> = None;
        for off in offsets {
            let mut r = egui::Rect::from_center_size(cursor + off, egui::vec2(SIZE, SIZE));
            // 先夹进画布（夹完还可能压住属性条，那就靠打分挑最不碍事的）
            let dx = (avail.left() + 4.0 - r.left()).max(0.0)
                - (r.right() - (avail.right() - 4.0)).max(0.0);
            let dy = (avail.top() + 4.0 - r.top()).max(0.0)
                - (r.bottom() - (avail.bottom() - 4.0)).max(0.0);
            r = r.translate(egui::vec2(dx, dy));
            let outside = {
                let w = (r.right() - avail.right()).max(avail.left() - r.left()).max(0.0);
                let h = (r.bottom() - avail.bottom()).max(avail.top() - r.top()).max(0.0);
                (w + h) * SIZE
            };
            let area = props.map(|p| overlap(p.expand(4.0), r)).unwrap_or(0.0);
            let score = area * 4.0 + outside;
            if score <= 0.0 {
                best = Some((0.0, r));
                break;
            }
            if best.map(|(s, _)| score < s).unwrap_or(true) {
                best = Some((score, r));
            }
        }
        let rect = best
            .map(|(_, r)| r)
            .unwrap_or_else(|| egui::Rect::from_center_size(cursor, egui::vec2(SIZE, SIZE)));

        // 取图以光标与吸附点的**中点**为心：两边都留在视野里（顶点容差 12 屏幕像素，
        // 全按光标取图时十字会被顶到边缘），同时十字偏离中心多少就是吸附拉动了多少
        let ext = SIZE / (self.scale.max(1e-6) * ZOOM);
        let mid = Pt::new((raw.x + target.x) * 0.5, (raw.y + target.y) * 0.5);
        let uv = loupe_uv(mid, ext, w_pt, h_pt);
        let (u0, v0, u1, v1) = (uv.min.x, uv.min.y, uv.max.x, uv.max.y);
        if std::env::var("KURISU_LOUPE_DEBUG").is_ok() {
            eprintln!("LOUPE cursor={cursor:?} raw={:?} target={:?} uv=({u0:.4},{v0:.4})-({u1:.4},{v1:.4}) ext={ext} rect={rect:?}", (raw.x, raw.y), (target.x, target.y));
        }
        painter.rect_filled(rect.expand(2.0), 5.0, egui::Color32::from_gray(250));
        let (px0, py1) = (mid.x - ext * 0.5, mid.y + ext * 0.5); // 左上（PDF，y 向上）
        let (px1, py0) = (mid.x + ext * 0.5, mid.y - ext * 0.5); // 右下
        let top = h_pt - py1; // 图像坐标（v 向下）
        let bottom = h_pt - py0;
        // 放大镜单独渲一小块高清图（自己一条渲染线程，见 `request_loupe`）：
        // 放大 6 倍还拿 1:1 的整页图去拉，看到的只是一团糊。
        // 分辨率取**显示像素的 2 倍**（再配 mipmap 缩回去）：比 1:1 锐，
        // 又不像以前的 6 倍那样"渲大 6 倍只抽 1/6 的纹素"——细线会闪、会断。
        let need_px = (SIZE * self.ppp.max(1.0) * 2.0).round() as i32;
        let wanted = Region {
            x: px0,
            y: top,
            w: px1 - px0,
            h: bottom - top,
        };
        // 每帧都把"想要哪一块"记下来：`request_loupe` 自己判断够不够清、要不要重渲
        // （不能只在"没画成"时记——用旧图顶着的时候更需要赶紧补一块新的）
        self.loupe_want.set(Some((page, wanted, need_px)));
        let mut drawn = false;
        if let Some(lt) = &self.loupe_tex {
            if lt.page == page && lt.gen == self.doc_gen {
                let r = lt.region;
                // 指针挪了一点点、旧图还没完全盖住这一小块时，**照样用旧图**：
                // 边缘几像素靠夹取采样顶着，总比退回糊的整页图强。
                // 跑得太远（超过两块）才退回，免得整屏都是拉出来的色带。
                let far = (wanted.x + wanted.w * 0.5 - (r.x + r.w * 0.5)).abs() > r.w * 2.0
                    || (wanted.y + wanted.h * 0.5 - (r.y + r.h * 0.5)).abs() > r.h * 2.0;
                if !far {
                    painter.image(
                        lt.tex.id(),
                        rect,
                        egui::Rect::from_min_max(
                            egui::pos2((px0 - r.x) / r.w, (top - r.y) / r.h),
                            egui::pos2((px1 - r.x) / r.w, (bottom - r.y) / r.h),
                        ),
                        egui::Color32::WHITE,
                    );
                    drawn = true;
                }
            }
        }
        if !drawn {
            // 一块高清图都没有：先用区域图（1:1 屏幕像素）或整页图顶着。
            // 整页纹理不在（低内存被淘汰/还没出图）时，只要区域图盖住了就用区域图，
            // 不要因为整页纹理缺席就把放大镜整个吞掉。
            let mut used = false;
            if let Some(rt) = self.region_tex.get(&page) {
                let r = rt.region;
                if r.w > 0.5
                    && r.h > 0.5
                    && px0 >= r.x
                    && px1 <= r.right()
                    && top >= r.y
                    && bottom <= r.bottom()
                {
                    painter.image(
                        rt.tex.id(),
                        rect,
                        egui::Rect::from_min_max(
                            egui::pos2((px0 - r.x) / r.w, (top - r.y) / r.h),
                            egui::pos2((px1 - r.x) / r.w, (bottom - r.y) / r.h),
                        ),
                        egui::Color32::WHITE,
                    );
                    used = true;
                }
            }
            if !used {
                let Some(tex) = self.page_textures.get(&page) else {
                    return;
                };
                self.paint_page_uv_in_rect(&painter, rect, tex, (u0, v0, u1, v1));
            }
        }
        // 边框 + 十字（十字的位置 = 最终落点）
        let accent = egui::Color32::from_rgb(240, 160, 40);
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.5, accent), egui::StrokeKind::Inside);
        // 吸附点相对光标的偏移（PDF 的 y 向上，屏幕向下）
        let off = loupe_cross_offset(raw, target, self.scale, ZOOM);
        let c = (rect.center() + off)
            .clamp(rect.min + egui::vec2(4.0, 4.0), rect.max - egui::vec2(4.0, 4.0));
        let arm = 14.0;
        let line = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 60, 40, 200));
        painter.line_segment([c - egui::vec2(arm, 0.0), c + egui::vec2(arm, 0.0)], line);
        painter.line_segment([c - egui::vec2(0.0, arm), c + egui::vec2(0.0, arm)], line);
        painter.text(
            rect.left_bottom() + egui::vec2(6.0, -6.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{ZOOM:.0}×"),
            egui::FontId::proportional(11.0),
            egui::Color32::from_gray(90),
        );
    }

    /// 计算吸附后的点：优先吸附到已有顶点，其次页面像素（全分辨率、亚像素）；
    /// `Alt` 临时关闭，`Shift` 约束到 45° 倍数（相对 `anchor`）。
    fn snap_point(&self, page: usize, pt: Pt, anchor: Option<Pt>) -> (Pt, Option<Pt>) {
        let mods = self.last_modifiers;
        if !self.snap_enabled || mods.alt {
            return (pt, None);
        }
        // 顶点容差比像素大：尺寸标注的 a/b 在图上**没有可见标记**（尺寸线离它偏了
        // 一个 gap），半径给小了点上去也够不着，所以给 12 屏幕像素
        let vtx_tol = 12.0 / self.scale.max(0.05);
        let px_tol = 9.0 / self.scale.max(0.05);

        // 1) 已有顶点（更"硬"的目标，优先）
        let mut best: Option<(f32, Pt)> = None;
        for a in &self.annot.items {
            if a.page != page || !a.visible || a.locked {
                continue;
            }
            for cp in a.shape.control_points() {
                let cp = a.rot_pt(cp);
                let d = cp.dist(&pt);
                if d <= vtx_tol && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                    best = Some((d, cp));
                }
            }
        }
        if let Some((_, cp)) = best {
            return (cp, Some(cp));
        }

        // 2) 页面像素边缘（全分辨率 + 亚像素，吸到线的中心而不是边）
        //
        // 图源有两种：**区域图**（深度放大时屏幕上真正看到的那张，1 纹理像素 ≈ 1 屏幕像素）
        // 和整页图（放大时只是占位底图，分辨率按窗口来）。
        // 旧实现要求整页图宽度**正好等于**当前需要的宽度才肯吸——深度放大下这个条件
        // 永远不成立（整页图停在窗口宽度上），于是放大看图纸时吸附整个失效。
        let mut snapped: Option<Pt> = None;
        if let Some((w_pt, h_pt)) = self.page_dims.get(page).copied() {
            if w_pt > 1.0 && h_pt > 1.0 {
                let v_down = h_pt - pt.y;
                let debug = std::env::var("KURISU_SNAP_DEBUG").is_ok();
                // 2a) 区域图：最清晰，优先
                if let Some(rt) = self.region_tex.get(&page) {
                    let r = rt.region;
                    if let Some(color) = rt.color.as_ref() {
                        if r.w > 0.5
                            && r.h > 0.5
                            && pt.x >= r.x
                            && pt.x <= r.right()
                            && v_down >= r.y
                            && v_down <= r.bottom()
                        {
                            let tw = color.resolution()[0] as f32;
                            let u = ((pt.x - r.x) / r.w).clamp(0.0, 1.0);
                            let v = ((v_down - r.y) / r.h).clamp(0.0, 1.0);
                            let radius_px = (px_tol * tw / r.w).max(2.0);
                            if let Some((su, sv)) = kurisupdf::snap::nearest_line_center(
                                color.as_ref(),
                                u,
                                v,
                                radius_px,
                                28.0,
                            ) {
                                snapped = Some(Pt::new(
                                    r.x + su * r.w,
                                    h_pt - (r.y + sv * r.h),
                                ));
                                if debug {
                                    eprintln!("SNAP region hit -> {:?}", snapped);
                                }
                            }
                        }
                    }
                }
                // 2b) 整页图：区域图没覆盖（或还没渲好）时用；太糊就别硬吸
                if snapped.is_none() {
                    match self.page_textures.get(&page) {
                        Some(tex) => match tex.color.as_ref() {
                            // 这一页的 CPU 像素被省掉了（低内存）：标记一下，下一帧补渲再吸附
                            None => self.color_refill_cell.set(Some(page)),
                            Some(color) => {
                                let tw = color.resolution()[0] as f32;
                                let precision = (w_pt / tw) * self.scale; // 1 像素 ≈ 多少屏幕像素
                                // 精度阈值放到 4：慢机上区域图可能还在路上，原先要求
                                // 宽度正好匹配，放大一点后吸附就彻底失效、放大镜也不出来。
                                if tw >= 32.0 && precision <= 4.0 {
                                    let u = (pt.x / w_pt).clamp(0.0, 1.0);
                                    let v = (v_down / h_pt).clamp(0.0, 1.0);
                                    let radius_px = (px_tol / w_pt) * tw;
                                    // 阈值 28：图纸上的细线（0.13mm）在 100% 下只有半个像素宽，太严会吸不上
                                    let hit = kurisupdf::snap::nearest_line_center(
                                        color.as_ref(),
                                        u,
                                        v,
                                        radius_px.max(2.0),
                                        28.0,
                                    );
                                    if debug {
                                        eprintln!("SNAP page hit={:?}", hit);
                                    }
                                    if let Some((su, sv)) = hit {
                                        snapped = Some(Pt::new(su * w_pt, h_pt - sv * h_pt));
                                    }
                                }
                            }
                        },
                        None => {}
                    }
                }
            }
        }

        let mut out = snapped.unwrap_or(pt);
        // 3) 正交约束
        if mods.shift {
            if let Some(a) = anchor {
                let (dx, dy) = (out.x - a.x, out.y - a.y);
                let len = (dx * dx + dy * dy).sqrt();
                if len > 1e-3 {
                    let ang = dy.atan2(dx);
                    let step = std::f32::consts::FRAC_PI_4;
                    let snap_ang = (ang / step).round() * step;
                    out = Pt::new(a.x + len * snap_ang.cos(), a.y + len * snap_ang.sin());
                }
            }
        }
        let hint = if snapped.is_some() { Some(out) } else { None };
        (out, hint)
    }

    /// 导出测量结果 CSV。
    fn export_csv(&mut self) {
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
    fn export_annot_list_csv(&mut self) {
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
    fn export_diagnostic(&mut self, pixels_per_point: f32) {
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
    fn annot_list_panel(&mut self, ui: &mut egui::Ui) {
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
                // 图层顺序：列表和图层一样排序（上面 = 压在上面），按钮就放在"置顶"那侧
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
                    // 从最上层往下列：和“图层”面板一致，第一条就是最上面的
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
                    self.mark_annotations_dirty();
                }
                if let Some((id, l)) = set_locked {
                    if let Some(a) = self.annot.items.iter_mut().find(|a| a.id == id) {
                        a.locked = l;
                    }
                    self.mark_annotations_dirty();
                }
                if let Some(dir) = layer {
                    self.move_layer(dir);
                }
            });
    }

    /// 把标注写回 PDF（另存为新文件，绝不覆盖源文件）。
    fn write_back_pdf(&mut self) {
        let Some(src) = self.doc_path.clone() else {
            self.toast("先打开一个 PDF");
            return;
        };
        if self.annot.items.iter().all(|a| a.from_pdf) {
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
        match kurisupdf::pdfwrite::write_annotations(
                &src,
                &dst,
                &self.annot.items,
                &self.annot.hidden_pdf,
                self.password.as_deref(),
                &self.symbols,
                &self.annot.seq,
            ) {
            Ok(r) => self.toast(format!(
                "已写回 {} 个标注{} → {}",
                r.written,
                if r.skipped > 0 {
                    format!("（{} 个形状不支持，已跳过）", r.skipped)
                } else {
                    String::new()
                },
                dst.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
            )),
            Err(e) => self.toast(format!("写回失败：{e}")),
        }
    }

    /// 开始一次可撤销的改动：压栈 + 标记待保存。
    /// 给当前选中的文字加高亮 / 删除线（用"选字模式"拖选出来的范围）。
    fn mark_text_selection(&mut self, kind: annotations::TextMarkKind) {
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
    fn rotate_selected(&mut self, rad: f32) {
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

    fn begin_edit(&mut self) {
        self.annot.push_undo();
        self.mark_annotations_dirty();
    }

    /// 标注内容变了：标记待自动保存。
    fn mark_annotations_dirty(&mut self) {
        if self.save_path.is_some() {
            self.save_dirty = Some(std::time::Instant::now());
        }
    }

    /// 立即保存项目文件（标注 + 比例尺），返回结果。
    fn save_project_now(&mut self) {
        if let Some(path) = &self.save_path {
            let text = self.annot.to_project_json();
            match std::fs::write(path, text) {
                Ok(_) => {
                    self.save_dirty = None;
                }
                Err(e) => {
                    self.status = format!("保存项目失败：{e}");
                }
            }
        } else if let Some(doc) = &self.doc {
            // 没有记录路径时用当前文档名（open_pdf 时已设置 save_path）
            eprintln!("保存项目失败：没有项目文件路径");
            let _ = doc;
        }
    }

    /// 自动保存：用结构哈希判断有没有改动（这样拖动顶点、改样式也能捕获）
    fn autosave_tick(&mut self) {
        let Some(path) = self.save_path.clone() else { return };
        let h = self.annot.user_hash();
        if h == self.saved_hash {
            self.save_dirty = None;
            return;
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
        match std::fs::write(&path, text) {
            Ok(_) => {
                self.saved_hash = h;
                self.save_dirty = None;
            }
            Err(e) => {
                self.toast(format!("自动保存失败：{e}"));
                self.save_dirty = None;
            }
        }
    }

    /// 旧的自动保存实现（保留名字避免重复定义时误删）
    #[allow(dead_code)]
    fn autosave_tick_legacy(&mut self) {
        if let (Some(d), Some(p)) = (self.save_dirty.take(), self.save_path.clone()) {
            if d.elapsed() > std::time::Duration::from_millis(1500) {
                let text = self.annot.to_project_json();
                if std::fs::write(&p, text).is_ok() {
                    self.status = "已自动保存".to_owned();
                }
            } else {
                self.save_dirty = Some(d);
            }
        }
    }

    /// 把当前样式保存为新建标注的默认样式（写入 exe 同目录）。
    fn save_style_as_default(&mut self) {
        self.annot.default_style = self.annot.style.clone();
        match defaults_path() {
            Some(path) => match std::fs::write(&path, self.annot.style.to_conf()) {
                Ok(_) => self.toast(format!("已存为默认样式：{}", path.display())),
                Err(e) => self.toast(format!("已存为默认样式（写文件失败：{e}）")),
            },
            None => self.toast("已存为默认样式（仅本次运行有效）"),
        }
    }

    /// 取某页的字符边界（带缓存）。
    fn page_chars(&mut self, page: usize) -> std::sync::Arc<Vec<textsel::CharBox>> {
        if let Some(c) = self.chars_cache.get(&page) {
            return c.clone();
        }
        let chars = match &self.doc {
            Some(doc) => textsel::load_chars(doc, page),
            None => Vec::new(),
        };
        let arc = std::sync::Arc::new(chars);
        self.chars_cache.insert(page, arc.clone());
        arc
    }

    /// 文字选中工具的鼠标处理。
    fn handle_text_select(
        &mut self,
        avail: egui::Rect,
        mouse: Option<egui::Pos2>,
        pressed: bool,
        down: bool,
        released: bool,
    ) -> bool {
        let Some(pos) = mouse else {
            return false;
        };
        if !avail.contains(pos) {
            return false;
        }
        let Some(page) = self.page_at_screen(pos, avail) else {
            return false;
        };
        let Some(pt) = self.screen_to_pdf(page, pos, avail) else {
            return false;
        };
        // 4 屏幕像素对应的 PDF 点
        let pad = 4.0 / self.scale.max(0.05);

        if pressed {
            let chars = self.page_chars(page);
            if let Some(i) = textsel::TextSel::index_at(&chars, pt.x, pt.y, pad) {
                self.textsel.page = page;
                self.textsel.anchor = Some(i);
                self.textsel.focus = Some(i);
            } else {
                self.textsel.clear();
            }
            return true;
        }
        if down && self.textsel.anchor.is_some() && self.textsel.page == page {
            let chars = self.page_chars(page);
            if let Some(i) = textsel::TextSel::index_at(&chars, pt.x, pt.y, pad) {
                self.textsel.focus = Some(i);
            }
            return true;
        }
        if released && self.textsel.is_active() {
            // 选完立刻进剪贴板——这个工具的主要用途就是复制
            self.copy_text_selection();
            return true;
        }
        false
    }

    /// 显示一条短暂的状态提示（底部浮出，约 1.8 秒后淡出）。
    fn toast(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_time = Some(std::time::Instant::now());
    }

    /// 把当前文字选中复制到系统剪贴板，返回是否复制了内容。
    fn copy_text_selection(&mut self) -> bool {
        let page = self.textsel.page;
        let text = self
            .chars_cache
            .get(&page)
            .map(|c| self.textsel.text(c))
            .unwrap_or_default();
        if text.is_empty() {
            return false;
        }
        let n = text.chars().count();
        // egui 的 copy_text 依赖 eframe 的 clipboard feature（会带入 Linux 依赖），
        // 这里直接用 Win32 剪贴板
        if clipboard::set_text(&text) {
            self.toast(format!("已复制 {n} 个字"));
            true
        } else {
            self.toast("复制失败：剪贴板被占用");
            false
        }
    }

    /// 底部状态提示（复制成功等），约 1.8 秒后淡出。
    fn draw_toast(&self, painter: &egui::Painter, avail: egui::Rect, ctx: &egui::Context) {
        let Some(t0) = self.status_time else { return };
        let age = t0.elapsed().as_secs_f32();
        if age > 1.8 || self.status.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let alpha = if age > 1.4 {
            (((1.8 - age) / 0.4).clamp(0.0, 1.0) * 215.0) as u8
        } else {
            215
        };
        let galley = painter.layout_no_wrap(
            self.status.clone(),
            egui::FontId::proportional(13.0),
            egui::Color32::from_rgb(245, 245, 245),
        );
        let pad = egui::vec2(12.0, 7.0);
        let size = galley.size() + pad * 2.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(avail.center().x - size.x * 0.5, avail.bottom() - size.y - 20.0),
            size,
        );
        painter.rect_filled(rect, 8.0, egui::Color32::from_black_alpha(alpha));
        painter.galley(rect.min + pad, galley, egui::Color32::WHITE);
    }

    /// 画文字选中高亮。
    fn draw_text_selection(&self, painter: &egui::Painter, avail: egui::Rect) {
        if !self.textsel.is_active() {
            return;
        }
        let page = self.textsel.page;
        let Some(chars) = self.chars_cache.get(&page) else {
            return;
        };
        textsel::paint_selection(painter, chars, &self.textsel, |x, y| {
            self.pdf_to_screen(page, Pt::new(x, y), avail)
        });
    }

    /// 按当前工具设置鼠标光标（放在帧末统一设置，避免被后续控件覆盖）。
    fn apply_cursor(&self, ctx: &egui::Context) {
        let Some(pos) = self.pointer_pos else { return };
        if !self.last_viewport.contains(pos) {
            return;
        }
        if over_floating(&[self.props_rect, self.editor_rect, self.menu_rect], Some(pos)) {
            return;
        }
        // 指针在拾色器/下拉弹层等上层 egui 区域上时，交给它们自己决定光标
        if ctx
            .layer_id_at(pos)
            .map(|l| l != egui::LayerId::background())
            .unwrap_or(false)
        {
            return;
        }
        // 手型：用内嵌位图（张开手掌 / 拖动时握拳）
        if self.annot.tool == Tool::Hand {
            let img = self
                .cursors
                .pick(ctx.pixels_per_point(), self.pointer_down);
            ctx.set_cursor_image(Some(img));
            ctx.set_cursor_icon(egui::CursorIcon::Default);
            return;
        }
        // 其它模式：清掉自定义光标，回到系统光标
        ctx.set_cursor_image(None);
        ctx.set_cursor_icon(mode_cursor(self.annot.tool, self.pointer_down));
    }

    /// 调试用：把当前窗口画面存成 PNG（KURISU_SNAPSHOT=<path>）。
    fn snap_after_frame(&mut self, _frame: &mut eframe::Frame, ctx: &egui::Context) {
        static SNAP_PATH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let Some(path) = SNAP_PATH
            .get_or_init(|| std::env::var("KURISU_SNAPSHOT").ok())
            .clone()
        else {
            return;
        };
        // 图已经落盘：这一帧就退出（以前要再等 20 帧，白占着窗口）
        if SNAP_SAVED.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!("SNAPSHOT: 完成，退出");
            std::process::exit(0);
        }
        self.snap_frames += 1;
        if self.snap_frames == 15 && std::env::var("KURISU_CHECK_TITLEBAR").is_ok() {
            if let Some((l, t, r, b)) = winbar::window_rect() {
                println!(
                    "TITLEBAR 窗口矩形=({l},{t},{r},{b}) 想要={:?} 左上取样={:?} 标题栏取样={:?} 右边缘={:?}",
                    theme::panel_rgb(self.theme_dark),
                    winbar::sample_pixel(l + 3, t + 3),
                    winbar::sample_pixel(l + 60, t + 15),
                    winbar::sample_pixel(r - 3, t + 200),
                );
            }
        }
        let at: u32 = std::env::var("KURISU_SNAPSHOT_FRAME")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(20);
        if self.snap_frames < at {
            ctx.request_repaint();
        } else if self.snap_frames == at {
            {
                eprintln!("SNAPSHOT: 请求截图 frame={at}");
                let p2 = path.clone();
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.resolution();
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for px in image.pixels() {
                        rgba.extend_from_slice(&[px.r(), px.g(), px.b(), px.a()]);
                    }
                    match image::save_buffer(
                        &p2,
                        &rgba,
                        w as u32,
                        h as u32,
                        image::ColorType::Rgba8,
                    ) {
                        Ok(_) => eprintln!("SNAPSHOT: 已保存 {p2} ({w}x{h})"),
                        Err(e) => eprintln!("SNAPSHOT: 保存失败 {e}"),
                    }
                    SNAP_SAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                });
                ctx.request_repaint();
            }
        } else if self.snap_frames <= at + 20 {
            ctx.request_repaint();
            if self.snap_frames == at + 20 {
                eprintln!("SNAPSHOT: 等待超时，关闭");
            }
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// 运行时绑定 pdfium.dll（首次运行引导用）。
    fn try_bind_pdfium(&mut self, path: &std::path::Path) {
        match Pdfium::bind_to_library(path) {
            Ok(b) => {
                self.pdfium = Some(Box::leak(Box::new(Pdfium::new(b))) as &'static Pdfium);
                self.status = format!("已加载 PDFium：{}", path.display());
                self.toast("PDFium 已就绪，可以打开 PDF 了");
            }
            Err(e) => {
                self.status = format!("加载失败：{e}");
                self.toast(format!("加载 PDFium 失败：{e}"));
            }
        }
    }

    /// 找不到 pdfium.dll 时的引导窗。
    fn empty_state(
        &mut self,
        painter: &egui::Painter,
        avail: egui::Rect,
        response: &egui::Response,
        ctx: &egui::Context,
    ) {
        // 鼠标进来就变成"可点"的手型
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let c = avail.center();
        let text = if self.theme_dark {
            egui::Color32::from_gray(215)
        } else {
            egui::Color32::from_gray(70)
        };
        let dim = if self.theme_dark {
            egui::Color32::from_gray(140)
        } else {
            egui::Color32::from_gray(120)
        };

        // 应用图标（A 徽记）
        // 64 是预渲染档位里真正有的一张：按 1:1 画出来，不做任何缩放
        let badge = 64.0;
        let badge_rect = egui::Rect::from_center_size(
            egui::pos2(c.x, c.y - 58.0),
            egui::vec2(badge, badge),
        );
        if let Some(tex) = self.app_icon_tex(ctx, badge) {
            painter.image(
                tex.id(),
                badge_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }

        painter.text(
            egui::pos2(c.x, c.y + 8.0),
            egui::Align2::CENTER_CENTER,
            "点击任意位置打开 PDF",
            egui::FontId::proportional(20.0),
            text,
        );
        painter.text(
            egui::pos2(c.x, c.y + 34.0),
            egui::Align2::CENTER_CENTER,
            "也可以 Ctrl+O，或者把 PDF 拖进窗口",
            egui::FontId::proportional(13.0),
            dim,
        );
        // 状态行（PDFium 没就绪时显示原因）
        if !self.status.starts_with("就绪") {
            painter.text(
                egui::pos2(c.x, c.y + 58.0),
                egui::Align2::CENTER_CENTER,
                &self.status,
                egui::FontId::proportional(12.0),
                dim,
            );
        }

        // 整块画布都能点（用 allocate_rect 的那个 response，避免和画布抢事件）
        if empty_click_opens(self.doc.is_some(), response.clicked()) {
            self.open_requested = true;
            // 空闲时不会自己重绘下一帧，这里必须主动叫一帧，
            // 否则点了之后对话框要等到下一次鼠标移动才弹出来
            ctx.request_repaint();
        }
    }

    /// 取一张够用的图标纹理（`px` 是逻辑尺寸，内部换算成屏幕像素）。
    /// 每个尺寸都是单独超采样渲染的，所以 16px 也是清晰的。
    ///
    /// 挑「不小于需要的那一档」而不是「最接近的」：宁可把 64 缩到 56，
    /// 也不要把 48 放大到 56 —— 放大一定糊，那正是空状态徽记看着粗糙的原因。
    fn app_icon_tex(&mut self, ctx: &egui::Context, px: f32) -> Option<egui::TextureHandle> {
        let want = (px * ctx.pixels_per_point()).round().max(8.0) as u32;
        let bucket = APP_ICON_SIZES
            .iter()
            .copied()
            .find(|s| *s >= want)
            .unwrap_or(*APP_ICON_SIZES.last()?);
        if let Some(t) = self.app_icon_tex.get(&bucket) {
            return Some(t.clone());
        }
        let bytes = app_icon_bytes(bucket);
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (w, h_px) = img.dimensions();
        let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h_px as usize], img.as_raw());
        let tex = ctx.load_texture(
            format!("app-icon-{bucket}"),
            ci,
            egui::TextureOptions::LINEAR,
        );
        self.app_icon_tex.insert(bucket, tex.clone());
        Some(tex)
    }

    fn handle_search_keys(&mut self, ctx: &egui::Context) {
        if !self.search.has_results() {
            return;
        }
        let (enter, shift) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift));
        if enter {
            let target = if let Some(hit) = self.search.next_hit(!shift) {
                Some((hit.page, hit.rect))
            } else {
                None
            };
            if let Some((page, rect)) = target {
                self.page_index = page;
                if self.continuous_mode {
                    // 滚动到命中的位置
                    let tops = self.page_tops();
                    let page_top = tops.get(page).copied().unwrap_or(0.0);
                    let hit_y = (self.page_dims[page].1 - rect.max.y) * self.scale;
                    self.scroll_y = (page_top + hit_y - self.last_viewport.height() * 0.4).max(0.0);
                }
                ctx.request_repaint();
            }
        }
    }
}

impl Drop for PdfApp {
    fn drop(&mut self) {
        // 退出时清掉临时镜像（工作副本的显示副本，不是用户文件）
        if let Some(w) = self.working.take() {
            let _ = std::fs::remove_file(&w.temp);
        }
        for t in self.tabs.drain(..) {
            if let Some(st) = t.state {
                if let Some(w) = st.working {
                    let _ = std::fs::remove_file(&w.temp);
                }
            }
        }
    }
}

impl eframe::App for PdfApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        diag::stage("退出：销毁 GL 资源/窗口");
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // 窗口标题以这里为准（winit 某些路径会用 app_name 覆盖 viewport 标题）
        if !self.title_sent {
            self.title_sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Title("KURISUpdf".to_owned()));
        }
        if !self.frame_ready {
            self.frame_ready = true;
            titlebar::enable_custom_frame();
        }

        self.ui_impl(ui);
        if !self.close_allowed && self.close_save_rx.is_none() {
            diag::stage("界面主循环");
        }
        self.snap_after_frame(_frame, &ctx);
    }
}

/// 平移一个形状。
/// 手型工具的自定义光标位图（Photoshop 风格：张开手掌 / 握拳）。
///
/// 系统光标里没有「张开的手」，winit 还会把 Grab 映射成四向箭头，
/// 所以这里内嵌 PNG，用 egui 的自定义光标通道显示。
struct HandCursors {
    /// 32px：100% 缩放
    open_32: egui::CustomCursorImage,
    closed_32: egui::CustomCursorImage,
    /// 48px：高 DPI
    open_48: egui::CustomCursorImage,
    closed_48: egui::CustomCursorImage,
}

impl HandCursors {
    fn load() -> Self {
        Self {
            open_32: cursor_image(include_bytes!("../assets/hand_open_32.png")),
            closed_32: cursor_image(include_bytes!("../assets/hand_closed_32.png")),
            open_48: cursor_image(include_bytes!("../assets/hand_open_48.png")),
            closed_48: cursor_image(include_bytes!("../assets/hand_closed_48.png")),
        }
    }

    /// 按 DPI 和按下状态取对应位图。
    fn pick(&self, pixels_per_point: f32, down: bool) -> egui::CustomCursorImage {
        let hi = pixels_per_point > 1.25;
        match (hi, down) {
            (false, false) => self.open_32.clone(),
            (false, true) => self.closed_32.clone(),
            (true, false) => self.open_48.clone(),
            (true, true) => self.closed_48.clone(),
        }
    }
}

/// 把内嵌 PNG 转成 egui 的自定义光标（热点放在手掌中心）。
fn cursor_image(png: &[u8]) -> egui::CustomCursorImage {
    let img = image::load_from_memory(png)
        .expect("内嵌光标位图损坏")
        .to_rgba8();
    let (w, h) = img.dimensions();
    egui::CustomCursorImage {
        rgba: std::sync::Arc::from(img.into_raw().into_boxed_slice()),
        size: [w as u16, h as u16],
        // 手掌中心：约 (52%, 62%)
        hotspot: [
            (w as f32 * 0.52).round() as u16,
            (h as f32 * 0.62).round() as u16,
        ],
    }
}

/// 属性条的标称宽度。
pub(crate) const PROPS_W: f32 = 238.0;
/// 拾色器弹层大约需要的高度，属性条要给它留出空间。
const PICKER_ROOM: f32 = 420.0;

/// 计算属性条该放在哪里：不压住图形、不出窗口，并尽量给拾色器留出下方空间。
/// 返回 (选择的方位, 位置)，方位 0上 1右 2左 3下，用于下次防抖。
pub(crate) fn place_panel(
    viewport: egui::Rect,
    shape_rect: egui::Rect,
    size: egui::Vec2,
    slot: usize,
) -> (usize, egui::Pos2) {
    let gap = 10.0;
    let candidates = [
        egui::pos2(shape_rect.left(), shape_rect.top() - size.y - gap),
        egui::pos2(shape_rect.right() + gap, shape_rect.top()),
        egui::pos2(shape_rect.left() - size.x - gap, shape_rect.top()),
        egui::pos2(shape_rect.left(), shape_rect.bottom() + gap),
    ];
    let inside = |p: egui::Pos2| viewport.contains_rect(egui::Rect::from_min_size(p, size));
    let clear = |p: egui::Pos2| !egui::Rect::from_min_size(p, size).intersects(shape_rect);
    let room_below = |p: egui::Pos2| p.y + size.y + PICKER_ROOM <= viewport.bottom();

    // 1) 不压图形、不出窗口、还给拾色器留够下方空间
    for k in 0..4 {
        let i = (slot + k) % 4;
        if inside(candidates[i]) && clear(candidates[i]) && room_below(candidates[i]) {
            return (i, candidates[i]);
        }
    }
    // 2) 只要求不压图形、不出窗口
    for k in 0..4 {
        let i = (slot + k) % 4;
        if inside(candidates[i]) && clear(candidates[i]) {
            return (i, candidates[i]);
        }
    }
    // 3) 兜底：夹进窗口（图形几乎铺满时允许重叠）
    let p = candidates[0];
    let max_y = (viewport.bottom() - size.y - 6.0).max(viewport.top() + 6.0);
    let max_x = (viewport.right() - size.x - 6.0).max(viewport.left() + 6.0);
    (
        0,
        egui::pos2(
            p.x.clamp(viewport.left() + 6.0, max_x),
            p.y.clamp(viewport.top() + 6.0, max_y),
        ),
    )
}

/// 各模式的鼠标光标：标注=箭头/十字，手型=手（拖动时抓握），选字=I 形。
fn mode_cursor(tool: Tool, _down: bool) -> egui::CursorIcon {
    match tool {
        // Windows 上 winit 把 Grab/Grabbing 映射成 IDC_SIZEALL（四向箭头，像个罗盘），
        // 所以在 Windows 用 Pointer（IDC_HAND，手形）才是真正的"手"。
        Tool::Hand => egui::CursorIcon::PointingHand,
        Tool::TextSelect => egui::CursorIcon::Text,
        Tool::Select => egui::CursorIcon::Default,
        _ => egui::CursorIcon::Crosshair,
    }
}

/// 页面内坐标的旋转（原点在页面左上角，y 向下）。
///
/// `size` 是**未旋转**的页面尺寸（像素或点都行）；`rotation` 取 0/90/180/270，
/// 表示把页面顺时针转多少度显示。返回值仍在"转后"的页面框内。
pub(crate) fn rot_in_page(size: egui::Vec2, rotation: u16, p: egui::Pos2) -> egui::Pos2 {
    match rotation % 360 {
        90 => egui::pos2(size.y - p.y, p.x),
        180 => egui::pos2(size.x - p.x, size.y - p.y),
        270 => egui::pos2(p.y, size.x - p.x),
        _ => p,
    }
}

/// `rot_in_page` 的逆运算。
fn unrot_in_page(size: egui::Vec2, rotation: u16, p: egui::Pos2) -> egui::Pos2 {
    match rotation % 360 {
        90 => egui::pos2(p.y, size.y - p.x),
        180 => egui::pos2(size.x - p.x, size.y - p.y),
        270 => egui::pos2(size.x - p.y, p.x),
        _ => p,
    }
}

/// 指针是否落在浮动窗（属性面板 / 文字编辑）上。
///
/// 只有这两个窗会挡住画布；画布本身绝不能被算成「在 UI 上」。
pub(crate) fn over_floating(rects: &[Option<egui::Rect>], pos: Option<egui::Pos2>) -> bool {
    let Some(pos) = pos else { return false };
    rects
        .iter()
        .flatten()
        .any(|r| r.contains(pos))
}

/// 标注类型的中文名（用于属性窗标题）。
pub(crate) fn shape_kind_label(shape: &Shape) -> &'static str {
    kurisupdf::annotations::shape_label(shape)
}

pub(crate) fn translate_shape(shape: &mut Shape, dx: f32, dy: f32) {
    let mv = |p: &mut Pt| {
        p.x += dx;
        p.y += dy;
    };
    match shape {
        Shape::Rect { a, b }
        | Shape::Ellipse { a, b }
        | Shape::Line { a, b, .. }
        | Shape::Arrow { a, b, .. }
        | Shape::Symbol { a, b, .. }
        | Shape::Image { a, b, .. } => {
            mv(a);
            mv(b);
        }
        Shape::Polyline { points, .. }
        | Shape::Polygon { points, .. }
        | Shape::Freehand { points } => {
            for p in points.iter_mut() {
                mv(p);
            }
        }
        Shape::Label { pos, anchor, .. } => {
            mv(pos);
            mv(anchor);
        }
        Shape::Text { pos, .. } => mv(pos),
        Shape::TextMark { rects, .. } => {
            for (a, b) in rects.iter_mut() {
                mv(a);
                mv(b);
            }
        }
        Shape::MeasureLen { points }
        | Shape::MeasureArea { points, .. } => {
            for p in points.iter_mut() {
                mv(p);
            }
        }
        Shape::Dimension { a, b, .. } => {
            mv(a);
            mv(b);
        }
        Shape::Angle { a, b, c } => {
            mv(a);
            mv(b);
            mv(c);
        }
        Shape::Stamp { a, b, .. } => {
            mv(a);
            mv(b);
        }
        Shape::Radius { center, on } => {
            mv(center);
            mv(on);
        }
        Shape::Coord { p } => mv(p),
    }
}

/// 判断形状是否退化（太小，不值得保留）。
pub(crate) fn is_degenerate(shape: &Shape) -> bool {
    match shape {
        Shape::Rect { a, b }
        | Shape::Ellipse { a, b }
        | Shape::Line { a, b, .. }
        | Shape::Arrow { a, b, .. }
        | Shape::Symbol { a, b, .. }
        | Shape::Image { a, b, .. }
        => (a.x - b.x).abs() < 1.5 && (a.y - b.y).abs() < 1.5,
        Shape::Polyline { points, .. } => points.len() < 2,
        Shape::Polygon { points, .. } => points.len() < 3,
        Shape::Freehand { points } => points.len() < 2,
        Shape::Label { .. } | Shape::Text { .. } => false,
        Shape::MeasureLen { points } => points.len() < 2,
        Shape::MeasureArea { points, .. } => points.len() < 3,
        Shape::Dimension { a, b, .. } => a.dist(b) < 1.5,
        Shape::Angle { a, b, c } => a.dist(b) < 1.5 || b.dist(c) < 1.5,
        Shape::Radius { center, on } => center.dist(on) < 1.5,
        Shape::Coord { .. } => false,
        Shape::Stamp { a, b, .. } => (a.x - b.x).abs() < 8.0 || (a.y - b.y).abs() < 6.0,
        // 文字标记只要有一行就算有效
        Shape::TextMark { rects, .. } => rects.is_empty(),
    }
}

/// 矩形四个角点（闭合）。
pub(crate) fn rect_pts(r: egui::Rect) -> Vec<egui::Pos2> {
    vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// 椭圆采样点。
pub(crate) fn ellipse_pts(rect: egui::Rect, n: usize) -> Vec<egui::Pos2> {
    let c = rect.center();
    let r = rect.size() * 0.5;
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            egui::pos2(c.x + r.x * t.cos(), c.y + r.y * t.sin())
        })
        .collect()
}

/// 云线浪的半径（屏幕像素）。
pub(crate) fn cloud_bump(scale: f32, style: &Style) -> f32 {
    (10.0 * scale * style.cloud_scale).clamp(5.0, 160.0)
}

/// 闭合矩形四角（不重复首点）。
pub(crate) fn rect_pts_closed(r: egui::Rect) -> Vec<egui::Pos2> {
    vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// 把任意闭合折线变成"修订云线"：每条边等分，每段向外画一个半圆浪。
/// 向外 = 远离图形重心。
pub(crate) fn cloud_path(points: &[egui::Pos2], bump: f32) -> Vec<egui::Pos2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let bump = bump.max(3.0);
    let n = points.len();
    let mut center = egui::Vec2::ZERO;
    for p in points {
        center += p.to_vec2();
    }
    center /= n as f32;
    let center = egui::pos2(center.x, center.y);

    let mut out = Vec::new();
    for i in 0..n {
        let p0 = points[i];
        let p1 = points[(i + 1) % n];
        let chord = p1 - p0;
        let seg = chord.length();
        if seg < 1e-3 {
            continue;
        }
        let dir = chord / seg;
        let mid = p0.lerp(p1, 0.5);
        let mut nrm = egui::vec2(-dir.y, dir.x);
        if nrm.dot(mid - center) < 0.0 {
            nrm = -nrm;
        }
        // 每段一个半圆：段长约 2×半径
        let steps = (seg / (bump * 2.0)).round().max(1.0) as usize;
        let arc_pts = 8;
        for k in 0..steps {
            let t0 = k as f32 / steps as f32;
            let t1 = (k + 1) as f32 / steps as f32;
            let a = p0 + chord * t0;
            let b = p0 + chord * t1;
            let c = a.lerp(b, 0.5);
            let r = (b - a).length() * 0.5;
            for s in 0..arc_pts {
                let ang = std::f32::consts::PI * (s as f32 / arc_pts as f32);
                out.push(egui::pos2(
                    c.x - dir.x * r * ang.cos() + nrm.x * r * ang.sin(),
                    c.y - dir.y * r * ang.cos() + nrm.y * r * ang.sin(),
                ));
            }
        }
    }
    out
}


/// 标签引线（屏幕坐标）：`[框上引脚, 肘点, 落点]`。
///
/// 引脚固定在文字框**某条边的中点**（按落点在哪一侧选边）；从引脚沿该边的外法向
/// 走一段"肩"（横平竖直），再由肘点斜着指向落点。制图里的引线就是这么画的：
/// 和文字框接触的那一段永远平行于坐标轴，而且接在边中间，不会像原来那样
/// 沿着边上下滑动。
pub(crate) fn label_leader(r: egui::Rect, target: egui::Pos2, shoulder: f32) -> Vec<egui::Pos2> {
    let d = target - r.center();
    let horizontal = d.x.abs() > d.y.abs();
    let (pin, normal) = if horizontal {
        let right = d.x >= 0.0;
        (
            egui::pos2(if right { r.right() } else { r.left() }, r.center().y),
            egui::vec2(if right { 1.0 } else { -1.0 }, 0.0),
        )
    } else {
        let down = d.y >= 0.0;
        (
            egui::pos2(r.center().x, if down { r.bottom() } else { r.top() }),
            egui::vec2(0.0, if down { 1.0 } else { -1.0 }),
        )
    };
    let elbow = pin + normal * shoulder.max(1.0);
    vec![pin, elbow, target]
}


/// 计算虚线在屏幕上的 (实线段, 间隔) 像素长度。
///
/// 关键：间隔按屏幕像素算并夹紧，绝不随线宽/缩放成比例缩小。
/// 否则线宽 0.5、缩放 0.2 时间隔会小到 0.4px，一条长线要画几十万个小段，
/// 每帧重算重绘会把 UI 卡死。
pub(crate) fn dash_param(line_style: LineStyle, width_px: f32) -> Option<(f32, f32)> {
    let (on, off) = line_style.dash_pattern()?;
    let unit = width_px.max(1.0).clamp(1.0, 4.0);
    Some((
        (on * unit).clamp(2.0, 24.0),
        (off * unit).clamp(2.0, 24.0),
    ))
}

/// 把折线按虚线样式切成线段（纯函数，便于测试）。
///
/// 为了避免极端参数（间隔极小、线段极长）产生海量小段把 UI 卡死，
/// 设有硬性最小周期与总段数预算：预算用尽后剩余部分不再细分，
/// 由调用方按实线补画。
fn dash_segments(pts: &[egui::Pos2], dash: (f32, f32), budget: usize) -> Vec<[egui::Pos2; 2]> {
    let on = dash.0.max(1.0) as f64;
    let off = dash.1.max(1.0) as f64;
    let period = (on + off).max(3.0);
    let mut segs: Vec<[egui::Pos2; 2]> = Vec::new();
    // 累计弧长始终折回一个周期内，避免长折线累计到很大后 f32 精度不够、
    // 步进量小于该数量级的最小间隔而“原地踏步”造成死循环。
    let mut acc: f64 = 0.0;
    for w in pts.windows(2) {
        let (p0, p1) = (w[0], w[1]);
        let d = p1 - p0;
        let seg = d.length() as f64;
        if seg < 1e-4 {
            continue;
        }
        let dirx = d.x as f64 / seg;
        let diry = d.y as f64 / seg;
        let mut t = 0.0f64;
        // 硬性迭代上限：每像素最多推进一次，彻底杜绝任何浮点不前进的死循环
        let max_iter = seg as usize + 4;
        let mut iter = 0usize;
        while t < seg && segs.len() < budget && iter < max_iter {
            iter += 1;
            let phase = acc % period;
            let step = if phase < on {
                let draw = (on - phase).min(seg - t);
                let a = egui::pos2(
                    (p0.x as f64 + dirx * t) as f32,
                    (p0.y as f64 + diry * t) as f32,
                );
                let b = egui::pos2(
                    (p0.x as f64 + dirx * (t + draw)) as f32,
                    (p0.y as f64 + diry * (t + draw)) as f32,
                );
                segs.push([a, b]);
                draw
            } else {
                (period - phase).min(seg - t)
            };
            let step = step.max(f64::MIN_POSITIVE);
            t += step;
            acc = (acc + step) % period;
        }
        if segs.len() >= budget {
            break;
        }
    }
    segs
}

/// 按虚线样式绘制折线：先切成线段，超出预算则把剩余部分画成实线。
pub(crate) fn paint_dashed(
    painter: &egui::Painter,
    pts: Vec<egui::Pos2>,
    width: f32,
    color: egui::Color32,
    dash: (f32, f32),
) {
    const MAX_DASH_SEGMENTS: usize = 600;
    let stroke = egui::Stroke::new(width, color);
    let segs = dash_segments(&pts, dash, MAX_DASH_SEGMENTS);
    let done = segs.len() >= MAX_DASH_SEGMENTS;
    for s in &segs {
        painter.line_segment(*s, stroke);
    }
    if done {
        // 预算用尽：从最后一段的终点到折线末尾补一条实线
        if let Some(last) = pts.last() {
            let tail_start = segs.last().map(|s| s[1]).unwrap_or(*last);
            if tail_start.distance(*last) > 0.5 {
                painter.line_segment([tail_start, *last], stroke);
            }
        }
    }
}

/// 去掉相邻重复点（逐边采样拼接时会重复端点）。
pub(crate) fn dedup_pos(pts: Vec<egui::Pos2>) -> Vec<egui::Pos2> {
    let mut out: Vec<egui::Pos2> = Vec::with_capacity(pts.len());
    for p in pts {
        if out
            .last()
            .map(|q| (q.x - p.x).abs() > 0.01 || (q.y - p.y).abs() > 0.01)
            .unwrap_or(true)
        {
            out.push(p);
        }
    }
    out
}

/// 画箭头头部。
pub(crate) fn paint_arrow_head(
    painter: &egui::Painter,
    from: egui::Pos2,
    to: egui::Pos2,
    stroke: egui::Stroke,
) {
    let dir = to - from;
    let len = dir.length();
    if len < 1e-3 {
        return;
    }
    let unit = dir / len;
    let perp = egui::vec2(-unit.y, unit.x);
    let head = (len * 0.18).clamp(6.0, 18.0);
    let p1 = to - unit * head + perp * head * 0.5;
    let p2 = to - unit * head - perp * head * 0.5;
    painter.line_segment([p1, to], stroke);
    painter.line_segment([p2, to], stroke);
}


/// 横条是否首尾相接盖满整页高度（流式收齐校验）。
pub(crate) fn strips_cover(strips: &[crate::doc_state::StripTex], height: i32) -> bool {
    let mut y = 0i32;
    for s in strips {
        if s.y > y {
            return false;
        }
        if s.y + s.h > y {
            y = s.y + s.h;
        }
    }
    y >= height
}

#[cfg(test)]
mod dash_tests;
