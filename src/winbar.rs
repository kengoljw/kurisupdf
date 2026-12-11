//! Windows 标题栏（窗口栏）着色。
//!
//! 系统标题栏默认是跟随系统主题的灰白色，和浅栗色界面拼在一起很割裂。
//! Windows 11 22H2+ 允许用 DWM 直接改标题栏颜色（`DWMWA_CAPTION_COLOR`），
//! 这里就调它；老系统上调用会失败，标题栏保持系统默认，不影响功能。
//!
//! 拿到 HWND 的办法：枚举本进程的所有顶层可见窗口。eframe 0.38 没把窗口句柄
//! 暴露出来，但"本进程的顶层窗口"只有我们自己，够用了。

#![allow(dead_code)]

/// 给窗口栏上色；返回是否成功。
///
/// 两条路：
/// 1. Windows 11：`DWMWA_CAPTION_COLOR`（正规做法，能连文字色一起改）
/// 2. Windows 10：`SetWindowCompositionAttribute` + `ACCENT_ENABLE_GRADIENT`
///    （未公开但稳定，很多软件用它给标题栏上色）
#[cfg(target_os = "windows")]
pub fn tint(fill: (u8, u8, u8), text: (u8, u8, u8)) -> bool {
    let Some(hwnd) = our_window() else {
        return false;
    };
    // COLORREF 是 0x00BBGGRR，不是 RGB
    let to_ref = |(r, g, b): (u8, u8, u8)| (r as u32) | ((g as u32) << 8) | ((b as u32) << 16);
    let cap = to_ref(fill);
    let fg = to_ref(text);
    let win11 = unsafe { dwm_set_caption_color(hwnd, 35, &cap) }.is_ok()
        && unsafe { dwm_set_caption_color(hwnd, 36, &fg) }.is_ok();
    if win11 {
        return true;
    }
    // Win10：**不再**扩展 DWM 边框（2026-12-10 修）。
    //
    // 原来这里调 `DwmExtendFrameIntoClientArea(hwnd, -1)` + accent 渐变，把 DWM 帧
    // 扩到整个客户区。Win10 上系统会在客户区顶上**再画一条标题栏**，同时把整块客户区
    // 按非客户区做命中测试 —— 表现就是「两个标题栏 + 点命令要歪着点」。
    // 我们自己已经画了标题栏（egui），这里什么都不做即可：窗口本来就是
    // `decorations(false)` 的无边框窗口，标题栏颜色保持主题色，不影响功能。
    let _ = (hwnd, cap, fg);
    false
}

/// 取屏幕上某一点的颜色（核对标题栏是否真的变色了）。
#[cfg(target_os = "windows")]
pub fn sample_pixel(x: i32, y: i32) -> Option<(u8, u8, u8)> {
    #[link(name = "gdi32")]
    extern "system" {
        fn GetDC(hwnd: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn ReleaseDC(hwnd: *mut std::ffi::c_void, dc: *mut std::ffi::c_void) -> i32;
        fn GetPixel(dc: *mut std::ffi::c_void, x: i32, y: i32) -> u32;
    }
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let v = GetPixel(dc, x, y);
        ReleaseDC(std::ptr::null_mut(), dc);
        if v == 0xFFFF_FFFF {
            return None;
        }
        Some(((v & 0xff) as u8, ((v >> 8) & 0xff) as u8, ((v >> 16) & 0xff) as u8))
    }
}

#[cfg(not(target_os = "windows"))]
pub fn sample_pixel(_x: i32, _y: i32) -> Option<(u8, u8, u8)> {
    None
}

/// 窗口在屏幕上的矩形（`left, top, right, bottom`），用于截图核对。
#[cfg(target_os = "windows")]
pub fn window_rect() -> Option<(i32, i32, i32, i32)> {
    let hwnd = our_window()?;
    let mut r = [0i32; 4];
    let ok = unsafe { imp::GetWindowRect(hwnd, r.as_mut_ptr()) };
    (ok != 0).then_some((r[0], r[1], r[2], r[3]))
}

/// 读回当前窗口栏颜色（验证用）。返回 `(填充, 文字)` 的 RGB。
#[cfg(target_os = "windows")]
pub fn current_colors() -> Option<((u8, u8, u8), (u8, u8, u8))> {
    let hwnd = our_window()?;
    let from_ref = |v: u32| {
        (
            (v & 0xff) as u8,
            ((v >> 8) & 0xff) as u8,
            ((v >> 16) & 0xff) as u8,
        )
    };
    let cap = unsafe { dwm_get_caption_color(hwnd, 35)? };
    let fg = unsafe { dwm_get_caption_color(hwnd, 36)? };
    Some((from_ref(cap), from_ref(fg)))
}

#[cfg(not(target_os = "windows"))]
pub fn tint(_fill: (u8, u8, u8), _text: (u8, u8, u8)) -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn window_rect() -> Option<(i32, i32, i32, i32)> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn current_colors() -> Option<((u8, u8, u8), (u8, u8, u8))> {
    None
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;

    #[link(name = "user32")]
    extern "system" {
        pub fn EnumWindows(cb: extern "system" fn(Handle, isize) -> i32, lparam: isize) -> i32;
        pub fn GetWindowThreadProcessId(hwnd: Handle, pid: *mut u32) -> u32;
        pub fn IsWindowVisible(hwnd: Handle) -> i32;
        pub fn GetWindow(hwnd: Handle, cmd: u32) -> Handle;
        pub fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
        pub fn GetWindowRect(hwnd: Handle, rect: *mut i32) -> i32;
        pub fn GetModuleHandleW(name: *const u16) -> Handle;
        pub fn FindWindowW(class: *const u16, title: *const u16) -> Handle;
        pub fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    }

    /// ACCENT_POLICY（未公开结构，布局见 ReactOS/社区资料）
    #[repr(C)]
    pub struct AccentPolicy {
        pub state: i32,
        pub flags: i32,
        pub gradient_color: u32,
        pub animation_id: i32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcessId() -> u32;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        pub fn DwmSetWindowAttribute(
            hwnd: Handle,
            attr: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
        pub fn DwmGetWindowAttribute(
            hwnd: Handle,
            attr: u32,
            value: *mut c_void,
            size: u32,
        ) -> i32;
    }

    pub const GW_OWNER: u32 = 4;

    #[repr(C)]
    pub struct Margins {
        pub left: i32,
        pub right: i32,
        pub top: i32,
        pub bottom: i32,
    }

    #[link(name = "dwmapi")]
    extern "system" {
        pub fn DwmExtendFrameIntoClientArea(hwnd: Handle, margins: *const Margins) -> i32;
    }

    pub struct Search {
        pub pid: u32,
        pub found: Handle,
    }

    pub extern "system" fn enum_cb(hwnd: Handle, lparam: isize) -> i32 {
        let ctx = unsafe { &mut *(lparam as *mut Search) };
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != ctx.pid {
                return 1;
            }
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            // 只认没有 owner 的顶层窗口（对话框等有 owner）
            if !GetWindow(hwnd, GW_OWNER).is_null() {
                return 1;
            }
            ctx.found = hwnd;
            0 // 停止
        }
    }
}

/// 诊断用：枚举本进程顶层窗口的细节。
#[cfg(target_os = "windows")]
pub fn debug_windows() -> Vec<String> {
    struct Collect {
        pid: u32,
        out: Vec<String>,
    }
    extern "system" fn cb(hwnd: imp::Handle, lparam: isize) -> i32 {
        let ctx = unsafe { &mut *(lparam as *mut Collect) };
        unsafe {
            let mut pid = 0u32;
            imp::GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.pid {
                let vis = imp::IsWindowVisible(hwnd);
                let owner = imp::GetWindow(hwnd, imp::GW_OWNER);
                let ex = imp::GetWindowLongPtrW(hwnd, -20) as u32;
                ctx.out.push(format!(
                    "hwnd={:?} visible={vis} owner_null={} ex={ex:#x}",
                    hwnd,
                    owner.is_null()
                ));
            }
            1
        }
    }
    let mut c = Collect {
        pid: unsafe { imp::GetCurrentProcessId() },
        out: Vec::new(),
    };
    unsafe {
        imp::EnumWindows(cb, &mut c as *mut Collect as isize);
    }
    c.out
}

#[cfg(not(target_os = "windows"))]
pub fn debug_windows() -> Vec<String> {
    Vec::new()
}

#[cfg(target_os = "windows")]
fn our_window() -> Option<imp::Handle> {
    use std::ffi::c_void;
    // 标题是唯一的，先按标题找（最稳）
    {
        let title: Vec<u16> = "KURISUpdf\0".encode_utf16().collect();
        let h = unsafe { imp::FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !h.is_null() {
            return Some(h);
        }
    }
    let mut search = imp::Search {
        pid: unsafe { imp::GetCurrentProcessId() },
        found: std::ptr::null_mut(),
    };
    unsafe {
        imp::EnumWindows(imp::enum_cb, &mut search as *mut imp::Search as isize);
    }
    if search.found.is_null() {
        // 退路：按标题找（标题是唯一的 "KURISUpdf"）
        let title: Vec<u16> = "KURISUpdf\0".encode_utf16().collect();
        let h = unsafe { imp::FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !h.is_null() {
            return Some(h);
        }
    }
    let _ = std::mem::size_of::<c_void>();
    (!search.found.is_null()).then_some(search.found)
}

/// Win10 的标题栏上色：ACCENT_ENABLE_GRADIENT(1) + 指定颜色。
///
/// # Safety
/// `hwnd` 必须是本进程的窗口句柄。
#[cfg(target_os = "windows")]
unsafe fn accent_gradient(hwnd: imp::Handle, color: u32) -> bool {
    // 未公开 API：只能动态取地址
    #[allow(non_snake_case)]
    type SetWindowCompositionAttribute =
        unsafe extern "system" fn(imp::Handle, *mut imp::AccentPolicy) -> i32;
    let name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    let user32 = imp::GetModuleHandleW(name.as_ptr());
    if user32.is_null() {
        return false;
    }
    let sym = imp::GetProcAddress(user32, b"SetWindowCompositionAttribute\0".as_ptr());
    if sym.is_null() {
        return false;
    }
    let f: SetWindowCompositionAttribute = std::mem::transmute(sym);
    let mut policy = imp::AccentPolicy {
        state: 1, // ACCENT_ENABLE_GRADIENT
        flags: 0,
        // 0xAABBGGRR：A 必须给 0xFF，否则会被当成"半透明叠在黑底上"，标题栏发黑
        gradient_color: 0xFF00_0000 | color,
        animation_id: 0,
    };
    f(hwnd, &mut policy) != 0
}

/// # Safety
/// `hwnd` 必须是我们自己的窗口句柄。
#[cfg(target_os = "windows")]
unsafe fn dwm_set_caption_color(hwnd: imp::Handle, attr: u32, color: &u32) -> Result<(), ()> {
    let r = imp::DwmSetWindowAttribute(
        hwnd,
        attr,
        color as *const u32 as *const _,
        std::mem::size_of::<u32>() as u32,
    );
    if r == 0 {
        Ok(())
    } else {
        Err(())
    }
}

#[cfg(target_os = "windows")]
unsafe fn dwm_get_caption_color(hwnd: imp::Handle, attr: u32) -> Option<u32> {
    let mut out: u32 = 0;
    let r = imp::DwmGetWindowAttribute(
        hwnd,
        attr,
        &mut out as *mut u32 as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    (r == 0).then_some(out)
}
