//! 直接调 pdfium 的 C 接口做**区域渲染**：只画视口里那一块。
//!
//! 为什么不用 `pdfium-render`：它 0.9.6 没公开 page / bitmap 的原生句柄，
//! 因此调不到唯一能裁剪的接口 `FPDF_RenderPageBitmapWithMatrix`。要想 1200%
//! 下既清晰又不申请几百 MB，就只剩这条路。
//!
//! 这里只用到几个**跨版本稳定**的导出函数（2016 年至今签名未变），
//! 全部按需 `GetProcAddress`，不碰任何 `unsafe` 结构体布局，也不用改依赖库。
//!
//! 前提：`pdfium-render` 已经初始化过同一个 DLL（`FPDF_InitLibrary`），
//! 我们只是再 `LoadLibrary` 一次拿到同一个模块句柄，不重新初始化、也不销毁。

#![cfg(windows)]

use eframe::egui;

/// 每个 `PdfFfi` 最多缓存几张页面句柄（连续模式下一屏可能有好几页）。
const PAGE_CACHE: usize = 4;

/// 页面上一块矩形区域，单位是 PDF 点，**左上角为原点、y 向下**（跟屏幕一致）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Region {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    /// 把区域夹到页面范围内（顺带丢掉空区域）。
    pub fn clamp_to(&self, page_w: f32, page_h: f32) -> Option<Region> {
        let x0 = self.x.max(0.0).min(page_w);
        let y0 = self.y.max(0.0).min(page_h);
        let x1 = self.right().max(0.0).min(page_w);
        let y1 = self.bottom().max(0.0).min(page_h);
        if x1 - x0 < 0.5 || y1 - y0 < 0.5 {
            return None;
        }
        Some(Region {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
    /// 是否完整盖住另一块区域（留 `slack` 容差）。
    pub fn covers(&self, other: &Region, slack: f32) -> bool {
        self.x <= other.x + slack
            && self.y <= other.y + slack
            && self.right() >= other.right() - slack
            && self.bottom() >= other.bottom() - slack
    }
}

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;

    pub type Handle = isize;
    pub type FpdfDocument = *mut c_void;
    pub type FpdfPage = *mut c_void;
    pub type FpdfBitmap = *mut c_void;

    /// pdfium 的 `FS_MATRIX`：`x' = a*x + c*y + e`，`y' = b*x + d*y + f`。
    #[repr(C)]
    pub struct Matrix {
        pub a: f32,
        pub b: f32,
        pub c: f32,
        pub d: f32,
        pub e: f32,
        pub f: f32,
    }

    /// pdfium 的 `FS_RECTF`：left / top / right / bottom。
    #[repr(C)]
    pub struct RectF {
        pub left: f32,
        pub top: f32,
        pub right: f32,
        pub bottom: f32,
    }

    pub const FPDF_BITMAP_BGRA: i32 = 4;

    /// 几个函数指针。签名照 pdfium 头文件，跨版本稳定。
    pub struct Fns {
        pub init_library: unsafe extern "C" fn(),
        pub load_document: unsafe extern "C" fn(*const i8, *const i8) -> FpdfDocument,
        pub close_document: unsafe extern "C" fn(FpdfDocument),
        pub get_page_count: unsafe extern "C" fn(FpdfDocument) -> i32,
        pub load_page: unsafe extern "C" fn(FpdfDocument, i32) -> FpdfPage,
        pub close_page: unsafe extern "C" fn(FpdfPage),
        pub get_page_rotation: unsafe extern "C" fn(FpdfPage) -> i32,
        pub get_page_width: unsafe extern "C" fn(FpdfPage) -> f32,
        pub get_page_height: unsafe extern "C" fn(FpdfPage) -> f32,
        pub bitmap_create_ex: unsafe extern "C" fn(
            i32,
            i32,
            i32,
            *mut c_void,
            i32,
        ) -> FpdfBitmap,
        pub bitmap_destroy: unsafe extern "C" fn(FpdfBitmap),
        pub render_with_matrix: unsafe extern "C" fn(
            FpdfBitmap,
            FpdfPage,
            *const Matrix,
            *const RectF,
            i32,
        ),
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn LoadLibraryW(name: *const u16) -> Handle;
        pub fn FreeLibrary(module: Handle) -> i32;
        pub fn GetProcAddress(module: Handle, name: *const i8) -> *mut c_void;
    }

    pub unsafe fn sym<T>(module: Handle, name: &str) -> Option<T> {
        let c = std::ffi::CString::new(name).ok()?;
        let p = GetProcAddress(module, c.as_ptr());
        if p.is_null() {
            return None;
        }
        Some(std::mem::transmute_copy(&p))
    }
}

/// 一个只用来做区域渲染的 pdfium 文档句柄。
///
/// 和主文档是两个独立的 document：pdfium 不让我们复用别人的句柄，
/// 而按需再开一份的代价只是一份文件缓存（页面内容仍然懒解析）。
pub struct PdfFfi {
    fns: sys::Fns,
    doc: sys::FpdfDocument,
    /// `open` 里 `LoadLibraryW` 拿到的模块句柄，`Drop` 时 `FreeLibrary` 还回去
    module: sys::Handle,
    /// 缓存最近一次 `FPDF_LoadPage` 的页面句柄。
    ///
    /// **这一格就是全部性能**：密集图纸上一次 `FPDF_LoadPage` 要 **417ms**
    /// （实测：A2 那份图纸 `page_size()` 连调 5 次 = 2085ms），而真正的光栅化只有几毫秒
    /// （同一页渲 0.1MP 和 1.8MP 都是 420ms 上下）。
    /// 每次渲染都 load + close，等于把 99% 的时间花在"建页面对象"上。
    ///
    /// 只在 `pdfguard` 锁内读写，和别处一致；换页时才关旧的。
    page: std::cell::RefCell<Vec<(usize, sys::FpdfPage)>>,
}

// 只在渲染线程里用；句柄本身不是线程安全的，交给外层保证。
unsafe impl Send for PdfFfi {}

impl PdfFfi {
    /// 绑定 pdfium.dll 并打开文档。任何一步失败都返回 `None`（调用方退回整页渲染）。
    pub fn open(dll: &std::path::Path, pdf: &std::path::Path, password: Option<&str>) -> Option<Self> {
        let wide: Vec<u16> = dll
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let module = unsafe { sys::LoadLibraryW(wide.as_ptr()) };
        if module == 0 {
            return None;
        }
        let fns = unsafe {
            sys::Fns {
                init_library: sys::sym(module, "FPDF_InitLibrary")?,
                load_document: sys::sym(module, "FPDF_LoadDocument")?,
                close_document: sys::sym(module, "FPDF_CloseDocument")?,
                get_page_count: sys::sym(module, "FPDF_GetPageCount")?,
                load_page: sys::sym(module, "FPDF_LoadPage")?,
                close_page: sys::sym(module, "FPDF_ClosePage")?,
                get_page_rotation: sys::sym(module, "FPDFPage_GetRotation")?,
                get_page_width: sys::sym(module, "FPDF_GetPageWidthF")?,
                get_page_height: sys::sym(module, "FPDF_GetPageHeightF")?,
                bitmap_create_ex: sys::sym(module, "FPDFBitmap_CreateEx")?,
                bitmap_destroy: sys::sym(module, "FPDFBitmap_Destroy")?,
                render_with_matrix: sys::sym(module, "FPDF_RenderPageBitmapWithMatrix")?,
            }
        };

        // **不**在这里调 `FPDF_InitLibrary`：库由主程序（pdfium-render）初始化，
        // 在渲染线程跑到一半时再从另一个线程初始化全局状态是一个真实的崩点
        // （用户遇到过一次 pdfium.dll 里的 STATUS_BREAKPOINT）。
        // 独立进程里用（比如测试）时，调用方必须先创建一个 `Pdfium`。
        let _ = fns.init_library;

        // 打开文档也会碰 PDFium 全局状态
        let _guard = crate::pdfguard::lock();
        let path = std::ffi::CString::new(pdf.to_string_lossy().as_bytes()).ok()?;
        let pwd = password
            .filter(|p| !p.is_empty())
            .and_then(|p| std::ffi::CString::new(p).ok());
        let pwd_ptr = pwd.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let doc = unsafe { (fns.load_document)(path.as_ptr(), pwd_ptr) };
        if doc.is_null() {
            return None;
        }
        Some(Self {
            fns,
            doc,
            module,
            page: std::cell::RefCell::new(Vec::new()),
        })
    }

    /// 取某一页的句柄（带缓存，最多留 `PAGE_CACHE` 张）。调用方必须已持有 `pdfguard` 锁。
    ///
    /// 连续模式下视口里可能同时有几页，轮流渲；只留一张会来回"关掉再打开"，
    /// 每次 400ms，等于把缓存的好处全吃掉。留 4 张足够。
    fn page(&self, page: usize) -> Option<sys::FpdfPage> {
        let mut cache = self.page.borrow_mut();
        if let Some(i) = cache.iter().position(|(idx, _)| *idx == page) {
            let hit = cache.remove(i);
            let p = hit.1;
            cache.push(hit); // 记成最近使用
            return Some(p);
        }
        let p = unsafe { (self.fns.load_page)(self.doc, page as i32) };
        if p.is_null() {
            return None;
        }
        if cache.len() >= PAGE_CACHE {
            let (_, old) = cache.remove(0);
            if !old.is_null() {
                unsafe { (self.fns.close_page)(old) };
            }
        }
        cache.push((page, p));
        Some(p)
    }

    /// 只给测试看：当前缓存了几张页面句柄。
    #[cfg(test)]
    pub fn cached_page_count(&self) -> usize {
        self.page.borrow().len()
    }

    /// 页面尺寸（点）与自带旋转（0..3）。
    pub fn page_size(&self, page: usize) -> Option<(f32, f32, i32)> {
        let _guard = crate::pdfguard::lock();
        let p = self.page(page)?;
        unsafe {
            Some((
                (self.fns.get_page_width)(p),
                (self.fns.get_page_height)(p),
                (self.fns.get_page_rotation)(p),
            ))
        }
    }

    /// 整页渲染拆成若干横条：每条约 0.6MP，渲一条放一次锁。
    ///
    /// 为什么不整页一次渲：一张密集图纸整页要好几秒，全局锁一占就是几秒，
    /// 期间用户正等的区域图/缩略图全排队（"清晰化中很慢"就是这么来的）。
    /// 拆开后单次占用 0.1~0.3 秒，区域图随时能插进来。
    ///
    /// `abort()` 返回 true 表示有更新的请求，提前放弃。
    pub fn render_page_strips(
        &self,
        page: usize,
        width_px: i32,
        abort: &dyn Fn() -> bool,
    ) -> Option<egui::ColorImage> {
        let mut strips: Vec<(usize, egui::ColorImage)> = Vec::new();
        let (w, h) = self.render_page_strips_streamed(
            page,
            width_px,
            abort,
            &mut |y, _h, _total_h, img| {
                strips.push((y as usize, img.clone()));
                true
            },
        )?;
        let mut pixels = vec![egui::Color32::WHITE; (w as usize) * (h as usize)];
        for (y, img) in strips {
            let base = y * (w as usize);
            let len = img.pixels().len();
            if base + len <= pixels.len() {
                pixels[base..base + len].copy_from_slice(img.pixels());
            }
        }
        Some(egui::ColorImage::new([w as usize, h as usize], pixels))
    }

    /// 流式分条：每条渲完立刻交给 `on_strip(y, h, total_h, img)`，不在 CPU 上攒整幅。
    /// 返回 `Some((宽, 高))`；`on_strip` 返回 `false` 或 `abort()` 为真时提前放弃（返回 None）。
    pub fn render_page_strips_streamed(
        &self,
        page: usize,
        width_px: i32,
        abort: &dyn Fn() -> bool,
        on_strip: &mut dyn FnMut(i32, i32, i32, &egui::ColorImage) -> bool,
    ) -> Option<(i32, i32)> {
        // page_size 给的是**显示尺寸**（pdfium 的 FPDF_GetPageWidth 已经算上 /Rotate），
        // 所以下面的条带也都在显示坐标系里切，render_region 负责把旋转叠进矩阵。
        let (pw, ph, _rot) = self.page_size(page)?;
        if pw <= 0.0 || ph <= 0.0 {
            return None;
        }
        let width_px = width_px.max(1);
        let height_px = ((width_px as f32) * ph / pw).round().max(1.0) as i32;

        // 每条带 0.6MP。**别切太碎**：每次 render_region 都会把页面内容走一遍，
        // 6 条就是 6 倍开销（实测 980 宽的 A2 页：1 条 2.7s，6 条 4.4s）。
        // "首次放大慢"改用缩放防抖解决（见 `request_single`），不靠切碎条带。
        // 低配/慢机（2~4 线程、8GB 内存）降到 0.35MP：单次占锁更短。
        let strip_px: i32 = if crate::mem::slow_machine() { 350_000 } else { 600_000 };
        let strip = ((strip_px / width_px) as i32).max(64);
        let mut y = 0i32;
        while y < height_px {
            if abort() {
                return None;
            }
            // 有区域图在等就先让它渲（用户正盯着那一块）
            for _ in 0..600 {
                if !crate::pdfguard::urgent() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let h = strip.min(height_px - y);
            let region = Region {
                x: 0.0,
                y: (y as f32) * ph / height_px as f32,
                w: pw,
                h: (h as f32) * ph / height_px as f32,
            };
            let img = self.render_region(page, region, width_px, h)?;
            if img.resolution() != [width_px as usize, h as usize] {
                return None;
            }
            if !on_strip(y, h, height_px, &img) {
                return None;
            }
            y += h;
        }
        Some((width_px, height_px))
    }

    pub fn page_count(&self) -> i32 {
        // 与其它线程的 PDFium 调用串行（见 pdfguard）
        let _guard = crate::pdfguard::lock();
        unsafe { (self.fns.get_page_count)(self.doc) }
    }

    /// 渲染一块区域到 `out_w × out_h` 的位图（调用方保证长宽比与区域一致）。
    pub fn render_region(
        &self,
        page: usize,
        region: Region,
        out_w: i32,
        out_h: i32,
    ) -> Option<egui::ColorImage> {
        if out_w < 1 || out_h < 1 || region.w <= 0.0 || region.h <= 0.0 {
            return None;
        }
        // 与其它线程的 PDFium 调用串行（见 pdfguard）
        let _guard = crate::pdfguard::lock();
        let page_handle = self.page(page)?;

        let mut buf = vec![0xFFu8; (out_w as usize) * (out_h as usize) * 4];
        let bitmap = unsafe {
            (self.fns.bitmap_create_ex)(
                out_w,
                out_h,
                sys::FPDF_BITMAP_BGRA,
                buf.as_mut_ptr().cast(),
                out_w * 4,
            )
        };
        if bitmap.is_null() {
            return None;
        }

        let sx = out_w as f32 / region.w;
        let sy = out_h as f32 / region.h;
        // **实测**（`KURISU_REGION_ROT` 对照过四个方向，见 ADR-37）：
        //
        // 1. `...WithMatrix` 的"页面坐标"是 y 向下、原点左上、**已经算上 `/Rotate`**。
        //    用这一条直线映射去打一份 `/Rotate 90` 的图纸，输出和 pdfium-render 自动
        //    旋转的结果逐像素相同（mean diff 0.00）；自己再叠一次旋转反而错 90°。
        // 2. 所以 `region` 只需要按"显示尺寸"给的坐标直接线性映射即可，
        //    **不要**自己去处理页面旋转。
        //
        // （老代码以为这个接口不转，遇到 rot != 0 直接放弃——那才是"这类图纸放大不清"的根因。）
        let matrix = sys::Matrix {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: -region.x * sx,
            f: -region.y * sy,
        };
        let clip = sys::RectF {
            left: 0.0,
            top: 0.0,
            right: out_w as f32,
            bottom: out_h as f32,
        };

        unsafe {
            (self.fns.render_with_matrix)(bitmap, page_handle, &matrix, &clip, 0);
            (self.fns.bitmap_destroy)(bitmap);
        }

        // BGRA -> RGBA
        for px in buf.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        Some(egui::ColorImage::from_rgba_unmultiplied(
            [out_w as usize, out_h as usize],
            &buf,
        ))
    }
}

impl Drop for PdfFfi {
    fn drop(&mut self) {
        let _guard = crate::pdfguard::lock();
        for (_, p) in std::mem::take(&mut *self.page.borrow_mut()) {
            if !p.is_null() {
                unsafe { (self.fns.close_page)(p) };
            }
        }
        unsafe { (self.fns.close_document)(self.doc) };
        // 释放 `open` 里 `LoadLibraryW` 多拿的那一次引用计数（否则每次换文档只增不减）
        unsafe { sys::FreeLibrary(self.module) };
    }
}

use std::os::windows::ffi::OsStrExt;

#[cfg(test)]
pub(crate) fn best_diff(
    img: &image::RgbaImage,
    x: u32,
    y: u32,
    a: egui::Color32,
) -> i32 {
    // 3×3 邻域取最小差：位图高度按长宽比取整，会差半个像素，不能要求逐像素对齐
    let mut best = i32::MAX;
    for dy in -1i32..=1 {
        for dx in -1i32..=1 {
            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
            if nx < 0 || ny < 0 || nx >= img.width() as i32 || ny >= img.height() as i32 {
                continue;
            }
            let b = img.get_pixel(nx as u32, ny as u32).0;
            let d = (a.r() as i32 - b[0] as i32)
                .abs()
                .max((a.g() as i32 - b[1] as i32).abs())
                .max((a.b() as i32 - b[2] as i32).abs());
            best = best.min(d);
        }
    }
    if best == i32::MAX { 0 } else { best }
}

#[cfg(test)]
/// 测试共用的 Pdfium 实例：**永不析构**。
///
/// `Pdfium` 的 Drop 会调 `FPDF_DestroyLibrary`。测试并行跑，谁先结束谁把库拆了，
/// 其它测试就会 STATUS_ACCESS_VIOLATION（本文件踩过一次）。所以这里刻意泄漏。
fn pdfium_shared(dll: &std::path::Path) -> &'static pdfium_render::prelude::Pdfium {
    static ONCE: std::sync::OnceLock<&'static pdfium_render::prelude::Pdfium> =
        std::sync::OnceLock::new();
    ONCE.get_or_init(|| {
        Box::leak(Box::new(pdfium_render::prelude::Pdfium::new(
            pdfium_render::prelude::Pdfium::bind_to_library(dll).unwrap(),
        )))
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    fn pdfium_path() -> Option<std::path::PathBuf> {
        if let Ok(p) = std::env::var("PDFIUM_LIB_PATH") {
            let p = std::path::PathBuf::from(p);
            if p.exists() {
                return Some(p);
            }
        }
        let dev = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lib/bin/pdfium.dll");
        dev.exists().then_some(dev)
    }

    /// 分块拼出来的整页必须和 pdfium-render 的整页渲染基本一致（有接缝就会崩坏）。
    #[test]
    #[ignore = "needs pdfium.dll"]
    fn chunked_page_matches_full_render() {
        let Some(dll) = pdfium_path() else {
            eprintln!("跳过：没有 pdfium.dll");
            return;
        };
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !fixture.exists() {
            eprintln!("跳过：没有测试 PDF");
            return;
        }
        // PDFium 是全局单例：测试并行跑时，这里也必须和别处的调用串行
        let img = {
            let _guard = crate::pdfguard::lock();
            let pdfium = crate::pdfffi::pdfium_shared(&dll);
            let doc = pdfium.load_pdf_from_file(fixture.to_str().unwrap(), None).unwrap();
            let out = doc
                .pages()
                .get(0)
                .unwrap()
                .render_with_config(
                    &pdfium_render::prelude::PdfRenderConfig::new().set_target_width(900),
                )
                .unwrap()
                .as_image()
                .unwrap()
                .to_rgba8();
            out
        };

        let ffi = match PdfFfi::open(&dll, &fixture, None) {
            Some(f) => f,
            None => return,
        };
        let strips = ffi.render_page_strips(0, 900, &|| false).expect("分块渲染失败");
        assert_eq!(
            (strips.resolution()[0] as u32, strips.resolution()[1] as u32),
            (img.width(), img.height()),
            "尺寸不一致"
        );
        // 只统计有内容的像素；接缝错位会让均值飙上去
        let (mut sum, mut n) = (0i64, 0i64);
        for y in 0..img.height() {
            for x in 0..img.width() {
                let a = strips[(x as usize, y as usize)];
                let b = img.get_pixel(x, y).0;
                let blank = a.r() > 200
                    && a.g() > 200
                    && a.b() > 200
                    && b[0] > 200
                    && b[1] > 200
                    && b[2] > 200;
                if blank {
                    continue;
                }
                let d = (a.r() as i32 - b[0] as i32)
                    .abs()
                    .max((a.g() as i32 - b[1] as i32).abs())
                    .max((a.b() as i32 - b[2] as i32).abs());
                sum += d as i64;
                n += 1;
            }
        }
        let mean = sum as f64 / n.max(1) as f64;
        eprintln!("分块 vs 整页：mean={mean:.2}（有内容的像素）");
        assert!(n > 1000, "这块区域几乎没内容，测不出接缝");
        assert!(mean < 6.0, "分块拼接和整页渲染差别太大：{mean:.2}");
    }

    /// 同一页反复渲染必须复用页面句柄：`FPDF_LoadPage` 在密集图纸上单次要 400ms，
    /// 每次渲染都重开就等于把 99% 的时间花在建页面对象上（实测提速 ~20 倍）。
    #[test]
    #[ignore = "needs pdfium.dll"]
    fn page_hands_are_cached_per_document() {
        let Some(dll) = pdfium_path() else {
            eprintln!("跳过：没有 pdfium.dll");
            return;
        };
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !fixture.exists() {
            eprintln!("跳过：没有测试 PDF");
            return;
        }
        let _pdfium = crate::pdfffi::pdfium_shared(&dll);
        let Some(ffi) = PdfFfi::open(&dll, &fixture, None) else {
            eprintln!("跳过：FFI 打不开");
            return;
        };
        assert_eq!(ffi.cached_page_count(), 0, "刚打开时不该有页面句柄");

        let region = Region { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        assert!(ffi.render_region(0, region, 80, 80).is_some());
        assert_eq!(ffi.cached_page_count(), 1, "渲一页之后应该缓存一条");

        // 同一页再渲几次：句柄数不变（复用了）
        for _ in 0..3 {
            assert!(ffi.render_region(0, region, 80, 80).is_some());
        }
        assert_eq!(ffi.cached_page_count(), 1, "同一页不该重复建句柄");

        // 换一页：缓存里变成两条，两页都留着（连续模式要来回渲）
        assert!(ffi.render_region(1, region, 80, 80).is_some());
        assert_eq!(ffi.cached_page_count(), 2);
        assert!(ffi.render_region(0, region, 80, 80).is_some());
        assert_eq!(ffi.cached_page_count(), 2, "回来渲第 0 页时不该重新建");

        // `page_size` 也走同一份缓存
        let _ = ffi.page_size(0);
        assert_eq!(ffi.cached_page_count(), 2);
    }

    /// 带 `/Rotate` 的页面：区域渲染必须和 pdfium-render 自动转出来的结果一致。
    ///
    /// 以前这里会直接拒绝（矩阵不处理旋转），于是这类图纸的深度放大只能退回整页渲染，
    /// 放大到像素上限之后就越看越糊。
    #[test]
    #[ignore = "needs pdfium.dll"]
    fn rotated_page_region_matches_rotated_full_render() {
        let Some(dll) = pdfium_path() else {
            eprintln!("跳过：没有 pdfium.dll");
            return;
        };
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_rot90.pdf");
        if !fixture.exists() {
            eprintln!("跳过：没有 test_rot90.pdf");
            return;
        }
        // 必须先由 pdfium-render 初始化库（见 `open` 里的说明）
        let _pdfium = crate::pdfffi::pdfium_shared(&dll);

        let (dw, dh, img) = {
            let _guard = crate::pdfguard::lock();
            let pdfium = crate::pdfffi::pdfium_shared(&dll);
            let doc = pdfium.load_pdf_from_file(fixture.to_str().unwrap(), None).unwrap();
            let page = doc.pages().get(0).unwrap();
            let size = (page.width().value, page.height().value);
            let img = page
                .render_with_config(
                    &pdfium_render::prelude::PdfRenderConfig::new().set_target_width(400),
                )
                .unwrap()
                .as_image()
                .unwrap()
                .to_rgba8();
            (size.0, size.1, img)
        };
        let (fw, fh) = (img.width() as i32, img.height() as i32);

        let Some(ffi) = PdfFfi::open(&dll, &fixture, None) else {
            eprintln!("跳过：FFI 打不开");
            return;
        };
        let (pw, ph, rot) = ffi.page_size(0).expect("读不到页面尺寸");
        assert_eq!(rot % 4, 1, "/Rotate 90 应该读成 1");
        // pdfium 报的宽高就是显示尺寸（已经按 /Rotate 换过）
        assert!(
            (pw - dw).abs() < 0.5 && (ph - dh).abs() < 0.5,
            "page_size 应该是显示尺寸：{pw}x{ph} vs {dw}x{dh}"
        );
        // 显示尺寸必须是横向的（A4 竖版纸 + /Rotate 90）
        assert!(pw > ph, "旋转后的页面应该是横向：{pw}x{ph}");

        // 只统计**有内容**的像素（两边都接近白就跳过）：整页大面积留白，
        // 把白底也算进平均值的话，旋转错 90° 都能"看起来差不多"（这次就踩了这个坑）。
        let mean_diff = |a: &egui::ColorImage| -> (f64, i64) {
            let (mut sum, mut n) = (0i64, 0i64);
            for y in 1..fh - 1 {
                for x in 1..fw - 1 {
                    let r = img.get_pixel(x as u32, y as u32).0;
                    let p = a[(x as usize, y as usize)];
                    let blank = r[0] > 235 && r[1] > 235 && r[2] > 235
                        && p.r() > 235 && p.g() > 235 && p.b() > 235;
                    if blank {
                        continue;
                    }
                    let d = best_diff(&img, x as u32, y as u32, p);
                    sum += d as i64;
                    n += 1;
                }
            }
            (sum as f64 / n.max(1) as f64, n)
        };

        // 整页区域渲染（显示坐标系）对上自动旋转的整页渲染
        let whole = Region { x: 0.0, y: 0.0, w: pw, h: ph };
        let ours = ffi.render_region(0, whole, fw, fh).expect("旋转页面的区域渲染失败");
        let (mean, n) = mean_diff(&ours);
        eprintln!("/Rotate 90 整页：mean={mean:.2}（有内容像素 {n}）");
        assert!(n > 200, "这份图纸内容太少，测不出方向：{n}");
        assert!(mean < 8.0, "旋转后的区域渲染和整页渲染差太多：mean={mean:.2}");

        // 分块整页渲染（会走同一套矩阵，但按条带切）也要对得上
        let strips = ffi
            .render_page_strips(0, fw, &|| false)
            .expect("旋转页面的分块渲染失败");
        assert_eq!(strips.resolution(), [fw as usize, fh as usize], "分块渲染尺寸不对");
        let (mean2, _) = mean_diff(&strips);
        eprintln!("/Rotate 90 分块：mean={mean2:.2}");
        assert!(mean2 < 8.0, "分块渲染和整页渲染差太多：mean={mean2:.2}");

        // 局部区域：取右下角一块，内容方向和位置都要对
        let region = Region {
            x: pw * 0.35,
            y: ph * 0.25,
            w: pw * 0.4,
            h: ph * 0.5,
        };
        let out = ffi
            .render_region(0, region, (fw as f32 * 0.4) as i32, (fh as f32 * 0.5) as i32)
            .expect("旋转页面的子区域渲染失败");
        let (mut sum, mut n) = (0i64, 0i64);
        for y in 1..(out.resolution()[1] as i32) - 1 {
            for x in 1..(out.resolution()[0] as i32) - 1 {
                let p = out[(x as usize, y as usize)];
                let d = best_diff(
                    &img,
                    ((fw as f32 * 0.35) as i32 + x) as u32,
                    ((fh as f32 * 0.25) as i32 + y) as u32,
                    p,
                );
                sum += d as i64;
                n += 1;
            }
        }
        let mean3 = sum as f64 / n.max(1) as f64;
        eprintln!("/Rotate 90 子区域：mean={mean3:.2}");
        assert!(mean3 < 4.0, "旋转页面的子区域对不上：mean={mean3:.2}");
    }

    #[test]
    fn region_clamps_and_covers() {
        let r = Region {
            x: -10.0,
            y: 5.0,
            w: 100.0,
            h: 50.0,
        };
        let c = r.clamp_to(80.0, 100.0).unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (0.0, 5.0, 80.0, 50.0));
        assert!(Region { x: 0.0, y: 0.0, w: 80.0, h: 60.0 }.covers(&c, 0.0));
        assert!(!Region { x: 0.0, y: 0.0, w: 40.0, h: 60.0 }.covers(&c, 0.0));
        assert!(r.clamp_to(0.0, 0.0).is_none(), "空区域要丢掉");
    }

    /// 关键验证：区域渲染必须和"整页渲染的对应裁剪"一致。
    /// 只在**有内容的像素**上比较（白底会稀释误差），并验证 y 方向搞反会明显变差。
    #[test]
    #[ignore = "needs pdfium.dll"]
    fn region_render_matches_full_page_crop() {
        let Some(dll) = pdfium_path() else {
            eprintln!("跳过：没有 pdfium.dll");
            return;
        };
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_bookmarks.pdf");
        if !fixture.exists() {
            eprintln!("跳过：没有测试 PDF");
            return;
        }
        let ((pw, ph), img) = {
            let _guard = crate::pdfguard::lock();
            let pdfium = crate::pdfffi::pdfium_shared(&dll);
            let doc = pdfium.load_pdf_from_file(fixture.to_str().unwrap(), None).unwrap();
            let page = doc.pages().get(0).unwrap();
            let size = (page.width().value, page.height().value);
            let img = page
                .render_with_config(
                    &pdfium_render::prelude::PdfRenderConfig::new().set_target_width(480),
                )
                .unwrap()
                .as_image()
                .unwrap()
                .to_rgba8();
            (size, img)
        };
        let (fw, fh) = (img.width(), img.height());

        let Some(ffi) = PdfFfi::open(&dll, &fixture, None) else {
            eprintln!("跳过：FFI 打不开");
            return;
        };

        // 整页：和 pdfium-render 的整页渲染比
        let whole = Region { x: 0.0, y: 0.0, w: pw, h: ph };
        let ours = ffi.render_region(0, whole, fw as i32, fh as i32).expect("整页渲染失败");

        let mean_of = |flip: bool| -> f64 {
            let (mut sum, mut n) = (0i64, 0i64);
            for y in 0..fh {
                for x in 0..fw {
                    let a = ours[(x as usize, y as usize)];
                    let yy = if flip { fh - 1 - y } else { y };
                    let b = img.get_pixel(x, yy).0;
                    // 只统计"有内容"的像素：两边都接近白就不算
                    let blank = a.r() > 200 && a.g() > 200 && a.b() > 200
                        && b[0] > 200 && b[1] > 200 && b[2] > 200;
                    if blank {
                        continue;
                    }
                    sum += (a.r() as i32 - b[0] as i32)
                        .abs()
                        .max((a.g() as i32 - b[1] as i32).abs())
                        .max((a.b() as i32 - b[2] as i32).abs()) as i64;
                    n += 1;
                }
            }
            sum as f64 / n.max(1) as f64
        };
        let good = mean_of(false);
        let flipped = mean_of(true);
        eprintln!("整页：正常={good:.2} y翻转={flipped:.2}");
        assert!(good < 6.0, "区域渲染和整页渲染差太多：{good:.2}");
        assert!(flipped > good + 8.0, "y 翻过来也没变差？说明这块区域没内容，测不出方向");

        // 子区域：内容和整页对应位置对得上
        let region = Region { x: pw * 0.05, y: ph * 0.05, w: pw * 0.5, h: ph * 0.4 };
        let out = ffi
            .render_region(0, region, (fw as f32 * 0.5) as i32, (fh as f32 * 0.4) as i32)
            .expect("区域渲染失败");
        let (ocx, ocy) = (
            (fw as f32 * 0.05) as i32,
            (fh as f32 * 0.05) as i32,
        );
        let (mut sum, mut n) = (0i64, 0i64);
        for y in 1..(out.resolution()[1] as i32) - 1 {
            for x in 1..(out.resolution()[0] as i32) - 1 {
                let a = out[(x as usize, y as usize)];
                let d = best_diff(&img, (ocx + x) as u32, (ocy + y) as u32, a);
                sum += d as i64;
                n += 1;
            }
        }
        let mean = sum as f64 / n.max(1) as f64;
        eprintln!("子区域：mean={mean:.2}");
        assert!(mean < 3.0, "区域渲染和整页裁剪差别太大：mean={mean:.2}");
    }
}

#[cfg(test)]
mod perf_probe {
    use super::*;
    #[test]
    #[ignore]
    fn two_renders_same_page() {
        if std::env::var("KURISU_PERF_PDF").is_err() {
            return;
        }
        let dll = std::env::var("PDFIUM_LIB_PATH")
            .ok()
            .map(std::path::PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lib/bin/pdfium.dll")
            });
        let pdf = std::path::PathBuf::from(std::env::var("KURISU_PERF_PDF").unwrap());
        // 先让 pdfium-render 初始化库（我们的 FFI 故意不初始化）
        let _pdfium = crate::pdfffi::pdfium_shared(&dll);
        let ffi = PdfFfi::open(&dll, &pdf, None).expect("open");
        let r = Region { x: 700.0, y: 1100.0, w: 130.0, h: 90.0 };
        for i in 0..3 {
            let t = std::time::Instant::now();
            let img = ffi.render_region(0, r, 1230, 853).expect("render");
            eprintln!("第 {i} 次区域渲染：{}ms（{}x{}）", t.elapsed().as_millis(), img.resolution()[0], img.resolution()[1]);
        }
        // 对比：同样尺寸的整页渲染
        let t = std::time::Instant::now();
        let whole = Region { x: 0.0, y: 0.0, w: 1684.0, h: 2384.0 };
        let _ = ffi.render_region(0, whole, 1684, 2384).expect("render");
        eprintln!("整页 1684px：{}ms", t.elapsed().as_millis());
    }
}
