//! 单个文档的状态容器（标签切换时整体换出/换入）。
//!
//! 这些类型原本堆在 `main.rs` 里（一万多行）；它们是**纯数据**，只被
//! `take_doc_state`/`put_doc_state` 整体搬动，所以先搬出来。分阶段拆分的第一步。

use crate::sidebar;
use crate::search;
use crate::textsel;
use crate::{DragState, TextEditor};
use eframe::egui;
use kurisupdf::annotations::{AnnotStore, Pt, Tool};
use kurisupdf::pdfffi::Region;
use pdfium_render::prelude::PdfDocument;
use std::collections::HashMap;
use std::sync::Arc;

/// 页面的一条横条纹理（整页渲染流式上传 / 11.3）。
#[derive(Clone)]
pub(crate) struct StripTex {
    pub(crate) tex: egui::TextureHandle,
    /// 这一条在整页纹理像素坐标里的 y 起点和高度
    pub(crate) y: i32,
    pub(crate) h: i32,
}

/// 已渲染页面的纹理及其对应的渲染宽度。
///
/// 页面按横条存纹理：从磁盘缓存/兜底路径来的整页图就是一条（覆盖整页）；
/// 流式分条渲染时每条渲完立刻上传一条，CPU 上不再攒整幅大图。
pub(crate) struct PageTex {
    pub(crate) width_px: i32,
    pub(crate) height_px: i32,
    pub(crate) strips: Vec<StripTex>,
    /// 页面原始像素（吸管取色 + **全分辨率**像素吸附；不做降采样）
    ///
    /// 只给**当前页**留一份：这是位图的第二份拷贝，几十页都留着会翻倍吃内存，
    /// 而吸附/吸管只在当前页用。缺了会按需补渲一次（见 `color_refill`）。
    pub(crate) color: Option<std::sync::Arc<egui::ColorImage>>,
}

impl PageTex {
    /// 整页一张纹理（一条横条覆盖整页）。
    pub(crate) fn single(
        tex: egui::TextureHandle,
        width_px: i32,
        height_px: i32,
        color: Option<std::sync::Arc<egui::ColorImage>>,
    ) -> Self {
        Self {
            width_px,
            height_px,
            strips: vec![StripTex {
                tex,
                y: 0,
                h: height_px.max(1),
            }],
            color,
        }
    }

    /// 整页纹理是否还是单张（正片叠底要按单个纹理 id 采样）。
    pub(crate) fn single_tex_id(&self) -> Option<egui::TextureId> {
        if self.strips.len() == 1 && self.strips[0].y == 0 && self.strips[0].h >= self.height_px {
            Some(self.strips[0].tex.id())
        } else {
            None
        }
    }
}

/// 深度放大时的一块区域图：只覆盖页面的一部分，按屏幕像素 1:1 渲染。
pub(crate) struct RegionTex {
    /// 覆盖页面的哪一块（点，左上原点、未旋转页面坐标）
    pub(crate) region: Region,
    pub(crate) width_px: i32,
    pub(crate) tex: egui::TextureHandle,
    /// 区域原图（当前页才留）：吸附用，1 纹理像素 ≈ 1 屏幕像素，比整页图准得多
    pub(crate) color: Option<std::sync::Arc<egui::ColorImage>>,
}

/// 放大镜用的高分辨率小块（单独一条渲染线程，见 `paint_loupe`）。
///
/// 放大镜是 6 倍放大：拿 1:1 屏幕像素的整页图/区域图去放大 6 倍，看到的
/// 就是一团糊，标定时根本判不准落点。所以单独渲一小块（几平方点），
/// 按 6 倍屏幕像素出图。
pub(crate) struct LoupeTex {
    /// 哪一页、哪一代文档（换文档就作废）
    pub(crate) page: usize,
    pub(crate) gen: u64,
    /// 覆盖页面哪一块（与 `Region` 一样是图像坐标：左上原点、y 向下）
    pub(crate) region: Region,
    pub(crate) width_px: i32,
    pub(crate) tex: egui::TextureHandle,
}

/// 内存里的工作副本。
///
/// 页面编辑（插入/删除/提取/旋转/换序）全部只改它，**绝不碰用户的原文件**；
/// 只有点「保存」或「另存为」才真正写盘。
/// 给 pdfium 显示的是一份临时镜像（系统临时目录），同样不碰原文件。
pub(crate) struct WorkingDoc {
    pub(crate) doc: lopdf::Document,
    /// pdfium 读的镜像文件（临时目录里，切标签/关闭时删掉）
    pub(crate) temp: std::path::PathBuf,
    /// 有没有未保存的页面改动
    pub(crate) dirty: bool,
}

/// 一个文档的全部状态。切换标签时整体「换出/换入」，
/// 这样所有既有逻辑照旧操作 `self.xxx`，不用把每个字段改成 `self.doc.xxx`。
pub(crate) struct DocState {
    pub(crate) doc: Option<Arc<PdfDocument<'static>>>,
    pub(crate) doc_path: Option<std::path::PathBuf>,
    pub(crate) page_index: usize,
    pub(crate) page_count: usize,
    pub(crate) page_dims: Vec<(f32, f32)>,
    /// 哪些页的尺寸是真问过 pdfium 的（其余按第一页估，翻到再取准）
    pub(crate) dims_known: Vec<bool>,
    /// 哪些页的 PDF 自带标注已经读过（懒加载）
    pub(crate) pdf_annots_scanned: std::collections::HashSet<usize>,
    pub(crate) scale: f32,
    pub(crate) offset: egui::Vec2,
    pub(crate) scroll_y: f32,
    pub(crate) page_textures: HashMap<usize, PageTex>,
    /// 流式分条渲染的暂存区（收齐整页后才挪进 `page_textures`）
    pub(crate) streaming_page: HashMap<usize, PageTex>,
    pub(crate) requested: HashMap<usize, i32>,
    pub(crate) sidebar: sidebar::Sidebar,
    pub(crate) continuous_mode: bool,
    pub(crate) search: search::SearchState,
    pub(crate) annot: AnnotStore,
    pub(crate) text_editor: Option<TextEditor>,
    pub(crate) calib_first: Option<(usize, Pt)>,
    /// 按参考点缩放：正在点选的三步（基点 → 参考点 1 → 参考点 2）
    pub(crate) scale_ref: Option<crate::ScaleRefPick>,
    pub(crate) calib_dialog: Option<(usize, Pt, Pt, String)>,
    pub(crate) save_path: Option<std::path::PathBuf>,
    pub(crate) save_dirty: Option<std::time::Instant>,
    pub(crate) saved_hash: u64,
    pub(crate) dim_first: Option<(usize, Pt)>,
    pub(crate) pending_pick: Option<(Tool, usize, Vec<Pt>)>,
    pub(crate) snap_hint: Option<(usize, Pt)>,
    pub(crate) rotation: u16,
    pub(crate) textsel: textsel::TextSel,
    pub(crate) chars_cache: HashMap<usize, Arc<Vec<textsel::CharBox>>>,
    pub(crate) drag: Option<DragState>,
    /// 加密 PDF 的密码（每个标签各自记着）
    pub(crate) password: Option<String>,
    /// 内存工作副本（页面编辑用）
    pub(crate) working: Option<WorkingDoc>,
    /// 表单字段模型（懒加载）
    pub(crate) forms: Vec<kurisupdf::form::FormField>,
    pub(crate) forms_loaded: bool,
    pub(crate) forms_dirty: bool,
    pub(crate) form_selected: Option<usize>,
}

/// 一个标签页。`state` 为 `None` 表示它的状态正"活在" `PdfApp` 的字段里。
pub(crate) struct Tab {
    pub(crate) title: String,
    pub(crate) path: Option<std::path::PathBuf>,
    pub(crate) state: Option<DocState>,
}
