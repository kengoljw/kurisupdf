//! 视口状态：一份文档可有多个视口（分屏/多视图），各自独立 scale/offset/scroll/page。
//! PdfApp 持有 `views: Vec<ViewState>`，`views[0]` 与旧平铺字段（self.scale 等）双写同步，
//! 迁移期保证单视口行为零变化；views[1..] 目前只渲染不交互。

use eframe::egui;

#[derive(Clone)]
pub(crate) struct ViewState {
    pub scale: f32,
    pub offset: egui::Vec2,
    pub scroll_y: f32,
    pub page_index: usize,
    pub continuous_mode: bool,
    pub rotation: u16,
    pub last_viewport: egui::Rect,
    pub zoom_at: Option<std::time::Instant>,
}

impl ViewState {
    pub fn new() -> Self {
        Self {
            scale: 1.0,
            offset: egui::Vec2::ZERO,
            scroll_y: 0.0,
            page_index: 0,
            continuous_mode: false,
            rotation: 0,
            last_viewport: egui::Rect::NOTHING,
            zoom_at: None,
        }
    }
}

/// 把一个矩形按等宽切成 n 个视口（目前 n=1 或 2：左右分屏）。
pub fn view_rects(total: egui::Rect, n: usize) -> Vec<egui::Rect> {
    let n = n.max(1);
    if n == 1 {
        return vec![total];
    }
    let w = total.width() / n as f32;
    (0..n)
        .map(|i| {
            let l = total.min.x + w * i as f32;
            let r = if i + 1 == n { total.max.x } else { l + w };
            egui::Rect::from_min_max(egui::pos2(l, total.min.y), egui::pos2(r, total.max.y))
        })
        .collect()
}

/// 指针落在哪个视口就把哪个设为活动视口；不在任何视口时保持原值。
pub fn hovered_view(active: usize, rects: &[egui::Rect], hover: Option<egui::Pos2>) -> usize {
    if rects.len() > 1 {
        if let Some(p) = hover {
            if let Some(i) = rects.iter().position(|r| r.contains(p)) {
                return i;
            }
        }
    }
    active
}
