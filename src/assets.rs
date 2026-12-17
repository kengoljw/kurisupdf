//! 插入图片的本体存放。
//! 侧车只记内容哈希，图片本体存 <pdf 名>.kurisu-assets/<哈希>.png；不塞进侧车避免 JSON 膨胀拖慢撤销/自动保存，按内容哈希命名避免移动/改名失联。

use std::path::{Path, PathBuf};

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
    // 先解码验证、再统一转 PNG 存：坏图当场报错，导出 PDF 也只处理一种格式。
    let img = image::load_from_memory(bytes).map_err(|e| format!("这张图读不出来：{e}"))?;
    let dir = dir_for(pdf);
    std::fs::create_dir_all(&dir).map_err(|e| format!("建不了图片目录：{e}"))?;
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

pub fn load_rgba(pdf: &Path, hash: &str) -> Option<(usize, usize, Vec<u8>)> {
    let path = dir_for(pdf).join(format!("{hash}.png"));
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    Some((w, h, img.into_raw()))
}

/// 按「正片叠底」近似处理：白底变透明（epaint 只做纹理×顶点色，不能逐像素相乘；真相乘留给写回 PDF 的 /BM /Multiply）。
pub fn multiply_rgba(_w: usize, _h: usize, rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for i in (0..out.len()).step_by(4) {
        let (r, g, b, a) = (
            out[i] as u32,
            out[i + 1] as u32,
            out[i + 2] as u32,
            out[i + 3] as u32,
        );
        // 只把接近白（240..255）的地方挖成透明：真正的正片叠底只让白消失，否则红线也会发白。
        let lum = (r * 299 + g * 587 + b * 114) / 1000;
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

        assert!(store(&pdf, b"not an image").is_err());
        let _ = std::fs::remove_dir_all(dir_for(&pdf));
    }

    #[test]
    fn multiply_turns_white_into_transparent() {
        let rgba = vec![
            255, 255, 255, 255,
            0, 0, 0, 255,
            128, 128, 128, 255,
            250, 250, 250, 255,
            200, 30, 30, 255,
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
