//! 全局 PDFium 互斥锁。PDFium 非线程安全，渲染、缩略图、主线程调用必须串行化。
//! 后台长调用用 `lock()`；主线程短调用用 `try_lock()`，拿不到下帧再试，绝不阻塞 UI。

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
#[cfg(windows)]
use std::sync::{Mutex, MutexGuard};

#[cfg(windows)]
static PDFIUM_LOCK: Mutex<()> = Mutex::new(());
/// 当前持锁时刻（毫秒，自进程启动）；0 = 空闲，供看门狗判断。
#[cfg(windows)]
static HOLDER_SINCE_MS: AtomicU64 = AtomicU64::new(0);
/// 正在等锁的线程数。
#[cfg(windows)]
static WAITERS: AtomicUsize = AtomicUsize::new(0);
/// 是否有区域渲染在等锁（后台任务需让路）。
#[cfg(windows)]
static URGENT: AtomicBool = AtomicBool::new(false);
/// 最近一次用户操作（毫秒，自进程启动）。
#[cfg(windows)]
static LAST_INPUT_MS: AtomicU64 = AtomicU64::new(0);
/// 整页/区域渲染进行中：后台缩略图先让路，避免大图纸翻页被挤慢。
/// 主线程每帧写入两个渲染器的忙碌状态。
#[cfg(windows)]
static FOREGROUND: AtomicBool = AtomicBool::new(false);

/// 持锁凭据：Drop 时清除占锁时间（看门狗据此定位卡点）。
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
    // 锁中毒仍可用：PDFium 全局状态不受 panic 影响，继续用
    let g = PDFIUM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    WAITERS.fetch_sub(1, Ordering::Relaxed);
    HOLDER_SINCE_MS.store(elapsed_ms().max(1), Ordering::Relaxed);
    LockGuard { guard: Some(g) }
}

/// 标记区域渲染在等锁（用户正看的视口优先于后台任务，需避免长时间转圈）。
#[cfg(windows)]
pub fn set_urgent(v: bool) {
    URGENT.store(v, Ordering::Relaxed);
}

#[cfg(windows)]
pub fn urgent() -> bool {
    URGENT.load(Ordering::Relaxed)
}

/// 记一次用户操作（主线程每帧有输入时调用）。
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

/// 后台线程调用：有区域请求或用户刚操作时应让路。
/// 返回 false 时调用方应小睡重试，不要阻塞等待，否则用户停手后无法及时开工。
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
        // 释放后应能拿到；并行测试可能瞬时抢走，重试一小段时间再判定。
        let mut ok = false;
        for _ in 0..200 {
            if try_lock().is_some() {
                ok = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(ok, "释放后应该能拿到");
    }
}
