//! 统一属性悬浮窗的“按对象类型分页”框架。
//!
//! 画布上任何被选中的对象都只使用**同一个**属性悬浮窗；窗口内先画对象专属属性区
//! （由 `PropsKind` 实现），再画通用样式区（描边、线型、旋转、图层等）。
//! 以后要改某类对象的属性，只需新增一个 `PropsKind` 实现并在 `props_kind_for` 里分派。

use crate::PdfApp;
use eframe::egui;
use kurisupdf::annotations::{Annotation, Pt, Shape};

/// 一类对象在统一属性窗里的专属属性页。
pub(crate) trait PropsKind {
    /// 专属属性区占用的额外高度（用于悬浮窗避让定位）。
    fn extra_height(&self, app: &PdfApp, ann: &Annotation) -> f32;
    /// 绘制专属属性区并直接修改 `app`。
    fn ui(&mut self, app: &mut PdfApp, ui: &mut egui::Ui, id: u64);
}

/// 按当前选中对象的形状创建对应属性页。
pub(crate) fn props_kind_for(shape: &Shape) -> Box<dyn PropsKind> {
    match shape {
        Shape::Symbol { .. } => Box::new(SymbolKind),
        _ => Box::new(CommonKind),
    }
}

/// 目前通用样式区已经覆盖的对象类型：专属区暂为空，以后按类型逐个替换。
struct CommonKind;

impl PropsKind for CommonKind {
    fn extra_height(&self, _app: &PdfApp, _ann: &Annotation) -> f32 {
        0.0
    }
    fn ui(&mut self, _app: &mut PdfApp, _ui: &mut egui::Ui, _id: u64) {}
}

/// 图库符号：换符号、位置/尺寸、锁定/设为默认/按图幅自动、文字属性、分解。
struct SymbolKind;

impl PropsKind for SymbolKind {
    fn extra_height(&self, app: &PdfApp, ann: &Annotation) -> f32 {
        let rows = if let Shape::Symbol { id, .. } = &ann.shape {
            let has_texts = app
                .symbols
                .get(id)
                .map(|d| !d.texts.is_empty())
                .unwrap_or(false);
            2.0 + if has_texts { 2.0 } else { 0.0 } // 分隔线
        } else {
            0.0
        };
        // 符号行/中心行/宽高行/锁定按钮行/文字行/操作行 + 分隔
        6.0 * 24.0 + rows * 8.0
    }

    fn ui(&mut self, app: &mut PdfApp, ui: &mut egui::Ui, sel: u64) {
        let Some(ann) = app.annot.get(sel) else {
            return;
        };
        let Shape::Symbol {
            id: cur_id,
            a: p0,
            b: q0,
        } = ann.shape.clone()
        else {
            return;
        };

        let all: Vec<(String, String, kurisupdf::symbols::SymbolCategory)> = app
            .symbols
            .all()
            .iter()
            .map(|d| (d.id.clone(), d.name.clone(), d.category))
            .collect();
        let defaults: Vec<String> = app
            .symbols
            .get(&cur_id)
            .map(|d| d.texts.iter().map(|t| t.text.clone()).collect())
            .unwrap_or_default();
        let cur_name = all
            .iter()
            .find(|(id, _, _)| *id == cur_id)
            .map(|(_, n, _)| n.clone())
            .unwrap_or_else(|| cur_id.clone());

        let (mut cx, mut cy) = ((p0.x + q0.x) * 0.5, (p0.y + q0.y) * 0.5);
        let (mut bw, mut bh) = ((q0.x - p0.x).abs(), (q0.y - p0.y).abs());
        let mut texts: Vec<String> = defaults
            .iter()
            .enumerate()
            .map(|(i, d)| {
                ann.symbol_texts
                    .get(i)
                    .filter(|t| !t.is_empty())
                    .cloned()
                    .unwrap_or_else(|| d.clone())
            })
            .collect();
        let mut new_id = cur_id.clone();
        let mut changed_geom = false;
        let mut changed_text = false;
        let mut reset_text = false;
        let mut explode = false;
        let mut locked = ann.symbol_size_locked;
        let mut changed_lock = false;
        let mut set_default = false;
        let mut auto_size = false;

        ui.horizontal(|ui| {
            ui.label("符号");
            egui::ComboBox::from_id_salt("sym_swap")
                .selected_text(cur_name.clone())
                .width(190.0)
                .show_ui(ui, |ui| {
                    for (id, name, cat) in &all {
                        let is_sel = *id == cur_id;
                        if ui
                            .selectable_label(is_sel, format!("{} [{}]", name, cat.label()))
                            .clicked()
                            && !is_sel
                        {
                            new_id = id.clone();
                        }
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("中心 X");
            changed_geom |= ui
                .add(egui::DragValue::new(&mut cx).speed(0.5).suffix(" pt"))
                .changed();
            ui.label("Y");
            changed_geom |= ui
                .add(egui::DragValue::new(&mut cy).speed(0.5).suffix(" pt"))
                .changed();
        });
        ui.horizontal(|ui| {
            ui.label("宽");
            changed_geom |= ui
                .add_enabled(
                    !locked,
                    egui::DragValue::new(&mut bw)
                        .range(1.0..=100000.0)
                        .speed(0.5)
                        .suffix(" pt"),
                )
                .changed();
            ui.label("高");
            changed_geom |= ui
                .add_enabled(
                    !locked,
                    egui::DragValue::new(&mut bh)
                        .range(1.0..=100000.0)
                        .speed(0.5)
                        .suffix(" pt"),
                )
                .changed();
        });
        ui.horizontal(|ui| {
            changed_lock |= ui
                .checkbox(&mut locked, "锁定尺寸")
                .on_hover_text("锁定后不能拖手柄或在此改宽高，防误缩")
                .changed();
            if ui
                .button("设为默认")
                .on_hover_text("把当前宽高记为默认，之后放置该符号直接使用（写入 exe 旁 kurisupdf.conf）")
                .clicked()
            {
                set_default = true;
            }
            if ui
                .button("按图幅自动")
                .on_hover_text("按当前图纸图幅和国标 GB/T 50001 重新选符号尺寸，并清除该符号的默认尺寸")
                .clicked()
            {
                auto_size = true;
            }
        });
        if !texts.is_empty() {
            ui.separator();
            if texts.len() == 1 {
                ui.horizontal(|ui| {
                    ui.label("显示数字");
                    changed_text |= ui.text_edit_singleline(&mut texts[0]).changed();
                });
            } else {
                ui.label("文字属性");
                for (i, t) in texts.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("#{}", i + 1));
                        changed_text |= ui.text_edit_singleline(t).changed();
                    });
                }
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .button("重置文字")
                .on_hover_text("恢复该符号的文字默认值")
                .clicked()
            {
                reset_text = true;
            }
            if ui
                .button("分解为标注…")
                .on_hover_text("把符号拆成独立的多段线/多边形和文字标注，可逐条编辑")
                .clicked()
            {
                explode = true;
            }
        });

        // 按当前图幅重算自动尺寸
        let mut auto_box: Option<(f32, f32)> = None;
        if auto_size {
            if let Some(def) = app.symbols.get(&new_id) {
                if let Some((pw, ph)) = app.page_dims.get(ann.page).copied() {
                    auto_box = def.auto_size_box(pw, ph);
                }
            }
            if let Some(path) = crate::prefs_path() {
                let _ = kurisupdf::prefs::save_symbol_default(&path, &new_id, None);
            }
            app.symbol_defaults.remove(&new_id);
        }
        if let Some((aw, ah)) = auto_box {
            bw = aw;
            bh = ah;
            changed_geom = true;
        }
        if changed_geom || changed_text || reset_text || new_id != cur_id || changed_lock {
            app.begin_edit();
            if let Some(a) = app.annot.get_mut(sel) {
                if let Shape::Symbol {
                    id,
                    a: p,
                    b: q,
                } = &mut a.shape
                {
                    if new_id != cur_id {
                        *id = new_id.clone();
                    }
                    if changed_geom {
                        *p = Pt::new(cx - bw * 0.5, cy - bh * 0.5);
                        *q = Pt::new(cx + bw * 0.5, cy + bh * 0.5);
                    }
                    if new_id != cur_id || reset_text {
                        a.symbol_texts.clear();
                    } else if changed_text {
                        a.symbol_texts = texts.clone();
                    }
                }
                if changed_lock {
                    a.symbol_size_locked = locked;
                }
            }
        }
        if set_default {
            let final_id = app
                .annot
                .get(sel)
                .and_then(|a| match &a.shape {
                    Shape::Symbol { id, .. } => Some(id.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| new_id.clone());
            app.symbol_defaults.insert(final_id.clone(), (bw, bh));
            if let Some(path) = crate::prefs_path() {
                let _ = kurisupdf::prefs::save_symbol_default(&path, &final_id, Some((bw, bh)));
            }
            app.status = format!("已把 {:.1}×{:.1} pt 设为该符号默认尺寸", bw, bh);
        }
        if auto_size {
            app.status = "已按当前图幅恢复自动尺寸（GB/T 50001）".into();
        }
        if explode {
            app.explode_selected_symbol();
        }
    }
}
