//! 建筑图库（符号库）——**接口预留**，供后续阶段接上 UI 与写回。
//!
//! 目标：把建筑制图里反复出现的符号（门、窗、楼梯、洁具、家具、标高、索引号…）
//! 做成可拖放的图块。放上去之后仍然是**矢量标注**：能缩放、旋转、改颜色，
//! 也能写回 PDF（和普通标注走同一条烘焙路径）。
//!
//! 当前阶段只落数据模型与几何（都有单元测试），不接 UI：

use serde::{Deserialize, Serialize};

use crate::annotations::Pt;

/// 符号分类（图库面板按它分组）。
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

/// 一条路径。坐标是**归一化**的（0..1，左下角为原点，和 PDF 的 y 向上一致），
/// 放置时按目标矩形的宽高拉伸，所以同一份符号能用在任意图幅上。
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

/// 符号里自带的文字（例如门的编号、洁具的规格）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolText {
    /// 归一化位置
    pub at: (f32, f32),
    pub text: String,
    /// 字号相对符号高度的比例
    #[serde(default = "default_text_ratio")]
    pub size_ratio: f32,
}

fn default_text_ratio() -> f32 {
    0.12
}

/// 一个图库符号。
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
    /// 是否在建制图里通常需要按比例缩放（门宽、洁具等按实际尺寸）。
    pub fn is_scale_sensitive(&self) -> bool {
        matches!(
            self.category,
            SymbolCategory::Door
                | SymbolCategory::Window
                | SymbolCategory::Sanitary
                | SymbolCategory::Furniture
        )
    }

    /// 把归一化路径放到 `a`–`b` 指定的矩形里（PDF 坐标，y 向上），
    /// 再绕矩形中心旋转 `rot` 弧度。返回 (点集, 闭合, 填充)。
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

    /// 符号里文字的实际位置与字号（相对符号高度）。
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

    /// 包围盒（归一化），用于列表里画缩略图。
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

/// 图库：一组符号 + 检索。
#[derive(Clone, Debug, Default)]
pub struct SymbolLibrary {
    defs: Vec<SymbolDef>,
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
        if def.id.trim().is_empty() || self.get(&def.id).is_some() {
            return false;
        }
        self.defs.push(def);
        true
    }

    pub fn get(&self, id: &str) -> Option<&SymbolDef> {
        self.defs.iter().find(|d| d.id == id)
    }

    pub fn all(&self) -> &[SymbolDef] {
        &self.defs
    }

    /// 按分类统计（图库面板的左侧分组）。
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

    /// 名称 / 标签 / 分类名 模糊搜（不区分大小写）。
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

    /// 从目录加载 `*.kurisu-symbol.json`（每个文件一个符号，或一个数组）。
    /// 缺目录不算错误，返回 0。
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
                    if self.add(d) {
                        n += 1;
                    }
                }
            } else if let Ok(def) = serde_json::from_str::<SymbolDef>(&text) {
                if self.add(def) {
                    n += 1;
                }
            } else {
                return Err(format!("{path:?} 不是合法的符号定义"));
            }
        }
        Ok(n)
    }

    /// 内置图例：门、窗（够验证放置/旋转/写回，正式图库后续补全）。
    pub fn builtin() -> Self {
        let mut lib = Self::new();
        // 单开门：一段墙体 + 门扇 + 90° 开启弧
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
        // 窗：两条平行线 + 两端封口
        lib.add(SymbolDef {
            id: "window-double".into(),
            name: "双线窗".into(),
            category: SymbolCategory::Window,
            tags: vec!["窗".into()],
            paths: vec![
                SymbolPath::outline(
                    vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
                    false,
                ),
                SymbolPath::line(vec![(0.0, 0.34), (1.0, 0.34)]),
                SymbolPath::line(vec![(0.0, 0.66), (1.0, 0.66)]),
            ],
            texts: vec![],
        });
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
        // 左下角 = a，右上角 = b
        assert!((pts[0].x - 100.0).abs() < 0.01 && (pts[0].y - 200.0).abs() < 0.01);
        assert!((pts[2].x - 140.0).abs() < 0.01 && (pts[2].y - 260.0).abs() < 0.01);
        // 文字在正中，字号 = 高度 × 比例
        let (tp, text, size) = d.place_texts(Pt::new(100.0, 200.0), Pt::new(140.0, 260.0), 0.0)[0]
            .clone();
        assert_eq!(text, "桌");
        assert!((tp.x - 120.0).abs() < 0.01 && (tp.y - 230.0).abs() < 0.01);
        assert!((size - 60.0 * 0.2).abs() < 0.01);
    }

    #[test]
    fn place_rotates_around_the_box_centre() {
        let d = box_def();
        // 40×20 的框，转 180° / 90° 才能验出方向
        let a = Pt::new(0.0, -10.0);
        let b = Pt::new(40.0, 10.0);
        // 转 180°：角点跑到对角
        let (pts, _, _) = d.place(a, b, std::f32::consts::PI)[0].clone();
        assert!((pts[0].x - 40.0).abs() < 0.01 && (pts[0].y - 10.0).abs() < 0.01);
        // 转 90°：包围盒的高宽互换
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
        // 名称 / 标签 / 分类名都能搜到
        for kw in ["测试", "desk", "家具"] {
            assert_eq!(lib.search(kw).len(), 1, "搜不到：{kw}");
        }
        assert!(lib.search("不存在的词").is_empty());
        assert_eq!(lib.search("").len(), 1, "空关键字返回全部");
    }

    #[test]
    fn builtin_symbols_are_placeable() {
        let lib = SymbolLibrary::builtin();
        assert!(lib.len() >= 2);
        let door = lib.get("door-single").unwrap();
        assert!(door.is_scale_sensitive());
        let placed = door.place(Pt::new(0.0, 0.0), Pt::new(100.0, 100.0), 0.0);
        assert_eq!(placed.len(), 3, "门 = 墙线 + 门扇 + 开启弧");
        // 开启弧应是一串点而不是直线
        assert!(placed[2].0.len() > 8);
        // 所有点都在框内（留一点数值容差）
        for p in &placed[2].0 {
            assert!(p.x >= -0.01 && p.x <= 100.01 && p.y >= -0.01 && p.y <= 100.01);
        }
    }

    #[test]
    fn load_dir_reads_symbol_files() {
        let dir = std::env::temp_dir().join(format!("kurisu_sym_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("box.kurisu-symbol.json");
        std::fs::write(&file, serde_json::to_string(&box_def()).unwrap()).unwrap();
        // 单个文件里放数组也要支持
        let arr = dir.join("list.kurisu-symbol.json");
        let mut second = box_def();
        second.id = "t-box-2".into();
        second.name = "第二个".into();
        std::fs::write(&arr, serde_json::to_string(&vec![second]).unwrap()).unwrap();
        // 无关文件应被忽略
        std::fs::write(dir.join("readme.txt"), "x").unwrap();

        let mut lib = SymbolLibrary::new();
        assert_eq!(lib.load_dir(&dir).unwrap(), 2);
        assert!(lib.get("t-box").is_some() && lib.get("t-box-2").is_some());
        // 目录不存在不算错误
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
