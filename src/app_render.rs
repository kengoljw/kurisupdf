//! 渲染请求与结果收集（从 `main.rs` 搬出的 11.7 批次）：
//! 单页/连续请求、区域图/放大镜缓存、整页流式横条收集、纹理淘汰。
//!
//! 这些方法只操作 `PdfApp` 的渲染相关字段；行为与搬出前一致（有既有测试兜底）。

use crate::{
    cache_pixel_budget, gray_in_place, layout, region_cache_enabled, region_log, strips_cover,
    LoupeTex, PageTex, PdfApp, RegionTex, PAGE_GAP, REUSE_RATIO,
};
use eframe::egui;
use kurisupdf::pdfguard;
use kurisupdf::pdfffi::Region;
use kurisupdf::render;

impl PdfApp {
    /// 用户点了"这一页渲不出来"那块提示：清掉退避和失败标记，让下一帧重新请求。
    pub(crate) fn retry_page_render(&mut self, page: usize) {
        self.render_failed.remove(&page);
        // 退避是按 (页, 宽度) 记的；这一页所有宽度一起清，
        // 不然缩放一档又会撞上别的退避键，看着像"点了没反应"。
        self.render_retry_at.retain(|(p, _), _| *p != page);
        self.requested.remove(&page);
        self.region_requested.remove(&page);
        self.toast("重试渲染这一页…");
    }

    /// 这一页这个宽度的整页渲染，刚才失败过还在退避期内吗？
    ///
    /// 没有退避时，一次"被顶掉"就会变成每帧重发一次请求 → 又顶掉 → 永远渲不完
    /// （这份 A2 图纸就是卡在这上面，只看到「渲染中…」）。
    pub(crate) fn render_backoff_active(&self, page: usize, width: i32) -> bool {
        self.render_retry_at
            .get(&(page, width))
            .map(|t| t.elapsed().as_millis() < 800)
            .unwrap_or(false)
    }

    pub(crate) fn request_single(&mut self) {
        let page = self.page_index;
        self.ensure_page_dims(page);
        let mut reqs: Vec<render::RenderReq> = Vec::new();

        // 深度放大：整页渲染会被像素上限压糊，改用"只渲视口那一块"
        // （走独立线程，这里只是发请求）
        self.region_request_if_needed(page, self.last_viewport);

        // 吸附/吸管发现当前页没有 CPU 像素：按已有宽度补渲一张（纹理不换）
        if let Some(want) = self.color_refill_cell.take() {
            self.color_refill = Some(want);
        }
        if self.color_refill == Some(page) {
            let have = self.page_textures.get(&page).map(|t| t.width_px).unwrap_or(0);
            if have > 0 && self.requested.get(&page) != Some(&have) {
                self.requested.insert(page, have);
                reqs.push(render::RenderReq {
                    page,
                    width_px: have,
                    gen: self.doc_gen,
                    region: None,
                });
            }
        }

        let need = self.page_width_px(page);
        let have = self.page_textures.get(&page).map(|t| t.width_px).unwrap_or(0);
        // 深度放大：整页图只当"占位底图"（分辨率按窗口来就够了，清晰由区域图负责），
        // 否则会为了 1200% 去整页渲 4000+ 像素，一看图就卡两秒。
        let deep = self.deep_zoom(page);
        // 已经够清楚就不重画（轻微缩放不再触发整页重渲染）
        let satisfied = have > 0
            && (have as f32) >= need as f32 * REUSE_RATIO
            || (deep && have > 0);
        // 正在缩放（250ms 内有缩放动作）就别重渲整页了：滚一格渲一次整页，
        // 每一步都要等一两秒——这就是"首次放大明显慢"的观感来源。
        // 旧纹理先拉伸顶着，清晰度交给区域图；停下来之后再补一张整页。
        let zooming = self
            .zoom_at
            .map(|t| t.elapsed().as_millis() < 250)
            .unwrap_or(false);
        if !satisfied && !(zooming && have > 0) {
            // 第一次出现：宽度按窗口来（见 first_render_width），别给一张糊的
            let target = if have == 0 {
                self.first_render_width(need)
            } else {
                need
            };
            let backing_off = self.render_backoff_active(page, target);
            if self.requested.get(&page) != Some(&target) && !backing_off {
                self.requested.insert(page, target);
                reqs.push(render::RenderReq {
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

        // 上下各预加载半屏，滚动时更顺滑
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
        for page in visible {
            self.ensure_page_dims(page);
            // 区域图走独立线程（不排在整页渲染后面）
            self.region_request_if_needed(page, avail);
            let need = self.page_width_px(page);
            let have = self.page_textures.get(&page).map(|t| t.width_px).unwrap_or(0);
            // 深度放大：整页图只当占位底图，别为了 900% 去整页渲十几 MP（那会把
            // 渲染线程长期占住，其它页的缩放/翻页全排在它后面）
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
            if self.requested.get(&page) == Some(&target) {
                continue;
            }
            self.requested.insert(page, target);
            reqs.push(render::RenderReq {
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

    /// 收区域图的结果（区域渲染在独立线程）。
    /// 收区域图的结果（区域渲染跑在独立线程，不排在整页渲染后面）。
    pub(crate) fn poll_region_results(&mut self, ctx: &egui::Context) {
        while let Some(result) = self.region_renderer.poll() {
            if result.gen != self.doc_gen {
                continue;
            }
            let Some(region) = result.region else { continue };
            // 只有"正是当前等的那一块"才算到货：缩放时前一块的迟到结果不能把
            // 新请求的挂起标记清掉（否则会重复请求同一个区域）
            let current = self.region_requested.get(&result.page).copied();
            let is_current = current == Some((region, result.width_px));
            let round_trip = self
                .region_sent_at
                .map(|t| t.elapsed().as_millis())
                .unwrap_or(0);
            if is_current {
                self.region_requested.remove(&result.page);
            }
            self.region_result_arrived(is_current, result.image.is_some(), round_trip);

            match result.image {
                // 区域渲染失败（打不开第二份文档、带 /Rotate 的页面等）：退回整页。
                // 但"被顶掉"（cancelled）不是失败，不能因此关掉区域渲染。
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
                    // 缓存存**原图**：底图灰显只是显示开关，不该污染缓存
                    // （否则关掉灰显之后，这块区域还是灰的）
                    let raw = image.clone();
                    let keep_color = result.page == self.page_index;
                    let color = keep_color.then(|| std::sync::Arc::new(image.clone()));
                    let mut image = image;
                    if self.gray_base {
                        gray_in_place(&mut image);
                    }
                    let tex = ctx.load_texture(
                        format!("region-{}", result.page),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    if keep_color {
                        for (p, rt) in self.region_tex.iter_mut() {
                            if *p != result.page {
                                rt.color = None;
                            }
                        }
                    }
                    self.region_tex.insert(
                        result.page,
                        RegionTex {
                            region,
                            width_px: result.width_px,
                            tex: tex.clone(),
                            color,
                        },
                    );
                    // 进缓存：下次平移回同一片网格直接贴，不用再调 PDFium
                    if region_cache_enabled() {
                    self.region_cache.insert(
                        result.page,
                        region,
                        result.width_px as f32 / region.w.max(1e-6),
                        raw,
                    );
                    }
                    // 顺手把刚上传的纹理记到缓存项上，免得下次还要再传一遍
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
        let Some((page, region)) = self.region_cache_hit.take() else {
            return;
        };
        // 需要的清晰度：和请求时同一把尺子（视口没变，算出来的就是同一个数）
        let need = self
            .visible_page_region(page, self.last_viewport)
            .map(|(r, w)| w as f32 / r.w.max(1e-6))
            .unwrap_or(1.0);
        let Some(hit) = self.region_cache.find(page, region, need) else {
            return;
        };
        let width_px = (hit.region.w * hit.px_per_pt).round() as i32;
        let color = (page == self.page_index).then(|| hit.image.clone());
        // 纹理已经传过：直接换过去（TextureHandle 的克隆是引用计数，很便宜）
        if let Some(tex) = hit.tex.clone() {
            self.region_tex.insert(
                page,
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
            format!("region-{page}-cache"),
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
            page,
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

    /// 放大镜要的那一小块高清图：指针挪到新地方就补渲一块。
    ///
    /// 单独一条线程 + 单独的文档句柄：放大镜随时会跟着指针动，如果和视口区域图
    /// 共用一条线程，两边会不停互相顶掉（渲染线程只保留最新一批）。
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
                    // 手里有东西才值得发一条命令（不然每 2 秒白发一次）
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
            // 被顶掉/失败：旧图继续顶着，下一次 paint 再要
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
            // 带上 mipmap：用旧块顶着（uv 夹取 + 缩放）时也不会闪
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
        self.apply_region_cache_hit(ctx);
        // 兜底：深度放大、又想用区域图、还曾经因为"慢"放弃过 —— 每 2 秒再试一次。
        // 有这条兜底，"放大到某一档以后一直是糊的"就不可能变成永久状态。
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
        // 区域图等了太久还没来（渲染线程卡住 / 请求被顶掉以后没补上）。
        //
        // 注意这里**不能一超时就永久关掉区域渲染**：连续缩放、平移时每一帧的请求都会
        // 被下一帧顶掉，三秒内可能一条"当前"结果都没回来——旧代码就是这样把整份文档
        // 的区域渲染一票否决的，于是"放大到某一档之后再怎么放大都不重绘"。
        if let Some(t) = self.region_sent_at {
            if t.elapsed().as_secs_f32() > self.region_wait_s && !self.region_requested.is_empty() {
                self.region_wait_timeout();
            }
        }
        // 还有活在渲染（任一渲染线程）：保持刷新，转圈/「清晰化中」才会动，
        // 也避免"看起来卡住"（之前偶发：等结果时没有重绘请求，界面就停住了）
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
            // 换了文档/标签：旧代次的结果直接丢
            if result.gen != self.doc_gen {
                continue;
            }
            // 流式分条渲染的中间结果：一条横条，上传到暂存区
            if let Some(prog) = result.progress {
                if let Some(strip) = result.image {
                    self.apply_page_strip(
                        ctx,
                        result.page,
                        result.width_px,
                        prog.y,
                        prog.total_h,
                        strip,
                    );
                }
                continue;
            }
            // 被顶掉的结果**不要**动在途标记：标记属于"后发的那一批"，
            // 清掉它主线程就会以为没人要了，于是每帧重发一次 → 又顶掉 → 永远渲不完。
            // （这就是"这份图纸一直转圈、只有『渲染中…』"的死循环）
            if result.cancelled {
                // 这一页流式渲染到一半被顶掉了：丢掉暂存的横条纹理，不留半页
                self.streaming_page.remove(&result.page);
                if region_log() {
                    eprintln!("RES 页{} 宽{} 被顶掉（不动在途标记）", result.page + 1, result.width_px);
                }
                continue;
            }
            // 校验宽度：等于当前需要的宽度 → 采用；小于 → 当预览图采用（随后补全清）；
            // 大于 → 过期（缩放变小了），丢弃
            let expected = self.page_width_px(result.page);
            let is_preview = result.width_px < expected;
            if result.width_px > expected {
                self.requested.remove(&result.page);
                self.streaming_page.remove(&result.page);
                continue;
            }
            // 只补 CPU 像素（吸附/吸管），纹理不动
            if self.color_refill == Some(result.page) {
                self.color_refill = None;
                self.requested.remove(&result.page);
                if let Some(image) = result.image {
                    let had = self.page_textures.get(&result.page).map(|t| t.width_px).unwrap_or(0);
                    if had == result.width_px {
                        if let Some(t) = self.page_textures.get_mut(&result.page) {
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
                        format!("page-{}", result.page),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    let h_px = self.page_height_px(result.page).round() as i32;
                    self.page_textures.insert(
                        result.page,
                        PageTex::single(tex, result.width_px, h_px, Some(color)),
                    );
                    continue;
                }
            }
            let had = self.page_textures.get(&result.page).map(|t| t.width_px).unwrap_or(0);
            // 已有的比这次结果还清，就别用低清覆盖
            if had > result.width_px {
                self.requested.remove(&result.page);
                continue;
            }

            // 真失败（不是被顶掉）才清在途标记，并记下时间做退避：
            // 不限制的话，一次渲不完就会每帧重发一次，把整页渲染永远顶掉。
            if result.image.is_none() && !result.streamed {
                self.streaming_page.remove(&result.page);
                // 界面上要看得见：光清在途标记再重试，用户只看到一块空白，
                // 会以为程序卡住了（T450 那次崩溃就有一半时间落在这种"什么都没说"里）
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
            self.requested.remove(&result.page);

            if result.streamed {
                // 流式整页收齐：把暂存的横条纹理挪成正式页面纹理
                let done = self.streaming_page.remove(&result.page);
                let ready = done.and_then(|mut st| {
                    if st.width_px != result.width_px || !strips_cover(&st.strips, st.height_px) {
                        return None;
                    }
                    // CPU 像素只留给当前页；不是当前页或没收全就丢掉
                    if result.page != self.page_index {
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
                    self.page_textures.insert(result.page, st);
                    self.after_page_texture_ready(
                        ctx,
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
                // 成功了：把"这一页渲不出来"的标记撤掉
                self.render_failed.remove(&result.page);
                // 这一页已经有整页图了：侧栏缩略图直接缩它，别再排一次 PDFium 渲染
                // （密集图纸一页 3~4 秒，重复渲一次就是翻页慢一倍）
                self.sidebar.provide_thumb(ctx, result.page, &image);
                // CPU 拷贝只给当前页（吸附/吸管用），其余页只留纹理
                let color = (result.page == self.page_index).then(|| std::sync::Arc::new(image.clone()));
                let mut tex_img = image;
                if self.gray_base {
                    gray_in_place(&mut tex_img);
                }
                let tex = ctx.load_texture(
                    format!("page-{}", result.page),
                    tex_img,
                    egui::TextureOptions::LINEAR,
                );
                let h_px = self.page_height_px(result.page).round() as i32;
                self.streaming_page.remove(&result.page);
                self.page_textures.insert(
                    result.page,
                    PageTex::single(tex, result.width_px, h_px, color),
                );
                self.after_page_texture_ready(
                    ctx,
                    result.page,
                    result.width_px,
                    is_preview,
                    expected,
                );
            }
        }
    }

    /// 收到一条流式横条：上传成独立纹理，放进暂存区；当前页顺手攒一份 CPU 像素。
    pub(crate) fn apply_page_strip(
        &mut self,
        ctx: &egui::Context,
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
        // 宽度不是现在要的（缩放/翻页已经过了）：丢掉这条
        let wanted = self.requested.get(&page).copied() == Some(width_px)
            || self.page_textures.get(&page).map(|t| t.width_px) == Some(width_px);
        if !wanted {
            return;
        }
        // 暂存区尺寸变了说明是新的一轮：清掉旧条目从头攒
        let stale = self
            .streaming_page
            .get(&page)
            .map(|t| t.width_px != width_px || t.height_px != total_h)
            .unwrap_or(false);
        if stale {
            self.streaming_page.remove(&page);
        }
        // 当前页：先把这条原图拷进整页 CPU 像素（吸附/吸管用）
        let need_color = page == self.page_index;
        let entry = self.streaming_page.entry(page).or_insert_with(|| PageTex {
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
            format!("page-{}-strip-{}", page, y),
            img,
            egui::TextureOptions::LINEAR,
        );
        // 同一 y 重复到达（重试）：替换掉旧的
        entry.strips.retain(|s| s.y != y);
        entry.strips.push(crate::doc_state::StripTex { tex, y, h });
        entry.strips.sort_by_key(|s| s.y);
    }

    /// 整页纹理就绪后的收尾：预加载下一页、淘汰旧页、扫描自带标注、通知侧栏。
    pub(crate) fn after_page_texture_ready(
        &mut self,
        ctx: &egui::Context,
        page: usize,
        width_px: i32,
        is_preview: bool,
        expected: i32,
    ) {
        if page == self.page_index {
            // 整页图落下来了，CPU 像素也跟着有了
            self.color_refill = None;
            // 预加载下一页：用户看完这页多半会往下翻。提前渲好之后翻过去就是
            // 现成的（密集图纸一页要 5 秒，不预加载就得当场等）。
            let next = page + 1;
            if next < self.page_count
                && !self.page_textures.contains_key(&next)
                && !self.requested.contains_key(&next)
            {
                let target = self.page_width_px(next);
                self.requested.insert(next, target);
                self.renderer.request_batch(vec![render::RenderReq {
                    page: next,
                    width_px: target,
                    gen: self.doc_gen,
                    region: None,
                }]);
            }
        }
        self.evict_page_textures();
        // 这一页真的画出来了：补读它的 PDF 自带标注（懒加载）
        self.scan_pdf_annots(page);
        // 首页出来了，再让侧边栏开始画缩略图（当前页/下一页直接从整页图缩）
        let mut pending: Vec<usize> = self.requested.keys().copied().collect();
        pending.push(self.page_index);
        if self.page_index + 1 < self.page_count {
            pending.push(self.page_index + 1);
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
        // 预览图先顶上，然后立刻补全清
        if is_preview
            && !self.deep_zoom(page)
            && (width_px as f32) < expected as f32 * REUSE_RATIO
        {
            self.requested.insert(page, expected);
            self.renderer.request_batch(vec![render::RenderReq {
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
        // 屏幕上看得见的页不能删（会闪白）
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
        let mut cands: Vec<usize> = self
            .page_textures
            .keys()
            .copied()
            .filter(|p| !visible.contains(p))
            .collect();
        // 离当前页越远越先扔
        cands.sort_by_key(|p| p.abs_diff(self.page_index));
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

}
