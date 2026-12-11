//! 自绘窗口边框：让标题栏也能用浅栗色。
//!
//! Windows 10 不支持 `DWMWA_CAPTION_COLOR`（那是 Win11 22H2+ 的），所以这里走
//! "自定义窗口边框" 的标准套路：
//!
//! 1. 在 `WM_STYLECHANGING` 里剔掉 `WS_CAPTION` 和 `WS_THICKFRAME`：
//!    - `WS_CAPTION` 会让 DWM 在客户区顶部画一条黑色系统标题栏；
//!    - `WS_THICKFRAME` 会带一圈 8px 黑边框（实测 `WM_NCCALCSIZE` 也去不掉）。
//!    winit 每次改样式都会把它们写回来，所以必须在样式变更消息里拦住。
//! 2. 自己处理 `WM_NCCALCSIZE`：普通窗口客户区铺满整个窗口，最大化时压到工作区。
//!    （不交给 winit：它为了投影会把客户区下移 1 像素，顶部留一条黑线。）
//! 3. 拦截 `WM_NCHITTEST`：靠近窗口边缘时返回 `HTLEFT/HTTOP...`。
//! 4. 因为没加 `WS_THICKFRAME`，系统不再替我们拖边缩放：`WM_NCLBUTTONDOWN`
//!    收到边缘命中时自己起一个缩放循环（`resize_to`）。标题栏拖动仍走系统的
//!    `HTCAPTION` 移动循环，不受影响。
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


    /// `WM_NCCALCSIZE`（wParam = TRUE）的 lParam。
    #[repr(C)]
    pub struct NcCalcSizeParams {
        pub rgrc: [[i32; 4]; 3],
        pub lppos: *mut i32,
    }

    /// `WM_GETMINMAXINFO` 的 lParam：系统问"最大化能占多大"。
    ///
    /// 没有 `WS_THICKFRAME` 之后，`ShowWindow(SW_MAXIMIZE)` 仍然会把窗口铺满
    /// **整个显示器**（含任务栏那 40px），于是任务栏被盖住。在这里把最大化尺寸
    /// 压到工作区，窗口本身就不会越过任务栏。
    #[repr(C)]
    #[derive(Default)]
    pub struct MinMaxInfo {
        pub reserved: [i32; 2],
        pub max_size: [i32; 2],
        pub max_position: [i32; 2],
        pub min_track_size: [i32; 2],
        pub max_track_size: [i32; 2],
    }

    /// `WM_STYLECHANGING` 的 lParam：新旧样式各一个 32 位值。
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
        // 先换窗口过程，再改样式：后面 winit 再改样式时，WM_STYLECHANGING
        // 才会被我们的钩子拦到，把 WS_CAPTION 剔掉。
        let prev = imp::SetWindowLongPtrW(
            hwnd,
            imp::GWLP_WNDPROC,
            wnd_hook as *const () as isize,
        );
        PREV_PROC = std::mem::transmute::<isize, Option<imp::WndProc>>(prev);

        // 把缩放需要的样式补回去，系统才肯给「拖边改大小」和 Aero Snap；
        // 同时主动清掉建窗时带的 WS_CAPTION。
        let style = imp::GetWindowLongPtrW(hwnd, imp::GWL_STYLE);
        let want = imp::WS_SYSMENU | imp::WS_MINIMIZEBOX | imp::WS_MAXIMIZEBOX;
        // 不加 WS_THICKFRAME：它会带一条 8px 的黑边框（实测 NCCALCSIZE 去不掉），
        // 拖边缩放改为在 wnd_hook 里自己实现。
        imp::SetWindowLongPtrW(
            hwnd,
            imp::GWL_STYLE,
            (style & !(imp::WS_CAPTION | imp::WS_THICKFRAME)) | want,
        );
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
    }
    true
}

/// 转给 winit 原来的窗口过程。
#[cfg(target_os = "windows")]
unsafe fn forward(hwnd: imp::Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match PREV_PROC {
        Some(prev) => imp::CallWindowProcW(prev, hwnd, msg, wp, lp),
        None => 0,
    }
}

/// 按鼠标位移缩放窗口（自己实现，因为没加 WS_THICKFRAME）。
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

/// 我们的窗口过程：只处理样式变更和边缘命中测试，其余原样转给 winit。
#[cfg(target_os = "windows")]
#[allow(static_mut_refs)]
unsafe extern "system" fn wnd_hook(
    hwnd: imp::Handle,
    msg: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match msg {
        // 客户区铺满整个窗口；最大化时压到工作区。
        //
        // 这段本来 winit 也会做（decorations(false) 时它返回 0），但它为了保留
        // 无边框窗口的投影，会故意把客户区下移 1 像素（top += 1; bottom += 1），
        // 顶部因此留下一条 1 像素黑线（winit 源码里自己写明了这个 HACK）。
        // 我们自己算：普通窗口客户区 = 整个窗口；最大化 = 显示器工作区，
        // 这样既没有 1 像素黑线，也不会出现"最大化后多出 8 像素、标题栏被裁掉"。
        imp::WM_GETMINMAXINFO if lp != 0 => {
            let mmi = &mut *(lp as *mut imp::MinMaxInfo);
            if let (Some(work), Some(mon)) = (work_rect(hwnd), monitor_rect(hwnd)) {
                mmi.max_position = [work[0] - mon[0], work[1] - mon[1]];
                mmi.max_size = [work[2] - work[0], work[3] - work[1]];
            }
            0
        }
        imp::WM_NCCALCSIZE if wp != 0 => {
            // 客户区永远铺满窗口本身。
            //
            // 以前最大化时把客户区压到"工作区"，正常时用窗口矩形。两者在
            // 静止状态一样（WM_GETMINMAXINFO 已经把最大化尺寸定成工作区），
            // 但在**最大化动画 / 对话框抢焦点**的那几帧里，窗口矩形还在动，
            // 工作区却已是最终值 —— 客户区就比窗口大出一截，界面整体上移，
            // 标题栏被顶出屏幕（用户看到的"标题栏渲染不正确"）。
            // 统一用窗口矩形，动画期间也不会错位。
            let params = &mut *(lp as *mut imp::NcCalcSizeParams);
            let mut wr = [0i32; 4];
            imp::GetWindowRect(hwnd, wr.as_mut_ptr());
            params.rgrc[0] = wr;
            0isize
        }
        // 样式里永远不要 WS_CAPTION。
        //
        // winit 的 to_window_styles() 出于「Aero Snap 需要」的理由，每次都把
        // WS_CAPTION 写回样式（decorations(false) 也不例外，它靠 WM_NCCALCSIZE
        // 去掉客户区，但样式位还在）。样式位在，DWM/截图就会按「有标题栏」去画：
        // 顶部 23px 标题栏 + 8px 缩放边框，黑色 —— 就是用户看到的黑边。
        //
        // 在 WM_STYLECHANGING 里直接把这一位剔掉，winit 之后无论怎么改样式，
        // 落到窗口上的样式都不会再带标题栏；缩放/贴边靠 WS_THICKFRAME +
        // WS_MAXIMIZEBOX，不依赖 WS_CAPTION。
        imp::WM_STYLECHANGING => {
            if lp != 0 {
                let ss = &mut *(lp as *mut imp::StyleStruct);
                ss.style_new &= !((imp::WS_CAPTION | imp::WS_THICKFRAME) as u32);
            }
            forward(hwnd, msg, wp, lp)
        }
        // 没加 WS_THICKFRAME，系统不会替我们缩放，自己接管。
        imp::WM_NCLBUTTONDOWN => {
            let edge = wp as isize;
            if (imp::HTLEFT..=imp::HTBOTTOMRIGHT).contains(&edge) {
                let mut r = [0i32; 4];
                imp::GetWindowRect(hwnd, r.as_mut_ptr());
                // NC 消息的 lParam 就是屏幕坐标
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
                // 鼠标消息是客户区坐标，换成屏幕坐标再算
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
        // 边缘留给系统做 resize，其余交给我们。
        // 坐标用消息自带的屏幕坐标（lParam），不要用 GetCursorPos：
        // 后者在程序化发消息/合成输入时不可靠，会把热区判断带偏。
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
        _ => forward(hwnd, msg, wp, lp),
    }
}


/// 窗口所在显示器的工作区（`left, top, right, bottom`）。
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
pub fn enable_custom_frame() -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn work_area() -> Option<(i32, i32, i32, i32)> {
    None
}
