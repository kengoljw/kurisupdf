//! AcroForm 表单填写面板与画布覆盖层（12.6）。
//!
//! 交互模型：页面只读渲染，打开「表单填写」后把字段值以 egui 覆盖层画在页面上
//! （PDFium 的只读渲染不画 Widget 注释，覆盖层也顺便解决了中文显示）；
//! 点页面上的字段或面板里的条目选中右侧编辑；修改只动内存模型，
//! 按「保存」（Ctrl+S）或「另存为新 PDF」时才把值写回内存工作副本并落盘。

use crate::PdfApp;
use eframe::egui;
use kurisupdf::annotations::Pt;
use kurisupdf::form::{self, FormKind};

fn accent() -> egui::Color32 {
    egui::Color32::from_rgb(40, 130, 240)
}

impl PdfApp {
    /// 懒加载表单字段（第一次打开表单面板时解析 AcroForm，建立内存工作副本）。
    pub(crate) fn load_forms(&mut self) {
        if !self.ensure_working_for_forms() {
            return;
        }
        let fields = match self.working.as_ref() {
            Some(w) => form::extract_fields(&w.doc),
            None => Vec::new(),
        };
        let n = fields.len();
        self.forms = fields;
        self.forms_loaded = true;
        self.forms_dirty = false;
        if self.form_selected.map(|i| i >= n).unwrap_or(false) {
            self.form_selected = None;
        }
        if n == 0 {
            self.toast("这份 PDF 没有可填写的表单字段（AcroForm）");
        } else {
            self.toast(format!("发现 {n} 个表单字段，点字段或右侧面板填写"));
        }
    }

    /// 表单填写需要 lopdf 工作副本；没有就按原文件（/加密密码）建一份。
    /// 只改内存，不标脏，直到用户真的修改字段。
    pub(crate) fn ensure_working_for_forms(&mut self) -> bool {
        if self.working.is_some() {
            return true;
        }
        let Some(path) = self.doc_path.clone() else {
            self.toast("先打开一个 PDF");
            return false;
        };
        let pwd = self.password.clone();
        match Self::make_working(&path, pwd.as_deref()) {
            Some(w) => {
                self.working = Some(w);
                true
            }
            None => {
                self.toast("这个 PDF 无法编辑（内部解析失败）");
                false
            }
        }
    }

    /// 把表单模型里的修改写回内存工作副本（生成外观流并标脏）。
    /// 返回 `Ok(true)` 表示确实写了东西。失败时不改 `forms_dirty`。
    pub(crate) fn flush_forms_to_working(&mut self) -> Result<bool, String> {
        if !self.forms_dirty {
            return Ok(false);
        }
        if !self.ensure_working_for_forms() {
            return Err("无法建立 PDF 工作副本".to_owned());
        }
        let forms = self.forms.clone();
        let Some(w) = self.working.as_mut() else {
            return Err("无法建立 PDF 工作副本".to_owned());
        };
        form::apply_to_document(&mut w.doc, &forms)?;
        w.dirty = true;
        self.forms_dirty = false;
        Ok(true)
    }

    /// 页面上的字段命中测试（返回字段下标）。
    pub(crate) fn form_field_at(
        &self,
        page: usize,
        pos: egui::Pos2,
        avail: egui::Rect,
    ) -> Option<usize> {
        if !self.forms_loaded || self.forms.is_empty() {
            return None;
        }
        for (i, field) in self.forms.iter().enumerate().rev() {
            for w in &field.widgets {
                if w.page != page {
                    continue;
                }
                let r = self.form_widget_screen_rect(w, avail)?;
                if r.expand(2.0).contains(pos) {
                    return Some(i);
                }
            }
        }
        None
    }

    fn form_widget_screen_rect(
        &self,
        w: &kurisupdf::form::FormWidget,
        avail: egui::Rect,
    ) -> Option<egui::Rect> {
        let a = self.pdf_to_screen(w.page, Pt::new(w.rect[0], w.rect[3]), avail)?;
        let b = self.pdf_to_screen(w.page, Pt::new(w.rect[2], w.rect[1]), avail)?;
        Some(egui::Rect::from_two_pos(a, b))
    }

    /// 在画布上绘制已加载的表单字段（白色底 + 边框 + 当前值）。
    pub(crate) fn draw_form_overlay(&self, painter: &egui::Painter, avail: egui::Rect) {
        if !self.forms_loaded || self.forms.is_empty() {
            return;
        }
        let accent = accent();
        let ink = egui::Color32::from_rgb(20, 20, 20);
        for (fi, field) in self.forms.iter().enumerate() {
            let selected = self.form_selected == Some(fi);
            if !field.kind.editable() {
                // 按钮/签名只轻轻标一下位置，不装成可编辑
                for w in &field.widgets {
                    let Some(r) = self.form_widget_screen_rect(w, avail) else { continue };
                    if !r.intersects(avail) || r.width() < 1.0 || r.height() < 1.0 {
                        continue;
                    }
                    painter.rect_filled(
                        r,
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(235, 235, 235, 70),
                    );
                    painter.rect_stroke(
                        r,
                        1.0,
                        egui::Stroke::new(1.0, egui::Color32::from_gray(150)),
                        egui::StrokeKind::Inside,
                    );
                }
                continue;
            }
            for w in &field.widgets {
                let Some(r) = self.form_widget_screen_rect(w, avail) else { continue };
                if !r.intersects(avail) || r.width() < 1.0 || r.height() < 1.0 {
                    continue;
                }
                let border = if selected {
                    egui::Stroke::new(2.0, accent)
                } else {
                    egui::Stroke::new(1.0, egui::Color32::from_gray(110))
                };
                match &field.kind {
                    FormKind::Checkbox => {
                        let fill = if field.readonly {
                            egui::Color32::from_rgb(242, 242, 242)
                        } else {
                            egui::Color32::WHITE
                        };
                        painter.rect_filled(r, 1.0, fill);
                        painter.rect_stroke(r, 1.0, border, egui::StrokeKind::Inside);
                        if field.is_checked() {
                            let c = if field.readonly { ink.gamma_multiply(0.6) } else { ink };
                            let s = egui::Stroke::new((r.height() * 0.14).clamp(1.4, 3.0), c);
                            painter.line_segment(
                                [
                                    egui::pos2(r.left() + r.width() * 0.20, r.top() + r.height() * 0.52),
                                    egui::pos2(r.left() + r.width() * 0.42, r.top() + r.height() * 0.76),
                                ],
                                s,
                            );
                            painter.line_segment(
                                [
                                    egui::pos2(r.left() + r.width() * 0.42, r.top() + r.height() * 0.76),
                                    egui::pos2(r.left() + r.width() * 0.82, r.top() + r.height() * 0.24),
                                ],
                                s,
                            );
                        }
                    }
                    FormKind::Radio => {
                        let center = r.center();
                        let radius = (r.width().min(r.height()) * 0.5).max(2.0);
                        painter.circle_filled(center, radius, egui::Color32::WHITE);
                        painter.circle_stroke(center, radius, border);
                        let on = w
                            .on_state
                            .as_deref()
                            .map(|s| s == field.value)
                            .unwrap_or(false);
                        if on {
                            painter.circle_filled(center, radius * 0.48, ink);
                        }
                    }
                    _ => {
                        let fill = if field.readonly {
                            egui::Color32::from_rgb(242, 242, 242)
                        } else {
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 240)
                        };
                        painter.rect_filled(r, 1.0, fill);
                        painter.rect_stroke(r, 1.0, border, egui::StrokeKind::Inside);
                        let text = if matches!(field.kind, FormKind::Text { password: true, .. }) {
                            "*".repeat(field.value.chars().count())
                        } else if matches!(field.kind, FormKind::Combo { .. } | FormKind::List { .. }) {
                            field.display_value()
                        } else {
                            field.value.clone()
                        };
                        if text.is_empty() {
                            continue;
                        }
                        let multiline = matches!(field.kind, FormKind::Text { multiline: true, .. });
                        let font_size = if multiline {
                            (r.height() / 3.0).clamp(7.0, 13.0)
                        } else {
                            (r.height() * 0.52).clamp(7.0, 18.0)
                        };
                        let painter = painter.with_clip_rect(r.shrink(1.0));
                        let mut y = r.top() + 1.0;
                        for line in text.split('\n') {
                            if y > r.bottom() {
                                break;
                            }
                            painter.text(
                                egui::pos2(r.left() + 3.0, y),
                                egui::Align2::LEFT_TOP,
                                line,
                                egui::FontId::proportional(font_size),
                                ink,
                            );
                            y += font_size * 1.25;
                        }
                    }
                }
                if selected {
                    let label_pos = egui::pos2(r.left(), r.top() - 14.0);
                    painter.text(
                        label_pos,
                        egui::Align2::LEFT_TOP,
                        &field.name,
                        egui::FontId::proportional(10.5),
                        accent,
                    );
                }
            }
        }
    }

    /// 表单填写窗口（egui::Window）。
    pub(crate) fn forms_window(&mut self, ctx: &egui::Context) {
        if !self.show_forms {
            return;
        }
        if self.doc.is_none() {
            self.show_forms = false;
            return;
        }
        if !self.forms_loaded {
            self.load_forms();
        }
        let mut open = self.show_forms;
        let mut new_selected = self.form_selected;
        let mut changed = false;
        let mut goto_page: Option<usize> = None;
        let mut reload_clicked = false;
        let mut save_clicked = false;
        let mut save_as_clicked = false;
        let mut close_only = false;

        egui::Window::new("表单填写（AcroForm）")
            .open(&mut open)
            .default_width(360.0)
            .default_pos(egui::pos2(80.0, 120.0))
            .resizable(true)
            .show(ctx, |ui| {
                if self.forms.is_empty() {
                    ui.label("这份 PDF 没有可填写的表单字段（AcroForm）。");
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("保存填写（Ctrl+S）").clicked() {
                        save_clicked = true;
                    }
                    if ui.button("另存为新 PDF…").clicked() {
                        save_as_clicked = true;
                    }
                    if ui.button("重新读取").clicked() {
                        reload_clicked = true;
                    }
                    if ui.button("关闭窗口").clicked() {
                        close_only = true;
                    }
                });
                if self.forms_dirty {
                    ui.colored_label(accent(), "● 有未保存的表单修改（保存后写回 PDF）");
                } else {
                    ui.label("点页面上的字段或下面的条目，在右侧填写；修改先在内存，保存时才写盘。");
                }
                ui.separator();
                let max_h = (ctx.content_rect().height() * 0.6).max(160.0);
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let fields = &mut self.forms;
                        for (i, field) in fields.iter_mut().enumerate() {
                            let selected = new_selected == Some(i);
                            let pages = field.pages();
                            let page_label = if pages.len() == 1 {
                                format!("第 {} 页", pages[0] + 1)
                            } else if pages.is_empty() {
                                "无页面".to_owned()
                            } else {
                                format!("第 {} 页起", pages[0] + 1)
                            };
                            let header = format!(
                                "{} · {} · {}{}",
                                field.name,
                                field.kind.label(),
                                page_label,
                                if field.readonly { " · 只读" } else { "" }
                            );
                            ui.horizontal_wrapped(|ui| {
                                if ui.selectable_label(selected, header).clicked() {
                                    new_selected = Some(i);
                                }
                                if let Some(&p) = pages.first() {
                                    if ui.small_button("定位").clicked() {
                                        goto_page = Some(p);
                                    }
                                }
                            });
                            let editable = !field.readonly && field.kind.editable();
                            let fid = egui::Id::new(("kpdf_form_field", i));
                            ui.push_id(fid, |ui| {
                                ui.add_enabled_ui(editable, |ui| match &field.kind {
                                    FormKind::Text { multiline, max_len, .. } => {
                                        let mut te = egui::TextEdit::singleline(&mut field.value)
                                            .desired_width(f32::INFINITY);
                                        if *multiline {
                                            te = egui::TextEdit::multiline(&mut field.value)
                                                .desired_rows(3)
                                                .desired_width(f32::INFINITY);
                                        }
                                        if let Some(m) = max_len {
                                            te = te.char_limit(*m as usize);
                                        }
                                        if ui.add(te).changed() {
                                            changed = true;
                                        }
                                    }
                                    FormKind::Checkbox => {
                                        let on = field
                                            .widgets
                                            .first()
                                            .and_then(|w| w.on_state.clone())
                                            .unwrap_or_else(|| "Yes".to_owned());
                                        let mut checked = field.is_checked();
                                        if ui.checkbox(&mut checked, "已勾选").changed() {
                                            field.value = if checked { on } else { "Off".to_owned() };
                                            changed = true;
                                        }
                                    }
                                    FormKind::Radio => {
                                        let mut states: Vec<String> = field
                                            .widgets
                                            .iter()
                                            .filter_map(|w| w.on_state.clone())
                                            .collect();
                                        states.sort();
                                        states.dedup();
                                        if states.is_empty() {
                                            ui.label("（没有可选项）");
                                        } else {
                                            for st in states {
                                                let hit = field.value == st;
                                                if ui
                                                    .add(egui::RadioButton::new(hit, st.as_str()))
                                                    .clicked()
                                                    && !hit
                                                {
                                                    field.value = st;
                                                    changed = true;
                                                }
                                            }
                                        }
                                    }
                                    FormKind::Combo { .. } | FormKind::List { .. } => {
                                        let opts = field.options.clone();
                                        let can_edit = edit_combo(&field.kind);
                                        if opts.is_empty() {
                                            if can_edit {
                                                if ui
                                                    .add(egui::TextEdit::singleline(&mut field.value).desired_width(f32::INFINITY))
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                            } else {
                                                ui.label("（没有可选项）");
                                            }
                                        } else {
                                            egui::ComboBox::from_id_salt(("form_combo", i))
                                                .selected_text(field.display_value())
                                                .width(ui.available_width().min(260.0))
                                                .show_ui(ui, |ui| {
                                                    for opt in &opts {
                                                        let hit = field.value == opt.value;
                                                        if ui.selectable_label(hit, &opt.label).clicked()
                                                            && !hit
                                                        {
                                                            field.value = opt.value.clone();
                                                            changed = true;
                                                        }
                                                    }
                                                });
                                            if can_edit {
                                                if ui
                                                    .add(egui::TextEdit::singleline(&mut field.value).desired_width(f32::INFINITY))
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                            }
                                        }
                                    }
                                    FormKind::PushButton | FormKind::Signature | FormKind::Unknown => {
                                        ui.label("（只读，本版本不支持填写）");
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            ui.separator();
                        }
                    });
            });

        self.form_selected = new_selected;
        if changed {
            self.forms_dirty = true;
        }
        if !open || close_only {
            self.show_forms = false;
        }
        if let Some(p) = goto_page {
            self.goto_page(p);
        }
        if reload_clicked {
            self.forms_loaded = false;
            self.forms.clear();
            self.forms_dirty = false;
            self.form_selected = None;
            self.load_forms();
        }
        if save_clicked {
            match self.flush_forms_to_working() {
                Ok(_) => self.save_all(),
                Err(e) => self.toast(format!("保存表单失败：{e}")),
            }
        }
        if save_as_clicked {
            match self.flush_forms_to_working() {
                Ok(_) => self.save_as_with_annots(),
                Err(e) => self.toast(format!("保存表单失败：{e}")),
            }
        }
    }
}

fn edit_combo(kind: &FormKind) -> bool {
    matches!(kind, FormKind::Combo { editable: true })
}
