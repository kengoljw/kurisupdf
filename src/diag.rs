//! 运行期旁观者：帧心跳 + 卡顿现场快照；后台线程盯主线程 4 秒无帧就把配置/GL/阶段/PDFium 锁状态写进 %TEMP%\kurisupdf-hang.log。

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();
static HEARTBEAT_MS: AtomicU64 = AtomicU64::new(0);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static STAGE: OnceLock<Mutex<(&'static str, u64)>> = OnceLock::new();
static GL_INFO: OnceLock<Mutex<String>> = OnceLock::new();
static LAST_LOG_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn start() {
    let _ = START.get_or_init(Instant::now);
    let _ = STAGE.get_or_init(|| Mutex::new(("启动", 0)));
    let hw = hardware_line();
    if std::env::var("KURISU_DIAG").is_ok() || cfg!(debug_assertions) {
        eprintln!("DIAG {hw}");
    }
    std::thread::Builder::new()
        .name("ui-watchdog".into())
        .spawn(move || watchdog(hw))
        .ok();
}

pub fn heartbeat() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
    HEARTBEAT_MS.store(now_ms().max(1), Ordering::Relaxed);
}

pub fn stage(name: &'static str) {
    let slot = STAGE.get_or_init(|| Mutex::new(("启动", 0)));
    if let Ok(mut s) = slot.lock() {
        *s = (name, now_ms());
    }
}

pub fn set_gl(renderer: &str, vendor: &str, version: &str) {
    let slot = GL_INFO.get_or_init(|| Mutex::new(String::new()));
    if let Ok(mut s) = slot.lock() {
        *s = format!("GL渲染器={renderer} / 厂商={vendor} / 版本={version}");
    }
}

pub fn gl_info() -> String {
    GL_INFO
        .get()
        .and_then(|s| s.lock().ok().map(|g| g.clone()))
        .unwrap_or_default()
}

pub fn hardware_line() -> String {
    format!(
        "OS={} ARCH={} 逻辑核={} 物理内存={}MB 可用={}MB low_memory={} slow_machine={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        kurisupdf::mem::cpu_cores(),
        kurisupdf::mem::total_ram_mb(),
        kurisupdf::mem::avail_ram_mb(),
        kurisupdf::mem::low_memory(),
        kurisupdf::mem::slow_machine(),
    )
}

fn stage_text() -> String {
    let slot = STAGE.get_or_init(|| Mutex::new(("启动", 0)));
    let (name, at) = slot.lock().map(|s| *s).unwrap_or(("未知", 0));
    let age = now_ms().saturating_sub(at);
    format!("阶段={name}（已停留 {age}ms）")
}

fn gl_text() -> String {
    let g = gl_info();
    if g.is_empty() {
        "GL信息=未知".to_owned()
    } else {
        g
    }
}

fn write_hang(age_ms: u64, hw: &str) {
    let line = format!(
        "[{}] UI 主线程 {:.1}s 没出新帧；{}；{}；{}；{}；现场写于 %TEMP%\\kurisupdf-hang.log\n",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        age_ms as f64 / 1000.0,
        stage_text(),
        kurisupdf::pdfguard::status(),
        gl_text(),
        hw,
    );
    eprintln!("HANG {}", line.trim());
    let path = std::env::temp_dir().join("kurisupdf-hang.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn watchdog(hw: String) {
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        let hb = HEARTBEAT_MS.load(Ordering::Relaxed);
        if hb == 0 {
            continue;
        }
        let age = now_ms().saturating_sub(hb);
        if age < 4_000 {
            continue;
        }
        let now = now_ms();
        if now.saturating_sub(LAST_LOG_MS.load(Ordering::Relaxed)) >= 3_000 {
            LAST_LOG_MS.store(now, Ordering::Relaxed);
            write_hang(age, &hw);
        }
    }
}

pub fn hang_log_path() -> std::path::PathBuf {
    std::env::temp_dir().join("kurisupdf-hang.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_and_hardware_line_are_safe() {
        let _ = START.get_or_init(Instant::now);
        stage("测试阶段");
        assert!(stage_text().contains("测试阶段"));
        assert!(hardware_line().contains("OS="));
        assert!(hardware_line().contains("slow_machine="));
        heartbeat();
        assert!(FRAMES.load(Ordering::Relaxed) >= 1);
    }
}
