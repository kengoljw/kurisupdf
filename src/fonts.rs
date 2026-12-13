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

/// 面积标注用的粗黑体族名。
pub const HEAVY_FAMILY: &str = "heavy";
/// 标注文字可选字体族的族名（`Style::text_font`，见 `annotations::TextFont`）。
pub const LIGHT_FAMILY: &str = "text-light";
pub const SONG_FAMILY: &str = "text-song";
pub const FANGSONG_FAMILY: &str = "text-fangsong";
pub const HEI_FAMILY: &str = "text-hei";
pub const KAI_FAMILY: &str = "text-kai";

/// 尝试加载 Arial Black，注册成单独的字体族 `heavy`（面积标注默认用它）。
fn setup_heavy_family(fonts: &mut egui::FontDefinitions) {
    let want_black = std::env::var("KURISU_HEAVY")
        .map(|v| v.eq_ignore_ascii_case("black"))
        .unwrap_or(false);
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("fonts").join("arialbd.ttf"));
            candidates.push(dir.join("fonts").join("ariblk.ttf"));
        }
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fonts")
            .join("arialbd.ttf"),
    );
    if let Ok(windir) = std::env::var("WINDIR") {
        let dir = PathBuf::from(windir).join("Fonts");
        if want_black {
            candidates.push(dir.join("ariblk.ttf"));
            candidates.push(dir.join("ariblk.ttc"));
        }
        candidates.push(dir.join("arialbd.ttf"));
        // 兜底：真的没有 Arial Bold 时再用 Black
        candidates.push(dir.join("ariblk.ttf"));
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

/// 注册一族"标注文字专用"字体：`candidates` 里第一个能读到的当主字体，
/// 其余字形（缺字、图标）接着走默认比例字体那条链。
fn register_text_family(
    fonts: &mut egui::FontDefinitions,
    family_name: &'static str,
    candidates: &[PathBuf],
) {
    let family = egui::FontFamily::Name(std::sync::Arc::from(family_name));
    for path in candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let key = family_name.to_string();
        fonts.font_data.insert(
            key.clone(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        let mut list = vec![key];
        if let Some(rest) = fonts.families.get(&egui::FontFamily::Proportional) {
            list.extend(rest.clone());
        }
        fonts.families.insert(family, list);
        return;
    }
    // 一个都没找到：这族就等于默认字体（族名仍然可用，只是看不出差别）
    let list = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.families.insert(family, list);
}

/// 标注文字可选的几族字体（细体/宋体/仿宋/黑体/楷体）。
///
/// 只给**标注文字**用（`Style::text_font`），界面本身不动——界面字变细会难认。
/// 绿色版可以往 exe 旁的 `fonts/` 里放同名开源字体，会优先用。
fn setup_text_families(fonts: &mut egui::FontDefinitions) {
    let mut win_fonts: Option<PathBuf> = None;
    if let Ok(windir) = std::env::var("WINDIR") {
        win_fonts = Some(PathBuf::from(windir).join("Fonts"));
    }
    let exe_fonts = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("fonts")));
    let dev_fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let dirs: Vec<&Path> = [exe_fonts.as_deref(), Some(dev_fonts.as_path()), win_fonts.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let pick = |names: &[&str]| -> Vec<PathBuf> {
        let mut v = Vec::new();
        for name in names {
            for dir in &dirs {
                v.push(dir.join(name));
            }
        }
        v
    };
    // 细体：自带的 Light 优先，然后等线 Light / 雅黑 Light
    register_text_family(
        fonts,
        LIGHT_FAMILY,
        &pick(&[
            "NotoSansSC-Light.otf",
            "SourceHanSansSC-Light.otf",
            "Dengl.ttf",
            "msyhl.ttc",
            "Deng.ttf",
        ]),
    );
    register_text_family(fonts, SONG_FAMILY, &pick(&["simsun.ttc", "SimSun.ttf"]));
    register_text_family(fonts, FANGSONG_FAMILY, &pick(&["simfang.ttf", "FangSong.ttf"]));
    register_text_family(fonts, HEI_FAMILY, &pick(&["simhei.ttf", "SimHei.ttf"]));
    register_text_family(fonts, KAI_FAMILY, &pick(&["simkai.ttf", "KaiTi.ttf"]));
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
    setup_text_families(&mut fonts);

    let _ = loaded;
    ctx.set_fonts(fonts);
}
