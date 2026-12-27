//! 用户偏好（缩放预设等）：存 exe 同目录 `kurisupdf.conf`，不写注册表/APPDATA。

use std::collections::HashMap;
use std::path::Path;

/// 默认缩放预设（倍数）：50% / 75% / 100% / 150% / 200% / 400% / 800% / 1200%。
pub const DEFAULT_ZOOM_PRESETS: [f32; 8] = [0.5, 0.75, 1.0, 1.5, 2.0, 4.0, 8.0, 12.0];

/// 解析逗号/空格/分号分隔的百分比列表，如 `50, 75, 100, 150`。
/// 非法项忽略；范围 5%–5000%；排序去重；一项都没有时返回默认预设。
pub fn parse_zoom_presets(text: &str) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let p = part.trim().trim_end_matches('%');
        if p.is_empty() {
            continue;
        }
        let Ok(v) = p.parse::<f32>() else { continue };
        if !v.is_finite() || !(5.0..=5000.0).contains(&v) {
            continue;
        }
        let s = (v / 100.0 * 100.0).round() / 100.0;
        if !out.iter().any(|x| (x - s).abs() < 1e-4) {
            out.push(s);
        }
        if out.len() >= 24 {
            break;
        }
    }
    if out.is_empty() {
        return DEFAULT_ZOOM_PRESETS.to_vec();
    }
    out.sort_by(|a, b| a.total_cmp(b));
    out
}

/// 预设列表 → 配置文件里的百分比文本（如 `50,75,100`）。
pub fn format_zoom_presets(v: &[f32]) -> String {
    v.iter()
        .map(|s| {
            let p = s * 100.0;
            if (p - p.round()).abs() < 0.05 {
                format!("{:.0}", p)
            } else {
                format!("{:.1}", p)
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// 从配置文件读 `zoom_presets=` 一行；文件缺失/行缺失/全坏都回默认。
pub fn load_zoom_presets(path: &Path) -> Vec<f32> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return DEFAULT_ZOOM_PRESETS.to_vec();
    };
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("zoom_presets=") {
            return parse_zoom_presets(rest);
        }
    }
    DEFAULT_ZOOM_PRESETS.to_vec()
}

/// 保存缩放预设；保留文件里的其它行，只替换/追加 `zoom_presets=`。
pub fn save_zoom_presets(path: &Path, v: &[f32]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| !l.trim_start().starts_with("zoom_presets="))
        .map(str::to_owned)
        .collect();
    lines.push(format!("zoom_presets={}", format_zoom_presets(v)));
    std::fs::write(path, lines.join("\n") + "\n")
        .map_err(|e| format!("写配置失败：{e}"))
}

/// 从配置读各符号的默认放置尺寸（pt）：`symbol_defaults=id:W,H;id2:W,H`。
pub fn load_symbol_defaults(path: &Path) -> HashMap<String, (f32, f32)> {
    let mut out = HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("symbol_defaults=") else {
            continue;
        };
        for item in rest.split(';') {
            let Some((id, wh)) = item.split_once(':') else {
                continue;
            };
            let Some((w, h)) = wh.split_once(',') else {
                continue;
            };
            let (Ok(w), Ok(h)) = (w.trim().parse::<f32>(), h.trim().parse::<f32>()) else {
                continue;
            };
            if id.trim().is_empty() || w <= 0.0 || h <= 0.0 || !w.is_finite() || !h.is_finite() {
                continue;
            }
            out.insert(String::from(id.trim()), (w, h));
        }
    }
    out
}

/// 保存/清除某个符号的默认尺寸（写入 `symbol_defaults=` 一行，保留其它配置）。
pub fn save_symbol_default(
    path: &Path,
    id: &str,
    size: Option<(f32, f32)>,
) -> Result<(), String> {
    let mut map = load_symbol_defaults(path);
    match size {
        Some((w, h)) if w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() => {
            map.insert(String::from(id), (w, h));
        }
        _ => {
            map.remove(id);
        }
    }
    let mut entries: Vec<(&String, &(f32, f32))> = map.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    let val = entries
        .iter()
        .map(|(k, (w, h))| format!("{k}:{w:.3},{h:.3}"))
        .collect::<Vec<_>>()
        .join(";");
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| !l.trim_start().starts_with("symbol_defaults="))
        .map(str::to_owned)
        .collect();
    if !val.is_empty() {
        lines.push(format!("symbol_defaults={val}"));
    }
    std::fs::write(path, lines.join("\n") + "\n").map_err(|e| format!("写配置失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes_presets() {
        assert_eq!(
            parse_zoom_presets("150, 50, 100%, 100, abc, 2, 9999"),
            vec![0.5, 1.0, 1.5]
        );
        assert_eq!(parse_zoom_presets(""), DEFAULT_ZOOM_PRESETS.to_vec());
        assert_eq!(parse_zoom_presets("bogus"), DEFAULT_ZOOM_PRESETS.to_vec());
    }

    #[test]
    fn formats_presets_as_percent() {
        assert_eq!(format_zoom_presets(&[0.5, 0.75, 1.0, 12.0]), "50,75,100,1200");
    }

    #[test]
    fn save_and_load_roundtrip_keeps_other_lines() {
        let dir = std::env::temp_dir().join(format!("kurisu_prefs_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("kurisupdf.conf");
        let _ = std::fs::write(&path, "other=1\nzoom_presets=10\n");
        save_zoom_presets(&path, &[0.5, 1.0, 2.0]).unwrap();
        assert_eq!(load_zoom_presets(&path), vec![0.5, 1.0, 2.0]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("other=1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn symbol_defaults_roundtrip_and_remove() {
        let dir = std::env::temp_dir().join(format!("kurisu_prefs_sym_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("kurisupdf.conf");
        let _ = std::fs::write(&path, "zoom_presets=50,100\n");
        save_symbol_default(&path, "yq-elevation", Some((57.0, 29.5))).unwrap();
        let m = load_symbol_defaults(&path);
        assert_eq!(m.get("yq-elevation"), Some(&(57.0, 29.5)));
        assert_eq!(load_zoom_presets(&path), vec![0.5, 1.0]);
        save_symbol_default(&path, "yq-elevation", None).unwrap();
        assert!(load_symbol_defaults(&path).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
