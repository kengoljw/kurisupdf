//! 后台渲染线程 + 请求通道：主线程发批次、`poll()` 取结果，渲染在独立线程执行。
//! 队列只保留最新批次，批内所有页都会渲染；`set_doc` 切换文档后旧请求作废。

use eframe::egui;
use crate::pdfffi::{PdfFfi, Region};
use pdfium_render::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

/// 单页渲染请求。
#[derive(Clone, Copy)]
pub struct RenderReq {
    /// 请求方所在的视口：多视口时结果必须回到发出请求的那一个，不能串到别的视口。
    pub view: usize,
    pub page: usize,
    pub width_px: i32,
    /// 文档代次：切标签/换文件时 +1，旧代次的结果一律丢弃
    pub gen: u64,
    /// `Some` = 只渲染页面上这一块（深度放大时用，清晰度按屏幕来，不占大内存）
    pub region: Option<Region>,
}

/// 区域渲染额外信息：dll 路径、PDF 路径、密码（区域渲染走独立 FFI 文档句柄）。
#[derive(Clone)]
pub struct RegionSrc {
    pub dll: PathBuf,
    pub pdf: PathBuf,
    pub password: Option<String>,
}

enum RenderCmd {
    SetDoc(Arc<PdfDocument<'static>>, u64),
    SetSrc(Option<RegionSrc>, u64),
    Batch(Vec<RenderReq>),
    /// 预热：提前做掉某页的 `FPDF_LoadPage`（不渲染）；密集图纸约 400ms。
    Warm(usize),
}

/// 整页流式渲染的一条横条已渲好：`y` 是它在整页纹理里的像素起点。
pub struct RenderProgress {
    pub y: i32,
    pub total_h: i32,
}

/// 一次渲染的结果。
pub struct RenderResult {
    /// 对应请求的视口
    pub view: usize,
    pub page: usize,
    pub width_px: i32,
    pub gen: u64,
    /// 与请求一一对应：这块图覆盖页面的哪个区域
    pub region: Option<Region>,
    /// 请求被更新批次顶掉了（非渲染失败）：主线程只清在途标记。
    pub cancelled: bool,
    /// 渲染成功时的位图；失败时为 `None`。
    pub image: Option<egui::ColorImage>,
    /// 整页是流式分条送来的：横条已经通过 `progress` 陆续发过，最终这条只是"完成了"。
    pub streamed: bool,
    /// `Some` 表示这条其实是流式中间结果（一条横条，`image` 是横条位图），不是最终结果。
    pub progress: Option<RenderProgress>,
}

pub struct Renderer {
    cmd_tx: mpsc::Sender<RenderCmd>,
    result_rx: mpsc::Receiver<RenderResult>,
    /// 在途请求数：>0 说明还有活，UI 要持续刷新（否则"看起来卡住"）
    busy: Arc<AtomicUsize>,
    /// 每次发新批次 +1：渲染线程据此判断正在渲的页是否已被顶掉
    req_gen: Arc<AtomicU64>,
    /// 渲染线程启动失败的原因（None = 正常）
    spawn_failed: Option<String>,
}

impl Renderer {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<RenderCmd>();
        let (result_tx, result_rx) = mpsc::channel::<RenderResult>();
        let busy = Arc::new(AtomicUsize::new(0));
        let req_gen = Arc::new(AtomicU64::new(0));

        // spawn 失败不能让整个应用崩掉：记下原因，调用方提示后降级。
        let spawn_failed = std::thread::Builder::new()
            .name("pdfium-render".into())
            .spawn({
                let req_gen = req_gen.clone();
                move || render_loop(cmd_rx, result_tx, req_gen)
            })
            .err()
            .map(|e| format!("启动渲染线程失败：{e}"));

        Self {
            cmd_tx,
            result_rx,
            busy,
            req_gen,
            spawn_failed,
        }
    }

    /// 渲染线程是否启动失败（失败时 UI 负责提示并降级，不再等待结果）。
    pub fn spawn_error(&self) -> Option<&str> {
        self.spawn_failed.as_deref()
    }

    /// 切换当前文档（渲染线程会持有同一个 `Arc`）。`gen` 是文档代次，旧代次的命令/批次会被忽略。
    pub fn set_doc(&self, doc: Arc<PdfDocument<'static>>, gen: u64) {
        let _ = self.cmd_tx.send(RenderCmd::SetDoc(doc, gen));
    }

    /// 告诉渲染线程怎么做"分块整页渲染"（需要 dll/文件路径/密码）；`None` 表示当前文档没有文件路径。
    pub fn set_src(&self, src: Option<RegionSrc>, gen: u64) {
        let _ = self.cmd_tx.send(RenderCmd::SetSrc(src, gen));
    }

    /// 发起一批渲染请求。批内所有页都会渲染；空闲时会预热指定页。
    pub fn warm_page(&self, page: usize) {
        let _ = self.cmd_tx.send(RenderCmd::Warm(page));
    }

    pub fn request_batch(&self, requests: Vec<RenderReq>) {
        if requests.is_empty() || self.spawn_failed.is_some() {
            return;
        }
        self.req_gen.fetch_add(1, Ordering::Relaxed);
        self.busy.fetch_add(requests.len(), Ordering::Relaxed);
        let _ = self.cmd_tx.send(RenderCmd::Batch(requests));
    }

    /// 还有渲染在途（UI 据此持续刷新）。
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed) > 0
    }

    /// 取出已完成的结果（非阻塞）。
    pub fn poll(&self) -> Option<RenderResult> {
        let r = self.result_rx.try_recv().ok();
        // 流式中间条不是"一个请求完成"，不能减在途计数
        if r.as_ref().is_some_and(|x| x.progress.is_none()) {
            let _ = self
                .busy
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    Some(v.saturating_sub(1))
                });
        }
        r
    }
}

/// 渲染单页为 `ColorImage`；任何失败返回 `None`。
fn render_one(
    doc: &PdfDocument<'static>,
    page: usize,
    width_px: i32,
) -> Option<egui::ColorImage> {
    // 有区域图在等（用户正盯着放大后的那一块）：先让路，别占着 PDFium
    for _ in 0..600 {
        if !crate::pdfguard::urgent() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // PDFium 全局只有一个实例，必须和其它线程（缩略图/区域渲染/主线程）串行
    let _guard = crate::pdfguard::lock();
    let p = doc.pages().get(page as i32).ok()?;
    let config = PdfRenderConfig::new().set_target_width(width_px.max(1));
    let img = p.render_with_config(&config).and_then(|b| b.as_image()).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [w, h],
        &rgba.into_raw(),
    ))
}

/// `KURISU_FAIL_PAGE=<页>`（从 0 数）让那一页固定"渲染失败"，用于核对失败提示。
fn fail_page() -> Option<usize> {
    std::env::var("KURISU_FAIL_PAGE").ok()?.trim().parse().ok()
}

/// 把被顶掉的请求以"已取消"回传，让主线程清掉在途标记并保持 `busy` 计数平衡。
fn cancel_reqs(tx: &mpsc::Sender<RenderResult>, reqs: Vec<RenderReq>) {
    for r in reqs {
        let _ = tx.send(RenderResult {
            view: r.view,
            page: r.page,
            width_px: r.width_px,
            gen: r.gen,
            region: r.region,
            image: None,
            cancelled: true,
            streamed: false,
            progress: None,
        });
    }
}

/// 渲染线程主循环。
fn render_loop(
    rx: mpsc::Receiver<RenderCmd>,
    tx: mpsc::Sender<RenderResult>,
    req_gen: Arc<AtomicU64>,
) {
    let mut doc: Option<Arc<PdfDocument<'static>>> = None;
    let mut doc_gen: u64 = 0;
    // 分块整页渲染用的第二份文档句柄（懒打开；打不开就退回整页渲染）
    let mut src: Option<RegionSrc> = None;
    let mut ffi: Option<PdfFfi> = None;
    let mut ffi_failed = false;
    // 区域请求和整页请求分开挂起，避免互相顶掉（否则缩放后区域图永远等不到）
    let mut pending_region: Vec<RenderReq> = Vec::new();
    let mut pending_full: Vec<RenderReq> = Vec::new();

    while let Ok(first) = rx.recv() {
        let mut latest_doc: Option<(Arc<PdfDocument<'static>>, u64)> = None;
        let mut latest_src: Option<(Option<RegionSrc>, u64)> = None;
        let mut latest_batch: Option<Vec<RenderReq>> = None;

        let mut warm: Option<usize> = None;
        match first {
            RenderCmd::SetDoc(d, g) => {
                latest_doc = Some((d, g));
                latest_src = None;
                // 换文档：旧文档的批次作废；但之后入队的新批次要保留
                if let Some(prev) = latest_batch.take() {
                    cancel_reqs(&tx, prev);
                }
            }
            RenderCmd::SetSrc(s, g) => latest_src = Some((s, g)),
            RenderCmd::Batch(reqs) => latest_batch = Some(reqs),
            RenderCmd::Warm(p) => warm = Some(p),
        }

        // 清空此刻队列里积压的命令，只保留最新文档和最新批次。
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                RenderCmd::SetDoc(d, g) => {
                    latest_doc = Some((d, g));
                    latest_src = None;
                    // 新文档之前的旧批次作废；新文档之后入队的批次不动
                    if let Some(prev) = latest_batch.take() {
                        cancel_reqs(&tx, prev);
                    }
                }
                RenderCmd::SetSrc(s, g) => latest_src = Some((s, g)),
                // 上一批还没渲就被顶掉 → 回传"取消"，主线程好清掉在途标记
                RenderCmd::Batch(reqs) => {
                    if let Some(prev) = latest_batch.replace(reqs) {
                        cancel_reqs(&tx, prev);
                    }
                }
                RenderCmd::Warm(p) => warm = Some(p),
            }
        }

        // 预热放在批次之后且仅后台空闲时做，避免和用户抢锁（一页 LoadPage 约 400ms）
        let already_queued = |p: usize| {
            latest_batch.as_ref().is_some_and(|b| b.iter().any(|r| r.page == p))
                || pending_full.iter().any(|r| r.page == p)
        };
        if let (Some(p), true) = (warm, latest_batch.is_none()) {
            if already_queued(p) {
            } else {
            // 只在真正空闲时预热：单次锁 400~900ms，用户缩放时做反而添堵
            if crate::pdfguard::background_allowed(1200) {
                if ffi.is_none() && !ffi_failed {
                    if let Some(s) = src.as_ref() {
                        ffi = PdfFfi::open(&s.dll, &s.pdf, s.password.as_deref());
                        ffi_failed = ffi.is_none();
                    }
                }
                if let Some(f) = ffi.as_ref() {
                    let t = std::time::Instant::now();
                    let ok = f.page_size(p).is_some();
                    if std::env::var("KURISU_TIMING").is_ok() {
                        eprintln!(
                            "TIMING 预热第{}页 {}ms（{}）",
                            p + 1,
                            t.elapsed().as_millis(),
                            if ok { "OK" } else { "失败" }
                        );
                    }
                }
            }
            }
        }

        if let Some((d, g)) = latest_doc {
            doc = Some(d);
            doc_gen = g;
            // 换文档：旧文档的文件句柄/分块流式上下文必须丢掉，否则会继续拿旧文件
            // 渲整页（纯内存文档没有文件路径，旧的 RegionSrc 会串图）。
            src = None;
            ffi = None;
            ffi_failed = false;
            // 挂起的旧批次作废（回传"取消"，别让主线程挂着在途标记）；最新批次保留。
            cancel_reqs(&tx, std::mem::take(&mut pending_region));
            cancel_reqs(&tx, std::mem::take(&mut pending_full));
        }

        if let Some((s, g)) = latest_src {
            if g == doc_gen {
                src = s;
                ffi = None;
                ffi_failed = false;
            }
        }

        if let Some(batch) = latest_batch {
            let (good, stale): (Vec<RenderReq>, Vec<RenderReq>) =
                batch.into_iter().partition(|r| r.gen == doc_gen);
            cancel_reqs(&tx, stale);
            let (reg, full): (Vec<RenderReq>, Vec<RenderReq>) =
                good.into_iter().partition(|r| r.region.is_some());
            // 只替换这一类的挂起项，另一类继续排队；被顶掉的回传"取消"
            if !reg.is_empty() {
                cancel_reqs(&tx, std::mem::replace(&mut pending_region, reg));
            }
            if !full.is_empty() {
                cancel_reqs(&tx, std::mem::replace(&mut pending_full, full));
            }
        }

        let Some(doc) = doc.as_ref() else {
            continue;
        };

        // 区域图先渲：用户正盯着的那块清晰度就是它，整页只是底图
        let mut batch: Vec<RenderReq> = Vec::new();
        batch.append(&mut pending_region);
        batch.append(&mut pending_full);
        if batch.is_empty() {
            continue;
        }
        // 记下"开始渲这批"时的代次：渲染期间若有新批次发来，代次会变 → 提前放弃
        let my_gen = req_gen.load(Ordering::Relaxed);
        // 按页码排序，顺序渲染（顺序渲染对 PDFium 更友好）
        batch.sort_by_key(|r| r.page);

        for req in batch {
            // 是否被新批次顶掉（非渲染失败）
            let mut superseeded = false;
            // `KURISU_FAIL_PAGE=<页码>` 固定该页渲染失败，放在缓存之前以测试失败路径。
            if req.region.is_none() && fail_page() == Some(req.page) {
                let _ = tx.send(RenderResult {
                    view: req.view,
                    page: req.page,
                    width_px: req.width_px,
                    gen: req.gen,
                    region: None,
                    image: None,
                    cancelled: false,
                    streamed: false,
                    progress: None,
                });
                continue;
            }
            // 磁盘缓存：同文件/页/宽度底图不变，命中省掉数秒渲染
            let cache_path = match (&req.region, src.as_ref()) {
                (None, Some(s)) => crate::pagecache::slot(&s.pdf, req.page, req.width_px),
                _ => None,
            };
            if let Some(p) = cache_path.as_ref() {
                if let Some(img) = crate::pagecache::load(p) {
                    if std::env::var("KURISU_TIMING").is_ok() {
                        eprintln!("TIMING 页{} 宽{} 命中磁盘缓存", req.page + 1, req.width_px);
                    }
                    if tx
                        .send(RenderResult {
                            view: req.view,
                            page: req.page,
                            width_px: req.width_px,
                            gen: req.gen,
                            region: req.region,
                            image: Some(img),
                            cancelled: false,
                            streamed: false,
                            progress: None,
                        })
                        .is_err()
                    {
                        return;
                    }
                    continue;
                }
            }
            // 区域渲染走独立线程（RegionRenderer），这里只渲整页
            let mut streamed_ok = false;
            let image = match req.region {
                None => {
                    // 优先分块流式渲染（锁占用短、CPU 不攒整幅）；拿不到第二份文档时退回整页
                    if ffi.is_none() && !ffi_failed {
                        match src.as_ref().and_then(|s| {
                            PdfFfi::open(&s.dll, &s.pdf, s.password.as_deref())
                        }) {
                            Some(f) => ffi = Some(f),
                            None => ffi_failed = true,
                        }
                    }
                    let abort = || {
                        // 有更新的一批请求 = 这一页已经没人要了
                        req_gen.load(Ordering::Relaxed) != my_gen
                    };
                    let t_chunk = std::time::Instant::now();
                    let mut streamed: Option<(i32, i32)> = None;
                    let mut writer: Option<crate::pagecache::StripWriter> = None;
                    if let Some(f) = ffi.as_ref() {
                        let mut send_failed = false;
                        let cache_cb = cache_path.clone();
                        let mut cb = |y: i32, _h: i32, total_h: i32, img: &egui::ColorImage| -> bool {
                            if req_gen.load(Ordering::Relaxed) != my_gen {
                                return false;
                            }
                            // 边渲边落盘：不攒整幅，写完最后一条才改名生效
                            if let Some(p) = cache_cb.as_ref() {
                                if writer.is_none() {
                                    writer = crate::pagecache::StripWriter::begin(
                                        p.clone(),
                                        req.width_px as usize,
                                        total_h as usize,
                                    );
                                }
                                if let Some(w) = writer.as_mut() {
                                    let _ = w.append(y, img);
                                }
                            }
                            // 一条渲完立刻传回主线程上传纹理（同一条通道，顺序有保证）
                            if tx
                                .send(RenderResult {
                                    view: req.view,
                                    page: req.page,
                                    width_px: req.width_px,
                                    gen: req.gen,
                                    region: None,
                                    image: Some(img.clone()),
                                    cancelled: false,
                                    streamed: false,
                                    progress: Some(RenderProgress { y, total_h }),
                                })
                                .is_err()
                            {
                                send_failed = true;
                                return false;
                            }
                            true
                        };
                        streamed = f.render_page_strips_streamed(
                            req.page,
                            req.width_px,
                            &abort,
                            &mut cb,
                        );
                        if send_failed {
                            return;
                        }
                        if streamed.is_some() {
                            if let Some(w) = writer.take() {
                                w.finish();
                            }
                        }
                        if std::env::var("KURISU_TIMING").is_ok() {
                            eprintln!(
                                "TIMING 分块整页 页{} 宽{} 用时{}ms -> {}",
                                req.page + 1,
                                req.width_px,
                                t_chunk.elapsed().as_millis(),
                                if streamed.is_some() { "流式 OK" } else { "失败/被打断" }
                            );
                        }
                    }
                    if std::env::var("KURISU_TIMING").is_ok() && ffi.is_none() {
                        eprintln!(
                            "TIMING 分块渲染没有可用句柄（ffi={} failed={}），走 pdfium-render 整页",
                            ffi.is_none(),
                            ffi_failed
                        );
                    }
                    match streamed {
                        Some(_) => {
                            streamed_ok = true;
                            None
                        }
                        None => {
                            // 分块渲染被顶掉(abort)则不再整页重试；仅整页失败或带 /Rotate 才回退 render_one。
                            if req_gen.load(Ordering::Relaxed) != my_gen {
                                superseeded = true;
                                None
                            } else {
                                render_one(doc, req.page, req.width_px)
                            }
                        }
                    }
                }
                Some(_) => None,
            };

            // 刚渲好的整页图落盘（被顶掉的不算）；流式路径已经边渲边写好了
            if let (Some(img), Some(p)) = (image.as_ref(), cache_path.as_ref()) {
                if !superseeded {
                    crate::pagecache::store(p.clone(), img);
                }
            }

            if tx
                .send(RenderResult {
                    view: req.view,
                    page: req.page,
                    width_px: req.width_px,
                    gen: req.gen,
                    region: req.region,
                    image,
                    cancelled: superseeded,
                    streamed: streamed_ok,
                    progress: None,
                })
                .is_err()
            {
                return;
            }
        }
    }
}

// ===== 区域渲染：独立线程 =====
// 整页渲染耗时长，若区域请求排队会拖慢缩放清晰化；独立线程和文档句柄使其无需排队。

enum RegionCmd {
    SetSrc(RegionSrc),
    Batch(Vec<RenderReq>),
    /// 关掉这条线程手里的文档句柄（放大镜线程空闲时用，省一份文件缓存）
    ReleaseSource,
}

pub struct RegionRenderer {
    cmd_tx: mpsc::Sender<RegionCmd>,
    result_rx: mpsc::Receiver<RenderResult>,
    busy: Arc<AtomicUsize>,
    spawn_failed: Option<String>,
}

impl RegionRenderer {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<RegionCmd>();
        let (result_tx, result_rx) = mpsc::channel::<RenderResult>();
        let busy = Arc::new(AtomicUsize::new(0));
        let spawn_failed = std::thread::Builder::new()
            .name("pdfium-region".into())
            .spawn(move || region_loop(cmd_rx, result_tx))
            .err()
            .map(|e| format!("启动区域渲染线程失败：{e}"));
        Self {
            cmd_tx,
            result_rx,
            busy,
            spawn_failed,
        }
    }

    /// 启动失败时返回原因；调用方降级为整页渲染。
    pub fn spawn_error(&self) -> Option<&str> {
        self.spawn_failed.as_deref()
    }

    /// 告诉渲染线程"哪个文件、哪个 dll、什么密码"（换文档时调用）。
    pub fn set_src(&self, src: Option<RegionSrc>) {
        if let Some(src) = src {
            let _ = self.cmd_tx.send(RegionCmd::SetSrc(src));
        }
    }

    pub fn request(&self, reqs: Vec<RenderReq>) {
        if !reqs.is_empty() && self.spawn_failed.is_none() {
            self.busy.fetch_add(reqs.len(), Ordering::Relaxed);
            let _ = self.cmd_tx.send(RegionCmd::Batch(reqs));
        }
    }

    /// 放掉线程里的文档句柄（下次请求时重新打开）。
    pub fn release_source(&self) {
        let _ = self.cmd_tx.send(RegionCmd::ReleaseSource);
    }

    /// 还有区域渲染在途。
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed) > 0
    }

    pub fn poll(&self) -> Option<RenderResult> {
        let r = self.result_rx.try_recv().ok();
        if r.is_some() {
            let _ = self
                .busy
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    Some(v.saturating_sub(1))
                });
        }
        r
    }
}

fn region_loop(rx: mpsc::Receiver<RegionCmd>, tx: mpsc::Sender<RenderResult>) {
    let mut src: Option<RegionSrc> = None;
    let mut ffi: Option<PdfFfi> = None;
    let mut failed = false;
    let mut idle = 0u32;

    while let Ok(first) = rx.recv() {
        let mut new_src: Option<RegionSrc> = None;
        let mut batch: Option<Vec<RenderReq>> = None;
        let mut release = false;
        match first {
            RegionCmd::SetSrc(s) => new_src = Some(s),
            RegionCmd::Batch(r) => batch = Some(r),
            RegionCmd::ReleaseSource => release = true,
        }
        // 只保留最新一批：连续缩放时中间的都不必渲；被顶掉的回传"取消"
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                RegionCmd::SetSrc(s) => new_src = Some(s),
                RegionCmd::Batch(r) => {
                    if let Some(prev) = batch.replace(r) {
                        cancel_reqs(&tx, prev);
                    }
                }
                RegionCmd::ReleaseSource => release = true,
            }
        }
        if release {
            ffi = None;
            failed = false;
        }

        if let Some(s) = new_src {
            src = Some(s);
            // 换文件：旧句柄关掉；旧批次作废，回传"取消"
            ffi = None;
            failed = false;
            if let Some(prev) = batch.take() {
                cancel_reqs(&tx, prev);
            }
        }

        let Some(batch) = batch else { continue };
        if batch.is_empty() {
            // 空闲一段时间就把第二份文档关掉，省一份文件缓存
            idle += 1;
            if idle > 45 && ffi.is_some() {
                ffi = None;
                failed = false;
                idle = 0;
            }
            continue;
        }
        idle = 0;

        if ffi.is_none() && !failed {
            match src.as_ref().and_then(|s| PdfFfi::open(&s.dll, &s.pdf, s.password.as_deref())) {
                Some(f) => ffi = Some(f),
                None => failed = true,
            }
        }

        for req in batch {
            let Some(region) = req.region else { continue };
            let out_h = ((req.width_px as f32) * region.h / region.w.max(0.01)).round() as i32;
            // 告诉后台（缩略图/整页大图）：这块是用户正在等的，先让路
            crate::pdfguard::set_urgent(true);
            let image = ffi
                .as_ref()
                .and_then(|f| f.render_region(req.page, region, req.width_px, out_h.max(1)));
            crate::pdfguard::set_urgent(false);
            if tx
                .send(RenderResult {
                    view: req.view,
                    page: req.page,
                    width_px: req.width_px,
                    gen: req.gen,
                    region: req.region,
                    image,
                    cancelled: false,
                    streamed: false,
                    progress: None,
                })
                .is_err()
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_reqs_reports_every_superseded_request() {
        let (tx, rx) = mpsc::channel::<RenderResult>();
        let reqs = vec![
            RenderReq {
                view: 0,
                page: 0,
                width_px: 100,
                gen: 7,
                region: None,
            },
            RenderReq {
                view: 0,
                page: 1,
                width_px: 100,
                gen: 7,
                region: Some(Region { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }),
            },
        ];
        cancel_reqs(&tx, reqs);
        let got: Vec<RenderResult> = rx.try_iter().collect();
        assert_eq!(got.len(), 2, "每个被顶掉的请求都要回传一条取消结果");
        assert!(got.iter().all(|r| r.cancelled && r.image.is_none()));
        assert_eq!(got[0].page, 0);
        assert_eq!(got[1].page, 1);
        assert!(got[1].region.is_some());
    }
}
