//! 无窗口冒烟测试：绑定 PDFium 8125 → 加载 PDF → 渲染首页 → 输出尺寸。
//! 运行：cargo run --example smoke -- /path/to/test.pdf

use pdfium_render::prelude::*;
use std::path::Path;

fn locate_pdfium() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("PDFIUM_LIB_PATH") {
        let path = std::path::PathBuf::from(p);
        if path.exists() {
            return Some(path);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("lib/bin/pdfium.dll");
    if dev.exists() {
        return Some(dev);
    }
    None
}

fn main() {
    let path = std::env::args().nth(1).expect("用法: smoke <pdf路径>");
    let lib = locate_pdfium().expect("未找到 pdfium.dll");

    let pdfium = Pdfium::new(Pdfium::bind_to_library(&lib).expect("绑定失败"));

    let doc = pdfium
        .load_pdf_from_file(&path, None)
        .expect("加载 PDF 失败");

    let pages = doc.pages();
    println!("✅ 加载成功: {} 页", pages.len());

    let page = pages.get(0).expect("取首页失败");
    let w = page.width().value;
    let h = page.height().value;
    println!("   首页尺寸: {:.1} x {:.1} pt ({:.1} x {:.1} mm)", w, h, w * 25.4 / 72.0, h * 25.4 / 72.0);

    // 以 1.5 倍（108 DPI）渲染，验证位图输出
    let config = PdfRenderConfig::new().set_target_width((w * 1.5).round() as i32);
    let img = page
        .render_with_config(&config)
        .and_then(|b| b.as_image())
        .expect("渲染失败");

    println!(
        "✅ 渲染成功: {} x {} px",
        img.width(),
        img.height()
    );
    println!("   全部通过 ✔");
}
