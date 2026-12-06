//! 自绘窗口边框：让标题栏也能用浅栗色。
//!
//! Windows 10 不支持 `DWMWA_CAPTION_COLOR`（那是 Win11 22H2+ 的），所以这里走
//! "自定义窗口边框" 的标准套路：
//!
//! 1. 关掉系统标题栏（`with_decorations(false)`），但我们把 `WS_THICKFRAME` 加回去，
//!    这样最大化动画、贴边分屏（Aero Snap）都还在；
//! 2. 拦截 `WM_NCCALCSIZE` 让客户区铺满整个窗口（否则会留着一条系统边框）；
//! 3. 拦截 `WM_NCHITTEST`：靠近窗口边缘时返回 `HTLEFT/HTTOP...`，
//!    让系统继续负责"拖边改大小"，其余返回 `HTCLIENT` 交给我们自己画。
//!
//! 标题栏本身（文字 + 最小化/最大化/关闭）由 egui 画，见 `main.rs::title_bar`。

#![allow(dead_code)]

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

    pub const WM_NCCALCSIZE: u32 = 0x0083;
    pub const WM_NCHITTEST: u32 = 0x0084;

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

/// 找到主窗口（标题唯一）。
#[cfg(target_os = "windows")]
pub fn main_window() -> Option<imp::Handle> {
    let title: Vec<u16> = "KURISUpdf\0".encode_utf16().collect();
    let h = unsafe { imp::FindWindowW(std::ptr::null(), title.as_ptr()) };
    (!h.is_null()).then_some(h)
}

/// 打开自绘边框（只需调用一次，窗口创建之后）。
#[cfg(target_os = "windows")]
pub fn enable_custom_frame() -> bool {
    let Some(hwnd) = main_window() else {
        return false;
    };
    unsafe {
        // 把窗口边框样式补回去，系统才肯给我们"拖边改大小"和 Aero Snap
        let style = imp::GetWindowLongPtrW(hwnd, imp::GWL_STYLE);
        let want = imp::WS_THICKFRAME
            | imp::WS_CAPTION
            | imp::WS_SYSMENU
            | imp::WS_MINIMIZEBOX
            | imp::WS_MAXIMIZEBOX;
        imp::SetWindowLongPtrW(hwnd, imp::GWL_STYLE, style | want);
        // 让新样式立刻生效
        imp::SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            imp::SWP_FRAMECHANGED | imp::SWP_NOMOVE | imp::SWP_NOSIZE | imp::SWP_NOZORDER,
        );

        // 换上我们自己的窗口过程
        let prev = imp::SetWindowLongPtrW(
            hwnd,
            imp::GWLP_WNDPROC,
            wnd_hook as *const () as isize,
        );
        PREV_PROC = std::mem::transmute::<isize, Option<imp::WndProc>>(prev);
    }
    true
}

/// 我们的窗口过程：只处理两条消息，其余原样转给 winit。
#[cfg(target_os = "windows")]
unsafe extern "system" fn wnd_hook(
    hwnd: imp::Handle,
    msg: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match msg {
        // 客户区铺满整个窗口（去掉残留的系统边框）
        imp::WM_NCCALCSIZE if wp != 0 => 0isize,
        // 边缘留给系统做 resize，其余交给我们
        imp::WM_NCHITTEST => {
            if imp::IsZoomed(hwnd) != 0 {
                return imp::HTCLIENT;
            }
            let mut p = [0i32; 2];
            imp::GetCursorPos(&mut p as *mut [i32; 2]);
            let mut r = [0i32; 4];
            imp::GetWindowRect(hwnd, r.as_mut_ptr());
            // 缩放热区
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
        _ => match PREV_PROC {
            Some(prev) => imp::CallWindowProcW(prev, hwnd, msg, wp, lp),
            None => 0,
        },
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
pub fn enable_custom_frame() -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn work_area() -> Option<(i32, i32, i32, i32)> {
    None
}
