//! 区域图内存缓存：视口请求对齐到固定网格后缓存，平移/重访时免重调 PDFium。
//! 对齐让"稍微挪一点"能命中；分辨率需达当前需求的 97% 才算命中，放大自然重渲。

use crate::pdfffi::Region;
use eframe::egui;

/// 网格边长（纹理像素）：太小请求多、太大单块内存高。
pub const TILE_PX: f32 = 512.0;

/// 一块缓存的区域图。
pub struct Entry {
    pub page: usize,
    /// 覆盖页面的哪部分（点）
    pub region: Region,
    /// 每 PDF 点多少纹理像素
    pub px_per_pt: f32,
    /// 原图（去色等显示处理在上传纹理时做）
    pub image: std::sync::Arc<egui::ColorImage>,
    /// 首次用到时才建的纹理
    pub tex: Option<egui::TextureHandle>,
    /// LRU 时刻戳
    used: u64,
}

/// 按需缓存，按像素总量设上限。
#[derive(Default)]
pub struct RegionCache {
    entries: Vec<Entry>,
    pixels: usize,
    budget_px: usize,
    tick: u64,
}

impl RegionCache {
    pub fn new(budget_px: usize) -> Self {
        Self {
            entries: Vec::new(),
            pixels: 0,
            budget_px: budget_px.max(TILE_PX as usize * TILE_PX as usize),
            tick: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 清空（换文档、换底图、改灰度显示时调用）。
    pub fn clear(&mut self) {
        self.entries.clear();
        self.pixels = 0;
    }

    /// 丢掉所有纹理（显示处理变了，比如切了底图灰显）；图还留着，下次用时重新上传。
    pub fn drop_textures(&mut self) {
        for e in &mut self.entries {
            e.tex = None;
        }
    }

    /// 找一块盖住 `region` 且分辨率够的缓存（留 3% 余量，避开微小缩放差异）。
    pub fn find(
        &mut self,
        page: usize,
        region: Region,
        need_px_per_pt: f32,
    ) -> Option<&mut Entry> {
        self.tick += 1;
        let tick = self.tick;
        let idx = self.entries.iter().position(|e| {
            e.page == page
                && e.px_per_pt >= need_px_per_pt * 0.97
                && e.region.covers(&region, 1.0)
        })?;
        let e = &mut self.entries[idx];
        e.used = tick;
        Some(e)
    }

    /// 放一块进来（同一页同一区域同一分辨率只留一份）。
    pub fn insert(&mut self, page: usize, region: Region, px_per_pt: f32, image: egui::ColorImage) {
        self.tick += 1;
        let pixels = image.pixels().len();
        if let Some(e) = self.entries.iter_mut().find(|e| {
            e.page == page
                && (e.region.x - region.x).abs() < 0.5
                && (e.region.y - region.y).abs() < 0.5
                && (e.region.w - region.w).abs() < 0.5
                && (e.region.h - region.h).abs() < 0.5
                && (e.px_per_pt - px_per_pt).abs() < 1e-3
        }) {
            self.pixels = self.pixels.saturating_sub(e.image.pixels().len());
            e.image = std::sync::Arc::new(image);
            e.tex = None;
            e.used = self.tick;
            self.pixels += pixels;
            self.prune();
            return;
        }
        self.pixels += pixels;
        self.entries.push(Entry {
            page,
            region,
            px_per_pt,
            image: std::sync::Arc::new(image),
            tex: None,
            used: self.tick,
        });
        self.prune();
    }

    /// 超预算就按最久没用过的丢。
    fn prune(&mut self) {
        while self.pixels > self.budget_px && self.entries.len() > 1 {
            let Some((idx, _)) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.used)
            else {
                break;
            };
            let e = self.entries.remove(idx);
            self.pixels = self.pixels.saturating_sub(e.image.pixels().len());
        }
    }
}

/// 把要渲的区域往外对齐到网格，并夹在页面范围内；只会多渲不会少渲。
pub fn snap_region(region: Region, px_per_pt: f32, page_w: f32, page_h: f32) -> Region {
    // 一块网格在 PDF 点里的边长：让它在屏幕上是 TILE_PX 像素
    let tile_pt = (TILE_PX / px_per_pt.max(0.01)).max(1.0);
    let x0 = ((region.x / tile_pt).floor() * tile_pt).clamp(0.0, page_w);
    let y0 = ((region.y / tile_pt).floor() * tile_pt).clamp(0.0, page_h);
    let x1 = (((region.x + region.w) / tile_pt).ceil() * tile_pt).clamp(0.0, page_w);
    let y1 = (((region.y + region.h) / tile_pt).ceil() * tile_pt).clamp(0.0, page_h);
    Region {
        x: x0,
        y: y0,
        w: (x1 - x0).max(1.0),
        h: (y1 - y0).max(1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: usize, h: usize) -> egui::ColorImage {
        egui::ColorImage::new([w, h], vec![egui::Color32::WHITE; w * h])
    }

    fn r(x: f32, y: f32, w: f32, h: f32) -> Region {
        Region { x, y, w, h }
    }

    #[test]
    fn snapping_never_shrinks_the_request() {
        let vis = r(130.0, 260.0, 100.0, 50.0);
        let snapped = snap_region(vis, 4.0, 1000.0, 1000.0);
        assert!(snapped.x <= vis.x + 1e-3);
        assert!(snapped.y <= vis.y + 1e-3);
        assert!(snapped.right() >= vis.right() - 1e-3);
        assert!(snapped.bottom() >= vis.bottom() - 1e-3);
        // 边界要对齐到 128 的整数倍
        assert!((snapped.x % 128.0).abs() < 1e-3, "x 没对齐：{}", snapped.x);
        assert!((snapped.y % 128.0).abs() < 1e-3, "y 没对齐：{}", snapped.y);
    }

    #[test]
    fn snapping_stays_inside_the_page() {
        let snapped = snap_region(r(0.0, 0.0, 1000.0, 800.0), 8.0, 300.0, 200.0);
        assert_eq!((snapped.x, snapped.y), (0.0, 0.0));
        assert!(snapped.w <= 300.0 + 1e-3);
        assert!(snapped.h <= 200.0 + 1e-3);
    }

    #[test]
    fn nearby_viewports_hit_the_same_tile() {
        // 对齐之后，稍微挪一点仍落到同一块
        let a = snap_region(r(130.0, 260.0, 100.0, 50.0), 4.0, 2000.0, 2000.0);
        let b = snap_region(r(150.0, 280.0, 100.0, 50.0), 4.0, 2000.0, 2000.0);
        assert_eq!((a.x, a.y, a.w, a.h), (b.x, b.y, b.w, b.h));
    }

    #[test]
    fn cache_hit_requires_coverage_and_resolution() {
        let mut c = RegionCache::new(8 * 1024 * 1024);
        let region = r(0.0, 0.0, 256.0, 256.0);
        c.insert(0, region, 4.0, img(1024, 1024));

        // 盖住 + 分辨率够 → 命中
        assert!(c.find(0, r(10.0, 10.0, 100.0, 100.0), 4.0).is_some());
        // 更高缩放档要更多像素 → 不命中
        assert!(c.find(0, r(10.0, 10.0, 100.0, 100.0), 8.0).is_none());
        // 超出覆盖范围 → 不命中
        assert!(c.find(0, r(200.0, 200.0, 200.0, 100.0), 4.0).is_none());
        // 别的页 → 不命中
        assert!(c.find(1, r(10.0, 10.0, 100.0, 100.0), 4.0).is_none());
        // 略低于阈值（3% 余量内）→ 命中
        assert!(c.find(0, r(10.0, 10.0, 100.0, 100.0), 4.1).is_some());
    }

    #[test]
    fn budget_evicts_the_least_recently_used() {
        let mut c = RegionCache::new(4 * 512 * 512); // 只装得下 4 块
        for i in 0..4 {
            c.insert(0, r(i as f32 * 128.0, 0.0, 128.0, 128.0), 4.0, img(512, 512));
        }
        assert_eq!(c.len(), 4);
        assert!(c.find(0, r(1.0, 1.0, 10.0, 10.0), 4.0).is_some());
        c.insert(0, r(512.0, 0.0, 128.0, 128.0), 4.0, img(512, 512));
        assert!(
            c.find(0, r(1.0, 1.0, 10.0, 10.0), 4.0).is_some(),
            "刚用过的不该被淘汰"
        );
        assert!(
            c.find(0, r(129.0, 1.0, 10.0, 10.0), 4.0).is_none(),
            "最久没用的应该被淘汰"
        );
    }

    #[test]
    fn reinserting_the_same_tile_does_not_grow() {
        let mut c = RegionCache::new(8 * 1024 * 1024);
        let region = r(0.0, 0.0, 128.0, 128.0);
        c.insert(0, region, 4.0, img(512, 512));
        c.insert(0, region, 4.0, img(512, 512));
        assert_eq!(c.len(), 1, "同一块只留一份");
        c.insert(0, region, 8.0, img(1024, 1024));
        assert_eq!(c.len(), 2);
    }
}
