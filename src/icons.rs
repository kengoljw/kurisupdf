//! 图标：把 Tabler 的 SVG 路径描边成矢量网格，运行时按需着色绘制。
//! 矢量描边比 PNG 图集更锐利（跟随界面缩放/DPI），换主题直接改顶点颜色。
//! 依赖 `src/icons_data.rs`（由 `assets/gen_icons.py` 生成）。

use eframe::egui;
use lyon_path::math::point;
use lyon_tessellation::{
    BuffersBuilder, LineCap, LineJoin, StrokeOptions, StrokeTessellator, StrokeVertex,
    VertexBuffers,
};
use std::collections::HashMap;
use std::sync::OnceLock;

use crate::icons_data::ICONS;

const VIEW: f32 = 24.0;

const STROKE: f32 = 2.0;

struct Geom {
    pos: Vec<[f32; 2]>,
    idx: Vec<u32>,
}

fn cache() -> &'static HashMap<&'static str, Geom> {
    static CACHE: OnceLock<HashMap<&'static str, Geom>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut map = HashMap::new();
        for (name, paths) in ICONS {
            if let Some(g) = build(paths) {
                map.insert(*name, g);
            }
        }
        map
    })
}

#[allow(dead_code)]
pub fn exists(name: &str) -> bool {
    cache().contains_key(name)
}

pub fn names() -> Vec<&'static str> {
    cache().keys().copied().collect()
}

fn build(paths: &[&str]) -> Option<Geom> {
    let mut builder = lyon_path::Path::builder();
    let mut started = false;
    for d in paths {
        if parse_path(d, &mut builder) {
            started = true;
        }
    }
    if !started {
        return None;
    }
    let path = builder.build();

    let mut buffers: VertexBuffers<lyon_path::math::Point, u32> = VertexBuffers::new();
    let mut tess = StrokeTessellator::new();
    let opts = StrokeOptions::default()
        .with_line_width(STROKE)
        .with_line_cap(LineCap::Round)
        .with_line_join(LineJoin::Round)
        // 容差按 24 单位画布调紧一点，放大到 150% 界面时也不会出现折角
        .with_tolerance(0.02);
    if tess
        .tessellate_path(
            &path,
            &opts,
            &mut BuffersBuilder::new(&mut buffers, |v: StrokeVertex| v.position()),
        )
        .is_err()
    {
        return None;
    }
    if buffers.indices.is_empty() {
        return None;
    }
    Some(Geom {
        pos: buffers.vertices.iter().map(|p| [p.x, p.y]).collect(),
        idx: buffers.indices,
    })
}


struct Lexer<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Lexer<'a> {
    fn new(s: &'a str) -> Self {
        Lexer {
            b: s.as_bytes(),
            i: 0,
        }
    }

    fn skip_sep(&mut self) {
        while self.i < self.b.len() {
            match self.b[self.i] {
                b' ' | b'\t' | b'\r' | b'\n' | b',' => self.i += 1,
                _ => break,
            }
        }
    }

    fn at_end(&mut self) -> bool {
        self.skip_sep();
        self.i >= self.b.len()
    }

    fn cmd(&mut self) -> Option<u8> {
        self.skip_sep();
        let c = *self.b.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }

    fn number(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.i;
        if matches!(self.b.get(self.i), Some(b'+') | Some(b'-')) {
            self.i += 1;
        }
        let mut seen_dot = false;
        let mut seen_exp = false;
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b'0'..=b'9' => self.i += 1,
                b'.' if !seen_dot && !seen_exp => {
                    seen_dot = true;
                    self.i += 1;
                }
                b'e' | b'E' if !seen_exp => {
                    seen_exp = true;
                    self.i += 1;
                    if matches!(self.b.get(self.i), Some(b'+') | Some(b'-')) {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        if self.i == start {
            return None;
        }
        std::str::from_utf8(&self.b[start..self.i])
            .ok()?
            .parse::<f32>()
            .ok()
    }

    fn flag(&mut self) -> Option<bool> {
        self.skip_sep();
        match self.b.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                Some(false)
            }
            Some(b'1') => {
                self.i += 1;
                Some(true)
            }
            _ => None,
        }
    }
}

/// 确保已经开启子路径（lyon 的 builder 必须先 begin 才能画）。
fn ensure_open(builder: &mut lyon_path::path::Builder, open: &mut bool, at: (f32, f32)) {
    if !*open {
        builder.begin(point(at.0, at.1));
        *open = true;
    }
}

fn parse_path(d: &str, builder: &mut lyon_path::path::Builder) -> bool {
    let mut lx = Lexer::new(d);
    let mut cur = (0.0f32, 0.0f32);
    let mut start = cur;
    let mut last_cmd = b'M';
    let mut last_ctrl: Option<(f32, f32)> = None;
    let mut any = false;
    let mut open = false;

    while !lx.at_end() {
        let explicit = lx.cmd();
        let cmd = match explicit {
            Some(c) => c,
            None => last_cmd,
        };
        let rel = cmd.is_ascii_lowercase();
        let up = cmd.to_ascii_uppercase();
        let o = if rel { cur } else { (0.0, 0.0) };
        match up {
            b'M' if explicit.is_none() => {
                // SVG 规定 M 之后的多余坐标组是隐式 lineto
                let (Some(x), Some(y)) = (lx.number(), lx.number()) else {
                    break;
                };
                let p = (o.0 + x, o.1 + y);
                ensure_open(builder, &mut open, cur);
                builder.line_to(point(p.0, p.1));
                cur = p;
                any = true;
            }
            b'M' => {
                let (Some(x), Some(y)) = (lx.number(), lx.number()) else {
                    break;
                };
                let p = (o.0 + x, o.1 + y);
                if open {
                    builder.end(false);
                }
                builder.begin(point(p.0, p.1));
                open = true;
                cur = p;
                start = p;
                last_ctrl = None;
                any = true;
            }
            b'L' => {
                let (Some(x), Some(y)) = (lx.number(), lx.number()) else {
                    break;
                };
                let p = (o.0 + x, o.1 + y);
                ensure_open(builder, &mut open, cur);
                builder.line_to(point(p.0, p.1));
                cur = p;
                last_ctrl = None;
                any = true;
            }
            b'H' => {
                let Some(x) = lx.number() else { break };
                let p = if rel { (cur.0 + x, cur.1) } else { (x, cur.1) };
                ensure_open(builder, &mut open, cur);
                builder.line_to(point(p.0, p.1));
                cur = p;
                last_ctrl = None;
                any = true;
            }
            b'V' => {
                let Some(y) = lx.number() else { break };
                let p = if rel { (cur.0, cur.1 + y) } else { (cur.0, y) };
                ensure_open(builder, &mut open, cur);
                builder.line_to(point(p.0, p.1));
                cur = p;
                last_ctrl = None;
                any = true;
            }
            b'C' | b'S' => {
                let needs_six = up == b'C';
                let nums = if needs_six {
                    (0..6).map(|_| lx.number()).collect::<Vec<_>>()
                } else {
                    (0..4).map(|_| lx.number()).collect::<Vec<_>>()
                };
                if nums.iter().any(|n| n.is_none()) {
                    break;
                }
                let n: Vec<f32> = nums.into_iter().flatten().collect();
                let (c2, p) = if needs_six {
                    (
                        (o.0 + n[2], o.1 + n[3]),
                        (o.0 + n[4], o.1 + n[5]),
                    )
                } else {
                    ((o.0 + n[0], o.1 + n[1]), (o.0 + n[2], o.1 + n[3]))
                };
                let c1 = if needs_six {
                    (o.0 + n[0], o.1 + n[1])
                } else {
                    match last_ctrl {
                        Some(c) => (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1),
                        None => cur,
                    }
                };
                ensure_open(builder, &mut open, cur);
                builder.cubic_bezier_to(
                    point(c1.0, c1.1),
                    point(c2.0, c2.1),
                    point(p.0, p.1),
                );
                last_ctrl = Some(c2);
                cur = p;
                any = true;
            }
            b'Q' | b'T' => {
                let needs_four = up == b'Q';
                let count = if needs_four { 4 } else { 2 };
                let nums: Vec<Option<f32>> = (0..count).map(|_| lx.number()).collect();
                if nums.iter().any(|n| n.is_none()) {
                    break;
                }
                let n: Vec<f32> = nums.into_iter().flatten().collect();
                let (c, p) = if needs_four {
                    ((o.0 + n[0], o.1 + n[1]), (o.0 + n[2], o.1 + n[3]))
                } else {
                    (
                        match last_ctrl {
                            Some(c) => (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1),
                            None => cur,
                        },
                        (o.0 + n[0], o.1 + n[1]),
                    )
                };
                ensure_open(builder, &mut open, cur);
                builder.quadratic_bezier_to(point(c.0, c.1), point(p.0, p.1));
                last_ctrl = Some(c);
                cur = p;
                any = true;
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) = (
                    lx.number(),
                    lx.number(),
                    lx.number(),
                    lx.flag(),
                    lx.flag(),
                    lx.number(),
                    lx.number(),
                ) else {
                    break;
                };
                let p = (o.0 + x, o.1 + y);
                ensure_open(builder, &mut open, cur);
                arc_to(builder, cur, (rx, ry), rot, large, sweep, p);
                cur = p;
                last_ctrl = None;
                any = true;
            }
            b'Z' => {
                if open {
                    // lyon 的 close() 本身就等价于 end(true)，不要再调 end()
                    builder.close();
                    open = false;
                }
                cur = start;
                last_ctrl = None;
            }
            _ => break,
        }
        last_cmd = cmd;
    }
    if open {
        builder.end(false);
    }
    any
}

/// SVG 椭圆弧 → 若干三次贝塞尔（标准端点参数化，每段 ≤ 90°）。
#[allow(clippy::too_many_arguments)]
fn arc_to(
    builder: &mut lyon_path::path::Builder,
    from: (f32, f32),
    radii: (f32, f32),
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    to: (f32, f32),
) {
    let (mut rx, mut ry) = (radii.0.abs(), radii.1.abs());
    if rx < 1e-6 || ry < 1e-6 {
        builder.line_to(point(to.0, to.1));
        return;
    }
    let phi = x_rot_deg.to_radians();
    let (sin_p, cos_p) = phi.sin_cos();

    let dx2 = (from.0 - to.0) * 0.5;
    let dy2 = (from.1 - to.1) * 0.5;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let num = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.0);
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = if den > 1e-12 { (num / den).sqrt() } else { 0.0 };
    if large_arc == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;

    let cx = cos_p * cxp - sin_p * cyp + (from.0 + to.0) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (from.1 + to.1) * 0.5;

    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt();
        let mut a = if len > 1e-12 {
            (dot / len).clamp(-1.0, 1.0).acos()
        } else {
            0.0
        };
        if ux * vy - uy * vx < 0.0 {
            a = -a;
        }
        a
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut dtheta = angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f32::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f32::consts::TAU;
    }

    let segs = (dtheta.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = dtheta / segs as f32;
    let k = (4.0 / 3.0) * (step * 0.25).tan();
    let map = |x: f32, y: f32| -> (f32, f32) {
        let xr = x * rx;
        let yr = y * ry;
        (
            cx + cos_p * xr - sin_p * yr,
            cy + sin_p * xr + cos_p * yr,
        )
    };
    let mut t = theta1;
    for _ in 0..segs {
        let t2 = t + step;
        let (s1, c1) = t.sin_cos();
        let (s2, c2) = t2.sin_cos();
        let c1p = map(c1 - k * s1, s1 + k * c1);
        let c2p = map(c2 + k * s2, s2 - k * c2);
        let endp = map(c2, s2);
        builder.cubic_bezier_to(
            point(c1p.0, c1p.1),
            point(c2p.0, c2p.1),
            point(endp.0, endp.1),
        );
        t = t2;
    }
}


pub fn paint(painter: &egui::Painter, rect: egui::Rect, name: &str, color: egui::Color32) -> bool {
    let Some(g) = cache().get(name) else {
        return false;
    };
    let s = rect.width().min(rect.height()) / VIEW;
    let ox = rect.center().x - VIEW * 0.5 * s;
    let oy = rect.center().y - VIEW * 0.5 * s;
    let mut mesh = egui::Mesh::default();
    mesh.vertices.reserve(g.pos.len());
    for [x, y] in &g.pos {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: egui::pos2(ox + x * s, oy + y * s),
            uv: egui::epaint::WHITE_UV,
            color,
        });
    }
    mesh.indices.extend_from_slice(&g.idx);
    painter.add(egui::Shape::mesh(mesh));
    true
}

/// 统一风格的图标按钮；active 用强调色底色，enabled=false 变暗且不响应点击。
pub fn button(
    ui: &mut egui::Ui,
    name: &str,
    tip: &str,
    enabled: bool,
    active: bool,
    size: f32,
) -> egui::Response {
    button_selected(ui, name, tip, enabled, if active { Some(true) } else { None }, size)
}

pub fn button_selected(
    ui: &mut egui::Ui,
    name: &str,
    tip: &str,
    enabled: bool,
    active: Option<bool>,
    size: f32,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), sense);
    let visuals = ui.visuals();

    let on = active.unwrap_or(false);
    let radius = 5.0;
    if on {
        ui.painter()
            .rect_filled(rect.shrink(1.0), radius, visuals.selection.bg_fill.gamma_multiply(0.30));
    } else if enabled && resp.hovered() {
        ui.painter().rect_filled(
            rect.shrink(1.0),
            radius,
            visuals.widgets.hovered.bg_fill,
        );
    }

    let color = if !enabled {
        visuals.weak_text_color()
    } else if on {
        visuals.selection.bg_fill
    } else {
        visuals.text_color()
    };
    paint(ui.painter(), rect.shrink(size * 0.17), name, color);

    let label = if tip.is_empty() { name } else { tip };
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
    });
    if enabled {
        // tip 是 &str，直接用不会在每帧分配
        resp.on_hover_text(tip)
    } else if tip.is_empty() {
        resp
    } else {
        on_hover_text_lazy(resp, || format!("{tip}（暂不可用）"))
    }
}

/// 悬停提示：文本只在真正悬停时才生成，避免每帧预先 `format!`。
/// 与 `Response::on_hover_text` 行为一致（悬停时显示、否则不显示）。
pub fn on_hover_text_lazy(resp: egui::Response, text: impl FnOnce() -> String) -> egui::Response {
    if !resp.hovered() {
        return resp;
    }
    resp.on_hover_text(text())
}

pub fn menu_item(
    ui: &mut egui::Ui,
    icon: &str,
    text: &str,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    let visual = ui.visuals().clone();
    let text_color = if !enabled {
        visual.weak_text_color()
    } else {
        visual.text_color()
    };
    let font = egui::FontId::proportional(13.0);
    let text_w = ui
        .fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font.clone(), text_color).size().x);
    let size = egui::vec2((text_w + 62.0).max(150.0), 24.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(rect.shrink2(egui::vec2(2.0, 1.0)), 4.0, visual.widgets.hovered.bg_fill);
    } else if selected {
        p.rect_filled(
            rect.shrink2(egui::vec2(2.0, 1.0)),
            4.0,
            visual.selection.bg_fill.gamma_multiply(0.18),
        );
    }
    let icon_color = if selected {
        visual.selection.bg_fill
    } else {
        text_color
    };
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 15.0, rect.center().y),
        egui::vec2(15.0, 15.0),
    );
    paint(p, icon_rect, icon, icon_color);
    p.text(
        egui::pos2(rect.left() + 30.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        text_color,
    );
    if selected {
        let check = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 16.0, rect.center().y),
            egui::vec2(13.0, 13.0),
        );
        paint(p, check, "check", visual.selection.bg_fill);
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, text)
    });
    resp
}

/// 二级菜单入口：外观与 `menu_item` 一致，右侧带展开箭头。
/// 悬停或点击后展开子菜单；返回值是子菜单内容闭包的结果（未展开时为 None）。
pub fn menu_submenu<R>(
    ui: &mut egui::Ui,
    icon: &str,
    text: &str,
    enabled: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let visual = ui.visuals().clone();
    let text_color = if !enabled {
        visual.weak_text_color()
    } else {
        visual.text_color()
    };
    let font = egui::FontId::proportional(13.0);
    let text_w = ui
        .fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font.clone(), text_color).size().x);
    // 右侧多留箭头的位置，避免文字压到箭头上
    let size = egui::vec2((text_w + 78.0).max(150.0), 24.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(rect.shrink2(egui::vec2(2.0, 1.0)), 4.0, visual.widgets.hovered.bg_fill);
    }
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 15.0, rect.center().y),
        egui::vec2(15.0, 15.0),
    );
    paint(p, icon_rect, icon, text_color);
    p.text(
        egui::pos2(rect.left() + 30.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        text_color,
    );
    let arrow_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 15.0, rect.center().y),
        egui::vec2(8.0, 9.0),
    );
    p.add(egui::containers::menu::SubMenuButton::arrow_shape(
        arrow_rect,
        if enabled {
            visual.weak_text_color()
        } else {
            visual.weak_text_color().gamma_multiply(0.6)
        },
    ));
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, text)
    });
    if !enabled {
        return None;
    }
    egui::containers::menu::SubMenu::new()
        .show(ui, &resp, add_contents)
        .map(|inner| inner.inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_tessellates() {
        for name in names() {
            let g = cache().get(name).expect("已构建");
            assert!(g.pos.len() > 8, "{name} 顶点太少");
            assert!(!g.idx.is_empty(), "{name} 没有三角面");
            assert_eq!(g.idx.len() % 3, 0, "{name} 索引不是三角形数");
            for [x, y] in &g.pos {
                assert!(
                    *x > -3.0 && *x < 27.0 && *y > -3.0 && *y < 27.0,
                    "{name} 顶点越界 {x},{y}"
                );
            }
        }
        assert!(names().len() >= 40);
    }

    #[test]
    fn parser_handles_relative_and_arcs() {
        let g = build(&["M3 19a2 2 0 1 0 4 0a2 2 0 0 0 -4 0z", "M12 5h6v6"]).unwrap();
        assert!(g.pos.len() > 30);
        assert!(!g.idx.is_empty());
        let near = g.pos.iter().any(|[x, _]| (*x - 3.0).abs() < 0.2);
        assert!(near, "圆弧没有落在预期位置");
    }

    #[test]
    fn missing_icon_is_reported_not_panicking() {
        assert!(!cache().contains_key("definitely-not-an-icon"));
    }
}

#[cfg(test)]
mod audit {
    use super::*;

    #[test]
    fn list_icon_status() {
        for (name, paths) in ICONS {
            let g = build(paths);
            let n = g.as_ref().map(|g| g.pos.len()).unwrap_or(0);
            if n < 60 {
                println!("SMALL {name}: verts={n} paths={}", paths.len());
            }
        }
    }
}
