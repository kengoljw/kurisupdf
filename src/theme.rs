//! 配色：浅栗色主题（默认）+ 深栗色（夜间）。
//! 只在 `apply()` 里改，界面代码不出现任何具体色值。

use eframe::egui;

const LIGHT_CANVAS: egui::Color32 = paler(egui::Color32::from_rgb(0xD9, 0xC3, 0xAC), PALE);
const LIGHT_PANEL: egui::Color32 = paler(egui::Color32::from_rgb(0xE7, 0xD3, 0xBE), PALE);
const LIGHT_WINDOW: egui::Color32 = paler(egui::Color32::from_rgb(0xF3, 0xE6, 0xD8), PALE);
const CHESTNUT_DEEP: egui::Color32 = egui::Color32::from_rgb(0x9C, 0x4A, 0x28);
const CHESTNUT_LINK: egui::Color32 = egui::Color32::from_rgb(0x86, 0x5A, 0x2C);
/// 滑竿轨道：浅栗色，和浅色窗/面板拉开对比，整条总长一眼可见。
const LIGHT_SLIDER_RAIL: egui::Color32 = egui::Color32::from_rgb(0xC9, 0xA0, 0x7C);

const DARK_CANVAS: egui::Color32 = egui::Color32::from_rgb(0x1A, 0x13, 0x10);
const CHESTNUT_BRIGHT: egui::Color32 = egui::Color32::from_rgb(0xC8, 0x7A, 0x4E);
const CHESTNUT_AMBER: egui::Color32 = egui::Color32::from_rgb(0xE0, 0xA0, 0x6A);
/// 深色主题下的滑竿轨道（浅栗色提亮，避免和深色窗口融在一起）。
const DARK_SLIDER_RAIL: egui::Color32 = egui::Color32::from_rgb(0x6E, 0x4A, 0x33);

const fn mix_white(v: u8, n: u32) -> u8 {
    (((v as u32) * (8 - n) + 255 * n) / 8) as u8
}

const fn paler(c: egui::Color32, n: u32) -> egui::Color32 {
    egui::Color32::from_rgb(mix_white(c.r(), n), mix_white(c.g(), n), mix_white(c.b(), n))
}

const PALE: u32 = 4;

pub fn apply(ctx: &egui::Context, dark: bool) {
    let mut v = if dark {
        visuals_dark()
    } else {
        visuals_light()
    };
    v.text_cursor.stroke.color = v.selection.bg_fill;
    // 注意：egui 用 selection.stroke.color 画选中文字的前景色，
    // 所以它必须在 visuals_light/dark 里设成与选区底色反差足够的颜色，不能跟着底色走。

    ctx.set_visuals(v);
    let mut style = (*ctx.style_of(egui::Theme::from_dark_mode(dark))).clone();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(7.0, 3.0);
    style.spacing.window_margin = egui::Margin::same(8);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.interact_size.y = 22.0;
    ctx.set_style_of(egui::Theme::from_dark_mode(dark), style);
}

fn visuals_light() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.panel_fill = LIGHT_PANEL;
    v.window_fill = LIGHT_WINDOW;
    v.extreme_bg_color = LIGHT_CANVAS;
    v.faint_bg_color = paler(egui::Color32::from_rgb(0xF0, 0xDF, 0xCB), PALE);
    // 文字不调淡：底色变浅后对比度本来就更好
    v.override_text_color = Some(egui::Color32::from_rgb(0x33, 0x24, 0x1A));
    v.hyperlink_color = CHESTNUT_LINK;
    v.warn_fg_color = CHESTNUT_LINK;
    v.error_fg_color = CHESTNUT_DEEP;

    v.widgets.noninteractive.bg_fill = LIGHT_PANEL;
    v.widgets.noninteractive.weak_bg_fill = LIGHT_PANEL;
    v.widgets.noninteractive.bg_stroke =
        egui::Stroke::new(1.0, paler(egui::Color32::from_rgb(0xBD, 0xA1, 0x84), PALE));
    v.widgets.noninteractive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0x6B, 0x52, 0x3C));

    // egui 的滑竿轨道取自 widgets.inactive.bg_fill：用浅栗色填充整条轨道
    v.widgets.inactive.bg_fill = LIGHT_SLIDER_RAIL;
    v.widgets.inactive.weak_bg_fill = paler(egui::Color32::from_rgb(0xEA, 0xD8, 0xC4), PALE);
    v.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0, paler(egui::Color32::from_rgb(0xD0, 0xB8, 0x9E), PALE));
    v.widgets.inactive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0x3D, 0x2B, 0x1E));

    v.widgets.hovered.bg_fill = paler(egui::Color32::from_rgb(0xD3, 0xB7, 0x9C), PALE);
    v.widgets.hovered.weak_bg_fill = paler(egui::Color32::from_rgb(0xDD, 0xC4, 0xA9), PALE);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, CHESTNUT_DEEP);
    v.widgets.hovered.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0x24, 0x18, 0x10));

    v.widgets.active.bg_fill = paler(egui::Color32::from_rgb(0xE3, 0xC0, 0xA2), PALE);
    v.widgets.active.weak_bg_fill = paler(egui::Color32::from_rgb(0xE9, 0xC9, 0xAE), PALE);
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0, CHESTNUT_DEEP);
    v.widgets.active.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0x1F, 0x14, 0x0D));

    v.widgets.open.bg_fill = paler(egui::Color32::from_rgb(0xE0, 0xCB, 0xB4), PALE);
    v.widgets.open.weak_bg_fill = paler(egui::Color32::from_rgb(0xEA, 0xD8, 0xC4), PALE);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0, CHESTNUT_DEEP);

    v.selection.bg_fill = CHESTNUT_DEEP;
    // 深底选区配浅色文字（选中文字反色），否则同色文字会看不清
    v.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(0xFF, 0xF8, 0xF2));
    v.window_stroke = egui::Stroke::new(1.0, paler(egui::Color32::from_rgb(0xBD, 0xA1, 0x84), PALE));
    v.menu_corner_radius = 6.into();
    v.window_corner_radius = 8.into();
    v
}

fn visuals_dark() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = egui::Color32::from_rgb(0x25, 0x1B, 0x16);
    v.window_fill = egui::Color32::from_rgb(0x2C, 0x20, 0x1A);
    v.extreme_bg_color = DARK_CANVAS;
    v.faint_bg_color = egui::Color32::from_rgb(0x30, 0x24, 0x1D);
    v.override_text_color = Some(egui::Color32::from_rgb(0xF1, 0xE3, 0xD4));
    v.hyperlink_color = CHESTNUT_AMBER;
    v.warn_fg_color = CHESTNUT_AMBER;
    v.error_fg_color = CHESTNUT_BRIGHT;

    v.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(0x25, 0x1B, 0x16);
    v.widgets.noninteractive.weak_bg_fill = egui::Color32::from_rgb(0x25, 0x1B, 0x16);
    v.widgets.noninteractive.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0x45, 0x33, 0x27));
    v.widgets.noninteractive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0xC2, 0xA8, 0x90));

    // 滑竿轨道（深色主题）：浅栗色提亮，整条总长清晰可见
    v.widgets.inactive.bg_fill = DARK_SLIDER_RAIL;
    v.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(0x33, 0x25, 0x1C);
    v.widgets.inactive.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0x43, 0x31, 0x26));
    v.widgets.inactive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0xE4, 0xD3, 0xC1));

    v.widgets.hovered.bg_fill = egui::Color32::from_rgb(0x46, 0x32, 0x27);
    v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(0x40, 0x2E, 0x23);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, CHESTNUT_BRIGHT);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);

    v.widgets.active.bg_fill = egui::Color32::from_rgb(0x5C, 0x40, 0x2F);
    v.widgets.active.weak_bg_fill = egui::Color32::from_rgb(0x54, 0x3A, 0x2B);
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0, CHESTNUT_BRIGHT);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);

    v.widgets.open.bg_fill = egui::Color32::from_rgb(0x38, 0x29, 0x1F);
    v.widgets.open.weak_bg_fill = egui::Color32::from_rgb(0x33, 0x25, 0x1C);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0, CHESTNUT_BRIGHT);

    v.selection.bg_fill = CHESTNUT_BRIGHT;
    // 浅亮底选区配深色文字（选中文字反色）
    v.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(0x1F, 0x14, 0x0D));
    v.window_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(0x45, 0x33, 0x27));
    v.menu_corner_radius = 6.into();
    v.window_corner_radius = 8.into();
    v
}

/// 画布渲染提示块颜色（按主题分支，深色下不能出现亮白贴片）。
pub fn hint_bg(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgba_unmultiplied(0x3A, 0x2C, 0x23, 246)
    } else {
        egui::Color32::from_rgba_unmultiplied(255, 248, 244, 246)
    }
}

pub fn hint_border(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0xC8, 0x7A, 0x4E)
    } else {
        egui::Color32::from_rgb(190, 122, 96)
    }
}

pub fn hint_text(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0xF1, 0xE3, 0xD4)
    } else {
        egui::Color32::from_rgb(120, 72, 56)
    }
}

pub fn hint_subtext(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0xC2, 0xA8, 0x90)
    } else {
        egui::Color32::from_rgb(107, 82, 60)
    }
}

pub fn spinner_bg(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0x2C, 0x20, 0x1A)
    } else {
        egui::Color32::from_gray(255)
    }
}

pub fn region_hint_bg(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgba_unmultiplied(0x3A, 0x2C, 0x23, 230)
    } else {
        egui::Color32::from_rgba_unmultiplied(255, 250, 240, 230)
    }
}

pub fn region_hint_text(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0xE8, 0xD6, 0xB8)
    } else {
        egui::Color32::from_rgb(120, 96, 60)
    }
}

pub fn error_bg(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgba_unmultiplied(0x2C, 0x20, 0x1A, 230)
    } else {
        egui::Color32::from_black_alpha(190)
    }
}

pub fn error_text(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0xFF, 0xB0, 0xA6)
    } else {
        egui::Color32::from_rgb(240, 150, 140)
    }
}

pub fn panel_rgb(dark: bool) -> (u8, u8, u8) {
    let v = if dark { visuals_dark() } else { visuals_light() };
    let c = v.panel_fill;
    (c.r(), c.g(), c.b())
}

pub fn text_rgb(dark: bool) -> (u8, u8, u8) {
    let v = if dark { visuals_dark() } else { visuals_light() };
    let c = v.override_text_color.unwrap_or(egui::Color32::WHITE);
    (c.r(), c.g(), c.b())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: egui::Color32) -> f32 {
        let f = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }

    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let (x, y) = (luminance(a) + 0.05, luminance(b) + 0.05);
        if x > y {
            x / y
        } else {
            y / x
        }
    }

    /// 强调色必须在深/浅底色上都看得清（对比度够），否则按钮会"消失"。
    #[test]
    fn accent_is_readable_on_panels() {
        let dark = visuals_dark();
        let light = visuals_light();
        assert!(
            contrast(dark.selection.bg_fill, dark.panel_fill) > 2.5,
            "深色强调色对比度太低"
        );
        assert!(
            contrast(light.selection.bg_fill, light.panel_fill) > 2.5,
            "浅色强调色对比度太低"
        );
        let text_color = |v: &egui::Visuals| {
            v.override_text_color
                .unwrap_or(v.widgets.inactive.fg_stroke.color)
        };
        assert!(contrast(text_color(&dark), dark.panel_fill) > 7.0);
        assert!(contrast(text_color(&light), light.panel_fill) > 7.0);
    }

    /// 选中文字颜色必须与选区底色有足够对比（egui 用 selection.stroke.color 画选中文字）。
    #[test]
    fn selected_text_has_contrast_against_selection_background() {
        for (name, v) in [("light", visuals_light()), ("dark", visuals_dark())] {
            let c = contrast(v.selection.stroke.color, v.selection.bg_fill);
            assert!(
                c >= 4.5,
                "{name} 主题选中文字对比度只有 {c:.2}，应 >= 4.5"
            );
        }
    }

    /// 两套都是"栗色系"：色相集中在暖褐（20°–35°），不能偏回红色或灰色。
    #[test]
    fn palettes_are_chestnut_hued() {
        let hue_of = |c: egui::Color32| {
            let (r, g, b) = (c.r() as f32, c.g() as f32, c.b() as f32);
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let d = max - min;
            if d < 1.0 {
                return 0.0;
            }
            let h = if (max - r).abs() < 0.5 {
                60.0 * (((g - b) / d) % 6.0)
            } else if (max - g).abs() < 0.5 {
                60.0 * ((b - r) / d + 2.0)
            } else {
                60.0 * ((r - g) / d + 4.0)
            };
            (h + 360.0) % 360.0
        };
        for v in [visuals_light(), visuals_dark()] {
            for (name, c) in [
                ("画布", v.extreme_bg_color),
                ("面板", v.panel_fill),
                ("强调", v.selection.bg_fill),
            ] {
                let h = hue_of(c);
                assert!(
                    (10.0..=40.0).contains(&h),
                    "{name} 的色相 {h:.0}° 不是栗色系（应在 10°–40°）"
                );
            }
        }
    }
    /// 回归：提示块文字/背景在深/浅主题均达 WCAG AA，深色背景必须是暗色。
    #[test]
    fn hint_colors_are_readable_in_both_themes() {
        for dark in [false, true] {
            let bg = hint_bg(dark);
            let text = hint_text(dark);
            let sub = hint_subtext(dark);
            assert!(
                contrast(text, bg) >= 4.5,
                "dark={dark} 主文字对比度 {:.2} 不足 4.5",
                contrast(text, bg)
            );
            assert!(
                contrast(sub, bg) >= 4.5,
                "dark={dark} 副文字对比度 {:.2} 不足 4.5",
                contrast(sub, bg)
            );
        }
        let dark_bg = hint_bg(true);
        assert!(
            luminance(dark_bg) < 0.10,
            "深色提示背景太亮（亮度 {:.3}），会出现亮白块",
            luminance(dark_bg)
        );
        assert!(
            contrast(spinner_bg(true), visuals_dark().extreme_bg_color) < 3.0,
            "深色转圈底色不能是刺眼的亮色"
        );
        // 回归：徽标与自动保存失败提示条在两套主题下都要清晰，深色模式不能写死浅底/黑底。
        for dark in [false, true] {
            assert!(
                contrast(region_hint_text(dark), region_hint_bg(dark)) >= 4.5,
                "dark={dark} 区域徽标对比度 {:.2} 不足 4.5",
                contrast(region_hint_text(dark), region_hint_bg(dark))
            );
            assert!(
                contrast(error_text(dark), error_bg(dark)) >= 4.5,
                "dark={dark} 自动保存错误条对比度 {:.2} 不足 4.5",
                contrast(error_text(dark), error_bg(dark))
            );
        }
        assert!(
            luminance(region_hint_bg(true)) < 0.10,
            "深色区域徽标背景太亮（亮度 {:.3}）",
            luminance(region_hint_bg(true))
        );
        assert!(
            luminance(error_bg(true)) < 0.10,
            "深色错误提示条背景太亮（亮度 {:.3}）",
            luminance(error_bg(true))
        );
    }

}
