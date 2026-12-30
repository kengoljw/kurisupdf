use super::*;

/// 绕中心旋转一个点（弧度，y 轴向下 → 正角为视觉顺时针）。
pub fn rotate_pt(p: Pt, c: Pt, ang: f32) -> Pt {
    if ang == 0.0 {
        return p;
    }
    let (s, co) = ang.sin_cos();
    let dx = p.x - c.x;
    let dy = p.y - c.y;
    Pt::new(c.x + dx * co - dy * s, c.y + dx * s + dy * co)
}

/// 把 KurisuPDF 自定义标签几何按页面旋转映射回页面坐标。
fn map_label(l: &[f32; 7], map: impl Fn(f32, f32) -> (f32, f32)) -> (Pt, Pt, Option<Pt>) {
    let (px, py) = map(l[0], l[1]);
    let (ax, ay) = map(l[2], l[3]);
    let elbow = if l[6] != 0.0 {
        let (ex, ey) = map(l[4], l[5]);
        Some(Pt::new(ex, ey))
    } else {
        None
    };
    (Pt::new(px, py), Pt::new(ax, ay), elbow)
}

/// 自动编号：按当前设置计算每条文字/标签的序号（不存进标注，增删后自动接上）。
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
        // 先上后下、先左后右（y 向上，上面是 y 大的）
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

/// 这一条带序号的实际显示文字。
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

/// 自动编号排序位置：文字/标签用 pos，其它用包围盒中心。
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
    // 文字/标签按估算文字框整块命中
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
        Shape::Line { a, b, bulge } | Shape::Arrow { a, b, bulge, .. } => {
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

/// 估算文字宽高（PDF 点）：CJK 按 1 个字号宽，其余按 0.6。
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

/// 只显示页面本就可见的标记；链接/表单等若按矩形绘制，整页目录会变成黑框。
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

/// 读注解颜色，绕开 pdfium-render 0.9.6 的坏兜底（把注解句柄当页面对象取色会导致类型混淆崩溃）。
/// 有外观对象时从页面对象读色；无外观流时注解颜色接口才可靠。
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

/// 一条 PDF 标注的样式/几何，优先从对象字典直读（/C、/IC、/Vertices、/InkList、/BS、/CA、/Rect），
/// 避开 pdfium 对带 /AP 标注取色失败及复杂形状缺顶点接口的问题；缺失时回退 pdfium。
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
    /// 外观流用 /BM /Multiply 绘制（颜色乘到底图上，底图线条仍透出）
    pub multiply: bool,
    /// 外观流里的 /ca、/CA（0..1）
    pub ap_alpha: Option<f32>,
    /// /L 直线端点 [x1,y1,x2,y2]（Line 标注）
    pub line: Option<[f32; 4]>,
    /// /Contents 解码后的文字（直接读字典，兼容旧版 UTF-8 乱码与标准 UTF-16BE）
    pub content: Option<String>,
    /// /DA 里的文字颜色（FreeText/Text）
    pub da_color: Option<[u8; 3]>,
    /// KurisuPDF 导出的标签几何：[pos.x,pos.y, anchor.x,anchor.y, elbow.x,elbow.y, has_elbow]
    pub label: Option<[f32; 7]>,
    /// FreeText 带 /BS 边框（文本框）
    pub text_frame: bool,
}

/// 解 PDF 文本串：UTF-16BE/LE 带 BOM 按 Unicode；否则先试 UTF-8（兼容旧版导出），最后按 Latin-1。
fn decode_pdf_text(o: &lopdf::Object) -> Option<String> {
    let bytes = match o {
        lopdf::Object::String(b, _) => b.as_slice(),
        _ => return None,
    };
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return Some(String::from_utf16_lossy(&u));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return Some(String::from_utf16_lossy(&u));
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        if s.chars().any(|c| (c as u32) > 0x7F) {
            return Some(s.to_string());
        }
    }
    Some(bytes.iter().map(|&b| b as char).collect())
}

/// 从 `/DA` 外观串里取 `r g b rg` 文字颜色。
fn parse_da_color(o: &lopdf::Object) -> Option<[u8; 3]> {
    let da = match o {
        lopdf::Object::String(b, _) => String::from_utf8_lossy(b).into_owned(),
        _ => return None,
    };
    let toks: Vec<&str> = da.split_whitespace().collect();
    for i in 0..toks.len() {
        if toks[i] == "rg" && i >= 3 {
            let r: f32 = toks[i - 3].parse().ok()?;
            let g: f32 = toks[i - 2].parse().ok()?;
            let b: f32 = toks[i - 1].parse().ok()?;
            return Some([
                (r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            ]);
        }
    }
    None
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

/// 沿 /AP → /N → /Resources → /ExtGState 找混合模式和不透明度（只认一层）。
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

/// 一页的标注信息 + /Rotate。
#[derive(Clone, Debug, Default)]
pub struct PageAnnots {
    /// /Rotate（0/90/180/270）；页面显示旋转时标注坐标也需同步转换。
    pub rotate: u16,
    pub annots: Vec<PdfAnnotInfo>,
}

/// 读取整份 PDF 标注，按页分组并保留 /Annots 顺序。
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
                        info.content = d.get(b"Contents").ok().and_then(decode_pdf_text);
                        info.da_color = d.get(b"DA").ok().and_then(parse_da_color);
                        info.text_frame = d.get(b"BS").is_ok();
                        info.label = d.get(b"KurisuLabel").ok().and_then(|o| {
                            let a = o.as_array().ok()?;
                            if a.len() < 7 {
                                return None;
                            }
                            let mut v = [0.0f32; 7];
                            for (i, item) in a.iter().take(7).enumerate() {
                                v[i] = num(item)?;
                            }
                            Some(v)
                        });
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

    // 标注字典坐标是未旋转页面的；界面用旋转后的显示坐标，需按 /Rotate 转换。
    // 显示尺寸 (dw,dh) 已知时反推未旋转尺寸。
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

    let content = info
        .and_then(|i| i.content.clone())
        .unwrap_or_else(|| annot.contents().unwrap_or_default());

    let mut style = Style::default();
    style.stroke = color;
    style.width = width;
    style.opacity = opacity;

    let rect_shape = Shape::Rect {
        a: Pt::new(left, bottom),
        b: Pt::new(right, top),
    };

    let shape = match annot.annotation_type() {
        PdfPageAnnotationType::Square => rect_shape,
        PdfPageAnnotationType::Circle => Shape::Ellipse {
            a: Pt::new(left, bottom),
            b: Pt::new(right, top),
        },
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
        PdfPageAnnotationType::Highlight
        | PdfPageAnnotationType::Underline
        | PdfPageAnnotationType::Squiggly
        | PdfPageAnnotationType::Strikeout => {
            // 高亮用 Multiply：盖住黑字时字仍是黑，与 Acrobat 一致。
            style.fill = Some(color);
            style.fill_alpha = 255;
            style.fill_blend = BlendMode::Multiply;
            style.width = 0.5;
            rect_shape
        }
        PdfPageAnnotationType::Text | PdfPageAnnotationType::FreeText => {
            // 文字颜色优先取 /DA 的 rg；旧文件没有 /DA 时退回 /C；不把 /C 当底色填充。
            style.fill = info.and_then(|i| i.fill);
            style.stroke = info
                .and_then(|i| i.da_color.or(i.stroke))
                .unwrap_or([0, 0, 0]);
            style.text_frame = info.is_some_and(|i| i.text_frame);
            let text = if content.is_empty() {
                "（文本标注）".to_string()
            } else {
                content.clone()
            };
            if let Some(l) = info.and_then(|i| i.label) {
                let (pos, anchor, elbow) = map_label(&l, map);
                Shape::Label { pos, anchor, text, elbow }
            } else {
                Shape::Text {
                    pos: Pt::new(left, top),
                    text,
                }
            }
        }
        _ => rect_shape,
    };

    // 有内填色的形状：/IC 是填充，/CA 是透明度；外观流常用 /BM /Multiply。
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
        symbol_texts: Vec::new(),
    symbol_size_locked: false,
    })
}
