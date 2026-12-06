//! 给 PDF 设打开密码（命令行小工具，行为与界面里的「另存为加密 PDF」一致）。
//!
//! 用法：
//!     cargo run --example encrypt_pdf -- 原文件.pdf 加密后.pdf 密码
//!
//! 用的是标准安全处理器 R4 + AES-128，Adobe Reader 8+/pdfium/Chrome/预览都能打开。

use pdfium_render::prelude::*;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        eprintln!("用法: encrypt_pdf <输入.pdf> <输出.pdf> <密码>");
        std::process::exit(2);
    }
    let (input, output, password) = (&args[0], &args[1], &args[2]);

    let doc = match kurisupdf::pdfedit::load_with_password(Path::new(input), None) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("读取失败：{e}");
            std::process::exit(1);
        }
    };
    let pages = doc.get_pages().len();

    if let Err(e) = kurisupdf::pdfcrypt::save_encrypted(&doc, Path::new(output), password) {
        eprintln!("加密失败：{e}");
        std::process::exit(1);
    }
    println!("已加密：{output}（{pages} 页，AES-128）");

    // 用 pdfium（Chrome 同款内核）独立验证：不带密码打不开、带密码能打开
    let lib = std::env::var("PDFIUM_LIB_PATH")
        .ok()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            let dir = exe.parent()?;
            for cand in [dir.join("pdfium.dll"), dir.join("lib/bin/pdfium.dll")] {
                if cand.exists() {
                    return Some(cand);
                }
            }
            let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
            let cand = crate_dir.join("lib/bin/pdfium.dll");
            cand.exists().then_some(cand)
        });
    let Some(lib) = lib else {
        println!("（没找到 pdfium.dll，跳过独立验证）");
        return;
    };
    let Ok(bindings) = Pdfium::bind_to_library(&lib) else {
        println!("（pdfium 绑定失败，跳过独立验证）");
        return;
    };
    let pdfium = Pdfium::new(bindings);
    let no_pw = pdfium.load_pdf_from_file(output, None).is_err();
    let wrong_pw = pdfium.load_pdf_from_file(output, Some("definitely-wrong")).is_err();
    let right_pw = pdfium
        .load_pdf_from_file(output, Some(password))
        .map(|d| d.pages().len())
        .unwrap_or(0);
    println!(
        "pdfium 核对：无密码打不开={no_pw}，错密码打不开={wrong_pw}，正确密码可读页数={right_pw}（应为 {pages}）"
    );
    if !(no_pw && wrong_pw && right_pw as usize == pages) {
        eprintln!("独立验证没通过");
        std::process::exit(1);
    }
}
