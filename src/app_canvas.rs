//! 画布坐标换算、视口/缩放/工具状态、放大镜与吸附。

use crate::{
    loupe_cross_offset, loupe_uv, rot_in_page, translate_shape, unrot_in_page, PdfApp,
};
use eframe::egui;
use kurisupdf::annotations::{LayerMove, Pt, Shape, SubSel, Tool};
use kurisupdf::pdfffi::Region;

impl PdfApp {
    /// 换文档/切标签后重置各视口：保留分屏数，视口 0 用当前字段，其余回首页。
    pub(crate) fn reset_views_for_doc(&mut self) {
        let n = self.views.len().max(1);
        let mut base = crate::view_state::ViewState::new();
        base.scale = self.scale;
        base.continuous_mode = self.continuous_mode;
        base.rotation = self.rotation;
        base.last_viewport = self.last_viewport;
        base.page_index = self.page_index;
        base.offset = self.offset;
        base.scroll_y = self.scroll_y;
        self.views = (0..n)
            .map(|i| {
                let mut v = base.clone();
                if i > 0 {
                    v.page_index = if self.page_count > 1 { 1 } else { 0 };
                    v.offset = egui::Vec2::ZERO;
                    v.scroll_y = 0.0;
                }
                v
            })
            .collect();
        self.active_view = self.active_view.min(n - 1);
        self.sync_view_to_fields(self.active_view);
    }

    /// 把 views[idx] 的状态写到平铺字段（该视口成为"当前"时调用）。
    pub(crate) fn sync_view_to_fields(&mut self, idx: usize) {
        if let Some(v) = self.views.get(idx) {
            self.scale = v.scale;
            self.offset = v.offset;
            self.scroll_y = v.scroll_y;
            self.page_index = v.page_index;
            self.continuous_mode = v.continuous_mode;
            self.rotation = v.rotation;
            self.last_viewport = v.last_viewport;
            self.zoom_at = v.zoom_at;
        }
    }

    /// 把平铺字段快照进 views[idx]（离开该视口前调用，保存其状态）。
    pub(crate) fn sync_fields_to_view(&mut self, idx: usize) {
        if self.views.len() <= idx {
            self.views.resize_with(idx + 1, || crate::view_state::ViewState::new());
        }
        let v = &mut self.views[idx];
        v.scale = self.scale;
        v.offset = self.offset;
        v.scroll_y = self.scroll_y;
        v.page_index = self.page_index;
        v.continuous_mode = self.continuous_mode;
        v.rotation = self.rotation;
        v.last_viewport = self.last_viewport;
        v.zoom_at = self.zoom_at;
    }

    /// 确保 views[0] 与平铺字段一致（双写同步入口，viewer 开头调用）。
    pub(crate) fn sync_fields_to_view0(&mut self) {
        self.sync_fields_to_view(0);
    }

    pub(crate) fn clamp_scroll(&mut self, avail_height: f32) {
        let max = (self.doc_height() - avail_height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }


    /// 某页左上角在屏幕上的坐标。
    pub(crate) fn page_origin(&self, page: usize, avail: egui::Rect) -> Option<egui::Pos2> {
        let w = self.view_size_px(page).x;
        if self.continuous_mode {
            let tops = self.page_tops();
            let top = *tops.get(page)?;
            let screen_y = avail.top() - self.scroll_y + top;
            let x = avail.center().x - w * 0.5 + self.offset.x;
            Some(egui::pos2(x, screen_y))
        } else {
            if page != self.page_index {
                return None;
            }
            Some(avail.min + self.offset)
        }
    }

    pub(crate) fn pdf_to_screen(&self, page: usize, pt: Pt, avail: egui::Rect) -> Option<egui::Pos2> {
        let origin = self.page_origin(page, avail)?;
        let (w_pt, h_pt) = self.page_dims.get(page).copied()?;
        // 先算未旋转的页面内坐标，再按视图旋转
        let local = egui::pos2(pt.x * self.scale, (h_pt - pt.y) * self.scale);
        let rotated = rot_in_page(
            egui::vec2(w_pt * self.scale, h_pt * self.scale),
            self.rotation,
            local,
        );
        Some(origin + rotated.to_vec2())
    }

    pub(crate) fn screen_to_pdf(&self, page: usize, pos: egui::Pos2, avail: egui::Rect) -> Option<Pt> {
        let origin = self.page_origin(page, avail)?;
        let (w_pt, h_pt) = self.page_dims.get(page).copied()?;
        let local = egui::pos2(pos.x - origin.x, pos.y - origin.y);
        let unrot = unrot_in_page(
            egui::vec2(w_pt * self.scale, h_pt * self.scale),
            self.rotation,
            local,
        );
        Some(Pt::new(
            unrot.x / self.scale,
            h_pt - unrot.y / self.scale,
        ))
    }

    pub(crate) fn page_at_screen(&self, pos: egui::Pos2, avail: egui::Rect) -> Option<usize> {
        if !self.continuous_mode {
            return Some(self.page_index);
        }
        let tops = self.page_tops();
        for page in 0..self.page_dims.len() {
            let size = self.view_size_px(page);
            let w = size.x;
            let h = size.y;
            let screen_y = avail.top() - self.scroll_y + tops[page];
            let x = avail.center().x - w * 0.5 + self.offset.x;
            let rect = egui::Rect::from_min_size(egui::pos2(x, screen_y), egui::vec2(w, h));
            if rect.contains(pos) {
                return Some(page);
            }
        }
        None
    }

    /// 选中标注时用方向键按屏幕像素微调位置（`Shift` 10px，否则 1px）；返回是否移动了。
    pub(crate) fn nudge_selection(&mut self, sdx: f32, sdy: f32) -> bool {
        if self.annot.draft.is_some() || self.drag.is_some() {
            return false;
        }
        let ids: Vec<u64> = self
            .annot
            .selected_ids()
            .into_iter()
            .filter(|id| {
                self.annot
                    .get(*id)
                    .map(|a| !a.locked)
                    .unwrap_or(false)
            })
            .collect();
        if ids.is_empty() {
            return false;
        }
        // 屏幕位移经视图旋转反变换回页面坐标（PDF y 向上取反）
        let p0 = unrot_in_page(egui::vec2(0.0, 0.0), self.rotation, egui::pos2(0.0, 0.0));
        let p1 = unrot_in_page(egui::vec2(0.0, 0.0), self.rotation, egui::pos2(sdx, sdy));
        let pdf_dx = (p1.x - p0.x) / self.scale.max(0.05);
        let pdf_dy = -(p1.y - p0.y) / self.scale.max(0.05);
        self.begin_edit();
        for id in &ids {
            if let Some(a) = self.annot.get_mut(*id) {
                translate_shape(&mut a.shape, pdf_dx, pdf_dy);
            }
        }
        self.status = format!(
            "已移动 {} 个标注（方向键 1px，Shift+方向键 10px）",
            ids.len()
        );
        true
    }

    pub(crate) fn delete_selected_vertex(&mut self) {
        if let SubSel::Vertex(v) = self.annot.sub {
            let mut ok = false;
            self.begin_edit();
            if let Some(a) = self.annot.selected_mut() {
                ok = a.shape.remove_vertex(v);
            }
            if ok {
                self.annot.sub = SubSel::None;
            }
        }
    }

    /// 在选中的边中点插一个节点（和画布上双击边等价）。
    pub(crate) fn insert_vertex_on_edge(&mut self, edge: usize) {
        self.begin_edit();
        let mut new_idx = None;
        if let Some(a) = self.annot.selected_mut() {
            new_idx = a.shape.insert_vertex_on_edge(edge);
        }
        if let Some(i) = new_idx {
            self.annot.sub = SubSel::Vertex(i);
        }
    }

    /// 按重心极角重排多边形顶点（消除自交，把随手点的点变成简单多边形）。
    pub(crate) fn reorder_polygon(&mut self) {
        if self.annot.selected.is_none() {
            return;
        }
        self.begin_edit();
        let Some(a) = self.annot.selected_mut() else { return };
        if let Shape::Polygon { points, bulges } = &mut a.shape {
            let n = points.len();
            if n < 3 {
                return;
            }
            let cx = points.iter().map(|p| p.x).sum::<f32>() / n as f32;
            let cy = points.iter().map(|p| p.y).sum::<f32>() / n as f32;
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|&i, &j| {
                let ai = (points[i].y - cy).atan2(points[i].x - cx);
                let aj = (points[j].y - cy).atan2(points[j].x - cx);
                ai.partial_cmp(&aj).unwrap_or(std::cmp::Ordering::Equal)
            });
            let new_points: Vec<Pt> = order.iter().map(|&i| points[i]).collect();
            let new_bulges: Vec<f32> = order
                .iter()
                .map(|&i| bulges.get(i).copied().unwrap_or(0.0))
                .collect();
            *points = new_points;
            *bulges = new_bulges;
        }
    }

    /// 将选中的边设为弧线（默认曲率）或直线。
    pub(crate) fn set_edge_curved(&mut self, edge: usize, curved: bool) {
        let Some(id) = self.annot.selected else { return };
        self.begin_edit();
        let Some(a) = self.annot.get_mut(id) else { return };
        if curved {
            if let Some((p, q, _)) = a.shape.edge(edge) {
                let len = p.dist(&q);
                a.shape.set_edge_bulge(edge, len * 0.15);
            }
        } else {
            a.shape.set_edge_bulge(edge, 0.0);
        }
    }

    /// 切换工具（清掉草稿和选中，避免旧工具的半成品状态泄漏）。
    pub(crate) fn set_tool(&mut self, t: Tool) {
        self.annot.draft = None;
        self.annot.selected = None;
        self.annot.tool = t;
        self.pending_pick = None;
        self.pending_stamp = None;
        self.dim_first = None;
        self.textsel.clear();
    }

    pub(crate) fn toggle_continuous(&mut self) {
        self.continuous_mode = !self.continuous_mode;
        self.page_textures.clear();
        self.streaming_page.clear();
        self.region_tex.clear();
        self.region_requested.clear();
        self.region_cache.clear();
        self.region_cache_hit = None;
        // 换文档：区域渲染的"不可用/超时"状态要重置，重新给一次机会
        self.region_unavailable = false;
        self.region_sent_at = None;
        self.requested.clear();
        self.offset = egui::Vec2::ZERO;
        if self.continuous_mode {
            let tops = self.page_tops();
            self.scroll_y = tops.get(self.page_index).copied().unwrap_or(0.0);
        }
        self.request_render();
    }


    pub(crate) fn copy_annots(&mut self) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            self.toast("先选中标注");
            return;
        }
        let mut clip = Vec::new();
        for id in ids {
            if let Some(a) = self.annot.get(id) {
                clip.push(crate::AnnotClip {
                    shape: a.shape.clone(),
                    style: a.style.clone(),
                    rot: a.rot,
                    content: a.content.clone(),
                    label_off: a.label_off,
                    symbol_texts: a.symbol_texts.clone(),
                    symbol_size_locked: a.symbol_size_locked,
                });
            }
        }
        let n = clip.len();
        self.annot_clip = clip;
        self.toast(format!("已复制 {n} 个标注（Ctrl+V 粘贴）"));
    }

    pub(crate) fn paste_annots(&mut self) {
        if self.annot_clip.is_empty() {
            self.toast("没有可粘贴的标注：先选中标注按 Ctrl+C");
            return;
        }
        let page = self.page_index;
        let offset = 10.0 / self.scale.max(0.05);
        let clip = self.annot_clip.clone();
        self.begin_edit();
        self.annot.multi.clear();
        let mut first = None;
        for item in clip {
            // 跨页/跨文档粘贴：落在当前活跃文档的当前页，保持形状相对位置，下移一点让粘贴痕迹可见
            let mut shape = item.shape;
            translate_shape(&mut shape, offset, -offset);
            let id = self.annot.add(page, shape, item.style);
            if let Some(a) = self.annot.items.iter_mut().find(|a| a.id == id) {
                a.rot = item.rot;
                a.content = item.content;
                a.label_off = item.label_off;
                a.symbol_texts = item.symbol_texts;
                a.symbol_size_locked = item.symbol_size_locked;
            }
            first.get_or_insert(id);
        }
        self.annot.selected = first;
        let n = self.annot_clip.len();
        self.toast(format!("已粘贴 {n} 个标注到第 {} 页（Ctrl+V 再粘贴）", page + 1));
    }

    /// 原地复制一份选中标注（偏移一点，方便看出复制成功）。
    pub(crate) fn duplicate_selected(&mut self) {
        let Some(id) = self.annot.selected else { return };
        let (mut shape, style, page, rot, content, label_off, symbol_texts, symbol_size_locked) =
            match self.annot.get(id) {
                Some(a) if !a.locked => (
                    a.shape.clone(),
                    a.style.clone(),
                    a.page,
                    a.rot,
                    a.content.clone(),
                    a.label_off,
                    a.symbol_texts.clone(),
                    a.symbol_size_locked,
                ),
                _ => return,
            };
        let d = 8.0 / self.scale.max(0.05);
        translate_shape(&mut shape, d, -d);
        self.begin_edit();
        let nid = self.annot.add(page, shape, style);
        if let Some(a) = self.annot.items.iter_mut().find(|a| a.id == nid) {
            a.rot = rot;
            a.content = content;
            a.label_off = label_off;
            a.symbol_texts = symbol_texts;
            a.symbol_size_locked = symbol_size_locked;
        }
        self.annot.selected = Some(nid);
        self.toast("已复制一份 (Ctrl+D)");
    }

    /// 调整选中标注的图层顺序（数组末尾 = 最上层）。
    /// 不能挪就只提示：先压上去再改回会占用一格撤销栈并清掉选中。
    pub(crate) fn move_layer(&mut self, dir: LayerMove) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            self.toast("先选中一个标注");
            return;
        }
        if !self.annot.can_reorder(&ids, dir) {
            let msg = match dir {
                LayerMove::Front => "已经压在最上面了",
                LayerMove::Forward => "再往上就没有了",
                LayerMove::Backward => "再往下就没有了",
                LayerMove::Back => "已经压在最下面了",
            };
            self.toast(msg);
            return;
        }
        self.begin_edit();
        self.annot.reorder(&ids, dir);
        self.toast(dir.label());
    }

    /// 标定比例尺时画出尺寸标注两端点（空心圈，吸附后实心加光圈），否则图上没有可见标记点不准。
    pub(crate) fn paint_calibrate_targets(&self, painter: &egui::Painter, avail: egui::Rect) {
        let accent = egui::Color32::from_rgb(240, 160, 40);
        let hit = self.snap_hint;
        for a in &self.annot.items {
            if !a.visible || !matches!(a.shape, Shape::Dimension { .. }) {
                continue;
            }
            for cp in a.shape.control_points().into_iter().take(2) {
                let cp = a.rot_pt(cp);
                let Some(sp) = self.pdf_to_screen(a.page, cp, avail) else {
                    continue;
                };
                let on = hit.map(|(p, h)| p == a.page && h.dist(&cp) < 1e-3).unwrap_or(false);
                if on {
                    painter.circle_filled(sp, 3.5, accent);
                    painter.circle_stroke(sp, 7.0, egui::Stroke::new(1.0, accent));
                } else {
                    painter.circle_stroke(sp, 3.5, egui::Stroke::new(1.2, accent));
                }
            }
        }
    }

    /// 放大镜：标定比例尺时看清落点；取页面纹理 uv 子区域，十字画在吸附后的最终落点。
    /// 吸上就显示（任何工具，便于确认顶点/线中心）；标定比例尺时全程显示。
    pub(crate) fn loupe_wanted(&self) -> bool {
        self.snap_hint.is_some() || self.annot.tool == Tool::Calibrate
    }

    pub(crate) fn paint_loupe(&self, painter: &egui::Painter, avail: egui::Rect, cursor: egui::Pos2) {
        if std::env::var("KURISU_NO_LOUPE").is_ok() {
            return;
        }
        let Some(page) = self.page_at_screen(cursor, avail) else {
            return;
        };
        let Some((w_pt, h_pt)) = self.page_dims.get(page).copied() else {
            return;
        };
        let Some(raw) = self.screen_to_pdf(page, cursor, avail) else {
            return;
        };
        let target = self
            .snap_hint
            .filter(|(p, _)| *p == page)
            .map(|(_, p)| p)
            .unwrap_or(raw);

        const SIZE: f32 = 138.0;
        const ZOOM: f32 = 6.0;
        let half = SIZE * 0.5;
        // 放大镜不能压住属性条：八个候选方位打分，优先不压属性条且不出画布的。
        let gap = 30.0;
        let g = half + gap;
        let props = self.props_rect;
        let offsets = [
            egui::vec2(-g, -g),
            egui::vec2(g, -g),
            egui::vec2(-g, g),
            egui::vec2(g, g),
            egui::vec2(0.0, -g),
            egui::vec2(0.0, g),
            egui::vec2(-g, 0.0),
            egui::vec2(g, 0.0),
        ];
        let overlap = |a: egui::Rect, b: egui::Rect| -> f32 {
            let w = (a.right().min(b.right()) - a.left().max(b.left())).max(0.0);
            let h = (a.bottom().min(b.bottom()) - a.top().max(b.top())).max(0.0);
            w * h
        };
        let mut best: Option<(f32, egui::Rect)> = None;
        for off in offsets {
            let mut r = egui::Rect::from_center_size(cursor + off, egui::vec2(SIZE, SIZE));
            let dx = (avail.left() + 4.0 - r.left()).max(0.0)
                - (r.right() - (avail.right() - 4.0)).max(0.0);
            let dy = (avail.top() + 4.0 - r.top()).max(0.0)
                - (r.bottom() - (avail.bottom() - 4.0)).max(0.0);
            r = r.translate(egui::vec2(dx, dy));
            let outside = {
                let w = (r.right() - avail.right()).max(avail.left() - r.left()).max(0.0);
                let h = (r.bottom() - avail.bottom()).max(avail.top() - r.top()).max(0.0);
                (w + h) * SIZE
            };
            let area = props.map(|p| overlap(p.expand(4.0), r)).unwrap_or(0.0);
            let score = area * 4.0 + outside;
            if score <= 0.0 {
                best = Some((0.0, r));
                break;
            }
            if best.map(|(s, _)| score < s).unwrap_or(true) {
                best = Some((score, r));
            }
        }
        let rect = best
            .map(|(_, r)| r)
            .unwrap_or_else(|| egui::Rect::from_center_size(cursor, egui::vec2(SIZE, SIZE)));

        // 以光标与吸附点中点取图，两边都留在视野里，十字偏移即吸附拉动量。
        let ext = SIZE / (self.scale.max(1e-6) * ZOOM);
        let mid = Pt::new((raw.x + target.x) * 0.5, (raw.y + target.y) * 0.5);
        let uv = loupe_uv(mid, ext, w_pt, h_pt);
        let (u0, v0, u1, v1) = (uv.min.x, uv.min.y, uv.max.x, uv.max.y);
        if std::env::var("KURISU_LOUPE_DEBUG").is_ok() {
            eprintln!("LOUPE cursor={cursor:?} raw={:?} target={:?} uv=({u0:.4},{v0:.4})-({u1:.4},{v1:.4}) ext={ext} rect={rect:?}", (raw.x, raw.y), (target.x, target.y));
        }
        painter.rect_filled(rect.expand(2.0), 5.0, egui::Color32::from_gray(250));
        let (px0, py1) = (mid.x - ext * 0.5, mid.y + ext * 0.5);
        let (px1, py0) = (mid.x + ext * 0.5, mid.y - ext * 0.5);
        let top = h_pt - py1;
        let bottom = h_pt - py0;
        // 放大镜单独渲一小块高清图（显示像素 2 倍 + mipmap），1:1 整页图放大 6 倍会糊。
        let need_px = (SIZE * self.ppp.max(1.0) * 2.0).round() as i32;
        let wanted = Region {
            x: px0,
            y: top,
            w: px1 - px0,
            h: bottom - top,
        };
        // 每帧记录想要的区域，request_loupe 自行判断是否够清；用旧图顶着时也要补新块。
        self.loupe_want.set(Some((page, wanted, need_px)));
        let mut drawn = false;
        if let Some(lt) = &self.loupe_tex {
            if lt.page == page && lt.gen == self.doc_gen {
                let r = lt.region;
                // 旧图未完全盖住时可继续用旧图（夹取采样顶着），跑太远（超过两块）才退回。
                let far = (wanted.x + wanted.w * 0.5 - (r.x + r.w * 0.5)).abs() > r.w * 2.0
                    || (wanted.y + wanted.h * 0.5 - (r.y + r.h * 0.5)).abs() > r.h * 2.0;
                if !far {
                    painter.image(
                        lt.tex.id(),
                        rect,
                        egui::Rect::from_min_max(
                            egui::pos2((px0 - r.x) / r.w, (top - r.y) / r.h),
                            egui::pos2((px1 - r.x) / r.w, (bottom - r.y) / r.h),
                        ),
                        egui::Color32::WHITE,
                    );
                    drawn = true;
                }
            }
        }
        if !drawn {
            // 没有高清图时用区域图或整页图顶着；别因整页纹理缺席就吞掉放大镜。
            let mut used = false;
            if let Some(rt) = self.region_tex.get(&(self.draw_view, page)) {
                let r = rt.region;
                if r.w > 0.5
                    && r.h > 0.5
                    && px0 >= r.x
                    && px1 <= r.right()
                    && top >= r.y
                    && bottom <= r.bottom()
                {
                    painter.image(
                        rt.tex.id(),
                        rect,
                        egui::Rect::from_min_max(
                            egui::pos2((px0 - r.x) / r.w, (top - r.y) / r.h),
                            egui::pos2((px1 - r.x) / r.w, (bottom - r.y) / r.h),
                        ),
                        egui::Color32::WHITE,
                    );
                    used = true;
                }
            }
            if !used {
                let Some(tex) = self.page_textures.get(&(self.draw_view, page)) else {
                    return;
                };
                self.paint_page_uv_in_rect(&painter, rect, tex, (u0, v0, u1, v1));
            }
        }
        let accent = egui::Color32::from_rgb(240, 160, 40);
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.5, accent), egui::StrokeKind::Inside);
        // 吸附点相对光标的偏移（PDF 的 y 向上，屏幕向下）
        let off = loupe_cross_offset(raw, target, self.scale, ZOOM);
        let c = (rect.center() + off)
            .clamp(rect.min + egui::vec2(4.0, 4.0), rect.max - egui::vec2(4.0, 4.0));
        let arm = 14.0;
        let line = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 60, 40, 200));
        painter.line_segment([c - egui::vec2(arm, 0.0), c + egui::vec2(arm, 0.0)], line);
        painter.line_segment([c - egui::vec2(0.0, arm), c + egui::vec2(0.0, arm)], line);
        painter.text(
            rect.left_bottom() + egui::vec2(6.0, -6.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{ZOOM:.0}×"),
            egui::FontId::proportional(11.0),
            egui::Color32::from_gray(90),
        );
    }

    /// 计算吸附后的点：优先吸附到已有顶点，其次页面像素（全分辨率、亚像素）；
    /// `Alt` 临时关闭，`Shift` 约束到 45° 倍数（相对 `anchor`）。
    pub(crate) fn snap_point(&self, page: usize, pt: Pt, anchor: Option<Pt>) -> (Pt, Option<Pt>) {
        let mods = self.last_modifiers;
        if !self.snap_enabled || mods.alt {
            return (pt, None);
        }
        // 尺寸标注端点无可见标记，顶点容差取 12 屏幕像素。
        let vtx_tol = 12.0 / self.scale.max(0.05);
        let px_tol = 9.0 / self.scale.max(0.05);

        // 正在拖动的手柄/顶点所属标注不参与吸附：否则会吸回它自己的旧位置，拖起来一跳一跳/发漂。
        let editing_id = self.drag.as_ref().and_then(|d| match d.kind {
            crate::DragKind::Vertex { id, .. }
            | crate::DragKind::Arc { id }
            | crate::DragKind::EdgeBulge { id, .. }
            | crate::DragKind::Rotate { id, .. }
            | crate::DragKind::LabelMove { id, .. } => Some(id),
            _ => None,
        });
        // 1) 已有顶点（更"硬"的目标，优先）
        let mut best: Option<(f32, Pt)> = None;
        for a in &self.annot.items {
            if a.page != page || !a.visible || a.locked || Some(a.id) == editing_id {
                continue;
            }
            for cp in a.shape.control_points() {
                let cp = a.rot_pt(cp);
                let d = cp.dist(&pt);
                if d <= vtx_tol && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                    best = Some((d, cp));
                }
            }
        }
        if let Some((_, cp)) = best {
            return (cp, Some(cp));
        }

        // 图源优先区域图（1 纹理像素 ≈ 1 屏幕像素），其次整页占位图；整页图宽度不必正好匹配当前宽度。
        let mut snapped: Option<Pt> = None;
        if let Some((w_pt, h_pt)) = self.page_dims.get(page).copied() {
            if w_pt > 1.0 && h_pt > 1.0 {
                let v_down = h_pt - pt.y;
                let debug = std::env::var("KURISU_SNAP_DEBUG").is_ok();
                if let Some(rt) = self.region_tex.get(&(self.draw_view, page)) {
                    let r = rt.region;
                    if let Some(color) = rt.color.as_ref() {
                        if r.w > 0.5
                            && r.h > 0.5
                            && pt.x >= r.x
                            && pt.x <= r.right()
                            && v_down >= r.y
                            && v_down <= r.bottom()
                        {
                            let tw = color.resolution()[0] as f32;
                            let u = ((pt.x - r.x) / r.w).clamp(0.0, 1.0);
                            let v = ((v_down - r.y) / r.h).clamp(0.0, 1.0);
                            let radius_px = (px_tol * tw / r.w).max(2.0);
                            if let Some((su, sv)) = kurisupdf::snap::nearest_line_center(
                                color.as_ref(),
                                u,
                                v,
                                radius_px,
                                28.0,
                            ) {
                                snapped = Some(Pt::new(
                                    r.x + su * r.w,
                                    h_pt - (r.y + sv * r.h),
                                ));
                                if debug {
                                    eprintln!("SNAP region hit -> {:?}", snapped);
                                }
                            }
                        }
                    }
                }
                if snapped.is_none() {
                    match self.page_textures.get(&(self.draw_view, page)) {
                        Some(tex) => match tex.color.as_ref() {
                            // 这一页的 CPU 像素被省掉了（低内存）：标记一下，下一帧补渲再吸附
                            None => self.color_refill_cell.set(Some((self.draw_view, page))),
                            Some(color) => {
                                let tw = color.resolution()[0] as f32;
                                let precision = (w_pt / tw) * self.scale;
                                // 精度阈值放到 4：慢机区域图可能还在路上，避免宽度稍不匹配就失效。
                                if tw >= 32.0 && precision <= 4.0 {
                                    let u = (pt.x / w_pt).clamp(0.0, 1.0);
                                    let v = (v_down / h_pt).clamp(0.0, 1.0);
                                    let radius_px = (px_tol / w_pt) * tw;
                                    // 阈值 28：图纸上的细线（0.13mm）在 100% 下只有半个像素宽，太严会吸不上
                                    let hit = kurisupdf::snap::nearest_line_center(
                                        color.as_ref(),
                                        u,
                                        v,
                                        radius_px.max(2.0),
                                        28.0,
                                    );
                                    if debug {
                                        eprintln!("SNAP page hit={:?}", hit);
                                    }
                                    if let Some((su, sv)) = hit {
                                        snapped = Some(Pt::new(su * w_pt, h_pt - sv * h_pt));
                                    }
                                }
                            }
                        },
                        None => {}
                    }
                }
            }
        }

        let mut out = snapped.unwrap_or(pt);
        if mods.shift {
            if let Some(a) = anchor {
                let (dx, dy) = (out.x - a.x, out.y - a.y);
                let len = (dx * dx + dy * dy).sqrt();
                if len > 1e-3 {
                    let ang = dy.atan2(dx);
                    let step = std::f32::consts::FRAC_PI_4;
                    let snap_ang = (ang / step).round() * step;
                    out = Pt::new(a.x + len * snap_ang.cos(), a.y + len * snap_ang.sin());
                }
            }
        }
        let hint = if snapped.is_some() { Some(out) } else { None };
        (out, hint)
    }

}
