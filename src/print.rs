//! 系统打印：Win32 `PrintDlgW` 选打印机 + GDI `StretchDIBits` 逐页输出。
//! 渲染在调用方线程里用 PDFium 做（每页单独拿锁，打印期间界面仍可操作）。

#![cfg(windows)]

use pdfium_render::prelude::*;
use std::ffi::c_void;
use std::path::Path;

#[repr(C)]
struct PrintDlgW {
    l_struct_size: u32,
    hwnd_owner: isize,
    h_dev_mode: isize,
    h_dev_names: isize,
    h_dc: isize,
    flags: u32,
    n_from_page: u16,
    n_to_page: u16,
    n_min_page: u16,
    n_max_page: u16,
    n_copies: u16,
    h_instance: isize,
    l_cust_data: isize,
    lpfn_print_hook: isize,
    lpfn_setup_hook: isize,
    lp_print_template_name: *const u16,
    lp_setup_template_name: *const u16,
    h_print_template: isize,
    h_setup_template: isize,
}

#[repr(C)]
struct DocInfoW {
    cb_size: i32,
    lpsz_doc_name: *const u16,
    lpsz_output: *const u16,
    lpsz_datatype: *const u16,
    fw_type: u32,
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn PrintDlgW(pd: *mut PrintDlgW) -> i32;
    fn CommDlgExtendedError() -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalFree(h: isize) -> isize;
}

#[link(name = "gdi32")]
extern "system" {
    fn GetDeviceCaps(hdc: isize, index: i32) -> i32;
    fn StartDocW(hdc: isize, lpdi: *const DocInfoW) -> i32;
    fn StartPage(hdc: isize) -> i32;
    fn EndPage(hdc: isize) -> i32;
    fn EndDoc(hdc: isize) -> i32;
    fn AbortDoc(hdc: isize) -> i32;
    fn DeleteDC(hdc: isize) -> i32;
    fn SetStretchBltMode(hdc: isize, mode: i32) -> i32;
    fn StretchDIBits(
        hdc: isize,
        x_dest: i32,
        y_dest: i32,
        w_dest: i32,
        h_dest: i32,
        x_src: i32,
        y_src: i32,
        w_src: i32,
        h_src: i32,
        lp_bits: *const c_void,
        lpbmi: *const BitmapInfoHeader,
        usage: u32,
        rop: u32,
    ) -> i32;
}

const PD_RETURNDC: u32 = 0x0000_0100;
const PD_NOPAGENUMS: u32 = 0x0000_0008;
const PD_USEDEVMODECOPIESANDCOLLATE: u32 = 0x0004_0000;

const LOGPIXELSX: i32 = 88;
const LOGPIXELSY: i32 = 90;
const HORZRES: i32 = 8;
const VERTRES: i32 = 10;
const PHYSICALOFFSETX: i32 = 112;
const PHYSICALOFFSETY: i32 = 113;
const HALFTONE: i32 = 4;
const DIB_RGB_COLORS: u32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 弹出系统打印对话框；确认后返回打印机 DC（调用方负责 DeleteDC），取消返回 None。
pub fn choose_printer() -> Option<isize> {
    let mut pd = PrintDlgW {
        l_struct_size: std::mem::size_of::<PrintDlgW>() as u32,
        hwnd_owner: 0,
        h_dev_mode: 0,
        h_dev_names: 0,
        h_dc: 0,
        flags: PD_RETURNDC | PD_NOPAGENUMS | PD_USEDEVMODECOPIESANDCOLLATE,
        n_from_page: 0,
        n_to_page: 0,
        n_min_page: 0,
        n_max_page: 0,
        n_copies: 1,
        h_instance: 0,
        l_cust_data: 0,
        lpfn_print_hook: 0,
        lpfn_setup_hook: 0,
        lp_print_template_name: std::ptr::null(),
        lp_setup_template_name: std::ptr::null(),
        h_print_template: 0,
        h_setup_template: 0,
    };
    let ok = unsafe { PrintDlgW(&mut pd) };
    if ok == 0 {
        let _ = unsafe { CommDlgExtendedError() };
        return None;
    }
    if pd.h_dev_mode != 0 {
        unsafe { GlobalFree(pd.h_dev_mode) };
    }
    if pd.h_dev_names != 0 {
        unsafe { GlobalFree(pd.h_dev_names) };
    }
    if pd.h_dc == 0 {
        None
    } else {
        Some(pd.h_dc)
    }
}

struct DcGuard(isize);
impl Drop for DcGuard {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.0);
        }
    }
}

/// 等比缩放并居中到可打印区域，返回 `(x, y, w, h)`。
pub fn fit_in_area(img_w: i32, img_h: i32, area_w: i32, area_h: i32) -> (i32, i32, i32, i32) {
    let iw = img_w.max(1) as f64;
    let ih = img_h.max(1) as f64;
    let s = (area_w.max(1) as f64 / iw).min(area_h.max(1) as f64 / ih);
    let w = ((iw * s).round() as i32).clamp(1, area_w.max(1));
    let h = ((ih * s).round() as i32).clamp(1, area_h.max(1));
    let x = ((area_w - w) / 2).max(0);
    let y = ((area_h - h) / 2).max(0);
    (x, y, w, h)
}

/// RGBA 顶行在上的图像 → 24bpp BGR 底行在上的 DIB（行按 4 字节对齐）。
pub fn rgba_to_dib_bgr(rgba: &[u8], w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w.max(0) as usize, h.max(0) as usize);
    let stride = (w * 3 + 3) & !3;
    let mut out = vec![0u8; stride * h];
    for y in 0..h {
        let dst_row = h - 1 - y;
        for x in 0..w {
            let src = (y * w + x) * 4;
            let dst = dst_row * stride + x * 3;
            if src + 3 < rgba.len() && dst + 2 < out.len() {
                out[dst] = rgba[src + 2];
                out[dst + 1] = rgba[src + 1];
                out[dst + 2] = rgba[src];
            }
        }
    }
    out
}

/// 把 DIB 顺时针旋转 90°（横向/纵向不匹配时用）。返回新 DIB 与新的 (w, h)。
pub fn rotate_dib_cw(dib: &[u8], w: i32, h: i32) -> (Vec<u8>, i32, i32) {
    let (w, h) = (w.max(0) as usize, h.max(0) as usize);
    if w == 0 || h == 0 {
        return (Vec::new(), h as i32, w as i32);
    }
    let src_stride = (w * 3 + 3) & !3;
    let (nw, nh) = (h, w);
    let dst_stride = (nw * 3 + 3) & !3;
    let mut out = vec![0u8; dst_stride * nh];
    // 原 DIB 是底行在上的；把逻辑像素先当顶行在上的矩阵处理再转回去。
    for dy in 0..nh {
        for dx in 0..nw {
            // 顺时针：dst(dx, dy) = src(sx = dy, sy_top = h - 1 - dx)
            // 转成 DIB 底行坐标：src_row = h - 1 - sy_top = dx
            let sx = dy;
            let src_row = dx;
            let s = src_row * src_stride + sx * 3;
            let dst_row = nh - 1 - dy;
            let d = dst_row * dst_stride + dx * 3;
            if s + 2 < dib.len() && d + 2 < out.len() {
                out[d] = dib[s];
                out[d + 1] = dib[s + 1];
                out[d + 2] = dib[s + 2];
            }
        }
    }
    (out, nw as i32, nh as i32)
}

/// 把已加载的 PDF 逐页渲染并送到打印机。`hdc` 由 `choose_printer` 返回，结束时销毁。
pub fn print_pdf(
    pdfium: &'static Pdfium,
    path: &Path,
    password: Option<&str>,
    hdc: isize,
) -> Result<String, String> {
    let _dc = DcGuard(hdc);
    let dpi_x = unsafe { GetDeviceCaps(hdc, LOGPIXELSX) }.max(72);
    let dpi_y = unsafe { GetDeviceCaps(hdc, LOGPIXELSY) }.max(72);
    let area_w = unsafe { GetDeviceCaps(hdc, HORZRES) }.max(1);
    let area_h = unsafe { GetDeviceCaps(hdc, VERTRES) }.max(1);
    let off_x = unsafe { GetDeviceCaps(hdc, PHYSICALOFFSETX) }.max(0);
    let off_y = unsafe { GetDeviceCaps(hdc, PHYSICALOFFSETY) }.max(0);
    let landscape_printer = area_w > area_h;

    let doc = {
        let _g = crate::pdfguard::lock();
        pdfium
            .load_pdf_from_file(path, password)
            .map_err(|e| format!("打印失败：{e}"))?
    };
    let n = {
        let _g = crate::pdfguard::lock();
        doc.pages().len()
    };
    if n <= 0 {
        return Err("打印失败：文档没有页面".into());
    }

    let name = wide("KURISUpdf");
    let di = DocInfoW {
        cb_size: std::mem::size_of::<DocInfoW>() as i32,
        lpsz_doc_name: name.as_ptr(),
        lpsz_output: std::ptr::null(),
        lpsz_datatype: std::ptr::null(),
        fw_type: 0,
    };
    if unsafe { StartDocW(hdc, &di) } <= 0 {
        return Err("打印失败：无法启动打印任务".into());
    }
    unsafe {
        SetStretchBltMode(hdc, HALFTONE);
    }

    let mut printed = 0usize;
    let mut fail: Option<String> = None;
    for i in 0..n {
        let rendered = {
            let _g = crate::pdfguard::lock();
            let page = match doc.pages().get(i) {
                Ok(p) => p,
                Err(e) => {
                    fail = Some(format!("第 {} 页取不到：{e}", i + 1));
                    break;
                }
            };
            let (pw, ph) = (page.width().value.max(1.0), page.height().value.max(1.0));
            let scale = (dpi_x as f32 / 72.0)
                .min((20_000_000f32 / (pw * ph)).sqrt())
                .min(6000.0 / pw.max(ph));
            let target_w = (pw * scale).round().clamp(32.0, 6000.0) as i32;
            let cfg = PdfRenderConfig::new().set_target_width(target_w);
            page.render_with_config(&cfg)
                .ok()
                .and_then(|b| b.as_image().ok())
                .map(|img| img.to_rgba8())
        };
        let Some(img) = rendered else {
            fail = Some(format!("第 {} 页渲染失败", i + 1));
            break;
        };
        let (w, h) = (img.width() as i32, img.height() as i32);
        let mut dib = rgba_to_dib_bgr(img.as_raw(), w, h);
        let (mut dw, mut dh) = (w, h);
        let img_landscape = w > h;
        if img_landscape != landscape_printer {
            let (r, rw, rh) = rotate_dib_cw(&dib, dw, dh);
            dib = r;
            dw = rw;
            dh = rh;
        }
        if unsafe { StartPage(hdc) } <= 0 {
            fail = Some("打印失败：StartPage 失败".into());
            break;
        }
        let (x, y, sw, sh) = fit_in_area(dw, dh, area_w, area_h);
        let bmi = BitmapInfoHeader {
            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            bi_width: dw,
            bi_height: dh,
            bi_planes: 1,
            bi_bit_count: 24,
            bi_compression: 0,
            bi_size_image: 0,
            bi_x_pels_per_meter: dpi_x,
            bi_y_pels_per_meter: dpi_y,
            bi_clr_used: 0,
            bi_clr_important: 0,
        };
        let drew = unsafe {
            StretchDIBits(
                hdc,
                off_x + x,
                off_y + y,
                sw,
                sh,
                0,
                0,
                dw,
                dh,
                dib.as_ptr() as *const c_void,
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        let ended = unsafe { EndPage(hdc) };
        if drew <= 0 || ended <= 0 {
            fail = Some(format!("第 {} 页输出失败", i + 1));
            break;
        }
        printed += 1;
    }
    if let Some(e) = fail {
        unsafe {
            AbortDoc(hdc);
        }
        return Err(e);
    }
    if unsafe { EndDoc(hdc) } <= 0 {
        return Err("打印失败：EndDoc 失败".into());
    }
    Ok(format!("已打印 {printed} 页"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_centers_and_preserves_aspect() {
        let (x, y, w, h) = fit_in_area(200, 100, 1000, 1000);
        assert_eq!((w, h), (1000, 500));
        assert_eq!((x, y), (0, 250));
        let (_, _, w, h) = fit_in_area(100, 200, 1000, 500);
        assert_eq!((w, h), (250, 500));
    }

    #[test]
    fn bgr_dib_is_bottom_up_and_padded() {
        // 2×2 RGBA，宽 2 像素 → 24bpp 行 6 字节，对齐到 8 字节
        let rgba = [
            255, 0, 0, 255, 0, 255, 0, 255, // 顶行：红、绿
            0, 0, 255, 255, 255, 255, 255, 255, // 底行：蓝、白
        ];
        let dib = rgba_to_dib_bgr(&rgba, 2, 2);
        assert_eq!(dib.len(), 16);
        // DIB 第一行 = 原图底行：蓝(255,0,0) 白(255,255,255)
        assert_eq!(&dib[0..6], &[255, 0, 0, 255, 255, 255]);
        // 第二行 = 原图顶行：红(0,0,255) 绿(0,255,0)
        assert_eq!(&dib[8..14], &[0, 0, 255, 0, 255, 0]);
    }

    #[test]
    fn rotate_swaps_dimensions_and_pixels() {
        // 2×1：左红 右蓝
        let rgba = [255, 0, 0, 255, 0, 0, 255, 255];
        let dib = rgba_to_dib_bgr(&rgba, 2, 1);
        let (r, rw, rh) = rotate_dib_cw(&dib, 2, 1);
        assert_eq!((rw, rh), (1, 2));
        // 顺时针后：上=左(红)，下=右(蓝)；DIB 底行在上 → 第一行是下(蓝)
        let stride = (rw as usize * 3 + 3) & !3;
        assert_eq!(&r[0..3], &[255, 0, 0]);
        assert_eq!(&r[stride..stride + 3], &[0, 0, 255]);
    }
}
