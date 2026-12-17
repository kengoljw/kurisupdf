//! 控制台/日志相关。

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
                if !invalid(GetStdHandle(STD_OUTPUT_HANDLE)) {
                    return;
                }
                if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                    return;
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
        pub fn attach_parent() {}
    }

    pub use imp::attach_parent;

    /// 装「上一次机会」异常过滤器：崩溃时把异常码/地址/模块+偏移写进 %TEMP%\kurisupdf-crash.log 再交给系统处理。
    /// pdfium 的 CHECK 失败直接 __debugbreak()，Rust panic 钩子抓不到且 release 无控制台。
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
                // 只看会终止进程的异常类型（C++ 异常较常见，不记录）。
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
                // 调用栈：区分是调用方式问题还是 pdfium 内部崩溃。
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
            eprintln!("{info}");
            default(info);
        }));
    }

    pub fn log_path() -> std::path::PathBuf {
        std::env::temp_dir().join("kurisupdf-crash.log")
    }

    /// 返回当前进程已加载的同名模块路径（防止两份 pdfium 共存导致未定义行为崩溃）。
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

    /// 打开崩溃日志；不存在先建空文件，避免「查看日志」无反应。
    pub fn open_log() -> bool {
        let path = log_path();
        if !path.exists() {
            let _ = std::fs::write(&path, b"");
        }
        #[cfg(windows)]
        {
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

    /// 诊断文本脱敏：用户目录→~、临时目录→%TEMP%、用户名→%USER%；裸用户名只按独立词替换，避免短名 li 破坏 line/include。
    pub fn redact_diagnostic_text(
        text: &str,
        home: Option<&str>,
        temp: Option<&str>,
        user: Option<&str>,
    ) -> String {
        let mut out = text.to_owned();
        if let Some(t) = temp.filter(|t| t.len() > 2) {
            for v in [t.to_owned(), t.replace('\\', "/")] {
                out = out.replace(&v, "%TEMP%");
            }
        }
        if let Some(h) = home.filter(|h| h.len() > 2) {
            for v in [h.to_owned(), h.replace('\\', "/")] {
                out = out.replace(&v, "~");
            }
        }
        let mut cleaned = String::with_capacity(out.len());
        let bytes = out.as_bytes();
        let mut i = 0;
        while i < out.len() {
            if out[i..].starts_with("Users\\") || out[i..].starts_with("Users/") {
                cleaned.push_str(&out[i..i + 6]);
                let rest = &out[i + 6..];
                let end = rest
                    .find(['\\', '/'])
                    .unwrap_or(rest.len());
                if end > 0 {
                    cleaned.push_str("%USER%");
                    i += 6 + end;
                    continue;
                }
            }
            let ch = out[i..].chars().next().unwrap_or(' ');
            cleaned.push(ch);
            i += ch.len_utf8();
            let _ = bytes;
        }
        out = cleaned;
        // 用户名只按独立词替换：user=alice 能脱敏，li 不会改坏 line/include。
        if let Some(u) = user.filter(|u| u.len() >= 2) {
            out = replace_standalone(&out, u, "%USER%");
        }
        out
    }

    /// 只在独立词边界（前后不是字母/数字/下划线）上替换 `needle`。
    fn replace_standalone(text: &str, needle: &str, repl: &str) -> String {
        if needle.is_empty() {
            return text.to_owned();
        }
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut out = String::with_capacity(text.len());
        let mut last = 0usize;
        for (idx, _) in text.match_indices(needle) {
            if idx < last {
                continue;
            }
            let before_ok = text[..idx]
                .chars()
                .next_back()
                .map(|c| !is_word(c))
                .unwrap_or(true);
            let end = idx + needle.len();
            let after_ok = text[end..]
                .chars()
                .next()
                .map(|c| !is_word(c))
                .unwrap_or(true);
            if before_ok && after_ok {
                out.push_str(&text[last..idx]);
                out.push_str(repl);
                last = end;
            }
        }
        out.push_str(&text[last..]);
        out
    }

    fn redact_current_user(text: &str) -> String {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .ok();
        let temp = std::env::temp_dir().to_str().map(|s| s.to_owned());
        let user = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .ok();
        redact_diagnostic_text(
            text,
            home.as_deref(),
            temp.as_deref(),
            user.as_deref(),
        )
    }

    /// 诊断报告脱敏版：只放判断问题必需的信息（版本/系统/内存/pdfium 位置/崩溃记录），不放文件内容或多余用户数据。
    pub fn diagnostic_report(pixels_per_point: f32) -> String {
        let raw = diagnostic_report_inner(pixels_per_point);
        redact_current_user(&raw)
    }

    fn diagnostic_report_inner(pixels_per_point: f32) -> String {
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


#[cfg(test)]
mod tests {
    use super::redact_diagnostic_text;

    /// 回归：短用户名不能当普通子串全局替换，但路径里的用户名仍要脱敏。
    #[test]
    fn redact_keeps_words_but_masks_user_paths() {
        let text = "include line file\nC:\\Users\\li\\notes.txt\n";
        let out = redact_diagnostic_text(text, None, None, Some("li"));
        assert!(out.contains("include line file"), "普通英文词被误伤：{out}");
        assert!(
            out.contains("C:\\Users\\%USER%\\notes.txt"),
            "路径里的用户名仍要脱敏：{out}"
        );
    }
}
