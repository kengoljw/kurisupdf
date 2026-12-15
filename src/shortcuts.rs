//! 12.8 自定义快捷键：动作表 + 组合键解析 + 配置文件读写。
//!
//! 绿色版原则：配置存在 exe 同目录的 `kurisupdf_keys.conf`（和 `annot_defaults.conf`
//! 一样，不进 APPDATA/注册表）。没改过的动作沿用默认组合键。

use eframe::egui;
use std::path::Path;

/// 可自定义的动作（常见操作 + 浏览/模式快捷键）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Action {
    Copy,
    Paste,
    SelectAll,
    Open,
    Save,
    SaveAs,
    CloseTab,
    NextTab,
    PrevTab,
    Undo,
    Redo,
    Duplicate,
    Help,
    ZoomIn,
    ZoomOut,
    ActualSize,
    FitWidth,
    FitPage,
    RotateView,
    Continuous,
    ToggleSidebar,
    ToggleSymbols,
    ModeSelect,
    ModeHand,
    ModeText,
}

impl Action {
    pub const ALL: [Action; 25] = [
        Action::Copy,
        Action::Paste,
        Action::SelectAll,
        Action::Open,
        Action::Save,
        Action::SaveAs,
        Action::CloseTab,
        Action::NextTab,
        Action::PrevTab,
        Action::Undo,
        Action::Redo,
        Action::Duplicate,
        Action::Help,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ActualSize,
        Action::FitWidth,
        Action::FitPage,
        Action::RotateView,
        Action::Continuous,
        Action::ToggleSidebar,
        Action::ToggleSymbols,
        Action::ModeSelect,
        Action::ModeHand,
        Action::ModeText,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Action::Copy => "copy",
            Action::Paste => "paste",
            Action::SelectAll => "select_all",
            Action::Open => "open",
            Action::Save => "save",
            Action::SaveAs => "save_as",
            Action::CloseTab => "close_tab",
            Action::NextTab => "next_tab",
            Action::PrevTab => "prev_tab",
            Action::Undo => "undo",
            Action::Redo => "redo",
            Action::Duplicate => "duplicate",
            Action::Help => "help",
            Action::ZoomIn => "zoom_in",
            Action::ZoomOut => "zoom_out",
            Action::ActualSize => "actual_size",
            Action::FitWidth => "fit_width",
            Action::FitPage => "fit_page",
            Action::RotateView => "rotate_view",
            Action::Continuous => "continuous",
            Action::ToggleSidebar => "toggle_sidebar",
            Action::ToggleSymbols => "symbols",
            Action::ModeSelect => "mode_select",
            Action::ModeHand => "mode_hand",
            Action::ModeText => "mode_text",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::Copy => "复制（文字或标注）",
            Action::Paste => "粘贴标注",
            Action::SelectAll => "全选我的标注",
            Action::Open => "打开 PDF",
            Action::Save => "保存",
            Action::SaveAs => "另存为（含标注）",
            Action::CloseTab => "关闭当前标签",
            Action::NextTab => "下一个标签",
            Action::PrevTab => "上一个标签",
            Action::Undo => "撤销",
            Action::Redo => "重做",
            Action::Duplicate => "原地复制一份",
            Action::Help => "帮助",
            Action::ZoomIn => "放大",
            Action::ZoomOut => "缩小",
            Action::ActualSize => "实际大小 100%",
            Action::FitWidth => "适应宽度",
            Action::FitPage => "适合整页",
            Action::RotateView => "顺时针旋转视图 90°",
            Action::Continuous => "切换连续滚动模式",
            Action::ToggleSidebar => "切换侧边栏",
            Action::ToggleSymbols => "打开 / 关闭建筑图库",
            Action::ModeSelect => "标注模式",
            Action::ModeHand => "手型模式",
            Action::ModeText => "文字模式",
        }
    }

    /// 默认组合键（`/` 分隔多个等价组合，空串表示默认不绑定）。
    pub fn default_binding(self) -> &'static str {
        match self {
            Action::Copy => "Ctrl+C",
            Action::Paste => "Ctrl+V",
            Action::SelectAll => "Ctrl+A",
            Action::Open => "Ctrl+O",
            Action::Save => "Ctrl+S",
            Action::SaveAs => "Ctrl+Shift+S",
            Action::CloseTab => "Ctrl+W",
            Action::NextTab => "Ctrl+Tab",
            Action::PrevTab => "Ctrl+Shift+Tab",
            Action::Undo => "Ctrl+Z",
            Action::Redo => "Ctrl+Y / Ctrl+Shift+Z",
            Action::Duplicate => "Ctrl+D",
            Action::Help => "F1",
            Action::ZoomIn => "Ctrl+=",
            Action::ZoomOut => "Ctrl+-",
            Action::ActualSize => "Ctrl+0",
            Action::FitWidth => "Ctrl+1",
            Action::FitPage => "Ctrl+2",
            Action::RotateView => "R",
            Action::Continuous => "",
            Action::ToggleSidebar => "",
            Action::ToggleSymbols => "Ctrl+Shift+Y",
            Action::ModeSelect => "G",
            Action::ModeHand => "H",
            Action::ModeText => "F",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(0)
    }
}

/// 一个解析好的组合键（修饰键 + 主键）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Combo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: egui::Key,
}

impl Combo {
    pub fn matches(&self, ctx: &egui::Context) -> bool {
        ctx.input(|i| {
            if !i.key_pressed(self.key) {
                return false;
            }
            let m = i.modifiers;
            m.command == self.ctrl && m.shift == self.shift && m.alt == self.alt
        })
    }

    pub fn label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        parts.push(key_name(self.key));
        parts.join("+")
    }
}

pub(crate) fn key_name(key: egui::Key) -> String {
    match key {
        egui::Key::Plus => "=".to_owned(),
        egui::Key::Equals => "=".to_owned(),
        egui::Key::Minus => "-".to_owned(),
        egui::Key::CloseBracket => "]".to_owned(),
        egui::Key::OpenBracket => "[".to_owned(),
        egui::Key::Backspace => "Backspace".to_owned(),
        egui::Key::Delete => "Delete".to_owned(),
        egui::Key::Tab => "Tab".to_owned(),
        egui::Key::Escape => "Esc".to_owned(),
        egui::Key::Enter => "Enter".to_owned(),
        other => format!("{other:?}"),
    }
}

pub(crate) fn parse_key(tok: &str) -> Option<egui::Key> {
    let t = tok.trim().to_ascii_lowercase();
    let key = match t.as_str() {
        "a" => egui::Key::A,
        "b" => egui::Key::B,
        "c" => egui::Key::C,
        "d" => egui::Key::D,
        "e" => egui::Key::E,
        "f" => egui::Key::F,
        "g" => egui::Key::G,
        "h" => egui::Key::H,
        "i" => egui::Key::I,
        "j" => egui::Key::J,
        "k" => egui::Key::K,
        "l" => egui::Key::L,
        "m" => egui::Key::M,
        "n" => egui::Key::N,
        "o" => egui::Key::O,
        "p" => egui::Key::P,
        "q" => egui::Key::Q,
        "r" => egui::Key::R,
        "s" => egui::Key::S,
        "t" => egui::Key::T,
        "u" => egui::Key::U,
        "v" => egui::Key::V,
        "w" => egui::Key::W,
        "x" => egui::Key::X,
        "y" => egui::Key::Y,
        "z" => egui::Key::Z,
        "0" => egui::Key::Num0,
        "1" => egui::Key::Num1,
        "2" => egui::Key::Num2,
        "3" => egui::Key::Num3,
        "4" => egui::Key::Num4,
        "5" => egui::Key::Num5,
        "6" => egui::Key::Num6,
        "7" => egui::Key::Num7,
        "8" => egui::Key::Num8,
        "9" => egui::Key::Num9,
        "-" => egui::Key::Minus,
        "=" | "+" | "plus" => egui::Key::Equals,
        "[" => egui::Key::OpenBracket,
        "]" => egui::Key::CloseBracket,
        "tab" => egui::Key::Tab,
        "esc" | "escape" => egui::Key::Escape,
        "enter" | "return" => egui::Key::Enter,
        "space" => egui::Key::Space,
        "delete" | "del" => egui::Key::Delete,
        "backspace" => egui::Key::Backspace,
        "home" => egui::Key::Home,
        "end" => egui::Key::End,
        "pageup" => egui::Key::PageUp,
        "pagedown" => egui::Key::PageDown,
        "left" => egui::Key::ArrowLeft,
        "right" => egui::Key::ArrowRight,
        "up" => egui::Key::ArrowUp,
        "down" => egui::Key::ArrowDown,
        "f1" => egui::Key::F1,
        "f2" => egui::Key::F2,
        "f3" => egui::Key::F3,
        "f4" => egui::Key::F4,
        "f5" => egui::Key::F5,
        "f6" => egui::Key::F6,
        "f7" => egui::Key::F7,
        "f8" => egui::Key::F8,
        "f9" => egui::Key::F9,
        "f10" => egui::Key::F10,
        "f11" => egui::Key::F11,
        "f12" => egui::Key::F12,
        _ => return None,
    };
    Some(key)
}

/// 解析 "Ctrl+Shift+S" / "F1" 这样的组合键文本。
pub(crate) fn parse_combo(text: &str) -> Option<Combo> {
    let parts: Vec<&str> = text.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    for p in &parts[..parts.len() - 1] {
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" => ctrl = true,
            "shift" => shift = true,
            "alt" | "option" => alt = true,
            _ => return None,
        }
    }
    let key = parse_key(parts[parts.len() - 1])?;
    Some(Combo {
        ctrl,
        shift,
        alt,
        key,
    })
}

fn parse_binding(text: &str) -> Vec<Combo> {
    text.split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(parse_combo)
        .collect()
}

/// 一组动作的当前组合键。保持固定顺序（`Action::ALL`）。
#[derive(Clone)]
pub(crate) struct ShortcutMap {
    combos: Vec<Vec<Combo>>,
}

impl Default for ShortcutMap {
    fn default() -> Self {
        Self::new()
    }
}

impl ShortcutMap {
    pub fn new() -> Self {
        let combos = Action::ALL
            .iter()
            .map(|a| parse_binding(a.default_binding()))
            .collect();
        Self { combos }
    }

    pub fn combos(&self, action: Action) -> &[Combo] {
        self.combos
            .get(action.index())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn matches(&self, ctx: &egui::Context, action: Action) -> bool {
        self.combos(action).iter().any(|c| c.matches(ctx))
    }

    pub fn display(&self, action: Action) -> String {
        let c = self.combos(action);
        if c.is_empty() {
            "未绑定".to_owned()
        } else {
            c.iter()
                .map(Combo::label)
                .collect::<Vec<_>>()
                .join(" / ")
        }
    }

    pub fn combos_text(&self, action: Action) -> String {
        self.combos(action)
            .iter()
            .map(Combo::label)
            .collect::<Vec<_>>()
            .join(" / ")
    }

    /// 改某个动作的组合键（替换为新的一组）；其它动作里相同的组合会被移除，避免冲突。
    pub fn set(&mut self, action: Action, combos: Vec<Combo>) {
        let idx = action.index();
        for (i, list) in self.combos.iter_mut().enumerate() {
            if i != idx {
                list.retain(|c| !combos.contains(c));
            }
        }
        if let Some(slot) = self.combos.get_mut(idx) {
            *slot = combos;
        }
    }

    pub fn reset_defaults(&mut self) {
        *self = Self::new();
    }

    /// 从 `kurisupdf_keys.conf` 读覆盖项；读不到/行坏掉都退回默认（不影响启动）。
    pub fn load(path: Option<&Path>) -> Self {
        let mut map = Self::new();
        let Some(path) = path else { return map };
        let Ok(text) = std::fs::read_to_string(path) else {
            return map;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((id, val)) = line.split_once('=') else {
                continue;
            };
            let id = id.trim();
            let val = val.trim();
            if let Some(action) = Action::ALL.iter().copied().find(|a| a.id() == id) {
                if val.is_empty() {
                    if let Some(slot) = map.combos.get_mut(action.index()) {
                        slot.clear();
                    }
                } else {
                    let combos = parse_binding(val);
                    if !combos.is_empty() {
                        map.set(action, combos);
                    }
                }
            }
        }
        map
    }

    /// 写回配置文件（先写 `.tmp` 再改名，写一半崩不会留下残文件）。
    pub fn save(&self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else {
            return Err("找不到配置目录".to_owned());
        };
        let mut out = String::from("# kurisupdf 自定义快捷键（空 = 不绑定；多个组合用 / 分隔）\n");
        for a in Action::ALL {
            out.push_str(&format!("{} = {}\n", a.id(), self.combos_text(a)));
        }
        let tmp = path.with_extension("conf.tmp");
        std::fs::write(&tmp, out).map_err(|e| format!("写入失败：{e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("保存失败：{e}"))?;
        Ok(())
    }

    /// 读取本帧按下的主键（用于"按下新快捷键"的捕获界面）。
    pub fn capture_key(ctx: &egui::Context) -> Option<(egui::Key, egui::Modifiers)> {
        ctx.input(|i| {
            i.events.iter().find_map(|e| {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = e
                {
                    Some((*key, *modifiers))
                } else {
                    None
                }
            })
        })
    }
}

/// 把捕获到的按键转成 Combo（Esc 取消、Backspace 清除由调用方先处理）。
pub(crate) fn combo_from_capture(key: egui::Key, m: egui::Modifiers) -> Combo {
    Combo {
        ctrl: m.command || m.ctrl,
        shift: m.shift,
        alt: m.alt,
        key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_label_roundtrip() {
        let c = parse_combo("Ctrl+Shift+S").unwrap();
        assert!(c.ctrl && c.shift && !c.alt && c.key == egui::Key::S);
        assert_eq!(c.label(), "Ctrl+Shift+S");
        let f1 = parse_combo("F1").unwrap();
        assert!(!f1.ctrl && f1.key == egui::Key::F1);
        assert_eq!(f1.label(), "F1");
        let plus = parse_combo("Ctrl+=").unwrap();
        assert_eq!(plus.key, egui::Key::Equals);
        assert!(parse_combo("Ctrl+Nope").is_none());
        assert!(parse_combo("").is_none());
    }

    #[test]
    fn defaults_include_mode_and_save_keys() {
        let map = ShortcutMap::new();
        assert_eq!(map.combos_text(Action::Save), "Ctrl+S");
        assert_eq!(map.combos_text(Action::ModeSelect), "G");
        assert_eq!(map.combos_text(Action::ModeHand), "H");
        assert_eq!(map.combos_text(Action::ModeText), "F");
        assert_eq!(map.combos_text(Action::Continuous), "");
        assert_eq!(map.display(Action::Continuous), "未绑定");
        // 重做默认有两个组合
        assert_eq!(map.combos_text(Action::Redo), "Ctrl+Y / Ctrl+Shift+Z");
    }

    #[test]
    fn set_moves_combo_and_removes_conflicts() {
        let mut map = ShortcutMap::new();
        let c = parse_combo("Ctrl+Shift+H").unwrap();
        map.set(Action::Help, vec![c]);
        assert_eq!(map.combos_text(Action::Help), "Ctrl+Shift+H");
        // 把同一个组合给另一个动作：旧主人身上的要移除
        map.set(Action::ModeHand, vec![c]);
        assert_eq!(map.combos_text(Action::Help), "");
        assert_eq!(map.combos_text(Action::ModeHand), "Ctrl+Shift+H");
        // 清空
        map.set(Action::ModeHand, vec![]);
        assert_eq!(map.display(Action::ModeHand), "未绑定");
    }

    #[test]
    fn save_and_load_roundtrip_on_disk() {
        let path = std::env::temp_dir()
            .join(format!("kurisu_keys_{}.conf", std::process::id()));
        let mut map = ShortcutMap::new();
        map.set(Action::RotateView, vec![parse_combo("Ctrl+R").unwrap()]);
        map.set(Action::Continuous, vec![]);
        map.save(Some(&path)).unwrap();
        let loaded = ShortcutMap::load(Some(&path));
        assert_eq!(loaded.combos_text(Action::RotateView), "Ctrl+R");
        assert_eq!(loaded.combos_text(Action::Continuous), "");
        assert_eq!(loaded.combos_text(Action::Save), "Ctrl+S", "没改的仍用默认");
        let _ = std::fs::remove_file(&path);
    }
}
