//! 插入图片的本体存放。
//!
//! 侧车只记一个内容哈希，图片本体放在 `<pdf 名>.kurisu-assets/<哈希>.png`。
//! 为什么不塞进侧车（base64）：一张照片就能把 JSON 撑到几十 MB，标注列表、
//! 撤销快照、自动保存全都跟着变慢。为什么用内容哈希当文件名：
//! 用路径的话，用户把图挪个位置/改个名，旧标注就全变成红叉；哈希是"内容"，永远对得上。

use std::path::{Path, PathBuf};

/// 某份 PDF 的图片目录：`<目录>/<文件名>.kurisu-assets/`
pub fn dir_for(pdf: &Path) -> PathBuf {
    let stem = pdf
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let dir = pdf.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    dir.join(format!("{stem}.kurisu-assets"))
}

/// 内容哈希（FNV-1a 64 位，够用且不用引依赖）：同名文件内容不同也不会串。
pub fn hash_bytes(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// 存一张图（会先解码验证、再统一编码成 PNG）。返回内容哈希。
pub fn store(pdf: &Path, bytes: &[u8]) -> Result<String, String> {
    // 先解码：坏图/不支持的格式在插入那一刻就说清楚，别等到画的时候变空白
    let img = image::load_from_memory(bytes).map_err(|e| format!("这张图读不出来：{e}"))?;
    let dir = dir_for(pdf);
    std::fs::create_dir_all(&dir).map_err(|e| format!("建不了图片目录：{e}"))?;
    // 统一转 PNG 再存：JPEG/WebP/BMP 进来都一样，导出 PDF 时也只处理一种格式
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("转 PNG 失败：{e}"))?;
    let hash = hash_bytes(&png);
    let path = dir.join(format!("{hash}.png"));
    if !path.exists() {
        std::fs::write(&path, &png).map_err(|e| format!("写图片失败：{e}"))?;
    }
    Ok(hash)
}

/// 读一张图的原始像素（RGBA8）。
pub fn load_rgba(pdf: &Path, hash: &str) -> Option<(usize, usize, Vec<u8>)> {
    let path = dir_for(pdf).join(format!("{hash}.png"));
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    Some((w, h, img.into_raw()))
}

/// 读一张图，按"正片叠底"的意思处理：白底变透明。
///
/// 屏幕上没法对两张纹理做逐像素相乘（epaint 只做"纹理 × 顶点色"），
/// 所以用"白底透明"来近似正片叠底——纸是白的，白的地方乘上去本来就等于没变。
/// 纯线稿（图章、扫描件、截图）用这个近似肉眼看不出来；
/// 真·相乘留给写回 PDF 时的 `/BM /Multiply`。
pub fn multiply_rgba(_w: usize, _h: usize, rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for i in (0..out.len()).step_by(4) {
        let (r, g, b, a) = (
            out[i] as u32,
            out[i + 1] as u32,
            out[i + 2] as u32,
            out[i + 3] as u32,
        );
        // 只把**接近白**的地方挖掉，其余保持不透明。
        //
        // 早先按 "1 - 亮度" 当 alpha，结果红线也变成半透明，压在纸上就发白发粉；
        // 真正的正片叠底只让白的地方消失（白乘任何颜色等于没变），
        // 所以这里用一个"白到 240 开始变透、到 255 全透"的窄坡道。
        let lum = (r * 299 + g * 587 + b * 114) / 1000; // 0..255
        let ramp = ((240.0 - lum as f32) / 15.0).clamp(0.0, 1.0);
        let keep = (ramp * a as f32) as u32;
        out[i + 3] = keep.min(255) as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_pdf(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kurisu_asset_{}_{}.pdf", std::process::id(), name))
    }

    #[test]
    fn store_validates_and_fingerprints_content() {
        let pdf = tmp_pdf("store");
        // 2×2 的红色 PNG
        let mut png = Vec::new();
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();

        let a = store(&pdf, &png).expect("应该能存");
        let b = store(&pdf, &png).expect("同样的内容应该得到同样的哈希");
        assert_eq!(a, b, "同内容同哈希，不会存两份");
        assert_eq!(a.len(), 16);
        assert!(dir_for(&pdf).join(format!("{a}.png")).exists());

        let (w, h, rgba) = load_rgba(&pdf, &a).expect("应该能读回");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);

        // 坏数据要说人话，而不是静默失败
        assert!(store(&pdf, b"not an image").is_err());
        let _ = std::fs::remove_dir_all(dir_for(&pdf));
    }

    #[test]
    fn multiply_turns_white_into_transparent() {
        // 白、黑、半灰
        let rgba = vec![
            255, 255, 255, 255, // 纯白
            0, 0, 0, 255, // 纯黑
            128, 128, 128, 255, // 中灰
            250, 250, 250, 255, // 近白
            200, 30, 30, 255, // 深红（不该被挖掉）
        ];
        let out = multiply_rgba(5, 1, &rgba);
        assert_eq!(out[3], 0, "白底要透出去，才能露出底图");
        assert_eq!(out[7], 255, "黑线保持不透明");
        assert_eq!(out[11], 255, "中灰也是实色（真·正片叠底里它不该变淡）");
        assert!(out[15] < 200, "近白要半透：{}", out[15]);
        assert_eq!(out[19], 255, "有颜色的图章要保持原色，别被alpha冲淡");
    }

    #[test]
    fn asset_dir_sits_next_to_the_pdf() {
        let d = dir_for(Path::new("C:/drawings/L116.pdf"));
        assert!(d.ends_with("L116.kurisu-assets"));
        assert_eq!(d.parent().unwrap(), Path::new("C:/drawings"));
    }
}
