//! 整页渲染结果的磁盘缓存。
//!
//! **为什么**：密集图纸（K7 那张第 2 页有 48 万个绘图对象）用 PDFium 渲一遍要
//! 4~5 秒，这是库本身的成本，进程内没法再压。但同一份图纸用户一天要开很多次，
//! 窗口大小基本不变——同一页、同一宽度渲出来的位图完全一样，没理由每次重算。
//!
//! 收在这里的图是**底图**（不含注释；注释由界面另画），所以批注改了也不用失效；
//! key 里带文件路径 + 修改时间 + 大小 + 页码 + 宽度，文件被改过自然就换了 key。
//!
//! 格式：`KPC1` + u32 宽 + u32 高 + RGBA8 像素。直接读裸像素，比 PNG 解码快，
//! 1191×842 一页 4 MB；目录超过 [`MAX_BYTES`] 就按修改时间删最旧的。

#![allow(dead_code)]

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::OnceLock;

use eframe::egui::ColorImage;

/// 文件头：`KPC1` + u32 宽 + u32 高（12 字节），后面直接跟 RGBA8。
const HEADER: usize = 12;

const MAGIC: &[u8; 4] = b"KPC1";
/// 缓存目录上限（超过就按最旧删除，删到 80% 为止）
const MAX_BYTES: u64 = 400 * 1024 * 1024;

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("KURISUpdf").join("pagecache"))
}

/// 这一页在这个宽度下的缓存文件路径；文件读不到元信息（不存在）就返回 None。
pub fn slot(pdf: &Path, page: usize, width_px: i32) -> Option<PathBuf> {
    let md = std::fs::metadata(pdf).ok()?;
    let mtime = md
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let mut h = DefaultHasher::new();
    pdf.to_string_lossy().to_lowercase().hash(&mut h);
    mtime.hash(&mut h);
    md.len().hash(&mut h);
    page.hash(&mut h);
    width_px.hash(&mut h);
    Some(cache_dir()?.join(format!("{:016x}.kpc", h.finish())))
}

pub fn load(path: &Path) -> Option<ColorImage> {
    let data = std::fs::read(path).ok()?;
    if data.len() < HEADER || &data[0..4] != MAGIC {
        return None;
    }
    let w = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    let h = u32::from_le_bytes(data[8..12].try_into().ok()?) as usize;
    if w == 0 || h == 0 || data.len() != HEADER + w * h * 4 {
        return None;
    }
    Some(ColorImage::from_rgba_unmultiplied([w, h], &data[HEADER..]))
}

/// 落盘放到单独一条线程：写 4 MB 的位图在机械盘+杀毒扫描下可能要几百毫秒，
/// 渲染线程不能为了存缓存把刚渲好的图晚交给界面。
static WRITER: OnceLock<mpsc::Sender<(PathBuf, ColorImage)>> = OnceLock::new();

fn writer() -> &'static mpsc::Sender<(PathBuf, ColorImage)> {
    WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(PathBuf, ColorImage)>();
        std::thread::Builder::new()
            .name("pagecache-writer".into())
            .spawn(move || {
                while let Ok((path, img)) = rx.recv() {
                    write_one(&path, &img);
                }
            })
            .ok();
        tx
    })
}

/// 交给写线程（图像会克隆一份，4 MB 内存拷贝，1 ms 量级）。
pub fn store(path: PathBuf, img: &ColorImage) {
    let _ = writer().send((path, img.clone()));
}

fn write_one(path: &Path, img: &ColorImage) {
    let Some(dir) = path.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let mut data = Vec::with_capacity(HEADER + img.pixels().len() * 4);
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&(img.resolution()[0] as u32).to_le_bytes());
    data.extend_from_slice(&(img.resolution()[1] as u32).to_le_bytes());
    for p in img.pixels() {
        let [r, g, b, a] = p.to_array();
        data.extend_from_slice(&[r, g, b, a]);
    }
    // 先写临时文件再改名：中途被杀不会留下半张图（半张图会被当成命中）
    let tmp = path.with_extension("kpc.tmp");
    if std::fs::write(&tmp, &data).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
    prune(dir);
}

/// 目录超限就删最旧的，删到 80% 左右；顺手清掉残留的 .tmp。
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut total = 0u64;
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        if !md.is_file() {
            continue;
        }
        let p = e.path();
        if p.extension().is_some_and(|x| x == "tmp") {
            let _ = std::fs::remove_file(&p);
            continue;
        }
        total += md.len();
        files.push((md.modified().unwrap_or(std::time::UNIX_EPOCH), md.len(), p));
    }
    if total <= MAX_BYTES {
        return;
    }
    files.sort_by_key(|(t, _, _)| *t);
    let target = MAX_BYTES / 5 * 4;
    for (_, len, p) in files {
        if total <= target {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}
