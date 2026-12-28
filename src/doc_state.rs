//! 单个文档的状态容器（标签切换时整体换出/换入；纯数据）。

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

/// 页面的一条横条纹理（整页流式上传）。
#[derive(Clone)]
pub(crate) struct StripTex {
    pub(crate) tex: egui::TextureHandle,
    /// 本条在整页纹理像素坐标里的 y 起点和高度
    pub(crate) y: i32,
    pub(crate) h: i32,
}

/// 已渲染页面的纹理及对应渲染宽度：按横条存，整页缓存为一条；
/// 流式渲染每渲完一条立刻上传，CPU 不攒整图。
pub(crate) struct PageTex {
    pub(crate) width_px: i32,
    pub(crate) height_px: i32,
    pub(crate) strips: Vec<StripTex>,
    /// 页面原始像素（吸管取色 + 全分辨率吸附，不降采样）；只留当前页，避免内存翻倍，
    /// 缺失时按需补渲（见 `color_refill`）。
    pub(crate) color: Option<std::sync::Arc<egui::ColorImage>>,
}

impl PageTex {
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

    /// 整页是否仍为单张纹理（正片叠底需按单纹理 id 采样）。
    pub(crate) fn single_tex_id(&self) -> Option<egui::TextureId> {
        if self.strips.len() == 1 && self.strips[0].y == 0 && self.strips[0].h >= self.height_px {
            Some(self.strips[0].tex.id())
        } else {
            None
        }
    }
}

/// 深度放大区域图：只覆盖页面一部分，按屏幕像素 1:1 渲染。
pub(crate) struct RegionTex {
    /// 覆盖页面的哪一块（点，左上原点、未旋转页面坐标）
    pub(crate) region: Region,
    pub(crate) width_px: i32,
    pub(crate) tex: egui::TextureHandle,
    /// 区域原图（仅当前页）：吸附用，1 纹理像素 ≈ 1 屏幕像素。
    pub(crate) color: Option<std::sync::Arc<egui::ColorImage>>,
}

/// 放大镜高分辨率小块（单独渲染线程）：按 6 倍屏幕像素渲染几平方点，避免放大糊。
pub(crate) struct LoupeTex {
    /// 哪一页、哪一代文档（换文档作废）。
    pub(crate) page: usize,
    pub(crate) gen: u64,
    /// 覆盖区域（与 `Region` 同为左上原点、y 向下图像坐标）。
    pub(crate) region: Region,
    pub(crate) width_px: i32,
    pub(crate) tex: egui::TextureHandle,
}

/// 内存工作副本：页面编辑只改它，绝不碰原文件；保存/另存为才写盘。
/// pdfium 读取临时镜像文件，同样不碰原文件。
pub(crate) struct WorkingDoc {
    pub(crate) doc: lopdf::Document,
    /// pdfium 读取的镜像文件（临时目录，切标签/关闭时删）；纯内存文档为 None。
    pub(crate) temp: Option<std::path::PathBuf>,
    /// 有未保存的页面改动。
    pub(crate) dirty: bool,
}

/// 一个文档的全部状态；切标签时整体换出/换入，既有逻辑仍操作 `self.xxx`。
pub(crate) struct DocState {
    pub(crate) doc: Option<Arc<PdfDocument<'static>>>,
    pub(crate) doc_path: Option<std::path::PathBuf>,
    /// 纯内存文档（图片新建、尚未另存）的 PDF 字节，不落盘。
    pub(crate) doc_bytes: Option<Vec<u8>>,
    pub(crate) page_index: usize,
    pub(crate) page_count: usize,
    pub(crate) page_dims: Vec<(f32, f32)>,
    /// 已向 pdfium 确认过真实尺寸的页（其余按首页估，翻到再取准）。
    pub(crate) dims_known: Vec<bool>,
    /// 已读取 PDF 自带标注的页（懒加载）。
    pub(crate) pdf_annots_scanned: std::collections::HashSet<usize>,
    pub(crate) scale: f32,
    pub(crate) offset: egui::Vec2,
    pub(crate) scroll_y: f32,
    pub(crate) page_textures: HashMap<(usize, usize), PageTex>,
    /// 流式分条渲染暂存区（收齐整页后移入 `page_textures`）。
    pub(crate) streaming_page: HashMap<(usize, usize), PageTex>,
    pub(crate) requested: HashMap<(usize, usize), i32>,
    pub(crate) sidebar: sidebar::Sidebar,
    pub(crate) continuous_mode: bool,
    pub(crate) search: search::SearchState,
    pub(crate) annot: AnnotStore,
    pub(crate) text_editor: Option<TextEditor>,
    pub(crate) calib_first: Option<(usize, Pt)>,
    /// 按参考点缩放：三步（基点 → 参考点1 → 参考点2）。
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
    /// 加密 PDF 的密码（每标签各自保存）。
    pub(crate) password: Option<String>,
    /// 内存工作副本（页面编辑用）。
    pub(crate) working: Option<WorkingDoc>,
    /// 表单字段模型（懒加载）。
    pub(crate) forms: Vec<kurisupdf::form::FormField>,
    pub(crate) forms_loaded: bool,
    pub(crate) forms_dirty: bool,
    pub(crate) form_selected: Option<usize>,
}

/// 一个标签页；`state` 为 `None` 表示状态在 `PdfApp` 字段里。
pub(crate) struct Tab {
    pub(crate) title: String,
    pub(crate) path: Option<std::path::PathBuf>,
    pub(crate) state: Option<DocState>,
}
