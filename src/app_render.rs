//! 渲染请求与结果收集：单页/连续请求、区域图/放大镜缓存、流式横条收集、纹理淘汰。

use crate::{
    cache_pixel_budget, gray_in_place, layout, locate_pdfium, max_render_pixels,
    region_cache_enabled, region_log, strips_cover, unrot_in_page, LoupeTex, PageTex, PdfApp,
    RegionTex, FAST_PREVIEW_W, MAX_REGION_PIXELS, MAX_RENDER_W, PAGE_GAP, REUSE_RATIO,
};
use eframe::egui;
use kurisupdf::annotations::{BlendMode, Shape};
use kurisupdf::pdfguard;
use kurisupdf::pdfffi::Region;
use kurisupdf::render;

impl PdfApp {
    /// 用户点了"这一页渲不出来"那块提示：清掉退避和失败标记，让下一帧重新请求。
    pub(crate) fn retry_page_render(&mut self, page: usize) {
        let view = self.active_view;
        self.render_failed.remove(&page);
        // 退避按 (页, 宽度) 记；点重试时清掉这一页所有宽度的退避与失败标记，否则缩放一档又撞上。
        self.render_retry_at.retain(|(p, _), _| *p != page);
        self.requested.remove(&(view, page));
        self.region_requested.remove(&(view, page));
        self.toast("重试渲染这一页…");
    }

    /// 这一页这个宽度是否在退避期内；没有退避会被顶掉→每帧重发→永远渲不完。
    pub(crate) fn render_backoff_active(&self, page: usize, width: i32) -> bool {
        self.render_retry_at
            .get(&(page, width))
            .map(|t| t.elapsed().as_millis() < 800)
            .unwrap_or(false)
    }

    pub(crate) fn request_single(&mut self) {
        let view = self.draw_view;
        let page = self.page_index;
        self.ensure_page_dims(page);
        let mut reqs: Vec<render::RenderReq> = Vec::new();

        // 深度放大：整页渲染会被像素上限压糊，改用独立线程只渲视口一块。
        self.region_request_if_needed(page, self.last_viewport);

        // 吸附/吸管发现当前页没有 CPU 像素：按已有宽度补渲一张（纹理不换）
        if let Some(want) = self.color_refill_cell.take() {
            self.color_refill = Some(want);
        }
        if self.color_refill == Some((view, page)) {
            let have = self.page_textures.get(&(view, page)).map(|t| t.width_px).unwrap_or(0);
            if have > 0 && self.requested.get(&(view, page)) != Some(&have) {
                self.requested.insert((view, page), have);
                reqs.push(render::RenderReq {
                    view,
                    page,
                    width_px: have,
                    gen: self.doc_gen,
                    region: None,
                });
            }
        }

        let need = self.page_width_px(page);
        let have = self.page_textures.get(&(view, page)).map(|t| t.width_px).unwrap_or(0);
        // 深度放大时整页图只当占位底图（清晰度交给区域图）；正在缩放（250ms 内）不重渲整页，旧纹理先拉伸顶着，停下再补。
        let deep = self.deep_zoom(page);
        let satisfied = have > 0
            && (have as f32) >= need as f32 * REUSE_RATIO
            || (deep && have > 0);
        let zooming = self
            .zoom_at
            .map(|t| t.elapsed().as_millis() < 250)
            .unwrap_or(false);
        if !satisfied && !(zooming && have > 0) {
            let target = if have == 0 {
                self.first_render_width(need)
            } else {
                need
            };
            let backing_off = self.render_backoff_active(page, target);
            if self.requested.get(&(view, page)) != Some(&target) && !backing_off {
                self.requested.insert((view, page), target);
                reqs.push(render::RenderReq {
                    view,
                    page,
                    width_px: target,
                    gen: self.doc_gen,
                    region: None,
                });
            }
        }

        if !reqs.is_empty() {
            if region_log() {
                for r in &reqs {
                    eprintln!(
                        "REQ 页{} 宽{} gen={} (needed {} have {} deep {} scale {:.2})",
                        r.page + 1,
                        r.width_px,
                        r.gen,
                        need,
                        have,
                        deep,
                        self.scale
                    );
                }
            }
            self.renderer.request_batch(reqs);
        }
    }

    /// 连续模式：渲染所有与视口相交的页。
    pub(crate) fn request_continuous(&mut self) {
        let avail = self.last_viewport;
        if !avail.is_positive() {
            return;
        }

        let preload = avail.height() * 0.5;
        let start = (self.scroll_y - preload).max(0.0);
        let span = avail.height() + preload * 2.0;
        let visible = layout::visible_pages(
            &self.page_dims,
            self.scale,
            PAGE_GAP,
            start,
            span,
        );

        let mut reqs = Vec::new();
        let view = self.draw_view;
        for page in visible {
            self.ensure_page_dims(page);
            self.region_request_if_needed(page, avail);
            let need = self.page_width_px(page);
            let have = self.page_textures.get(&(view, page)).map(|t| t.width_px).unwrap_or(0);
            // 深度放大时整页图只当占位底图，避免为 900% 整页渲十几 MP 占住渲染线程、拖慢其它页。
            if self.deep_zoom(page) && have > 0 {
                continue;
            }
            if have > 0 && (have as f32) >= need as f32 * REUSE_RATIO {
                continue;
            }
            let target = if have == 0 {
                self.first_render_width(need)
            } else {
                need
            };
            if self.requested.get(&(view, page)) == Some(&target) {
                continue;
            }
            self.requested.insert((view, page), target);
            reqs.push(render::RenderReq {
                view,
                page,
                width_px: target,
                gen: self.doc_gen,
                region: None,
            });
        }

        if !reqs.is_empty() {
            self.renderer.request_batch(reqs);
        }
    }

    /// 收区域图结果（区域渲染在独立线程，不排在整页渲染后面）。
    pub(crate) fn poll_region_results(&mut self, ctx: &egui::Context) {
        while let Some(result) = self.region_renderer.poll() {
            if result.gen != self.doc_gen {
                continue;
            }
            let Some(region) = result.region else { continue };
            let key = (result.view, result.page);
            // 只有「正是当前等的那一块」才算到货：迟到结果不能清新请求的未完成标记。
            let current = self.region_requested.get(&key).copied();
            let is_current = current == Some((region, result.width_px));
            let round_trip = self
                .region_sent_at
                .map(|t| t.elapsed().as_millis())
                .unwrap_or(0);
            if is_current {
                self.region_requested.remove(&key);
            }
            self.region_result_arrived(is_current, result.image.is_some(), round_trip);

            match result.image {
                // 区域渲染硬失败（打不开第二份文档、/Rotate 页面等）才退回整页；被顶掉 cancelled 不算失败。
                None => {
                    if !result.cancelled {
                        self.region_unavailable = true;
                        self.region_hard_fail = true;
                        if region_log() {
                            eprintln!("REGION 区域渲染返回失败，本次退回整页渲染");
                        }
                    }
                }
                Some(image) => {
                    if std::env::var("KURISU_TIMING").is_ok() {
                        eprintln!(
                            "[{:.2}s] TIMING 区域图 {}×{}（页面区域 {:.0},{:.0} {:.0}×{:.0}）往返 {}ms",
                            self.opened_at.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0),
                            result.width_px,
                            image.resolution()[1],
                            region.x,
                            region.y,
                            region.w,
                            region.h,
                            round_trip
                        );
                    }
                    if std::env::var("KURISU_REGION_DUMP").is_ok() {
                        let [dw, dh] = image.resolution();
                        let mut rgba = Vec::with_capacity(dw * dh * 4);
                        for px in image.pixels() {
                            rgba.extend_from_slice(&[px.r(), px.g(), px.b(), px.a()]);
                        }
                        let out = std::env::temp_dir().join("kurisu_region_dump.png");
                        let _ = image::save_buffer(
                            &out,
                            &rgba,
                            dw as u32,
                            dh as u32,
                            image::ColorType::Rgba8,
                        );
                        eprintln!("REGION_DUMP {}", out.display());
                    }
                    // 缓存存原图：底图灰显只是显示开关，不该污染缓存。
                    let raw = image.clone();
                    let view_page = self
                        .views
                        .get(result.view)
                        .map(|v| v.page_index)
                        .unwrap_or(self.page_index);
                    let keep_color = result.page == view_page;
                    let color = keep_color.then(|| std::sync::Arc::new(image.clone()));
                    let mut image = image;
                    if self.gray_base {
                        gray_in_place(&mut image);
                    }
                    let tex = ctx.load_texture(
                        format!("region-{}-{}", result.view, result.page),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    if keep_color {
                        for ((v, p), rt) in self.region_tex.iter_mut() {
                            if *v == result.view && *p != result.page {
                                rt.color = None;
                            }
                        }
                    }
                    self.region_tex.insert(
                        key,
                        RegionTex {
                            region,
                            width_px: result.width_px,
                            tex: tex.clone(),
                            color,
                        },
                    );
                    if region_cache_enabled() {
                    self.region_cache.insert(
                        result.page,
                        region,
                        result.width_px as f32 / region.w.max(1e-6),
                        raw,
                    );
                    }
                    if let Some(e) = self.region_cache.find(
                        result.page,
                        region,
                        result.width_px as f32 / region.w.max(1e-6) * 0.99,
                    ) {
                        e.tex = Some(tex);
                    }
                }
            }
        }
    }

    /// 缓存命中：把那张图贴成这一页的区域纹理（必要时才上传）。
    pub(crate) fn apply_region_cache_hit(&mut self, ctx: &egui::Context) {
        let Some((view, page, region)) = self.region_cache_hit.take() else {
            return;
        };
        let key = (view, page);
        let view_page = self
            .views
            .get(view)
            .map(|v| v.page_index)
            .unwrap_or(self.page_index);
        let need = self
            .visible_page_region(page, self.last_viewport)
            .map(|(r, w)| w as f32 / r.w.max(1e-6))
            .unwrap_or(1.0);
        let Some(hit) = self.region_cache.find(page, region, need) else {
            return;
        };
        let width_px = (hit.region.w * hit.px_per_pt).round() as i32;
        let color = (page == view_page).then(|| hit.image.clone());
        if let Some(tex) = hit.tex.clone() {
            self.region_tex.insert(
                key,
                RegionTex {
                    region: hit.region,
                    width_px,
                    tex,
                    color,
                },
            );
            if region_log() {
                eprintln!("REGION 页{} 命中缓存（{}×{}）", page + 1, width_px, hit.image.resolution()[1]);
            }
            return;
        }
        let mut img = (*hit.image).clone();
        let cached_region = hit.region;
        let cached_per_pt = hit.px_per_pt;
        if self.gray_base {
            gray_in_place(&mut img);
        }
        let tex = ctx.load_texture(
            format!("region-{view}-{page}-cache"),
            img,
            egui::TextureOptions::LINEAR,
        );
        if let Some(hit) = self
            .region_cache
            .find(page, cached_region, cached_per_pt * 0.99)
        {
            hit.tex = Some(tex.clone());
        }
        self.region_tex.insert(
            key,
            RegionTex {
                region: cached_region,
                width_px,
                tex,
                color,
            },
        );
        if region_log() {
            eprintln!(
                "REGION 页{} 命中缓存并上传纹理（{}×{}）",
                page + 1,
                width_px,
                (cached_region.h * cached_per_pt).round() as i32
            );
        }
    }

    /// 放大镜要的小块高清图：独立线程+独立文档句柄，避免与视口区域图互相顶掉。
    pub(crate) fn request_loupe(&mut self) {
        let Some((page, want, need_px)) = self.loupe_want.take() else {
            // 这一帧没要：连续 2 秒都不要，就把线程里的文档句柄放掉（省一份文件缓存）
            if self.loupe_wanted() {
                self.loupe_idle_since = None;
                return;
            }
            let now = std::time::Instant::now();
            let idle = self.loupe_idle_since.get_or_insert(now);
            if now.duration_since(*idle).as_secs_f32() > 2.0 {
                if self.loupe_tex.is_some() || self.loupe_requested.is_some() {
                    self.loupe_renderer.release_source();
                    self.loupe_requested = None;
                    self.loupe_tex = None;
                }
                self.loupe_idle_since = Some(now);
            }
            return;
        };
        self.loupe_idle_since = None;
        let Some((w_pts, h_pts)) = self.page_dims.get(page).copied() else {
            return;
        };
        // 要的区域外扩一圈：指针小范围移动不用重渲（一块图能顶住十几像素的挪动）
        let pad = want.w.max(want.h) * 0.3;
        let Some(tile) = Region {
            x: want.x - pad,
            y: want.y - pad,
            w: want.w + pad * 2.0,
            h: want.h + pad * 2.0,
        }
        .clamp_to(w_pts, h_pts)
        else {
            return;
        };
        // 像素密度要和要的区域一致（宽出来多少，宽度就按比例给）
        let out_w = (need_px as f32 * tile.w / want.w.max(1e-6)).round() as i32;
        if let Some(lt) = &self.loupe_tex {
            if lt.page == page
                && lt.gen == self.doc_gen
                && lt.region.covers(&tile, 0.5)
                && lt.width_px >= out_w
            {
                return;
            }
        }
        if self.loupe_requested == Some((page, tile, out_w)) {
            return;
        }
        self.loupe_requested = Some((page, tile, out_w));
        self.loupe_renderer.request(vec![render::RenderReq {
            view: self.active_view,
            page,
            width_px: out_w,
            gen: self.doc_gen,
            region: Some(tile),
        }]);
    }

    pub(crate) fn poll_loupe_results(&mut self, ctx: &egui::Context) {
        while let Some(result) = self.loupe_renderer.poll() {
            if result.gen != self.doc_gen {
                continue;
            }
            let Some(region) = result.region else { continue };
            if self.loupe_requested == Some((result.page, region, result.width_px)) {
                self.loupe_requested = None;
            }
            let Some(image) = result.image else { continue };
            if std::env::var("KURISU_LOUPE_DUMP").is_ok() {
                let [dw, dh] = image.resolution();
                let mut rgba = Vec::with_capacity(dw * dh * 4);
                for px in image.pixels() {
                    rgba.extend_from_slice(&[px.r(), px.g(), px.b(), px.a()]);
                }
                let out = std::env::temp_dir().join("kurisu_loupe_dump.png");
                let _ = image::save_buffer(
                    &out,
                    &rgba,
                    dw as u32,
                    dh as u32,
                    image::ColorType::Rgba8,
                );
                eprintln!("LOUPE_DUMP {} {}x{}", out.display(), dw, dh);
            }
            let tex = ctx.load_texture(
                "loupe",
                image,
                egui::TextureOptions::LINEAR
                    .with_mipmap_mode(Some(egui::TextureFilter::Linear)),
            );
            self.loupe_tex = Some(LoupeTex {
                page: result.page,
                gen: result.gen,
                region,
                width_px: result.width_px,
                tex,
            });
        }
    }

    pub(crate) fn collect_render(&mut self, ctx: &egui::Context) {
        self.draw_view = self.active_view;
        self.apply_region_cache_hit(ctx);
        // 兜底：深度放大且曾因慢放弃区域图时每 2 秒重试，避免永久糊。
        if self.region_unavailable && !self.region_hard_fail && self.doc_path.is_some() {
            let due = self
                .region_retry_at
                .map(|t| t.elapsed().as_secs_f32() > 2.0)
                .unwrap_or(true);
            if due {
                self.region_retry_at = Some(std::time::Instant::now());
                self.retry_region_after_slow();
                self.request_render();
            }
        }
        // 区域图超时未到：重新发请求；不能一超时就永久关掉区域渲染（连续缩放时请求常被顶掉，曾因此永久不重绘）。
        if let Some(t) = self.region_sent_at {
            if t.elapsed().as_secs_f32() > self.region_wait_s && !self.region_requested.is_empty() {
                self.region_wait_timeout();
            }
        }
        // 还有渲染线程在跑时保持重绘刷新（转圈/清晰化提示才会动）。
        let rendering = self.renderer.is_busy()
            || self.region_renderer.is_busy()
            || self.loupe_renderer.is_busy();
        pdfguard::set_foreground(rendering);
        if !self.requested.is_empty()
            || !self.region_requested.is_empty()
            || self.loupe_requested.is_some()
            || rendering
        {
            ctx.request_repaint();
        }
        self.poll_loupe_results(ctx);
        self.request_loupe();
        self.poll_region_results(ctx);
        while let Some(result) = self.renderer.poll() {
            if result.gen != self.doc_gen {
                continue;
            }
            let view = result.view;
            let key = (view, result.page);
            if let Some(prog) = result.progress {
                if let Some(strip) = result.image {
                    self.apply_page_strip(
                        ctx,
                        result.view,
                        result.page,
                        result.width_px,
                        prog.y,
                        prog.total_h,
                        strip,
                    );
                }
                continue;
            }
            // 被新批次顶掉的请求：只清掉它自己那个宽度的在途标记。
            // 不能无条件清（否则同页新宽度的标记会被旧结果误删），也不能不清：
            // 否则被顶掉的旧页会永远留在 requested 里，之后点它缩略图都以为在渲染、
            // 连缩略图也会因为 pending_pages 含它而永远排不上（插入空白页后首页打不开的根因）。
            if result.cancelled {
                self.handle_render_cancelled(key, result.width_px);
                if region_log() {
                    eprintln!("RES 页{} 宽{} 被顶掉（清掉对应在途标记）", result.page + 1, result.width_px);
                }
                continue;
            }
            // 宽度校验：等于当前需要→采用；小于→作预览图并随后补全；大于→过期丢弃。
            let expected = self.page_width_px_in(view, result.page);
            let is_preview = result.width_px < expected;
            if result.width_px > expected {
                self.requested.remove(&key);
                self.streaming_page.remove(&key);
                continue;
            }
            if self.color_refill == Some(key) {
                self.color_refill = None;
                self.requested.remove(&key);
                if let Some(image) = result.image {
                    let had = self.page_textures.get(&key).map(|t| t.width_px).unwrap_or(0);
                    if had == result.width_px {
                        if let Some(t) = self.page_textures.get_mut(&key) {
                            t.color = Some(std::sync::Arc::new(image));
                        }
                        continue;
                    }
                    let color = std::sync::Arc::new(image.clone());
                    let mut image = image;
                    if self.gray_base {
                        gray_in_place(&mut image);
                    }
                    let tex = ctx.load_texture(
                        format!("page-{}-{}", view, result.page),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    let h_px = self.page_height_px_in(view, result.page).round() as i32;
                    self.page_textures.insert(
                        key,
                        PageTex::single(tex, result.width_px, h_px, Some(color)),
                    );
                    continue;
                }
            }
            let had = self.page_textures.get(&key).map(|t| t.width_px).unwrap_or(0);
            if had > result.width_px {
                self.requested.remove(&key);
                continue;
            }

            // 真失败才清在途标记并记退避时间，否则会每帧重发把整页渲染永远顶掉。
            if result.image.is_none() && !result.streamed {
                self.streaming_page.remove(&key);
                // 失败要在界面上看得见，否则只清标记重试时用户看到一片空白。
                self.render_failed.insert(result.page);
                self.render_retry_at
                    .insert((result.page, result.width_px), std::time::Instant::now());
                if region_log() {
                    eprintln!(
                        "RES 页{} 宽{} 渲染失败，退避 800ms 再试",
                        result.page + 1,
                        result.width_px
                    );
                }
            }
            self.requested.remove(&key);

            if result.streamed {
                let done = self.streaming_page.remove(&key);
                let ready = done.and_then(|mut st| {
                    if st.width_px != result.width_px || !strips_cover(&st.strips, st.height_px) {
                        return None;
                    }
                    if result.page != self.view_page_index(view) {
                        st.color = None;
                    } else if let Some(c) = &st.color {
                        let full = c.width() == st.width_px as usize
                            && c.height() == st.height_px as usize;
                        if !full {
                            st.color = None;
                        }
                    }
                    Some(st)
                });
                if let Some(st) = ready {
                    self.render_failed.remove(&result.page);
                    if let Some(c) = &st.color {
                        self.sidebar.provide_thumb(ctx, result.page, c);
                    }
                    self.page_textures.insert(key, st);
                    self.after_page_texture_ready(
                        ctx,
                        view,
                        result.page,
                        result.width_px,
                        is_preview,
                        expected,
                    );
                } else {
                    // 理论上不该发生（横条没收全就报成功）：当失败处理，允许重试
                    self.render_failed.insert(result.page);
                    self.render_retry_at
                        .insert((result.page, result.width_px), std::time::Instant::now());
                }
            } else if let Some(image) = result.image {
                self.render_failed.remove(&result.page);
                // 已有整页图：侧栏缩略图直接缩它，避免重复 PDFium 渲染拖慢翻页。
                self.sidebar.provide_thumb(ctx, result.page, &image);
                let color = (result.page == self.view_page_index(view)).then(|| std::sync::Arc::new(image.clone()));
                let mut tex_img = image;
                if self.gray_base {
                    gray_in_place(&mut tex_img);
                }
                let tex = ctx.load_texture(
                    format!("page-{}-{}", view, result.page),
                    tex_img,
                    egui::TextureOptions::LINEAR,
                );
                let h_px = self.page_height_px_in(view, result.page).round() as i32;
                self.streaming_page.remove(&key);
                self.page_textures.insert(
                    key,
                    PageTex::single(tex, result.width_px, h_px, color),
                );
                self.after_page_texture_ready(
                    ctx,
                    view,
                    result.page,
                    result.width_px,
                    is_preview,
                    expected,
                );
            }
        }
    }

    /// 收到一条流式横条：上传成独立纹理，放进暂存区；当前页同时保留一份 CPU 像素。
    pub(crate) fn apply_page_strip(
        &mut self,
        ctx: &egui::Context,
        view: usize,
        page: usize,
        width_px: i32,
        y: i32,
        total_h: i32,
        mut img: egui::ColorImage,
    ) {
        if y < 0 || total_h <= 0 || width_px <= 0 {
            return;
        }
        let h = img.resolution()[1] as i32;
        if img.resolution()[0] != width_px as usize || y + h > total_h {
            return;
        }
        let key = (view, page);
        let wanted = self.requested.get(&key).copied() == Some(width_px)
            || self.page_textures.get(&key).map(|t| t.width_px) == Some(width_px);
        if !wanted {
            return;
        }
        let stale = self
            .streaming_page
            .get(&key)
            .map(|t| t.width_px != width_px || t.height_px != total_h)
            .unwrap_or(false);
        if stale {
            self.streaming_page.remove(&key);
        }
        let need_color = page == self.view_page_index(view);
        let entry = self.streaming_page.entry(key).or_insert_with(|| PageTex {
            width_px,
            height_px: total_h,
            strips: Vec::new(),
            color: None,
        });
        if need_color {
            let fresh = entry
                .color
                .as_ref()
                .map(|c| c.width() != width_px as usize || c.height() != total_h as usize)
                .unwrap_or(true);
            if fresh {
                entry.color = Some(std::sync::Arc::new(egui::ColorImage::filled(
                    [width_px as usize, total_h as usize],
                    egui::Color32::WHITE,
                )));
            }
            if let Some(arc) = entry.color.as_mut() {
                let full = std::sync::Arc::make_mut(arc);
                let sw = width_px as usize;
                let dst_base = y as usize * sw;
                let n = img.pixels().len();
                if dst_base + n <= full.pixels().len() {
                    full.pixels_mut()[dst_base..dst_base + n].copy_from_slice(img.pixels());
                }
            }
        }
        if self.gray_base {
            gray_in_place(&mut img);
        }
        let tex = ctx.load_texture(
            format!("page-{}-{}-strip-{}", view, page, y),
            img,
            egui::TextureOptions::LINEAR,
        );
        entry.strips.retain(|s| s.y != y);
        entry.strips.push(crate::doc_state::StripTex { tex, y, h });
        entry.strips.sort_by_key(|s| s.y);
    }

    /// 整页纹理就绪后的收尾：预加载下一页、淘汰旧页、扫描自带标注、通知侧栏。
    pub(crate) fn after_page_texture_ready(
        &mut self,
        ctx: &egui::Context,
        view: usize,
        page: usize,
        width_px: i32,
        is_preview: bool,
        expected: i32,
    ) {
        let vpage = self.view_page_index(view);
        if page == vpage {
            self.color_refill = None;
            // 预加载下一页：看完这页多半往下翻，避免当场等一页渲染。
            let next = page + 1;
            let next_key = (view, next);
            if next < self.page_count
                && !self.page_textures.contains_key(&next_key)
                && !self.requested.contains_key(&next_key)
            {
                let target = self.page_width_px_in(view, next);
                self.requested.insert(next_key, target);
                self.renderer.request_batch(vec![render::RenderReq {
                    view,
                    page: next,
                    width_px: target,
                    gen: self.doc_gen,
                    region: None,
                }]);
            }
        }
        self.evict_page_textures();
        // 这一页真的画出来了：补读它的 PDF 自带标注（懒加载）
        self.scan_pdf_annots(page, ctx);
        let mut pending: Vec<usize> = self.requested.keys().map(|(_, p)| *p).collect();
        pending.push(vpage);
        if vpage + 1 < self.page_count {
            pending.push(vpage + 1);
        }
        self.sidebar.set_pending_pages(pending);
        self.sidebar.begin_thumbs();
        if std::env::var("KURISU_TIMING").is_ok() && page == 0 {
            eprintln!(
                "TIMING 首页出图 {}ms（宽度 {}，{}）",
                self.opened_at.map(|t| t.elapsed().as_millis()).unwrap_or(0),
                width_px,
                if is_preview { "预览" } else { "全清" }
            );
        }
        if is_preview
            && !self.deep_zoom_in(view, page)
            && (width_px as f32) < expected as f32 * REUSE_RATIO
        {
            self.requested.insert((view, page), expected);
            self.renderer.request_batch(vec![render::RenderReq {
                view,
                page,
                width_px: expected,
                gen: self.doc_gen,
                region: None,
            }]);
        }
        let _ = ctx;
    }

    /// 页面位图总和超预算时，删掉离当前页最远、又不在屏幕上的那些。
    pub(crate) fn evict_page_textures(&mut self) {
        let pixels = |t: &PageTex| -> f32 {
            (t.width_px.max(1) as f32) * (t.height_px.max(1) as f32)
        };
        let budget = cache_pixel_budget();
        let mut total: f32 = self.page_textures.values().map(pixels).sum();
        if total <= budget {
            return;
        }
        let visible: std::collections::HashSet<usize> = if self.continuous_mode {
            let avail = self.last_viewport;
            if avail.is_positive() {
                layout::visible_pages(
                    &self.page_dims,
                    self.scale,
                    PAGE_GAP,
                    self.scroll_y,
                    avail.height(),
                )
                .into_iter()
                .collect()
            } else {
                [self.page_index].into_iter().collect()
            }
        } else {
            [self.page_index].into_iter().collect()
        };
        let mut cands: Vec<(usize, usize)> = self
            .page_textures
            .keys()
            .copied()
            .filter(|(_, p)| !visible.contains(p))
            .collect();
        cands.sort_by_key(|(_, p)| p.abs_diff(self.view_page_index(self.active_view)));
        cands.reverse();
        for p in cands {
            if total <= budget {
                break;
            }
            if let Some(t) = self.page_textures.remove(&p) {
                total -= pixels(&t);
            }
        }
    }

    /// 某视口当前的页号（views 越界时退回活动视口）。
    pub(crate) fn view_page_index(&self, view: usize) -> usize {
        // 正在绘制的视口/活动视口：字段就是它的权威值（双写未落盘前 views 可能滞后）
        if view == self.draw_view || view == self.active_view {
            return self.page_index;
        }
        self.views.get(view).map(|v| v.page_index).unwrap_or(self.page_index)
    }

    fn page_width_px_with(&self, page: usize, scale: f32, viewport_w: f32) -> i32 {
        let (w_pts, h_pts) = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
        let want = w_pts * scale;
        let aspect = if w_pts > 0.0 { h_pts / w_pts } else { 1.0 };
        let by_pixels = if aspect > 0.0 {
            (max_render_pixels() / aspect).sqrt()
        } else {
            MAX_RENDER_W as f32
        };
        let by_screen = (viewport_w.max(320.0) * 2.0).max(1600.0);
        want.min(MAX_RENDER_W as f32)
            .min(by_pixels)
            .min(by_screen)
            .max(1.0)
            .round() as i32
    }

    /// 指定视口下某页应有的渲染像素宽度（结果回流时按请求视口校验）。
    pub(crate) fn page_width_px_in(&self, view: usize, page: usize) -> i32 {
        if view == self.active_view {
            return self.page_width_px(page);
        }
        let scale = self.views.get(view).map(|v| v.scale).unwrap_or(self.scale);
        let vw = self
            .views
            .get(view)
            .map(|v| v.last_viewport.width())
            .unwrap_or(self.last_viewport.width());
        self.page_width_px_with(page, scale, vw)
    }

    pub(crate) fn page_height_px_in(&self, view: usize, page: usize) -> f32 {
        let (w_pts, h_pts) = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
        if w_pts <= 0.0 {
            let scale = self.views.get(view).map(|v| v.scale).unwrap_or(self.scale);
            return h_pts * scale;
        }
        self.page_width_px_in(view, page) as f32 * h_pts / w_pts
    }


    pub(crate) fn first_render_width(&self, need: i32) -> i32 {
        // 还没跑过一帧（视口未知）：直接按需要宽度画，猜错会先糊一张再重渲。
        if self.last_viewport.width() < 64.0 {
            return need;
        }
        let viewport_px = (self.last_viewport.width().max(320.0)) as i32;
        if need <= (viewport_px as f32 * 1.15) as i32 {
            need
        } else {
            need.min(viewport_px.max(FAST_PREVIEW_W))
        }
    }

    /// 某页**渲染纹理**的像素宽度（未旋转；渲染请求与纹理校验都用它）。
    pub(crate) fn page_width_px(&self, page: usize) -> i32 {
        self.page_width_px_with(page, self.scale, self.last_viewport.width())
    }

    /// 旋转后的页面尺寸（PDF 点）。90/270 时宽高互换，布局算法不用改。
    pub(crate) fn view_dims(&self, page: usize) -> (f32, f32) {
        let (w, h) = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
        if self.rotation % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    pub(crate) fn view_size_px(&self, page: usize) -> egui::Vec2 {
        let (w, h) = self.view_dims(page);
        egui::vec2(w * self.scale, h * self.scale)
    }

    pub(crate) fn page_screen_rect(&self, page: usize, avail: egui::Rect) -> Option<egui::Rect> {
        if page >= self.page_dims.len() {
            return None;
        }
        let size = self.view_size_px(page);
        let (w, h) = (size.x, size.y);
        let origin = if self.continuous_mode {
            let tops = self.page_tops();
            let top = *tops.get(page)?;
            egui::pos2(
                avail.center().x - w * 0.5 + self.offset.x,
                avail.top() - self.scroll_y + top,
            )
        } else {
            if page != self.page_index {
                return None;
            }
            avail.min + self.offset
        };
        Some(egui::Rect::from_min_size(origin, egui::vec2(w, h)))
    }

    pub(crate) fn page_height_px(&self, page: usize) -> f32 {
        let (w_pts, h_pts) = self.page_dims.get(page).copied().unwrap_or((595.0, 842.0));
        if w_pts <= 0.0 {
            return h_pts * self.scale;
        }
        self.page_width_px(page) as f32 * h_pts / w_pts
    }

    /// 连续模式下每页顶部的 y 偏移（像素）；按文档代次/页尺寸修订/视图旋转/缩放缓存失效。
    pub(crate) fn page_tops(&self) -> std::rc::Rc<Vec<f32>> {
        let key = (self.doc_gen, self.dims_rev, self.rotation, self.scale.to_bits());
        if let Some((k, v)) = &*self.page_tops_cache.borrow() {
            if *k == key {
                return v.clone();
            }
        }
        let dims: Vec<(f32, f32)> = (0..self.page_dims.len())
            .map(|p| self.view_dims(p))
            .collect();
        let tops = std::rc::Rc::new(layout::page_tops(&dims, self.scale, PAGE_GAP));
        *self.page_tops_cache.borrow_mut() = Some((key, tops.clone()));
        tops
    }

    pub(crate) fn doc_height(&self) -> f32 {
        layout::doc_height(&self.page_dims, self.scale, PAGE_GAP)
    }

    pub(crate) fn set_scale(&mut self, scale: f32) {
        let new = scale.clamp(0.05, 32.0);
        if (new - self.scale).abs() < f32::EPSILON {
            return;
        }
        self.scale = new;
        self.zoom_at = Some(std::time::Instant::now());
        // 换缩放级别时重置「太慢」判断；只有硬失败才跨级别保持不试。
        self.retry_region_after_slow();
        // 不清旧纹理：新图未出前先拉伸旧图顶着，避免闪白屏。
        self.requested.clear();
        self.request_render();
    }

    pub(crate) fn goto_page(&mut self, index: usize) {
        // 换页了，指针旁边的候选列表就没意义了
        self.pick_list = None;
        self.pick_press = None;
        let index = index.min(self.page_count.saturating_sub(1));
        self.ensure_page_dims(index);
        self.page_index = index;
        self.offset = egui::Vec2::ZERO;
        self.retry_region_after_slow();
        if self.continuous_mode {
            let tops = self.page_tops();
            self.scroll_y = tops.get(index).copied().unwrap_or(0.0);
        } else {
            self.request_render();
        }
    }

    pub(crate) fn fit_width(&mut self, avail_width: f32) {
        let page = self.page_index.min(self.page_dims.len().saturating_sub(1));
        // 注意用"旋转后"的宽度，否则转 90° 后适应宽度会算错
        let w_pts = self.view_dims(page).0;
        if w_pts > 0.0 {
            self.set_scale(avail_width / w_pts);
        }
    }

    pub(crate) fn fit_page(&mut self, avail_width: f32, avail_height: f32) {
        let page = self.page_index.min(self.page_dims.len().saturating_sub(1));
        let (w_pts, h_pts) = self.view_dims(page);
        if w_pts <= 0.0 || h_pts <= 0.0 {
            return;
        }
        let s = (avail_width / w_pts).min(avail_height / h_pts);
        self.set_scale(s.max(0.05));
    }

    pub(crate) fn fit_height(&mut self, avail_height: f32) {
        let page = self.page_index.min(self.page_dims.len().saturating_sub(1));
        let h_pts = self.view_dims(page).1;
        if h_pts > 0.0 {
            self.set_scale(avail_height / h_pts);
        }
    }

    /// 顺时针旋转 90°，并把滚动位置夹回范围内。
    pub(crate) fn rotate_view(&mut self) {
        self.rotation = match self.rotation {
            0 => 90,
            90 => 180,
            180 => 270,
            _ => 0,
        };
        self.request_render();
        if self.continuous_mode {
            let h = self.last_viewport.height();
            self.clamp_scroll(h);
        }
        self.toast(format!("视图旋转 {}°", self.rotation));
    }

    pub(crate) fn zoom_at(&mut self, factor: f32, anchor: Option<egui::Pos2>, panel_min: egui::Pos2) {
        let old = self.scale;
        let new = (old * factor).clamp(0.05, 32.0);
        if (new - old).abs() < f32::EPSILON {
            return;
        }

        if self.continuous_mode {
            // 保持鼠标下方的文档位置不动
            if let Some(pos) = anchor {
                let doc_y = self.scroll_y + (pos.y - panel_min.y);
                self.scroll_y = doc_y * (new / old) - (pos.y - panel_min.y);
            }
        } else if let Some(pos) = anchor {
            let rel = pos - panel_min.to_vec2();
            let page_pt = (rel - self.offset) / old;
            self.offset = rel - page_pt * new;
        }

        self.scale = new;
        if region_log() {
            eprintln!("CLR requested (set_scale -> {new:.3})");
        }
        // 不清纹理：旧位图先拉伸顶着，等区域图新结果；避免滚动一格就清空导致久无清晰结果。
        self.requested.clear();
        self.request_render();
    }

    pub(crate) fn request_render(&mut self) {
        if self.doc.is_none() {
            return;
        }
        if self.continuous_mode {
            self.request_continuous();
        } else {
            self.request_single();
        }
    }

    /// 被新批次顶掉的整页请求收尾：只清掉它自己那个宽度的在途标记；
    /// 同页已经换了新宽度的标记不能误删。旧页若不清理会永远卡在 requested 里，
    /// 之后跳到它不再发渲染请求（插入空白页后原首页加载不出来的根因）。
    pub(crate) fn handle_render_cancelled(&mut self, key: (usize, usize), width_px: i32) {
        if self.requested.get(&key) == Some(&width_px) {
            self.requested.remove(&key);
        }
        self.streaming_page.remove(&key);
    }

    /// 收到区域结果：清卡住计数并按实测往返放宽等待阈值（大图纸 1~2 秒正常，固定 3 秒误判）；抽方法便于单测。
    pub(crate) fn region_result_arrived(&mut self, is_current: bool, has_image: bool, round_trip_ms: u128) {
        self.region_stall = 0;
        if is_current && has_image && round_trip_ms > 0 {
            self.region_rtt_ms = round_trip_ms as u32;
            self.region_wait_s = (3.0f32)
                .max(4.0 * round_trip_ms as f32 / 1000.0)
                .min(30.0);
        }
        self.region_sent_at = if self.region_requested.is_empty() {
            None
        } else {
            Some(std::time::Instant::now())
        };
    }

    /// 区域图超时：重发一次；连续几次无任何结果才判定走不通；抽方法便于单测。
    pub(crate) fn region_wait_timeout(&mut self) {
        self.region_stall += 1;
        self.region_requested.clear();
        self.region_sent_at = None;
        if region_log() {
            eprintln!(
                "REGION 超过 {:.1}s 没有结果（第 {} 次），重新发一次",
                self.region_wait_s, self.region_stall
            );
        }
        if self.region_stall >= 3 {
            self.region_unavailable = true;
            if region_log() {
                eprintln!("REGION 连续无结果，本次退回整页渲染（换缩放/翻页会重试）");
            }
        }
        self.requested.clear();
        self.request_render();
    }

    /// 允许曾因慢放弃的区域渲染重试；硬失败不在此列。
    pub(crate) fn retry_region_after_slow(&mut self) {
        if self.region_unavailable && !self.region_hard_fail {
            self.region_unavailable = false;
            self.region_stall = 0;
            self.region_sent_at = None;
        }
    }

    pub(crate) fn region_src(&self) -> Option<render::RegionSrc> {
        Some(render::RegionSrc {
            dll: locate_pdfium()?,
            pdf: self.view_pdf_path.clone()?,
            password: self.password.clone(),
        })
    }

    pub(crate) fn deep_zoom(&self, page: usize) -> bool {
        // 排障开关：KURISU_NO_REGION=1 时完全不走区域渲染（怀疑它有问题时用）
        if self.region_unavailable || std::env::var("KURISU_NO_REGION").is_ok() {
            // 区域渲染用不了（打不开/一直没结果）：当作普通放大，让整页图顶到上限
            return false;
        }
        let Some((w_pts, _)) = self.page_dims.get(page).copied() else {
            return false;
        };
        w_pts * self.scale > self.page_width_px(page) as f32 * 1.02
    }

    /// 指定视口下的深度放大判断（结果回流时用，不依赖活动视口字段）。
    pub(crate) fn deep_zoom_in(&self, view: usize, page: usize) -> bool {
        if self.region_unavailable || std::env::var("KURISU_NO_REGION").is_ok() {
            return false;
        }
        let Some((w_pts, _)) = self.page_dims.get(page).copied() else {
            return false;
        };
        let scale = self.views.get(view).map(|v| v.scale).unwrap_or(self.scale);
        w_pts * scale > self.page_width_px_in(view, page) as f32 * 1.02
    }

    /// 视口可见页面区域（点，左上原点未旋转页面坐标）+余量；深度放大靠区域图保证清晰。
    pub(crate) fn visible_page_region(&self, page: usize, avail: egui::Rect) -> Option<(Region, i32)> {
        let (w_pts, h_pts) = self.page_dims.get(page).copied()?;
        if w_pts <= 0.0 || h_pts <= 0.0 {
            return None;
        }
        let view = self.page_screen_rect(page, avail)?;
        if !view.is_positive() || !avail.is_positive() {
            return None;
        }
        let mut vis = view.intersect(avail);
        if !vis.is_positive() {
            return None;
        }
        // 留 45% 余量，小幅平移/拖动标注不用重渲；区域渲染便宜（缓存页面句柄），多渲一圈不亏。
        let grow = egui::vec2(vis.width() * 0.45, vis.height() * 0.45);
        vis = vis.expand2(grow).intersect(view);

        let mut lo = egui::pos2(f32::MAX, f32::MAX);
        let mut hi = egui::pos2(f32::MIN, f32::MIN);
        for c in [
            vis.left_top(),
            vis.right_top(),
            vis.right_bottom(),
            vis.left_bottom(),
        ] {
            let local = unrot_in_page(view.size(), self.rotation, (c - view.min).to_pos2());
            let u = (local.x / view.width()).clamp(0.0, 1.0);
            let v = (local.y / view.height()).clamp(0.0, 1.0);
            lo.x = lo.x.min(u);
            lo.y = lo.y.min(v);
            hi.x = hi.x.max(u);
            hi.y = hi.y.max(v);
        }
        let region = Region {
            x: lo.x * w_pts,
            y: lo.y * h_pts,
            w: (hi.x - lo.x) * w_pts,
            h: (hi.y - lo.y) * h_pts,
        }
        .clamp_to(w_pts, h_pts)?;

        // 输出宽度 = 这块区域在屏幕上的物理像素宽（乘 ppp，高 DPI 不糊），再按总像素上限收一下。
        let ppp = self.ppp.max(1.0);
        let screen_w = region.w * view.width() / w_pts * ppp;
        let screen_h = region.h * view.height() / h_pts * ppp;
        let mut out_w = screen_w.round().max(16.0);
        let budget = (MAX_REGION_PIXELS / (screen_h.max(1.0) / screen_w.max(1.0))).sqrt();
        out_w = out_w.min(budget).min(8192.0);
        Some((region, out_w as i32))
    }

    /// 深度放大时生成区域图请求（不需要则 None）；必须和整页请求同批发送，否则会被后发批次顶掉。
    pub(crate) fn region_request_if_needed(
        &mut self,
        page: usize,
        avail: egui::Rect,
    ) -> Option<render::RenderReq> {
        let view = self.draw_view;
        let key = (view, page);
        let Some((w_pts, _)) = self.page_dims.get(page).copied() else {
            return None;
        };
        let want = w_pts * self.scale;
        let capped = self.page_width_px(page) as f32;
        if want <= capped * 1.02 {
            self.region_requested.remove(&key);
            return None;
        }
        let (region, out_w) = self.visible_page_region(page, avail)?;
        let (w_pts_page, h_pts_page) = self.page_dims.get(page).copied()?;
        let need_per_pt = out_w as f32 / region.w.max(1e-6);
        // 请求对齐到网格再渲，小幅平移可命中同一块缓存；对齐只往外扩不露边，再夹到页边界。
        let snapped =
            kurisupdf::regioncache::snap_region(region, need_per_pt, w_pts_page, h_pts_page);
        let want_w = (snapped.w * need_per_pt).round().clamp(16.0, 8192.0);
        // 单块像素上限：高而窄的区域别把预算烧光
        let cap = (MAX_REGION_PIXELS / (snapped.h.max(1.0) / snapped.w.max(1.0))).sqrt();
        let snapped_w = want_w.min(cap).max(16.0) as i32;
        let snapped_per_pt = snapped_w as f32 / snapped.w.max(1e-6);

        // ① 屏幕上已贴着且够清→什么都不用做；这条必须排在缓存查询前，否则每帧命中缓存重复贴图。
        if let Some(rt) = self.region_tex.get(&key) {
            let have_per_pt = rt.width_px as f32 / rt.region.w.max(1e-6);
            if rt.region.covers(&snapped, 2.0) && have_per_pt >= snapped_per_pt * 0.95 {
                return None;
            }
        }

        // ② 缓存命中：先记下，待 collect_render 有 ctx 时贴图，不调 PDFium。
        if region_cache_enabled()
            && self
                .region_cache
                .find(page, snapped, snapped_per_pt)
                .is_some()
        {
            self.region_cache_hit = Some((view, page, snapped));
            self.region_requested.remove(&key);
            return None;
        }

        let (region, out_w) = (snapped, snapped_w);
        self.region_requested.insert(key, (region, out_w));
        if region_log() {
            eprintln!(
                "REGION 请求 页{} 区域 {:.0},{:.0} {:.0}×{:.0} → {}px（每点 {:.2}px）",
                page + 1,
                region.x,
                region.y,
                region.w,
                region.h,
                out_w,
                snapped_per_pt
            );
        }
        self.region_sent_at = Some(std::time::Instant::now());
        self.region_renderer.request(vec![render::RenderReq {
            view,
            page,
            width_px: out_w,
            gen: self.doc_gen,
            region: Some(region),
        }]);
        None
    }

    /// 按需把插入的图片读成纹理（同一张图只读一次）。
    pub(crate) fn sync_image_textures(&mut self, ctx: &egui::Context) {
        let Some(pdf) = self.doc_path.clone() else {
            return;
        };
        // 每帧过一遍标注：只拿资源名返回，不复制 String（纹理表的键用 &str 查）
        let needed: Vec<(&str, bool)> = self
            .annot
            .items
            .iter()
            .filter_map(|a| match &a.shape {
                Shape::Image { asset, .. } => {
                    Some((asset.as_str(), a.style.blend == BlendMode::Multiply))
                }
                _ => None,
            })
            .collect();
        for (asset, mult) in needed {
            if self.img_tex.get(asset).is_some_and(|m| m.contains_key(&mult)) {
                continue;
            }
            let Some((w, h, rgba)) = kurisupdf::assets::load_rgba(&pdf, asset) else {
                continue;
            };
            let pixels = if mult {
                kurisupdf::assets::multiply_rgba(w, h, &rgba)
            } else {
                rgba
            };
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels);
            let tex = ctx.load_texture(
                format!("img-{asset}-{mult}"),
                img,
                egui::TextureOptions::LINEAR,
            );
            // 键是标注里的资源名（随标注存活），不自拥时间。
            self.img_tex
                .entry(asset.to_string())
                .or_default()
                .insert(mult, tex);
        }
    }

    pub(crate) fn image_texture(&self, asset: &str, blend: BlendMode) -> Option<&egui::TextureHandle> {
        self.img_tex
            .get(asset)?
            .get(&(blend == BlendMode::Multiply))
    }

    /// 切底图灰显：已贴纹理要重做（整页图只重新去色+上传，区域图要重渲 0.1~0.3s，别做成跟随鼠标的开关）。
    pub(crate) fn set_gray_base(&mut self, on: bool) {
        if self.gray_base == on {
            return;
        }
        self.gray_base = on;
        self.page_textures.clear();
        self.streaming_page.clear();
        self.region_tex.clear();
        self.requested.clear();
        self.region_requested.clear();
        // 缓存里的图是原图，清掉纹理就行；下次贴的时候按新的显示方式重新上传
        self.region_cache.drop_textures();
        self.sidebar.set_gray(on);
        self.toast(if on {
            "底图灰显：开（保存 / 另存为时写入灰度）"
        } else {
            "底图灰显：关"
        });
    }

}
