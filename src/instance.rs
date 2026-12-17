//! 单实例 + 文件交接 + 可选的 .pdf 文件关联（12.7）。
//!
//! 绿色版默认不写注册表：只有用户在菜单里主动点了「关联 .pdf」才会写当前用户
//! （`HKCU\Software\Classes`）下的 ProgID 与 `.pdf` 默认值，取消关联时会尽量还原。

use std::path::{Path, PathBuf};

/// 文件关联用的 ProgID。
pub const PROGID: &str = "KURISUpdf.pdf";

// ===== 单实例：命名互斥体 =====

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateMutexW(attrs: *mut c_void, initial: i32, name: *const u16) -> isize;
        pub fn GetLastError() -> u32;
    }
}

/// 尝试成为唯一实例。返回 `true` 表示当前进程是第一个实例；
/// 返回 `false` 表示已有实例在跑（调用方应把文件交过去然后退出）。
pub fn acquire_single_instance() -> bool {
    acquire_named_mutex("Local\\KURISUpdf_SingleInstance")
}

/// 按名字拿一个命名互斥体；返回 `false` 表示已有实例持有同名互斥体。
pub fn acquire_named_mutex(mutex_name: &str) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let name: Vec<u16> = std::ffi::OsStr::new(mutex_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe { win::CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        if handle == 0 {
            // 创建失败不该把用户挡在门外，当独立实例继续跑
            return true;
        }
        // 句柄故意不关：随进程退出自动释放；提前关掉就失去单实例意义
        let err = unsafe { win::GetLastError() };
        err != 183 // ERROR_ALREADY_EXISTS
    }
    #[cfg(not(windows))]
    {
        let _ = mutex_name;
        true
    }
}

// ===== 文件交接：临时目录里的 .open 文件 =====

/// 第二次启动把要打开的文件放这个目录，已开窗口轮询取走。
pub fn inbox_dir() -> PathBuf {
    std::env::temp_dir().join("kurisupdf-inbox")
}

/// 第一个实例启动时清掉上次残留的交接文件（避免崩溃后重开乱弹旧文件）。
pub fn clear_inbox() {
    clear_inbox_at(&inbox_dir());
}

pub fn clear_inbox_at(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.path().extension().is_some_and(|x| x == "open") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// 把一个 PDF 路径交给已经开着的窗口（写一个 `.open` 文本文件）。
pub fn handoff(path: &Path) -> std::io::Result<()> {
    handoff_to(&inbox_dir(), path)
}

pub fn handoff_to(dir: &Path, path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = format!("{:020}-{}.open", now, std::process::id());
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, abs.to_string_lossy().as_bytes())?;
    std::fs::rename(&tmp, dir.join(name))?;
    Ok(())
}

/// 已开窗口每帧/定时调用：取走交接目录里的文件路径（按写入时间排序，坏的忽略）。
pub fn take_inbox() -> Vec<PathBuf> {
    take_inbox_from(&inbox_dir())
}

/// 交接内容必须是一个本地盘上的 .pdf 绝对路径，长度 ≤ 520。
/// 拒绝 UNC / 设备路径：网络共享路径会让 `Path::exists()` 发 SMB，
/// 在同用户目录下泄露 NTLM 信息。
pub fn valid_handoff_path(s: &str) -> Option<PathBuf> {
    let s = s.trim();
    if s.is_empty() || s.len() > 520 {
        return None;
    }
    // Windows: 只接受本地盘符绝对路径；UNC / 设备路径 / 相对路径一律拒。
    #[cfg(windows)]
    {
        let b = s.as_bytes();
        if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            return None;
        }
        if s.contains("\\..") {
            return None;
        }
    }
    let path = PathBuf::from(s);
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
    {
        return None;
    }
    Some(path)
}

pub fn take_inbox_from(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "open"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for p in files {
        if let Ok(s) = std::fs::read_to_string(&p) {
            if let Some(path) = valid_handoff_path(&s) {
                out.push(path);
            }
        }
        // 不合法的也删掉，避免每帧反复读同一个坏文件
        let _ = std::fs::remove_file(&p);
    }
    out
}

/// 有没有待交接的文件（给后台监听线程判断要不要唤醒 UI）。
pub fn inbox_has_files() -> bool {
    inbox_has_files_at(&inbox_dir())
}

pub fn inbox_has_files_at(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        e.path().extension().is_some_and(|x| x == "open")
    })
}

// ===== 可选的文件关联（只在用户点菜单时写 HKCU） =====

fn reg(args: &[String]) -> Result<String, String> {
    let out = std::process::Command::new("reg")
        .args(args)
        .output()
        .map_err(|e| format!("调用 reg.exe 失败：{e}"))?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if e.is_empty() { "注册表操作失败".to_owned() } else { e });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 读某个键的默认值（REG_SZ）。读不到返回空串。
fn query_default(key: &str) -> String {
    let Ok(out) = reg(&[
        "query".to_owned(),
        key.to_owned(),
        "/ve".to_owned(),
    ]) else {
        return String::new();
    };
    for line in out.lines() {
        if let Some(pos) = line.find("REG_SZ") {
            return line[pos + "REG_SZ".len()..].trim().to_owned();
        }
    }
    String::new()
}

fn backup_path() -> PathBuf {
    std::env::temp_dir().join("kurisupdf-prev-pdf-assoc.txt")
}

/// 生成关联要执行的 reg 命令（拆出来方便单测，不真的动注册表）。
pub fn associate_commands(exe: &Path) -> Vec<Vec<String>> {
    let exe_s = format!("\"{}\"", exe.display());
    let cmd = format!("{exe_s} \"%1\"");
    vec![
        vec![
            "add".into(),
            format!("HKCU\\Software\\Classes\\{PROGID}"),
            "/ve".into(),
            "/d".into(),
            "KURISUpdf PDF 图纸文档".into(),
            "/f".into(),
        ],
        vec![
            "add".into(),
            format!("HKCU\\Software\\Classes\\{PROGID}\\DefaultIcon"),
            "/ve".into(),
            "/d".into(),
            format!("{exe_s},0"),
            "/f".into(),
        ],
        vec![
            "add".into(),
            format!("HKCU\\Software\\Classes\\{PROGID}\\shell\\open\\command"),
            "/ve".into(),
            "/d".into(),
            cmd,
            "/f".into(),
        ],
        vec![
            "add".into(),
            "HKCU\\Software\\Classes\\.pdf".into(),
            "/ve".into(),
            "/d".into(),
            PROGID.into(),
            "/f".into(),
        ],
    ]
}

pub fn associate_pdf(exe: &Path) -> Result<(), String> {
    // 记住原来的 .pdf 默认值（如果本来不是我们）
    let prev = query_default("HKCU\\Software\\Classes\\.pdf");
    if !prev.trim().is_empty() && prev.trim() != PROGID {
        let _ = std::fs::write(backup_path(), prev.trim());
    }
    for args in associate_commands(exe) {
        reg(&args)?;
    }
    Ok(())
}

/// 取消本程序做的 .pdf 关联；尽量恢复关联前的默认值。
pub fn unassociate_pdf() -> Result<(), String> {
    let cur = query_default("HKCU\\Software\\Classes\\.pdf");
    if cur.trim() == PROGID {
        let prev = std::fs::read_to_string(backup_path())
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && s != PROGID);
        match prev {
            Some(p) => {
                reg(&[
                    "add".into(),
                    "HKCU\\Software\\Classes\\.pdf".into(),
                    "/ve".into(),
                    "/d".into(),
                    p,
                    "/f".into(),
                ])?;
            }
            None => {
                let _ = reg(&[
                    "delete".into(),
                    "HKCU\\Software\\Classes\\.pdf".into(),
                    "/ve".into(),
                    "/f".into(),
                ]);
            }
        }
    }
    let _ = reg(&[
        "delete".into(),
        format!("HKCU\\Software\\Classes\\{PROGID}"),
        "/f".into(),
    ]);
    let _ = std::fs::remove_file(backup_path());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_files_come_out_in_order_and_are_removed() {
        let dir = std::env::temp_dir().join(format!("kurisu_inbox_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = dir.join("a.pdf");
        let b = dir.join("b.pdf");
        handoff_to(&dir, &a).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        handoff_to(&dir, &b).unwrap();
        assert!(inbox_has_files_at(&dir));
        let got = take_inbox_from(&dir);
        assert_eq!(got, vec![a, b]);
        assert!(!inbox_has_files_at(&dir), "取走后应清空");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn associate_commands_point_at_this_exe_and_progid() {
        let exe = Path::new(r"C:\Program Files\KURISU\kurisupdf.exe");
        let cmds = associate_commands(exe);
        assert_eq!(cmds.len(), 4);
        let open = &cmds[2];
        assert!(open.iter().any(|s| s == r#""C:\Program Files\KURISU\kurisupdf.exe" "%1""#));
        assert!(cmds[3].iter().any(|s| s == PROGID));
        assert!(cmds.iter().all(|c| c.contains(&"/f".to_owned())));
    }

    #[test]
    fn second_mutex_acquire_reports_existing_instance() {
        // 用独立名字测试：不能和正在运行的真实实例抢固定互斥体
        let name = format!(
            "Local\\KURISUpdf_Test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        assert!(acquire_named_mutex(&name), "第一次应成功");
        assert!(!acquire_named_mutex(&name), "第二次应发现已有实例");
    }
    /// P1-3 回归：UNC / 非 pdf / 超长交接内容被拒，正确本地路径放行。
    #[test]
    fn handoff_path_validation() {
        assert!(valid_handoff_path(r"\\attacker\share\x.pdf").is_none());
        assert!(valid_handoff_path(r"\\?\UNC\server\x.pdf").is_none());
        assert!(valid_handoff_path(r"C:\Users\me\a.txt").is_none());
        assert!(valid_handoff_path("a.pdf").is_none());
        assert!(valid_handoff_path(&format!("C:\\a{}.pdf", "x".repeat(520))).is_none());
        let ok = valid_handoff_path(r"C:\Users\me\图纸.PDF").expect("本地 pdf 应放行");
        assert_eq!(ok.extension().unwrap(), "PDF");
    }

    #[test]
    fn take_inbox_drops_invalid_entries() {
        let dir = std::env::temp_dir().join(format!("kurisu_inbox_p13_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("bad.open"), r"\\attacker\share\x.pdf").unwrap();
        std::fs::write(dir.join("good.open"), r"C:\tmp\ok.pdf").unwrap();
        let got = take_inbox_from(&dir);
        assert_eq!(got.len(), 1, "非法交接项不能返回");
        assert_eq!(got[0], PathBuf::from(r"C:\tmp\ok.pdf"));
        assert!(!dir.join("bad.open").exists(), "非法交接文件也要删掉");
        let _ = std::fs::remove_dir_all(&dir);
    }

}
