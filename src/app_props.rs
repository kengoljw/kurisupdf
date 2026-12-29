//! 属性悬浮窗（只读/改 PdfApp 的标注与样式状态）。

use crate::{
    compact_color_button, icons, num_cursor, over_floating, place_panel, props_panel_height,
    ColorPick, PickTarget, PdfApp, TextEditor, PROPS_W,
};
use eframe::egui;
use kurisupdf::annotations::{
    AnchorStyle, BlendMode, LayerMove, LineStyle, PinPos, Pt, Shape, SubSel, TextAlign, TextFont, Tool,
};

impl PdfApp {
    /// 属性悬浮窗：选中图形后自动浮在图形旁，指针离开画布或换模式时自动消失。
    pub(crate) fn props_window(&mut self, ctx: &egui::Context) {
        // 候选列表优先：两个浮层叠着会互相挡，属性条先让位。
        if self.pick_list.is_some() {
            self.props_rect = None;
            return;
        }
        let Some(id) = self.annot.selected else {
            self.props_rect = None;
            return;
        };
        let Some(a) = self.annot.get(id) else {
            self.props_rect = None;
            return;
        };

        // 离屏截图时没有真指针，退回记录的位置（KURISU_CURSOR 会写它）
        let pointer = ctx.input(|i| i.pointer.interact_pos()).or(self.pointer_pos);
        let over_panel = over_floating(&[self.props_rect], pointer);
        let on_canvas = pointer
            .map(|p| self.last_viewport.contains(p))
            .unwrap_or(false);

        let (min, max) = a.shape.bounds();
        // 文字/标签的 bounds 只覆盖一个点，用估算文字框补全，避免面板压在文字上
        let (min, max) = match a.shape.text_box(a.style.font_size) {
            Some((p0, p1)) => (
                Pt::new(min.x.min(p0.x).min(p1.x), min.y.min(p0.y).min(p1.y)),
                Pt::new(max.x.max(p0.x).max(p1.x), max.y.max(p0.y).max(p1.y)),
            ),
            None => (min, max),
        };
        let viewport = self.last_viewport;
        let screen_box = match (
            self.pdf_to_screen(a.page, min, viewport),
            self.pdf_to_screen(a.page, max, viewport),
        ) {
            (Some(p0), Some(p1)) => Some(egui::Rect::from_two_pos(p0, p1)),
            _ => None,
        };
        let shape_visible = screen_box.map(|r| viewport.intersects(r)).unwrap_or(false);

        // bench/截图模式强制显示，方便目视检查
        let auto_hide = self.bench.is_none();
        let hidden = auto_hide
            && (!a.shape.is_text() && !shape_visible
                || matches!(self.annot.tool, Tool::Hand | Tool::TextSelect)
                || self.annot.draft.is_some()
                || (!on_canvas && !over_panel));

        if hidden {
            self.props_rect = None;
            return;
        }

        let from_pdf = a.from_pdf;
        // 文字/标签也能带底色和边框（便签式标注）：填充用 fill，边框用 stroke+width
        let can_fill = matches!(
            a.shape,
            Shape::Rect { .. }
                | Shape::Ellipse { .. }
                | Shape::Polygon { .. }
                | Shape::Text { .. }
                | Shape::Label { .. }
        );
        let is_poly = matches!(a.shape, Shape::Polyline { .. } | Shape::Polygon { .. });
        let is_polygon = matches!(a.shape, Shape::Polygon { .. });
        let is_line = matches!(a.shape, Shape::Line { .. });
        let is_label = matches!(a.shape, Shape::Label { .. });
        // 云线现在是线型，浪的大小只在这时才有意义
        let is_cloud = a.style.line_style == LineStyle::Cloud;
        let is_text = a.shape.is_text();
        let is_image = matches!(a.shape, Shape::Image { .. });
        let is_symbol_kind = matches!(a.shape, Shape::Symbol { .. });

        // 高度必须用常数：取上一帧尺寸会与位置互相影响而抖动，背景框还会画出去一行。
        let mut base_h = props_panel_height(
            is_text || is_label,
            self.annot.selected_ids().len() > 1,
        );
        if is_image {
            base_h += 44.0;
        }
        if can_fill && self.annot.style.fill.is_some() {
            base_h += 48.0;
        }
        if is_cloud {
            base_h += 24.0;
        }
        let mut kind = crate::app_props_kind::props_kind_for(&a.shape);
        base_h += kind.extra_height(self, a);
        let size = egui::vec2(PROPS_W, base_h);
        let shape_rect = screen_box
            .unwrap_or_else(|| {
                egui::Rect::from_center_size(viewport.center(), egui::vec2(2.0, 2.0))
            })
            .expand(8.0);
        let (slot, pos) = place_panel(viewport, shape_rect, size, self.props_slot);
        self.props_slot = slot;

        let mut open = true;
        let mut close = false;

        let base = ctx.style_of(egui::Theme::from_dark_mode(self.theme_dark)).visuals.window_fill;
        let fill = egui::Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 214);
        let frame = egui::Frame::window(
            ctx.style_of(egui::Theme::from_dark_mode(self.theme_dark))
                .as_ref(),
        )
        .fill(fill)
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: egui::Color32::from_black_alpha(60),
        });
        let win = egui::Window::new("属性")
            .frame(frame)
            .current_pos(pos)
            .fixed_pos(pos)
            .movable(false)
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(PROPS_W - 12.0);
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                ui.spacing_mut().slider_width = 64.0;
                ui.spacing_mut().interact_size.y = 20.0;

                let sel_count = self.annot.selected_ids().len();
                if sel_count > 1 {
                    ui.label(
                        egui::RichText::new(format!("已选 {sel_count} 个 · 改动会应用到全部"))
                            .small()
                            .weak(),
                    );
                }
                let _ = from_pdf;
                ui.add_enabled_ui(true, |ui| {
                    kind.ui(self, ui, id);
                    self.props_body(
                        ui, can_fill, is_poly, is_polygon, is_line, is_text, is_label, is_cloud,
                        is_image,
                    );
                });
                ui.horizontal(|ui| {
                    if is_poly {
                        // 是否显示面积/长度：做成命令按钮（面积用艺术字「A」，长度用「L」），和保存/锁定/删除同一行。
                        let on = self.annot.style.show_measure;
                        let (icon, tip) = if is_polygon {
                            ("A", "在图形上显示面积（用当前比例尺换算，可拖动）")
                        } else {
                            ("L", "在图形上显示长度（按建筑制图标准标注，分段在同一侧）")
                        };
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new(icon).strong().italics())
                                    .selected(on)
                                    .small(),
                            )
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.annot.style.show_measure = !on;
                            self.annot.apply_style_to_selected();
                        }
                    }
                    // 符号属性区已有“设为默认”，这里不再重复放一个保存按钮。
                    if !is_symbol_kind {
                        if icons::button(
                            ui,
                            "save",
                            "把当前属性保存为新建标注的默认样式",
                            true,
                            false,
                            20.0,
                        )
                        .clicked()
                        {
                            self.save_style_as_default();
                        }
                    }
                    if icons::button(
                        ui,
                        "lock",
                        if self.annot.style.screen_fixed {
                            "取消固定屏幕尺寸"
                        } else {
                            "固定屏幕尺寸（不随缩放变化）"
                        },
                        true,
                        self.annot.style.screen_fixed,
                        20.0,
                    )
                    .clicked()
                    {
                        self.annot.style.screen_fixed = !self.annot.style.screen_fixed;
                        self.annot.apply_style_to_selected();
                    }
                    if icons::button(ui, "delete", "删除该标注  (Delete)", true, false, 20.0)
                        .clicked()
                    {
                        close = true;
                    }
                });
            });

        if let Some(inner) = win {
            self.props_rect = Some(inner.response.rect);
        }
        if close {
            self.annot.delete_selected();
            self.props_rect = None;
        } else if !open {
            self.annot.selected = None;
            self.annot.sub = SubSel::None;
            self.props_rect = None;
            self.annot.style = self.annot.default_style.clone();
        }
    }

    /// 属性窗内容：纯控件（色块 / 图标 / 下拉框），说明全部放在悬停提示里。
    pub(crate) fn props_body(
        &mut self,
        ui: &mut egui::Ui,
        can_fill: bool,
        is_poly: bool,
        is_polygon: bool,
        is_line: bool,
        is_text: bool,
        is_label: bool,
        is_cloud: bool,
        is_image: bool,
    ) {
        ui.horizontal(|ui| {
            let mut sc = egui::Color32::from_rgb(
                self.annot.style.stroke[0],
                self.annot.style.stroke[1],
                self.annot.style.stroke[2],
            );
            if matches!(
                compact_color_button(
                    ui,
                    ui.scope_id().with("stroke_color"),
                    &mut sc,
                    false,
                    false,
                    |ui| {
                        if icons::button(
                            ui,
                            "eyedropper",
                            "吸管：点图纸上的颜色作为描边色",
                            true,
                            self.pick_color == Some(PickTarget::Stroke),
                            20.0,
                        )
                        .clicked()
                        {
                            self.pick_color = Some(PickTarget::Stroke);
                        }
                    },
                ),
                ColorPick::Changed
            ) {
                self.annot.style.stroke = [sc.r(), sc.g(), sc.b()];
                self.annot.apply_style_to_selected();
            }

            if can_fill {
                // 填充直接是一个和边框一样的色块窗格（不再放开关按钮）：
                // 未填充时画斜线空态，点开选色即启用；弹窗里有「无填充」可去掉。
                let empty = self.annot.style.fill.is_none();
                let fill = self.annot.style.fill.unwrap_or(self.annot.style.stroke);
                let mut fc = egui::Color32::from_rgb(fill[0], fill[1], fill[2]);
                match compact_color_button(
                    ui,
                    ui.scope_id().with("fill_color"),
                    &mut fc,
                    empty,
                    true,
                    |ui| {
                        if icons::button(
                            ui,
                            "eyedropper",
                            "吸管：点图纸上的颜色作为填充色",
                            true,
                            self.pick_color == Some(PickTarget::Fill),
                            20.0,
                        )
                        .clicked()
                        {
                            self.pick_color = Some(PickTarget::Fill);
                        }
                    },
                ) {
                    ColorPick::Changed => {
                        self.annot.style.fill = Some([fc.r(), fc.g(), fc.b()]);
                        self.annot.apply_style_to_selected();
                    }
                    ColorPick::Cleared => {
                        self.annot.style.fill = None;
                        self.annot.apply_style_to_selected();
                    }
                    ColorPick::None => {}
                }
            }

            let mut ls = self.annot.style.line_style;
            egui::ComboBox::from_id_salt("line_style")
                .selected_text(ls.label())
                .width(52.0)
                .show_ui(ui, |ui| {
                    for opt in LineStyle::ALL {
                        ui.selectable_value(&mut ls, opt, opt.label());
                    }
                });
            if ls != self.annot.style.line_style {
                self.annot.style.line_style = ls;
                self.annot.apply_style_to_selected();
            }

        });

        // 数值属性统一为“点击数字直接输入 + 拖动滑竿”复合控件，二者始终同屏，
        // 不再需要先点数字再弹滑竿。
        ui.horizontal(|ui| {
            let mut lw = self.annot.style.width;
            if prop_num(ui, "线宽", &mut lw, 0.3..=20.0, 0.2, 1, "", "线宽 (pt)：点击数字直接输入，或拖动滑竿") {
                self.annot.style.width = lw;
                self.annot.apply_style_to_selected();
            }
        });
        if can_fill && self.annot.style.fill.is_some() {
            ui.horizontal(|ui| {
                if prop_percent(ui, "填充", &mut self.annot.style.fill_alpha, "填充透明度：点击数字直接输入，或拖动滑竿") {
                    self.annot.apply_style_to_selected();
                }
            });
        }
        ui.horizontal(|ui| {
            if prop_percent(ui, "不透明", &mut self.annot.style.opacity, "整体不透明度：点击数字直接输入，或拖动滑竿") {
                self.annot.apply_style_to_selected();
            }
        });
        ui.horizontal(|ui| {
            let mut fs = self.annot.style.font_size;
            if prop_num(ui, "字号", &mut fs, 6.0..=96.0, 1.0, 0, "", "字号 (pt)：点击数字直接输入，或拖动滑竿") {
                self.annot.style.font_size = fs;
                self.annot.apply_style_to_selected();
            }
        });
        {
            let mut deg = self
                .annot
                .selected
                .and_then(|id| self.annot.get(id))
                .map(|a| a.rot.to_degrees())
                .unwrap_or(0.0);
            ui.horizontal(|ui| {
                ui.label("旋转").on_hover_text("旋转角（度）：拖动滑竿，靠近 15° 倍数会自动吸附");
                let dv = ui.add_sized(
                    egui::vec2(44.0, 20.0),
                    egui::DragValue::new(&mut deg)
                        .speed(1.0)
                        .range(-180.0..=180.0)
                        .suffix("°"),
                );
                let sl = ui.add_sized(
                    egui::vec2(ui.available_width().max(40.0), 20.0),
                    egui::Slider::new(&mut deg, -180.0..=180.0)
                        .step_by(1.0)
                        .fixed_decimals(0)
                        .show_value(false),
                );
                if sl.changed() {
                    // 特殊角度吸附只针对滑竿：靠近 15° 的整数倍时吸过去，有磁吸手感。
                    // 手柄/数字框旋转不吸附，避免角度操作被吸偏。
                    let target = (deg / 15.0).round() * 15.0;
                    if (deg - target).abs() <= 6.0 {
                        deg = target;
                    }
                    self.rotate_selected(deg.to_radians());
                } else if dv.changed() {
                    self.rotate_selected(deg.to_radians());
                }
            });
        }

        {
            ui.horizontal(|ui| {
                ui.label("图层").on_hover_text(
                    "叠在一起的标注谁压着谁：列表末尾的画在最上面、也最先被点中",
                );
                let mut action: Option<LayerMove> = None;
                egui::ComboBox::from_id_salt("layer_move")
                    .selected_text("调整…")
                    .width(76.0)
                    .show_ui(ui, |ui| {
                        for (mv, text, tip) in [
                            (LayerMove::Front, "置顶", "置于顶层  Ctrl+Shift+]"),
                            (LayerMove::Forward, "上移", "上移一层  Ctrl+]"),
                            (LayerMove::Backward, "下移", "下移一层  Ctrl+["),
                            (LayerMove::Back, "置底", "置于底层  Ctrl+Shift+["),
                        ] {
                            if ui.selectable_label(false, text).on_hover_text(tip).clicked() {
                                action = Some(mv);
                            }
                        }
                    });
                if let Some(mv) = action {
                    self.move_layer(mv);
                }
            });
        }

        if is_text {
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new("B").selected(self.annot.style.text_bold).small())
                    .on_hover_text("加粗")
                    .clicked()
                {
                    self.annot.style.text_bold = !self.annot.style.text_bold;
                    self.annot.apply_style_to_selected();
                }
                if ui
                    .add(egui::Button::new("I").selected(self.annot.style.text_italic).small())
                    .on_hover_text("倾斜")
                    .clicked()
                {
                    self.annot.style.text_italic = !self.annot.style.text_italic;
                    self.annot.apply_style_to_selected();
                }
                if ui
                    .add(egui::Button::new("№").selected(self.annot.style.seq).small())
                    .on_hover_text("参与自动编号（开编号在设置面板里）")
                    .clicked()
                {
                    self.annot.style.seq = !self.annot.style.seq;
                    self.annot.apply_style_to_selected();
                }
                if ui
                    .add(
                        egui::Button::new("U")
                            .selected(self.annot.style.text_underline)
                            .small(),
                    )
                    .on_hover_text("下划线")
                    .clicked()
                {
                    self.annot.style.text_underline = !self.annot.style.text_underline;
                    self.annot.apply_style_to_selected();
                }
                let mut al = self.annot.style.text_align;
                egui::ComboBox::from_id_salt("text_align")
                    .selected_text(al.label())
                    .width(64.0)
                    .show_ui(ui, |ui| {
                        for opt in TextAlign::ALL {
                            ui.selectable_value(&mut al, opt, opt.label());
                        }
                    });
                if al != self.annot.style.text_align {
                    self.annot.style.text_align = al;
                    self.annot.apply_style_to_selected();
                }
                if ui
                    .add(egui::Button::new("T").small())
                    .on_hover_text("编辑文字内容")
                    .clicked()
                {
                    if let Some(id) = self.annot.selected {
                        if let Some(text) = self.annot.get(id).and_then(|a| a.shape.text().cloned())
                        {
                            self.text_editor = Some(TextEditor::new(id, text));
                        }
                    }
                }
            });
        }

        if is_label {
            ui.horizontal(|ui| {
                let mut anchor = self.annot.style.label_anchor;
                egui::ComboBox::from_id_salt("label_anchor")
                    .selected_text(anchor.label())
                    .width(64.0)
                    .show_ui(ui, |ui| {
                        for opt in AnchorStyle::ALL {
                            ui.selectable_value(&mut anchor, opt, opt.label());
                        }
                    });
                if anchor != self.annot.style.label_anchor {
                    self.annot.style.label_anchor = anchor;
                    self.annot.apply_style_to_selected();
                }
                let mut pin = self.annot.style.label_pin;
                egui::ComboBox::from_id_salt("label_pin")
                    .selected_text(pin.label())
                    .width(64.0)
                    .show_ui(ui, |ui| {
                        for opt in PinPos::ALL {
                            ui.selectable_value(&mut pin, opt, opt.label());
                        }
                    });
                if pin != self.annot.style.label_pin {
                    self.annot.style.label_pin = pin;
                    self.annot.apply_style_to_selected();
                }
            });
        }

        {
            if is_image {
                ui.horizontal(|ui| {
                    ui.label("叠加");
                    let mut m = self.annot.style.blend;
                    egui::ComboBox::from_id_salt("img_blend")
                        .selected_text(m.label())
                        .width(92.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut m, BlendMode::Normal, "正常覆盖");
                            ui.selectable_value(&mut m, BlendMode::Multiply, "正片叠底");
                        });
                    if m != self.annot.style.blend {
                        self.annot.style.blend = m;
                        self.annot.apply_style_to_selected();
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .button("按参考点缩放…")
                        .on_hover_text(
                            "点三下：基点 → 参考点 1 → 参考点 2；两点之间的距离＝图片新宽度",
                        )
                        .clicked()
                    {
                        // 多选时只缩放「主选中」那一个：三点定的是它的宽度。
                        if let Some(id) = self.annot.selected {
                            self.begin_scale_ref(id);
                        }
                    }
                    ui.label(
                        egui::RichText::new("三点定宽")
                            .small()
                            .weak(),
                    );
                });
            }
            if is_text {
                ui.horizontal(|ui| {
                    ui.label("字体").on_hover_text(
                        "标注文字用哪族字体：默认（无衬线）/ 细体 / 宋体 / 仿宋 / 黑体 / 楷体",
                    );
                    let mut font = self.annot.style.text_font;
                    egui::ComboBox::from_id_salt("text_font")
                        .selected_text(font.label())
                        .width(64.0)
                        .show_ui(ui, |ui| {
                            for opt in TextFont::ALL {
                                ui.selectable_value(&mut font, opt, opt.label());
                            }
                        });
                    if font != self.annot.style.text_font {
                        self.annot.style.text_font = font;
                        self.annot.apply_style_to_selected();
                    }
                    let mut frame = self.annot.style.text_frame;
                    if ui
                        .checkbox(&mut frame, "边框")
                        .on_hover_text("给文字画边框：颜色 = 描边色，粗细 = 线宽")
                        .changed()
                    {
                        self.annot.style.text_frame = frame;
                        self.annot.apply_style_to_selected();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("行距").on_hover_text("多行文字的行间距倍数");
                    let mut ls = self.annot.style.line_spacing;
                    if num_cursor(&ui.add_sized(
                        egui::vec2(52.0, 20.0),
                        egui::DragValue::new(&mut ls)
                            .speed(0.05)
                            .range(0.8..=3.0)
                            .max_decimals(2),
                    ))
                    .changed()
                    {
                        self.annot.style.line_spacing = ls;
                        self.annot.apply_style_to_selected();
                    }
                    ui.label(
                        egui::RichText::new("多行文字才看得出来")
                            .small()
                            .weak(),
                    );
                });
            }
            if (can_fill && self.annot.style.fill.is_some()) || is_cloud {
            ui.horizontal(|ui| {
                if can_fill && self.annot.style.fill.is_some() {
                    let mut fb = self.annot.style.fill_blend == BlendMode::Multiply;
                    egui::ComboBox::from_id_salt("fill_blend")
                        .selected_text(if fb { "正片叠底" } else { "覆盖" })
                        .width(74.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut fb, false, "覆盖");
                            ui.selectable_value(&mut fb, true, "正片叠底");
                        });
                    let nb = if fb {
                        BlendMode::Multiply
                    } else {
                        BlendMode::Normal
                    };
                    if nb != self.annot.style.fill_blend {
                        self.annot.style.fill_blend = nb;
                        self.annot.apply_style_to_selected();
                    }

                    let mut eo = self.annot.style.fill_even_odd;
                    egui::ComboBox::from_id_salt("fill_rule")
                        .selected_text(if eo { "奇偶" } else { "非零" })
                        .width(52.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut eo, false, "非零环绕");
                            ui.selectable_value(&mut eo, true, "奇偶规则");
                        });
                    if eo != self.annot.style.fill_even_odd {
                        self.annot.style.fill_even_odd = eo;
                        self.annot.apply_style_to_selected();
                    }
                }
                if is_cloud
                    && num_cursor(&ui
                        .add_sized(egui::vec2(46.0, 20.0),
                            egui::DragValue::new(&mut self.annot.style.cloud_scale)
                                .range(0.3..=4.0)
                                .speed(0.05),
                        )
                        .on_hover_text("云线波浪大小"))
                        .changed()
                {
                    self.annot.apply_style_to_selected();
                }
            });
            }
        }

        // 折线/多边形：显示面积/长度的开关已做成底部命令按钮「A」；
        // 这里只留直线「标记尺寸」和长度写法/总长。
        if is_line || (is_poly && !is_polygon && self.annot.style.show_measure) {
            ui.horizontal(|ui| {
                if is_line {
                    let mut on = self.annot.style.show_measure;
                    if ui
                        .checkbox(&mut on, "标记尺寸")
                        .on_hover_text("按建筑制图标准在线段旁标出长度尺寸")
                        .changed()
                    {
                        self.annot.style.show_measure = on;
                        self.annot.apply_style_to_selected();
                    }
                }
                if self.annot.style.show_measure {
                    // 建筑制图的两种长度写法：毫米整数（不带单位）/ 米一位小数（带 m）
                    let mut meters = self.annot.style.len_meters;
                    egui::ComboBox::from_id_salt("len_unit")
                        .selected_text(if meters { "米" } else { "毫米" })
                        .width(58.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut meters, false, "毫米（整数，无单位）");
                            ui.selectable_value(&mut meters, true, "米（1 位小数 + m）");
                        });
                    if meters != self.annot.style.len_meters {
                        self.annot.style.len_meters = meters;
                        self.annot.apply_style_to_selected();
                    }
                    // 总长不上图（免得和分段尺寸数字挤在一起），但这里随时查得到
                    if let Some(id) = self.annot.selected {
                        if let Some(a) = self.annot.get(id) {
                            if let Some(total) =
                                kurisupdf::annotations::shape_length_pt(&a.shape)
                            {
                                let t = self.length_number(total, &self.annot.style);
                                ui.label(
                                    egui::RichText::new(format!("总长 {t}"))
                                        .small()
                                        .weak(),
                                )
                                .on_hover_text("整条折线的长度（不画在图上）");
                            }
                        }
                    }
                }
            });
        }
    }

    /// 节点命令浮条：单击节点/边后浮在最近的节点旁（节点操作不再占用主属性面板）。
    pub(crate) fn node_bar_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.annot.selected else {
            return;
        };
        let sub_edge = if let SubSel::Edge(e) = self.annot.sub {
            Some(e)
        } else {
            None
        };
        let sub_vertex = if let SubSel::Vertex(v) = self.annot.sub {
            Some(v)
        } else {
            None
        };
        if sub_edge.is_none() && sub_vertex.is_none() {
            return;
        }
        // 只在折线/多边形上出现；锚点取选中顶点、或选中边的中点。
        let (is_polygon, anchor, edge_curved, self_int, page) = {
            let Some(a) = self.annot.get(id) else {
                return;
            };
            if !matches!(a.shape, Shape::Polyline { .. } | Shape::Polygon { .. }) {
                return;
            }
            let is_polygon = matches!(a.shape, Shape::Polygon { .. });
            let edge_curved = sub_edge
                .map(|e| a.shape.edge_is_curved(e))
                .unwrap_or(false);
            let anchor = if let Some(v) = sub_vertex {
                a.shape.control_points().get(v).copied().map(|p| a.rot_pt(p))
            } else if let Some(e) = sub_edge {
                a.shape.edge_midpoint(e).map(|p| a.rot_pt(p))
            } else {
                None
            };
            (
                is_polygon,
                anchor,
                edge_curved,
                is_polygon && a.shape.is_self_intersecting(),
                a.page,
            )
        };
        let Some(anchor) = anchor else {
            return;
        };
        let Some(sp) = self.pdf_to_screen(page, anchor, self.last_viewport) else {
            return;
        };

        let vp = self.last_viewport;
        // 浮条估计尺寸（约 200×30）：优先放在节点右下方，超出视口夹回来。
        let pos = egui::pos2(
            (sp.x + 14.0).clamp(vp.left() + 4.0, (vp.right() - 210.0).max(vp.left() + 4.0)),
            (sp.y + 12.0).clamp(vp.top() + 4.0, (vp.bottom() - 40.0).max(vp.top() + 4.0)),
        );

        let base = ctx.style_of(egui::Theme::from_dark_mode(self.theme_dark)).visuals.window_fill;
        let fill = egui::Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 214);
        let frame = egui::Frame::window(
            ctx.style_of(egui::Theme::from_dark_mode(self.theme_dark))
                .as_ref(),
        )
        .fill(fill)
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: egui::Color32::from_black_alpha(60),
        })
        .inner_margin(egui::Margin::symmetric(6, 4));

        let mut do_insert = false;
        let mut do_delete = false;
        let mut set_curve: Option<bool> = None;
        let mut do_reorder = false;

        egui::Area::new(egui::Id::unique("node_bar"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(sub_edge.is_some(), egui::Button::new("插点").small())
                            .on_hover_text("在选中的边中点插入一个节点")
                            .on_disabled_hover_text("先在图上点一下要编辑的边")
                            .clicked()
                        {
                            do_insert = true;
                        }
                        if ui
                            .add_enabled(sub_vertex.is_some(), egui::Button::new("删点").small())
                            .on_hover_text("删除选中的节点")
                            .on_disabled_hover_text("先在图上点一下节点")
                            .clicked()
                        {
                            do_delete = true;
                        }
                        if edge_curved {
                            if ui
                                .add_enabled(sub_edge.is_some(), egui::Button::new("直线").small())
                                .on_hover_text("把选中的边改回直线")
                                .on_disabled_hover_text("先在图上点一下要改的边")
                                .clicked()
                            {
                                set_curve = Some(false);
                            }
                        } else if ui
                            .add_enabled(sub_edge.is_some(), egui::Button::new("成弧").small())
                            .on_hover_text("把选中的边改成弧线")
                            .on_disabled_hover_text("先在图上点一下要改的边")
                            .clicked()
                        {
                            set_curve = Some(true);
                        }
                        if is_polygon && self_int {
                            if ui
                                .button("重排")
                                .on_hover_text("多边形自交：按重心重排顶点")
                                .clicked()
                            {
                                do_reorder = true;
                            }
                        }
                    });
                });
            });

        if do_insert {
            if let Some(e) = sub_edge {
                self.insert_vertex_on_edge(e);
            }
        }
        if do_delete {
            self.delete_selected_vertex();
        }
        if let (Some(curve), Some(e)) = (set_curve, sub_edge) {
            self.set_edge_curved(e, curve);
        }
        if do_reorder {
            self.reorder_polygon();
        }
    }
}


/// 一行“数值 + 滑竿”复合控件：点击数字直接输入，拖动滑竿粗调，二者始终同屏。
/// 返回是否有改动。
fn prop_num(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    decimals: usize,
    suffix: &str,
    hover: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if !label.is_empty() {
            ui.label(egui::RichText::new(label).small());
        }
        let dv = ui.add_sized(
            egui::vec2(56.0, 20.0),
            egui::DragValue::new(value)
                .range(range.clone())
                .speed(step)
                .max_decimals(decimals)
                .suffix(suffix),
        );
        let sl = ui.add_sized(
            egui::vec2(ui.available_width().max(48.0), 20.0),
            egui::Slider::new(value, range)
                .step_by(step as f64)
                .fixed_decimals(decimals)
                .show_value(false),
        );
        changed = dv.changed() || sl.changed();
        dv.union(sl).on_hover_text(hover);
    });
    changed
}

/// 0..255 的内部 alpha/不透明度显示成 0..100%，复用 prop_num 复合控件。
fn prop_percent(ui: &mut egui::Ui, label: &str, value: &mut u8, hover: &str) -> bool {
    let mut pct = (*value as f32) * 100.0 / 255.0;
    let changed = prop_num(ui, label, &mut pct, 0.0..=100.0, 1.0, 0, "%", hover);
    if changed {
        *value = (pct * 255.0 / 100.0).round().clamp(0.0, 255.0) as u8;
    }
    changed
}
