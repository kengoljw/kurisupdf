//! 中文字体加载（绿色软件友好）。
//! 查找顺序：exe 旁 fonts/ → 源码旁 fonts/ → 系统字体；fonts/ 下 .ttf/.ttc/.otf 都作为 fallback 加载。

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

pub const HEAVY_FAMILY: &str = "heavy";
pub const LIGHT_FAMILY: &str = "text-light";
pub const SONG_FAMILY: &str = "text-song";
pub const FANGSONG_FAMILY: &str = "text-fangsong";
pub const HEI_FAMILY: &str = "text-hei";
pub const KAI_FAMILY: &str = "text-kai";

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
        let mut list = vec![key];
        if let Some(rest) = fonts.families.get(&egui::FontFamily::Proportional) {
            list.extend(rest.clone());
        }
        fonts.families.insert(family.clone(), list);
        return;
    }

    let list = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.families.insert(family, list);
}

/// 注册「标注文字专用」字体族：candidates 第一个可读的当主字体，缺字走默认比例字体链。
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
    let list = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.families.insert(family, list);
}

/// 标注文字可选字体族（细/宋/仿宋/黑/楷）；只用于标注文字，界面字体不变；exe 旁 fonts/ 同名开源字体优先。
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

pub fn setup_chinese_fonts(ctx: &egui::Context) {
    // 字体文件很大，进程内只读取/解析一次；多个测试/多个上下文复用同一份 FontData（Arc 共享）。
    static CACHED: std::sync::OnceLock<egui::FontDefinitions> = std::sync::OnceLock::new();
    let defs = CACHED.get_or_init(build_chinese_fonts);
    ctx.set_fonts(defs.clone());
}

fn build_chinese_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = false;

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            loaded |= load_dir(&mut fonts, &dir.join("fonts"));
        }
    }

    loaded |= load_dir(&mut fonts, &Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts"));

    if let Ok(windir) = std::env::var("WINDIR") {
        let font_dir = PathBuf::from(windir).join("Fonts");
        loaded |= load_file(&mut fonts, &font_dir.join("msyh.ttc"), "msyh");
        loaded |= load_file(&mut fonts, &font_dir.join("simhei.ttf"), "simhei");
        loaded |= load_file(&mut fonts, &font_dir.join("simsun.ttc"), "simsun");
    }

    setup_heavy_family(&mut fonts);
    setup_text_families(&mut fonts);

    let _ = loaded;
    fonts
}
