//! 建筑图库（符号库）：符号定义、归一化几何与放置/捕获/存取。
//! 放置后仍为矢量标注，可缩放、旋转、改色并写回 PDF。

use serde::{Deserialize, Serialize};

use crate::annotations::Pt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolCategory {
    Door,
    Window,
    Stair,
    Sanitary,
    Furniture,
    Structure,
    Annotation,
    Other,
}

impl SymbolCategory {
    pub fn label(self) -> &'static str {
        match self {
            SymbolCategory::Door => "门",
            SymbolCategory::Window => "窗",
            SymbolCategory::Stair => "楼梯",
            SymbolCategory::Sanitary => "洁具",
            SymbolCategory::Furniture => "家具",
            SymbolCategory::Structure => "结构",
            SymbolCategory::Annotation => "符号/索引",
            SymbolCategory::Other => "其它",
        }
    }

    pub const ALL: [SymbolCategory; 8] = [
        SymbolCategory::Door,
        SymbolCategory::Window,
        SymbolCategory::Stair,
        SymbolCategory::Sanitary,
        SymbolCategory::Furniture,
        SymbolCategory::Structure,
        SymbolCategory::Annotation,
        SymbolCategory::Other,
    ];
}

/// 归一化路径（0..1，左下原点，y 向上）；放置时按目标矩形拉伸。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolPath {
    pub points: Vec<(f32, f32)>,
    pub closed: bool,
    #[serde(default)]
    pub filled: bool,
}

impl SymbolPath {
    pub fn line(points: Vec<(f32, f32)>) -> Self {
        Self {
            points,
            closed: false,
            filled: false,
        }
    }
    pub fn outline(points: Vec<(f32, f32)>, filled: bool) -> Self {
        Self {
            points,
            closed: true,
            filled,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolText {
    pub at: (f32, f32),
    pub text: String,
    /// 字号相对符号高度的比例。
    #[serde(default = "default_text_ratio")]
    pub size_ratio: f32,
}

fn default_text_ratio() -> f32 {
    0.12
}

fn rect_pts(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<(f32, f32)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

fn circle_pts(cx: f32, cy: f32, r: f32, n: usize) -> Vec<(f32, f32)> {
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            (cx + r * t.cos(), cy + r * t.sin())
        })
        .collect()
}

/// 校验并规范化符号 id：仅允许字母/数字/-/_，长度 1–64。
pub fn sanitize_id(id: &str) -> Result<&str, String> {
    let id = id.trim();
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(String::from("符号编号只允许字母、数字、-、_（1–64 字符）"));
    }
    Ok(id)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolDef {
    pub id: String,
    pub name: String,
    pub category: SymbolCategory,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub paths: Vec<SymbolPath>,
    #[serde(default)]
    pub texts: Vec<SymbolText>,
}

impl SymbolDef {
    /// 该类是否通常需按实际尺寸缩放（门宽、洁具等）。
    pub fn is_scale_sensitive(&self) -> bool {
        matches!(
            self.category,
            SymbolCategory::Door
                | SymbolCategory::Window
                | SymbolCategory::Sanitary
                | SymbolCategory::Furniture
        )
    }

    /// GB/T 50001 按图幅选字高（纸面毫米）：A4/A3 用 3.5，A2/A1 用 5，A0 用 7；
    /// 超 A0 的大幅面按短边相对 A0 等比放大。
    pub fn gb_text_mm_for_page(page_w_pt: f32, page_h_pt: f32) -> f32 {
        let short_mm = page_w_pt.min(page_h_pt) * 25.4 / 72.0;
        if short_mm <= 297.5 {
            3.5
        } else if short_mm <= 594.5 {
            5.0
        } else if short_mm <= 841.5 {
            7.0
        } else {
            (7.0 * short_mm / 841.0).min(40.0)
        }
    }

    /// 按当前图幅自动给出符号的默认放置框 (宽, 高)，单位 PDF 点；无国标规则的符号返回 None。
    pub fn auto_size_box(&self, page_w_pt: f32, page_h_pt: f32) -> Option<(f32, f32)> {
        let natural_aspect = match self.id.as_str() {
            // 源泉图例.dwg 标高块：总宽 14mm、总高 7.25mm（文字 3.5mm）
            "yq-elevation" => 14.0 / 7.25,
            _ => return None,
        };
        let text_ratio = self.texts.first()?.size_ratio.max(0.05);
        let text_mm = Self::gb_text_mm_for_page(page_w_pt, page_h_pt);
        let text_pt = text_mm * 72.0 / 25.4;
        let box_h = text_pt / text_ratio;
        Some((box_h * natural_aspect, box_h))
    }

    /// 把选中的标注抽成符号定义，归一化到 0..1（y 向上），同一符号可在任意尺寸使用。
    /// 不支持的形状（测量、尺寸、图片、嵌套符号等）跳过并计数。
    pub fn from_annotations(
        items: &[&crate::annotations::Annotation],
        id: String,
        name: String,
        category: SymbolCategory,
    ) -> (SymbolDef, usize) {
        use crate::annotations::Shape;
        // 所有选中标注的合并包围盒，作为归一化参照系
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for a in items {
            let (p0, p1) = a.shape.bounds();
            min_x = min_x.min(p0.x);
            min_y = min_y.min(p0.y);
            max_x = max_x.max(p1.x);
            max_y = max_y.max(p1.y);
        }
        let (w, h) = ((max_x - min_x).max(1e-3), (max_y - min_y).max(1e-3));
        // 等比归一化：取长边当 1，短边按比例，避免符号变形
        let scale = w.max(h);
        let u = |p: crate::annotations::Pt| {
            (
                (p.x - min_x) / scale,
                (p.y - min_y) / scale,
            )
        };

        let mut paths = Vec::new();
        let mut texts = Vec::new();
        let mut skipped = 0usize;
        for a in items {
            match &a.shape {
                Shape::Rect { a: p, b: q } => {
                    let (x0, x1) = (p.x.min(q.x), p.x.max(q.x));
                    let (y0, y1) = (p.y.min(q.y), p.y.max(q.y));
                    paths.push(SymbolPath::outline(
                        vec![
                            u(crate::annotations::Pt::new(x0, y0)),
                            u(crate::annotations::Pt::new(x1, y0)),
                            u(crate::annotations::Pt::new(x1, y1)),
                            u(crate::annotations::Pt::new(x0, y1)),
                        ],
                        a.style.fill.is_some(),
                    ));
                }
                Shape::Ellipse { a: p, b: q } => {
                    let (cx, cy) = ((p.x + q.x) * 0.5, (p.y + q.y) * 0.5);
                    let (rx, ry) = ((q.x - p.x).abs() * 0.5, (q.y - p.y).abs() * 0.5);
                    let pts = (0..24)
                        .map(|i| {
                            let t = i as f32 / 24.0 * std::f32::consts::TAU;
                            u(crate::annotations::Pt::new(cx + rx * t.cos(), cy + ry * t.sin()))
                        })
                        .collect();
                    paths.push(SymbolPath::outline(pts, a.style.fill.is_some()));
                }
                Shape::Line { a: p, b: q, bulge } | Shape::Arrow { a: p, b: q, bulge, .. } => {
                    let pts = Shape::sample_arc(*p, *q, *bulge);
                    paths.push(SymbolPath::line(pts.into_iter().map(u).collect()));
                }
                Shape::Polyline { points, .. } | Shape::Freehand { points } => {
                    paths.push(SymbolPath::line(points.iter().map(|p| u(*p)).collect()));
                }
                Shape::Polygon { points, .. } => {
                    paths.push(SymbolPath::outline(
                        points.iter().map(|p| u(*p)).collect(),
                        a.style.fill.is_some(),
                    ));
                }
                Shape::Text { pos, text } | Shape::Label { pos, text, .. } => {
                    let (uw, _) = u(*pos);
                    texts.push(SymbolText {
                        at: (uw, u(*pos).1),
                        text: text.clone(),
                        size_ratio: 0.12,
                    });
                }
                _ => skipped += 1,
            }
        }

        let def = SymbolDef {
            id,
            name,
            category,
            tags: Vec::new(),
            paths,
            texts,
        };
        (def, skipped)
    }

    /// 写出 `symbols/<id>.kurisu-symbol.json`；`id` 会拼进文件名，须防止路径穿越。
    pub fn save_to_dir(&self, dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
        sanitize_id(&self.id)?;
        std::fs::create_dir_all(dir).map_err(|e| format!("建不了图库目录：{e}"))?;
        let path = dir.join(format!("{}.kurisu-symbol.json", self.id));
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("写符号文件失败：{e}"))?;
        Ok(path)
    }

    /// 把归一化路径放到 a–b 矩形（PDF 坐标 y 向上），绕中心旋转 rot；返回 (点集,闭合,填充)。
    pub fn place(&self, a: Pt, b: Pt, rot: f32) -> Vec<(Vec<Pt>, bool, bool)> {
        let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
        let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
        let c = Pt::new((x0 + x1) * 0.5, (y0 + y1) * 0.5);

        let map = |(u, v): (f32, f32)| {
            let p = Pt::new(x0 + u * (x1 - x0), y0 + v * (y1 - y0));
            crate::annotations::rotate_pt(p, c, rot)
        };

        self.paths
            .iter()
            .map(|path| {
                (
                    path.points.iter().map(|p| map(*p)).collect::<Vec<_>>(),
                    path.closed,
                    path.filled,
                )
            })
            .collect()
    }

    /// 符号文字的实际位置与字号（相对高度）。
    pub fn place_texts(&self, a: Pt, b: Pt, rot: f32) -> Vec<(Pt, String, f32)> {
        let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
        let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
        let c = Pt::new((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let h = (y1 - y0).abs().max(1e-3);
        self.texts
            .iter()
            .map(|t| {
                let p = Pt::new(x0 + t.at.0 * (x1 - x0), y0 + t.at.1 * (y1 - y0));
                (
                    crate::annotations::rotate_pt(p, c, rot),
                    t.text.clone(),
                    t.size_ratio * h,
                )
            })
            .collect()
    }

    /// 归一化包围盒（缩略图用）。
    pub fn normalized_bounds(&self) -> (Pt, Pt) {
        let mut min = Pt::new(f32::INFINITY, f32::INFINITY);
        let mut max = Pt::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for path in &self.paths {
            for (u, v) in &path.points {
                min.x = min.x.min(*u);
                min.y = min.y.min(*v);
                max.x = max.x.max(*u);
                max.y = max.y.max(*v);
            }
        }
        if !min.x.is_finite() {
            return (Pt::new(0.0, 0.0), Pt::new(1.0, 1.0));
        }
        (min, max)
    }
}

#[derive(Clone, Debug, Default)]
pub struct SymbolLibrary {
    defs: Vec<SymbolDef>,
    /// 用户符号来自哪个文件（用于导出/删除）；内置符号没有。
    files: std::collections::HashMap<String, std::path::PathBuf>,
}

impl SymbolLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn add(&mut self, def: SymbolDef) -> bool {
        if sanitize_id(&def.id).is_err() || self.get(&def.id).is_some() {
            return false;
        }
        self.defs.push(def);
        true
    }

    /// 记下符号来自哪个文件（删除/导出时用）。
    pub fn record_source(&mut self, id: &str, path: std::path::PathBuf) {
        self.files.insert(id.to_owned(), path);
    }

    /// 用户符号的源文件；内置符号返回 None。
    pub fn source_file(&self, id: &str) -> Option<&std::path::Path> {
        self.files.get(id).map(|p| p.as_path())
    }

    /// 删除用户符号：从库中移除，并同步改/删 `symbols/` 里的源文件。
    /// 内置符号拒绝删除（返回 Err）。
    pub fn remove_symbol(&mut self, id: &str) -> Result<(), String> {
        sanitize_id(id)?;
        if self.get(id).is_none() {
            return Err("符号不存在".into());
        }
        let Some(path) = self.files.remove(id) else {
            return Err("内置符号不能删除".into());
        };
        self.defs.retain(|d| d.id != id);
        if path.exists() {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            if let Ok(list) = serde_json::from_str::<Vec<SymbolDef>>(&text) {
                let keep: Vec<SymbolDef> = list.into_iter().filter(|d| d.id != id).collect();
                if keep.is_empty() {
                    let _ = std::fs::remove_file(&path);
                } else {
                    let out = serde_json::to_string_pretty(&keep)
                        .map_err(|e| e.to_string())?;
                    std::fs::write(&path, out).map_err(|e| format!("写符号文件失败：{e}"))?;
                }
            } else if let Ok(def) = serde_json::from_str::<SymbolDef>(&text) {
                if def.id == id {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        Ok(())
    }

    /// 把单个符号导出成 `.kurisu-symbol.json` 到指定路径。
    pub fn export_to(&self, id: &str, path: &std::path::Path) -> Result<(), String> {
        let def = self.get(id).ok_or_else(|| "符号不存在".to_string())?;
        let text = serde_json::to_string_pretty(def).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("导出失败：{e}"))
    }

    pub fn get(&self, id: &str) -> Option<&SymbolDef> {
        self.defs.iter().find(|d| d.id == id)
    }

    pub fn all(&self) -> &[SymbolDef] {
        &self.defs
    }

    /// 按分类统计（面板分组用）。
    pub fn categories(&self) -> Vec<(SymbolCategory, usize)> {
        SymbolCategory::ALL
            .iter()
            .map(|c| {
                (
                    *c,
                    self.defs.iter().filter(|d| d.category == *c).count(),
                )
            })
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// 名称/标签/分类名模糊搜（不区分大小写）。
    pub fn search(&self, kw: &str) -> Vec<&SymbolDef> {
        let kw = kw.trim().to_lowercase();
        if kw.is_empty() {
            return self.defs.iter().collect();
        }
        self.defs
            .iter()
            .filter(|d| {
                d.name.to_lowercase().contains(&kw)
                    || d.id.to_lowercase().contains(&kw)
                    || d.category.label().contains(&kw)
                    || d.tags.iter().any(|t| t.to_lowercase().contains(&kw))
            })
            .collect()
    }

    /// 从目录加载 `*.kurisu-symbol.json`（单对象或数组）；缺目录返回 0。
    pub fn load_dir(&mut self, dir: &std::path::Path) -> Result<usize, String> {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return Ok(0),
        };
        let mut n = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            let is_symbol = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.ends_with(".kurisu-symbol.json"))
                .unwrap_or(false);
            if !is_symbol {
                continue;
            }
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
            if let Ok(list) = serde_json::from_str::<Vec<SymbolDef>>(&text) {
                for d in list {
                    let id = d.id.clone();
                    if self.add(d) {
                        self.files.insert(id, path.clone());
                        n += 1;
                    }
                }
            } else if let Ok(def) = serde_json::from_str::<SymbolDef>(&text) {
                let id = def.id.clone();
                if self.add(def) {
                    self.files.insert(id, path.clone());
                    n += 1;
                }
            } else {
                return Err(format!("{path:?} 不是合法的符号定义"));
            }
        }
        Ok(n)
    }

    /// 图库目录：exe 同级的 `symbols/`（绿色版便携）。
    pub fn dir_near_exe() -> Option<std::path::PathBuf> {
        let exe = std::env::current_exe().ok()?;
        Some(exe.parent()?.join("symbols"))
    }

    /// 从单个文件导入符号。
    pub fn import_file(&mut self, path: &std::path::Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path:?}: {e}"))?;
        let mut n = 0;
        if let Ok(list) = serde_json::from_str::<Vec<SymbolDef>>(&text) {
            for d in list {
                let id = d.id.clone();
                if self.add(d) {
                    self.files.insert(id, path.to_path_buf());
                    n += 1;
                }
            }
        } else if let Ok(def) = serde_json::from_str::<SymbolDef>(&text) {
            let id = def.id.clone();
            if self.add(def) {
                self.files.insert(id, path.to_path_buf());
                n += 1;
            }
        } else {
            return Err(format!("{path:?} 不是合法的符号定义"));
        }
        Ok(n)
    }

    /// 内置图例：门、窗、楼梯、洁具、家具、结构、索引符号、电气。
    pub fn builtin() -> Self {
        let mut lib = Self::new();
        let arc = |cx: f32, cy: f32, r: f32, n: usize| -> Vec<(f32, f32)> {
            (0..=n)
                .map(|i| {
                    let t = i as f32 / n as f32 * std::f32::consts::FRAC_PI_2;
                    (cx + r * t.cos(), cy + r * t.sin())
                })
                .collect()
        };

        // ---- 门 ----
        lib.add(SymbolDef {
            id: "door-single".into(),
            name: "单开门".into(),
            category: SymbolCategory::Door,
            tags: vec!["门".into(), "平开".into()],
            paths: vec![
                SymbolPath::line(vec![(0.0, 0.0), (0.82, 0.0)]),
                SymbolPath::line(vec![(0.0, 0.0), (0.0, 0.82)]),
                SymbolPath {
                    points: (0..=16)
                        .map(|i| {
                            let t = i as f32 / 16.0 * std::f32::consts::FRAC_PI_2;
                            (0.82 * t.sin(), 0.82 * t.cos())
                        })
                        .collect(),
                    closed: false,
                    filled: false,
                },
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "door-double".into(),
            name: "双开门".into(),
            category: SymbolCategory::Door,
            tags: vec!["门".into(), "双开".into(), "平开".into()],
            paths: vec![
                SymbolPath::line(vec![(0.0, 0.0), (0.0, 0.5)]),
                SymbolPath::line(vec![(1.0, 0.0), (1.0, 0.5)]),
                SymbolPath {
                    points: arc(0.0, 0.0, 0.5, 12),
                    closed: false,
                    filled: false,
                },
                SymbolPath {
                    points: arc(1.0, 0.0, 0.5, 12)
                        .into_iter()
                        .map(|(x, y)| (2.0 - x, y))
                        .collect(),
                    closed: false,
                    filled: false,
                },
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "door-sliding".into(),
            name: "推拉门".into(),
            category: SymbolCategory::Door,
            tags: vec!["门".into(), "推拉".into(), "移门".into()],
            paths: vec![
                SymbolPath::line(vec![(0.0, 0.0), (1.0, 0.0)]),
                SymbolPath::outline(rect_pts(0.0, 0.08, 0.56, 0.24), false),
                SymbolPath::outline(rect_pts(0.44, 0.24, 1.0, 0.40), false),
                SymbolPath::line(vec![(0.15, 0.62), (0.85, 0.62)]),
                SymbolPath::line(vec![(0.85, 0.62), (0.72, 0.52)]),
                SymbolPath::line(vec![(0.85, 0.62), (0.72, 0.72)]),
            ],
            texts: vec![],
        });

        // ---- 窗 ----
        lib.add(SymbolDef {
            id: "window-double".into(),
            name: "双线窗".into(),
            category: SymbolCategory::Window,
            tags: vec!["窗".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                SymbolPath::line(vec![(0.0, 0.34), (1.0, 0.34)]),
                SymbolPath::line(vec![(0.0, 0.66), (1.0, 0.66)]),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "window-triple".into(),
            name: "三线窗".into(),
            category: SymbolCategory::Window,
            tags: vec!["窗".into(), "多线窗".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                SymbolPath::line(vec![(0.0, 0.25), (1.0, 0.25)]),
                SymbolPath::line(vec![(0.0, 0.50), (1.0, 0.50)]),
                SymbolPath::line(vec![(0.0, 0.75), (1.0, 0.75)]),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "window-sliding".into(),
            name: "推拉窗".into(),
            category: SymbolCategory::Window,
            tags: vec!["窗".into(), "推拉".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                SymbolPath::outline(rect_pts(0.0, 0.12, 0.55, 0.88), false),
                SymbolPath::outline(rect_pts(0.45, 0.12, 1.0, 0.88), false),
            ],
            texts: vec![],
        });

        // ---- 楼梯 ----
        lib.add(SymbolDef {
            id: "stair-straight".into(),
            name: "直跑楼梯".into(),
            category: SymbolCategory::Stair,
            tags: vec!["楼梯".into(), "踏步".into()],
            paths: {
                let mut v = vec![
                    SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                    SymbolPath::line(vec![(0.5, 0.1), (0.5, 0.88)]),
                    SymbolPath::line(vec![(0.5, 0.88), (0.4, 0.74)]),
                    SymbolPath::line(vec![(0.5, 0.88), (0.6, 0.74)]),
                ];
                for i in 1..8 {
                    let y = i as f32 / 8.0;
                    v.push(SymbolPath::line(vec![(0.0, y), (1.0, y)]));
                }
                v
            },
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "stair-l".into(),
            name: "转角楼梯".into(),
            category: SymbolCategory::Stair,
            tags: vec!["楼梯".into(), "转角".into(), "L形".into()],
            paths: {
                let mut v = vec![
                    SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                    SymbolPath::line(vec![(0.5, 0.15), (0.5, 0.85)]),
                    SymbolPath::line(vec![(0.5, 0.85), (0.38, 0.7)]),
                    SymbolPath::line(vec![(0.5, 0.85), (0.62, 0.7)]),
                ];
                for i in 1..4 {
                    let p = i as f32 / 4.0;
                    v.push(SymbolPath::line(vec![(p, 0.0), (p, 0.5)]));
                    v.push(SymbolPath::line(vec![(0.5, p), (1.0, p)]));
                }
                v
            },
            texts: vec![],
        });

        // ---- 洁具 ----
        lib.add(SymbolDef {
            id: "toilet".into(),
            name: "坐便器".into(),
            category: SymbolCategory::Sanitary,
            tags: vec!["马桶".into(), "洁具".into(), "卫生间".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.18, 0.56, 0.82, 0.95), false),
                SymbolPath::outline(circle_pts(0.5, 0.30, 0.28, 16), false),
                SymbolPath::outline(circle_pts(0.5, 0.30, 0.17, 16), false),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "sink".into(),
            name: "洗手盆".into(),
            category: SymbolCategory::Sanitary,
            tags: vec!["面盆".into(), "洁具".into(), "卫生间".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.05, 0.05, 0.95, 0.76), false),
                SymbolPath::outline(circle_pts(0.5, 0.38, 0.30, 16), false),
                SymbolPath::outline(circle_pts(0.5, 0.38, 0.05, 8), true),
                SymbolPath::line(vec![(0.5, 0.76), (0.5, 0.92)]),
                SymbolPath::line(vec![(0.40, 0.92), (0.60, 0.92)]),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "bathtub".into(),
            name: "浴缸".into(),
            category: SymbolCategory::Sanitary,
            tags: vec!["浴盆".into(), "洁具".into(), "卫生间".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                SymbolPath::outline(rect_pts(0.08, 0.12, 0.92, 0.86), false),
                SymbolPath::outline(circle_pts(0.84, 0.5, 0.04, 8), true),
                SymbolPath::line(vec![(0.15, 0.92), (0.15, 1.0)]),
                SymbolPath::line(vec![(0.15, 1.0), (0.35, 1.0)]),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "shower".into(),
            name: "淋浴".into(),
            category: SymbolCategory::Sanitary,
            tags: vec!["花洒".into(), "淋浴间".into(), "卫生间".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                SymbolPath::outline(rect_pts(0.1, 0.1, 0.9, 0.9), false),
                SymbolPath::outline(circle_pts(0.5, 0.5, 0.12, 10), false),
                SymbolPath::line(vec![(0.1, 0.1), (0.9, 0.9)]),
                SymbolPath::line(vec![(0.1, 0.9), (0.9, 0.1)]),
            ],
            texts: vec![],
        });

        // ---- 家具 ----
        lib.add(SymbolDef {
            id: "desk".into(),
            name: "书桌".into(),
            category: SymbolCategory::Furniture,
            tags: vec!["桌".into(), "家具".into(), "办公".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.22, 1.0, 0.8), false),
                SymbolPath::line(vec![(0.0, 0.22), (0.0, 0.0)]),
                SymbolPath::line(vec![(1.0, 0.22), (1.0, 0.0)]),
                SymbolPath::outline(rect_pts(0.6, 0.34, 0.9, 0.6), false),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "chair".into(),
            name: "椅子".into(),
            category: SymbolCategory::Furniture,
            tags: vec!["椅".into(), "家具".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.15, 0.1, 0.85, 0.55), false),
                SymbolPath::outline(rect_pts(0.15, 0.6, 0.85, 0.9), false),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "bed".into(),
            name: "床".into(),
            category: SymbolCategory::Furniture,
            tags: vec!["床".into(), "家具".into(), "卧室".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.0, 1.0, 1.0), false),
                SymbolPath::outline(rect_pts(0.06, 0.68, 0.3, 0.92), false),
                SymbolPath::line(vec![(0.36, 0.04), (0.36, 0.96)]),
                SymbolPath::line(vec![(0.36, 0.5), (0.96, 0.5)]),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "sofa".into(),
            name: "沙发".into(),
            category: SymbolCategory::Furniture,
            tags: vec!["沙发".into(), "家具".into(), "客厅".into()],
            paths: vec![
                SymbolPath::outline(rect_pts(0.0, 0.1, 1.0, 0.78), false),
                SymbolPath::outline(rect_pts(0.0, 0.1, 0.12, 0.78), false),
                SymbolPath::outline(rect_pts(0.88, 0.1, 1.0, 0.78), false),
                SymbolPath::line(vec![(0.12, 0.62), (0.88, 0.62)]),
                SymbolPath::line(vec![(0.5, 0.1), (0.5, 0.62)]),
            ],
            texts: vec![],
        });

        // ---- 结构 ----
        lib.add(SymbolDef {
            id: "column".into(),
            name: "柱".into(),
            category: SymbolCategory::Structure,
            tags: vec!["柱".into(), "结构".into(), "承重".into()],
            paths: vec![SymbolPath::outline(rect_pts(0.15, 0.15, 0.85, 0.85), true)],
            texts: vec![],
        });

        // ---- 符号/索引 ----;;;

        // ---- 电气/其它 ----
        lib.add(SymbolDef {
            id: "socket".into(),
            name: "插座".into(),
            category: SymbolCategory::Other,
            tags: vec!["插座".into(), "电气".into()],
            paths: vec![
                SymbolPath {
                    points: (0..=12)
                        .map(|i| {
                            let t = i as f32 / 12.0 * std::f32::consts::PI;
                            (0.5 + 0.4 * t.cos(), 0.35 + 0.4 * t.sin())
                        })
                        .collect(),
                    closed: false,
                    filled: false,
                },
                SymbolPath::line(vec![(0.1, 0.35), (0.9, 0.35)]),
                SymbolPath::line(vec![(0.35, 0.35), (0.35, 0.62)]),
                SymbolPath::line(vec![(0.65, 0.35), (0.65, 0.62)]),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "switch".into(),
            name: "开关".into(),
            category: SymbolCategory::Other,
            tags: vec!["开关".into(), "电气".into()],
            paths: vec![
                SymbolPath::outline(circle_pts(0.5, 0.5, 0.22, 14), false),
                SymbolPath::line(vec![(0.5, 0.5), (0.72, 0.78)]),
                SymbolPath::line(vec![(0.62, 0.84), (0.8, 0.68)]),
            ],
            texts: vec![],
        });
        lib.add(SymbolDef {
            id: "light".into(),
            name: "灯具".into(),
            category: SymbolCategory::Other,
            tags: vec!["灯".into(), "灯具".into(), "电气".into()],
            paths: vec![
                SymbolPath::outline(circle_pts(0.5, 0.5, 0.35, 16), false),
                SymbolPath::line(vec![(0.25, 0.25), (0.75, 0.75)]),
                SymbolPath::line(vec![(0.25, 0.75), (0.75, 0.25)]),
            ],
            texts: vec![],
        });
        // ---- 门（补充） ----
        lib.add(SymbolDef { id: "door-arch".into(), name: "拱形门".into(), category: SymbolCategory::Door,
            tags: vec!["门".into(),"拱门".into()], paths: vec![
                SymbolPath::line(vec![(0.0,0.0),(0.0,0.7)]),
                SymbolPath::line(vec![(1.0,0.0),(1.0,0.7)]),
                SymbolPath { points: (0..=12).map(|i|{let t=i as f32/12.0*std::f32::consts::PI; (0.5+0.5*t.cos(), 0.5+0.5*t.sin())}).collect(), closed:false, filled:false },
            ], texts: vec![] });
        lib.add(SymbolDef { id: "door-folding".into(), name: "折叠门".into(), category: SymbolCategory::Door,
            tags: vec!["门".into(),"折叠".into()], paths: vec![
                SymbolPath::line(vec![(0.0,0.0),(0.0,0.6)]),
                SymbolPath::line(vec![(1.0,0.0),(1.0,0.6)]),
                SymbolPath::line(vec![(0.0,0.6),(0.33,0.6)]),
                SymbolPath::line(vec![(0.33,0.6),(0.33,0.0)]),
                SymbolPath::line(vec![(0.33,0.0),(0.66,0.0)]),
                SymbolPath::line(vec![(0.66,0.0),(0.66,0.6)]),
                SymbolPath::line(vec![(0.66,0.6),(1.0,0.6)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "door-revolving".into(), name: "旋转门".into(), category: SymbolCategory::Door,
            tags: vec!["门".into(),"旋转".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.48,20),false),
                SymbolPath::line(vec![(0.5,0.5),(0.5,0.02)]),
                SymbolPath::line(vec![(0.5,0.5),(0.98,0.5)]),
                SymbolPath::line(vec![(0.5,0.5),(0.5,0.98)]),
                SymbolPath::line(vec![(0.5,0.5),(0.02,0.5)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "window-casement".into(), name: "平开窗".into(), category: SymbolCategory::Window,
            tags: vec!["窗".into(),"平开".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.0,1.0,1.0),false),
                SymbolPath::line(vec![(0.0,0.5),(0.5,0.0)]),
                SymbolPath::line(vec![(0.5,0.0),(1.0,0.5)]),
                SymbolPath::line(vec![(0.0,0.5),(0.5,1.0)]),
                SymbolPath::line(vec![(0.5,1.0),(1.0,0.5)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "window-fixed".into(), name: "固定窗".into(), category: SymbolCategory::Window,
            tags: vec!["窗".into(),"固定".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.0,1.0,1.0),false),
                SymbolPath::outline(rect_pts(0.12,0.12,0.88,0.88),false),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "window-bay".into(), name: "凸窗".into(), category: SymbolCategory::Window,
            tags: vec!["窗".into(),"凸窗".into(),"飘窗".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.15,0.0,0.85,0.55),false),
                SymbolPath::line(vec![(0.15,0.55),(0.0,0.85)]),
                SymbolPath::line(vec![(0.85,0.55),(1.0,0.85)]),
                SymbolPath::line(vec![(0.0,0.85),(1.0,0.85)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "stair-spiral".into(), name: "螺旋楼梯".into(), category: SymbolCategory::Stair,
            tags: vec!["楼梯".into(),"螺旋".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.48,24),false),
                SymbolPath::outline(circle_pts(0.5,0.5,0.12,12),true),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "stair-escalator".into(), name: "自动扶梯".into(), category: SymbolCategory::Stair,
            tags: vec!["楼梯".into(),"扶梯".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.0,1.0,0.3),false),
                SymbolPath::line(vec![(0.0,0.15),(1.0,0.15)]),
                SymbolPath::line(vec![(0.1,0.0),(0.3,0.3)]),
                SymbolPath::line(vec![(0.3,0.0),(0.5,0.3)]),
                SymbolPath::line(vec![(0.5,0.0),(0.7,0.3)]),
                SymbolPath::line(vec![(0.7,0.0),(0.9,0.3)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "urinal".into(), name: "小便器".into(), category: SymbolCategory::Sanitary,
            tags: vec!["洁具".into(),"小便池".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.15,0.1,0.85,0.9),false),
                SymbolPath::outline(circle_pts(0.5,0.55,0.22,14),false),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "washer".into(), name: "洗衣机".into(), category: SymbolCategory::Sanitary,
            tags: vec!["洁具".into(),"洗衣机".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.0,1.0,1.0),false),
                SymbolPath::outline(circle_pts(0.5,0.55,0.32,16),false),
                SymbolPath::outline(circle_pts(0.5,0.55,0.22,12),false),
                SymbolPath::line(vec![(0.25,0.12),(0.75,0.12)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "kitchen-sink".into(), name: "厨房水槽".into(), category: SymbolCategory::Sanitary,
            tags: vec!["洁具".into(),"水槽".into(),"厨房".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.0,1.0,0.7),false),
                SymbolPath::outline(rect_pts(0.08,0.1,0.45,0.6),false),
                SymbolPath::outline(rect_pts(0.55,0.1,0.92,0.6),false),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "wardrobe".into(), name: "衣柜".into(), category: SymbolCategory::Furniture,
            tags: vec!["家具".into(),"衣柜".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.0,1.0,1.0),false),
                SymbolPath::line(vec![(0.5,0.0),(0.5,1.0)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "table-round".into(), name: "圆桌".into(), category: SymbolCategory::Furniture,
            tags: vec!["家具".into(),"桌子".into(),"圆桌".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.45,24),false),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "column-round".into(), name: "圆柱".into(), category: SymbolCategory::Structure,
            tags: vec!["结构".into(),"柱".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.4,20),false),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "foundation-strip".into(), name: "条形基础".into(), category: SymbolCategory::Structure,
            tags: vec!["结构".into(),"基础".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.2,1.0,0.8),false),
                SymbolPath::line(vec![(0.0,0.5),(1.0,0.5)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "lamp-ceiling".into(), name: "吸顶灯".into(), category: SymbolCategory::Other,
            tags: vec!["灯".into(),"吸顶灯".into(),"电气".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.35,16),false),
                SymbolPath::outline(circle_pts(0.5,0.5,0.12,8),true),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "switch-3way".into(), name: "三控开关".into(), category: SymbolCategory::Other,
            tags: vec!["开关".into(),"三控".into(),"电气".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.25,14),false),
                SymbolPath::line(vec![(0.5,0.5),(0.75,0.75)]),
                SymbolPath::line(vec![(0.5,0.5),(0.25,0.25)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "ac-indoor".into(), name: "空调室内机".into(), category: SymbolCategory::Other,
            tags: vec!["空调".into(),"暖通".into(),"室内机".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.0,0.0,1.0,0.32),false),
                SymbolPath::line(vec![(0.1,0.1),(0.9,0.1)]),
                SymbolPath::line(vec![(0.1,0.2),(0.9,0.2)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "fan".into(), name: "风机".into(), category: SymbolCategory::Other,
            tags: vec!["风机".into(),"暖通".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.45,16),false),
                SymbolPath::line(vec![(0.5,0.5),(0.5,0.05)]),
                SymbolPath::line(vec![(0.5,0.5),(0.95,0.5)]),
                SymbolPath::line(vec![(0.5,0.5),(0.5,0.95)]),
                SymbolPath::line(vec![(0.5,0.5),(0.05,0.5)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "fire-hydrant".into(), name: "消火栓".into(), category: SymbolCategory::Other,
            tags: vec!["消防".into(),"消火栓".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.4,16),false),
                SymbolPath::outline(circle_pts(0.5,0.5,0.12,8),true),
                SymbolPath::line(vec![(0.5,0.1),(0.5,0.0)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "sprinkler".into(), name: "喷淋头".into(), category: SymbolCategory::Other,
            tags: vec!["消防".into(),"喷淋".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.3,12),false),
                SymbolPath::line(vec![(0.5,0.5),(0.5,0.9)]),
                SymbolPath::line(vec![(0.2,0.9),(0.8,0.9)]),
            ], texts: vec![] });
        lib.add(SymbolDef { id: "outlet-ground".into(), name: "接地插座".into(), category: SymbolCategory::Other,
            tags: vec!["插座".into(),"接地".into(),"电气".into()], paths: vec![
                SymbolPath { points: (0..=12).map(|i|{let t=i as f32/12.0*std::f32::consts::PI; (0.5+0.4*t.cos(),0.35+0.4*t.sin())}).collect(), closed:false, filled:false },
                SymbolPath::line(vec![(0.1,0.35),(0.9,0.35)]),
                SymbolPath::line(vec![(0.5,0.35),(0.5,0.7)]),
                SymbolPath::line(vec![(0.35,0.7),(0.65,0.7)]),
            ], texts: vec![] });

        // ---- 建筑施工符号（标高/坡度/剖切线/截断线） ----
        // 剖切线：两端各一短段弯钩，表示剖切方向;
        // 截断线（断开线）：波浪形表示部件截断;
        // 标高符号：水平基线 + 上下引出箭头（三角形竖向开口）;
        // 坡度符号：水平基线 + 倾斜箭头，表示坡向;
        // 剖面符号：圆形 + 引出线 + 方向箭头;
        // 柱网轴线标记：圆 + 线
        lib.add(SymbolDef { id: "grid-axis".into(), name: "柱网轴线".into(), category: SymbolCategory::Structure,
            tags: vec!["柱网".into(),"轴线".into(),"轴网".into()], paths: vec![
                SymbolPath::line(vec![(0.0,0.5),(1.0,0.5)]),
                SymbolPath::outline(circle_pts(0.5,0.5,0.12,12),true),
            ], texts: vec![] });

        // 轴号标记：圆柱网标号（A / 1 / α），用于柱网轴线两端标号
        lib.add(SymbolDef { id: "axis-tag".into(), name: "轴号标记".into(), category: SymbolCategory::Structure,
            tags: vec!["轴号".into(),"柱网号".into(),"标记".into(),"轴号标记".into()], paths: vec![
                SymbolPath::outline(circle_pts(0.5,0.5,0.38,14),false),
            ], texts: vec![SymbolText { at: (0.5,0.5), text: "A".into(), size_ratio: 0.4 }] });

        // 详图索引：圆圈内索引号，指向详图;

        // 定位轴线：虚线轴线，表示构件定位轴线
        lib.add(SymbolDef { id: "axis-dashed".into(), name: "定位轴线".into(), category: SymbolCategory::Structure,
            tags: vec!["轴线".into(),"虚线".into(),"定位轴线".into()], paths: vec![
                SymbolPath::line(vec![(0.0,0.5),(0.1,0.5)]),
                SymbolPath::line(vec![(0.2,0.5),(0.3,0.5)]),
                SymbolPath::line(vec![(0.4,0.5),(0.5,0.5)]),
                SymbolPath::line(vec![(0.6,0.5),(0.7,0.5)]),
                SymbolPath::line(vec![(0.8,0.5),(0.9,0.5)]),
            ], texts: vec![] });

        // 折断线（折线式断开）：长物体截断;

        // 标高索引：三角形索引，指向标高/剖面;

        // 柱号标记：方框内柱号
        lib.add(SymbolDef { id: "column-tag".into(), name: "柱号标记".into(), category: SymbolCategory::Structure,
            tags: vec!["柱号".into(),"柱标记".into(),"结构标记".into()], paths: vec![
                SymbolPath::outline(rect_pts(0.2,0.2,0.8,0.8),false),
            ], texts: vec![SymbolText { at: (0.5,0.5), text: "C1".into(), size_ratio: 0.5 }] });

        // ---- 尺寸标注 / 引线 / 箭头 / 基准 ----
        // 尺寸标注：尺寸界线 + 尺寸线 + 两端箭头 + 中间数值;

        // 半径标注：R + 引线指向圆弧;

        // 直径标注：φ + 双向引线穿过圆;

        // 角度标注：角弧 + 引线 + 角度值;

        // 比例标注：比例尺斜线 + 数值（1:100）;

        // 引线：斜线 + 水平底线 + 起点圆点（指向构件）;

        // 中心线：点划线（长划-短划）
        lib.add(SymbolDef { id: "center-line".into(), name: "中心线".into(), category: SymbolCategory::Structure,
            tags: vec!["中心线".into(),"点划线".into(),"轴线".into()], paths: vec![
                SymbolPath::line(vec![(0.0,0.5),(0.18,0.5)]),
                SymbolPath::line(vec![(0.26,0.5),(0.34,0.5)]),
                SymbolPath::line(vec![(0.42,0.5),(0.60,0.5)]),
                SymbolPath::line(vec![(0.68,0.5),(0.76,0.5)]),
                SymbolPath::line(vec![(0.84,0.5),(1.0,0.5)]),
            ], texts: vec![] });

        // 源泉建筑符号（从 yqarch.slb 矢量预览解码）
        crate::symbols_yq::add(&mut lib);

        lib
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_def() -> SymbolDef {
        SymbolDef {
            id: "t-box".into(),
            name: "测试方块".into(),
            category: SymbolCategory::Furniture,
            tags: vec!["desk".into()],
            paths: vec![SymbolPath::outline(
                vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
                true,
            )],
            texts: vec![SymbolText {
                at: (0.5, 0.5),
                text: "桌".into(),
                size_ratio: 0.2,
            }],
        }
    }

    #[test]
    fn place_maps_normalized_paths_into_the_box() {
        let d = box_def();
        let (pts, closed, filled) = d.place(Pt::new(100.0, 200.0), Pt::new(140.0, 260.0), 0.0)[0]
            .clone();
        assert!(closed && filled);
        assert_eq!(pts.len(), 4);
        assert!((pts[0].x - 100.0).abs() < 0.01 && (pts[0].y - 200.0).abs() < 0.01);
        assert!((pts[2].x - 140.0).abs() < 0.01 && (pts[2].y - 260.0).abs() < 0.01);
        let (tp, text, size) = d.place_texts(Pt::new(100.0, 200.0), Pt::new(140.0, 260.0), 0.0)[0]
            .clone();
        assert_eq!(text, "桌");
        assert!((tp.x - 120.0).abs() < 0.01 && (tp.y - 230.0).abs() < 0.01);
        assert!((size - 60.0 * 0.2).abs() < 0.01);
    }

    #[test]
    fn place_rotates_around_the_box_centre() {
        let d = box_def();
        let a = Pt::new(0.0, -10.0);
        let b = Pt::new(40.0, 10.0);
        let (pts, _, _) = d.place(a, b, std::f32::consts::PI)[0].clone();
        assert!((pts[0].x - 40.0).abs() < 0.01 && (pts[0].y - 10.0).abs() < 0.01);
        let (pts, _, _) = d.place(a, b, std::f32::consts::FRAC_PI_2)[0].clone();
        let xs: Vec<f32> = pts.iter().map(|p| p.x).collect();
        let ys: Vec<f32> = pts.iter().map(|p| p.y).collect();
        let w = xs.iter().cloned().fold(f32::MIN, f32::max)
            - xs.iter().cloned().fold(f32::MAX, f32::min);
        let h = ys.iter().cloned().fold(f32::MIN, f32::max)
            - ys.iter().cloned().fold(f32::MAX, f32::min);
        assert!((w - 20.0).abs() < 0.01 && (h - 40.0).abs() < 0.01, "w={w} h={h}");
    }

    #[test]
    fn library_rejects_duplicates_and_searches() {
        let mut lib = SymbolLibrary::new();
        assert!(lib.add(box_def()));
        assert!(!lib.add(box_def()), "同 id 不该重复加入");
        assert!(!lib.add(SymbolDef { id: "  ".into(), ..box_def() }));
        assert_eq!(lib.len(), 1);
        assert!(lib.get("t-box").is_some());
        assert_eq!(lib.categories(), vec![(SymbolCategory::Furniture, 1)]);
        for kw in ["测试", "desk", "家具"] {
            assert_eq!(lib.search(kw).len(), 1, "搜不到：{kw}");
        }
        assert!(lib.search("不存在的词").is_empty());
        assert_eq!(lib.search("").len(), 1, "空关键字返回全部");
    }

    #[test]
    fn builtin_symbols_are_placeable() {
        let lib = SymbolLibrary::builtin();
        assert!(lib.len() >= 20, "内置符号太少：{}", lib.len());
        assert_eq!(lib.categories().len(), SymbolCategory::ALL.len(), "每个分类都要有内置符号");
        for def in lib.all() {
            for path in &def.paths {
                for (u, v) in &path.points {
                    assert!(
                        (-1e-4..=1.0001).contains(u) && (-1e-4..=1.0001).contains(v),
                        "{} 点越界：{u},{v}",
                        def.id
                    );
                }
            }
        }
        let door = lib.get("door-single").unwrap();
        assert!(door.is_scale_sensitive());
        let placed = door.place(Pt::new(0.0, 0.0), Pt::new(100.0, 100.0), 0.0);
        assert_eq!(placed.len(), 3, "门 = 墙线 + 门扇 + 开启弧");
        assert!(placed[2].0.len() > 8);
        for p in &placed[2].0 {
            assert!(p.x >= -0.01 && p.x <= 100.01 && p.y >= -0.01 && p.y <= 100.01);
        }
    }

    #[test]
    fn user_symbol_export_and_remove() {
        let dir = std::env::temp_dir().join(format!("kurisu_sym_mgr_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut lib = SymbolLibrary::builtin();
        let def = box_def();
        let saved = def.save_to_dir(&dir).unwrap();
        lib.add(def);
        lib.record_source("t-box", saved.clone());
        assert!(lib.source_file("t-box").is_some());
        assert!(lib.source_file("door-single").is_none());
        let exported = dir.join("exported.kurisu-symbol.json");
        lib.export_to("t-box", &exported).unwrap();
        let back: SymbolDef = serde_json::from_str(&std::fs::read_to_string(&exported).unwrap()).unwrap();
        assert_eq!(back.id, "t-box");
        assert!(lib.remove_symbol("door-single").is_err(), "内置符号不可删");
        lib.remove_symbol("t-box").unwrap();
        assert!(lib.get("t-box").is_none());
        assert!(!saved.exists(), "单符号文件随删除移除");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_dir_reads_symbol_files() {
        let dir = std::env::temp_dir().join(format!("kurisu_sym_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("box.kurisu-symbol.json");
        std::fs::write(&file, serde_json::to_string(&box_def()).unwrap()).unwrap();
        let arr = dir.join("list.kurisu-symbol.json");
        let mut second = box_def();
        second.id = "t-box-2".into();
        second.name = "第二个".into();
        std::fs::write(&arr, serde_json::to_string(&vec![second]).unwrap()).unwrap();
        std::fs::write(dir.join("readme.txt"), "x").unwrap();

        let mut lib = SymbolLibrary::new();
        assert_eq!(lib.load_dir(&dir).unwrap(), 2);
        assert!(lib.get("t-box").is_some() && lib.get("t-box-2").is_some());
        let missing = dir.join("nope");
        assert_eq!(lib.load_dir(&missing).unwrap(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn symbol_survives_serde() {
        let d = box_def();
        let text = serde_json::to_string(&d).unwrap();
        let back: SymbolDef = serde_json::from_str(&text).unwrap();
        assert_eq!(back, d, "序列化要能原样回来（图库文件就是它）");
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    use crate::annotations::{Annotation, Shape, Style};

    fn note(shape: Shape, page: usize) -> Annotation {
        Annotation {
            id: 1,
            page,
            shape,
            style: Style::default(),
            content: String::new(),
            from_pdf: false,
            visible: true,
            locked: false,
            rot: 0.0,
            label_off: Pt::default(),
            symbol_texts: Vec::new(),
        symbol_size_locked: false,
        }
    }

    #[test]
    fn capturing_a_drawing_normalizes_to_unit_box() {
        let rect = note(
            Shape::Rect {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(1000.0, 1000.0),
            },
            0,
        );
        let line = note(
            Shape::Line {
                a: Pt::new(100.0, 100.0),
                b: Pt::new(1000.0, 1000.0),
                bulge: 0.0,
            },
            0,
        );
        let (def, skipped) =
            SymbolDef::from_annotations(&[&rect, &line], "my-door".to_string(), "我的门".into(), SymbolCategory::Door);
        assert_eq!(skipped, 0, "这两种形状都该收下");
        assert_eq!(def.paths.len(), 2);
        assert_eq!(def.id, "my-door");
        for path in &def.paths {
            for (u, v) in &path.points {
                assert!((0.0..=1.0).contains(u), "u 越界：{u}");
                assert!((0.0..=1.0).contains(v), "v 越界：{v}");
            }
        }
        assert!(def.paths[0].closed, "矩形是闭合轮廓");
        assert!(!def.paths[1].closed, "直线不是闭合的");
    }

    #[test]
    fn non_unit_aspect_keeps_proportions() {
        let rect = note(
            Shape::Rect {
                a: Pt::new(0.0, 0.0),
                b: Pt::new(200.0, 400.0),
            },
            0,
        );
        let (def, _) =
            SymbolDef::from_annotations(&[&rect], "tall".to_string(), "竖条".into(), SymbolCategory::Other);
        let pts = &def.paths[0].points;
        let (max_u, max_v) = pts
            .iter()
            .fold((0.0f32, 0.0f32), |(u, v), p| (u.max(p.0), v.max(p.1)));
        assert!((max_u - 0.5).abs() < 1e-3, "宽只剩一半：{max_u}");
        assert!((max_v - 1.0).abs() < 1e-3, "高是满的：{max_v}");
    }

    #[test]
    fn measurements_and_images_are_skipped() {
        let m = note(Shape::MeasureLen {
            points: vec![Pt::new(0.0, 0.0), Pt::new(50.0, 0.0)],
        }, 0);
        let img = note(Shape::Image {
            asset: "abc".into(),
            a: Pt::new(0.0, 0.0),
            b: Pt::new(10.0, 10.0),
        }, 0);
        let (def, skipped) =
            SymbolDef::from_annotations(&[&m, &img], "x".to_string(), "x".into(), SymbolCategory::Other);
        assert_eq!(skipped, 2, "测量和图片不该进图库");
        assert!(def.paths.is_empty());
    }

    #[test]
    fn saved_symbol_can_be_loaded_back() {
        // 目录名区分开，避免并行测试共用目录
        let dir = std::env::temp_dir().join(format!("kurisu_sym_capture_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rect = note(Shape::Rect { a: Pt::new(0.0, 0.0), b: Pt::new(10.0, 10.0) }, 0);
        let (def, _) = SymbolDef::from_annotations(&[&rect], "roundtrip".to_string(), "往返".into(), SymbolCategory::Sanitary);
        let path = def.save_to_dir(&dir).expect("应该能存");
        assert!(path.exists());

        let mut lib = SymbolLibrary::new();
        assert_eq!(lib.import_file(&path).expect("应该能读"), 1);
        let back = lib.get("roundtrip").expect("读回来应该有");
        assert_eq!(back.name, "往返");
        assert_eq!(back.category, SymbolCategory::Sanitary);
        assert_eq!(back.paths.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// 路径穿越 id 被拒，合法 id 可写。
    #[test]
    fn sanitize_id_rejects_path_traversal() {
        assert!(sanitize_id(r"..\\..\\Users\\Public\\x").is_err());
        assert!(sanitize_id("a/b").is_err());
        assert!(sanitize_id("").is_err());
        assert!(sanitize_id(&"x".repeat(65)).is_err());
        assert_eq!(sanitize_id(" door-1_2 ").unwrap(), "door-1_2");

        let dir = std::env::temp_dir().join(format!("kurisu_symbol_p12_{}", std::process::id()));
        let mut def = SymbolDef {
            id: String::from("../escape"),
            name: String::from("x"),
            category: SymbolCategory::Sanitary,
            tags: Vec::new(),
            paths: Vec::new(),
            texts: Vec::new(),
        };
        assert!(def.save_to_dir(&dir).is_err(), "穿越 id 不能写出文件");
        let mut lib = SymbolLibrary::new();
        assert!(!lib.add(def.clone()), "非法 id 不能进图库");
        def.id = String::from("ok-id_1");
        assert!(def.save_to_dir(&dir).is_ok());
        assert!(lib.add(def));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn elevation_auto_size_follows_gb_sheet_format() {
        let lib = SymbolLibrary::builtin();
        let def = lib.get("yq-elevation").expect("内置应有源泉标高符号");
        assert_eq!(def.texts.len(), 1);
        assert_eq!(def.texts[0].text, "±0.000");
        // A3 图幅（842×595pt 约 297×210mm）：3.5mm 字高 → 符号高约 7.25mm
        let (w3, h3) = def.auto_size_box(842.0, 595.0).unwrap();
        assert!((h3 - 7.25 * 72.0 / 25.4).abs() < 0.2, "A3 高 {h3}");
        assert!((w3 / h3 - 14.0 / 7.25).abs() < 0.02);
        // A1 图幅（约 841×594mm → 2384×1684pt）：5mm 字高
        let (_, h1) = def.auto_size_box(2384.0, 1684.0).unwrap();
        assert!((h1 - 7.25 * 5.0 / 3.5 * 72.0 / 25.4).abs() < 0.3, "A1 高 {h1}");
        // 门符号等没有国标自动规则
        if let Some(door) = lib.all().iter().find(|d| d.category == SymbolCategory::Door) {
            assert!(door.auto_size_box(842.0, 595.0).is_none());
        }
    }

}
