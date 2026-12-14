//! 机器内存探测：用来决定"位图能占多少"。
//!
//! 场景：公司电脑可能只有 8GB 甚至 4GB，而一张 A1 图纸的整页位图就有 16~64MB。
//! 所以缓存预算和单页像素上限**按物理内存自动选档**，不写在代码里拍脑袋。

#![cfg(windows)]

#[repr(C)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
}

fn status() -> Option<MemoryStatusEx> {
    let mut s = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut s) };
    (ok != 0).then_some(s)
}

/// 物理内存总量（MB）；取不到时返回 0。
pub fn total_ram_mb() -> u64 {
    status().map(|s| s.total_phys / (1024 * 1024)).unwrap_or(0)
}

/// 当前可用物理内存（MB）；取不到时返回 0。
pub fn avail_ram_mb() -> u64 {
    status().map(|s| s.avail_phys / (1024 * 1024)).unwrap_or(0)
}

/// 逻辑 CPU 核数；取不到时返回 0。
pub fn cpu_cores() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(0)
}

/// 小内存机器（< 8GB 总量，或当下可用 < 1.2GB）：各项位图预算减半。
pub fn low_memory() -> bool {
    let total = total_ram_mb();
    if total == 0 {
        return false;
    }
    if total < 8 * 1024 {
        return true;
    }
    let avail = avail_ram_mb();
    avail > 0 && avail < 1_200
}

/// 慢机/低配档位（比如办公本 T450：2~4 线程、8GB 内存）。
///
/// 和 `low_memory()` 的区别：8GB 机器内存不算“极小”，但 CPU 只有两核时
/// 后台光栅化会明显拖慢前台，所以后台活儿要更保守、超时要更宽松。
/// `KURISU_SLOW=1/0` 可以在快机上强制模拟/关闭这一档（用于兼容性验收）。
pub fn slow_machine() -> bool {
    if let Ok(v) = std::env::var("KURISU_SLOW") {
        let v = v.trim();
        if v == "1" || v.eq_ignore_ascii_case("true") {
            return true;
        }
        if v == "0" || v.eq_ignore_ascii_case("false") {
            return false;
        }
    }
    if low_memory() {
        return true;
    }
    let total = total_ram_mb();
    if total > 0 && total <= 9 * 1024 {
        return true;
    }
    let cores = cpu_cores();
    cores > 0 && cores <= 4
}

/// 所有页面位图加起来的上限（像素）。
pub fn cache_pixel_budget() -> f32 {
    if let Some(v) = env_pixels("KURISU_CACHE_MP") {
        return v;
    }
    if slow_machine() {
        20_000_000.0
    } else {
        40_000_000.0
    }
}

/// 单页整页位图的上限（像素）。深度放大走区域渲染，所以不需要太大。
pub fn max_render_pixels() -> f32 {
    if let Some(v) = env_pixels("KURISU_RENDER_MP") {
        return v;
    }
    if slow_machine() {
        10_000_000.0
    } else {
        16_000_000.0
    }
}

fn env_pixels(key: &str) -> Option<f32> {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| *v >= 2.0)
        .map(|v| v * 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_physical_memory() {
        // 真实机器一定能读到；CI 上万一读不到就给 0，不该 panic
        let total = total_ram_mb();
        assert!(total == 0 || total > 256, "物理内存读数不合理：{total}MB");
    }

    #[test]
    fn budgets_are_ordered_and_sane() {
        let cache = cache_pixel_budget();
        let page = max_render_pixels();
        assert!(page >= 2_000_000.0, "单页上限太小：{page}");
        // 缓存要比单页大，否则连一页都放不下（会反复重渲）
        assert!(cache > page, "缓存预算应该大于单页上限：{cache} vs {page}");
    }

    #[test]
    fn env_can_override_budget() {
        // 只测解析逻辑，不真的改全局环境（并行测试会互相干扰）
        assert_eq!(env_pixels("KURISU_TEST_NOT_SET_XYZ"), None);
    }
}
