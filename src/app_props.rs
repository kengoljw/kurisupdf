//! 属性悬浮窗（只读/改 PdfApp 的标注与样式状态）。

use crate::{
    compact_color_button, icons, num_cursor, over_floating, place_panel, props_panel_height,
    ColorPick, PickTarget, PdfApp, TextEditor, PROPS_W,
};
use eframe::egui;
use kurisupdf::annotations::{
    list_kind_active, toggle_list, AnchorStyle, BlendMode, LayerMove, LineStyle, PinPos, Pt, Shape, SubSel, TextFont, TextListKind, Tool,
};

impl PdfApp {
    /// 属性悬浮窗：选中图形后自动浮在图形旁，指针离开画布或换模式时自动消失。
    pub(crate) fn props_window(&mut self, ctx: &egui::Context) {
        // 候选列表优先：两个浮层叠着会互相挡，属性条先让位。
        if self.pick_list.is_some() {
            self.props_rect = None;
            self.props_pos = None;
            return;
        }
        let Some(id) = self.annot.selected else {
            self.props_rect = None;
            self.props_pos = None;
            return;
        };
        let Some(a) = self.annot.get(id) else {
            self.props_rect = None;
            self.props_pos = None;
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
            self.props_pos = None;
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
        let is_arrow = matches!(a.shape, Shape::Arrow { .. });
        let is_polyline = matches!(a.shape, Shape::Polyline { .. });
        let is_measure_len = matches!(a.shape, Shape::MeasureLen { .. });
        let is_dimension = matches!(a.shape, Shape::Dimension { .. });
        let is_label = matches!(a.shape, Shape::Label { .. });
        // 云线现在是线型，浪的大小只在这时才有意义
        let is_cloud = a.style.line_style == LineStyle::Cloud;
        let is_text = a.shape.is_text();
        let is_image = matches!(a.shape, Shape::Image { .. });
        let is_symbol_kind = matches!(a.shape, Shape::Symbol { .. });
        let has_fill = can_fill && self.annot.style.fill.is_some();
        let supports_endpoints = is_arrow || is_polyline;
        let (start_anchor, end_anchor) = match &a.shape {
            Shape::Arrow { start_anchor, end_anchor, .. }
            | Shape::Polyline { start_anchor, end_anchor, .. } => (*start_anchor, *end_anchor),
            _ => (AnchorStyle::None, AnchorStyle::None),
        };
        let len_unit_visible = is_measure_len
            || (is_line && self.annot.style.show_measure)
            || (is_poly && !is_polygon && self.annot.style.show_measure);

        // 高度必须用常数：取上一帧尺寸会与位置互相影响而抖动，背景框还会画出去一行。
        let mut base_h = props_panel_height(
            is_text || is_label,
            self.annot.selected_ids().len() > 1,
        );
        if is_image {
            // 图片只多「按参考点缩放」一行。
            base_h += 24.0;
        }
        if has_fill {
            base_h += 24.0; // 填充透明度行
        }
        if is_cloud {
            base_h += 24.0; // 云线波浪大小行
        }
        // 尺寸标注只多「标注偏移」一行；直线另多「标记尺寸」一行。
        if is_measure_len {
            base_h += 24.0;
        } else if is_poly && !is_polygon && self.annot.style.show_measure {
            base_h += 24.0;
        } else if is_line && self.annot.style.show_measure {
            base_h += 48.0;
        }
        if is_dimension {
            base_h += 24.0;
        }
        let mut kind = crate::app_props_kind::props_kind_for(&a.shape);
        base_h += kind.extra_height(self, a);

        // 底栏图标变多时面板跟着加宽，正文里的数字框/滑竿按剩余宽度自适应，不会把命令挤出面板。
        let mut bottom_w = 22.0f32; // 描边色块
        let mut add_item = |w: f32| bottom_w += 4.0 + w;
        if can_fill {
            add_item(22.0); // 填充色块
        }
        add_item(20.0); // 线型
        add_item(20.0); // 叠加模式
        if has_fill {
            add_item(20.0); // 填充规则
        }
        if supports_endpoints {
            add_item(20.0); // 起点形状
            add_item(20.0); // 终点形状
        }
        if is_poly {
            add_item(20.0); // 面积/长度
        }
        if len_unit_visible {
            add_item(20.0); // 长度单位
        }
        add_item(20.0); // 图层
        if !is_symbol_kind {
            add_item(20.0); // 存为默认
        }
        add_item(20.0); // 固定屏幕尺寸
        add_item(20.0); // 删除
        let content_w = (PROPS_W - 12.0).max(bottom_w);
        let panel_w = content_w + 12.0;

        let size = egui::vec2(panel_w, base_h);
        let shape_rect = screen_box
            .unwrap_or_else(|| {
                egui::Rect::from_center_size(viewport.center(), egui::vec2(2.0, 2.0))
            })
            .expand(8.0);
        // 默认始终贴在标注对象右上角；放不下才按候选位置避让。
        // 但指针在面板上或正在拖面板里的控件（滑竿/数字框）时锁住位置：
        // 否则改字号后文字框变化会让面板重排，面板从鼠标下滑走，滑竿就调不动了。
        let keep_pos = self
            .props_pos
            .filter(|_| over_panel || ctx.egui_is_using_pointer());
        let (slot, pos) = if let Some(p) = keep_pos {
            (self.props_slot, p)
        } else {
            let (slot, pos) = place_panel(viewport, shape_rect, size, 0);
            (slot, pos)
        };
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
                ui.set_min_width(content_w);
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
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
                        ui, can_fill, is_poly, is_polygon, is_line, is_measure_len, is_dimension,
                        is_text, is_label, is_cloud, is_image,
                    );
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    // 底栏统一图标命令：颜色 → 线型 → 叠加模式 → 填充规则 → 端点形状 → 测量/单位 → 图层/保存/锁定/删除。
                    self.props_color_and_line_style(ui, can_fill);
                    // 叠加模式：图标命令，点开切换 常规 / 多重。
                    {
                        let multiply = self.annot.style.effective_blend() == BlendMode::Multiply;
                        let tip = if multiply {
                            "叠加模式：多重（点击切换）"
                        } else {
                            "叠加模式：常规（点击切换）"
                        };
                        let resp = icons::button(ui, "blend", tip, true, multiply, 20.0);
                        let mut chosen: Option<BlendMode> = None;
                        egui::Popup::menu(&resp).show(|ui| {
                            if ui.selectable_label(!multiply, "常规").clicked() {
                                chosen = Some(BlendMode::Normal);
                            }
                            if ui.selectable_label(multiply, "多重").clicked() {
                                chosen = Some(BlendMode::Multiply);
                            }
                        });
                        if let Some(mode) = chosen {
                            self.annot.style.set_blend(mode);
                            self.annot.apply_style_to_selected();
                        }
                    }
                    // 填充规则（非零环绕/奇偶规则）：图标放底栏，图标本身画出当前规则。
                    if has_fill {
                        let eo = self.annot.style.fill_even_odd;
                        let tip = if eo {
                            "填充规则：奇偶规则（点击切换）"
                        } else {
                            "填充规则：非零环绕（点击切换）"
                        };
                        let resp = fill_rule_button(ui, eo, tip);
                        let mut chosen: Option<bool> = None;
                        egui::Popup::menu(&resp).show(|ui| {
                            if ui.selectable_label(!eo, "非零环绕").clicked() {
                                chosen = Some(false);
                            }
                            if ui.selectable_label(eo, "奇偶规则").clicked() {
                                chosen = Some(true);
                            }
                        });
                        if let Some(v) = chosen {
                            self.annot.style.fill_even_odd = v;
                            self.annot.apply_style_to_selected();
                        }
                    }
                    // 箭头 / 折线的始末点形状：两个图标按钮分别画当前起点/终点形状。
                    if supports_endpoints {
                        let mut set_start: Option<AnchorStyle> = None;
                        let mut set_end: Option<AnchorStyle> = None;
                        let tip_start = format!("起点形状：{}（点击切换）", start_anchor.label());
                        let r = endpoint_style_button(ui, start_anchor, true, &tip_start);
                        egui::Popup::menu(&r).show(|ui| {
                            for opt in AnchorStyle::ALL {
                                if endpoint_menu_item(ui, opt, opt == start_anchor, true) {
                                    set_start = Some(opt);
                                }
                            }
                        });
                        let tip_end = format!("终点形状：{}（点击切换）", end_anchor.label());
                        let r = endpoint_style_button(ui, end_anchor, false, &tip_end);
                        egui::Popup::menu(&r).show(|ui| {
                            for opt in AnchorStyle::ALL {
                                if endpoint_menu_item(ui, opt, opt == end_anchor, false) {
                                    set_end = Some(opt);
                                }
                            }
                        });
                        if set_start.is_some() || set_end.is_some() {
                            self.begin_edit();
                            for sid in self.annot.selected_ids() {
                                if let Some(ann) = self.annot.get_mut(sid) {
                                    match &mut ann.shape {
                                        Shape::Arrow { start_anchor, end_anchor, .. }
                                        | Shape::Polyline { start_anchor, end_anchor, .. } => {
                                            if let Some(v) = set_start {
                                                *start_anchor = v;
                                            }
                                            if let Some(v) = set_end {
                                                *end_anchor = v;
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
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
                    // 长度单位切换：做成图标和 A/L/保存/锁定/删除 同一行
                    if len_unit_visible {
                        let meters = self.annot.style.len_meters;
                        let icon = if meters { "unit_m" } else { "unit_mm" };
                        let tip = if meters {
                            "长度单位：米（点击切换为毫米）"
                        } else {
                            "长度单位：毫米（点击切换为米）"
                        };
                        if icons::button(ui, icon, tip, true, meters, 20.0).clicked() {
                            self.annot.style.len_meters = !meters;
                            self.annot.apply_style_to_selected();
                        }
                    }
                    // 图层调整：图标放底栏，点开是“置顶/上移/下移/置底”的可选框
                    {
                        let resp = icons::button(
                            ui,
                            "layer",
                            "调整图层顺序（置顶 / 上移 / 下移 / 置底）",
                            true,
                            false,
                            20.0,
                        );
                        let mut action: Option<LayerMove> = None;
                        egui::Popup::menu(&resp).show(|ui| {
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
            self.props_pos = Some(pos);
        }
        if close {
            self.annot.delete_selected();
            self.props_rect = None;
            self.props_pos = None;
        } else if !open {
            self.annot.selected = None;
            self.annot.sub = SubSel::None;
            self.props_rect = None;
            self.props_pos = None;
            self.annot.style = self.annot.default_style.clone();
        }
    }

    /// 描边色、填充色（可填充形状）与线型图标：放在底栏同一排。
    fn props_color_and_line_style(&mut self, ui: &mut egui::Ui, can_fill: bool) {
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
            // 填充直接是一个和边框一样的色块窗格（不放开关按钮）：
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
        let ls = self.annot.style.line_style;
        let tip = format!("线型：{}（点击切换）", ls.label());
        let resp = line_style_button(ui, ls, &tip);
        let mut chosen: Option<LineStyle> = None;
        egui::Popup::menu(&resp).show(|ui| {
            for opt in LineStyle::ALL {
                if ui.selectable_label(opt == ls, opt.label()).clicked() {
                    chosen = Some(opt);
                }
            }
        });
        if let Some(opt) = chosen {
            self.annot.style.line_style = opt;
            self.annot.apply_style_to_selected();
        }
    }

    /// 给选中的文字标注切换有序/无序列表（改文字内容，可撤销）。
    fn apply_text_list(&mut self, kind: TextListKind) {
        let ids = self.annot.selected_ids();
        let mut updates: Vec<(u64, String)> = Vec::new();
        for id in ids {
            if let Some(a) = self.annot.get(id) {
                if a.locked {
                    continue;
                }
                if let Some(t) = a.shape.text() {
                    let new = toggle_list(t, kind);
                    if new != *t {
                        updates.push((id, new));
                    }
                }
            }
        }
        if updates.is_empty() {
            return;
        }
        self.begin_edit();
        for (id, new) in &updates {
            if let Some(a) = self.annot.get_mut(*id) {
                if let Some(t) = a.shape.text_mut() {
                    *t = new.clone();
                }
            }
        }
        // 正在内联编辑时同步编辑框内容，避免下一帧被旧 ed.text 覆盖回去。
        if let Some(ed) = &mut self.text_editor {
            if let Some((_, new)) = updates.iter().find(|(id, _)| *id == ed.id) {
                ed.text = new.clone();
            }
        }
        self.mark_annotations_dirty();
    }

    /// 属性窗内容：纯控件（色块 / 图标 / 下拉框），说明全部放在悬停提示里。
    pub(crate) fn props_body(
        &mut self,
        ui: &mut egui::Ui,
        can_fill: bool,
        is_poly: bool,
        is_polygon: bool,
        is_line: bool,
        is_measure_len: bool,
        is_dimension: bool,
        is_text: bool,
        is_label: bool,
        is_cloud: bool,
        is_image: bool,
    ) {
        // 数值属性统一为“点击数字直接输入 + 拖动滑竿”复合控件，二者始终同屏，
        // 不再需要先点数字再弹滑竿。
        ui.horizontal(|ui| {
            let mut lw = self.annot.style.width;
            let tip = if is_text {
                "线宽 (pt)：点击数字直接输入，或拖动滑竿；文字/标签调整线宽会自动开启边框"
            } else {
                "线宽 (pt)：点击数字直接输入，或拖动滑竿"
            };
            if prop_num(ui, "线宽", &mut lw, 0.3..=20.0, 0.2, 1, "", tip) {
                self.annot.style.width = lw;
                // 文字/标签没开边框时线宽看不出效果；调线宽就顺手把边框打开，所见即所得。
                if is_text {
                    self.annot.style.text_frame = true;
                }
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
        if is_text {
            // 字号只对文字/标签生效；尺寸标注等字高按图幅规范固定，不显示无效的字号滑竿。
            ui.horizontal(|ui| {
                let mut fs = self.annot.style.font_size;
                if prop_num(ui, "字号", &mut fs, 6.0..=96.0, 1.0, 0, "", "字号 (pt)：点击数字直接输入，或拖动滑竿") {
                    self.annot.style.font_size = fs;
                    self.annot.apply_style_to_selected();
                }
            });
            // 行距并入上面的滑竿区，和字号/旋转同一套“数字 + 滑竿”控件。
            ui.horizontal(|ui| {
                let mut ls = self.annot.style.line_spacing;
                if prop_num(
                    ui,
                    "行距",
                    &mut ls,
                    0.8..=3.0,
                    0.05,
                    2,
                    "",
                    "多行文字的行间距倍数（1.0 = 单倍）",
                ) {
                    self.annot.style.line_spacing = ls;
                    self.annot.apply_style_to_selected();
                }
            });
        }
        {
            let mut deg = self
                .annot
                .selected
                .and_then(|id| self.annot.get(id))
                .map(|a| a.rot.to_degrees())
                .unwrap_or(0.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                prop_label(ui, "旋转")
                    .on_hover_text("旋转角（度）：拖动滑竿，靠近 15° 倍数会自动吸附");
                let dv = ui.add_sized(
                    egui::vec2(PROP_NUM_W, PROP_ROW_H),
                    egui::DragValue::new(&mut deg)
                        .speed(1.0)
                        .range(-180.0..=180.0)
                        .suffix("°"),
                );
                let slider_w = ui
                    .available_width()
                    .min(PROP_SLIDER_MAX_W)
                    .max(40.0);
                ui.spacing_mut().slider_width = slider_w;
                let sl = ui.add_sized(
                    egui::vec2(slider_w, PROP_ROW_H),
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

        if is_image {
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
                ui.spacing_mut().item_spacing.x = 2.0;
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
                // 有序/无序列表：按行给文字加/去标记，再次点击取消。
                let text_now = self
                    .annot
                    .selected
                    .and_then(|id| self.annot.get(id))
                    .and_then(|a| a.shape.text())
                    .cloned()
                    .unwrap_or_default();
                for (kind, icon, tip) in [
                    (TextListKind::Ordered, "list_ordered", "有序列表：每行加 1. 2. 3.（再点取消）"),
                    (TextListKind::Unordered, "list_bullets", "无序列表：每行加 •（再点取消）"),
                ] {
                    let on = list_kind_active(&text_now, kind);
                    if icons::button(ui, icon, tip, true, on, 20.0).clicked() {
                        self.apply_text_list(kind);
                    }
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
                // 字体：图标按钮，点开下拉选字体族。
                let font = self.annot.style.text_font;
                let tip = format!("字体：{}（点击选择）", font.label());
                let resp = icons::button(ui, "font", &tip, true, font != TextFont::Sans, 20.0);
                let mut chosen: Option<TextFont> = None;
                egui::Popup::menu(&resp).show(|ui| {
                    for opt in TextFont::ALL {
                        if ui.selectable_label(opt == font, opt.label()).clicked() {
                            chosen = Some(opt);
                        }
                    }
                });
                if let Some(f) = chosen {
                    self.annot.style.text_font = f;
                    self.annot.apply_style_to_selected();
                }
                // 文字边框开关：图标按钮，悬停说明颜色 = 描边色、粗细 = 线宽。
                if icons::button(
                    ui,
                    "text_frame",
                    "文字边框：开/关（颜色 = 描边色，粗细 = 线宽）",
                    true,
                    self.annot.style.text_frame,
                    20.0,
                )
                .clicked()
                {
                    self.annot.style.text_frame = !self.annot.style.text_frame;
                    self.annot.apply_style_to_selected();
                }
            });
            if is_cloud {
                ui.horizontal(|ui| {
                    prop_label(ui, "云线");
                    if num_cursor(&ui
                        .add_sized(
                            egui::vec2(46.0, 20.0),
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
        // 这里只留直线「标记尺寸」、总长与尺寸标注偏移滑竿；长度单位图标在底部图标行。
        let measure_len_shown = is_measure_len
            || (self.annot.style.show_measure && (is_line || (is_poly && !is_polygon)));
        if is_line {
            ui.horizontal(|ui| {
                let mut on = self.annot.style.show_measure;
                if ui
                    .checkbox(&mut on, "标记尺寸")
                    .on_hover_text("按建筑制图标准在线段旁标出长度尺寸")
                    .changed()
                {
                    self.annot.style.show_measure = on;
                    self.annot.apply_style_to_selected();
                }
            });
        }
        if measure_len_shown {
            // 总长已固定在悬浮窗右上角；这里只留尺寸线偏移。
            ui.horizontal(|ui| {
                let mut off = self.annot.style.dim_offset_mm;
                if prop_num(
                    ui,
                    "标注偏移",
                    &mut off,
                    crate::dimstd::DIM_LINE_MIN_MM..=crate::dimstd::DIM_LINE_MAX_MM,
                    0.5,
                    1,
                    "mm",
                    "尺寸线离被标注线段的偏移距离 (mm)：GB/T 50001 规定不小于 10mm",
                ) {
                    self.annot.style.dim_offset_mm =
                        off.clamp(crate::dimstd::DIM_LINE_MIN_MM, crate::dimstd::DIM_LINE_MAX_MM);
                    self.annot.apply_style_to_selected();
                }
            });
        }
        // 独立尺寸标注：滑竿调节尺寸线偏移（存该标注自己的 gap）
        if is_dimension {
            let signed_gap = self
                .annot
                .selected
                .and_then(|id| self.annot.get(id))
                .map(|a| match &a.shape {
                    Shape::Dimension { gap, .. } => *gap / crate::MM_TO_PT,
                    _ => 0.0,
                })
                .unwrap_or(0.0);
            let side = if signed_gap < 0.0 { -1.0 } else { 1.0 };
            let mut gap_mm = signed_gap
                .abs()
                .clamp(crate::dimstd::DIM_LINE_MIN_MM, crate::dimstd::DIM_LINE_MAX_MM);
            let mut changed_gap: Option<f32> = None;
            ui.horizontal(|ui| {
                if prop_num(
                    ui,
                    "标注偏移",
                    &mut gap_mm,
                    crate::dimstd::DIM_LINE_MIN_MM..=crate::dimstd::DIM_LINE_MAX_MM,
                    0.5,
                    1,
                    "mm",
                    "尺寸线离被测两点的偏移距离 (mm)：GB/T 50001 规定不小于 10mm",
                ) {
                    changed_gap = Some(
                        gap_mm
                            .clamp(crate::dimstd::DIM_LINE_MIN_MM, crate::dimstd::DIM_LINE_MAX_MM),
                    );
                }
            });
            if let Some(mm) = changed_gap {
                if let Some(id) = self.annot.selected {
                    self.begin_edit();
                    if let Some(a) = self.annot.get_mut(id) {
                        if let Shape::Dimension { gap, .. } = &mut a.shape {
                            *gap = side * mm * crate::MM_TO_PT;
                        }
                    }
                }
            }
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


/// 属性窗数值行统一的三列宽度（说明 / 数字 / 滑竿）与行高，保证各行对齐。
const PROP_LABEL_W: f32 = 50.0;
const PROP_NUM_W: f32 = 66.0;
const PROP_ROW_H: f32 = 20.0;
/// 滑竿最长只占到属性窗右侧内边距前一段（约截图里黄线处），底部命令再多也不无限拉长。
const PROP_SLIDER_MAX_W: f32 = 80.0;

/// 固定宽度的说明列（左对齐、小字），后面接数字列与滑竿列时各行列位置一致。
fn prop_label(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(PROP_LABEL_W, PROP_ROW_H), egui::Sense::hover());
    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Small)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(10.0));
    let color = ui.visuals().text_color();
    ui.painter()
        .with_clip_rect(rect)
        .text(rect.left_center(), egui::Align2::LEFT_CENTER, label, font, color);
    resp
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
            prop_label(ui, label);
        } else {
            ui.allocate_exact_size(egui::vec2(PROP_LABEL_W, PROP_ROW_H), egui::Sense::hover());
        }
        let dv = ui.add_sized(
            egui::vec2(PROP_NUM_W, PROP_ROW_H),
            egui::DragValue::new(value)
                .range(range.clone())
                .speed(step)
                .max_decimals(decimals)
                .suffix(suffix),
        );
        // egui 0.38 的 Slider 用 spacing.slider_width 决定实际宽度，add_sized 不会覆盖它；
        // 这里把滑竿宽度设成当前行剩余空间，面板加宽时滑竿才会真的跟着变长。
        let slider_w = ui
            .available_width()
            .min(PROP_SLIDER_MAX_W)
            .max(48.0);
        ui.spacing_mut().slider_width = slider_w;
        let sl = ui.add_sized(
            egui::vec2(slider_w, PROP_ROW_H),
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


/// 底栏线型按钮：不画固定图标，而是直接用当前线型画一条样线（实线/虚线/点线/点划线/云线）。
/// 点击后由调用方用 Popup::menu 展开下拉选择。
pub(crate) fn line_style_button(ui: &mut egui::Ui, style: LineStyle, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
    let visuals = ui.visuals();
    if resp.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 5.0, visuals.widgets.active.bg_fill);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 5.0, visuals.widgets.hovered.bg_fill);
    }
    let color = if resp.is_pointer_button_down_on() {
        visuals.widgets.active.fg_stroke.color
    } else if resp.hovered() {
        visuals.widgets.hovered.fg_stroke.color
    } else {
        visuals.text_color()
    };
    let p = rect.shrink(3.5);
    let (x0, x1) = (p.left() + 0.5, p.right() - 0.5);
    let y = p.center().y;
    let stroke = egui::Stroke::new(1.6, color);
    let painter = ui.painter();
    match style {
        LineStyle::Solid => {
            painter.line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], stroke);
        }
        LineStyle::Dashed => {
            let mut x = x0;
            while x < x1 {
                let e = (x + 3.2).min(x1);
                painter.line_segment([egui::pos2(x, y), egui::pos2(e, y)], stroke);
                x += 5.2;
            }
        }
        LineStyle::Dotted => {
            let mut x = x0 + 1.0;
            while x < x1 {
                painter.circle_filled(egui::pos2(x, y), 1.05, color);
                x += 3.2;
            }
        }
        LineStyle::DashDot => {
            let mut x = x0;
            let mut dash = true;
            while x < x1 {
                if dash {
                    let e = (x + 4.0).min(x1);
                    painter.line_segment([egui::pos2(x, y), egui::pos2(e, y)], stroke);
                    x = e + 2.3;
                } else {
                    painter.circle_filled(egui::pos2(x + 0.8, y), 1.05, color);
                    x += 2.6;
                }
                dash = !dash;
            }
        }
        LineStyle::Cloud => {
            let bumps = 4;
            let step = (x1 - x0) / bumps as f32;
            let r = step * 0.5;
            let mut pts = Vec::new();
            for k in 0..bumps {
                let cx = x0 + step * (k as f32 + 0.5);
                for i in 0..=8 {
                    let a = std::f32::consts::PI
                        + std::f32::consts::PI * (i as f32 / 8.0);
                    pts.push(egui::pos2(cx + r * a.cos(), y + r * a.sin()));
                }
            }
            painter.add(egui::Shape::line(pts, stroke));
        }
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, if tip.is_empty() { "线型" } else { tip })
    });
    resp.on_hover_text(tip)
}


/// 底栏“填充规则”图标按钮：画两个交叠矩形的交集，非零环绕填实、奇偶规则留空，直观看出当前规则。
pub(crate) fn fill_rule_button(ui: &mut egui::Ui, even_odd: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
    let visuals = ui.visuals();
    if resp.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 5.0, visuals.widgets.active.bg_fill);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 5.0, visuals.widgets.hovered.bg_fill);
    }
    let color = if resp.is_pointer_button_down_on() {
        visuals.widgets.active.fg_stroke.color
    } else if resp.hovered() {
        visuals.widgets.hovered.fg_stroke.color
    } else {
        visuals.text_color()
    };
    let p = rect.shrink(4.0);
    let l = egui::Rect::from_min_max(
        egui::pos2(p.left(), p.top() + 2.0),
        egui::pos2(p.center().x + 1.5, p.bottom() - 2.0),
    );
    let r = egui::Rect::from_min_max(
        egui::pos2(p.center().x - 1.5, p.top() + 2.0),
        egui::pos2(p.right(), p.bottom() - 2.0),
    );
    let overlap = l.intersect(r);
    let painter = ui.painter();
    if !even_odd && overlap.is_positive() {
        painter.rect_filled(overlap, 0.0, color);
    }
    let stroke = egui::Stroke::new(1.25, color);
    painter.rect_stroke(l, 0.0, stroke, egui::StrokeKind::Middle);
    painter.rect_stroke(r, 0.0, stroke, egui::StrokeKind::Middle);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, if tip.is_empty() { "填充规则" } else { tip })
    });
    resp.on_hover_text(tip)
}

/// 端点形状的样例画法：底栏按钮和下拉项共用，保证图标与真实画布端点的形状一致。
fn paint_endpoint_sample(
    painter: &egui::Painter,
    rect: egui::Rect,
    kind: AnchorStyle,
    at_start: bool,
    color: egui::Color32,
) {
    let p = rect.shrink(3.5);
    let y = p.center().y;
    let line_len = (p.width() * 0.78).max(6.0);
    // 起点图标把端点画在左侧、线向右延伸；终点图标反过来，便于一眼区分始/末。
    let pts = if at_start {
        let x0 = p.left() + 0.5;
        [egui::pos2(x0, y), egui::pos2(x0 + line_len, y)]
    } else {
        let x1 = p.right() - 0.5;
        [egui::pos2(x1 - line_len, y), egui::pos2(x1, y)]
    };
    let stroke = egui::Stroke::new(1.6, color);
    painter.line_segment(pts, stroke);
    if at_start {
        crate::paint_line_endpoints(painter, &pts, kind, AnchorStyle::None, stroke);
    } else {
        crate::paint_line_endpoints(painter, &pts, AnchorStyle::None, kind, stroke);
    }
}

/// 底栏“起点/终点形状”图标按钮：图标本身画当前端点形状（与线型图标同一套 20×20 样式）。
pub(crate) fn endpoint_style_button(
    ui: &mut egui::Ui,
    kind: AnchorStyle,
    at_start: bool,
    tip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
    let visuals = ui.visuals();
    if resp.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 5.0, visuals.widgets.active.bg_fill);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 5.0, visuals.widgets.hovered.bg_fill);
    }
    let color = if resp.is_pointer_button_down_on() {
        visuals.widgets.active.fg_stroke.color
    } else if resp.hovered() {
        visuals.widgets.hovered.fg_stroke.color
    } else {
        visuals.text_color()
    };
    paint_endpoint_sample(ui.painter(), rect, kind, at_start, color);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, if tip.is_empty() { "端点形状" } else { tip })
    });
    resp.on_hover_text(tip)
}

/// 端点下拉项：左边画与按钮一致的端点样例图标，右边文字；选中项高亮。
fn endpoint_menu_item(
    ui: &mut egui::Ui,
    kind: AnchorStyle,
    selected: bool,
    at_start: bool,
) -> bool {
    let visual = ui.visuals().clone();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(92.0, 22.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect.shrink2(egui::vec2(2.0, 1.0)), 4.0, visual.widgets.hovered.bg_fill);
    } else if selected {
        p.rect_filled(
            rect.shrink2(egui::vec2(2.0, 1.0)),
            4.0,
            visual.selection.bg_fill.gamma_multiply(0.18),
        );
    }
    let color = if selected {
        visual.selection.bg_fill
    } else {
        visual.text_color()
    };
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 15.0, rect.center().y),
        egui::vec2(18.0, 18.0),
    );
    paint_endpoint_sample(p, icon_rect, kind, at_start, color);
    p.text(
        egui::pos2(rect.left() + 29.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        kind.label(),
        egui::FontId::proportional(12.0),
        color,
    );
    resp.clicked()
}
