//! 纯 CPU 离屏光栅化（**测试用**，不进发布路径的界面逻辑）。
//!
//! 目的：像素级核对界面时**不需要开窗口、不需要显卡驱动**。
//! 做法：用 egui 自己的三角化结果（`Context::tessellate`）当输入——文字、圆角、
//! 图标全都会变成带 uv/顶点色的三角形，所以这里只需要画三角形。
//!
//! - 纹理：把 `FullOutput::textures_delta` 累积成一张张 RGBA 表（字体图集就是
//!   `TextureId::Managed(0)`，字形是「白色 + alpha=覆盖率」）
//! - 混合：egui 的顶点色和纹理都是**预乘 alpha**，所以直接
//!   `dst = src + dst * (1 - a)`
//! - 抗锯齿：整张图按 `ssaa` 倍渲染再盒式缩小（默认 2×），够看也够断言
//!
//! 为什么不用 `egui_kittest` 的 wgpu 渲染器：这台机器（Quadro P1000，2021 年的驱动）
//! 上 wgpu 创建设备直接访问违例，纯 CPU 没有这个风险。

use std::collections::HashMap;

use eframe::egui;

/// 一张纹理（直通 alpha 的 RGBA，0..=255）。
#[derive(Clone)]
pub struct Tex {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
}

impl Tex {
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        if self.w == 0 || self.h == 0 {
            return [0.0; 4];
        }
        // uv 是 0..1；按像素中心做双线性
        let x = (u * self.w as f32 - 0.5).clamp(0.0, self.w as f32 - 1.0);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, self.h as f32 - 1.0);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let x1 = (x0 + 1).min(self.w - 1);
        let y1 = (y0 + 1).min(self.h - 1);
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let at = |xx: usize, yy: usize| self.px[yy * self.w + xx];
        let mut out = [0.0f32; 4];
        for c in 0..4 {
            let top = at(x0, y0)[c] as f32 * (1.0 - fx) + at(x1, y0)[c] as f32 * fx;
            let bot = at(x0, y1)[c] as f32 * (1.0 - fx) + at(x1, y1)[c] as f32 * fx;
            out[c] = (top * (1.0 - fy) + bot * fy) / 255.0;
        }
        out
    }
}

/// 纹理表（跟着 `TexturesDelta` 更新）。
#[derive(Default)]
pub struct Textures {
    map: HashMap<egui::TextureId, Tex>,
}

impl Textures {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: egui::TextureId) -> Option<&Tex> {
        self.map.get(&id)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// 应用一帧的纹理增量（含局部更新 `pos`）。
    pub fn apply(&mut self, delta: &egui::TexturesDelta) {
        for id in &delta.free {
            self.map.remove(id);
        }
        for (id, patches) in &delta.set {
            for img in patches {
                let egui::ImageData::Color(c) = &img.image;
                let [w, h] = c.resolution();
                let px = c
                    .pixels()
                    .iter()
                    .map(|p| [p.r(), p.g(), p.b(), p.a()])
                    .collect::<Vec<_>>();
                match img.pos {
                    // 局部更新：贴到已存在的纹理里
                    Some([ox, oy]) => {
                        if let Some(t) = self.map.get_mut(id) {
                            for y in 0..h {
                                for x in 0..w {
                                    let (tx, ty) = (ox + x, oy + y);
                                    if tx < t.w && ty < t.h {
                                        t.px[ty * t.w + tx] = px[y * w + x];
                                    }
                                }
                            }
                        }
                    }
                    None => {
                        self.map.insert(*id, Tex { w, h, px });
                    }
                }
            }
        }
    }
}

/// 画布（RGBA8，直通 alpha）。
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
}

impl Canvas {
    pub fn new(w: usize, h: usize, bg: egui::Color32) -> Self {
        Self {
            w,
            h,
            px: vec![[bg.r(), bg.g(), bg.b(), bg.a()]; w * h],
        }
    }

    pub fn get(&self, x: usize, y: usize) -> [u8; 4] {
        self.px[y * self.w + x]
    }

    pub fn image(&self) -> image::RgbaImage {
        let mut buf = image::RgbaImage::new(self.w as u32, self.h as u32);
        for (i, p) in self.px.iter().enumerate() {
            let (x, y) = ((i % self.w) as u32, (i / self.w) as u32);
            buf.put_pixel(x, y, image::Rgba([p[0], p[1], p[2], p[3]]));
        }
        buf
    }

    pub fn save(&self, path: impl AsRef<std::path::Path>) -> image::ImageResult<()> {
        self.image().save(path)
    }
}

/// 把一帧的 egui 输出光栅化成图片。
///
/// `ssaa`：超采样倍数（2 就是先画 2 倍大再缩回来）。
pub fn render(
    ctx: &egui::Context,
    output: &egui::FullOutput,
    textures: &mut Textures,
    ssaa: usize,
) -> Canvas {
    let ppp = ctx.pixels_per_point();
    let screen = ctx.content_rect();
    let (w, h) = (screen.width() as usize, screen.height() as usize);
    let ss = ssaa.max(1);
    let (bw, bh) = (w * ss, h * ss);

    textures.apply(&output.textures_delta);
    let prims = ctx.tessellate(output.shapes.clone(), ppp);

    // 先按 oversample 画，再盒式缩小
    let mut big = vec![[255u8, 255, 255, 255]; bw * bh];
    let blank = [255u8, 255, 255, 255];

    for prim in &prims {
        let egui::epaint::Primitive::Mesh(mesh) = &prim.primitive else {
            continue; // 回调（真实 GPU 才有的东西）跳过
        };
        let tex = textures.get(mesh.texture_id);
        let clip = prim.clip_rect;
        let cx0 = (clip.left() * ss as f32).max(0.0) as usize;
        let cy0 = (clip.top() * ss as f32).max(0.0) as usize;
        let cx1 = ((clip.right() * ss as f32).min(bw as f32)).max(0.0) as usize;
        let cy1 = ((clip.bottom() * ss as f32).min(bh as f32)).max(0.0) as usize;
        if cx1 <= cx0 || cy1 <= cy0 {
            continue;
        }
        let vtx = &mesh.vertices;
        for tri in mesh.indices.as_chunks::<3>().0 {
            let (a, b, c) = (vtx[tri[0] as usize], vtx[tri[1] as usize], vtx[tri[2] as usize]);
            let (pa, pb, pc) = (
                [a.pos.x * ss as f32, a.pos.y * ss as f32],
                [b.pos.x * ss as f32, b.pos.y * ss as f32],
                [c.pos.x * ss as f32, c.pos.y * ss as f32],
            );
            let area = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pc[0] - pa[0]) * (pb[1] - pa[1]);
            if area.abs() < 1e-6 {
                continue;
            }
            let minx = pa[0].min(pb[0]).min(pc[0]).floor().max(cx0 as f32) as usize;
            let maxx = (pa[0].max(pb[0]).max(pc[0]).ceil() as usize).min(cx1);
            let miny = pa[1].min(pb[1]).min(pc[1]).floor().max(cy0 as f32) as usize;
            let maxy = (pa[1].max(pb[1]).max(pc[1]).ceil() as usize).min(cy1);
            for y in miny..maxy {
                for x in minx..maxx {
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    // 重心坐标
                    let w0 = ((pb[0] - px) * (pc[1] - py) - (pc[0] - px) * (pb[1] - py)) / area;
                    let w1 = ((pc[0] - px) * (pa[1] - py) - (pa[0] - px) * (pc[1] - py)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                        continue;
                    }
                    let u = a.uv.x * w0 + b.uv.x * w1 + c.uv.x * w2;
                    let v = a.uv.y * w0 + b.uv.y * w1 + c.uv.y * w2;
                    let mut src = [1.0f32; 4];
                    if let Some(t) = tex {
                        src = t.sample(u, v);
                    }
                    // 顶点色（预乘）
                    let vc = [
                        (a.color.r() as f32 * w0 + b.color.r() as f32 * w1 + c.color.r() as f32 * w2) / 255.0,
                        (a.color.g() as f32 * w0 + b.color.g() as f32 * w1 + c.color.g() as f32 * w2) / 255.0,
                        (a.color.b() as f32 * w0 + b.color.b() as f32 * w1 + c.color.b() as f32 * w2) / 255.0,
                        (a.color.a() as f32 * w0 + b.color.a() as f32 * w1 + c.color.a() as f32 * w2) / 255.0,
                    ];
                    let mut s = [0.0f32; 4];
                    for k in 0..4 {
                        s[k] = src[k] * vc[k];
                    }
                    let i = y * bw + x;
                    let dst = big[i];
                    let inv = 1.0 - s[3];
                    big[i] = [
                        ((s[0] + dst[0] as f32 / 255.0 * inv) * 255.0).round().clamp(0.0, 255.0) as u8,
                        ((s[1] + dst[1] as f32 / 255.0 * inv) * 255.0).round().clamp(0.0, 255.0) as u8,
                        ((s[2] + dst[2] as f32 / 255.0 * inv) * 255.0).round().clamp(0.0, 255.0) as u8,
                        ((s[3] + dst[3] as f32 / 255.0 * inv) * 255.0).round().clamp(0.0, 255.0) as u8,
                    ];
                }
            }
            let _ = blank;
        }
    }

    // 缩回目标尺寸
    let mut out = Canvas::new(w, h, egui::Color32::WHITE);
    if ss == 1 {
        out.px = big;
        return out;
    }
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for dy in 0..ss {
                for dx in 0..ss {
                    let p = big[(y * ss + dy) * bw + (x * ss + dx)];
                    for k in 0..4 {
                        acc[k] += p[k] as u32;
                    }
                }
            }
            let n = (ss * ss) as u32;
            out.px[y * w + x] = [
                (acc[0] / n) as u8,
                (acc[1] / n) as u8,
                (acc[2] / n) as u8,
                (acc[3] / n) as u8,
            ];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    /// 跑一帧界面并把结果光栅化。
    fn frame(size: [f32; 2], draw: impl FnMut(&mut egui::Ui)) -> (Canvas, Textures) {
        let ctx = egui::Context::default();
        let mut tex = Textures::new();
        let mut draw = draw;
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0], size[1]),
        ));
        // 需要两帧：第一帧建立字体图集
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| draw(ui));
            let canvas = render(&ctx, &out, &mut tex, 2);
            out.textures_delta.clear();
            if !tex.is_empty() {
                return (canvas, tex);
            }
        }
        panic!("没渲染出东西");
    }

    #[test]
    fn fills_a_rect() {
        let (canvas, _tex) = frame([40.0, 40.0], |ui| {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(20.0, 20.0)),
                0.0,
                egui::Color32::from_rgb(200, 40, 40),
            );
        });
        let p = canvas.get(18, 18);
        assert!(p[0] > 180 && p[1] < 80, "矩形没画上：{p:?}");
        // 角落还是白的
        let q = canvas.get(2, 2);
        assert!(q[0] > 240 && q[1] > 240, "背景被污染：{q:?}");
    }

    #[test]
    fn honours_clip_rect() {
        let (canvas, _tex) = frame([40.0, 40.0], |ui| {
            let p = ui.painter().with_clip_rect(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(20.0, 40.0),
            ));
            p.rect_filled(
                egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(40.0, 40.0)),
                0.0,
                egui::Color32::from_rgb(20, 60, 200),
            );
        });
        assert!(canvas.get(5, 20)[2] > 150, "裁剪区内应该有颜色");
        assert!(canvas.get(35, 20)[0] > 240, "裁剪区外不该有颜色");
    }

    #[test]
    fn draws_text_pixels() {
        let (canvas, _tex) = frame([80.0, 40.0], |ui| {
            ui.painter().text(
                egui::pos2(4.0, 8.0),
                egui::Align2::LEFT_TOP,
                "AB",
                egui::FontId::proportional(24.0),
                egui::Color32::BLACK,
            );
        });
        let dark = canvas
            .px
            .iter()
            .filter(|p| p[0] < 120 && p[1] < 120 && p[2] < 120)
            .count();
        assert!(dark > 20, "文字没画出来：{dark} 个深色像素");
    }

    #[test]
    fn image_mesh_is_sampled() {
        // 一张 2×2 的纯红纹理，铺成矩形
        let mut ci = egui::ColorImage::new([2, 2], vec![egui::Color32::RED; 4]);
        for p in ci.pixels() {
            let _ = p;
        }
        let ctx = egui::Context::default();
        let id = ctx.load_texture("t", ci, egui::TextureOptions::NEAREST);
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(40.0, 40.0),
        ));
        let mut tex = Textures::new();
        let mut canvas = None;
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                ui.painter().image(
                    id.id(),
                    egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(20.0, 20.0)),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            });
            canvas = Some(render(&ctx, &out, &mut tex, 2));
            out.textures_delta.clear();
        }
        let p = canvas.unwrap().get(20, 20);
        assert!(p[0] > 200 && p[1] < 60, "纹理没贴上：{p:?}");
    }
}
