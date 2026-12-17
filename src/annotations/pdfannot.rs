use super::*;

/// 绕中心点旋转一个点（PDF 坐标，角度为弧度，y 轴向下 → 正角即视觉顺时针）。
pub fn rotate_pt(p: Pt, c: Pt, ang: f32) -> Pt {
    if ang == 0.0 {
        return p;
    }
    let (s, co) = ang.sin_cos();
    let dx = p.x - c.x;
    let dy = p.y - c.y;
    Pt::new(c.x + dx * co - dy * s, c.y + dx * s + dy * co)
}

/// 自动编号：算出每条文字/标签的序号（供界面和写回共用）。
///
/// 编号不存进标注，每次按当前设置算——删一条、拖一条，号自己接上。
pub fn seq_numbers_for(
    items: &[Annotation],
    seq: &SeqConfig,
) -> std::collections::HashMap<u64, u32> {
    let mut out = std::collections::HashMap::new();
    if !seq.enabled {
        return out;
    }
    let mut list: Vec<&Annotation> = items
        .iter()
        .filter(|a| a.visible && a.style.seq && a.shape.is_text())
        .collect();
    match seq.order {
        // 按图上位置：先上后下、先左后右（PDF 的 y 向上，所以"上面"是 y 大的）
        SeqOrder::Position => list.sort_by(|a, b| {
            if a.page != b.page {
                return a.page.cmp(&b.page);
            }
            let ka = seq_pos(a);
            let kb = seq_pos(b);
            kb.1.total_cmp(&ka.1).then(ka.0.total_cmp(&kb.0))
        }),
        SeqOrder::Created => list.sort_by(|a, b| {
            if a.page != b.page {
                return a.page.cmp(&b.page);
            }
            a.id.cmp(&b.id)
        }),
    }
    for (i, a) in list.iter().enumerate() {
        out.insert(a.id, seq.start.saturating_add(i as u32));
    }
    out
}

/// 这一条带序号的实际文字。
pub fn seq_text(
    a: &Annotation,
    seq: &SeqConfig,
    nums: &std::collections::HashMap<u64, u32>,
) -> String {
    let raw = a.shape.text().cloned().unwrap_or_default();
    match nums.get(&a.id) {
        Some(n) => format!("{}{}", seq.format.render(*n), raw),
        None => raw,
    }
}

/// 自动编号排序用的位置：优先用文字框的左上角，其它形状用包围盒中心。
pub(super) fn seq_pos(a: &Annotation) -> (f32, f32) {
    match &a.shape {
        Shape::Label { pos, .. } | Shape::Text { pos, .. } => (pos.x, pos.y),
        other => {
            let (min, max) = other.bounds();
            ((min.x + max.x) * 0.5, (min.y + max.y) * 0.5)
        }
    }
}

pub(super) fn shape_hit(shape: &Shape, font_size: f32, pt: Pt, tol: f32) -> bool {
    // 文字/标签：按估算的文字框命中（整块可点，否则几乎选不中）
    if let Some((a, b)) = shape.text_box(font_size) {
        let (min_x, max_x) = (a.x.min(b.x), a.x.max(b.x));
        let (min_y, max_y) = (a.y.min(b.y), a.y.max(b.y));
        if pt.x >= min_x - tol && pt.x <= max_x + tol && pt.y >= min_y - tol && pt.y <= max_y + tol
        {
            return true;
        }
    }
    match shape {
        Shape::Polyline { .. } => (0..shape.edge_count())
            .any(|i| shape.dist_to_edge(i, pt).map(|d| d <= tol).unwrap_or(false)),
        Shape::Polygon { points, .. } => {
            (0..shape.edge_count())
                .any(|i| shape.dist_to_edge(i, pt).map(|d| d <= tol).unwrap_or(false))
                || point_in_polygon(points, pt)
        }
        Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge } => {
            // 对弧线采样后判断到折线的最近距离
            Shape::sample_arc(*a, *b, *bulge)
                .windows(2)
                .any(|w| dist_point_segment(w[0], w[1], pt) <= tol)
        }
        Shape::Freehand { points } => points
            .windows(2)
            .any(|w| dist_point_segment(w[0], w[1], pt) <= tol),
        Shape::Angle { a, b, c } => {
            dist_point_segment(*a, *b, pt) <= tol || dist_point_segment(*b, *c, pt) <= tol
        }
        Shape::Radius { center, on } => {
            dist_point_segment(*center, *on, pt) <= tol || pt.dist(center) <= tol
        }
        Shape::Coord { p } => pt.dist(p) <= tol.max(4.0),
        _ => {
            let (min, max) = shape.bounds();
            pt.x >= min.x - tol && pt.x <= max.x + tol && pt.y >= min.y - tol && pt.y <= max.y + tol
        }
    }
}

/// 粗略估算文字的宽高（PDF 点）。中日韩字符按 1 个字号宽，其余按 0.6。
pub(super) fn text_extent(text: &str, font_size: f32) -> (f32, f32) {
    let mut w: f32 = 0.0;
    let mut lines = 1.0f32;
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            lines += 1.0;
        }
        let lw: f32 = line
            .chars()
            .map(|c| {
                if (c as u32) > 0x2E80 {
                    font_size
                } else {
                    font_size * 0.6
                }
            })
            .sum();
        w = w.max(lw);
    }
    (w.max(font_size * 0.5), lines * font_size * 1.25)
}

/// 射线法判断点是否在多边形内部（用顶点，忽略弧线）。
fn point_in_polygon(points: &[Pt], p: Pt) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    let n = points.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (points[i].x, points[i].y);
        let (xj, yj) = (points[j].x, points[j].y);
        if ((yi > p.y) != (yj > p.y))
            && (p.x < (xj - xi) * (p.y - yi) / (yj - yi) + xi)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// 把一个 PDF 标注转换为内部模型。
/// PDF 自带标注的显示方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfAnnotKind {
    /// 不叠加显示（链接、表单、弹出框、图章、墨迹等）
    Skip,
    /// 画成矩形框
    Rect,
    /// 画成半透明色块（高亮/下划线/删除线/波浪线）
    Markup,
    /// 画成文字
    Text,
}

/// 决定某类 PDF 标注怎么显示。
///
/// 只显示页面上本来就能看到的标记；链接、表单控件之类的不是可见内容，
/// 一旦按矩形画出来，整页目录全是黑框，页面就没法看了。
pub fn classify_pdf_annot(t: PdfPageAnnotationType) -> PdfAnnotKind {
    match t {
        PdfPageAnnotationType::Square | PdfPageAnnotationType::Circle => PdfAnnotKind::Rect,
        PdfPageAnnotationType::Highlight
        | PdfPageAnnotationType::Underline
        | PdfPageAnnotationType::Squiggly
        | PdfPageAnnotationType::Strikeout => PdfAnnotKind::Markup,
        PdfPageAnnotationType::Text | PdfPageAnnotationType::FreeText => PdfAnnotKind::Text,
        _ => PdfAnnotKind::Skip,
    }
}

/// 读注释颜色，绕开 pdfium-render 0.9.6 的坏兜底。
///
/// `PdfPageAnnotation::stroke_color()/fill_color()` 在 `FPDFAnnot_GetColor()` 失败时
/// （有 /AP 外观流的标注就会失败），会把 **注释句柄强转成 FPDF_PAGEOBJECT** 再调
/// `FPDFPageObj_GetStrokeColor()`。注释对象和页面对象内存布局不同，pdfium 会把
/// `[annot+0x18]` 当颜色状态指针读 —— 那是个无关字段，非空时读 `+0x14` 就崩
/// （`pdfium.dll+0x20843`，退出码 0xC000041D）。见 ROOTCAUSE-annot-color-typeconfusion.md。
///
/// 所以：有外观对象时从**真正的页面对象**读颜色；没有外观流时 `FPDFAnnot_GetColor()`
/// 必然成功，这时才走 `stroke_color()/fill_color()`。
fn pdf_annot_color(annot: &PdfPageAnnotation<'_>) -> Option<[u8; 3]> {
    use pdfium_render::prelude::{
        PdfPageAnnotationCommon, PdfPageObjectCommon, PdfPageObjectsCommon,
    };
    if let Ok(obj) = annot.objects().first() {
        let c = obj.stroke_color().or_else(|_| obj.fill_color()).ok()?;
        return Some([c.red(), c.green(), c.blue()]);
    }
    let c = annot
        .stroke_color()
        .or_else(|_| annot.fill_color())
        .ok()?;
    Some([c.red(), c.green(), c.blue()])
}

/// 一条 PDF 标注的样式/几何（直接从对象字典读）。
///
/// **为什么自己读**：
/// - PDFium 的 `FPDFAnnot_GetColor` 对"带外观流"的标注（高亮、FreeText、Polygon
///   几乎都有 AP）直接返回失败，官方说让你去解析外观流；pdfium-render 的回退
///   更糟——把标注句柄当页面对象取颜色，读出来是黑色。用户看到"高亮全变灰"。
/// - Polygon / PolyLine / Ink 的顶点在 pdfium-render 里没有方便的高层接口，
///   结果就是复杂形状只剩一个外框。
///
/// `/C`、`/IC`、`/Vertices`、`/InkList`、`/BS`、`/CA`、`/Rect` 都在对象字典里，
/// 一次 lopdf 解析全拿到；没有对应信息时再回退到 pdfium。
#[derive(Clone, Debug, Default)]
pub struct PdfAnnotInfo {
    /// /C 描边色
    pub stroke: Option<[u8; 3]>,
    /// /IC 内填色
    pub fill: Option<[u8; 3]>,
    /// /BS /W 线宽（点）
    pub width: Option<f32>,
    /// /CA 不透明度 0..1
    pub opacity: Option<f32>,
    /// /Rect [左, 下, 右, 上]
    pub rect: Option<[f32; 4]>,
    /// /Vertices（Polygon / PolyLine）
    pub verts: Vec<(f32, f32)>,
    /// /InkList（Ink，可能多笔）
    pub ink: Vec<Vec<(f32, f32)>>,
    /// 外观流用 /BM /Multiply 绘制（建筑图上的色块几乎都这样：
    /// 颜色乘到底图上，底图线条仍然透出来，而不是把线条盖住）
    pub multiply: bool,
    /// 外观流里的 /ca、/CA（0..1）
    pub ap_alpha: Option<f32>,
    /// /L 直线端点 [x1,y1,x2,y2]（Line 标注）
    pub line: Option<[f32; 4]>,
}

fn num(o: &lopdf::Object) -> Option<f32> {
    o.as_float()
        .ok()
        .or_else(|| o.as_i64().ok().map(|n| n as f32))
}

fn color3(o: &lopdf::Object) -> Option<[u8; 3]> {
    let arr = o.as_array().ok()?;
    if arr.len() < 3 {
        return None;
    }
    let mut v = [0u8; 3];
    for (i, item) in v.iter_mut().enumerate() {
        let f = num(&arr[i])?;
        *item = (f.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Some(v)
}

fn points_of(o: &lopdf::Object) -> Vec<(f32, f32)> {
    let Ok(arr) = o.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len() / 2);
    let mut i = 0;
    while i + 1 < arr.len() {
        if let (Some(x), Some(y)) = (num(&arr[i]), num(&arr[i + 1])) {
            out.push((x, y));
        }
        i += 2;
    }
    out
}

/// 顺着 /AP → /N → /Resources → /ExtGState 找混合模式和不透明度。
/// 只认一层（这些条目的外观流都是一层 ExtGState）。
fn ap_props(doc: &lopdf::Document, dict: &lopdf::Dictionary) -> (bool, Option<f32>) {
    let resolve = |o: &lopdf::Object| -> Option<lopdf::Object> {
        match o {
            lopdf::Object::Reference(r) => doc.get_object(*r).ok().cloned(),
            other => Some(other.clone()),
        }
    };
    let mut multiply = false;
    let mut alpha: Option<f32> = None;
    let Some(ap) = dict.get(b"AP").ok().and_then(|o| resolve(o)) else {
        return (multiply, alpha);
    };
    let Some(ap_dict) = ap.as_dict().ok() else {
        return (multiply, alpha);
    };
    let Some(n) = ap_dict.get(b"N").ok().and_then(|o| resolve(o)) else {
        return (multiply, alpha);
    };
    let res = match &n {
        lopdf::Object::Stream(st) => st.dict.get(b"Resources").ok().and_then(|o| resolve(o)),
        lopdf::Object::Dictionary(d) => d.get(b"Resources").ok().and_then(|o| resolve(o)),
        _ => None,
    };
    let Some(res) = res.and_then(|o| o.as_dict().ok().cloned()) else {
        return (multiply, alpha);
    };
    let Some(gs) = res.get(b"ExtGState").ok().and_then(|o| resolve(o)) else {
        return (multiply, alpha);
    };
    let Ok(gs) = gs.as_dict() else {
        return (multiply, alpha);
    };
    for (_name, val) in gs.iter() {
        let Some(v) = resolve(val) else { continue };
        let Ok(d) = v.as_dict() else { continue };
        if let Ok(bm) = d.get(b"BM") {
            if bm.as_name().is_ok_and(|n| n == b"Multiply") {
                multiply = true;
            }
        }
        for key in [b"ca".as_slice(), b"CA".as_slice()] {
            if alpha.is_none() {
                if let Ok(o) = d.get(key) {
                    alpha = num(o);
                }
            }
        }
    }
    (multiply, alpha)
}

/// 一页的标注信息 + 这页的 /Rotate。
#[derive(Clone, Debug, Default)]
pub struct PageAnnots {
    /// /Rotate（0/90/180/270）。页面显示时会转，标注坐标也要跟着转。
    pub rotate: u16,
    pub annots: Vec<PdfAnnotInfo>,
}

/// 读整份 PDF 的标注信息，按页分组、按 /Annots 顺序。
pub fn read_annot_info(path: &std::path::Path) -> Option<Vec<PageAnnots>> {
    let doc = lopdf::Document::load(path).ok()?;
    let pages = doc.get_pages();
    let mut out = Vec::with_capacity(pages.len());
    for (_num, id) in pages {
        let mut page = PageAnnots::default();
        let mut list: Vec<PdfAnnotInfo> = Vec::new();
        if let Ok(dict) = doc.get_dictionary(id) {
            let r = dict.get(b"Rotate").ok().and_then(num).unwrap_or(0.0) as i32;
            page.rotate = (((r % 360) + 360) % 360) as u16;
            if let Ok(annots) = dict.get(b"Annots") {
                let arr: Vec<lopdf::Object> = match annots {
                    lopdf::Object::Array(a) => a.clone(),
                    lopdf::Object::Reference(r) => doc
                        .get_object(*r)
                        .ok()
                        .and_then(|o| o.as_array().ok())
                        .cloned()
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                for item in arr {
                    let d = match &item {
                        lopdf::Object::Reference(r) => doc.get_dictionary(*r).ok().cloned(),
                        lopdf::Object::Dictionary(d) => Some(d.clone()),
                        _ => None,
                    };
                    let mut info = PdfAnnotInfo::default();
                    if let Some(d) = d {
                        info.stroke = d.get(b"C").ok().and_then(color3);
                        info.fill = d.get(b"IC").ok().and_then(color3);
                        info.width = d
                            .get(b"BS")
                            .ok()
                            .and_then(|o| o.as_dict().ok())
                            .and_then(|bs| bs.get(b"W").ok())
                            .and_then(num)
                            .or_else(|| d.get(b"Border").ok().and_then(|o| o.as_array().ok()).and_then(|a| a.get(2)).and_then(num));
                        info.opacity = d.get(b"CA").ok().and_then(num);
                        info.rect = d.get(b"Rect").ok().and_then(|o| {
                            let a = o.as_array().ok()?;
                            if a.len() < 4 {
                                return None;
                            }
                            Some([num(&a[0])?, num(&a[1])?, num(&a[2])?, num(&a[3])?])
                        });
                        if let Ok(v) = d.get(b"Vertices") {
                            info.verts = points_of(v);
                        }
                        if let Ok(o) = d.get(b"InkList") {
                            if let Ok(lists) = o.as_array() {
                                info.ink = lists.iter().map(points_of).collect();
                            }
                        }
                        if let Ok(o) = d.get(b"L") {
                            if let Ok(a) = o.as_array() {
                                if a.len() >= 4 {
                                    if let (Some(x1), Some(y1), Some(x2), Some(y2)) =
                                        (num(&a[0]), num(&a[1]), num(&a[2]), num(&a[3]))
                                    {
                                        info.line = Some([x1, y1, x2, y2]);
                                    }
                                }
                            }
                        }
                        let (m, a) = ap_props(&doc, &d);
                        info.multiply = m;
                        info.ap_alpha = a;
                    }
                    list.push(info);
                }
            }
        }
        page.annots = list;
        out.push(page);
    }
    Some(out)
}

pub(super) fn convert_pdf_annotation(
    page: usize,
    annot: &PdfPageAnnotation<'_>,
    info: Option<&PdfAnnotInfo>,
    rotate: u16,
    disp_size: (f32, f32),
) -> Option<Annotation> {
    use pdfium_render::prelude::PdfPageAnnotationCommon;

    // 矩形：优先用字典里的 /Rect（和 pdfium 的一致，但少一次库调用）
    let (left, bottom, right, top) = match info.and_then(|i| i.rect) {
        Some([l, b, r, t]) => (l, b, r, t),
        None => {
            let bounds = annot.bounds().ok()?;
            (
                bounds.left().value,
                bounds.bottom().value,
                bounds.right().value,
                bounds.top().value,
            )
        }
    };

    let color = info
        .and_then(|i| i.stroke)
        .or_else(|| pdf_annot_color(annot))
        .unwrap_or([200, 60, 60]);
    let fill = info.and_then(|i| i.fill);
    let opacity = info
        .and_then(|i| i.opacity)
        .map(|o| (o.clamp(0.0, 1.0) * 255.0).round() as u8)
        .unwrap_or(255);
    let width = info.and_then(|i| i.width).unwrap_or(1.0).max(0.1);

    // 页面 /Rotate：标注字典里的坐标是**未旋转页面**的坐标，而界面用的是
    // 旋转后的显示坐标（page_dims）。不转的话，/Rotate 270 的图纸上标注
    // 会整体错位、角度也不对。显示尺寸 (dw,dh) 已知时反推未旋转尺寸。
    let (dw, dh) = if disp_size.0 > 1.0 && disp_size.1 > 1.0 {
        disp_size
    } else {
        (1.0, 1.0)
    };
    let (uw, uh) = if rotate % 180 == 0 { (dw, dh) } else { (dh, dw) };
    let map = |x: f32, y: f32| -> (f32, f32) {
        match rotate % 360 {
            90 => (y, uw - x),
            180 => (uw - x, uh - y),
            270 => (uh - y, x),
            _ => (x, y),
        }
    };
    let (l2, b2) = map(left, bottom);
    let (r2, t2) = map(right, top);
    let left = l2.min(r2);
    let right = l2.max(r2);
    let bottom = b2.min(t2);
    let top = b2.max(t2);

    let verts: Vec<Pt> = info
        .map(|i| {
            i.verts
                .iter()
                .map(|(x, y)| {
                    let (x, y) = map(*x, *y);
                    Pt::new(x, y)
                })
                .collect()
        })
        .unwrap_or_default();
    let ink: Vec<Pt> = info
        .and_then(|i| i.ink.first())
        .map(|l| {
            l.iter()
                .map(|(x, y)| {
                    let (x, y) = map(*x, *y);
                    Pt::new(x, y)
                })
                .collect()
        })
        .unwrap_or_default();

    let content = annot.contents().unwrap_or_default();

    let mut style = Style::default();
    style.stroke = color;
    style.width = width;
    style.opacity = opacity;

    let rect_shape = Shape::Rect {
        a: Pt::new(left, bottom),
        b: Pt::new(right, top),
    };

    let shape = match annot.annotation_type() {
        // 方形/圆：/IC 是内填色（不透明或按 /CA 半透明），不能只画外框
        PdfPageAnnotationType::Square => rect_shape,
        PdfPageAnnotationType::Circle => Shape::Ellipse {
            a: Pt::new(left, bottom),
            b: Pt::new(right, top),
        },
        // 多边形/折线/墨迹：按真实顶点画，别只给外框
        PdfPageAnnotationType::Polygon if verts.len() >= 3 => Shape::polygon(verts),
        PdfPageAnnotationType::Polyline if verts.len() >= 2 => Shape::polyline(verts),
        PdfPageAnnotationType::Line => {
            if let Some([x1, y1, x2, y2]) = info.and_then(|i| i.line) {
                let (ax, ay) = map(x1, y1);
                let (bx, by) = map(x2, y2);
                Shape::Line {
                    a: Pt::new(ax, ay),
                    b: Pt::new(bx, by),
                    bulge: 0.0,
                }
            } else {
                rect_shape
            }
        }
        PdfPageAnnotationType::Ink if ink.len() >= 2 => Shape::Freehand { points: ink },
        // 文本标记类：作者本意就是给文字加底色/下划线，用半透明色块近似
        PdfPageAnnotationType::Highlight
        | PdfPageAnnotationType::Underline
        | PdfPageAnnotationType::Squiggly
        | PdfPageAnnotationType::Strikeout => {
            // 高亮在 PDF 里是"黄色 + 正片叠底"：黄色盖在白底还是黄，盖在黑字上
            // 字仍是黑（和 Acrobat / XChange 一样）。用 Multiply 才不糊字。
            style.fill = Some(color);
            style.fill_alpha = 255;
            style.fill_blend = BlendMode::Multiply;
            style.width = 0.5;
            rect_shape
        }
        PdfPageAnnotationType::Text | PdfPageAnnotationType::FreeText => {
            // FreeText：/C 是**底色**（浅黄），不是文字颜色。文字按黑色画，
            // 底色填在文字后面——这样和 Acrobat / XChange 看到的一致。
            if let Some(c) = info.and_then(|i| i.stroke) {
                style.fill = Some(c);
                style.fill_alpha = 255;
            }
            style.stroke = [0, 0, 0];
            Shape::Text {
                pos: Pt::new(left, top),
                text: if content.is_empty() {
                    "（文本标注）".to_string()
                } else {
                    content.clone()
                },
            }
        }
        // 其他类型（Stamp、Caret、Redact…）：至少把位置画出来，不要静默丢掉
        _ => rect_shape,
    };

    // 有内填色的形状：/IC 是填充，/CA（或外观流里的 ca）是透明度。
    // 外观流常用 /BM /Multiply：建筑图上的色块要乘到底图上，底图线条透出来，
    // 而不是被色块盖死——所以这里也照 Multiply 画。
    if fill.is_some()
        && matches!(
            shape,
            Shape::Rect { .. } | Shape::Ellipse { .. } | Shape::Polygon { .. }
        )
    {
        let alpha = info
            .and_then(|i| i.ap_alpha)
            .map(|a| (a.clamp(0.0, 1.0) * 255.0).round() as u8)
            .unwrap_or(opacity);
        style.fill = fill;
        style.fill_alpha = alpha;
        if info.is_some_and(|i| i.multiply) {
            style.fill_blend = BlendMode::Multiply;
        }
    }

    Some(Annotation {
        id: 0,
        page,
        shape,
        style,
        content,
        from_pdf: true,
        visible: true,
        locked: false,
        rot: 0.0,
        label_off: Pt::default(),
    })
}
