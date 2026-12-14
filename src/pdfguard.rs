//! 全局 PDFium 互斥锁。
//!
//! **为什么必须有**：PDFium 不是线程安全的库（官方说法），而本程序里至少有三个
//! 地方会调用它：页面渲染线程、侧栏缩略图线程、主线程（取页面尺寸、搜文字）。
//! 三者并发时 PDFium 内部会炸 —— 实测在 `pdfium.dll+0x1ae69` 触发
//! `STATUS_BREAKPOINT`（内部 CHECK 失败），表现为"程序突然没了"，panic 钩子抓不到。
//!
//! 实测条件：只要有缩略图线程 + 渲染线程同时跑，滚动大图纸时约 1/6 概率崩；
//! 关掉缩略图后 0/6。所以这里把所有 PDFium 调用串行化。
//!
//! 用法：
//! - 后台线程里的长调用（渲染一页、生成缩略图、区域渲染）：`lock()`
//! - 主线程里的短调用（只在需要时）：`try_lock()`，拿不到就跳过、下一帧再来，
//!   **绝不能让 UI 线程等一整页渲染**。

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
#[cfg(windows)]
use std::sync::{Mutex, MutexGuard};

#[cfg(windows)]
static PDFIUM_LOCK: Mutex<()> = Mutex::new(());
/// 当前持锁时刻（毫秒，自进程启动）；0 = 空闲。供看门狗判断“卡在谁身上”。
#[cfg(windows)]
static HOLDER_SINCE_MS: AtomicU64 = AtomicU64::new(0);
/// 正在等锁的线程数。
#[cfg(windows)]
static WAITERS: AtomicUsize = AtomicUsize::new(0);
/// "有人正等着清单块"（区域渲染）：后台活儿要先让路
#[cfg(windows)]
static URGENT: AtomicBool = AtomicBool::new(false);
/// 最近一次用户操作（毫秒，自进程启动）
#[cfg(windows)]
static LAST_INPUT_MS: AtomicU64 = AtomicU64::new(0);
/// 整页渲染/区域渲染正在干活：后台的缩略图先别抢锁。
///
/// 密集图纸一页要渲 3~5 秒，缩略图线程正好在这时插进来会把它挤到七八秒
/// （用户看到的就是"翻页要等很久"）。主线程每帧把两个渲染器的忙碌状态写进来。
#[cfg(windows)]
static FOREGROUND: AtomicBool = AtomicBool::new(false);

/// 持锁凭据：Drop 时清掉占锁时间（看门狗据此知道锁在哪里卡住）。
#[cfg(windows)]
pub struct LockGuard {
    guard: Option<MutexGuard<'static, ()>>,
}

#[cfg(windows)]
impl std::ops::Deref for LockGuard {
    type Target = ();
    fn deref(&self) -> &() {
        self.guard.as_ref().map(|g| &**g).unwrap_or(&())
    }
}

#[cfg(windows)]
impl Drop for LockGuard {
    fn drop(&mut self) {
        if self.guard.take().is_some() {
            HOLDER_SINCE_MS.store(0, Ordering::Relaxed);
        }
    }
}

/// 独占 PDFium（阻塞）。只给后台线程用。
#[cfg(windows)]
pub fn lock() -> LockGuard {
    WAITERS.fetch_add(1, Ordering::Relaxed);
    // 别的线程 panic 时锁会中毒，但 PDFium 的全局状态仍然可用，继续用
    let g = PDFIUM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    WAITERS.fetch_sub(1, Ordering::Relaxed);
    HOLDER_SINCE_MS.store(elapsed_ms().max(1), Ordering::Relaxed);
    LockGuard { guard: Some(g) }
}

/// 标记"区域渲染在等锁"。
///
/// 区域渲染是用户正盯着看的那块（放大后视口里那一片），而后台的缩略图、
/// 整页大图都很慢。没有这个优先级，用户会看到「清晰化中…」转很久。
#[cfg(windows)]
pub fn set_urgent(v: bool) {
    URGENT.store(v, Ordering::Relaxed);
}

#[cfg(windows)]
pub fn urgent() -> bool {
    URGENT.load(Ordering::Relaxed)
}

/// 记一次用户操作（主线程每帧有输入时调）。
#[cfg(windows)]
pub fn note_input() {
    LAST_INPUT_MS.store(elapsed_ms(), Ordering::Relaxed);
}

#[cfg(windows)]
fn elapsed_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// 后台线程调用：现在该不该开工（有区域请求在等、或用户刚动过 → 先让路）。
///
/// 返回 `false` 时调用方应小睡一下再试，**不要**在这里阻塞式等待，
/// 否则用户停手前后台永远开不了工。
#[cfg(windows)]
pub fn background_allowed(idle_ms: u64) -> bool {
    if urgent() || FOREGROUND.load(Ordering::Relaxed) {
        return false;
    }
    let last = LAST_INPUT_MS.load(Ordering::Relaxed);
    last == 0 || elapsed_ms().saturating_sub(last) >= idle_ms
}

/// 主线程每帧调用：整页/区域渲染在途时，后台缩略图让路。
#[cfg(windows)]
pub fn set_foreground(busy: bool) {
    FOREGROUND.store(busy, Ordering::Relaxed);
}

/// 尝试独占 PDFium。主线程用：拿不到就这一帧先不调用。
#[cfg(windows)]
pub fn try_lock() -> Option<LockGuard> {
    let g = PDFIUM_LOCK.try_lock().ok()?;
    HOLDER_SINCE_MS.store(elapsed_ms().max(1), Ordering::Relaxed);
    Some(LockGuard { guard: Some(g) })
}

/// 看门狗用：当前锁状态（谁占多久 / 几个线程在等）。
#[cfg(windows)]
pub fn status() -> String {
    let since = HOLDER_SINCE_MS.load(Ordering::Relaxed);
    let held = if since == 0 {
        "空闲".to_owned()
    } else {
        format!("已占用 {}ms", elapsed_ms().saturating_sub(since))
    };
    format!("pdfium锁 {held}，等锁 {} 个", WAITERS.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_is_exclusive() {
        let g = lock();
        assert!(try_lock().is_none(), "同一个锁不能同时被拿两次");
        drop(g);
        assert!(try_lock().is_some(), "释放后应该能拿到");
    }
}
