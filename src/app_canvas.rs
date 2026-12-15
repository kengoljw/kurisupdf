//! 画布坐标换算、视口/缩放/工具状态、放大镜与吸附（从 `main.rs` 搬出的 11.7 第五批）。

use crate::{
    loupe_cross_offset, loupe_uv, rot_in_page, translate_shape, unrot_in_page, PdfApp,
};
use eframe::egui;
use kurisupdf::annotations::{LayerMove, Pt, Shape, SubSel, Tool};
use kurisupdf::pdfffi::Region;

impl PdfApp {
    pub(crate) fn clamp_scroll(&mut self, avail_height: f32) {
        let max = (self.doc_height() - avail_height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }

    // ===== 坐标换算（PDF 点 <-> 屏幕像素） =====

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

    /// 屏幕位置落在哪一页上。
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

    /// 删除当前选中的顶点（折线/多边形）。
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
        // 插完把新节点选中，方便接着拖它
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
                // 默认弧高约为边长的 15%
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

    // ===== 标注复制/粘贴 =====

    pub(crate) fn copy_annots(&mut self) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            self.toast("先选中标注");
            return;
        }
        let mut clip = Vec::new();
        for id in ids {
            if let Some(a) = self.annot.get(id) {
                if !a.from_pdf {
                    clip.push((a.shape.clone(), a.style.clone(), a.page));
                }
            }
        }
        if clip.is_empty() {
            self.toast("选中的是 PDF 自带标注，不能复制");
            return;
        }
        let n = clip.len();
        self.annot_clip = clip;
        self.toast(format!("已复制 {n} 个标注（Ctrl+V 粘贴）"));
    }

    pub(crate) fn paste_annots(&mut self) {
        if self.annot_clip.is_empty() {
            return;
        }
        let page = self.page_index;
        let offset = 10.0 / self.scale.max(0.05);
        let clip = self.annot_clip.clone();
        self.begin_edit();
        self.annot.multi.clear();
        let mut first = None;
        for (mut shape, style, _src_page) in clip {
            translate_shape(&mut shape, offset, -offset);
            let id = self.annot.add(page, shape, style);
            first.get_or_insert(id);
        }
        self.annot.selected = first;
        let n = self.annot_clip.len();
        self.toast(format!("已粘贴 {n} 个标注"));
    }

    /// 原地复制一份选中标注（偏移一点，方便看出复制成功）。
    pub(crate) fn duplicate_selected(&mut self) {
        let Some(id) = self.annot.selected else { return };
        let (mut shape, style, page) = match self.annot.get(id) {
            Some(a) if !a.from_pdf => (a.shape.clone(), a.style.clone(), a.page),
            _ => return,
        };
        let d = 8.0 / self.scale.max(0.05);
        translate_shape(&mut shape, d, -d);
        self.begin_edit();
        let nid = self.annot.add(page, shape, style);
        self.annot.selected = Some(nid);
        self.toast("已复制一份 (Ctrl+D)");
    }

    /// 调整选中标注的图层顺序（数组末尾 = 最上层）。
    ///
    /// 先问一句「还能不能再挪」，不能就只提示一下：直接压上去再改成空，
    /// 会把撤销栈白占一格（而且 undo 会顺手清掉选中，看着像"按坏了"）。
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

    /// 标定比例尺时，把尺寸标注的两个端点画出来。
    ///
    /// 尺寸线离它被测的两个点偏了一个 `gap`，图上**没有任何可见标记**落在 a/b 上，
    /// 不给提示根本点不准；这里画空心圈，吸上了就实心 + 光圈。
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

    /// 放大镜：标定比例尺时看清落点（6 倍）。
    ///
    /// 内容取自页面纹理的 `uv` 子区域，所以视图旋转、缩放都不影响；
    /// 十字画在**吸附后**的位置上——看到的十字就是最终落点。
    /// 吸附放大镜要不要出现：只要吸上了就出（任何工具下，便于确认顶点/线中心），
    /// 标定比例尺时全程出（没吸上也要看准落点）。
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
        // 放大镜**不能压住属性条**：属性条就贴在选中图形旁边，放大镜默认也在光标旁，
        // 两个浮层一叠就看不清了。八个候选方位逐一打分：既不压属性条、也不出画布的
        // 直接用；都不行就挑"压得最少 + 出界最少"的那个。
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
            // 先夹进画布（夹完还可能压住属性条，那就靠打分挑最不碍事的）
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

        // 取图以光标与吸附点的**中点**为心：两边都留在视野里（顶点容差 12 屏幕像素，
        // 全按光标取图时十字会被顶到边缘），同时十字偏离中心多少就是吸附拉动了多少
        let ext = SIZE / (self.scale.max(1e-6) * ZOOM);
        let mid = Pt::new((raw.x + target.x) * 0.5, (raw.y + target.y) * 0.5);
        let uv = loupe_uv(mid, ext, w_pt, h_pt);
        let (u0, v0, u1, v1) = (uv.min.x, uv.min.y, uv.max.x, uv.max.y);
        if std::env::var("KURISU_LOUPE_DEBUG").is_ok() {
            eprintln!("LOUPE cursor={cursor:?} raw={:?} target={:?} uv=({u0:.4},{v0:.4})-({u1:.4},{v1:.4}) ext={ext} rect={rect:?}", (raw.x, raw.y), (target.x, target.y));
        }
        painter.rect_filled(rect.expand(2.0), 5.0, egui::Color32::from_gray(250));
        let (px0, py1) = (mid.x - ext * 0.5, mid.y + ext * 0.5); // 左上（PDF，y 向上）
        let (px1, py0) = (mid.x + ext * 0.5, mid.y - ext * 0.5); // 右下
        let top = h_pt - py1; // 图像坐标（v 向下）
        let bottom = h_pt - py0;
        // 放大镜单独渲一小块高清图（自己一条渲染线程，见 `request_loupe`）：
        // 放大 6 倍还拿 1:1 的整页图去拉，看到的只是一团糊。
        // 分辨率取**显示像素的 2 倍**（再配 mipmap 缩回去）：比 1:1 锐，
        // 又不像以前的 6 倍那样"渲大 6 倍只抽 1/6 的纹素"——细线会闪、会断。
        let need_px = (SIZE * self.ppp.max(1.0) * 2.0).round() as i32;
        let wanted = Region {
            x: px0,
            y: top,
            w: px1 - px0,
            h: bottom - top,
        };
        // 每帧都把"想要哪一块"记下来：`request_loupe` 自己判断够不够清、要不要重渲
        // （不能只在"没画成"时记——用旧图顶着的时候更需要赶紧补一块新的）
        self.loupe_want.set(Some((page, wanted, need_px)));
        let mut drawn = false;
        if let Some(lt) = &self.loupe_tex {
            if lt.page == page && lt.gen == self.doc_gen {
                let r = lt.region;
                // 指针挪了一点点、旧图还没完全盖住这一小块时，**照样用旧图**：
                // 边缘几像素靠夹取采样顶着，总比退回糊的整页图强。
                // 跑得太远（超过两块）才退回，免得整屏都是拉出来的色带。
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
            // 一块高清图都没有：先用区域图（1:1 屏幕像素）或整页图顶着。
            // 整页纹理不在（低内存被淘汰/还没出图）时，只要区域图盖住了就用区域图，
            // 不要因为整页纹理缺席就把放大镜整个吞掉。
            let mut used = false;
            if let Some(rt) = self.region_tex.get(&page) {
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
                let Some(tex) = self.page_textures.get(&page) else {
                    return;
                };
                self.paint_page_uv_in_rect(&painter, rect, tex, (u0, v0, u1, v1));
            }
        }
        // 边框 + 十字（十字的位置 = 最终落点）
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
        // 顶点容差比像素大：尺寸标注的 a/b 在图上**没有可见标记**（尺寸线离它偏了
        // 一个 gap），半径给小了点上去也够不着，所以给 12 屏幕像素
        let vtx_tol = 12.0 / self.scale.max(0.05);
        let px_tol = 9.0 / self.scale.max(0.05);

        // 1) 已有顶点（更"硬"的目标，优先）
        let mut best: Option<(f32, Pt)> = None;
        for a in &self.annot.items {
            if a.page != page || !a.visible || a.locked {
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

        // 2) 页面像素边缘（全分辨率 + 亚像素，吸到线的中心而不是边）
        //
        // 图源有两种：**区域图**（深度放大时屏幕上真正看到的那张，1 纹理像素 ≈ 1 屏幕像素）
        // 和整页图（放大时只是占位底图，分辨率按窗口来）。
        // 旧实现要求整页图宽度**正好等于**当前需要的宽度才肯吸——深度放大下这个条件
        // 永远不成立（整页图停在窗口宽度上），于是放大看图纸时吸附整个失效。
        let mut snapped: Option<Pt> = None;
        if let Some((w_pt, h_pt)) = self.page_dims.get(page).copied() {
            if w_pt > 1.0 && h_pt > 1.0 {
                let v_down = h_pt - pt.y;
                let debug = std::env::var("KURISU_SNAP_DEBUG").is_ok();
                // 2a) 区域图：最清晰，优先
                if let Some(rt) = self.region_tex.get(&page) {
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
                // 2b) 整页图：区域图没覆盖（或还没渲好）时用；太糊就别硬吸
                if snapped.is_none() {
                    match self.page_textures.get(&page) {
                        Some(tex) => match tex.color.as_ref() {
                            // 这一页的 CPU 像素被省掉了（低内存）：标记一下，下一帧补渲再吸附
                            None => self.color_refill_cell.set(Some(page)),
                            Some(color) => {
                                let tw = color.resolution()[0] as f32;
                                let precision = (w_pt / tw) * self.scale; // 1 像素 ≈ 多少屏幕像素
                                // 精度阈值放到 4：慢机上区域图可能还在路上，原先要求
                                // 宽度正好匹配，放大一点后吸附就彻底失效、放大镜也不出来。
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
        // 3) 正交约束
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
