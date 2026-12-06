//! 中文字体加载（绿色软件友好）。
//!
//! 查找顺序：
//! 1. 可执行文件旁的 `fonts/` 目录（绿色软件自带字体，优先）
//! 2. 项目源码旁的 `fonts/` 目录（开发时）
//! 3. 系统 `%WINDIR%\Fonts` 下的微软雅黑/黑体/宋体（兜底）
//!
//! `fonts/` 目录下所有 `.ttf` / `.ttc` / `.otf` 都会作为中文字形 fallback 加载，
//! 用户放入任意开源字体（如 Noto Sans SC）即可，无需改动代码。

use eframe::egui;
use std::path::{Path, PathBuf};

fn is_font_file(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase()),
        Some(ext) if ext == "ttf" || ext == "ttc" || ext == "otf"
    )
}

/// 加载某个目录下的全部字体文件作为 fallback。返回是否加载了至少一个。
fn load_dir(fonts: &mut egui::FontDefinitions, dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };

    let mut any = false;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_font_file(&path) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let key = stem.to_ascii_lowercase();
        if fonts.font_data.contains_key(&key) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            fonts.font_data.insert(
                key.clone(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push(key.clone());
            }
            any = true;
        }
    }
    any
}

/// 加载单个指定字体文件。返回是否成功。
fn load_file(fonts: &mut egui::FontDefinitions, path: &Path, name: &str) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let key = name.to_ascii_lowercase();
    if fonts.font_data.contains_key(&key) {
        return true;
    }
    fonts.font_data.insert(
        key.clone(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push(key.clone());
    }
    true
}

/// 面积标注用的粗黑字体族名。
pub const HEAVY_FAMILY: &str = "heavy";

/// 尝试加载 Arial Black，注册成单独的字体族 `heavy`（面积标注默认用它）。
fn setup_heavy_family(fonts: &mut egui::FontDefinitions) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("fonts").join("ariblk.ttf"));
            candidates.push(dir.join("fonts").join("arialbd.ttf"));
        }
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fonts")
            .join("ariblk.ttf"),
    );
    if let Ok(windir) = std::env::var("WINDIR") {
        let dir = PathBuf::from(windir).join("Fonts");
        candidates.push(dir.join("ariblk.ttf"));
        candidates.push(dir.join("ariblk.ttc"));
        // 没有 Arial Black 就退到 Arial 粗体
        candidates.push(dir.join("arialbd.ttf"));
    }

    let family = egui::FontFamily::Name(std::sync::Arc::from(HEAVY_FAMILY));
    for path in &candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let key = "heavy".to_string();
        fonts.font_data.insert(
            key.clone(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        // 中文还是靠 fallback 链：把默认比例字体整条接在后面
        let mut list = vec![key];
        if let Some(rest) = fonts.families.get(&egui::FontFamily::Proportional) {
            list.extend(rest.clone());
        }
        fonts.families.insert(family.clone(), list);
        return;
    }

    // 一个都没找到：让 heavy 就等于默认字体，字体族名仍然可用
    let list = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.families.insert(family, list);
}

/// 给 egui 上下文加载中文字体 fallback。英文仍用 egui 默认字体。
pub fn setup_chinese_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = false;

    // 1. exe 旁 fonts/（绿色软件运行时）
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            loaded |= load_dir(&mut fonts, &dir.join("fonts"));
        }
    }

    // 2. 开发时：源码目录 fonts/
    loaded |= load_dir(&mut fonts, &Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts"));

    // 3. 系统字体兜底：只加载常见的几个中文字体
    if let Ok(windir) = std::env::var("WINDIR") {
        let font_dir = PathBuf::from(windir).join("Fonts");
        loaded |= load_file(&mut fonts, &font_dir.join("msyh.ttc"), "msyh");
        loaded |= load_file(&mut fonts, &font_dir.join("simhei.ttf"), "simhei");
        loaded |= load_file(&mut fonts, &font_dir.join("simsun.ttc"), "simsun");
    }

    setup_heavy_family(&mut fonts);

    let _ = loaded;
    ctx.set_fonts(fonts);
}
