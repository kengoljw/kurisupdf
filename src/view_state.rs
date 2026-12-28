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

    /// 从 PdfApp 旧字段快照（迁移期双写用）。
    pub fn snapshot(
        scale: f32,
        offset: egui::Vec2,
        scroll_y: f32,
        page_index: usize,
        continuous_mode: bool,
        rotation: u16,
        last_viewport: egui::Rect,
        zoom_at: Option<std::time::Instant>,
    ) -> Self {
        Self { scale, offset, scroll_y, page_index, continuous_mode, rotation, last_viewport, zoom_at }
    }
}
