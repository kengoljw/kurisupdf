//! 自绘窗口边框（Win10 无 DWMWA_CAPTION_COLOR）：WM_STYLECHANGING 剔掉 WS_CAPTION/WS_THICKFRAME，
//! WM_NCCALCSIZE 自算客户区，WM_NCHITTEST 返回边缘命中，WM_NCLBUTTONDOWN 自起缩放循环。

#![allow(dead_code)]

use std::path::PathBuf;

/// 自己接收拖进来的文件（不依赖 winit 的 OLE 拖放）：窗口过程收到 WM_DROPFILES 后放这里，主线程更新时取走。
static DROP_FILES: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
static DROP_CTX: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

/// 取走窗口上刚拖进来的文件列表（Windows 专用入口；其它平台返回空）。
pub fn take_dropped_files() -> Vec<PathBuf> {
    DROP_FILES
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    pub type Handle = *mut c_void;
    pub type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

    #[link(name = "user32")]
    extern "system" {
        pub fn SetWindowLongPtrW(hwnd: Handle, index: i32, value: isize) -> isize;
        pub fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
        pub fn CallWindowProcW(prev: WndProc, hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize;
        pub fn GetCursorPos(p: *mut [i32; 2]) -> i32;
        pub fn ClientToScreen(hwnd: Handle, p: *mut [i32; 2]) -> i32;
        pub fn SetCapture(hwnd: Handle) -> Handle;
        pub fn ReleaseCapture() -> i32;
        pub fn GetWindowRect(hwnd: Handle, rect: *mut i32) -> i32;
        pub fn IsZoomed(hwnd: Handle) -> i32;
        pub fn SetWindowPos(
            hwnd: Handle,
            after: Handle,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        pub fn FindWindowW(class: *const u16, title: *const u16) -> Handle;
        pub fn MonitorFromWindow(hwnd: Handle, flags: u32) -> Handle;
        pub fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        pub fn DragAcceptFiles(hwnd: Handle, f_accept: i32);
        pub fn DragQueryFileW(hdrop: Handle, file: u32, buf: *mut u16, cch: u32) -> u32;
        pub fn DragFinish(hdrop: Handle);
    }


    /// `WM_NCCALCSIZE`（wParam = TRUE）的 lParam。
    #[repr(C)]
    pub struct NcCalcSizeParams {
        pub rgrc: [[i32; 4]; 3],
        pub lppos: *mut i32,
    }

    /// WM_GETMINMAXINFO 的 lParam：无 WS_THICKFRAME 时把最大化尺寸压到工作区，避免盖住任务栏。
    #[repr(C)]
    #[derive(Default)]
    pub struct MinMaxInfo {
        pub reserved: [i32; 2],
        pub max_size: [i32; 2],
        pub max_position: [i32; 2],
        pub min_track_size: [i32; 2],
        pub max_track_size: [i32; 2],
    }

    #[repr(C)]
    pub struct StyleStruct {
        pub style_old: u32,
        pub style_new: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct MonitorInfo {
        pub cb_size: u32,
        pub rc_monitor: [i32; 4],
        pub rc_work: [i32; 4],
        pub dw_flags: u32,
    }

    pub const GWL_STYLE: i32 = -16;
    pub const GWLP_WNDPROC: i32 = -4;
    pub const WS_THICKFRAME: isize = 0x0004_0000;
    pub const WS_CAPTION: isize = 0x00C0_0000;
    pub const WS_SYSMENU: isize = 0x0008_0000;
    pub const WS_MINIMIZEBOX: isize = 0x0002_0000;
    pub const WS_MAXIMIZEBOX: isize = 0x0001_0000;

    pub const WM_GETMINMAXINFO: u32 = 0x0024;
    pub const WM_NCCALCSIZE: u32 = 0x0083;
    pub const WM_NCHITTEST: u32 = 0x0084;
    pub const WM_STYLECHANGING: u32 = 0x007C;
    pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
    pub const WM_MOUSEMOVE: u32 = 0x0200;
    pub const WM_LBUTTONUP: u32 = 0x0202;
    pub const WM_CAPTURECHANGED: u32 = 0x0215;
    pub const WM_DROPFILES: u32 = 0x0233;
    pub const SWP_NOACTIVATE: u32 = 0x0010;

    pub const HTCLIENT: isize = 1;
    pub const HTLEFT: isize = 10;
    pub const HTRIGHT: isize = 11;
    pub const HTTOP: isize = 12;
    pub const HTTOPLEFT: isize = 13;
    pub const HTTOPRIGHT: isize = 14;
    pub const HTBOTTOM: isize = 15;
    pub const HTBOTTOMLEFT: isize = 16;
    pub const HTBOTTOMRIGHT: isize = 17;

    pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
    pub const SWP_FRAMECHANGED: u32 = 0x0020;
    pub const SWP_NOMOVE: u32 = 0x0002;
    pub const SWP_NOSIZE: u32 = 0x0001;
    pub const SWP_NOZORDER: u32 = 0x0004;
}

#[cfg(target_os = "windows")]
static mut PREV_PROC: Option<imp::WndProc> = None;

/// 正在拖边缩放：`(命中边, 起始窗口矩形, 起始鼠标位置)`。
#[cfg(target_os = "windows")]
static mut RESIZE: Option<(isize, [i32; 4], [i32; 2])> = None;

#[cfg(target_os = "windows")]
pub fn main_window() -> Option<imp::Handle> {
    let title: Vec<u16> = "KURISUpdf\0".encode_utf16().collect();
    let h = unsafe { imp::FindWindowW(std::ptr::null(), title.as_ptr()) };
    (!h.is_null()).then_some(h)
}

#[cfg(target_os = "windows")]
pub fn enable_custom_frame(ctx: &eframe::egui::Context) -> bool {
    let _ = DROP_CTX.set(ctx.clone());
    let Some(hwnd) = main_window() else {
        return false;
    };
    unsafe {
        // 拖文件进来用原生 WM_DROPFILES（winit OLE 拖放在悬停时持续要求重绘）
        imp::DragAcceptFiles(hwnd, 1);
        // 先换窗口过程再改样式，后续 winit 改样式时 WM_STYLECHANGING 才能被钩子拦到。
        let prev = imp::SetWindowLongPtrW(
            hwnd,
            imp::GWLP_WNDPROC,
            wnd_hook as *const () as isize,
        );
        PREV_PROC = std::mem::transmute::<isize, Option<imp::WndProc>>(prev);

        // 补回缩放/Aero Snap 需要的样式，同时清掉 WS_CAPTION。
        let style = imp::GetWindowLongPtrW(hwnd, imp::GWL_STYLE);
        let want = imp::WS_SYSMENU | imp::WS_MINIMIZEBOX | imp::WS_MAXIMIZEBOX;
        // 不加 WS_THICKFRAME：会带 8px 黑边框（NCCALCSIZE 去不掉），边缘缩放改为自实现。
        imp::SetWindowLongPtrW(
            hwnd,
            imp::GWL_STYLE,
            (style & !(imp::WS_CAPTION | imp::WS_THICKFRAME)) | want,
        );
        imp::SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            imp::SWP_FRAMECHANGED | imp::SWP_NOMOVE | imp::SWP_NOSIZE | imp::SWP_NOZORDER,
        );
    }
    true
}

#[cfg(target_os = "windows")]
unsafe fn forward(hwnd: imp::Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match PREV_PROC {
        Some(prev) => imp::CallWindowProcW(prev, hwnd, msg, wp, lp),
        None => 0,
    }
}

#[cfg(target_os = "windows")]
unsafe fn resize_to(
    hwnd: imp::Handle,
    edge: isize,
    r: [i32; 4],
    start: [i32; 2],
    cur: [i32; 2],
) {
    const MIN_W: i32 = 420;
    const MIN_H: i32 = 320;
    let dx = cur[0] - start[0];
    let dy = cur[1] - start[1];
    let (mut l, mut t, mut rr, mut b) = (r[0], r[1], r[2], r[3]);
    let on_left = matches!(edge, imp::HTLEFT | imp::HTTOPLEFT | imp::HTBOTTOMLEFT);
    let on_right = matches!(edge, imp::HTRIGHT | imp::HTTOPRIGHT | imp::HTBOTTOMRIGHT);
    let on_top = matches!(edge, imp::HTTOP | imp::HTTOPLEFT | imp::HTTOPRIGHT);
    let on_bottom = matches!(edge, imp::HTBOTTOM | imp::HTBOTTOMLEFT | imp::HTBOTTOMRIGHT);
    if on_left {
        l = (r[0] + dx).min(rr - MIN_W);
    }
    if on_right {
        rr = (r[2] + dx).max(l + MIN_W);
    }
    if on_top {
        t = (r[1] + dy).min(b - MIN_H);
    }
    if on_bottom {
        b = (r[3] + dy).max(t + MIN_H);
    }
    imp::SetWindowPos(
        hwnd,
        std::ptr::null_mut(),
        l,
        t,
        rr - l,
        b - t,
        imp::SWP_NOZORDER | imp::SWP_NOACTIVATE,
    );
}

#[cfg(target_os = "windows")]
#[allow(static_mut_refs)]
unsafe extern "system" fn wnd_hook(
    hwnd: imp::Handle,
    msg: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match msg {
        // 客户区永远铺满窗口本身：统一用窗口矩形，最大化动画/对话框抢焦点时客户区不会比窗口大导致标题栏被顶出屏幕。
        imp::WM_GETMINMAXINFO if lp != 0 => {
            let mmi = &mut *(lp as *mut imp::MinMaxInfo);
            if let (Some(work), Some(mon)) = (work_rect(hwnd), monitor_rect(hwnd)) {
                mmi.max_position = [work[0] - mon[0], work[1] - mon[1]];
                mmi.max_size = [work[2] - work[0], work[3] - work[1]];
            }
            0
        }
        imp::WM_NCCALCSIZE if wp != 0 => {
            // 用系统本次给出的新窗口矩形（rgrc[0]）作为客户区，绝不能在消息处理中
            // 调用 GetWindowRect：最小化恢复时该调用仍返回最小化矩形（-32000 附近），
            // 写回去会让客户区卡在屏幕外、窗口大面积黑屏定格。
            let params = &mut *(lp as *mut imp::NcCalcSizeParams);
            if imp::IsZoomed(hwnd) != 0 {
                // 最大化时限制到显示器工作区，避免不可见边框把标题栏顶出屏幕。
                if let Some(work) = work_rect(hwnd) {
                    params.rgrc[0] = work;
                }
            }
            0isize
        }
        // 样式里永远不要 WS_CAPTION：winit 会为 Aero Snap 写回，DWM 会因此画黑色标题栏+8px缩放边框；在 WM_STYLECHANGING 剔掉。
        imp::WM_STYLECHANGING => {
            if lp != 0 {
                let ss = &mut *(lp as *mut imp::StyleStruct);
                ss.style_new &= !((imp::WS_CAPTION | imp::WS_THICKFRAME) as u32);
            }
            forward(hwnd, msg, wp, lp)
        }
        imp::WM_NCLBUTTONDOWN => {
            let edge = wp as isize;
            if (imp::HTLEFT..=imp::HTBOTTOMRIGHT).contains(&edge) {
                let mut r = [0i32; 4];
                imp::GetWindowRect(hwnd, r.as_mut_ptr());
                let raw = lp as u32;
                let p = [
                    (raw & 0xffff) as u16 as i16 as i32,
                    ((raw >> 16) & 0xffff) as u16 as i16 as i32,
                ];
                RESIZE = Some((edge, r, p));
                imp::SetCapture(hwnd);
                return 0;
            }
            forward(hwnd, msg, wp, lp)
        }
        imp::WM_MOUSEMOVE => {
            if let Some((edge, r, start)) = RESIZE {
                let raw = lp as u32;
                let mut p = [
                    (raw & 0xffff) as u16 as i16 as i32,
                    ((raw >> 16) & 0xffff) as u16 as i16 as i32,
                ];
                imp::ClientToScreen(hwnd, &mut p as *mut [i32; 2]);
                resize_to(hwnd, edge, r, start, p);
                return 0;
            }
            forward(hwnd, msg, wp, lp)
        }
        imp::WM_LBUTTONUP => {
            if RESIZE.is_some() {
                RESIZE = None;
                imp::ReleaseCapture();
                return 0;
            }
            forward(hwnd, msg, wp, lp)
        }
        imp::WM_CAPTURECHANGED => {
            RESIZE = None;
            forward(hwnd, msg, wp, lp)
        }
        // 拖进来的文件：只取路径入队，立刻返回并唤醒界面，绝不在窗口过程里做打开/解析。
        imp::WM_DROPFILES => {
            let hdrop = wp as imp::Handle;
            let paths = drop_files_from_hdrop(hdrop);
            if !paths.is_empty() {
                if let Ok(mut q) = DROP_FILES.lock() {
                    q.extend(paths);
                }
                if let Some(ctx) = DROP_CTX.get() {
                    ctx.request_repaint();
                }
            }
            0
        }
        // 边缘留给系统做 resize，其余交给我们。
        // 坐标用消息自带的 lParam 屏幕坐标，不要用 GetCursorPos（程序化发消息/合成输入时不可靠）。
        imp::WM_NCHITTEST => {
            if imp::IsZoomed(hwnd) != 0 {
                return imp::HTCLIENT;
            }
            let raw = lp as u32;
            let p = [
                (raw & 0xffff) as u16 as i16 as i32,
                ((raw >> 16) & 0xffff) as u16 as i16 as i32,
            ];
            let mut r = [0i32; 4];
            imp::GetWindowRect(hwnd, r.as_mut_ptr());
            let border = 6;
            // 最大化时上下边界要避开任务栏，简单处理为不缩放
            let left = p[0] - r[0];
            let top = p[1] - r[1];
            let right = r[2] - p[0];
            let bottom = r[3] - p[1];
            let (l, t, rr, b) = (
                left <= border,
                top <= border,
                right <= border,
                bottom <= border,
            );
            let hit = match (l, t, rr, b) {
                (true, true, _, _) => imp::HTTOPLEFT,
                (_, true, true, _) => imp::HTTOPRIGHT,
                (true, _, _, true) => imp::HTBOTTOMLEFT,
                (_, _, true, true) => imp::HTBOTTOMRIGHT,
                (true, _, _, _) => imp::HTLEFT,
                (_, _, true, _) => imp::HTRIGHT,
                (_, true, _, _) => imp::HTTOP,
                (_, _, _, true) => imp::HTBOTTOM,
                _ => imp::HTCLIENT,
            };
            hit
        }
        _ => forward(hwnd, msg, wp, lp),
    }
}


#[cfg(target_os = "windows")]
unsafe fn drop_files_from_hdrop(hdrop: imp::Handle) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut out = Vec::new();
    let count = imp::DragQueryFileW(hdrop, 0xffff_ffff, std::ptr::null_mut(), 0);
    for i in 0..count {
        let len = imp::DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0) as usize;
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; len + 1];
        let got = imp::DragQueryFileW(hdrop, i, buf.as_mut_ptr(), (len + 1) as u32) as usize;
        buf.truncate(got);
        out.push(PathBuf::from(std::ffi::OsString::from_wide(&buf)));
    }
    imp::DragFinish(hdrop);
    out
}

#[cfg(target_os = "windows")]
fn monitor_rect(hwnd: imp::Handle) -> Option<[i32; 4]> {
    unsafe {
        let mon = imp::MonitorFromWindow(hwnd, imp::MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return None;
        }
        let mut info = imp::MonitorInfo {
            cb_size: std::mem::size_of::<imp::MonitorInfo>() as u32,
            ..Default::default()
        };
        if imp::GetMonitorInfoW(mon, &mut info) == 0 {
            return None;
        }
        Some(info.rc_monitor)
    }
}

fn work_rect(hwnd: imp::Handle) -> Option<[i32; 4]> {
    unsafe {
        let mon = imp::MonitorFromWindow(hwnd, imp::MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return None;
        }
        let mut info = imp::MonitorInfo {
            cb_size: std::mem::size_of::<imp::MonitorInfo>() as u32,
            ..Default::default()
        };
        if imp::GetMonitorInfoW(mon, &mut info) == 0 {
            return None;
        }
        Some(info.rc_work)
    }
}

/// 工作区大小（去掉任务栏），用于"最大化但别盖住任务栏"。
#[cfg(target_os = "windows")]
pub fn work_area() -> Option<(i32, i32, i32, i32)> {
    let hwnd = main_window()?;
    unsafe {
        let mon = imp::MonitorFromWindow(hwnd, imp::MONITOR_DEFAULTTONEAREST);
        let mut info = imp::MonitorInfo {
            cb_size: std::mem::size_of::<imp::MonitorInfo>() as u32,
            ..Default::default()
        };
        if imp::GetMonitorInfoW(mon, &mut info) == 0 {
            return None;
        }
        let w = &info.rc_work;
        Some((w[0], w[1], w[2], w[3]))
    }
}

#[cfg(not(target_os = "windows"))]
pub fn enable_custom_frame(_ctx: &eframe::egui::Context) -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn work_area() -> Option<(i32, i32, i32, i32)> {
    None
}
