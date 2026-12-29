//! 标注鼠标/键盘交互状态机（按下、拖动、松开、双击）；绘制层在 app_view.rs。

use crate::{
    is_degenerate, normalize_angle, shape_kind_label, translate_shape, DragKind, DragState,
    PickList, PickTarget, TextEditor,
};
use eframe::egui;
use kurisupdf::annotations::{
    self, Shape, SubSel, Tool,
};
use kurisupdf::annotations::Pt;

use crate::PdfApp;

/// 两点式图形工具：矩形/椭圆/线段/箭头（单击定起点，第二次单击确定终点）。
fn is_two_click_shape(tool: Tool) -> bool {
    matches!(tool, Tool::Rect | Tool::Ellipse | Tool::Line | Tool::Arrow | Tool::Label)
}

/// 标签文字框位置：第二次点击的 elbow 是水平横线起点；
/// 文字框放在横线延伸方向，框竖向中心对准横线，文字框左/右边缘作为横线终点。
pub(crate) fn label_auto_shape(anchor: Pt, elbow: Pt, text: String, fs: f32) -> Shape {
    let fs = fs.max(4.0);
    let tw = text
        .chars()
        .map(|c| if c.is_ascii() { fs * 0.58 } else { fs })
        .sum::<f32>()
        + 12.0;
    let th = fs * 1.25 + 6.0;
    let gap = fs * 1.2;
    let right = anchor.x <= elbow.x;
    let pos = Pt::new(
        if right { elbow.x + gap } else { elbow.x - gap - tw },
        elbow.y + th * 0.5,
    );
    Shape::Label {
        pos,
        anchor,
        text,
        elbow: Some(elbow),
    }
}

fn two_point_span(shape: &Shape) -> f32 {
    match shape {
        Shape::Rect { a, b } | Shape::Ellipse { a, b } | Shape::Symbol { a, b, .. } => a.dist(b),
        Shape::Line { a, b, .. } | Shape::Arrow { a, b, .. } => a.dist(b),
        Shape::Label { anchor, elbow: Some(e), .. } => anchor.dist(e),
        _ => 0.0,
    }
}

impl PdfApp {

    /// 处理标注相关的鼠标输入。返回 true 表示本次左键被标注吸收（不应平移视图）。
    pub(crate) fn handle_annotation_input(
        &mut self,
        avail: egui::Rect,
        mouse: Option<egui::Pos2>,
        pressed: bool,
        double_clicked: bool,
        down: bool,
        released: bool,
    ) -> bool {
        if let Some(ed_rect) = &self.editor_rect {
            if self.text_editor.is_some() && pressed {
                // 点在编辑浮层内不提交（该区域由编辑框自行处理），点在画布空白处才提交。
                let in_editor = mouse.map(|m| ed_rect.contains(m)).unwrap_or(false);
                if !in_editor {
                    self.commit_text_editor();
                    return true;
                }
                return true; // 编辑框区域内的点击交给编辑框，画布不处理
            }
        } else if self.text_editor.is_some() && pressed {
            self.commit_text_editor();
            return true;
        }
        let Some(raw) = mouse else {
            if released {
                self.drag = None;
            }
            return false;
        };
        // 拖拽时指针移到画布外也要继续跟随，否则图形会在边界卡住、回来时跳一段。
        let dragging = self.drag.is_some();
        if !avail.contains(raw) && !dragging {
            if released {
                self.drag = None;
            }
            return false;
        }
        let pos = egui::pos2(
            raw.x.clamp(avail.left(), avail.right()),
            raw.y.clamp(avail.top(), avail.bottom()),
        );
        let Some(page) = self.page_at_screen(pos, avail) else {
            return false;
        };
        // 页面渲染失败：点提示即重试，避免逼用户找工具栏或重启。
        if pressed
            && self.render_failed.contains(&page)
            && !self.page_textures.contains_key(&(self.active_view, page))
        {
            self.retry_page_render(page);
            return true;
        }
        let Some(pt) = self.screen_to_pdf(page, pos, avail) else {
            return false;
        };
        // 按参考点缩放连点三下（基点→参考1→参考2），与当前工具无关，置于最前，不触发其它选中/落图。
        if pressed && self.scale_ref.is_some() {
            self.scale_ref_click(page, pt);
            return true;
        }
        // 从图库面板拖过来的符号：**松手**就落位（和"点一下再点画布"等价的两条路）
        if let Some(id) = self.drag_symbol.clone() {
            if released {
                self.drag_symbol = None;
                if avail.contains(raw) {
                    self.place_symbol(&id, page, pt);
                }
            }
            return true;
        }
        // 图库/图章选中：点画布落下并保持选中，方便连续放置。
        // **与当前工具无关**：手型/选字模式下也能落位（图库窗口选完符号后不一定记得切回选择工具）。
        if pressed {
            if let Some(id) = self.pending_symbol.clone() {
                if self.symbols.get(&id).is_some() {
                    // 按下即起稿：拖拽确定放置框大小；松手时若没拖动则按默认 48pt 落位。
                    self.annot.selected = None;
                    self.annot.sub = SubSel::None;
                    self.annot.draft = Some(annotations::Draft {
                        page,
                        shape: Shape::Symbol {
                            id: id.clone(),
                            a: pt,
                            b: pt,
                        },
                        style: self.annot.style.clone(),
                    });
                    self.drag = Some(DragState {
                        kind: DragKind::Drawing,
                    });
                    self.status = "拖拽确定符号大小（单击按默认尺寸放置）".into();
                } else {
                    self.pending_symbol = None;
                }
                return true;
            }
            if let Some(text) = self.pending_stamp.clone() {
                self.place_stamp(page, pt, &text);
                return true;
            }
        }

        let tol = 6.0 / self.scale.max(0.05);

        // ---- 吸附（顶点优先、其次页面像素；Alt 关闭、Shift 正交）----
        let want_snap = matches!(
            self.drag.as_ref().map(|d| d.kind.clone()),
            Some(DragKind::Vertex { .. })
                | Some(DragKind::EdgeBulge { .. })
                | Some(DragKind::Arc { .. })
                | Some(DragKind::Drawing)
        ) || self.annot.tool.is_drag()
            || self.annot.tool.is_multi_point()
            || matches!(
                self.annot.tool,
                Tool::Dimension
                    | Tool::MeasureAngle
                    | Tool::MeasureRadius
                    | Tool::MeasureCoord
                    | Tool::Calibrate
                    | Tool::Freehand
                    | Tool::Text
                    | Tool::Label
            );
        let ortho_anchor = self
            .annot
            .draft
            .as_ref()
            .and_then(|d| match &d.shape {
                Shape::Polyline { points, .. }
                | Shape::Polygon { points, .. }
                | Shape::MeasureArea { points, .. }
                | Shape::MeasureLen { points } => points.last().copied(),
                Shape::Freehand { points } => points.last().copied(),
                Shape::Rect { a, .. }
                | Shape::Ellipse { a, .. }
                | Shape::Line { a, .. }
                | Shape::Arrow { a, .. }
                => Some(*a),
                _ => None,
            })
            .or_else(|| self.dim_first.map(|(_, a)| a))
            .or_else(|| {
                self.pending_pick
                    .as_ref()
                    .and_then(|(_, _, pts)| pts.last().copied())
            })
            .or_else(|| self.calib_first.map(|(_, a)| a));
        let (pt, snap_hit) = if want_snap {
            self.snap_point(page, pt, ortho_anchor)
        } else {
            (pt, None)
        };
        self.snap_hint = snap_hit.map(|p| (page, p));

        // 手柄编辑：**任何工具下**都优先于绘制与加点。
        if pressed && self.try_pressed_handles(page, pt, avail, tol) {
            return true;
        }
        if down {
            if let Some(drag) = &self.drag {
                match drag.kind {
                    DragKind::Rotate {
                        id,
                        base_ang,
                        base_rot,
                    } => {
                        if let Some(a) = self.annot.get_mut(id) {
                            let c = a.center();
                            let ang = (pt.y - c.y).atan2(pt.x - c.x);
                            let mut rot = base_rot + (ang - base_ang);
                            // Shift 吸附到 15°
                            if self.last_modifiers.shift {
                                let step = std::f32::consts::PI / 12.0;
                                rot = (rot / step).round() * step;
                            }
                            rot = normalize_angle(rot);
                            a.rot = rot;
                        }
                        return true;
                    }
                    DragKind::LabelMove {
                        id,
                        start_off,
                        start_pt,
                    } => {
                        if let Some(a) = self.annot.get_mut(id) {
                            a.label_off = Pt::new(
                                start_off.x + (pt.x - start_pt.x),
                                start_off.y + (pt.y - start_pt.y),
                            );
                        }
                        return true;
                    }
                    DragKind::Vertex { id, idx } => {
                        let shift = self.last_modifiers.shift;
                        if let Some(a) = self.annot.get_mut(id) {
                            // 拖的是旋转坐标系里的点：先换回形状坐标
                            let local = {
                                let c = a.center();
                                annotations::rotate_pt(pt, c, -a.rot)
                            };
                            // 按住 Shift 拖角点 = 等比例缩放（宽高比保持不变）
                            if shift && a.shape.scale_control_point(idx, local) {
                                return true;
                            }
                            a.shape.set_control_point(idx, local);
                        }
                        return true;
                    }
                    DragKind::Arc { id } => {
                        if let Some(a) = self.annot.get_mut(id) {
                            let c = a.center();
                            a.shape
                                .set_arc_from_handle(annotations::rotate_pt(pt, c, -a.rot));
                        }
                        return true;
                    }
                    DragKind::EdgeBulge { id, edge } => {
                        if let Some(a) = self.annot.get_mut(id) {
                            let c = a.center();
                            let local = annotations::rotate_pt(pt, c, -a.rot);
                            if a.shape.set_edge_bulge_from_handle(edge, local) {
                                return true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        if self.annot.tool.is_multi_point() {
            if double_clicked {
                self.finish_multi_point();
                return true;
            }
            if pressed {
                match &mut self.annot.draft {
                    Some(draft) if draft.page == page => match &mut draft.shape {
                        Shape::Polyline { points, bulges }
                        | Shape::Polygon { points, bulges }
                        | Shape::MeasureArea { points, bulges } => {
                            points.push(pt);
                            bulges.push(0.0);
                        }
                        Shape::MeasureLen { points } => points.push(pt),
                        _ => {}
                    },
                    _ => {
                        let shape = match self.annot.tool {
                            Tool::Polygon => Shape::polygon(vec![pt]),
                            Tool::MeasureArea => Shape::MeasureArea {
                                points: vec![pt],
                                bulges: vec![0.0],
                            },
                            Tool::MeasureLen => Shape::MeasureLen { points: vec![pt] },
                            _ => Shape::polyline(vec![pt]),
                        };
                        // 开始新草稿时清空旧选中，避免旧手柄与新草稿混淆
                        self.annot.selected = None;
                        self.annot.draft = Some(annotations::Draft {
                            page,
                            shape,
                            style: self.annot.style.clone(),
                        });
                    }
                }
                return true;
            }
            return false;
        }

        if pressed {
            match self.annot.tool {
                Tool::Select => {
                    let stack = self.annot.hit_test_all(page, pt, tol);
                    // Alt+点击：在被压住的标注之间轮换（大框盖住小框时唯一的直接选法）
                    let cycling = stack.len() > 1 && self.last_modifiers.alt;
                    let picked = if cycling {
                        let cur = self
                            .annot
                            .selected
                            .and_then(|s| stack.iter().position(|x| *x == s));
                        let next = cur.map(|i| (i + 1) % stack.len()).unwrap_or(0);
                        Some(stack[next])
                    } else {
                        stack.first().copied()
                    };
                    if let Some(id) = picked {
                        // 叠放标注上单击（未拖动）松开时弹候选列表（Shift 多选时不弹）。
                        if stack.len() > 1 && !cycling && !self.last_modifiers.shift {
                            self.pick_press = Some(PickList {
                                at: pos,
                                ids: stack.clone(),
                                press: pt,
                            });
                        }
                        if self.last_modifiers.shift {
                            self.annot.toggle_multi(id);
                        } else {
                            self.annot.select_only(id);
                        }
                        self.annot.selected = Some(id);
                        let (style, kind, from_pdf) = match self.annot.get(id) {
                            Some(a) => (a.style.clone(), shape_kind_label(&a.shape), a.from_pdf),
                            None => (self.annot.style.clone(), "", true),
                        };
                        if !from_pdf {
                            self.annot.style = style;
                        }
                        if !kind.is_empty() {
                            if stack.len() > 1 {
                                let n = stack.len();
                                self.status = format!(
                                    "已选中：{kind}（这里叠了 {n} 个 · Alt+点击 换下一个）"
                                );
                            } else {
                                self.status = format!("已选中：{kind}");
                            }
                        }
                        if double_clicked {
                            let text = self.annot.get(id).and_then(|a| a.shape.text().cloned());
                            if let Some(text) = text {
                                self.text_editor = Some(TextEditor::new(id, text));
                                self.annot.sub = SubSel::None;
                                self.drag = None;
                                return true;
                            }
                        }
                        self.begin_edit();
                        let ids = self.annot.selected_ids();
                        self.drag = Some(DragState {
                            kind: DragKind::Moving { ids, last: pt },
                        });
                        return true;
                    }
                    // 点空白：开始框选（左键拖 = 框选；平移用中键或手型模式）
                    if !self.last_modifiers.shift {
                        self.annot.clear_selection();
                        self.annot.style = self.annot.default_style.clone();
                    }
                    self.annot.sub = SubSel::None;
                    self.drag = Some(DragState {
                        kind: DragKind::Band { page, start: pt, cur: pt },
                    });
                    return true;
                }
                Tool::Label => {
                    // 两次点击：第一次定引线起点(anchor)，第二次定水平横线起点(elbow)。
                    let same_draft = matches!(
                        &self.annot.draft,
                        Some(d) if d.page == page && matches!(d.shape, Shape::Label { .. })
                    );
                    if same_draft {
                        let draft = self.annot.draft.take().unwrap();
                        if let Shape::Label { anchor, text, .. } = draft.shape {
                            let shape = label_auto_shape(
                                anchor,
                                pt,
                                text,
                                self.annot.style.font_size,
                            );
                            self.begin_edit();
                            let id = self.annot.add(page, shape, draft.style);
                            self.annot.selected = Some(id);
                            self.annot.sub = SubSel::None;
                            self.annot.tool = Tool::Select;
                            if let Some(t) = self.annot.get(id).and_then(|a| a.shape.text().cloned()) {
                                self.text_editor = Some(TextEditor::new(id, t));
                            }
                            self.status = "标签已插入：输入文字后确定".to_string();
                        }
                        return true;
                    }
                    self.annot.selected = None;
                    self.annot.sub = SubSel::None;
                    self.annot.draft = Some(annotations::Draft {
                        page,
                        shape: Shape::Label {
                            pos: pt,
                            anchor: pt,
                            text: "标签".to_string(),
                            elbow: None,
                        },
                        style: self.annot.style.clone(),
                    });
                    self.drag = None;
                    self.status = "标签：单击引线起点，再单击水平横线起点（Esc 取消）".to_string();
                    return true;
                }
                Tool::Text => {
                    let shape = Shape::Text {
                        pos: pt,
                        text: "文字".to_string(),
                    };
                    let id = self.annot.add(page, shape, self.annot.style.clone());
                    self.annot.selected = Some(id);
                    if let Some(text) = self.annot.get(id).and_then(|a| a.shape.text().cloned()) {
                        self.text_editor = Some(TextEditor::new(id, text));
                    }
                    return true;
                }
                Tool::Rect | Tool::Ellipse | Tool::Line | Tool::Arrow => {
                    let tool = self.annot.tool;
                    let same_draft = matches!(
                        &self.annot.draft,
                        Some(d) if d.page == page
                            && matches!(
                                d.shape,
                                Shape::Rect { .. }
                                    | Shape::Ellipse { .. }
                                    | Shape::Line { .. }
                                    | Shape::Arrow { .. }
                            )
                    );
                    if same_draft {
                        let ok = if let Some(draft) = self.annot.draft.as_mut() {
                            match &mut draft.shape {
                                Shape::Rect { b, .. }
                                | Shape::Ellipse { b, .. }
                                | Shape::Line { b, .. }
                                | Shape::Arrow { b, .. } => *b = pt,
                                _ => {}
                            }
                            two_point_span(&draft.shape) > 2.0 / self.scale.max(0.05)
                        } else {
                            false
                        };
                        if ok {
                            self.finish_draft();
                            self.drag = None;
                            self.annot.tool = Tool::Select;
                            self.status = format!("已添加{}", tool.label());
                        } else {
                            self.status = format!(
                                "{}：起点和终点太近，请点远一点（Esc 取消）",
                                tool.label()
                            );
                        }
                        return true;
                    }
                    let shape = match tool {
                        Tool::Rect => Shape::Rect { a: pt, b: pt },
                        Tool::Ellipse => Shape::Ellipse { a: pt, b: pt },
                        Tool::Line => Shape::Line {
                            a: pt,
                            b: pt,
                            bulge: 0.0,
                        },
                        Tool::Arrow => Shape::Arrow {
                            a: pt,
                            b: pt,
                            bulge: 0.0,
                        },
                        _ => return false,
                    };
                    self.annot.selected = None;
                    self.annot.sub = SubSel::None;
                    self.annot.draft = Some(annotations::Draft {
                        page,
                        shape,
                        style: self.annot.style.clone(),
                    });
                    // 保留拖曳手感：按下后拖动超过 4px 松开仍可直接成图；纯单击则等第二下
                    self.drag = Some(DragState {
                        kind: DragKind::Drawing,
                    });
                    self.status = format!("{}：单击确定终点（Esc 取消）", tool.label());
                    return true;
                }
                Tool::Dimension => {
                    match self.dim_first {
                        None => self.dim_first = Some((page, pt)),
                        Some((pg, a)) if pg == page => {
                            if a.dist(&pt) > 1.0 {
                                self.begin_edit();
                                let style = self.annot.style.clone();
                                // 尺寸线默认偏离被测点 8mm（GB/T 50001 建筑图相邻尺寸线间距）
                                let gap = crate::dimstd::DIM_LINE_GAP_MM * crate::MM_TO_PT;
                                let id = self.annot.add(
                                    page,
                                    Shape::Dimension { a, b: pt, gap },
                                    style,
                                );
                                self.annot.selected = Some(id);
                            }
                            self.dim_first = None;
                            self.annot.tool = Tool::Select;
                        }
                        Some(_) => self.dim_first = Some((page, pt)),
                    }
                    return true;
                }
                Tool::MeasureCoord => {
                    self.begin_edit();
                    let style = self.annot.style.clone();
                    let id = self.annot.add(page, Shape::Coord { p: pt }, style);
                    self.annot.selected = Some(id);
                    self.annot.tool = Tool::Select;
                    self.status = "已标注坐标".to_owned();
                    return true;
                }
                Tool::MeasureAngle | Tool::MeasureRadius => {
                    let tool = self.annot.tool;
                    let need = tool.pick_count().unwrap_or(3);
                    let same = matches!(
                        &self.pending_pick,
                        Some((t, pg, _)) if *t == tool && *pg == page
                    );
                    if !same {
                        self.pending_pick = Some((tool, page, vec![pt]));
                        self.status = match tool {
                            Tool::MeasureAngle => "角度：再点第 1 条边上的一点".to_owned(),
                            _ => "半径：再点圆上第 2 个点".to_owned(),
                        };
                        return true;
                    }
                    let mut done_pts: Option<Vec<Pt>> = None;
                    if let Some((_, _, pts)) = &mut self.pending_pick {
                        if pts.last().map(|p| p.dist(&pt) < 0.5).unwrap_or(false) {
                            return true;
                        }
                        pts.push(pt);
                        self.status = match (tool, pts.len()) {
                            (Tool::MeasureAngle, 2) => "角度：再点第 2 条边上的一点".to_owned(),
                            (Tool::MeasureRadius, 2) => "半径：再点圆上第 3 个点".to_owned(),
                            _ => self.status.clone(),
                        };
                        if pts.len() >= need {
                            done_pts = Some(pts.clone());
                        }
                    }
                    if let Some(pts) = done_pts {
                        self.pending_pick = None;
                        self.finish_pick_measure(tool, page, &pts);
                    }
                    return true;
                }
                Tool::Calibrate => {
                    match self.calib_first {
                        None => self.calib_first = Some((page, pt)),
                        Some((pg, a)) if pg == page => {
                            if a.dist(&pt) > 0.5 {
                                self.calib_dialog =
                                    Some((page, a, pt, "100".to_string()));
                            }
                            self.calib_first = None;
                        }
                        Some(_) => self.calib_first = Some((page, pt)),
                    }
                    return true;
                }
                Tool::Freehand => {
                    self.annot.draft = Some(annotations::Draft {
                        page,
                        shape: Shape::Freehand { points: vec![pt] },
                        style: self.annot.style.clone(),
                    });
                    self.drag = Some(DragState {
                        kind: DragKind::Drawing,
                    });
                    return true;
                }
                _ => {}
            }
        }

        // 两点图形：第一下单击后草稿停在原点，鼠标移动实时更新第二点（预览跟随）
        if !pressed && !down && !released && self.drag.is_none() && is_two_click_shape(self.annot.tool) {
            if let Some(draft) = &mut self.annot.draft {
                if draft.page == page {
                    match &mut draft.shape {
                        Shape::Rect { b, .. }
                        | Shape::Ellipse { b, .. }
                        | Shape::Line { b, .. }
                        | Shape::Arrow { b, .. } => *b = pt,
                        Shape::Label { anchor, pos, text, elbow } => {
                            // 第一次点击后只固定引线起点；鼠标移开一点才显示标签预览。
                            if anchor.dist(&pt) > 1.5 / self.scale.max(0.05) {
                                if let Shape::Label {
                                    pos: np,
                                    elbow: ne,
                                    ..
                                } = label_auto_shape(
                                    *anchor,
                                    pt,
                                    text.clone(),
                                    draft.style.font_size,
                                ) {
                                    *pos = np;
                                    *elbow = ne;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        if down {
            if let Some(drag) = &self.drag {
                if matches!(drag.kind, DragKind::Drawing) {
                    if let Some(draft) = &mut self.annot.draft {
                        match &mut draft.shape {
                            Shape::Rect { b, .. }
                            | Shape::Ellipse { b, .. }
                            | Shape::Line { b, .. }
                            | Shape::Arrow { b, .. }
                            | Shape::Symbol { b, .. }
                            => *b = pt,
                            Shape::Freehand { points } => {
                                let min_step = 1.0 / self.scale.max(0.05);
                                if points.last().map(|p| p.dist(&pt) > min_step).unwrap_or(true) {
                                    points.push(pt);
                                }
                            }
                            _ => {}
                        }
                    }
                    return true;
                }
            }
            if let Some(DragKind::Moving { ids, last }) =
                self.drag.as_ref().map(|d| d.kind.clone())
            {
                let (dx, dy) = (pt.x - last.x, pt.y - last.y);
                for id in &ids {
                    if let Some(a) = self.annot.get_mut(*id) {
                        translate_shape(&mut a.shape, dx, dy);
                    }
                }
                self.drag = Some(DragState {
                    kind: DragKind::Moving { ids, last: pt },
                });
                return true;
            }
            if let Some(DragKind::Band { page, start, .. }) = self.drag.as_ref().map(|d| d.kind.clone())
            {
                self.drag = Some(DragState {
                    kind: DragKind::Band { page, start, cur: pt },
                });
                return true;
            }
        }

        if released {
            if let Some(pick) = self.pick_press.take() {
                let moved = pick.press.dist(&pt) * self.scale > 4.0;
                if pick.ids.len() > 1 && !moved {
                    self.pick_list = Some(pick);
                }
            }
            if let Some(DragKind::Band { page: bpage, start, cur }) =
                self.drag.as_ref().map(|d| d.kind.clone())
            {
                let ids = self.annot.ids_in_rect(bpage, start, cur);
                if !ids.is_empty() {
                    let n = ids.len();
                    self.annot.set_multi(ids);
                    self.toast(format!("已框选 {n} 个"));
                    if let Some(id) = self.annot.selected {
                        if let Some(a) = self.annot.get(id) {
                            if !a.from_pdf {
                                self.annot.style = a.style.clone();
                            }
                        }
                    }
                }
            }
            // 图库符号落位：拖出的框就是放置框；单击（没拖动）用默认 48pt 方框，随后退出放置模式便于编辑。
            if matches!(
                self.drag.as_ref().map(|d| &d.kind),
                Some(DragKind::Drawing)
            ) && matches!(
                self.annot.draft.as_ref().map(|d| &d.shape),
                Some(Shape::Symbol { .. })
            ) {
                let span_px = self
                    .annot
                    .draft
                    .as_ref()
                    .map(|d| two_point_span(&d.shape) * self.scale)
                    .unwrap_or(0.0);
                if span_px <= 4.0 {
                    // 单击放置：优先用用户设为默认的尺寸；否则按当前图幅（国标 GB/T 50001）
                    // 自动选尺寸；没有国标规则的符号退回 48pt 方框。
                    let page_wh = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
                    let (bw, bh) = match &self.annot.draft.as_ref().map(|d| d.shape.clone()) {
                        Some(Shape::Symbol { id, .. }) => {
                            if let Some(&(w, h)) = self.symbol_defaults.get(id) {
                                (w, h)
                            } else if let Some((w, h)) = self
                                .symbols
                                .get(id)
                                .and_then(|d| d.auto_size_box(page_wh.0, page_wh.1))
                            {
                                (w, h)
                            } else {
                                (48.0, 48.0)
                            }
                        }
                        _ => (48.0, 48.0),
                    };
                    if let Some(d) = &mut self.annot.draft {
                        if let Shape::Symbol { a, b, .. } = &mut d.shape {
                            let c = *a;
                            *a = Pt::new(c.x - bw * 0.5, c.y - bh * 0.5);
                            *b = Pt::new(c.x + bw * 0.5, c.y + bh * 0.5);
                        }
                    }
                }
                self.finish_draft();
                self.drag = None;
                self.pending_symbol = None;
                self.drag_symbol = None;
                self.annot.tool = Tool::Select;
                self.status = "已放置符号（已退出放置模式，可拖手柄调整或改属性）".into();
                return true;
            }
            // 两点图形：拖动 >4px 直接成图；单击则保留草稿，移动预览、第二次单击定终点。
            if matches!(
                self.drag.as_ref().map(|d| &d.kind),
                Some(DragKind::Drawing)
            ) && is_two_click_shape(self.annot.tool)
            {
                let tool = self.annot.tool;
                let moved_px = self
                    .annot
                    .draft
                    .as_ref()
                    .map(|d| two_point_span(&d.shape) * self.scale)
                    .unwrap_or(0.0);
                if moved_px > 4.0 {
                    self.finish_draft();
                    self.drag = None;
                    self.annot.tool = Tool::Select;
                    self.status = format!("已添加{}", tool.label());
                } else {
                    self.drag = None;
                    self.status = format!(
                        "{}：已定起点，移动鼠标后单击确定终点（Esc 取消）",
                        tool.label()
                    );
                }
                return true;
            }
            // 第二次点得太近（被忽略）的松开：草稿继续留着等下一次点击
            if is_two_click_shape(self.annot.tool)
                && self.annot.draft.is_some()
                && self.drag.is_none()
            {
                return true;
            }
            self.finish_draft();
            self.drag = None;
        }
        false
    }

    /// 按下时按优先级处理取色与编辑手柄；命中返回 true（调用方直接吸收本次左键）。
    fn try_pressed_handles(
        &mut self,
        page: usize,
        pt: Pt,
        avail: egui::Rect,
        tol: f32,
    ) -> bool {
        // 新的一下：收掉上一次的候选列表（点列表本身不会走到这里）
        self.pick_list = None;
        self.pick_press = None;
        if self.try_pick_color(page, pt, avail) {
            return true;
        }
        // 画图形时手柄不抢点击：否则吸附到顶点松手会变成拖顶点，端点落不下去。
        let drawing_geom = self.annot.tool.is_drag()
            || self.annot.tool.is_multi_point()
            || matches!(
                self.annot.tool,
                Tool::MeasureAngle
                    | Tool::MeasureRadius
                    | Tool::MeasureCoord
                    | Tool::Label
            );
        if drawing_geom {
            return false;
        }
        // 0) 测量文字拖动
        if self.try_label_drag(page, pt, avail) {
            return true;
        }
        // 0.5) 旋转手柄（最外层，优先级最高）
        let up = 26.0 / self.scale.max(1e-6);
        if self.try_rotate_handle(page, pt, tol, up) {
            return true;
        }
        // 1) 顶点手柄
        if self.try_vertex_handle(page, pt, tol) {
            return true;
        }
        // 2) 边中点
        if self.try_edge_midpoint_handle(page, pt, tol) {
            return true;
        }
        // 3) 线段弧高
        if self.try_arc_handle(page, pt, tol) {
            return true;
        }
        // 4) 边线
        if self.try_edge_line_handle(page, pt, tol) {
            return true;
        }
        false
    }

    fn try_pick_color(&mut self, page: usize, pt: Pt, avail: egui::Rect) -> bool {
        let Some(target) = self.pick_color else {
            return false;
        };
        let sampled = self
            .pdf_to_screen(page, pt, avail)
            .and_then(|sp| self.pick_color_at(page, sp, avail));
        let Some(c) = sampled else {
            return false;
        };
        match target {
            PickTarget::Stroke => self.annot.style.stroke = [c.r(), c.g(), c.b()],
            PickTarget::Fill => {
                self.annot.style.fill = Some([c.r(), c.g(), c.b()]);
            }
        }
        self.annot.apply_style_to_selected();
        self.pick_color = None;
        self.toast(format!("已取色 #{:02X}{:02X}{:02X}", c.r(), c.g(), c.b()));
        true
    }

    /// 0) 测量文字拖动。
    fn try_label_drag(&mut self, page: usize, pt: Pt, avail: egui::Rect) -> bool {
        let label_hit = self.annot.selected.and_then(|id| {
            let a = self.annot.get(id)?;
            if a.page != page {
                return None;
            }
            let (c, px) = self.measure_label_box(a, avail)?;
            let box_r =
                egui::Rect::from_center_size(c, egui::vec2((px * 8.0).max(40.0), px * 1.4));
            let sp = self.pdf_to_screen(page, pt, avail)?;
            box_r.contains(sp).then_some((id, a.label_off))
        });
        let Some((id, start_off)) = label_hit else {
            return false;
        };
        self.begin_edit();
        self.drag = Some(DragState {
            kind: DragKind::LabelMove {
                id,
                start_off,
                start_pt: pt,
            },
        });
        true
    }

    /// 0.5) 旋转手柄（最外层，优先级最高）。
    fn try_rotate_handle(&mut self, page: usize, pt: Pt, tol: f32, up: f32) -> bool {
        let Some((id, hp)) = self.annot.rotation_handle(page, up) else {
            return false;
        };
        if hp.dist(&pt) > tol * 1.6 {
            return false;
        }
        self.begin_edit();
        let (base_ang, base_rot) = match self.annot.get(id) {
            Some(a) => {
                let c = a.center();
                ((pt.y - c.y).atan2(pt.x - c.x), a.rot)
            }
            None => (0.0, 0.0),
        };
        self.drag = Some(DragState {
            kind: DragKind::Rotate {
                id,
                base_ang,
                base_rot,
            },
        });
        true
    }

    /// 1) 顶点手柄。
    fn try_vertex_handle(&mut self, page: usize, pt: Pt, tol: f32) -> bool {
        let Some((id, idx)) = self.annot.hit_control_point(page, pt, tol) else {
            return false;
        };
        if let Some(a) = self.annot.get(id) {
            if matches!(a.shape, Shape::Symbol { .. }) && a.symbol_size_locked {
                self.status = "符号尺寸已锁定（取消“锁定尺寸”后可拖手柄）".into();
                return true;
            }
        }
        self.begin_edit();
        self.annot.sub = SubSel::Vertex(idx);
        self.drag = Some(DragState {
            kind: DragKind::Vertex { id, idx },
        });
        true
    }

    /// 2) 边中点手柄：直线边单击插点，弧线边拖动调曲率。
    fn try_edge_midpoint_handle(&mut self, page: usize, pt: Pt, tol: f32) -> bool {
        let Some((id, edge, curved)) = self.annot.hit_edge_midpoint(page, pt, tol) else {
            return false;
        };
        self.annot.selected = Some(id);
        self.annot.sub = SubSel::Edge(edge);
        if curved {
            self.begin_edit();
            self.drag = Some(DragState {
                kind: DragKind::EdgeBulge { id, edge },
            });
        } else {
            self.begin_edit();
            if let Some(a) = self.annot.get_mut(id) {
                if let Some(new_idx) = a.shape.insert_vertex_on_edge(edge) {
                    self.annot.sub = SubSel::Vertex(new_idx);
                }
            }
        }
        true
    }

    /// 3) 线段弧高。
    fn try_arc_handle(&mut self, page: usize, pt: Pt, tol: f32) -> bool {
        let Some(id) = self.annot.hit_arc_handle(page, pt, tol) else {
            return false;
        };
        self.begin_edit();
        self.drag = Some(DragState {
            kind: DragKind::Arc { id },
        });
        true
    }

    /// 4) 边线。
    fn try_edge_line_handle(&mut self, page: usize, pt: Pt, tol: f32) -> bool {
        let Some((id, edge)) = self.annot.hit_edge_line(page, pt, tol) else {
            return false;
        };
        self.annot.selected = Some(id);
        self.annot.sub = SubSel::Edge(edge);
        true
    }

    /// 角度/半径三点选完后落成标注：角度第1下顶点、第2/3下两边；半径三点定圆。
    fn finish_pick_measure(&mut self, tool: Tool, page: usize, pts: &[Pt]) {
        let shape = match tool {
            Tool::MeasureAngle => {
                if pts.len() < 3 {
                    return;
                }
                Shape::Angle {
                    a: pts[1],
                    b: pts[0],
                    c: pts[2],
                }
            }
            Tool::MeasureRadius => {
                if pts.len() < 3 {
                    return;
                }
                let Some(center) = annotations::circumcenter(pts[0], pts[1], pts[2]) else {
                    self.toast("三点共线，定不出圆");
                    return;
                };
                Shape::Radius {
                    center,
                    on: pts[0],
                }
            }
            _ => return,
        };
        self.begin_edit();
        let style = self.annot.style.clone();
        let id = self.annot.add(page, shape, style);
        self.annot.selected = Some(id);
        self.annot.sub = SubSel::None;
        self.annot.tool = Tool::Select;
        self.status = match tool {
            Tool::MeasureAngle => "已标注角度".to_owned(),
            _ => "已标注半径".to_owned(),
        };
    }

    /// 在图纸上落一个文字章（默认 120×44 pt ≈ 42×15 mm 图幅尺寸，可拖角缩放）。
    pub(crate) fn place_stamp(&mut self, page: usize, pt: Pt, text: &str) {
        let (w, h) = (120.0f32, 44.0f32);
        let mut style = self.annot.style.clone();
        style.stroke = [200, 32, 32];
        style.fill = None;
        style.opacity = 235;
        style.width = 1.2;
        style.text_bold = true;
        self.begin_edit();
        let id = self.annot.add(
            page,
            Shape::Stamp {
                a: Pt::new(pt.x - w * 0.5, pt.y - h * 0.5),
                b: Pt::new(pt.x + w * 0.5, pt.y + h * 0.5),
                text: text.to_owned(),
            },
            style,
        );
        self.annot.selected = Some(id);
        self.annot.sub = SubSel::None;
        self.status = format!("已放置图章：{text}（Esc 取消除非点图纸）");
    }

    pub(crate) fn finish_draft(&mut self) {
        if let Some(draft) = self.annot.draft.take() {
            if !is_degenerate(&draft.shape) {
                self.begin_edit();
                let id = self.annot.add(draft.page, draft.shape, draft.style);
                self.annot.selected = Some(id);
                self.annot.sub = SubSel::None;
            }
        }
    }

    /// 双击结束会先加终点，去掉与上一点重合的末尾点。
    fn drop_double_click_point(&self, draft: &mut annotations::Draft) {
        let tol = 3.0 / self.scale.max(0.05);
        if draft.shape.points_count() < 2 {
            return;
        }
        match &mut draft.shape {
            Shape::Polyline { points, bulges }
            | Shape::Polygon { points, bulges }
            | Shape::MeasureArea { points, bulges } => {
                if points.len() >= 2
                    && points[points.len() - 2].dist(&points[points.len() - 1]) <= tol
                {
                    points.pop();
                    if !bulges.is_empty() {
                        bulges.pop();
                    }
                }
            }
            Shape::MeasureLen { points } => {
                if points.len() >= 2
                    && points[points.len() - 2].dist(&points[points.len() - 1]) <= tol
                {
                    points.pop();
                }
            }
            _ => {}
        }
    }

    pub(crate) fn finish_multi_point(&mut self) {
        if let Some(mut draft) = self.annot.draft.take() {
            self.drop_double_click_point(&mut draft);
            // 不变量：bulges 与 points 等长
            debug_assert!(
                match &draft.shape {
                    Shape::Polyline { points, bulges } | Shape::Polygon { points, bulges } => {
                        bulges.len() <= points.len()
                    }
                    _ => true,
                },
                "bulges 长度超过 points"
            );
            let ok = match &draft.shape {
                Shape::Polyline { points, .. } => points.len() >= 2,
                Shape::Polygon { points, .. } => points.len() >= 3,
                Shape::MeasureLen { points } => points.len() >= 2,
                Shape::MeasureArea { points, .. } => points.len() >= 3,
                _ => false,
            };
            if ok {
                self.begin_edit();
                let id = self.annot.add(draft.page, draft.shape, draft.style);
                self.annot.selected = Some(id);
                self.annot.sub = SubSel::None;
                self.annot.tool = Tool::Select;
            }
        }
    }



}
