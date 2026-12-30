//! 会话恢复、图库落位/取符号、后台搜索、按参考点缩放。

use crate::{new_symbol_slug, session, CaptureSymbolDialog, PdfApp, ScaleRefPick};
use eframe::egui;
use kurisupdf::annotations::{Pt, Shape, SubSel, Tool};

impl PdfApp {
    pub(crate) fn session_snapshot(&self) -> session::Session {
        let mut tabs = Vec::with_capacity(self.tabs.len());
        for (i, tab) in self.tabs.iter().enumerate() {
            let Some(path) = tab.path.as_ref() else {
                continue;
            };
            let live = i == self.active_tab;
            // 前台标签的状态在 PdfApp 自己的字段里；后台的在 tab.state 里
            let (page, zoom, scroll_y, offset, rotation) = if live {
                (
                    self.page_index,
                    self.scale,
                    self.scroll_y,
                    (self.offset.x, self.offset.y),
                    self.rotation,
                )
            } else if let Some(d) = tab.state.as_ref() {
                (
                    d.page_index,
                    d.scale,
                    d.scroll_y,
                    (d.offset.x, d.offset.y),
                    d.rotation,
                )
            } else {
                (0, 0.0, 0.0, (0.0, 0.0), 0)
            };
            // tab 的索引和 tabs 数组可能因为"没路径的标签"而不一致，按实际收进来的算
            let _ = i;
            tabs.push(session::SessionTab {
                path: path.display().to_string(),
                page,
                zoom,
                scroll_y,
                offset,
                rotation: rotation as i16,
            });
        }
        let active = self
            .tabs
            .iter()
            .take(self.active_tab.saturating_add(1))
            .filter(|t| t.path.is_some())
            .count()
            .saturating_sub(1);
        session::Session {
            clean: false,
            tabs,
            active,
        }
    }

    /// 每帧调用：状态变了才写盘，且最多 2 秒写一次（写盘是 IO）。
    pub(crate) fn save_session_throttled(&mut self, force: bool) {
        let due = self
            .session_at
            .map(|t| t.elapsed().as_millis() >= 2000)
            .unwrap_or(true);
        if !due && !force {
            return;
        }
        let snap = self.session_snapshot();
        let Ok(json) = serde_json::to_string(&snap) else {
            return;
        };
        if self.session_json.as_deref() == Some(json.as_str()) {
            return;
        }
        if session::save(&snap).is_ok() {
            self.session_json = Some(json);
            self.session_at = Some(std::time::Instant::now());
        }
    }

    /// 正常退出：把会话标成干净的（下次启动就不提示"上次异常退出"）。
    pub(crate) fn mark_clean_exit(&mut self) {
        let mut snap = self.session_snapshot();
        snap.clean = true;
        let _ = session::save(&snap);
    }

    /// 开一页并把页码/缩放/滚动/旋转摆到上次的样子。
    pub(crate) fn restore_tab(&mut self, t: &session::SessionTab, ctx: &egui::Context, first: bool) {
        let path = std::path::PathBuf::from(&t.path);
        if first {
            self.open_initial(&path, ctx);
        } else {
            self.open_in_tab(&path, ctx);
        }
        // 打开失败（文件损坏/需要密码）时 page_count 还是 0，别硬套
        if self.doc.is_none() || self.page_count == 0 {
            return;
        }
        if t.zoom > 0.01 {
            self.scale = t.zoom.clamp(0.05, 40.0);
        }
        self.page_index = t.page.min(self.page_count.saturating_sub(1));
        self.scroll_y = t.scroll_y.max(0.0);
        self.offset = egui::vec2(t.offset.0, t.offset.1);
        self.rotation = match t.rotation {
            90 => 90,
            180 => 180,
            270 => 270,
            _ => 0,
        };
        self.request_render();
    }

    /// 启动时：上次没正常退出就把标签页带回来。
    pub(crate) fn restore_session(&mut self, ctx: &egui::Context) {
        let Some(sess) = session::recoverable() else {
            return;
        };
        let n = sess.tabs.len();
        for (i, t) in sess.tabs.iter().enumerate() {
            self.restore_tab(t, ctx, i == 0);
        }
        let active = sess.active.min(self.tabs.len().saturating_sub(1));
        if active != self.active_tab && !self.tabs.is_empty() {
            self.switch_tab(active);
        }
        self.toast(format!("上次没有正常退出，已恢复 {n} 个标签页"));
    }

    /// 在 `pt` 处落一个图库符号（默认放置框 48pt 见方）。
    pub(crate) fn place_symbol(&mut self, id: &str, page: usize, pt: Pt) {
        let size = 48.0f32;
        self.begin_edit();
        let shape = Shape::Symbol {
            id: id.to_string(),
            a: Pt::new(pt.x - size * 0.5, pt.y - size * 0.5),
            b: Pt::new(pt.x + size * 0.5, pt.y + size * 0.5),
        };
        let style = self.annot.style.clone();
        let new_id = self.annot.add(page, shape, style);
        self.annot.select_only(new_id);
        self.annot.sub = SubSel::None;
        self.pending_symbol = None;
        self.drag_symbol = None;
        self.annot.tool = Tool::Select;
        self.toast("已放置符号（拖手柄调大小，属性面板可换符号/改文字）");
    }

    /// 打开「存进图库」：把选中的标注（多选也行）抽成一个符号。
    pub(crate) fn begin_capture_symbol(&mut self) {
        let ids = self.annot.selected_ids();
        if ids.is_empty() {
            self.toast("先选中要存成符号的图形（可多选）");
            return;
        }
        let n = self.symbols.len() + 1;
        let name = ids
            .iter()
            .filter_map(|id| self.annot.get(*id))
            .find_map(|a| {
                a.shape
                    .text()
                    .filter(|t| !t.trim().is_empty())
                    .map(|t| t.trim().to_string())
            })
            .unwrap_or_else(|| format!("符号 {n}"));
        let id = format!("user-{}", new_symbol_slug(&name, &self.symbols));
        self.capture_symbol = Some(CaptureSymbolDialog {
            id,
            name,
            category: kurisupdf::symbols::SymbolCategory::Other,
        });
    }

    /// 把弹窗里确认的符号真的存进图库（程序目录的 symbols/）。
    pub(crate) fn commit_capture_symbol(&mut self) {
        let Some(dlg) = self.capture_symbol.take() else {
            return;
        };
        let ids = self.annot.selected_ids();
        let items: Vec<&kurisupdf::annotations::Annotation> =
            ids.iter().filter_map(|id| self.annot.get(*id)).collect();
        if items.is_empty() {
            self.toast("选中的图形已经不在了");
            return;
        }
        let id = if dlg.id.trim().is_empty() {
            format!("user-{}", new_symbol_slug(&dlg.name, &self.symbols))
        } else {
            match kurisupdf::symbols::sanitize_id(&dlg.id) {
                Ok(s) => s.to_string(),
                Err(e) => {
                    self.toast(e);
                    return;
                }
            }
        };
        let name = if dlg.name.trim().is_empty() {
            id.clone()
        } else {
            dlg.name.trim().to_string()
        };
        let (def, skipped) = kurisupdf::symbols::SymbolDef::from_annotations(
            &items,
            id.clone(),
            name,
            dlg.category,
        );
        if def.paths.is_empty() && def.texts.is_empty() {
            self.toast("这些图形抽不出符号（测量/尺寸/图片不能进图库）");
            return;
        }
        // 存到程序目录的 symbols/：绿色版跟着 exe 走，换机器拷走就还在
        let dir = kurisupdf::symbols::SymbolLibrary::dir_near_exe()
            .unwrap_or_else(|| std::path::PathBuf::from("symbols"));
        match def.save_to_dir(&dir) {
            Ok(path) => {
                let added = self.symbols.add(def);
                if added {
                    self.symbols.record_source(&id, path);
                }
                self.pending_symbol = Some(id.clone());
                self.show_symbols = true;
                self.toast(if added {
                    format!("已存进图库：{id}{}（点画布即可放置）", if skipped > 0 {
                        format!("，跳过 {skipped} 个不适合的图形")
                    } else {
                        String::new()
                    })
                } else {
                    format!("这个 id 已经有符号了，换一个名字")
                });
            }
            Err(e) => self.toast(e),
        }
    }

    /// 把当前搜索词投给后台线程（空词直接清空结果）。
    pub(crate) fn search_submit(&mut self, ctx: &egui::Context) {
        let query = self.search.query.trim().to_string();
        if query.is_empty() {
            self.search.clear();
            self.search.pending = false;
            self.search.trigger_search = false;
            return;
        }
        self.search.mark_issued(&query);
        let tag = self.search.last_tag();
        let gen = self.doc_gen;
        let ci = true; // 大小写不敏感：图纸编号、图名经常大小写混着写
        let doc = self.doc.clone();
        self.search_service.run(doc, gen, query, ci, tag);
        ctx.request_repaint();
    }

    /// 收后台搜索结果（过期代次/过期搜索词自动丢）。
    pub(crate) fn poll_search(&mut self, ctx: &egui::Context) {
        while let Some(reply) = self.search_service.poll() {
            if reply.gen != self.doc_gen {
                continue;
            }
            let ms = self
                .search
                .issued_at
                .map(|t| t.elapsed().as_millis())
                .unwrap_or(0);
            self.search.apply_reply(&reply);
            self.search.trigger_search = false;
            if !reply.hits.is_empty() {
                self.show_search_results = true;
            }
            if std::env::var("KURISU_TIMING").is_ok() {
                eprintln!("SEARCH 「{}」{}ms，命中 {} 处", reply.query, ms, reply.hits.len());
            }
            ctx.request_repaint();
        }
    }

    /// 开始「按参考点缩放」：先要求点基点，再点两个参考点。
    pub(crate) fn begin_scale_ref(&mut self, id: u64) {
        let Some(a) = self.annot.get(id) else { return };
        if !matches!(a.shape, Shape::Image { .. }) {
            self.toast("只有插入的图片能按参考点缩放");
            return;
        }
        self.annot.select_only(id);
        self.annot.tool = Tool::Select;
        self.annot.draft = None;
        let pick = ScaleRefPick {
            id,
            base: None,
            p1: None,
        };
        let hint = pick.hint();
        self.scale_ref = Some(pick);
        self.toast(hint);
    }

    /// 取点：基点 → 参考点 1 → 参考点 2，第三下落定时立即缩放。
    pub(crate) fn scale_ref_click(&mut self, page: usize, pt: Pt) {
        let Some(mut pick) = self.scale_ref.clone() else {
            return;
        };
        let Some(a) = self.annot.get(pick.id) else {
            self.scale_ref = None;
            return;
        };
        // 跨页取点没有几何意义（图片只属于一页）
        if a.page != page {
            self.toast("三下都要点在同一页上");
            return;
        }
        if pick.base.is_none() {
            pick.base = Some(pt);
            let hint = pick.hint();
            self.scale_ref = Some(pick);
            self.toast(hint);
        } else if pick.p1.is_none() {
            pick.p1 = Some(pt);
            let hint = pick.hint();
            self.scale_ref = Some(pick);
            self.toast(hint);
        } else {
            let (base, p1) = (pick.base.unwrap_or(pt), pick.p1.unwrap_or(pt));
            self.scale_ref = None;
            self.apply_scale_ref(pick.id, base, p1, pt);
        }
    }

    /// 缩放：绕基点把图片放大/缩小，使**宽度**等于参考点 1→2 的距离。
    pub(crate) fn apply_scale_ref(&mut self, id: u64, base: Pt, p1: Pt, p2: Pt) {
        let target = p1.dist(&p2);
        let Some(a) = self.annot.get(id) else { return };
        let (w, h) = match &a.shape {
            Shape::Image { a: c0, b: c1, .. } => (
                (c1.x - c0.x).abs(),
                (c1.y - c0.y).abs(),
            ),
            _ => return,
        };
        if w < 0.5 || h < 0.5 {
            self.toast("这张图片的放置框太小，先拖大一点再缩放");
            return;
        }
        if target < 0.5 {
            self.toast("两个参考点重合了，再点一次");
            return;
        }
        let s = (target / w).clamp(0.01, 100.0);
        let scaled = |p: &Pt| Pt::new(base.x + (p.x - base.x) * s, base.y + (p.y - base.y) * s);
        self.annot.push_undo();
        let Some(item) = self.annot.get_mut(id) else { return };
        if let Shape::Image { a: c0, b: c1, .. } = &mut item.shape {
            *c0 = scaled(c0);
            *c1 = scaled(c1);
        }
        let (nw, nh) = (w * s, h * s);
        self.annot.select_only(id);
        self.toast(format!(
            "已按参考点缩放 {s:.3}×（宽 {w:.1} → {nw:.1} pt，高 {nh:.1} pt）"
        ));
    }


    /// 把选中的图库符号展开成可逐个编辑的折线/多边形/文字标注（分解）。
    pub(crate) fn explode_selected_symbol(&mut self) {
        let ids = self.annot.selected_ids();
        let mut jobs = Vec::new();
        for id in ids {
            let Some(a) = self.annot.get(id) else { continue };
            if let Shape::Symbol { id: sid, a: p, b: q } = &a.shape {
                jobs.push((id, a.page, sid.clone(), *p, *q, a.rot, a.style.clone(), a.symbol_texts.clone()));
            }
        }
        if jobs.is_empty() {
            self.toast("先选中图库符号再分解");
            return;
        }
        self.begin_edit();
        let mut made = 0usize;
        for (aid, page, sid, p, q, rot, style, overrides) in jobs {
            let Some(def) = self.symbols.get(&sid).cloned() else { continue };
            self.annot.items.retain(|x| x.id != aid);
            for (pts, closed, _filled) in def.place(p, q, rot) {
                if pts.len() < 2 {
                    continue;
                }
                let shape = if closed {
                    Shape::Polygon {
                        points: pts.clone(),
                        bulges: vec![0.0; pts.len()],
                    }
                } else {
                    Shape::Polyline {
                        points: pts.clone(),
                        bulges: vec![0.0; pts.len()],
                        start_anchor: kurisupdf::annotations::AnchorStyle::None,
                        end_anchor: kurisupdf::annotations::AnchorStyle::None,
                    }
                };
                self.annot.add(page, shape, style.clone());
                made += 1;
            }
            for (i, (pos, text, size)) in def.place_texts(p, q, rot).into_iter().enumerate() {
                let shown = overrides
                    .get(i)
                    .filter(|t| !t.is_empty())
                    .cloned()
                    .unwrap_or(text);
                if shown.is_empty() {
                    continue;
                }
                let mut st = style.clone();
                st.font_size = size.max(1.0);
                st.text_frame = false;
                self.annot.add(page, Shape::Text { pos, text: shown }, st);
                made += 1;
            }
        }
        self.annot.touch();
        self.toast(format!("已分解为 {made} 个可编辑标注"));
    }

}
