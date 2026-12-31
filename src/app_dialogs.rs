//! 各类对话框：设置、快捷键、帮助、密码、页码范围、图库、文字编辑、PDFium 提示。

use crate::shortcuts;
use crate::{
    num_cursor, prefs_path, shape_kind_label, trim_num, PageDialogMode, PaperSize, PwdMode,
    ScaleMode, KEYMAP, STANDARD_SCALES,
};
use eframe::egui;
use kurisupdf::annotations::{fmt_value, units_to_mm, MeasureUnit, Pt, Shape, SubSel, TextAlign, Tool};

use crate::PdfApp;

impl PdfApp {
    /// 关闭有未保存页面改动的标签页前的确认：保存并关闭 / 不保存关闭 / 取消。
    pub(crate) fn tab_close_confirm_window(&mut self, ctx: &egui::Context) {
        let Some(i) = self.pending_close else {
            return;
        };
        if i >= self.tabs.len() {
            self.pending_close = None;
            return;
        }
        if !self.tab_dirty(i) {
            self.pending_close = None;
            self.close_tab_now(i);
            return;
        }
        let title = self.tabs[i].title.clone();
        let mut open = true;
        let mut save_close = false;
        let mut discard_close = false;
        let mut cancel = false;
        egui::Window::new("关闭标签页")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(460.0, 300.0))
            .show(ctx, |ui| {
                ui.label(format!(
                    "「{title}」有未保存的页面改动，关闭前要保存吗？"
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("保存并关闭").clicked() {
                        save_close = true;
                    }
                    if ui.button("不保存关闭").clicked() {
                        discard_close = true;
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
            });
        if save_close {
            // save_all 只对当前标签页操作；关后台标签时先切过去再保存
            if i != self.active_tab {
                self.switch_tab(i);
            }
            self.save_all();
            if i < self.tabs.len() && !self.tab_dirty(i) {
                self.pending_close = None;
                self.close_tab_now(i);
            }
            // 保存失败/另存取消：保留标签页和确认框，用户可重试或取消
        } else if discard_close {
            self.pending_close = None;
            self.close_tab_now(i);
        } else if cancel || !open {
            self.pending_close = None;
        }
    }

    /// 叠放标注的候选列表：列出被压住的标注，弹出时属性条先收起，点画布 / Esc / 指针走开就收。
    pub(crate) fn pick_window(&mut self, ctx: &egui::Context) {
        let Some(mut pick) = self.pick_list.take() else {
            self.pick_hover = None;
            return;
        };
        // 位置脏了（视口还没算出来之类）就别弹，弹到无穷远处等于没弹
        if !pick.at.is_finite() {
            return;
        }
        // 文档换了 / 标注被删掉：候选全没了就收起
        pick.ids.retain(|id| self.annot.get(*id).is_some());
        if pick.ids.len() < 2 {
            return;
        }

        let width = 240.0;
        let rows = pick.ids.len().min(9);
        let height = 56.0 + rows as f32 * 22.0;
        let screen = ctx.content_rect();
        // 默认落在指针右下方；贴边就翻到另一侧，绝不超出窗口
        let mut pos = pick.at + egui::vec2(15.0, 12.0);
        if pos.x + width > screen.right() - 6.0 {
            pos.x = pick.at.x - width - 15.0;
        }
        if pos.y + height > screen.bottom() - 6.0 {
            pos.y = (pick.at.y - height - 12.0).max(screen.top() + 6.0);
        }
        pos.x = pos.x.max(screen.left() + 6.0);
        pos.y = pos.y.max(screen.top() + 6.0);

        let selected = self.annot.selected;
        let total = pick.ids.len();
        let mut chosen: Option<u64> = None;
        // 指针停在哪一行：画布上对应的那个要亮起来，才分得清两行「矩形」
        let mut hovered: Option<u64> = None;
        let style = ctx.global_style();
        // 底色不透明一点：它要压在图纸/属性条上，透太多就看不清字
        let base = ctx
            .style_of(egui::Theme::from_dark_mode(self.theme_dark))
            .visuals
            .window_fill;
        let fill = egui::Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 240);
        let frame = egui::Frame::window(&style).fill(fill).shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: egui::Color32::from_black_alpha(60),
        });

        let win = egui::Window::new("annot_pick_list")
            .id(egui::Id::unique("annot_pick_list"))
            .frame(frame)
            .title_bar(false)
            .movable(false)
            .collapsible(false)
            .resizable(false)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(
                    egui::RichText::new(format!("这里叠了 {total} 个"))
                        .small()
                        .strong(),
                );
                ui.label(
                    egui::RichText::new("从上到下列出 · 点一个选中 · Alt+点击轮换")
                        .small()
                        .weak(),
                );
                ui.separator();
                for (i, id) in pick.ids.iter().take(rows).enumerate() {
                    let Some(a) = self.annot.get(*id) else { continue };
                    let kind = shape_kind_label(&a.shape);
                    let (r, g, b) = (a.style.stroke[0], a.style.stroke[1], a.style.stroke[2]);
                    // 文字类标注带上内容前几个字，两行「矩形」才分得清
                    let extra = a
                        .shape
                        .text()
                        .map(|t| {
                            let t: String = t.chars().take(8).collect();
                            format!("「{t}」")
                        })
                        .unwrap_or_default();
                    let label = format!("{}. {}{extra}", i + 1, kind);
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(11.0, 11.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(rect, 2.0, egui::Color32::from_rgb(r, g, b));
                        let resp = ui.selectable_label(selected == Some(*id), label);
                        if resp.hovered() {
                            hovered = Some(*id);
                        }
                        if resp.clicked() {
                            chosen = Some(*id);
                        }
                    });
                }
                if total > rows {
                    ui.label(
                        egui::RichText::new(format!(
                            "还有 {} 个，可在「标注列表」里找",
                            total - rows
                        ))
                        .small()
                        .weak(),
                    );
                }
            });

        self.pick_hover = hovered;
        if let Some(id) = chosen {
            self.annot.select_only(id);
            self.annot.sub = SubSel::None;
            let (kind, style, from_pdf) = match self.annot.get(id) {
                Some(a) => (shape_kind_label(&a.shape), a.style.clone(), false),
                None => ("", self.annot.style.clone(), true),
            };
            if !from_pdf {
                self.annot.style = style;
            }
            self.status = format!("已选中：{kind}");
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        // 指针既不在列表上、也早离开了原地：收起来（不然它会一直挂着挡视线）
        let rect = win.map(|w| w.response.rect).unwrap_or(egui::Rect::NOTHING);
        let keep = match ctx.input(|i| i.pointer.hover_pos()) {
            Some(p) => rect.expand(10.0).contains(p) || p.distance(pick.at) < 40.0,
            None => true,
        };
        if keep {
            self.pick_list = Some(pick);
        }
    }

    pub(crate) fn pdfium_help_window(&mut self, ctx: &egui::Context) {
        if self.pdfium.is_some() || self.pdfium_help_dismissed {
            return;
        }
        let mut close = false;
        egui::Window::new("需要 PDFium 渲染库")
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(360.0, 200.0))
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                ui.label("本程序用 PDFium 渲染 PDF，需要 pdfium.dll（Windows x64）。");
                ui.label(
                    egui::RichText::new(
                        "把 pdfium.dll 放到程序同目录，或放在程序旁的 lib/bin/ 下即可自动加载。",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("选择 pdfium.dll…").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("PDFium 动态库", &["dll"])
                            .pick_file()
                        {
                            self.try_bind_pdfium(&path);
                        }
                    }
                    if ui.button("知道了").clicked() {
                        close = true;
                    }
                });
            });
        if close {
            // 关闭只是隐藏，下次启动还会提示
            self.pdfium_help_dismissed = true;
        }
    }

    pub(crate) fn calib_window(&mut self, ctx: &egui::Context) {
        let Some((page, a, b, mut text)) = self.calib_dialog.take() else {
            return;
        };
        let dist_pt = a.dist(&b).max(1e-6);
        let mut unit = self.annot.measure_unit;
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;

        egui::Window::new("校准比例尺")
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(420.0, 220.0))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(260.0);
                ui.label(format!("图上两点距离：{dist_pt:.2} pt"));
                ui.horizontal(|ui| {
                    ui.label("实际长度");
                    ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .desired_width(90.0)
                            .hint_text("例如 100"),
                    );
                    egui::ComboBox::from_id_salt("calib_unit")
                        .selected_text(unit.label())
                        .width(56.0)
                        .show_ui(ui, |ui| {
                            for opt in MeasureUnit::ALL {
                                ui.selectable_value(&mut unit, opt, opt.label());
                            }
                        });
                });
                ui.label(
                    egui::RichText::new("输入图纸上标注的真实尺寸，之后所有测量都按这个比例")
                        .small()
                        .weak(),
                );
                ui.horizontal(|ui| {
                    if ui.button("确定").clicked() {
                        apply = true;
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });

        if apply {
            match text.trim().parse::<f32>() {
                Ok(v) if v > 0.0 => {
                    let mm = units_to_mm(v, unit);
                    self.annot.scale.mm_per_pt = mm / dist_pt;
                    self.annot.measure_unit = unit;
                    self.annot.scale.desc = format!(
                        "两点标定：{:.2}pt = {}",
                        dist_pt,
                        fmt_value(v, 2, unit)
                    );
                    self.annot.touch();
                    self.scale_mode = ScaleMode::Measure;
                    self.begin_edit();
                    self.toast(format!("比例已标定：1pt = {:.4} mm", self.annot.scale.mm_per_pt));
                }
                _ => {
                    self.toast("校准失败：请输入正数");
                    self.calib_dialog = Some((page, a, b, text));
                }
            }
        } else if !cancel && open {
            self.calib_dialog = Some((page, a, b, text));
        }
    }

    pub(crate) fn help_window(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let mut open = true;
        egui::Window::new("帮助 · 快捷键")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(320.0, 120.0))
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                let max_h = (ctx.content_rect().height() * 0.6).max(180.0);
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                egui::Grid::new("help_grid")
                    .num_columns(2)
                    .spacing([18.0, 4.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for (k, v) in [
                            ("G / H / F", "标注模式 / 手型模式 / 文字（选字）模式"),
                            ("右键", "切换 标注 / 手型 / 选字 模式"),
                            ("← → ↑ ↓ / 滚轮", "平移"),
                            ("PageUp / PageDown", "翻页（连续模式下翻一屏）"),
                            ("Home / End", "首页 / 末页"),
                            ("+ / -", "放大 / 缩小"),
                            ("0", "实际大小 100%"),
                            ("Ctrl+1 / Ctrl+2", "适应宽度 / 适合页面"),
                            ("R", "顺时针旋转视图 90°"),
                            ("Ctrl+滚轮", "以指针为锚点缩放"),
                            ("Delete", "删除选中顶点"),
                            ("Ctrl+Z / Ctrl+Y", "撤销 / 重做"),
                            ("Ctrl+S", "保存标注到项目文件"),
                            ("Ctrl+D", "原地复制选中标注"),
                            ("Ctrl+A", "全选我的标注"),
                            ("Ctrl+C / Ctrl+V", "复制 / 粘贴标注（有文字选中时优先复制文字）"),
                            ("Ctrl+] / Ctrl+[", "上移 / 下移一层（加 Shift 顶到最上/最下）"),
                            ("Alt+点击", "在叠放的标注里轮换选中（大框盖住小框时）"),
                            ("Ctrl+W", "关闭当前标签页"),
                            ("Ctrl+Tab", "切换标签页（Shift 反向）"),
                            ("Ctrl+Shift+S", "另存为（含标注）"),
                            ("Ctrl＋键盘图标菜单", "设置 / 快捷键与全部功能一览"),
                            ("Esc", "取消当前操作 / 关闭弹窗"),
                            ("Alt（拖动时）", "临时关闭吸附"),
                            ("Shift（画线时）", "约束到 0° / 45° / 90°"),
                            ("F1", "打开 / 关闭本帮助"),
                        ] {
                            ui.label(egui::RichText::new(k).strong());
                            ui.label(v);
                            ui.end_row();
                        }
                    });
                    });
            });
        self.show_help = open;
    }

    /// 把文字编辑框里的内容写回标注并关闭编辑框。
    pub(crate) fn commit_text_editor(&mut self) {
        let Some(ed) = self.text_editor.take() else {
            return;
        };
        if ed.text != ed.original && !ed.undo_pushed {
            self.begin_edit();
        }
        if let Some(a) = self.annot.get_mut(ed.id) {
            if let Some(t) = a.shape.text_mut() {
                *t = ed.text;
            }
        }
        self.editor_rect = None;
    }

    pub(crate) fn text_editor_window(&mut self, ctx: &egui::Context) {
        // 输入状态下点到编辑框外面（含属性窗里的旋转/字号/列表等控件）就先把文字写回并退出编辑：
        // 否则编辑浮层会继续用旧尺寸/横排覆盖画布，看起来像旋转/列表命令无效。
        if self.text_editor.is_some() {
            let pressed = ctx.input(|i| i.pointer.primary_pressed());
            let pos = ctx.input(|i| i.pointer.interact_pos());
            if pressed {
                if let (Some(er), Some(pos)) = (self.editor_rect, pos) {
                    if !er.contains(pos) {
                        self.commit_text_editor();
                    }
                }
            }
        }
        let Some(mut ed) = self.text_editor.take() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;

        // 所见即所得：边输入边把文字写进标注，让文字框/标签框和字号随内容实时调整；
        // 撤销快照只在第一次真正改动时压一次。
        if ed.text != ed.original && !ed.undo_pushed {
            self.begin_edit();
            ed.undo_pushed = true;
        }
        let mut changed_shape = false;
        if let Some(a) = self.annot.get_mut(ed.id) {
            if let Some(t) = a.shape.text_mut() {
                if *t != ed.text {
                    *t = ed.text.clone();
                    changed_shape = true;
                }
            }
        }
        if changed_shape && ed.undo_pushed {
            self.mark_annotations_dirty();
        }

        // 取当前标注的绘制参数；旋转过的标注用烘焙后的 pos，和画布画文字的位置一致。
        let info = self.annot.get(ed.id).map(|a| {
            let style = a.style.clone();
            let shape = if a.rot != 0.0 {
                let (ob0, ob1) = a.shape.bounds();
                let spin_c = Pt::new((ob0.x + ob1.x) * 0.5, (ob0.y + ob1.y) * 0.5);
                a.shape.rotated(spin_c, a.rot).unwrap_or_else(|| a.shape.clone())
            } else {
                a.shape.clone()
            };
            (a.page, shape, style)
        });
        let Some((page, shape, style)) = info else {
            self.editor_rect = None;
            return;
        };

        let color = self.stroke_color(&style);
        let px = self.font_px(&style);
        let line_height = px * style.line_spacing.clamp(0.8, 3.0);
        let family = self.text_family(&style);
        let font_id = egui::FontId::new(px, family);
        let style_for_layout = style.clone();
        let avail = self.last_viewport;

        // 先按画布同一套排版规则量出当前文字尺寸，用来确定编辑框的精确位置与大小。
        let measure = {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = f32::INFINITY;
            job.append(
                &ed.text,
                0.0,
                egui::TextFormat {
                    font_id: font_id.clone(),
                    color,
                    italics: style.text_italic,
                    line_height: Some(line_height),
                    ..Default::default()
                },
            );
            ctx.fonts_mut(|f| f.layout_job(job))
        };
        let galley_size = measure.size();

        let fallback = egui::pos2(340.0, 180.0);
        let origin = match &shape {
            Shape::Text { pos, .. } => {
                let sp = self
                    .pdf_to_screen(page, *pos, avail)
                    .unwrap_or(fallback);
                let dx = match style.text_align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => -galley_size.x * 0.5,
                    TextAlign::Right => -galley_size.x,
                };
                sp + egui::vec2(if style.text_vertical { 0.0 } else { dx }, 0.0)
            }
            Shape::Label { pos, .. } => {
                let sp = self
                    .pdf_to_screen(page, *pos, avail)
                    .unwrap_or(fallback);
                // 与画布标签文字框一致：文字起点 = pos + pad(6, 3)
                sp + egui::vec2(6.0, 3.0)
            }
            _ => fallback,
        };
        let editor_size = egui::vec2(
            (galley_size.x + px * 0.6 + 4.0).max(24.0),
            (galley_size.y.max(line_height) + 2.0).max(px.max(12.0) * 1.2),
        );

        let layout_font = font_id.clone();
        let mut layouter = move |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap_width: f32| {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = f32::INFINITY;
            job.append(
                buf.as_str(),
                0.0,
                egui::TextFormat {
                    font_id: layout_font.clone(),
                    color: color,
                    italics: style_for_layout.text_italic,
                    underline: if style_for_layout.text_underline {
                        egui::Stroke::new(1.2, color)
                    } else {
                        egui::Stroke::NONE
                    },
                    line_height: Some(line_height),
                    ..Default::default()
                },
            );
            ui.fonts_mut(|f| f.layout_job(job))
        };

        let bold = style.text_bold;
        let area = egui::Area::new(egui::Id::unique("text_editor"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                let out = egui::TextEdit::multiline(&mut ed.text)
                    .desired_width(editor_size.x)
                    .desired_rows(1)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .font(font_id.clone())
                    .text_color(color)
                    .layouter(&mut layouter)
                    .show(ui);
                if bold {
                    // 画布加粗是重复画一遍偏移 0.7px，这里同样处理，保持所见即所得
                    ui.painter().galley(
                        out.galley_pos + egui::vec2(0.7, 0.0),
                        out.galley.clone(),
                        color,
                    );
                }
                if !out.response.has_focus() {
                    out.response.request_focus();
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
            });

        self.editor_rect = Some(area.response.rect);

        if apply {
            self.text_editor = Some(ed);
            self.commit_text_editor();
            return;
        }
        if cancel {
            // 取消：把实时写进标注的文字恢复成打开编辑框时的原文
            if let Some(a) = self.annot.get_mut(ed.id) {
                if let Some(t) = a.shape.text_mut() {
                    *t = ed.original;
                }
            }
            if ed.undo_pushed {
                self.mark_annotations_dirty();
            }
            self.editor_rect = None;
            return;
        }
        self.text_editor = Some(ed);
    }

    /// 还没打开文档时的画布：整块都能点，点了就弹文件选择。
    pub(crate) fn pwd_window(&mut self, ctx: &egui::Context) {
        if self.pwd_dialog.is_none() {
            return;
        }
        let mut open = true;
        let mut submit = false;
        let mut cancel = false;
        if let Some(d) = &mut self.pwd_dialog {
            egui::Window::new("需要密码")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(egui::pos2(470.0, 240.0))
                .show(ctx, |ui| {
                    ui.label(&d.message);
                    ui.label(
                        egui::RichText::new(d.path.display().to_string())
                            .small()
                            .weak(),
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut d.text)
                            .password(true)
                            .hint_text("密码")
                            .desired_width(230.0),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit = true;
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let ok_label = if d.batch.is_some() { "加密" } else { "打开" };
                        if ui.button(ok_label).clicked() {
                            submit = true;
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    });
                });
        }
        if submit {
            let (path, pwd, mode, batch) = {
                let d = self.pwd_dialog.as_ref().unwrap();
                (d.path.clone(), d.text.clone(), d.mode, d.batch.clone())
            };
            if mode == PwdMode::NewPassword {
                self.pwd_dialog = None;
                if pwd.trim().is_empty() {
                    self.toast("密码不能为空");
                    return;
                }
                if let Some((files, dir)) = batch {
                    self.batch_encrypt_start(files, dir, pwd);
                } else {
                    self.save_as_encrypted(&path, &pwd);
                }
                return;
            }
            self.password = Some(pwd);
            self.open_pdf(&path, ctx);
            if self.pending_open.is_some() {
                // PDFium 正被后台任务占着：没立即打开不是密码错，下一帧会重试
                self.pwd_dialog = None;
                self.toast("正在解锁…");
            } else if self.doc.is_some() {
                self.pwd_dialog = None;
                self.toast("已解锁");
            } else if let Some(d) = &mut self.pwd_dialog {
                d.message = "密码不对，再试一次".to_string();
                d.text.clear();
            }
        } else if cancel || !open {
            self.pwd_dialog = None;
            self.password = None;
            if self.doc.is_none() && !self.tabs.is_empty() {
                self.close_tab(self.active_tab);
            }
        }
    }

    /// 新建空白 PDF 对话框：选 A0~A4 图幅和纵向/横向，确认后按尺寸生成单页。
    pub(crate) fn blank_pdf_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(d) = self.blank_pdf_dialog.as_ref() else {
            return;
        };
        let mut paper = d.paper;
        let mut landscape = d.landscape;
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        egui::Window::new("新建空白 PDF")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(470.0, 220.0))
            .show(ctx, |ui| {
                ui.label("图幅");
                ui.horizontal(|ui| {
                    for opt in PaperSize::ALL {
                        if ui.selectable_label(opt == paper, opt.label()).clicked() {
                            paper = opt;
                        }
                    }
                });
                ui.add_space(2.0);
                ui.label("方向");
                ui.horizontal(|ui| {
                    if ui.selectable_label(!landscape, "纵向").clicked() {
                        landscape = false;
                    }
                    if ui.selectable_label(landscape, "横向").clicked() {
                        landscape = true;
                    }
                });
                let (pw, ph) = paper.portrait_mm();
                let (mw, mh) = if landscape { (ph, pw) } else { (pw, ph) };
                let (wpt, hpt) = paper.size_pt(landscape);
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "页面尺寸：{mw:.0} × {mh:.0} mm（{wpt:.0} × {hpt:.0} pt）"
                    ))
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("确定").clicked() {
                        ok = true;
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
            });
        if ok {
            self.blank_pdf_dialog = None;
            self.create_blank_pdf(ctx, paper, landscape);
        } else if cancel || !open {
            self.blank_pdf_dialog = None;
        } else if let Some(d) = &mut self.blank_pdf_dialog {
            d.paper = paper;
            d.landscape = landscape;
        }
    }

    /// 提取 / 拆分页面对话框。
    pub(crate) fn page_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(d) = self.page_dialog.as_ref() else {
            return;
        };
        let mode = d.mode;
        let total = self.page_count;
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        let mut error = d.error.clone();
        let mut range = d.range.clone();
        let mut per_file = d.per_file;
        egui::Window::new(match mode {
            PageDialogMode::Extract => "提取页面",
            PageDialogMode::Split => "拆分文件",
        })
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(egui::pos2(450.0, 220.0))
        .show(ctx, |ui| {
            match mode {
                PageDialogMode::Extract => {
                    ui.label(format!("共 {total} 页。要提取哪些页？留空 = 全部"));
                    ui.add(
                        egui::TextEdit::singleline(&mut range)
                            .hint_text("例：1-3,5")
                            .desired_width(200.0),
                    );
                    ui.label(egui::RichText::new("提取结果会存成一个新的 PDF").small().weak());
                }
                PageDialogMode::Split => {
                    ui.label(format!("共 {total} 页。每个文件放几页？"));
                    num_cursor(&ui.add(
                        egui::DragValue::new(&mut per_file).range(1..=total.max(1) as i32),
                    ));
                    ui.label(
                        egui::RichText::new("选一个目录，会生成 <名字>-01.pdf、-02.pdf …")
                            .small()
                            .weak(),
                    );
                }
            }
            if let Some(e) = &error {
                ui.label(egui::RichText::new(e).color(ui.visuals().error_fg_color));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("确定").clicked() {
                    ok = true;
                }
                if ui.button("取消").clicked() {
                    cancel = true;
                }
            });
        });
        if ok {
            match mode {
                PageDialogMode::Extract => match Self::parse_page_range(&range, total) {
                    Ok(pages) => {
                        self.page_dialog = None;
                        self.extract_pages_to(&pages);
                    }
                    Err(e) => error = Some(e),
                },
                PageDialogMode::Split => {
                    self.page_dialog = None;
                    self.split_pages(per_file.max(1) as usize);
                }
            }
        }
        if cancel || !open {
            self.page_dialog = None;
        } else if let Some(d) = &mut self.page_dialog {
            d.range = range;
            d.per_file = per_file;
            d.error = error;
        }
    }

    /// 设置面板：比例 / 单位 / 小数 / 显示项 / 界面缩放。
    /// 「快捷键与全部功能」：把 KEYMAP 整张表按分组列出来，可搜索。
    /// G / H / F 切换三种浏览模式（带了 Ctrl / Alt 就不管，留给别的快捷键）。
    pub(crate) fn apply_mode_keys(&mut self, ctx: &egui::Context) {
        use shortcuts::Action;
        for (action, tool) in [
            (Action::ModeSelect, Tool::Select),
            (Action::ModeHand, Tool::Hand),
            (Action::ModeText, Tool::TextSelect),
        ] {
            if self.shortcuts.matches(ctx, action) {
                if self.annot.tool != tool {
                    self.set_tool(tool);
                }
                break;
            }
        }
    }

    /// 「自定义快捷键」窗口：列表 + 改键捕获 + 恢复默认（存 exe 旁 conf）。
    pub(crate) fn keymap_window(&mut self, ctx: &egui::Context) {
        if !self.show_keymap {
            return;
        }
        // 正在等待按新键：拿到本帧的按键就写入配置
        if let Some(action) = self.key_capture {
            if let Some((key, mods)) = shortcuts::ShortcutMap::capture_key(ctx) {
                let no_mods = !mods.shift && !mods.alt && !(mods.command || mods.ctrl);
                if key == egui::Key::Escape && no_mods {
                    self.key_capture = None;
                } else if key == egui::Key::Backspace && no_mods {
                    self.shortcuts.set(action, Vec::new());
                    self.save_shortcuts_and_toast();
                    self.key_capture = None;
                } else {
                    let combo = shortcuts::combo_from_capture(key, mods);
                    self.shortcuts.set(action, vec![combo]);
                    self.save_shortcuts_and_toast();
                    self.key_capture = None;
                }
            }
            ctx.request_repaint();
        }
        let mut open = true;
        let mut capture_action: Option<shortcuts::Action> = None;
        let mut reset = false;
        egui::Window::new("自定义快捷键")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_pos(egui::pos2(430.0, 120.0))
            .default_width(430.0)
            .default_height(520.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(
                        "点「改…」后按下新组合键；Esc 取消，Backspace 清除绑定。相同组合会自动从别的动作移除。",
                    )
                    .small()
                    .weak(),
                );
                ui.horizontal(|ui| {
                    if ui.button("全部恢复默认").clicked() {
                        reset = true;
                    }
                    if self.key_capture.is_some() {
                        ui.label(egui::RichText::new("等待按键…（按 Esc 取消）").strong());
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("keymap_editor_grid")
                            .num_columns(3)
                            .spacing([10.0, 4.0])
                            .show(ui, |ui| {
                                for action in shortcuts::Action::ALL {
                                    let capturing = self.key_capture == Some(action);
                                    ui.label(action.label());
                                    let txt = if capturing {
                                        "按新键…".to_owned()
                                    } else {
                                        self.shortcuts.display(action)
                                    };
                                    ui.label(egui::RichText::new(txt).monospace());
                                    if ui.small_button("改…").clicked() {
                                        capture_action = Some(action);
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            });
        if let Some(a) = capture_action {
            self.key_capture = Some(a);
            ctx.request_repaint();
        }
        if reset {
            self.shortcuts.reset_defaults();
            self.save_shortcuts_and_toast();
            self.key_capture = None;
            self.toast("快捷键已恢复默认");
        }
        self.show_keymap = open;
        if !open {
            self.key_capture = None;
        }
    }

    fn save_shortcuts_and_toast(&mut self) {
        if let Err(e) = self.shortcuts.save(crate::shortcuts_path().as_deref()) {
            self.toast(format!("快捷键保存失败：{e}"));
        } else {
            self.toast("快捷键已保存");
        }
    }

    pub(crate) fn shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut open = true;
        egui::Window::new("快捷键与全部功能")
            .open(&mut open)
            .default_pos(egui::pos2(420.0, 120.0))
            .default_width(430.0)
            .default_height(520.0)
            .resizable(true)
            .vscroll(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("搜索");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.shortcuts_filter)
                            .hint_text("功能名或快捷键，如 撤销 / Ctrl+S")
                            .desired_width(260.0),
                    );
                    if ui.small_button("清除").clicked() {
                        self.shortcuts_filter.clear();
                    }
                });
                ui.label(
                    egui::RichText::new("没有快捷键的功能，用工具栏按钮 / 右键菜单 / 属性面板操作")
                        .small()
                        .weak(),
                );
                ui.separator();
                let kw = self.shortcuts_filter.trim().to_lowercase();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut any = false;
                        for (group, items) in KEYMAP {
                            let hits: Vec<&(&str, &str)> = items
                                .iter()
                                .filter(|(n, k)| {
                                    kw.is_empty()
                                        || n.to_lowercase().contains(&kw)
                                        || k.to_lowercase().contains(&kw)
                                })
                                .collect();
                            if hits.is_empty() {
                                continue;
                            }
                            any = true;
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new(*group).strong());
                            egui::Grid::new(*group)
                                .num_columns(2)
                                .spacing([12.0, 2.0])
                                .min_col_width(0.0)
                                .show(ui, |ui| {
                                    for (name, keys) in hits {
                                        ui.label(*name);
                                        let is_bound = *keys != "—";
                                        let mut rt = egui::RichText::new(*keys).monospace();
                                        if is_bound {
                                            rt = rt.strong();
                                        } else {
                                            rt = rt.weak();
                                        }
                                        ui.label(rt);
                                        ui.end_row();
                                    }
                                });
                        }
                        if !any {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("没有匹配的功能").weak(),
                            );
                        }
                    });
            });
        self.show_shortcuts = open;
    }

    /// 「存进图库」：名字 / 分类确认一下就写进 `symbols/`。
    pub(crate) fn capture_symbol_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.capture_symbol.take() else {
            return;
        };
        let mut open = true;
        let mut commit = false;
        let mut cancel = false;
        egui::Window::new("存进图库")
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(430.0, 220.0))
            .default_width(300.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "把选中的 {} 个图形存成一个符号（归一化到 0~1，任何尺寸都能用）",
                        self.annot.selected_ids().len()
                    ))
                    .small()
                    .weak(),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.name)
                            .desired_width(190.0)
                            .hint_text("例如：单扇防火门"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("编号");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.id)
                            .desired_width(190.0)
                            .hint_text("user-door-1"),
                    )
                    .on_hover_text("写进侧车的标识；只允许字母、数字、-、_（1–64 字符），改了图库内容别复用旧编号");
                });
                ui.horizontal(|ui| {
                    ui.label("分类");
                    egui::ComboBox::from_id_salt("capture_cat")
                        .selected_text(dlg.category.label())
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for c in kurisupdf::symbols::SymbolCategory::ALL {
                                ui.selectable_value(&mut dlg.category, c, c.label());
                            }
                        });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("存进图库").clicked() {
                        commit = true;
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
            });
        if commit {
            self.capture_symbol = Some(dlg);
            self.commit_capture_symbol();
        } else if cancel || !open {
        } else {
            self.capture_symbol = Some(dlg);
        }
    }

    /// 图章与签名：常用文字章一键选，或输入自定义字；图片章复用「插入图片」。
    pub(crate) fn stamps_window(&mut self, ctx: &egui::Context) {
        if !self.show_stamps {
            return;
        }
        let mut open = true;
        // 关窗时打开着的待放置章也要清掉
        let mut chosen: Option<String> = None;
        let mut insert_img = false;
        let mut close_pending = false;
        egui::Window::new("图章与签名")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos(egui::pos2(430.0, 150.0))
            .default_width(300.0)
            .show(ctx, |ui| {
                let max_h = (ctx.content_rect().height() * 0.6).max(180.0);
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                ui.label(
                    egui::RichText::new("点一个章，再点图纸落位；可连续盖，Esc 取消")
                        .small()
                        .weak(),
                );
                ui.horizontal(|ui| {
                    ui.label("文字");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.stamp_text)
                            .desired_width(150.0)
                            .hint_text("例如：已审 / 作废"),
                    );
                    if ui.button("用这个字").clicked()
                        && !self.stamp_text.trim().is_empty()
                    {
                        chosen = Some(self.stamp_text.trim().to_owned());
                    }
                });
                ui.add_space(2.0);
                ui.label(egui::RichText::new("常用章").small().weak());
                ui.horizontal_wrapped(|ui| {
                    for t in ["已审", "已校", "作废", "合格", "竣工图", "待改"] {
                        let on = self.pending_stamp.as_deref() == Some(t);
                        if ui.selectable_label(on, t).clicked() {
                            chosen = Some(t.to_owned());
                        }
                    }
                });
                ui.separator();
                if ui
                    .button("插入图片章 / 签名…")
                    .on_hover_text("图片作为 /Stamp 写回；正片叠底可去掉白底")
                    .clicked()
                {
                    insert_img = true;
                }
                match &self.pending_stamp {
                    Some(t) => {
                        ui.label(
                            egui::RichText::new(format!("当前待盖章：{t}（点图纸落位）")).small(),
                        );
                    }
                    None => {
                        ui.label(egui::RichText::new("当前：未选图章").small().weak());
                    }
                }
                if ui.button("取消待盖章").clicked() {
                    close_pending = true;
                }
                    });
            });
        if let Some(t) = chosen {
            self.stamp_text = t.clone();
            self.pending_stamp = Some(t);
            self.annot.tool = Tool::Select;
        }
        if close_pending {
            self.pending_stamp = None;
        }
        if insert_img {
            self.insert_image(ctx);
        }
        self.show_stamps = open;
        if !open {
            self.pending_stamp = None;
        }
    }

    /// 建筑图库：按分类列出符号，点一下选中、再点画布落位。
    pub(crate) fn symbols_window(&mut self, ctx: &egui::Context) {
        if !self.show_symbols {
            return;
        }
        let mut open = true;
        let mut chosen: Option<String> = None;
        let scr = ctx.content_rect();
        let pos = egui::pos2(
            (scr.center().x - 300.0).clamp(scr.left() + 16.0, scr.right() - 300.0),
            (scr.top() + 110.0).max(scr.top() + 40.0),
        );
        let mut cat = self.symbol_category;
        let mut drag_started: Option<String> = None;
        let mut delete_id: Option<String> = None;
        let mut export_id: Option<String> = None;
        let user_ids: std::collections::HashSet<String> = self
            .symbols
            .all()
            .iter()
            .filter(|d| self.symbols.source_file(&d.id).is_some())
            .map(|d| d.id.clone())
            .collect();
        let win = egui::Window::new("建筑图库")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_pos(pos)
            .default_width(288.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let has_sel = !self.annot.selected_ids().is_empty();
                    if ui
                        .button("从选中图形存入…")
                        .on_hover_text("把画布上选中的图形归一化成图库符号")
                        .clicked()
                        && has_sel
                    {
                        self.begin_capture_symbol();
                    }
                    if ui
                        .button("导入…")
                        .on_hover_text("读一个 .kurisu-symbol.json 进来")
                        .clicked()
                    {
                        self.import_symbol_file();
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(cat.is_none(), "全部")
                        .clicked()
                    {
                        cat = None;
                    }
                    for c in kurisupdf::symbols::SymbolCategory::ALL {
                        if ui.selectable_label(cat == Some(c), c.label()).clicked() {
                            cat = Some(c);
                        }
                    }
                });
                ui.separator();

                let items: Vec<kurisupdf::symbols::SymbolDef> = self
                    .symbols
                    .all()
                    .into_iter()
                    .filter(|d| cat.is_none_or(|c| d.category == c))
                    .cloned()
                    .collect();
                if items.is_empty() {
                    ui.weak("这个分类下还没有符号。把 .kurisu-symbol.json 放进程序目录的 symbols/ 里。");
                }

                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for def in &items {
                            let selected = self.pending_symbol.as_deref() == Some(def.id.as_str());
                            let row = ui.horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(egui::vec2(34.0, 26.0), egui::Sense::hover());
                                let p = ui.painter_at(rect.shrink(2.0));
                                let inner = rect.shrink(3.0);
                                for path in &def.paths {
                                    let pts: Vec<egui::Pos2> = path
                                        .points
                                        .iter()
                                        .map(|(u, v)| {
                                            egui::pos2(
                                                inner.left() + u * inner.width(),
                                                // 符号是 y 向上，屏幕 y 向下
                                                inner.bottom() - v * inner.height(),
                                            )
                                        })
                                        .collect();
                                    if pts.len() < 2 {
                                        continue;
                                    }
                                    let stroke = egui::Stroke::new(
                                        1.2,
                                        if selected { ui.visuals().selection.bg_fill } else { ui.visuals().text_color() },
                                    );
                                    if path.filled {
                                        p.add(egui::Shape::convex_polygon(
                                            pts.clone(),
                                            stroke.color.gamma_multiply(0.25),
                                            stroke,
                                        ));
                                    } else if path.closed {
                                        p.add(egui::Shape::closed_line(pts, stroke));
                                    } else {
                                        p.add(egui::Shape::line(pts, stroke));
                                    }
                                }
                                for t in &def.texts {
                                    let pos = egui::pos2(
                                        inner.left() + t.at.0 * inner.width(),
                                        inner.bottom() - t.at.1 * inner.height(),
                                    );
                                    let fs = (t.size_ratio * inner.height()).clamp(4.0, 9.0);
                                    p.text(
                                        pos,
                                        egui::Align2::CENTER_CENTER,
                                        &t.text,
                                        egui::FontId::proportional(fs),
                                        if selected { ui.visuals().selection.bg_fill } else { ui.visuals().text_color() },
                                    );
                                }
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new(&def.name).strong());
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} · {}",
                                            def.category.label(),
                                            def.id
                                        ))
                                        .small()
                                        .weak(),
                                    );
                                });
                            });
                            let resp = ui.interact(
                                row.response.rect,
                                ui.scope_id().with(&def.id),
                                egui::Sense::click_and_drag(),
                            );
                            if resp.clicked() {
                                chosen = Some(def.id.clone());
                            }
                            // 拖出去：按住符号拖到图上，松手就落在那里
                            if resp.drag_started() {
                                drag_started = Some(def.id.clone());
                            }
                            if resp.hovered() {
                                ctx.set_cursor_icon(if resp.dragged() {
                                    egui::CursorIcon::Grabbing
                                } else {
                                    egui::CursorIcon::PointingHand
                                });
                            }
                            resp.context_menu(|ui| {
                                if ui.button("导出为 .kurisu-symbol.json…").clicked() {
                                    export_id = Some(def.id.clone());
                                    ui.close();
                                }
                                if user_ids.contains(&def.id)
                                    && ui.button("从图库删除").clicked()
                                {
                                    delete_id = Some(def.id.clone());
                                    ui.close();
                                }
                            });
                            ui.separator();
                        }
                    });

                ui.separator();
                match self.pending_symbol.clone() {
                    Some(id) => {
                        let mut cancel = false;
                        ui.horizontal(|ui| {
                            ui.label(format!("已选 {}：点画布落位", id));
                            if ui.small_button("取消").clicked() {
                                cancel = true;
                            }
                        });
                        if cancel {
                            self.pending_symbol = None;
                        }
                    }
                    None => {
                        ui.weak("点一个符号，然后在图纸上单击放置（可连续放）。");
                    }
                }
            });
        if let Some(win_resp) = win {
            // 焦点修：滚轮落在本窗口上（滚符号列表/滚按钮区）时抢焦点，
            // 否则滚轮先被画布消费成缩放，用户必须先点一下窗口才能滚列表。
            let scroll_delta = ctx.input(|i| i.smooth_scroll_delta);
            if scroll_delta.y.abs() > 0.001 && win_resp.response.hovered() {
                win_resp.response.request_focus();
            }
        }
        self.show_symbols = open;
        self.symbol_category = cat;
        if let Some(id) = chosen {
            self.pending_symbol = Some(id);
        }
        if let Some(id) = drag_started {
            // 拖拽中：画布那边会画半透明预览，松手处落位
            self.drag_symbol = Some(id.clone());
            self.pending_symbol = Some(id);
        }
        if let Some(id) = export_id {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("导出符号")
                .set_file_name(format!("{id}.kurisu-symbol.json"))
                .add_filter("图库符号", &["json"])
                .save_file()
            {
                match self.symbols.export_to(&id, &path) {
                    Ok(()) => self.toast(format!("已导出：{}", path.display())),
                    Err(e) => self.toast(e),
                }
            }
        }
        if let Some(id) = delete_id {
            match self.symbols.remove_symbol(&id) {
                Ok(()) => {
                    if self.pending_symbol.as_deref() == Some(id.as_str()) {
                        self.pending_symbol = None;
                    }
                    self.toast(format!("已从图库删除：{id}"));
                }
                Err(e) => self.toast(e),
            }
        }
    }

    /// 搜索结果面板：跨页列出每处命中（页码 + 上下文摘要），点击跳转。
    pub(crate) fn search_results_window(&mut self, ctx: &egui::Context) {
        if !self.show_search_results || self.search.hits.is_empty() {
            return;
        }
        let mut open = true;
        let mut jump: Option<usize> = None;
        let hits: Vec<(usize, String)> = self
            .search
            .hits
            .iter()
            .map(|h| (h.page, h.context.clone()))
            .collect();
        let cur = self.search.current_hit;
        let query = self.search.issued_query.clone();
        let scr = ctx.content_rect();
        let pos = egui::pos2(
            (scr.right() - 330.0).max(scr.left() + 16.0),
            (scr.top() + 110.0).max(scr.top() + 40.0),
        );
        egui::Window::new("搜索结果")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_pos(pos)
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("「{}」共 {} 处", query, hits.len()));
                    if ui.button("清除").clicked() {
                        self.search.clear();
                        self.show_search_results = false;
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (i, (page, snippet)) in hits.iter().enumerate() {
                            let text = if snippet.is_empty() {
                                format!("第 {} 页", page + 1)
                            } else {
                                format!("第 {} 页  {}", page + 1, snippet)
                            };
                            if ui.selectable_label(i == cur, text).clicked() {
                                jump = Some(i);
                            }
                        }
                    });
            });
        self.show_search_results = open && !self.search.hits.is_empty();
        if let Some(i) = jump {
            self.jump_to_search_hit(i, ctx);
        }
    }

    pub(crate) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        if self.zoom_presets_text.is_empty() {
            self.zoom_presets_text =
                kurisupdf::prefs::format_zoom_presets(&self.zoom_presets);
        }
        let mut open = true;
        // 不要贴在左上角：默认放在窗口水平居中、工具栏下方一点
        let scr = ctx.content_rect();
        let win_w = 312.0;
        let pos = egui::pos2(
            (scr.center().x - win_w * 0.5).clamp(scr.left() + 16.0, scr.right() - win_w - 16.0),
            (scr.top() + 96.0).max(scr.top() + 40.0),
        );
        let max_h = ((scr.bottom() - pos.y) - 56.0).max(200.0);
        egui::Window::new("设置")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos(pos)
            .default_width(win_w)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                ui.label(egui::RichText::new("比例尺").small().weak());
                ui.radio_value(
                    &mut self.scale_mode,
                    ScaleMode::Pick,
                    "直接选择图纸比例",
                );
                if self.scale_mode == ScaleMode::Pick {
                    ui.horizontal(|ui| {
                        ui.add_space(18.0);
                        let cur = format!("1:{}", trim_num(self.scale_ratio));
                        egui::ComboBox::from_id_salt("scale_preset")
                            .selected_text(cur)
                            .width(96.0)
                            .show_ui(ui, |ui| {
                                for n in STANDARD_SCALES {
                                    let selected =
                                        (self.scale_ratio - n).abs() < 1e-3;
                                    if ui.selectable_label(selected, format!("1:{}", trim_num(n))).clicked()
                                    {
                                        self.scale_ratio = n;
                                        self.apply_scale_ratio(n);
                                    }
                                }
                            });
                        ui.label("自定义 1:");
                        let mut n = self.scale_ratio;
                        let r = ui.add(
                            egui::DragValue::new(&mut n)
                                .range(0.01..=100000.0)
                                .speed(0.5)
                                .max_decimals(2),
                        );
                        if num_cursor(&r).changed() {
                            self.scale_ratio = n;
                            self.apply_scale_ratio(n);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(18.0);
                        ui.label(
                            egui::RichText::new("照图纸标题栏里的 1:N 选就行")
                                .small()
                                .weak(),
                        );
                    });
                }

                ui.radio_value(
                    &mut self.scale_mode,
                    ScaleMode::Measure,
                    "在图上量取两点",
                );
                if self.scale_mode == ScaleMode::Measure {
                    ui.horizontal(|ui| {
                        ui.add_space(18.0);
                        if ui
                            .button("在图上量取…")
                            .on_hover_text("点图纸上两点的位置，再输入它们之间的实际长度")
                            .clicked()
                        {
                            self.set_tool(Tool::Calibrate);
                            self.show_settings = false;
                        }
                        ui.label(
                            egui::RichText::new("两点 + 实际长度")
                                .small()
                                .weak(),
                        );
                    });
                }

                ui.label(
                    egui::RichText::new(format!(
                        "当前 1pt = {:.4} mm（{}）",
                        self.annot.scale.mm_per_pt, self.annot.scale.desc
                    ))
                    .small()
                    .weak(),
                );
                ui.collapsing("高级：直接输入 mm/pt", |ui| {
                    ui.horizontal(|ui| {
                        let mut mm = self.annot.scale.mm_per_pt;
                        let r = ui.add(
                            egui::DragValue::new(&mut mm)
                                .range(0.0001..=1000.0)
                                .speed(0.001)
                                .max_decimals(4)
                                .suffix(" mm/pt"),
                        );
                        let r = r.on_hover_text("1 个 PDF 点代表多少毫米实际长度");
                        if num_cursor(&r).changed() {
                            self.annot.scale.mm_per_pt = mm;
                            self.annot.scale.desc = "手动设置 mm/pt".to_string();
                            self.annot.touch();
                            self.scale_mode = ScaleMode::Pick;
                        }
                    });
                });

                ui.add_space(4.0);
                ui.separator();
                ui.label(egui::RichText::new("测量").small().weak());
                ui.horizontal(|ui| {
                    let mut unit = self.annot.measure_unit;
                    egui::ComboBox::from_id_salt("measure_unit")
                        .selected_text(unit.label())
                        .width(64.0)
                        .show_ui(ui, |ui| {
                            for opt in MeasureUnit::ALL {
                                ui.selectable_value(&mut unit, opt, opt.label());
                            }
                        });
                    if unit != self.annot.measure_unit {
                        self.annot.measure_unit = unit;
                        self.annot.touch();
                    }
                    ui.label("小数");
                    let mut dec = self.annot.style.decimals as i32;
                    if num_cursor(&ui.add(egui::DragValue::new(&mut dec).range(0..=4))).changed() {
                        self.annot.style.decimals = dec.clamp(0, 4) as u8;
                    }
                });

                ui.add_space(4.0);
                ui.separator();
                ui.label(egui::RichText::new("显示").small().weak());
                ui.checkbox(&mut self.show_annot_list, "标注列表");
                ui.checkbox(&mut self.snap_enabled, "端点吸附");
                ui.checkbox(&mut self.show_pdf_annots, "显示 PDF 自带标注");
                let mut gray = self.gray_base;
                if ui
                    .checkbox(&mut gray, "底图灰显（保存时写为灰度）")
                    .on_hover_text("勾选后屏幕去色；保存 / 另存为 / 写回 PDF 时把底图真正转成灰度写进文件（标注保持原色）。只想另存一份灰度图用「文件 → 底图转灰度」")
                    .changed()
                {
                    self.set_gray_base(gray);
                }
                ui.checkbox(&mut self.theme_dark, "深色主题");

                ui.add_space(4.0);
                ui.separator();
                ui.label(egui::RichText::new("水印 / 页码 / 固定标签").small().weak());
                let mut overlay_changed = false;
                overlay_changed |= ui
                    .checkbox(&mut self.watermark_enabled, "水印")
                    .on_hover_text("在每页画布中央叠加半透明斜向文字水印（仅屏幕显示，不修改 PDF）")
                    .changed();
                if self.watermark_enabled {
                    ui.horizontal(|ui| {
                        ui.label("水印文字");
                        overlay_changed |= ui
                            .add(egui::TextEdit::singleline(&mut self.watermark_text).desired_width(160.0))
                            .changed();
                    });
                }
                overlay_changed |= ui
                    .checkbox(&mut self.page_number_enabled, "页码")
                    .on_hover_text("在每页画布右下角显示「第 X 页 / 共 N 页」（仅屏幕显示，不修改 PDF）")
                    .changed();
                ui.horizontal(|ui| {
                    ui.label("右上角固定标签");
                    overlay_changed |= ui
                        .add(egui::TextEdit::singleline(&mut self.fixed_label_text).desired_width(160.0))
                        .changed();
                });
                if overlay_changed {
                    if let Some(p) = crate::prefs_path() {
                        let prefs = kurisupdf::prefs::OverlayPrefs {
                            watermark_enabled: self.watermark_enabled,
                            watermark_text: self.watermark_text.clone(),
                            page_number_enabled: self.page_number_enabled,
                            fixed_label_text: self.fixed_label_text.clone(),
                        };
                        let _ = kurisupdf::prefs::save_overlay_prefs(&p, &prefs);
                    }
                }

                ui.horizontal(|ui| {
                    ui.label("界面缩放");
                    egui::ComboBox::from_id_salt("ui_scale")
                        .selected_text(format!("{:.0}%", self.ui_scale * 100.0))
                        .width(64.0)
                        .show_ui(ui, |ui| {
                            for s in [0.8f32, 1.0, 1.25, 1.5] {
                                ui.selectable_value(
                                    &mut self.ui_scale,
                                    s,
                                    format!("{:.0}%", s * 100.0),
                                );
                            }
                        });
                });

                ui.add_space(4.0);
                ui.separator();
                if ui
                    .button("导出测量结果 CSV")
                    .on_hover_text("测长/测面/尺寸/角度/半径/坐标结果，Excel 可直接打开")
                    .clicked()
                {
                    self.export_csv();
                }

                ui.add_space(6.0);
                ui.separator();
                ui.label(egui::RichText::new("自动编号").small().weak());
                let seq_before = self.annot.seq;
                ui.checkbox(&mut self.annot.seq.enabled, "给文字/标签加序号")
                    .on_hover_text("编号不存进标注：增删、拖动之后自动重排，不用手动改号");
                if self.annot.seq.enabled {
                    let count = self
                        .annot
                        .items
                        .iter()
                        .filter(|a| a.visible && a.style.seq && a.shape.is_text())
                        .count();
                    ui.horizontal(|ui| {
                        ui.label("起始");
                        let mut start = self.annot.seq.start as i32;
                        if num_cursor(&ui.add(
                            egui::DragValue::new(&mut start).range(0..=9999).speed(1.0),
                        ))
                        .changed()
                        {
                            self.annot.seq.start = start.max(0) as u32;
                        }
                        let mut fmt = self.annot.seq.format;
                        egui::ComboBox::from_id_salt("seq_format")
                            .selected_text(fmt.label())
                            .width(56.0)
                            .show_ui(ui, |ui| {
                                for f in kurisupdf::annotations::SeqFormat::ALL {
                                    ui.selectable_value(&mut fmt, f, f.label());
                                }
                            });
                        self.annot.seq.format = fmt;
                    });
                    ui.horizontal(|ui| {
                        ui.label("顺序");
                        let mut order = self.annot.seq.order;
                        egui::ComboBox::from_id_salt("seq_order")
                            .selected_text(order.label())
                            .width(96.0)
                            .show_ui(ui, |ui| {
                                for o in kurisupdf::annotations::SeqOrder::ALL {
                                    ui.selectable_value(&mut order, o, o.label());
                                }
                            });
                        self.annot.seq.order = order;
                    });
                    ui.label(
                        egui::RichText::new(format!("当前 {count} 条参与编号"))
                            .small()
                            .weak(),
                    );
                }
                if self.annot.seq != seq_before {
                    self.annot.touch();
                }

                ui.add_space(4.0);
                ui.separator();
                ui.label(egui::RichText::new("缩放预设").small().weak());
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.zoom_presets_text)
                            .hint_text("50,75,100,150,200")
                            .desired_width(176.0),
                    );
                    let apply = ui
                        .button("应用")
                        .on_hover_text("百分比用逗号分隔；应用后写入 exe 同目录 kurisupdf.conf")
                        .clicked()
                        || resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if apply {
                        let v = kurisupdf::prefs::parse_zoom_presets(&self.zoom_presets_text);
                        self.zoom_presets = v;
                        self.zoom_presets_text =
                            kurisupdf::prefs::format_zoom_presets(&self.zoom_presets);
                        if let Some(p) = prefs_path() {
                            if let Err(e) =
                                kurisupdf::prefs::save_zoom_presets(&p, &self.zoom_presets)
                            {
                                self.toast(e);
                            } else {
                                self.toast("缩放预设已保存");
                            }
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.small_button("恢复默认").clicked() {
                        self.zoom_presets =
                            kurisupdf::prefs::DEFAULT_ZOOM_PRESETS.to_vec();
                        self.zoom_presets_text =
                            kurisupdf::prefs::format_zoom_presets(&self.zoom_presets);
                        if let Some(p) = prefs_path() {
                            let _ = kurisupdf::prefs::save_zoom_presets(&p, &self.zoom_presets);
                        }
                    }
                    ui.weak("工具栏缩放菜单的快捷档位");
                });

                ui.add_space(4.0);
                ui.separator();
                ui.label(egui::RichText::new("快捷键").small().weak());
                if ui
                    .button("自定义快捷键…")
                    .on_hover_text("改成自己顺手的组合键；配置存在 exe 旁，绿色版不写注册表")
                    .clicked()
                {
                    self.show_keymap = true;
                    self.show_settings = false;
                }

                ui.add_space(6.0);
                ui.separator();
                ui.label(egui::RichText::new("诊断").small().weak());
                ui.horizontal(|ui| {
                    if ui
                        .button("查看运行日志")
                        .on_hover_text("崩溃/异常记录，出问题先看这个")
                        .clicked()
                    {
                        if !crate::console::open_log() {
                            self.toast("打不开日志文件");
                        }
                    }
                    if ui
                        .button("导出诊断报告…")
                        .on_hover_text("版本、系统、内存、pdfium 位置与加载份数、崩溃记录")
                        .clicked()
                    {
                        let ppp = ctx.pixels_per_point();
                        self.export_diagnostic(ppp);
                    }
                });
                    });
            });
        if !open {
            self.show_settings = false;
        }
    }

}
