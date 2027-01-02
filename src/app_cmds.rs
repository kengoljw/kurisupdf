//! 键盘快捷键、工具栏命令分发、画布右键菜单。

use kurisu_ui::icons;
use kurisupdf::layout;
use crate::{
    needs_close_confirm, PageDialog, PageDialogMode, PwdDialog, PwdMode, trim_num, Cmd, MenuKind, ScaleMode, TKind, ICON_BTN, PAGE_GAP,
};
use eframe::egui;
use kurisupdf::annotations::{LayerMove, SubSel, Tool};

use crate::PdfApp;

impl PdfApp {
    pub(crate) fn handle_keys(&mut self, ctx: &egui::Context) {
        use crate::shortcuts::Action;
        // 正在"按下新快捷键"的捕获界面：键盘输入交给那个窗口自己处理
        if self.key_capture.is_some() {
            return;
        }
        // 正在输入文字（标注内联编辑框 / 其它输入框）时，复制粘贴全选等键交给输入框本身
        let typing = self.text_editor.is_some() || ctx.memory(|m| m.focused().is_some());
        // 缩略图多选时按 Delete：删除所选页（与 PPT 一致）；输入框里不抢键
        if self.text_editor.is_none()
            && self.sidebar.has_selection()
            && ctx.input(|i| i.key_pressed(egui::Key::Delete))
        {
            let pages = self.sidebar.selected_pages();
            self.delete_pages(&pages, ctx);
            return;
        }
        // 复制：选了标注就复制标注本身；否则有文字选中就复制文字，再否则提示先选标注。
        if !typing && self.shortcuts.matches(ctx, Action::Copy) {
            let has_annot_sel = self.annot.selected.is_some() || !self.annot.multi.is_empty();
            if self.annot.tool == Tool::TextSelect && self.copy_text_selection() {
                // 选字模式优先复制文字
            } else if has_annot_sel || !self.copy_text_selection() {
                self.copy_annots();
            }
        }
        if !typing && self.shortcuts.matches(ctx, Action::Print) {
            self.run_cmd(Cmd::Print, &ctx);
        }
        if !typing && self.shortcuts.matches(ctx, Action::Paste) {
            self.paste_annots();
        }
        if !typing && self.shortcuts.matches(ctx, Action::SelectAll) {
            self.annot.selected = None;
            self.annot.multi = self
                .annot
                .items
                .iter()
                .filter(|a| a.visible && !a.locked)
                .map(|a| a.id)
                .collect();
            let n = self.annot.multi.len();
            self.toast(format!("已选中 {n} 个标注"));
        }
        if self.shortcuts.matches(ctx, Action::Open) {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .pick_file()
            {
                self.open_in_tab(&path, ctx);
            }
        }
        if self.shortcuts.matches(ctx, Action::SaveAs) {
            self.save_as_with_annots();
        }
        if self.shortcuts.matches(ctx, Action::CloseTab) && !self.tabs.is_empty() {
            self.close_tab(self.active_tab);
        }
        let next_tab = self.shortcuts.matches(ctx, Action::NextTab);
        let prev_tab = self.shortcuts.matches(ctx, Action::PrevTab);
        if (next_tab || prev_tab) && self.tabs.len() > 1 {
            let n = self.tabs.len();
            let next = if prev_tab {
                (self.active_tab + n - 1) % n
            } else {
                (self.active_tab + 1) % n
            };
            self.switch_tab(next);
        }
        // Esc：清除文字选中 / 取消未完成的两点操作（正在编辑标注文字时留给编辑框取消）
        if self.text_editor.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.textsel.clear();
            self.dim_first = None;
            self.pending_pick = None;
            self.calib_first = None;
            self.show_help = false;
            self.annot.draft = None;
            self.drag = None;
            self.annot.clear_selection();
            self.pick_list = None;
            self.pick_press = None;
        }
        if self.shortcuts.matches(ctx, Action::Help) {
            self.show_help = !self.show_help;
        }
        if self.shortcuts.matches(ctx, Action::Save) {
            self.save_all();
        }
        if self.shortcuts.matches(ctx, Action::Duplicate) {
            self.duplicate_selected();
        }
        // Ctrl+] / Ctrl+[：上移 / 下移一层；按住 Shift 直接顶到最上 / 最下
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::CloseBracket)) {
            let deep = ctx.input(|i| i.modifiers.shift);
            self.move_layer(if deep { LayerMove::Front } else { LayerMove::Forward });
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::OpenBracket)) {
            let deep = ctx.input(|i| i.modifiers.shift);
            self.move_layer(if deep { LayerMove::Back } else { LayerMove::Backward });
        }

        // 撤销 / 重做（输入框里让给文本框自己处理）
        if !typing {
            if self.shortcuts.matches(ctx, Action::Undo) {
                let ok = self.annot.undo();
                if ok {
                    self.textsel.clear();
                    self.drag = None;
                    self.toast("已撤销");
                }
            }
            if self.shortcuts.matches(ctx, Action::Redo) {
                let ok = self.annot.redo();
                if ok {
                    self.textsel.clear();
                    self.drag = None;
                    self.toast("已重做");
                }
            }
        }

        if self.doc.is_none() {
            return;
        }

        // 正在输入文字（属性面板/文字编辑）时不要触发快捷键
        if typing {
            return;
        }

        // 三种浏览模式（G / H / F 默认，可在自定义快捷键里改）
        self.apply_mode_keys(ctx);

        // 选中标注时方向键微调位置（1 屏幕像素；Shift = 10 像素），不再滚动画布。
        let (nl, nr, nu, nd, n_shift) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.modifiers.shift,
            )
        });
        let step = if n_shift { 10.0 } else { 1.0 };
        let sdx = if nr { step } else { 0.0 } - if nl { step } else { 0.0 };
        let sdy = if nd { step } else { 0.0 } - if nu { step } else { 0.0 };
        let nudged = (sdx != 0.0 || sdy != 0.0) && self.nudge_selection(sdx, sdy);

        if ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
            if matches!(self.annot.sub, SubSel::Vertex(_)) {
                self.delete_selected_vertex();
            }
        }

        let (left, right, up, down, page_up, page_down, home, end, plus, minus, zero) = ctx
            .input(|i| {
                let plain = !i.modifiers.command && !i.modifiers.alt;
                (
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::PageUp),
                    i.key_pressed(egui::Key::PageDown),
                    i.key_pressed(egui::Key::Home),
                    i.key_pressed(egui::Key::End),
                    plain && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)),
                    plain && i.key_pressed(egui::Key::Minus),
                    plain && i.key_pressed(egui::Key::Num0),
                )
            });

        let (left, right, up, down) = if nudged {
            (false, false, false, false)
        } else {
            (left, right, up, down)
        };
        const STEP: f32 = 60.0;
        let vh = self.last_viewport.height().max(100.0);

        if self.continuous_mode {
            let page_step = vh * 0.9;
            if up {
                self.scroll_y -= STEP;
            }
            if down {
                self.scroll_y += STEP;
            }
            if page_up {
                self.scroll_y -= page_step;
            }
            if page_down {
                self.scroll_y += page_step;
            }
            if home {
                self.scroll_y = 0.0;
            }
            if end {
                self.scroll_y = self.doc_height();
            }
            if left {
                self.offset.x += STEP;
            }
            if right {
                self.offset.x -= STEP;
            }
            self.clamp_scroll(vh);

            self.page_index = layout::page_at_scroll(
                &self.page_dims,
                self.scale,
                PAGE_GAP,
                self.scroll_y,
                vh,
                0.4,
            );

            self.request_continuous();
        } else {
            let mut d = egui::Vec2::ZERO;
            if left {
                d.x += STEP;
            }
            if right {
                d.x -= STEP;
            }
            if up {
                d.y += STEP;
            }
            if down {
                d.y -= STEP;
            }
            self.offset += d;

            if page_up && self.page_index > 0 {
                self.goto_page(self.page_index - 1);
            }
            if page_down && self.page_index + 1 < self.page_count {
                self.goto_page(self.page_index + 1);
            }
            if home {
                self.goto_page(0);
            }
            if end {
                self.goto_page(self.page_count.saturating_sub(1));
            }
        }

        // 普通 +/-/0（不带 Ctrl 时仍按老习惯缩放）
        if plus {
            self.zoom_at(1.2, None, egui::Pos2::ZERO);
        }
        if minus {
            self.zoom_at(1.0 / 1.2, None, egui::Pos2::ZERO);
        }
        if zero {
            self.set_scale(1.0);
        }
        if self.shortcuts.matches(ctx, Action::ZoomIn) {
            self.zoom_at(1.2, None, egui::Pos2::ZERO);
        }
        if self.shortcuts.matches(ctx, Action::ZoomOut) {
            self.zoom_at(1.0 / 1.2, None, egui::Pos2::ZERO);
        }
        if self.shortcuts.matches(ctx, Action::ActualSize) {
            self.set_scale(1.0);
        }
        if self.shortcuts.matches(ctx, Action::FitWidth) {
            let avail = self.last_viewport.width().max(200.0);
            self.fit_width(avail);
        }
        if self.shortcuts.matches(ctx, Action::FitPage) {
            let a = self.last_viewport;
            self.fit_page((a.width() - 40.0).max(100.0), (a.height() - 40.0).max(100.0));
        }
        if self.shortcuts.matches(ctx, Action::RotateView) {
            self.rotate_view();
        }
        if self.shortcuts.matches(ctx, Action::Continuous) {
            self.toggle_continuous();
        }
        if self.shortcuts.matches(ctx, Action::ToggleSidebar) {
            self.show_sidebar = !self.show_sidebar;
        }
        if self.shortcuts.matches(ctx, Action::ToggleSymbols) {
            self.show_symbols = !self.show_symbols;
            if !self.show_symbols {
                self.pending_symbol = None;
            }
        }
        // Esc：取消"待放置的符号"/图章
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.pending_symbol.is_some() {
                self.pending_symbol = None;
            }
            if self.pending_stamp.is_some() {
                self.pending_stamp = None;
            }
        }
        // Esc：退出"按参考点缩放"的取点
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.scale_ref.is_some() {
            self.scale_ref = None;
            self.toast("已取消按参考点缩放");
        }
    }

    /// 画布右键菜单内容（抽出便于预览/测试，避免项与动作脱节）。
    pub(crate) fn canvas_menu_ui(&mut self, ui: &mut egui::Ui) {
                ui.set_min_width(190.0);
                let has_annot_sel = self.annot.selected.is_some() || !self.annot.multi.is_empty();
                ui.label(egui::RichText::new("标注").small().weak());
                if icons::menu_item(ui, "copy", "复制标注  Ctrl+C", false, has_annot_sel).clicked() {
                    self.copy_annots();
                    ui.close();
                }
                if icons::menu_item(ui, "paste", "粘贴标注  Ctrl+V", false, !self.annot_clip.is_empty()).clicked() {
                    self.paste_annots();
                    ui.close();
                }
                if icons::menu_item(ui, "copy", "原地再制一份  Ctrl+D", false, has_annot_sel).clicked() {
                    self.duplicate_selected();
                    ui.close();
                }
                ui.separator();
                ui.label(egui::RichText::new("模式").small().weak());
                let mode = if self.annot.tool == Tool::Hand {
                    Tool::Hand
                } else if self.annot.tool == Tool::TextSelect {
                    Tool::TextSelect
                } else {
                    Tool::Select
                };
                for (tool, icon, label) in [
                    (Tool::Select, "mode_select", "标注：选择 / 编辑 / 画图"),
                    (Tool::Hand, "mode_hand", "手型：拖拽平移"),
                    (Tool::TextSelect, "mode_text", "选字：框选文字并复制"),
                ] {
                    if icons::menu_item(ui, icon, label, mode == tool, true).clicked() {
                        if tool != self.annot.tool {
                            self.annot.draft = None;
                            self.annot.tool = tool;
                            self.textsel.clear();
                        }
                        ui.close();
                    }
                }
                ui.separator();
                ui.label(egui::RichText::new("测量").small().weak());
                for (tool, icon, label) in [
                    (Tool::MeasureAngle, "angle", "角度（依次点顶点、两边上的点）"),
                    (Tool::MeasureRadius, "radius", "半径（圆/弧上点三个点）"),
                    (Tool::MeasureCoord, "coord", "点坐标（相对页面左下角）"),
                ] {
                    if icons::menu_item(ui, icon, label, self.annot.tool == tool, true).clicked() {
                        self.set_tool(tool);
                        ui.close();
                    }
                }
                ui.separator();
                ui.label(egui::RichText::new("视图").small().weak());
                if icons::menu_item(ui, "fit_width", "适应宽度  F", false, true).clicked() {
                    self.fit_width(self.last_viewport.width().max(400.0) - 40.0);
                    ui.close();
                }
                if icons::menu_item(ui, "fit_page", "适合页面  Shift+F", false, true).clicked() {
                    let a = self.last_viewport;
                    self.fit_page(
                        (a.width() - 40.0).max(100.0),
                        (a.height() - 40.0).max(100.0),
                    );
                    ui.close();
                }
                if icons::menu_item(ui, "list", "建筑图库…  Ctrl+Shift+Y", self.show_symbols, true)
                    .clicked()
                {
                    self.show_symbols = !self.show_symbols;
                    ui.close();
                }
                if icons::menu_item(
                    ui,
                    "save_as",
                    "存进图库…（把选中图形做成符号）",
                    false,
                    !self.annot.selected_ids().is_empty(),
                )
                .clicked()
                {
                    self.begin_capture_symbol();
                    ui.close();
                }
                if icons::menu_item(ui, "stamp", "图章与签名…", self.show_stamps, true).clicked() {
                    self.show_stamps = !self.show_stamps;
                    if !self.show_stamps {
                        self.pending_stamp = None;
                    }
                    ui.close();
                }
                if icons::menu_item(ui, "fit_height", "适合高度", false, true).clicked() {
                    let h = (self.last_viewport.height() - 40.0).max(100.0);
                    self.fit_height(h);
                    ui.close();
                }
                let rotate_label = format!("旋转 90°（当前 {}°）", self.rotation);
                if icons::menu_item(ui, "rotate", &rotate_label, false, true).clicked() {
                    self.rotate_view();
                    ui.close();
                }
                ui.separator();
                let pdf_label = "显示 PDF 自带标注";
                if icons::menu_item(ui, "pdf", pdf_label, self.show_pdf_annots, true).clicked() {
                    self.show_pdf_annots = !self.show_pdf_annots;
                    self.annot.selected = None;
                    ui.close();
                }
                if icons::menu_item(
                    ui,
                    "continuous",
                    "连续模式",
                    self.continuous_mode,
                    true,
                )
                .clicked()
                {
                    self.toggle_continuous();
                    ui.close();
                }
                ui.separator();
                let has_sel = self.annot.selected.is_some();
                if icons::menu_item(ui, "delete", "删除选中", false, has_sel).clicked() {
                    self.begin_edit();
                    self.annot.delete_selected();
                    ui.close();
                }
                if icons::menu_item(ui, "settings", "设置…", false, true).clicked() {
                    self.show_settings = true;
                    ui.close();
                }
                if icons::menu_item(ui, "help", "帮助  F1", false, true).clicked() {
                    self.show_help = true;
                    ui.close();
                }
    }

    /// 按「图纸比例 1:N」设置比例尺：纸上 1 mm 代表实际 N mm。
    pub(crate) fn apply_scale_ratio(&mut self, n: f32) {
        if !(n.is_finite() && n > 0.0) {
            self.toast("比例必须是正数");
            return;
        }
        // PDF 点 → 纸上毫米：25.4/72；再乘图纸比例得到实际毫米
        let mm_per_pt = 25.4 / 72.0 * n;
        self.annot.scale.mm_per_pt = mm_per_pt;
        self.annot.scale.desc = format!("1:{} 手动设置", trim_num(n));
        self.annot.touch();
        self.scale_ratio = n;
        self.scale_mode = ScaleMode::Pick;
        self.toast(format!(
            "比例已设为 1:{n}（1pt = {mm_per_pt:.4} mm）"
        ));
    }

    pub(crate) fn any_pdf_dirty(&self) -> bool {
        self.working.as_ref().map(|w| w.dirty).unwrap_or(false)
            || self.forms_dirty
            || (0..self.tabs.len()).any(|i| self.tab_dirty(i))
    }

    /// 标注是否有还没写进侧车文件的改动（已保存过就不再打扰）。
    pub(crate) fn annotations_pending(&self) -> bool {
        let h = self.annot.user_hash();
        match self.save_path {
            // 有侧车：和上次成功保存的哈希比
            Some(_) => h != self.saved_hash,
            // 连侧车路径都没有（目录只读等）：只要有非 PDF 自带标注就算没保存
            None => self.annot.items.iter().any(|a| !a.from_pdf),
        }
    }

    pub(crate) fn any_unsaved(&self) -> bool {
        needs_close_confirm(self.doc.is_some(), self.annotations_pending(), self.any_pdf_dirty())
    }

    /// 关闭窗口前的确认。
    pub(crate) fn close_confirm_window(&mut self, ctx: &egui::Context) {
        if self.close_save_rx.is_some() {
            // 后台正在写盘：给个明确反馈，别让用户以为又卡死了
            egui::Window::new("正在保存")
                .collapsible(false)
                .resizable(false)
                .title_bar(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label("正在保存 PDF，完成后自动退出…");
                    });
                });
            return;
        }
        if !self.close_confirm {
            return;
        }
        let mut open = true;
        let mut save = false;
        let mut discard = false;
        let mut cancel = false;
        egui::Window::new("有未保存的改动")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(460.0, 300.0))
            .show(ctx, |ui| {
                let annot = self.annot.items.iter().filter(|a| !a.from_pdf).count();
                if self.annotations_pending() {
                    ui.label(format!(
                        "标注：{} 条改动还没保存（会存到同名的 .kurisu.json；要写进 PDF 请用「写回 PDF」）。",
                        annot
                    ));
                }
                if self.any_pdf_dirty() {
                    ui.label("页面：有标签带 *，说明页面改动还没写回 PDF 文件。");
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("保存并退出").clicked() {
                        save = true;
                    }
                    if ui.button("不保存退出").clicked() {
                        discard = true;
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            // 后台写盘，完成后由 ui_impl 自动关窗口（慢机上同步写大 PDF 会“未响应”）
            self.begin_save_and_close(ctx);
        } else if discard {
            self.close_allowed = true;
            self.close_confirm = false;
            // 正常退出：会话标成干净的，下次启动不提示"上次异常退出"
            self.mark_clean_exit();
            self.clean_exit_saved = true;
            crate::diag::stage("退出：不保存关闭窗口");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if cancel || !open {
            self.close_confirm = false;
        }
    }

    /// 自绘标题栏：应用名 + 最小化 / 最大化 / 关闭，整条都能拖动窗口。
    pub(crate) fn draw_item(&mut self, ui: &mut egui::Ui, it: &TKind) -> Option<Cmd> {
        match it {
            TKind::Icon {
                icon,
                tip,
                cmd,
                enabled,
                active,
            } => {
                let r = icons::button_selected(ui, icon, tip, *enabled, *active, ICON_BTN);
                if r.clicked() {
                    Some(*cmd)
                } else {
                    None
                }
            }
            TKind::Sep => {
                let (r, _) = ui.allocate_exact_size(egui::vec2(7.0, 18.0), egui::Sense::hover());
                ui.painter().vline(
                    r.center().x,
                    r.y_range().shrink(1.0),
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
                None
            }
            TKind::PageNav => {
                let has_doc = self.doc.is_some();
                if icons::button(ui, "prev", "上一页  (PageUp)", has_doc && self.page_index > 0, false, ICON_BTN)
                    .clicked()
                {
                    self.goto_page(self.page_index.saturating_sub(1));
                }
                let text = format!("{} / {}", self.page_index + 1, self.page_count.max(1));
                let r = ui
                    .add(egui::Label::new(egui::RichText::new(text).monospace()).sense(egui::Sense::hover()))
                    .on_hover_text("当前页 / 总页数");
                ui.add_space(-2.0);
                let _ = r;
                if icons::button(
                    ui,
                    "next",
                    "下一页  (PageDown)",
                    has_doc && self.page_index + 1 < self.page_count.max(1),
                    false,
                    ICON_BTN,
                )
                .clicked()
                {
                    self.goto_page(self.page_index + 1);
                }
                None
            }
            TKind::Zoom => {
                let has_doc = self.doc.is_some();
                // 提示写明当前是区域图还是整页图（区域渲染被关时画面只能拉伸整页图）。
                let mut tip = "缩放（Ctrl+滚轮、Ctrl+= / Ctrl+-）".to_string();
                let deep = self.doc.is_some() && self.deep_zoom(self.page_index);
                if deep && self.region_unavailable {
                    tip.push_str("\n深度放大：区域清晰化暂不可用，已按整页最大分辨率显示");
                } else if deep {
                    tip.push_str("\n深度放大：只渲染视口这一块，1200% 也清晰");
                }
                ui.add_enabled_ui(has_doc, |ui| {
                    let presets = self.zoom_presets.clone();
                    let _ = ui
                        .menu_button(
                        egui::RichText::new(format!("{:.0}%", self.scale * 100.0)).monospace(),
                        |ui| {
                            ui.set_min_width(120.0);
                            for s in presets {
                                let p = s * 100.0;
                                let label = if (p - p.round()).abs() < 0.05 {
                                    format!("{:.0}%", p)
                                } else {
                                    format!("{:.1}%", p)
                                };
                                if ui.button(label).clicked() {
                                    self.set_scale(s);
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if ui.button("适应宽度").clicked() {
                                self.fit_width(self.last_viewport.width().max(400.0) - 40.0);
                                ui.close();
                            }
                            if ui.button("适合页面").clicked() {
                                let a = self.last_viewport;
                                self.fit_page(
                                    (a.width() - 40.0).max(100.0),
                                    (a.height() - 40.0).max(100.0),
                                );
                                ui.close();
                            }
                        },
                    )
                        .response
                        .on_hover_text(tip);
                });
                None
            }
            TKind::Menu { icon, tip, menu } => {
                let kind = *menu;
                let resp = icons::button(ui, icon, tip, true, false, ICON_BTN);
                let mut picked: Option<Cmd> = None;
                egui::Popup::menu(&resp).show(|ui| {
                    ui.set_min_width(210.0);
                    picked = self.menu_body(ui, kind);
                });
                picked
            }
            TKind::Search => {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search.query)
                        .hint_text("搜索文本")
                        .desired_width(140.0),
                )
                .on_hover_text("回车跳到下一个，Esc 清除");
                if self.search.pending {
                    ui.label(
                        egui::RichText::new("搜索中…")
                            .small()
                            .weak(),
                    );
                } else if self.search.has_results() {
                    let r = icons::button(ui, "close", "清除搜索结果", true, false, ICON_BTN);
                    ui.label(egui::RichText::new(format!(
                        "{} / {}",
                        self.search.current_hit + 1,
                        self.search.hits.len()
                    )).small().weak());
                    if r.clicked() {
                        self.search.clear();
                    }
                }
                None
            }
        }
    }

    /// 下拉菜单内容；返回被点中的命令。
    pub(crate) fn menu_body(&mut self, ui: &mut egui::Ui, kind: MenuKind) -> Option<Cmd> {
        let mut out = None;
        let has_doc = self.doc.is_some();
        let has_sel = self.annot.selected.is_some() || !self.annot.multi.is_empty();
        fn item(ui: &mut egui::Ui, icon: &str, text: &str, cmd: Cmd, enabled: bool, out: &mut Option<Cmd>) {
            if icons::menu_item(ui, icon, text, false, enabled).clicked() {
                *out = Some(cmd);
                ui.close();
            }
        }
        match kind {
            MenuKind::File => {
                item(ui, "open", "打开…  Ctrl+O", Cmd::Open, true, &mut out);
                // 最近文件放进二级菜单：最多 10 个，点开直接进标签；文件被删过的由 prefs 层过滤。
                let recents = crate::prefs_path()
                    .map(|p| kurisupdf::prefs::load_recent_files(&p))
                    .unwrap_or_default();
                icons::menu_submenu(ui, "open", "最近打开", true, |ui| {
                    if recents.is_empty() {
                        ui.add_enabled(
                            false,
                            egui::Label::new(egui::RichText::new("暂无最近文件").small().weak()),
                        );
                        return;
                    }
                    for (i, path) in recents.iter().enumerate() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        let dir = path
                            .parent()
                            .map(|d| d.display().to_string())
                            .unwrap_or_default();
                        let label = if dir.is_empty() {
                            name
                        } else {
                            format!("{name}  —  {dir}")
                        };
                        if icons::menu_item(ui, "open", &label, false, true).clicked() {
                            out = Some(Cmd::OpenRecent(i));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if icons::menu_item(ui, "clear", "清空最近文件", false, true).clicked() {
                        out = Some(Cmd::ClearRecent);
                        ui.close();
                    }
                });
                ui.separator();
                icons::menu_submenu(ui, "page_new", "新建", true, |ui| {
                    item(
                        ui,
                        "photo",
                        "从图片新建 PDF…（PNG/JPG）",
                        Cmd::NewPdfFromImage,
                        true, &mut out);
                    item(
                        ui,
                        "page_new",
                        "新建空白 PDF…（选图幅/方向）",
                        Cmd::NewBlankPdf,
                        true, &mut out);
                    item(
                        ui,
                        "page_import",
                        "新建 PDF（Word/PPT/Excel/DWG 模板）…",
                        Cmd::NewPdfFromTemplate,
                        true, &mut out);
                });
                icons::menu_submenu(ui, "save", "保存与导出", has_doc, |ui| {
                    item(
                        ui,
                        "save_as",
                        "另存为…（含标注）  Ctrl+Shift+S",
                        Cmd::SaveAs,
                        has_doc, &mut out);
                    item(
                        ui,
                        "lock",
                        "另存为加密 PDF（设密码）…",
                        Cmd::SaveAsEncrypted,
                        has_doc, &mut out);
                    item(
                        ui,
                        "photo",
                        "导出为图片（每页 PNG）…",
                        Cmd::ExportImages,
                        has_doc, &mut out);
                    item(
                        ui,
                        "export",
                        "写回 PDF 注解（另存新文件）…",
                        Cmd::Export,
                        has_doc, &mut out);
                    let has_user = self.annot.items.iter().any(|a| a.visible && !a.from_pdf);
                    item(
                        ui,
                        "list",
                        "导出标注清单 CSV（整改单）…",
                        Cmd::AnnotListCsv,
                        has_user, &mut out);
                });
                ui.separator();
                icons::menu_submenu(ui, "pages", "批量工具", true, |ui| {
                    item(ui, "pages", "合并多个 PDF…", Cmd::MergePdfs, true, &mut out);
                    item(
                        ui,
                        "photo",
                        if has_doc { "批量导出图片…（当前文件每页 PNG）" } else { "批量导出图片…（多个 PDF 每页 PNG）" },
                        Cmd::BatchExportImages,
                        true,
                        &mut out,
                    );
                    item(
                        ui,
                        "export",
                        if has_doc { "批量写回标注…（当前文件）" } else { "批量写回标注…（按各自侧车）" },
                        Cmd::BatchWriteBack,
                        true,
                        &mut out,
                    );
                    item(
                        ui,
                        "lock",
                        if has_doc { "批量加密 PDF…（当前文件）" } else { "批量加密 PDF…" },
                        Cmd::BatchEncrypt,
                        true,
                        &mut out,
                    );
                    item(ui, "pdf", "两版图纸对比…", Cmd::CompareVersions, true, &mut out);
                });
                icons::menu_submenu(ui, "theme", "文档处理", has_doc, |ui| {
                    item(
                        ui,
                        "theme",
                        "底图转灰度（另存新文件）…",
                        Cmd::GrayBase,
                        has_doc, &mut out);
                    item(
                        ui,
                        "save",
                        "替换底图…（保留标注）",
                        Cmd::ReplaceBase,
                        has_doc, &mut out);
                    item(
                        ui,
                        "photo",
                        "插入图片…（可正片叠底）",
                        Cmd::InsertImage,
                        has_doc, &mut out);
                    item(ui, "form", "表单填写（AcroForm）…", Cmd::Forms, has_doc, &mut out);
                });
                ui.separator();
                item(
                    ui,
                    "close",
                    "关闭当前标签页  Ctrl+W",
                    Cmd::CloseTab,
                    !self.tabs.is_empty(), &mut out);
                item(
                    ui,
                    "print",
                    "打印…  Ctrl+P",
                    Cmd::Print,
                    has_doc, &mut out);
            }
            MenuKind::Edit => {
                item(ui, "undo", "撤销  Ctrl+Z", Cmd::Undo, self.annot.can_undo(), &mut out);
                item(ui, "redo", "重做  Ctrl+Y", Cmd::Redo, self.annot.can_redo(), &mut out);
                ui.separator();
                item(
                    ui,
                    "select_all",
                    "全选我的标注  Ctrl+A",
                    Cmd::SelectAll,
                    has_doc, &mut out);
                item(
                    ui,
                    "copy",
                    "复制标注  Ctrl+C",
                    Cmd::CopyAnnots,
                    has_sel, &mut out);
                item(
                    ui,
                    "paste",
                    "粘贴标注  Ctrl+V",
                    Cmd::PasteAnnots,
                    !self.annot_clip.is_empty() && has_doc, &mut out);
                ui.separator();
                item(ui, "delete", "删除选中  Delete", Cmd::Delete, has_sel, &mut out);
                item(ui, "clear", "清空我的标注", Cmd::Clear, has_doc, &mut out);
            }
            MenuKind::Settings => {
                item(ui, "settings", "设置：比例尺 / 单位 / 小数 / 界面缩放", Cmd::Settings, true, &mut out);
                item(
                    ui,
                    "window_max",
                    if self.views.len() >= 2 {
                        "关闭分屏（回到单视口）"
                    } else {
                        "分屏查看（左右双视口）"
                    },
                    Cmd::ToggleSplit,
                    has_doc,
                    &mut out,
                );
                item(
                    ui,
                    "theme_dark",
                    "切换深浅主题",
                    Cmd::Theme,
                    true, &mut out,
                );
                item(ui, "help", "帮助  F1", Cmd::Help, true, &mut out);
                ui.separator();
                icons::menu_submenu(ui, "keyboard", "快捷键", true, |ui| {
                    item(
                        ui,
                        "keyboard",
                        "快捷键与全部功能一览…",
                        Cmd::Shortcuts,
                        true, &mut out);
                    item(
                        ui,
                        "keyboard",
                        "自定义快捷键…",
                        Cmd::KeymapEditor,
                        true, &mut out);
                });
                icons::menu_submenu(ui, "open", "文件关联", true, |ui| {
                    item(ui, "open", "关联 .pdf 文件（当前用户）", Cmd::AssociatePdf, true, &mut out);
                    item(ui, "close", "取消 .pdf 关联", Cmd::UnassociatePdf, true, &mut out);
                });
            }
            MenuKind::Pages => {
                icons::menu_submenu(ui, "page_new", "插入页面", has_doc, |ui| {
                    item(
                        ui,
                        "page_new",
                        "在当前页后插入空白页",
                        Cmd::InsertBlankPage,
                        has_doc, &mut out);
                    item(
                        ui,
                        "photo",
                        "用图片新建页面…（可多选，插在当前页后）",
                        Cmd::InsertImagePage,
                        has_doc, &mut out);
                    item(
                        ui,
                        "page_import",
                        "从另一个 PDF 插入页面…",
                        Cmd::InsertPagesFrom,
                        has_doc, &mut out);
                });
                icons::menu_submenu(ui, "pages", "页面操作", has_doc, |ui| {
                    item(
                        ui,
                        "copy",
                        "提取这些页为新 PDF…",
                        Cmd::ExtractPages,
                        has_doc, &mut out);
                    item(ui, "pages", "拆分成多个文件…", Cmd::SplitPages, has_doc, &mut out);
                    item(
                        ui,
                        "delete",
                        "删除当前页",
                        Cmd::DeletePage,
                        has_doc && self.page_count > 1, &mut out);
                    item(ui, "rotate", "当前页旋转 90°（改文件）", Cmd::RotatePage, has_doc, &mut out);
                });
                ui.separator();
                icons::menu_submenu(ui, "prev", "标签页", self.tabs.len() > 1, |ui| {
                    item(ui, "next", "下一个标签页  Ctrl+Tab", Cmd::NextTab, self.tabs.len() > 1, &mut out);
                    item(ui, "prev", "上一个标签页  Ctrl+Shift+Tab", Cmd::PrevTab, self.tabs.len() > 1, &mut out);
                });
            }
        }
        out
    }

    /// 执行工具栏命令（在界面闭包之后统一处理，避免借用冲突）。
    pub(crate) fn run_cmd(&mut self, cmd: Cmd, ctx: &egui::Context) {
        match cmd {
            Cmd::Open => {
                // 对话框放后台线程：阻塞式 pick_file() 会把当前帧卡住，窗口停在残帧上。
                if self.open_dialog_rx.is_none() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.open_dialog_rx = Some(rx);
                    std::thread::Builder::new()
                        .name("open-dialog".into())
                        .spawn(move || {
                            let path = rfd::FileDialog::new()
                                .add_filter("PDF 文档", &["pdf"])
                                .pick_file();
                            let _ = tx.send(path);
                        })
                        .ok();
                }
                let _ = ctx;
            }
            Cmd::OpenRecent(i) => {
                if let Some(p) = crate::prefs_path() {
                    if let Some(path) = kurisupdf::prefs::load_recent_files(&p).get(i).cloned() {
                        self.open_in_tab(&path, ctx);
                    }
                }
            }
            Cmd::ClearRecent => {
                if let Some(p) = crate::prefs_path() {
                    let _ = kurisupdf::prefs::clear_recent_files(&p);
                }
            }
            Cmd::ToggleSplit => {
                self.sync_fields_to_view0();
                if self.views.len() >= 2 {
                    // 关闭分屏：保留视口 0
                    self.views.truncate(1);
                    self.active_view = 0;
                } else {
                    // 开启分屏：右视口从当前状态复制，默认翻到下一页便于对比
                    let mut v1 = self.views.first().cloned().unwrap_or_else(crate::view_state::ViewState::new);
                    if v1.page_index + 1 < self.page_count.max(1) {
                        v1.page_index += 1;
                    }
                    self.views.push(v1);
                }
                ctx.request_repaint();
            }
            Cmd::Sidebar => {
                self.show_sidebar = !self.show_sidebar;
            }
            Cmd::ZoomIn => self.set_scale(self.scale * 1.2),
            Cmd::ZoomOut => self.set_scale(self.scale * (1.0 / 1.2)),
            Cmd::FitWidth => self.fit_width(self.last_viewport.width().max(400.0) - 40.0),
            Cmd::FitPage => {
                let a = self.last_viewport;
                self.fit_page((a.width() - 40.0).max(100.0), (a.height() - 40.0).max(100.0));
            }
            Cmd::Rotate => self.rotate_view(),
            Cmd::Continuous => self.toggle_continuous(),
            Cmd::Tool(t) => self.set_tool(t),
            Cmd::Undo => {
                self.annot.undo();
            }
            Cmd::Redo => {
                self.annot.redo();
            }
            Cmd::Save => self.save_all(),
            Cmd::Export => self.write_back_pdf(),
            Cmd::Delete => {
                self.begin_edit();
                self.annot.delete_selected();
            }
            Cmd::Clear => {
                self.begin_edit();
                self.annot.clear_user();
            }
            Cmd::Snap => {
                self.snap_enabled = !self.snap_enabled;
            }
            Cmd::List => {
                self.show_annot_list = !self.show_annot_list;
            }
            Cmd::Symbols => {
                self.show_symbols = !self.show_symbols;
                if !self.show_symbols {
                    self.pending_symbol = None;
                }
            }
            Cmd::Stamps => {
                self.show_stamps = !self.show_stamps;
                if !self.show_stamps {
                    self.pending_stamp = None;
                }
            }
            Cmd::Csv => self.export_csv(),
            Cmd::AnnotListCsv => self.export_annot_list_csv(),
            Cmd::MarkText(kind) => self.mark_text_selection(kind),
            Cmd::Shortcuts => self.show_shortcuts = true,
            Cmd::KeymapEditor => {
                self.show_keymap = !self.show_keymap;
                if !self.show_keymap {
                    self.key_capture = None;
                }
            }
            Cmd::Theme => {
                self.theme_dark = !self.theme_dark;
                self.toast(if self.theme_dark { "深色主题" } else { "浅色主题" });
            }
            Cmd::Settings => {
                self.show_settings = !self.show_settings;
            }
            Cmd::Help => {
                self.show_help = !self.show_help;
            }
            Cmd::AssociatePdf => {
                match std::env::current_exe().and_then(|e| {
                    kurisupdf::instance::associate_pdf(&e)
                        .map(|_| e)
                        .map_err(std::io::Error::other)
                }) {
                    Ok(exe) => self.toast(format!(
                        "已关联 .pdf 到 {}（当前用户）",
                        exe.display()
                    )),
                    Err(e) => self.toast(format!("关联失败：{e}")),
                }
            }
            Cmd::UnassociatePdf => match kurisupdf::instance::unassociate_pdf() {
                Ok(()) => self.toast("已取消 .pdf 关联（尽量恢复原关联）"),
                Err(e) => self.toast(format!("取消关联失败：{e}")),
            },
            Cmd::SaveAs => self.save_as_with_annots(),
            Cmd::SaveAsEncrypted => self.save_as_encrypted_dialog(),
            Cmd::CompareVersions => {
                if self.compare.is_none() {
                    let a = self.doc_path.clone();
                    self.compare = Some(crate::compare::CompareState::new(a));
                }
            }
            Cmd::Forms => {
                if self.doc.is_none() {
                    self.toast("先打开一个 PDF");
                } else {
                    self.show_forms = !self.show_forms;
                    if self.show_forms && !self.forms_loaded {
                        self.load_forms();
                    }
                }
            }
            Cmd::ExtractPages => {
                self.page_dialog = Some(PageDialog {
                    mode: PageDialogMode::Extract,
                    range: format!("{}", self.page_index + 1),
                    per_file: 1,
                    error: None,
                });
            }
            Cmd::SplitPages => {
                self.page_dialog = Some(PageDialog {
                    mode: PageDialogMode::Split,
                    range: String::new(),
                    per_file: 1,
                    error: None,
                });
            }
            Cmd::ExportImages => self.export_images(),
            Cmd::MergePdfs => self.merge_pdfs_dialog(),
            Cmd::BatchExportImages => self.batch_export_images_dialog(),
            Cmd::BatchWriteBack => self.batch_writeback_dialog(),
            Cmd::BatchEncrypt => {
                if self.doc_path.is_some() {
                    // 已打开文档时直接加密当前文件（含未保存页面改动）
                    self.save_as_encrypted_dialog();
                    return;
                }
                let Some(files) = rfd::FileDialog::new()
                    .set_title("选择要批量加密的 PDF")
                    .add_filter("PDF 文档", &["pdf"])
                    .pick_files()
                else {
                    return;
                };
                if files.is_empty() {
                    return;
                }
                let Some(dir) = rfd::FileDialog::new()
                    .set_title("加密结果存到哪个目录")
                    .pick_folder()
                else {
                    return;
                };
                let msg = format!(
                    "给选中的 {} 个 PDF 批量设打开密码（输出到 {}）",
                    files.len(),
                    dir.display()
                );
                self.pwd_dialog = Some(PwdDialog {
                    path: files[0].clone(),
                    text: String::new(),
                    message: msg,
                    mode: PwdMode::NewPassword,
                    batch: Some((files, dir)),
                });
            }
            Cmd::GrayBase => self.gray_base_to_file(ctx),
            Cmd::ReplaceBase => self.replace_base_dialog(ctx),
            Cmd::InsertImage => self.insert_image(ctx),
            Cmd::InsertBlankPage => self.insert_blank_page(ctx),
            Cmd::NewPdfFromImage => self.new_pdf_from_images(ctx),
            Cmd::NewBlankPdf => self.new_blank_pdf(ctx),
            Cmd::NewPdfFromTemplate => self.new_pdf_from_template(ctx),
            Cmd::InsertImagePage => self.insert_image_pages(ctx),
            Cmd::InsertPagesFrom => self.insert_pages_from_pdf(ctx),
            Cmd::DeletePage => self.delete_current_page(ctx),
            Cmd::RotatePage => self.rotate_current_page(ctx),
            Cmd::CloseTab => self.close_tab(self.active_tab),
            Cmd::NextTab => {
                if self.tabs.len() > 1 {
                    self.switch_tab((self.active_tab + 1) % self.tabs.len());
                }
            }
            Cmd::PrevTab => {
                if self.tabs.len() > 1 {
                    let n = self.tabs.len();
                    self.switch_tab((self.active_tab + n - 1) % n);
                }
            }
            Cmd::SelectAll => {
                self.annot.selected = None;
                self.annot.multi = self
                    .annot
                    .items
                    .iter()
                    .filter(|a| !a.from_pdf && a.visible)
                    .map(|a| a.id)
                    .collect();
                let n = self.annot.multi.len();
                self.toast(format!("已选中 {n} 个标注"));
            }
            Cmd::CopyAnnots => self.copy_annots(),
            Cmd::PasteAnnots => self.paste_annots(),
            Cmd::Print => self.print_current(),
        }
    }

}
