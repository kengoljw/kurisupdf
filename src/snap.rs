//! 像素吸附：在全分辨率页面位图上定位细线中心并抛物线插值到亚像素。
//! 坐标约定：外部归一化 `(u, v)`，u 向右、v 向下；像素 `(x, y)` 中心在 `(x + 0.5, y + 0.5)`。

use eframe::egui;

/// 页面图的采样器（借用 `ColorImage`，不复制像素）。
pub struct PageSampler<'a> {
    img: &'a egui::ColorImage,
    pub w: usize,
    pub h: usize,
}

impl<'a> PageSampler<'a> {
    pub fn new(img: &'a egui::ColorImage) -> Self {
        let [w, h] = img.resolution();
        Self { img, w, h }
    }

    #[inline]
    fn store(&self, x: usize, y: usize) -> f32 {
        let p = self.img.pixels()[y * self.w + x];
        (p.r() as f32 * 0.299 + p.g() as f32 * 0.587 + p.b() as f32 * 0.114) as f32
    }

    /// 双线性亮度，坐标是"像素中心"空间（整数 = 该像素中心）。
    #[inline]
    pub fn lum(&self, x: f32, y: f32) -> f32 {
        if self.w < 2 || self.h < 2 {
            return 255.0;
        }
        let x = x.clamp(0.0, self.w as f32 - 1.0);
        let y = y.clamp(0.0, self.h as f32 - 1.0);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let x1 = (x0 + 1).min(self.w - 1);
        let y1 = (y0 + 1).min(self.h - 1);
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let top = self.store(x0, y0) * (1.0 - fx) + self.store(x1, y0) * fx;
        let bot = self.store(x0, y1) * (1.0 - fx) + self.store(x1, y1) * fx;
        top * (1.0 - fy) + bot * fy
    }

    /// 全分辨率吸附，返回亚像素归一化坐标；`min_grad` 为梯度阈值（0..=255）滤掉噪点。
    pub fn nearest_line_center(
        &self,
        u: f32,
        v: f32,
        radius_px: f32,
        min_grad: f32,
    ) -> Option<(f32, f32)> {
        if self.w < 4 || self.h < 4 {
            return None;
        }
        let cx = u * self.w as f32 - 0.5;
        let cy = v * self.h as f32 - 0.5;
        let r = radius_px.clamp(1.0, 24.0).round() as i32;
        let r2 = (r * r) as f32;
        let (xi, yi) = (cx.round() as i32, cy.round() as i32);

        let mut best: Option<(f32, f32, i32, i32, f32, f32)> = None; // (grad, d², x, y, gx, gy)
        for dy in -r..=r {
            for dx in -r..=r {
                let d2 = (dx * dx + dy * dy) as f32;
                if d2 > r2 {
                    continue;
                }
                let x = xi + dx;
                let y = yi + dy;
                if x < 1 || y < 1 || x >= self.w as i32 - 1 || y >= self.h as i32 - 1 {
                    continue;
                }
                let (fx, fy) = (x as f32, y as f32);
                let gx = self.lum(fx + 1.0, fy) - self.lum(fx - 1.0, fy);
                let gy = self.lum(fx, fy + 1.0) - self.lum(fx, fy - 1.0);
                let g = gx.abs() + gy.abs();
                if g < min_grad {
                    continue;
                }
                // 更陡优先；差不多陡时取离光标更近的
                let better = match best {
                    None => true,
                    Some((bg, bd, ..)) => g > bg + 8.0 || (g > bg - 8.0 && d2 < bd),
                };
                if better {
                    best = Some((g, d2, x, y, gx, gy));
                }
            }
        }

        let (_, _, x, y, gx, gy) = best?;
        let glen = (gx * gx + gy * gy).sqrt();
        if glen < 1e-3 {
            return Some(self.to_uv(x as f32, y as f32));
        }
        // 指向"更亮的一侧"
        let (ux, uy) = (gx / glen, gy / glen);
        // 沿梯度方向采样亮度剖面：t=0 是线的肩部
        const STEP: f32 = 0.25;
        const REACH: f32 = 3.0;
        let mut profile: Vec<(f32, f32)> = Vec::new();
        let mut t = -REACH;
        while t <= REACH + 1e-6 {
            profile.push((t, self.lum(x as f32 + ux * t, y as f32 + uy * t)));
            t += STEP;
        }
        let mid = profile.len() / 2;
        let l0 = profile[mid].1;

        // 细暗线：存在明显更暗核心时取最暗处
        let (t_min, l_min) = profile
            .iter()
            .copied()
            .fold((0.0f32, l0), |acc, (t, l)| if l < acc.1 { (t, l) } else { acc });
        let t_ref = if l_min < l0 - 10.0 {
            let i = profile.iter().position(|(t, _)| *t == t_min)?;
            if i == 0 || i + 1 >= profile.len() {
                t_min
            } else {
                let (lm, lc, lp) = (profile[i - 1].1, profile[i].1, profile[i + 1].1);
                let den = lm - 2.0 * lc + lp;
                if den.abs() < 1e-3 {
                    t_min
                } else {
                    t_min + 0.5 * (lm - lp) / den * STEP
                }
            }
        } else {
            // 大色块边界：取 50% 交叉点
            let l_far = profile[0].1;
            let l_close = profile[profile.len() - 1].1;
            let half = (l_far + l_close) * 0.5;
            let mut cross = 0.0;
            for w in profile.windows(2) {
                let (ta, la) = w[0];
                let (tb, lb) = w[1];
                if (la - half) * (lb - half) <= 0.0 && (la - lb).abs() > 1e-3 {
                    let k = (half - la) / (lb - la);
                    cross = ta + (tb - ta) * k;
                    break;
                }
            }
            cross
        };

        Some(self.to_uv(x as f32 + ux * t_ref, y as f32 + uy * t_ref, ))
    }

    #[inline]
    fn to_uv(&self, x: f32, y: f32) -> (f32, f32) {
        ((x + 0.5) / self.w as f32, (y + 0.5) / self.h as f32)
    }
}

/// 便利函数：没有图就不吸附。
pub fn nearest_line_center(
    img: &egui::ColorImage,
    u: f32,
    v: f32,
    radius_px: f32,
    min_grad: f32,
) -> Option<(f32, f32)> {
    PageSampler::new(img).nearest_line_center(u, v, radius_px, min_grad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    fn img(rows: &[&[u8]]) -> egui::ColorImage {
        let h = rows.len();
        let w = rows[0].len();
        let mut pixels = Vec::with_capacity(w * h);
        for row in rows {
            for v in row.iter() {
                pixels.push(egui::Color32::from_gray(*v));
            }
        }
        egui::ColorImage::new([w, h], pixels)
    }

    #[test]
    fn finds_the_centre_of_a_thin_line() {
        // 中间一条 3px 深色线（第 10..=12 列），抗锯齿肩部
        let soft = [255u8, 200, 120, 40, 120, 200, 255];
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for _ in 0..8 {
            let mut row = vec![255u8; 24];
            for (i, v) in soft.iter().enumerate() {
                row[8 + i] = *v;
            }
            rows.push(row);
        }
        let refs: Vec<&[u8]> = rows.iter().map(|r| r.as_slice()).collect();
        let image = img(&refs);
        let (u, v) = nearest_line_center(&image, 8.0 / 24.0, 4.0 / 8.0, 6.0, 40.0).unwrap();
        let x = u * 24.0 - 0.5;
        let y = v * 8.0 - 0.5;
        // 最暗在 index 11（中心 11.5）
        assert!((x - 11.0).abs() < 0.6, "x={x}");
        assert!((y - 4.0).abs() < 1.0, "y={y}");
    }

    #[test]
    fn subpixel_edge_lands_between_pixels() {
        // 左黑右白，边界在 x=12
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for _ in 0..8 {
            let mut row = vec![255u8; 24];
            for px in row.iter_mut().take(12) {
                *px = 0;
            }
            rows.push(row);
        }
        let refs: Vec<&[u8]> = rows.iter().map(|r| r.as_slice()).collect();
        let image = img(&refs);
        // 光标在暗区靠边处
        let (u, _) = nearest_line_center(&image, 10.0 / 24.0, 0.5, 6.0, 40.0).unwrap();
        let x = u * 24.0 - 0.5;
        // 第 11 列中心 11，第 12 列中心 12，50% 交叉在 11.5
        assert!((x - 11.5).abs() <= 0.6, "x={x}");
    }

    #[test]
    fn returns_none_on_flat_paper() {
        let image = egui::ColorImage::filled([16, 16], egui::Color32::WHITE);
        assert!(nearest_line_center(&image, 0.5, 0.5, 4.0, 40.0).is_none());
    }

    #[test]
    fn respects_the_search_radius() {
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for _ in 0..10 {
            let mut row = vec![255u8; 40];
            row[30] = 0;
            rows.push(row);
        }
        let refs: Vec<&[u8]> = rows.iter().map(|r| r.as_slice()).collect();
        let image = img(&refs);
        // 光标在左边远处，半径 3px 够不到 30 列
        assert!(nearest_line_center(&image, 5.0 / 40.0, 0.5, 3.0, 40.0).is_none());
        let (u, _) = nearest_line_center(&image, 25.0 / 40.0, 0.5, 8.0, 40.0).unwrap();
        let x = u * 40.0 - 0.5;
        assert!((x - 30.0).abs() < 0.6, "x={x}");
    }

    #[test]
    fn snaps_onto_a_diagonal_line() {
        // 45° 细线：像素 (x, x)
        let n = 24;
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for y in 0..n {
            let mut row = vec![255u8; n];
            row[y] = 0;
            rows.push(row);
        }
        let refs: Vec<&[u8]> = rows.iter().map(|r| r.as_slice()).collect();
        let image = img(&refs);
        let (u, v) = nearest_line_center(&image, 12.6 / n as f32, 12.1 / n as f32, 6.0, 40.0).unwrap();
        let (x, y) = (u * n as f32 - 0.5, v * n as f32 - 0.5);
        assert!((x - y).abs() < 1.0, "应落在对角线上：({x}, {y})");
        assert!((x - 12.0).abs() < 2.0, "x={x}");
    }

    #[test]
    fn tiny_images_do_not_panic() {
        for size in [[1, 1], [2, 2], [3, 1]] {
            let image = egui::ColorImage::filled(size, egui::Color32::WHITE);
            assert!(nearest_line_center(&image, 0.5, 0.5, 4.0, 40.0).is_none());
        }
    }
}
