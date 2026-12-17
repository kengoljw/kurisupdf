//! 连续模式的页面布局计算（纯函数，便于测试与复用）。

/// 每页顶部相对文档顶部的 y 偏移（像素）；`dims` 为 PDF 点，`gap` 为像素。
pub fn page_tops(dims: &[(f32, f32)], scale: f32, gap: f32) -> Vec<f32> {
    let mut tops = Vec::with_capacity(dims.len());
    let mut y = 0.0;
    for (_, h) in dims {
        tops.push(y);
        y += h * scale + gap;
    }
    tops
}

/// 连续模式文档总高度（像素），不含末尾多余间距。
pub fn doc_height(dims: &[(f32, f32)], scale: f32, gap: f32) -> f32 {
    if dims.is_empty() {
        return 0.0;
    }
    let sum: f32 = dims.iter().map(|(_, h)| h * scale + gap).sum();
    (sum - gap).max(0.0)
}

/// 返回与滚动视口 `[scroll_y, scroll_y + viewport_h]` 相交的页索引。
pub fn visible_pages(
    dims: &[(f32, f32)],
    scale: f32,
    gap: f32,
    scroll_y: f32,
    viewport_h: f32,
) -> Vec<usize> {
    let tops = page_tops(dims, scale, gap);
    let min_y = scroll_y;
    let max_y = scroll_y + viewport_h;

    dims.iter()
        .enumerate()
        .filter_map(|(i, (_, h))| {
            let top = tops[i];
            let bottom = top + h * scale;
            if bottom < min_y || top > max_y {
                None
            } else {
                Some(i)
            }
        })
        .collect()
}

/// 给定滚动位置，返回视口顶部附近（`probe_ratio` 处）所在的页索引。
pub fn page_at_scroll(
    dims: &[(f32, f32)],
    scale: f32,
    gap: f32,
    scroll_y: f32,
    viewport_h: f32,
    probe_ratio: f32,
) -> usize {
    if dims.is_empty() {
        return 0;
    }
    let tops = page_tops(dims, scale, gap);
    let probe = scroll_y + viewport_h * probe_ratio;
    let mut best = 0;
    for (i, top) in tops.iter().enumerate() {
        if *top <= probe {
            best = i;
        } else {
            break;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dims3() -> Vec<(f32, f32)> {
        vec![(100.0, 100.0), (100.0, 200.0), (100.0, 50.0)]
    }

    #[test]
    fn tops_are_cumulative() {
        let tops = page_tops(&dims3(), 1.0, 10.0);
        assert_eq!(tops, vec![0.0, 110.0, 320.0]);
    }

    #[test]
    fn total_height_excludes_trailing_gap() {
        assert!((doc_height(&dims3(), 1.0, 10.0) - 370.0).abs() < 1e-3);
    }

    #[test]
    fn height_scales_with_zoom() {
        assert!((doc_height(&dims3(), 2.0, 10.0) - 720.0).abs() < 1e-3);
    }

    #[test]
    fn visible_pages_at_top() {
        let vis = visible_pages(&dims3(), 1.0, 10.0, 0.0, 120.0);
        assert_eq!(vis, vec![0, 1]);
    }

    #[test]
    fn visible_pages_middle() {
        let vis = visible_pages(&dims3(), 1.0, 10.0, 105.0, 10.0);
        assert_eq!(vis, vec![1]);
    }

    #[test]
    fn visible_pages_bottom() {
        let vis = visible_pages(&dims3(), 1.0, 10.0, 315.0, 50.0);
        assert_eq!(vis, vec![2]);
    }

    #[test]
    fn empty_doc_is_safe() {
        assert_eq!(doc_height(&[], 1.0, 10.0), 0.0);
        assert!(page_tops(&[], 1.0, 10.0).is_empty());
        assert!(visible_pages(&[], 1.0, 10.0, 0.0, 100.0).is_empty());
        assert_eq!(page_at_scroll(&[], 1.0, 10.0, 0.0, 100.0, 0.4), 0);
    }

    #[test]
    fn page_at_scroll_probe() {
        assert_eq!(page_at_scroll(&dims3(), 1.0, 10.0, 0.0, 100.0, 0.4), 0);
        assert_eq!(page_at_scroll(&dims3(), 1.0, 10.0, 200.0, 100.0, 0.4), 1);
    }
}
