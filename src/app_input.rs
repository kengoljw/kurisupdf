//! 标注的鼠标/键盘交互状态机（按下、拖动、松开、双击）。
//!
//! 从 `main.rs` 搬出来的第三阶段：它是**唯一**会改交互状态的一大块，
//! 所以单独一个文件；绘制层在 `app_view.rs`，两边都不碰彼此。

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
    matches!(tool, Tool::Rect | Tool::Ellipse | Tool::Line | Tool::Arrow)
}

fn two_point_span(shape: &Shape) -> f32 {
    match shape {
        Shape::Rect { a, b } | Shape::Ellipse { a, b } => a.dist(b),
        Shape::Line { a, b, .. } | Shape::Arrow { a, b, .. } => a.dist(b),
        _ => 0.0,
    }
}

impl PdfApp {
    // ===== 标注交互 =====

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
        // 文字编辑框开着的时候，点画布 = 确定（画图软件的通用习惯）
        if self.text_editor.is_some() && pressed {
            self.commit_text_editor();
            return true;
        }
        let Some(raw) = mouse else {
            if released {
                self.drag = None;
            }
            return false;
        };
        // 正在拖拽时，指针即使移到画布外（属性条、工具栏、窗口外）也要继续跟随，
        // 否则图形会在边界卡住，等指针回来时又按旧锚点跳一大段，看起来就是一卡一跳。
        let dragging = self.drag.is_some();
        if !avail.contains(raw) && !dragging {
            if released {
                self.drag = None;
            }
            return false;
        }
        // 拖拽时把坐标夹到画布内，图形跟到边缘就停
        let pos = egui::pos2(
            raw.x.clamp(avail.left(), avail.right()),
            raw.y.clamp(avail.top(), avail.bottom()),
        );
        let Some(page) = self.page_at_screen(pos, avail) else {
            return false;
        };
        // 这一页渲不出来：点一下就重试。提示就画在页面中间，
        // 用户的第一反应本来就是去点它，不该逼他去找工具栏或者重启。
        if pressed && self.render_failed.contains(&page) && !self.page_textures.contains_key(&page) {
            self.retry_page_render(page);
            return true;
        }
        let Some(pt) = self.screen_to_pdf(page, pos, avail) else {
            return false;
        };
        // 按参考点缩放：连点三下（基点 → 参考点 1 → 参考点 2），和当前工具无关。
        // 放在最前面：这三下只用来量长度，不该同时去选别的标注或落新图形。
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
        // 图库里选了符号：这一次点按就是在图上落一个（保持选中，方便连续放）
        if pressed {
            if let Some(id) = self.pending_symbol.clone() {
                if self.symbols.get(&id).is_some() {
                    self.place_symbol(&id, page, pt);
                }
                return true;
            }
            // 图章面板选了章：点一下落下（保持选中，方便连续盖）
            if let Some(text) = self.pending_stamp.clone() {
                self.place_stamp(page, pt, &text);
                return true;
            }
        }

        // 6 屏幕像素对应的 PDF 点数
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
        if pressed {
            // 新的一下：收掉上一次的候选列表（点列表本身不会走到这里）
            self.pick_list = None;
            self.pick_press = None;
            // 吸管：点哪儿取哪儿的颜色
            if let Some(target) = self.pick_color {
                let sampled = self
                    .pdf_to_screen(page, pt, avail)
                    .and_then(|sp| self.pick_color_at(page, sp, avail));
                if let Some(c) = sampled {
                    match target {
                        PickTarget::Stroke => self.annot.style.stroke = [c.r(), c.g(), c.b()],
                        PickTarget::Fill => {
                            self.annot.style.fill = Some([c.r(), c.g(), c.b()]);
                        }
                    }
                    self.annot.apply_style_to_selected();
                    self.pick_color = None;
                    self.toast(format!("已取色 #{:02X}{:02X}{:02X}", c.r(), c.g(), c.b()));
                    return true;
                }
            }
            // 画图形时（矩形/椭圆/线/箭头/折线/多边形/测长测面）**手柄不抢点击**：
            // 吸附把指针拉到已有顶点上，正好也是那个标注的手柄——松手就变成拖顶点，
            // 想接着画的那个点根本落不下去（用户报的"吸附端点失效"就是这个）。
            let drawing_geom = self.annot.tool.is_drag()
                || self.annot.tool.is_multi_point()
                || matches!(
                    self.annot.tool,
                    Tool::MeasureAngle | Tool::MeasureRadius | Tool::MeasureCoord
                );
            // 0) 测量文字可以拖到别处（点在文字上才生效）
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
            let drawing_geom_handles = !drawing_geom;
            if let Some((id, start_off)) = label_hit.filter(|_| drawing_geom_handles) {
                self.begin_edit();
                self.drag = Some(DragState {
                    kind: DragKind::LabelMove {
                        id,
                        start_off,
                        start_pt: pt,
                    },
                });
                return true;
            }
            // 0.5) 旋转手柄（最外层，优先级最高）
            let up = 26.0 / self.scale.max(1e-6);
            if let Some((id, hp)) = self.annot.rotation_handle(page, up).filter(|_| drawing_geom_handles) {
                if hp.dist(&pt) <= tol * 1.6 {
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
                    return true;
                }
            }
            // 1) 顶点手柄（优先级最高）
            if let Some((id, idx)) = self
                .annot
                .hit_control_point(page, pt, tol)
                .filter(|_| drawing_geom_handles)
            {
                self.begin_edit();
                self.annot.sub = SubSel::Vertex(idx);
                self.drag = Some(DragState {
                    kind: DragKind::Vertex { id, idx },
                });
                return true;
            }
            // 2) 边中点手柄：直线边=单击插点，弧线边=拖动调曲率
            if let Some((id, edge, curved)) = self
                .annot
                .hit_edge_midpoint(page, pt, tol)
                .filter(|_| drawing_geom_handles)
            {
                self.annot.selected = Some(id);
                self.annot.sub = SubSel::Edge(edge);
                if curved {
                    self.begin_edit();
                    self.drag = Some(DragState {
                        kind: DragKind::EdgeBulge { id, edge },
                    });
                } else {
                    // 直线边：单击在该边中点插入一个顶点
                    self.begin_edit();
                    if let Some(a) = self.annot.get_mut(id) {
                        if let Some(new_idx) = a.shape.insert_vertex_on_edge(edge) {
                            self.annot.sub = SubSel::Vertex(new_idx);
                        }
                    }
                }
                return true;
            }
            // 3) 线段/箭头的单弧线手柄
            if let Some(id) = self
                .annot
                .hit_arc_handle(page, pt, tol)
                .filter(|_| drawing_geom_handles)
            {
                self.begin_edit();
                self.drag = Some(DragState {
                    kind: DragKind::Arc { id },
                });
                return true;
            }
            // 4) 边线：选中该边（可再用命令变弧线）
            if let Some((id, edge)) = self
                .annot
                .hit_edge_line(page, pt, tol)
                .filter(|_| drawing_geom_handles)
            {
                self.annot.selected = Some(id);
                self.annot.sub = SubSel::Edge(edge);
                return true;
            }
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

        // 多点工具（折线/多边形）：单击加点，双击结束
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
                    // 这里可能叠了好几个标注：先把整叠都找出来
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
                        // 单击（不是拖动）在叠放的标注上：松开时弹候选列表
                        // （Shift 是想多选，不要拿列表来打扰）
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
                        // 同步选中标注的样式到当前样式面板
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
                        // 双击文字/标签：进入文字编辑
                        if double_clicked {
                            let text = self.annot.get(id).and_then(|a| a.shape.text().cloned());
                            if let Some(text) = text {
                                self.text_editor = Some(TextEditor { id, text });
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
                Tool::Text | Tool::Label => {
                    let shape = if self.annot.tool == Tool::Label {
                        // 点击位置是引线要指的图纸位置，文字框放在右上方一点
                        Shape::Label {
                            pos: Pt::new(pt.x + 18.0, pt.y + 12.0),
                            anchor: pt,
                            text: "标签".to_string(),
                        }
                    } else {
                        Shape::Text {
                            pos: pt,
                            text: "文字".to_string(),
                        }
                    };
                    let id = self.annot.add(page, shape, self.annot.style.clone());
                    self.annot.selected = Some(id);
                    // 新建后直接进入文字编辑，省一次双击
                    if let Some(text) = self.annot.get(id).and_then(|a| a.shape.text().cloned()) {
                        self.text_editor = Some(TextEditor { id, text });
                    }
                    return true;
                }
                Tool::Rect | Tool::Ellipse | Tool::Line | Tool::Arrow => {
                    let tool = self.annot.tool;
                    // 已经有同页的两点草稿：这一下是第二次单击 = 确定终点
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
                                // 尺寸线默认偏离被测点 24 屏幕像素
                                let gap = (24.0 / self.scale.max(0.05)).max(2.0);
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
                        // 同一个点连点两下不算一步（手抖/双击）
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
            // 叠放的标注：单击（没拖动）就弹候选列表，被压住的那个也能选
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
            // 两点图形：拖动够远（>4 屏幕像素）就直接成图；只是单击则保留草稿，
            // 进入“移动鼠标预览，第二次单击确定终点”的状态。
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

    /// 角度/半径三点选完后落成标注。
    ///
    /// 角度：第 1 下点**顶点**，第 2、3 下点两条边上的点；
    /// 半径：三个点在同一个圆/弧上，三点定圆。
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
                // 完成即选中，方便立刻拖动节点/调整样式
                self.annot.selected = Some(id);
                self.annot.sub = SubSel::None;
            }
        }
    }

    /// 双击结束时的最后一下会多落一个端点：和上一点重合/几乎重合就去掉它。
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
            // 双击结束会**先加一个点再结束**：双击的第二下和第一下落在一起，
            // 于是末尾多出一个端点。先把末尾那个重合点扔回去，双击就只是"结束"。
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
                // 画完切回选择工具，便于立刻点选/编辑这条多段线
                self.annot.tool = Tool::Select;
            }
        }
    }



}
