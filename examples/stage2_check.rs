//! 阶段 2 功能验证：书签解析 + 文本搜索。
//! 运行：cargo run --example stage2_check -- <pdf路径> [搜索关键词]

use pdfium_render::prelude::*;
use std::path::Path;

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

fn walk_siblings(first: Option<PdfBookmark<'_>>, level: usize, count: &mut usize) {
    let mut current = first;
    while let Some(bm) = current {
        *count += 1;
        let indent = "  ".repeat(level);
        let title = bm.title().unwrap_or_default();
        let page = bm
            .destination()
            .and_then(|d| d.page_index().ok())
            .map(|i| i + 1)
            .unwrap_or(0);
        println!("{indent}• {title}  → 第 {page} 页");
        if let Some(child) = bm.first_child() {
            walk_siblings(Some(child), level + 1, count);
        }
        current = bm.next_sibling();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("用法: stage2_check <pdf> [关键词]");
    let query = args.get(2).cloned().unwrap_or_else(|| "the".to_string());

    let lib = locate_pdfium().expect("未找到 pdfium.dll");
    let pdfium = Pdfium::new(Pdfium::bind_to_library(&lib).expect("绑定失败"));
    let doc = pdfium.load_pdf_from_file(path, None).expect("加载失败");

    println!("文档: {path}");
    println!("页数: {}", doc.pages().len());

    // 1. 书签
    println!("\n=== 书签大纲 ===");
    match doc.bookmarks().root() {
        Some(root) => {
            let mut count = 0;
            walk_siblings(Some(root), 0, &mut count);
            println!("共 {count} 个书签");
        }
        None => println!("（无书签）"),
    }

    // 2. 文本搜索
    println!("\n=== 文本搜索: \"{query}\" ===");
    let options = PdfSearchOptions::new();
    let mut total = 0;
    for page_idx in 0..doc.pages().len() {
        let Ok(page) = doc.pages().get(page_idx) else { continue };
        let Ok(text_page) = page.text() else { continue };
        let Ok(search) = text_page.search(&query, &options) else { continue };
        let mut page_hits = 0;
        while let Some(segments) = search.find_next() {
            page_hits += segments.iter().count();
        }
        if page_hits > 0 {
            println!("  第 {} 页: {page_hits} 处", page_idx + 1);
            total += page_hits;
        }
    }
    println!("共 {total} 处匹配");

    // 3. 文本提取（验证可搜索性）
    if let Ok(page) = doc.pages().get(0) {
        if let Ok(text) = page.text() {
            let all = text.all();
            let preview: String = all.chars().take(120).collect();
            println!("\n=== 首页文本预览 ===\n{}", preview.replace('\n', " "));
        }
    }

    println!("\n✅ 阶段 2 验证完成");
}
