//! 12.1 两版图纸对比：A/B 两份 PDF 同一页在独立窗口里对比。
//!
//! 对比渲染全部在后台线程里做（加载/渲染各自持 `pdfguard` 锁，逐页释放），
//! 主线程只负责显示已有纹理和拖分割线；慢机（T450）上翻页/切文件也不会卡 UI。

use crate::PdfApp;
use eframe::egui;
use kurisupdf::pdfguard;
use pdfium_render::prelude::{PdfRenderConfig, Pdfium};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// 对比渲染的目标宽度（同一宽度下 A/B 才能逐像素对齐；太高慢机上太慢）。
const TARGET_W: i32 = 1200;

/// 判定"像素有变化"的通道差阈值（0..255）。太低会把抗锯齿抖动全标红。
const DIFF_THRESHOLD: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompareMode {
    /// 左右分屏：左边 A（旧版），右边 B（新版），中间可拖分割线
    Split,
    /// 同一位置 A 半透明叠在 B 上
    Overlay,
    /// 只看差异：变化的像素标红，其余淡化
    Diff,
}

impl CompareMode {
    fn label(self) -> &'static str {
        match self {
            CompareMode::Split => "左右分屏",
            CompareMode::Overlay => "半透明叠加",
            CompareMode::Diff => "差异高亮",
        }
    }
}

pub(crate) struct CompareState {
    pub(crate) a: Option<PathBuf>,
    pub(crate) b: Option<PathBuf>,
    page: usize,
    page_count: usize,
    mode: CompareMode,
    /// 分屏线位置（0..1，占显示区宽度比例）
    split: f32,
    /// 叠加时 A 的不透明度 0..255
    overlay_alpha: u8,
    tex_a: Option<egui::TextureHandle>,
    tex_b: Option<egui::TextureHandle>,
    diff_tex: Option<egui::TextureHandle>,
    rx: Option<mpsc::Receiver<CompareResult>>,
    req_id: u64,
    loading: bool,
    error: Option<String>,
    note: Option<String>,
}

impl CompareState {
    pub(crate) fn new(a: Option<PathBuf>) -> Self {
        Self {
            a,
            b: None,
            page: 0,
            page_count: 1,
            mode: CompareMode::Split,
            split: 0.5,
            overlay_alpha: 140,
            tex_a: None,
            tex_b: None,
            diff_tex: None,
            rx: None,
            req_id: 0,
            loading: false,
            error: None,
            note: None,
        }
    }

    fn request(&mut self, pdfium: Option<&'static Pdfium>, ctx: &egui::Context) {
        self.req_id = self.req_id.wrapping_add(1);
        let id = self.req_id;
        self.tex_a = None;
        self.tex_b = None;
        self.diff_tex = None;
        self.error = None;
        self.note = None;
        let (Some(a), Some(b)) = (self.a.clone(), self.b.clone()) else {
            self.loading = false;
            return;
        };
        let Some(pdfium) = pdfium else {
            self.loading = false;
            self.error = Some("PDFium 未加载，无法对比".to_owned());
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.loading = true;
        let page = self.page;
        std::thread::Builder::new()
            .name("compare-render".into())
            .spawn(move || {
                let res = run_compare(pdfium, &a, &b, page, id);
                let _ = tx.send(res);
            })
            .ok();
        ctx.request_repaint();
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let state = match self.rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(res)) => Some(Ok(res)),
            Some(Err(mpsc::TryRecvError::Empty)) => None,
            Some(Err(mpsc::TryRecvError::Disconnected)) => Some(Err(())),
            None => None,
        };
        match state {
            Some(Ok(res)) => {
                if res.id != self.req_id {
                    return;
                }
                self.rx = None;
                self.loading = false;
                if let Some(e) = res.error {
                    self.error = Some(e);
                    return;
                }
                self.page_count = res.page_count.max(1);
                self.note = res.note;
                self.tex_a = res.a.map(|img| {
                    ctx.load_texture("compare-a", img, egui::TextureOptions::LINEAR)
                });
                self.tex_b = res.b.map(|img| {
                    ctx.load_texture("compare-b", img, egui::TextureOptions::LINEAR)
                });
                self.diff_tex = res.diff.map(|img| {
                    ctx.load_texture("compare-diff", img, egui::TextureOptions::LINEAR)
                });
            }
            Some(Err(())) => {
                self.rx = None;
                self.loading = false;
                self.error = Some("对比线程意外退出".to_owned());
            }
            None => {
                if self.loading {
                    ctx.request_repaint_after(std::time::Duration::from_millis(120));
                }
            }
        }
    }
}

struct CompareResult {
    id: u64,
    a: Option<egui::ColorImage>,
    b: Option<egui::ColorImage>,
    diff: Option<egui::ColorImage>,
    page_count: usize,
    note: Option<String>,
    error: Option<String>,
}

fn run_compare(pdfium: &'static Pdfium, a: &Path, b: &Path, page: usize, id: u64) -> CompareResult {
    let mut note: Vec<String> = Vec::new();
    let ra = render_page(pdfium, a, page);
    let rb = render_page(pdfium, b, page);
    let page_count = match (&ra, &rb) {
        (Ok((_, na)), Ok((_, nb))) => {
            if na != nb {
                note.push(format!("A 共 {na} 页，B 共 {nb} 页"));
            }
            (*na).min(*nb).max(1)
        }
        (Ok((_, na)), Err(_)) => *na,
        (Err(_), Ok((_, nb))) => *nb,
        (Err(_), Err(_)) => 1,
    };
    let (img_a, img_b) = match (ra, rb) {
        (Ok((a, _)), Ok((b, _))) => (a, b),
        (Err(ea), Err(eb)) => {
            return CompareResult {
                id,
                a: None,
                b: None,
                diff: None,
                page_count,
                note: None,
                error: Some(format!("A：{ea}；B：{eb}")),
            }
        }
        (Ok((a, _)), Err(eb)) => {
            return CompareResult {
                id,
                a: Some(a),
                b: None,
                diff: None,
                page_count,
                note: None,
                error: Some(format!("B（{}）：{eb}", b.display())),
            }
        }
        (Err(ea), Ok((b, _))) => {
            return CompareResult {
                id,
                a: None,
                b: Some(b),
                diff: None,
                page_count,
                note: None,
                error: Some(format!("A（{}）：{ea}", a.display())),
            }
        }
    };
    let (diff, changed) = diff_images(&img_a, &img_b, DIFF_THRESHOLD);
    if img_a.resolution() != img_b.resolution() {
        note.push("两版页面尺寸不一致，差异按左上对齐比较".to_owned());
    }
    if changed == 0 {
        note.push("两版这一页没有明显像素差异".to_owned());
    } else {
        note.push(format!("{} 个像素不同", changed));
    }
    CompareResult {
        id,
        a: Some(img_a),
        b: Some(img_b),
        diff: Some(diff),
        page_count,
        note: (!note.is_empty()).then(|| note.join("；")),
        error: None,
    }
}

fn render_page(
    pdfium: &'static Pdfium,
    path: &Path,
    page: usize,
) -> Result<(egui::ColorImage, usize), String> {
    // 后台对比让路：用户正在翻页/区域渲染就让一让（最多等几秒，别永远卡住）
    for _ in 0..200 {
        if pdfguard::background_allowed(400) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    // 打开文档持锁一次；渲染这一页再持锁一次，渲完立刻放锁
    let doc = {
        let _guard = pdfguard::lock();
        pdfium
            .load_pdf_from_file(path, None)
            .map_err(|e| format!("打不开：{e}"))?
    };
    let n = {
        let _guard = pdfguard::lock();
        doc.pages().len() as usize
    };
    if page >= n {
        let _guard = pdfguard::lock();
        drop(doc);
        return Err(format!("第 {} 页不存在（共 {n} 页）", page + 1));
    }
    let rgba = {
        let _guard = pdfguard::lock();
        let p = doc
            .pages()
            .get(page as i32)
            .map_err(|e| format!("取页失败：{e}"))?;
        let cfg = PdfRenderConfig::new().set_target_width(TARGET_W);
        p.render_with_config(&cfg)
            .ok()
            .and_then(|b| b.as_image().ok())
            .map(|img| img.to_rgba8())
            .ok_or_else(|| "渲染失败".to_owned())?
    };
    {
        let _guard = pdfguard::lock();
        drop(doc);
    }
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let mut pixels = Vec::with_capacity(w * h);
    for p in rgba.pixels() {
        pixels.push(egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]));
    }
    Ok((egui::ColorImage::new([w, h], pixels), n))
}

/// 逐像素比较（按左上角对齐，取两张图的重叠范围）。返回（差异图，变化像素数）。
///
/// 差异图：明显不同的像素标红，其余按 B 的灰度淡化显示，方便一眼找出改动位置。
pub(crate) fn diff_images(
    a: &egui::ColorImage,
    b: &egui::ColorImage,
    threshold: i32,
) -> (egui::ColorImage, usize) {
    let (wa, ha) = (a.resolution()[0], a.resolution()[1]);
    let (wb, hb) = (b.resolution()[0], b.resolution()[1]);
    let w = wa.min(wb);
    let h = ha.min(hb);
    let mut out = Vec::with_capacity(w * h);
    let mut changed = 0usize;
    for y in 0..h {
        for x in 0..w {
            let pa = a.pixels()[y * wa + x];
            let pb = b.pixels()[y * wb + x];
            let d = (pa.r() as i32 - pb.r() as i32)
                .abs()
                .max((pa.g() as i32 - pb.g() as i32).abs())
                .max((pa.b() as i32 - pb.b() as i32).abs());
            if d > threshold {
                changed += 1;
                out.push(egui::Color32::from_rgb(230, 40, 40));
            } else {
                let l = ((pb.r() as u32 * 3 + pb.g() as u32 * 6 + pb.b() as u32) / 10) as u8;
                // 未变化的压到很淡的灰：改动的红块就跳出来了
                let g = 225u8.saturating_add(l / 8).min(255);
                out.push(egui::Color32::from_rgb(g, g, g));
            }
        }
    }
    (egui::ColorImage::new([w, h], out), changed)
}

impl PdfApp {
    /// 「两版图纸对比」窗口。
    pub(crate) fn compare_window(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.compare.take() else {
            return;
        };
        st.poll(ctx);
        let mut open = true;
        let mut changed = false;
        egui::Window::new("两版图纸对比")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_pos(egui::pos2(160.0, 110.0))
            .default_size(egui::vec2(900.0, 700.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("旧版 A").strong());
                    let a_name = st
                        .a
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "（未选择）".to_owned());
                    if ui.button(a_name).on_hover_text("选择旧版 PDF（A）").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .set_title("选择旧版图纸（A）")
                            .add_filter("PDF 文档", &["pdf"])
                            .pick_file()
                        {
                            st.a = Some(p);
                            st.page = 0;
                            st.page_count = 1;
                            changed = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("新版 B").strong());
                    let b_name = st
                        .b
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "（未选择）".to_owned());
                    if ui.button(b_name).on_hover_text("选择新版 PDF（B）").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .set_title("选择新版图纸（B）")
                            .add_filter("PDF 文档", &["pdf"])
                            .pick_file()
                        {
                            st.b = Some(p);
                            st.page = 0;
                            st.page_count = 1;
                            changed = true;
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    for m in [CompareMode::Split, CompareMode::Overlay, CompareMode::Diff] {
                        if ui.selectable_label(st.mode == m, m.label()).clicked() {
                            st.mode = m;
                        }
                    }
                    if st.mode == CompareMode::Overlay {
                        ui.label("不透明度");
                        ui.add(
                            egui::Slider::new(&mut st.overlay_alpha, 20..=240)
                                .show_value(false),
                        )
                        .on_hover_text("A 版叠在 B 版上的不透明度");
                    }
                    ui.separator();
                    let max_page = st.page_count.max(1);
                    if ui
                        .add_enabled(st.page > 0, egui::Button::new("◀ 上一页"))
                        .clicked()
                    {
                        st.page -= 1;
                        changed = true;
                    }
                    ui.label(format!("第 {} / {} 页", st.page + 1, max_page));
                    if ui
                        .add_enabled(st.page + 1 < max_page, egui::Button::new("下一页 ▶"))
                        .clicked()
                    {
                        st.page += 1;
                        changed = true;
                    }
                    if st.loading {
                        ui.label(egui::RichText::new("正在对比…").small().weak());
                    }
                });
                if let Some(e) = &st.error {
                    ui.label(egui::RichText::new(e).color(egui::Color32::from_rgb(200, 60, 40)));
                }
                if let Some(n) = &st.note {
                    ui.label(egui::RichText::new(n).small().weak());
                }
                ui.separator();
                let avail = ui.available_rect_before_wrap();
                let (resp, painter) =
                    ui.allocate_painter(egui::vec2(avail.width().max(200.0), avail.height().max(200.0)), egui::Sense::click_and_drag());
                let canvas = resp.rect;
                painter.rect_filled(canvas, 0.0, egui::Color32::from_gray(46));
                // 以 B（或 A）的纹理尺寸为基准等比放进窗口
                let base_res = st
                    .tex_b
                    .as_ref()
                    .or(st.tex_a.as_ref())
                    .map(|t| t.resolution())
                    .or(st.diff_tex.as_ref().map(|t| t.resolution()));
                let Some([iw, ih]) = base_res else {
                    if !st.loading && st.error.is_none() {
                        painter.text(
                            canvas.center(),
                            egui::Align2::CENTER_CENTER,
                            "选好 A、B 两份 PDF 后开始对比",
                            egui::FontId::proportional(14.0),
                            egui::Color32::from_gray(170),
                        );
                    }
                    return;
                };
                let (iw, ih) = (iw.max(1) as f32, ih.max(1) as f32);
                let scale = (canvas.width() / iw).min(canvas.height() / ih);
                let draw = egui::Rect::from_center_size(canvas.center(), egui::vec2(iw * scale, ih * scale));
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                match st.mode {
                    CompareMode::Split => {
                        // 拖分割线：按住左右拖，或者直接点在画面里换位置
                        if (resp.dragged() || resp.clicked())
                            && !changed
                            && st.tex_a.is_some()
                            && st.tex_b.is_some()
                        {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                st.split = ((pos.x - draw.left()) / draw.width().max(1.0))
                                    .clamp(0.0, 1.0);
                            }
                        }
                        if let Some(tb) = &st.tex_b {
                            painter.image(tb.id(), draw, uv, egui::Color32::WHITE);
                        }
                        let sx = draw.left() + st.split * draw.width();
                        let left_clip = egui::Rect::from_min_max(
                            draw.min,
                            egui::pos2(sx.min(draw.right()), draw.max.y),
                        )
                        .intersect(canvas);
                        if let Some(ta) = &st.tex_a {
                            let p_left = painter.with_clip_rect(left_clip);
                            p_left.image(ta.id(), draw, uv, egui::Color32::WHITE);
                        }
                        let accent = egui::Color32::from_rgb(240, 160, 40);
                        painter.line_segment(
                            [egui::pos2(sx, draw.top()), egui::pos2(sx, draw.bottom())],
                            egui::Stroke::new(2.0, accent),
                        );
                        painter.circle_filled(egui::pos2(sx, canvas.center().y), 5.0, accent);
                        painter.text(
                            draw.left_top() + egui::vec2(8.0, 8.0),
                            egui::Align2::LEFT_TOP,
                            "A",
                            egui::FontId::proportional(13.0),
                            accent,
                        );
                        painter.text(
                            draw.right_top() + egui::vec2(-8.0, 8.0),
                            egui::Align2::RIGHT_TOP,
                            "B",
                            egui::FontId::proportional(13.0),
                            accent,
                        );
                    }
                    CompareMode::Overlay => {
                        if let Some(tb) = &st.tex_b {
                            painter.image(tb.id(), draw, uv, egui::Color32::WHITE);
                        }
                        if let Some(ta) = &st.tex_a {
                            let tint = egui::Color32::from_white_alpha(st.overlay_alpha);
                            painter.image(ta.id(), draw, uv, tint);
                        }
                    }
                    CompareMode::Diff => {
                        if let Some(td) = &st.diff_tex {
                            painter.image(td.id(), draw, uv, egui::Color32::WHITE);
                        }
                    }
                }
            });
        if changed && st.a.is_some() && st.b.is_some() {
            let pdfium = self.pdfium;
            st.request(pdfium, ctx);
        }
        if open {
            self.compare = Some(st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_marks_only_changed_pixels() {
        let a = egui::ColorImage::filled([4, 4], egui::Color32::WHITE);
        let mut b = a.clone();
        b.pixels_mut()[5] = egui::Color32::BLACK;
        let (img, changed) = diff_images(&a, &b, DIFF_THRESHOLD);
        assert_eq!(img.resolution(), [4, 4]);
        assert_eq!(changed, 1, "只有一个像素变了");
        assert!(img.pixels()[5].r() > 200 && img.pixels()[5].g() < 80, "变化的像素要标红");
        assert!(img.pixels()[0].r() > 200 && img.pixels()[0].g() > 200, "没变的保持淡灰");
        // 完全相同：0 处变化
        let (_, same) = diff_images(&a, &a, DIFF_THRESHOLD);
        assert_eq!(same, 0);
    }

    #[test]
    fn diff_handles_different_sizes_by_overlap() {
        let a = egui::ColorImage::filled([4, 4], egui::Color32::WHITE);
        let b = egui::ColorImage::filled([2, 3], egui::Color32::BLACK);
        let (img, changed) = diff_images(&a, &b, DIFF_THRESHOLD);
        assert_eq!(img.resolution(), [2, 3], "只比重叠范围");
        assert_eq!(changed, 6);
    }
}
