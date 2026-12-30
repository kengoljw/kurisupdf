//! 真·正片叠底（OpenGL）：用 DST_COLOR 混合把填充色与帧缓冲里已有的像素逐像素相乘，
//! 这样页面位图和之前画过的标注（线、文字等）都会透出来并变暗。
//! 离屏测试/无 GL 时仍由 app_paint 里的页面纹理采样路径兜底。

use eframe::egui;
use eframe::egui_glow::{self, glow};
use eframe::glow::HasContext as _;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

static GPU_ENABLED: AtomicBool = AtomicBool::new(false);

/// 真实窗口启动且拿到 GL 上下文后开启；测试里的 PdfApp 不调用 new，继续走软件回退路径。
pub(crate) fn set_gpu_enabled(enabled: bool) {
    GPU_ENABLED.store(enabled, Ordering::Relaxed);
}

pub(crate) fn gpu_enabled() -> bool {
    GPU_ENABLED.load(Ordering::Relaxed)
}

struct GlCache {
    ctx_ptr: usize,
    program: glow::Program,
    vbo: glow::Buffer,
    vao: Option<glow::VertexArray>,
    color_loc: Option<glow::UniformLocation>,
}

thread_local! {
    static CACHE: RefCell<Option<GlCache>> = const { RefCell::new(None) };
}

fn glsl_version(gl: &glow::Context) -> (u32, u32, bool) {
    let s = unsafe { gl.get_parameter_string(glow::SHADING_LANGUAGE_VERSION) };
    let es = s.contains(" ES ");
    let start = s.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
    let rest = &s[start..];
    let mut parts = rest.split(|c: char| !c.is_ascii_digit() && c != '.');
    let first = parts.next().unwrap_or("");
    let mut nums = first.split('.');
    let major = nums.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(2);
    let minor = nums.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
    (major, minor, es)
}

fn build_cache(gl: &glow::Context) -> Option<GlCache> {
    let (major, minor, es) = glsl_version(gl);
    let modern = major > 1 || (major == 1 && minor >= 40);
    let (prefix, vs_body, fs_body) = if es {
        if major >= 3 {
            (
                "#version 300 es\nprecision mediump float;\n",
                "in vec2 a_pos;\nvoid main(){ gl_Position = vec4(a_pos, 0.0, 1.0); }\n",
                "uniform vec4 u_color;\nout vec4 f_color;\nvoid main(){ f_color = u_color; }\n",
            )
        } else {
            (
                "#version 100\nprecision mediump float;\n",
                "attribute vec2 a_pos;\nvoid main(){ gl_Position = vec4(a_pos, 0.0, 1.0); }\n",
                "uniform vec4 u_color;\nvoid main(){ gl_FragColor = u_color; }\n",
            )
        }
    } else if modern {
        (
            "#version 140\n",
            "in vec2 a_pos;\nvoid main(){ gl_Position = vec4(a_pos, 0.0, 1.0); }\n",
            "uniform vec4 u_color;\nout vec4 f_color;\nvoid main(){ f_color = u_color; }\n",
        )
    } else {
        (
            "#version 120\n",
            "attribute vec2 a_pos;\nvoid main(){ gl_Position = vec4(a_pos, 0.0, 1.0); }\n",
            "uniform vec4 u_color;\nvoid main(){ gl_FragColor = u_color; }\n",
        )
    };
    unsafe {
        let program = gl.create_program().ok()?;
        let vs = gl.create_shader(glow::VERTEX_SHADER).ok()?;
        let src = format!("{prefix}{vs_body}");
        gl.shader_source(vs, &src);
        gl.compile_shader(vs);
        if !gl.get_shader_compile_status(vs) {
            eprintln!("多重填充顶点着色器失败：{}", gl.get_shader_info_log(vs));
            gl.delete_shader(vs);
            gl.delete_program(program);
            return None;
        }
        let fs = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
        let src = format!("{prefix}{fs_body}");
        gl.shader_source(fs, &src);
        gl.compile_shader(fs);
        if !gl.get_shader_compile_status(fs) {
            eprintln!("多重填充片元着色器失败：{}", gl.get_shader_info_log(fs));
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            gl.delete_program(program);
            return None;
        }
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.bind_attrib_location(program, 0, "a_pos");
        gl.link_program(program);
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        if !gl.get_program_link_status(program) {
            eprintln!("多重填充着色器链接失败：{}", gl.get_program_info_log(program));
            gl.delete_program(program);
            return None;
        }
        let color_loc = gl.get_uniform_location(program, "u_color");
        let vbo = gl.create_buffer().ok()?;
        let ext = gl.supported_extensions();
        let supports_vao = major >= 3
            || ext.contains("GL_ARB_vertex_array_object")
            || ext.contains("OES_vertex_array_object");
        let vao = if supports_vao {
            gl.create_vertex_array().ok()
        } else {
            None
        };
        if let Some(vao) = vao {
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            gl.bind_vertex_array(None);
        }
        Some(GlCache {
            ctx_ptr: 0,
            program,
            vbo,
            vao,
            color_loc,
        })
    }
}

fn draw_multiply(
    info: &egui::PaintCallbackInfo,
    painter: &egui_glow::Painter,
    points: &[egui::Pos2],
    color: [u8; 4],
) {
    let gl = painter.gl();
    let ctx_ptr = Arc::as_ptr(gl) as *const () as usize;
    CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().map(|c| c.ctx_ptr) != Some(ctx_ptr) {
            let mut fresh = build_cache(gl)?;
            fresh.ctx_ptr = ctx_ptr;
            *slot = Some(fresh);
        }
        let cache = slot.as_mut()?;
        let vp = info.viewport_in_pixels();
        let ppp = info.pixels_per_point;
        let vw = vp.width_px.max(1) as f32;
        let vh = vp.height_px.max(1) as f32;
        let mut verts: Vec<f32> = Vec::with_capacity(points.len() * 2);
        for p in points {
            let px = p.x * ppp - vp.left_px as f32;
            let py = p.y * ppp - vp.top_px as f32;
            verts.push(px / vw * 2.0 - 1.0);
            verts.push(1.0 - py / vh * 2.0);
        }
        unsafe {
            let bytes = std::slice::from_raw_parts(
                verts.as_ptr().cast::<u8>(),
                verts.len() * std::mem::size_of::<f32>(),
            );
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(cache.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            if let Some(vao) = cache.vao {
                gl.bind_vertex_array(Some(vao));
            } else {
                gl.enable_vertex_attrib_array(0);
                gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            }
            gl.use_program(Some(cache.program));
            gl.uniform_4_f32(
                cache.color_loc.as_ref(),
                color[0] as f32 / 255.0,
                color[1] as f32 / 255.0,
                color[2] as f32 / 255.0,
                color[3] as f32 / 255.0,
            );
            gl.enable(glow::BLEND);
            gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);
            // 源颜色是预乘 alpha：out = D*S*a + D*(1-a) = D*(1 - a + S*a)。
            gl.blend_func_separate(
                glow::DST_COLOR,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::DEPTH_TEST);
            gl.draw_arrays(glow::TRIANGLES, 0, (verts.len() / 2) as i32);
        }
        Some(())
    });
}

/// 生成一个正片叠底的填充回调形状；三角形来自和普通填充相同的 lyon 三角化。
pub(crate) fn multiply_fill_shape(
    painter: &egui::Painter,
    poly: &[egui::Pos2],
    color: egui::Color32,
    even_odd: bool,
) -> Option<egui::Shape> {
    let mesh = kurisupdf::geometry::fill_mesh(poly, egui::Color32::WHITE, even_odd)?;
    if mesh.indices.is_empty() {
        return None;
    }
    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(mesh.indices.len());
    let mut bbox = egui::Rect::NOTHING;
    for tri in mesh.indices.as_chunks::<3>().0 {
        for idx in tri {
            if let Some(v) = mesh.vertices.get(*idx as usize) {
                pts.push(v.pos);
                bbox.extend_with(v.pos);
            }
        }
    }
    let bbox = bbox.intersect(painter.clip_rect());
    if !bbox.is_positive() || pts.is_empty() {
        return None;
    }
    let rgba = color.to_array();
    let cb = egui_glow::CallbackFn::new(move |info, painter| {
        draw_multiply(&info, painter, &pts, rgba);
    });
    Some(egui::Shape::Callback(egui::PaintCallback {
        rect: bbox,
        callback: Arc::new(cb),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiply_fill_shape_builds_callback_with_clipped_bounds() {
        let ctx = egui::Context::default();
        let mut shape_out = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let clip = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0));
            let p = ui.painter().with_clip_rect(clip);
            let poly = vec![
                egui::pos2(-20.0, 10.0),
                egui::pos2(140.0, 10.0),
                egui::pos2(140.0, 80.0),
                egui::pos2(-20.0, 80.0),
            ];
            shape_out = multiply_fill_shape(&p, &poly, egui::Color32::from_rgba_unmultiplied(255, 0, 0, 128), false);
        });
        out.textures_delta.clear();
        let Some(egui::Shape::Callback(cb)) = shape_out else {
            panic!("应生成回调形状");
        };
        assert!(cb.rect.min.x >= -0.01 && cb.rect.max.x <= 100.01);
        assert!(cb.rect.min.y >= -0.01 && cb.rect.max.y <= 100.01);
        assert!((cb.rect.height() - 70.0).abs() < 0.1);
    }
}
