//! 连续模式批量渲染验证：一次性请求多页，确认批量管线正常。
//! 运行：cargo run --example batch_check -- <pdf路径>

use kurisupdf::render::{RenderReq, Renderer};
use pdfium_render::prelude::*;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn locate_pdfium() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("PDFIUM_LIB_PATH") {
        let pb = std::path::PathBuf::from(p);
        if pb.exists() {
            return Some(pb);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("lib/bin/pdfium.dll");
    if dev.exists() {
        return Some(dev);
    }
    None
}

fn main() {
    let path = std::env::args().nth(1).expect("用法: batch_check <pdf>");
    let lib = locate_pdfium().expect("未找到 pdfium.dll");
    let pdfium: &'static Pdfium =
        Box::leak(Box::new(Pdfium::new(Pdfium::bind_to_library(&lib).expect("绑定失败"))));
    let doc = Arc::new(pdfium.load_pdf_from_file(&path, None).expect("加载失败"));

    let page_count = doc.pages().len() as usize;
    println!("文档: {path}  共 {page_count} 页");

    let renderer = Renderer::new();
    renderer.set_doc(doc.clone(), 1);
    // 等待渲染线程接收文档
    std::thread::sleep(Duration::from_millis(50));

    // 模拟连续模式批量请求前 5 页
    let n = page_count.min(5);
    let reqs: Vec<RenderReq> = (0..n)
        .map(|page| RenderReq {
            view: 0,
            page,
            width_px: 900,
            gen: 0,
            region: None,
        })
        .collect();
    println!("批量请求 {n} 页 @ 900px ...");
    renderer.request_batch(reqs);

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut got = Vec::new();
    while got.len() < n && Instant::now() < deadline {
        while let Some(r) = renderer.poll() {
            match r.image {
                Some(img) => {
                    println!("  ✅ 第 {} 页: {}x{} px", r.page + 1, img.width(), img.height());
                    got.push(r.page);
                }
                None => println!("  ❌ 第 {} 页渲染失败", r.page + 1),
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    if got.len() == n {
        println!("\n✅ 批量渲染全部完成 ({}/{})", got.len(), n);
    } else {
        println!("\n❌ 超时，仅完成 {}/{}", got.len(), n);
        std::process::exit(1);
    }
}
