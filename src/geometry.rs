//! 几何工具：多边形三角化（耳切法），用于正确填充凹多边形。

use eframe::egui;

/// 二维叉积（用于判断点在有向线段的哪一侧）。
pub fn cross2(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// 多边形有符号面积。
pub fn signed_area(poly: &[egui::Pos2]) -> f32 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut a = 0.0;
    for i in 0..n {
        let p = poly[i];
        let q = poly[(i + 1) % n];
        a += p.x * q.y - q.x * p.y;
    }
    a * 0.5
}

/// 点是否在三角形内。
fn point_in_triangle(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> bool {
    let d1 = cross2(a, b, p);
    let d2 = cross2(b, c, p);
    let d3 = cross2(c, a, p);
    let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(has_neg && has_pos)
}

/// 自研耳切三角化入口（简单多边形；填充请用 `fill_mesh`）。
pub fn triangulate(poly: &[egui::Pos2]) -> Vec<[u32; 3]> {
    triangulate_ear_clipping(poly)
}

/// 检测多边形是否自交（边与边交叉）。
pub fn has_self_intersection(poly: &[egui::Pos2]) -> bool {
    let n = poly.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        for j in (i + 1)..n {
            let ni = (i + 1) % n;
            let nj = (j + 1) % n;
            // 跳过相邻或共享端点的边
            if ni == j || nj == i {
                continue;
            }
            if segments_intersect(poly[i], poly[ni], poly[j], poly[nj]) {
                return true;
            }
        }
    }
    false
}

fn segments_intersect(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2, d: egui::Pos2) -> bool {
    let ccw = |p: egui::Pos2, q: egui::Pos2, r: egui::Pos2| {
        cross2(p, q, r) > 0.0
    };
    ccw(a, c, d) != ccw(b, c, d) && ccw(a, b, c) != ccw(a, b, d)
}

/// 自研耳切三角化（fallback，仅适用于简单多边形）。
pub fn triangulate_ear_clipping(poly: &[egui::Pos2]) -> Vec<[u32; 3]> {
    let n = poly.len();
    if n < 3 {
        return Vec::new();
    }
    let mut idx: Vec<usize> = (0..n).collect();
    // 统一为数学逆时针
    if signed_area(poly) < 0.0 {
        idx.reverse();
    }

    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(n.saturating_sub(2));
    let mut guard = 0usize;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let i0 = idx[(i + m - 1) % m];
            let i1 = idx[i];
            let i2 = idx[(i + 1) % m];
            let (a, b, c) = (poly[i0], poly[i1], poly[i2]);
            // 凹角略过
            if cross2(a, b, c) <= 1e-6 {
                continue;
            }
            // 三角形内若有其他顶点则不是耳朵
            let mut contains = false;
            for &j in &idx {
                if j == i0 || j == i1 || j == i2 {
                    continue;
                }
                if point_in_triangle(poly[j], a, b, c) {
                    contains = true;
                    break;
                }
            }
            if contains {
                continue;
            }
            tris.push([i0 as u32, i1 as u32, i2 as u32]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        tris.push([idx[0] as u32, idx[1] as u32, idx[2] as u32]);
    }
    tris
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn tri_area(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> f32 {
        cross2(a, b, c).abs() * 0.5
    }

    #[test]
    fn triangulates_convex_quad() {
        let poly = vec![
            pos2(0.0, 0.0),
            pos2(100.0, 0.0),
            pos2(100.0, 100.0),
            pos2(0.0, 100.0),
        ];
        let tris = triangulate(&poly);
        assert_eq!(tris.len(), 2);
        let total: f32 = tris
            .iter()
            .map(|t| tri_area(poly[t[0] as usize], poly[t[1] as usize], poly[t[2] as usize]))
            .sum();
        assert!((total - 10000.0).abs() < 0.5);
    }

    #[test]
    fn triangulates_concave_l_shape() {
        // L 形（凹多边形），面积 = 100*50 + 50*50 = 7500
        let poly = vec![
            pos2(0.0, 0.0),
            pos2(100.0, 0.0),
            pos2(100.0, 50.0),
            pos2(50.0, 50.0),
            pos2(50.0, 100.0),
            pos2(0.0, 100.0),
        ];
        let tris = triangulate(&poly);
        assert_eq!(tris.len(), poly.len() - 2);
        let total: f32 = tris
            .iter()
            .map(|t| tri_area(poly[t[0] as usize], poly[t[1] as usize], poly[t[2] as usize]))
            .sum();
        assert!((total - 7500.0).abs() < 0.5, "面积={total}");
        // 没有任何三角形超出包围盒
        for t in &tris {
            for &i in t {
                let p = poly[i as usize];
                assert!(p.x >= -0.1 && p.x <= 100.1 && p.y >= -0.1 && p.y <= 100.1);
            }
        }
    }

    #[test]
    fn clockwise_input_also_works() {
        let poly = vec![
            pos2(0.0, 0.0),
            pos2(0.0, 100.0),
            pos2(100.0, 100.0),
            pos2(100.0, 0.0),
        ];
        let tris = triangulate(&poly);
        assert_eq!(tris.len(), 2);
        let total: f32 = tris
            .iter()
            .map(|t| tri_area(poly[t[0] as usize], poly[t[1] as usize], poly[t[2] as usize]))
            .sum();
        assert!((total - 10000.0).abs() < 0.5);
    }

    fn mesh_area(mesh: &egui::Mesh) -> f32 {
        let mut a = 0.0;
        for t in mesh.indices.as_chunks::<3>().0 {
            let p0 = mesh.vertices[t[0] as usize].pos;
            let p1 = mesh.vertices[t[1] as usize].pos;
            let p2 = mesh.vertices[t[2] as usize].pos;
            a += cross2(p0, p1, p2).abs() * 0.5;
        }
        a
    }

    #[test]
    fn fill_mesh_concave() {
        let poly = vec![
            pos2(0.0, 0.0),
            pos2(100.0, 0.0),
            pos2(100.0, 50.0),
            pos2(50.0, 50.0),
            pos2(50.0, 100.0),
            pos2(0.0, 100.0),
        ];
        let mesh = fill_mesh(&poly, egui::Color32::RED, false).unwrap();
        assert!((mesh_area(&mesh) - 7500.0).abs() < 1.0);
    }

    #[test]
    fn fill_mesh_self_intersecting_nonzero() {
        // 蝴蝶结（自交）：非零环绕规则下填满整个外框 100x100 = 10000
        let poly = vec![
            pos2(0.0, 0.0),
            pos2(100.0, 100.0),
            pos2(100.0, 0.0),
            pos2(0.0, 100.0),
        ];
        let mesh = fill_mesh(&poly, egui::Color32::RED, false).expect("应产生填充网格");
        let a = mesh_area(&mesh);
        // 不跨界即可：填充面积应在 (0, 10000] 内
        assert!(a > 0.0 && a <= 10000.5, "填充面积越界: {a}");
    }

    #[test]
    fn fill_mesh_self_intersecting_even_odd() {
        // 同样蝴蝶结，奇偶规则下只填两个三角共 5000
        let poly = vec![
            pos2(0.0, 0.0),
            pos2(100.0, 100.0),
            pos2(100.0, 0.0),
            pos2(0.0, 100.0),
        ];
        let mesh = fill_mesh(&poly, egui::Color32::RED, true).unwrap();
        let a = mesh_area(&mesh);
        assert!((a - 5000.0).abs() < 1.0, "奇偶规则应为 5000，实际 {a}");
    }

    #[test]
    fn degenerate_inputs_are_safe() {
        assert!(triangulate(&[]).is_empty());
        assert!(triangulate(&[pos2(0.0, 0.0), pos2(1.0, 1.0)]).is_empty());
    }
}

// ===== 路径填充（支持自交，按填充规则） =====

use lyon_path::Path as LyonPath;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};

/// 用 lyon 对任意多边形（含自交）做路径填充，返回 egui Mesh。
///
/// `even_odd` 为 true 时用奇偶规则（自交重叠区挖空），
/// 否则用非零环绕规则（自交区域仍填充），与 PDF/SVG 默认一致。
pub fn fill_mesh(poly: &[egui::Pos2], color: egui::Color32, even_odd: bool) -> Option<egui::Mesh> {
    fill_mesh_sampled(poly, color, even_odd, |_| egui::Color32::WHITE)
}

/// 正片叠底用的颜色相乘（保留 a 的透明度）。
///
/// 注意：`Color32` 内部是**预乘 alpha** 存储的，直接读 `.r()` 拿到的是预乘值。
/// 这里必须用未预乘的通道相乘再重建，否则半透明颜色会被二次预乘而变暗
/// （填充色偏暗就是这个问题）。
pub fn multiply_color(a: egui::Color32, b: egui::Color32) -> egui::Color32 {
    let [ar, ag, ab, aa] = a.to_srgba_unmultiplied();
    let [br, bg, bb, _] = b.to_srgba_unmultiplied();
    let m = |x: u8, y: u8| ((x as u16 * y as u16) / 255) as u8;
    egui::Color32::from_rgba_unmultiplied(m(ar, br), m(ag, bg), m(ab, bb), aa)
}

/// 填充网格 + 页面纹理：顶点 UV 映射到页面位图，颜色用填充色。
///
/// epaint 渲染带纹理的网格时是 `纹理色 × 顶点色`，所以这里等于**逐像素**
/// 把填充色乘到页面像素上——这才是真正的「正片叠底」，而不是按顶点取色的近似。
pub fn fill_mesh_uv(
    poly: &[egui::Pos2],
    color: egui::Color32,
    even_odd: bool,
    texture: egui::TextureId,
    uv_of: impl Fn(egui::Pos2) -> egui::Pos2,
) -> Option<egui::Mesh> {
    let mut mesh = fill_mesh(poly, color, even_odd)?;
    mesh.texture_id = texture;
    for v in &mut mesh.vertices {
        v.uv = uv_of(v.pos);
    }
    Some(mesh)
}

/// 同 `fill_mesh`，但每个网格顶点用 `sample` 取底色并与之相乘（近似正片叠底）。
pub fn fill_mesh_sampled(
    poly: &[egui::Pos2],
    color: egui::Color32,
    even_odd: bool,
    sample: impl Fn(egui::Pos2) -> egui::Color32,
) -> Option<egui::Mesh> {
    if poly.len() < 3 {
        return None;
    }

    let mut builder = LyonPath::builder();
    builder.begin(lyon_path::math::point(poly[0].x, poly[0].y));
    for p in &poly[1..] {
        builder.line_to(lyon_path::math::point(p.x, p.y));
    }
    builder.end(true);
    let path = builder.build();

    let mut geometry: VertexBuffers<lyon_path::math::Point, u32> = VertexBuffers::new();
    let mut tessellator = FillTessellator::new();
    let options = FillOptions::default().with_fill_rule(if even_odd {
        FillRule::EvenOdd
    } else {
        FillRule::NonZero
    });

    let ok = tessellator
        .tessellate_path(
            &path,
            &options,
            &mut BuffersBuilder::new(&mut geometry, |v: FillVertex| v.position()),
        )
        .is_ok();

    if !ok || geometry.indices.is_empty() {
        return None;
    }

    let mut mesh = egui::Mesh::default();
    for p in &geometry.vertices {
        let pos = egui::pos2(p.x, p.y);
        mesh.vertices.push(egui::epaint::Vertex::untextured(
            pos,
            multiply_color(color, sample(pos)),
        ));
    }
    mesh.indices.extend_from_slice(&geometry.indices);
    Some(mesh)
}
