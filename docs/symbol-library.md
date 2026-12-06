# 建筑图库（符号库）

把建筑制图里反复出现的符号做成可拖放的**矢量图块**：门、窗、楼梯、洁具、家具、结构符号、索引号。
放上去以后就是普通标注——能选中、缩放、旋转、改颜色，也能写回 PDF。

> 状态：**接口已落地，UI 未接**。`src/symbols.rs` 已经有数据模型、放置几何、目录加载与 6 个单元测试；
> 工具栏面板、拖放交互、写回映射按下面「待接入」逐条补。

## 一、为什么是"归一化路径"而不是图片

图库符号必须是**矢量**，理由和界面图标一样：图纸缩放千倍也不能糊，写回 PDF 时也不必嵌入图片。

每个符号的路径都存**归一化坐标**（0..1，左下角原点，y 向上，和 PDF 一致），放置时按目标矩形拉伸：

```
SymbolPath.points: [(u, v), …]  ──place(a, b, rot)──►  Vec<Pt>（PDF 坐标）
```

这样一份符号能适配任意图幅/任意比例；默认尺寸由用户在图上拖出的框决定。

## 二、数据结构（已实现）

```rust
pub struct SymbolDef {
    pub id: String,                       // "door-single"
    pub name: String,                     // "单开门"
    pub category: SymbolCategory,         // 门/窗/楼梯/洁具/家具/结构/符号/其它
    pub tags: Vec<String>,                // 检索用
    pub paths: Vec<SymbolPath>,           // 归一化路径
    pub texts: Vec<SymbolText>,           // 符号自带的文字（编号、规格）
}

pub struct SymbolPath { points: Vec<(f32, f32)>, closed: bool, filled: bool }
pub struct SymbolText { at: (f32, f32), text: String, size_ratio: f32 }

pub struct SymbolLibrary { /* Vec<SymbolDef> */ }
```

`SymbolLibrary` 的能力：

| 方法 | 用途 |
|---|---|
| `builtin()` | 内置图例（单开门、双线窗），够验证放置/旋转/写回 |
| `load_dir(path)` | 读目录里的 `*.kurisu-symbol.json`（单对象或数组都行；目录不存在返回 0） |
| `add / get / all` | 增查；重复 id 或空 id 会被拒 |
| `categories()` | 图库面板左侧分组（分类 + 数量） |
| `search(kw)` | 名称 / id / 标签 / 分类名 模糊搜 |

放置几何：

| 方法 | 说明 |
|---|---|
| `SymbolDef::place(a, b, rot)` | 归一化路径 → PDF 坐标点集 `(Vec<Pt>, closed, filled)`，绕矩形中心旋转 |
| `SymbolDef::place_texts(a, b, rot)` | 自带文字的位置 + 字号（= 符号高度 × `size_ratio`） |
| `SymbolDef::normalized_bounds()` | 列表缩略图用 |
| `SymbolDef::is_scale_sensitive()` | 门/窗/洁具/家具按实际尺寸缩放 |

## 三、符号文件格式

符号和图纸一样走 JSON，放在 exe 旁的 `symbols/` 目录（绿色软件：目录不存在就用内置图例）：

```json
{
  "id": "door-single",
  "name": "单开门",
  "category": "Door",
  "tags": ["门", "平开"],
  "paths": [
    { "points": [[0,0],[0.82,0]], "closed": false, "filled": false },
    { "points": [[0,0],[0,1],[1,1]], "closed": true, "filled": false }
  ],
  "texts": [{ "at": [0.5,0.5], "text": "M1", "size_ratio": 0.12 }]
}
```

文件名规则：`<任意名字>.kurisu-symbol.json`。

## 四、待接入（下一阶段要做的）

1. **形状**：`Shape::Symbol { id: String, a: Pt, b: Pt }` + `Annotation.rot`（旋转已经存在）。
   - 命中检测：按 `place()` 的路径距离，或直接用包围盒
   - 绘制：复用 `paint_path`，颜色跟随标注样式
   - 缩放：拖角点即改 `a`/`b`（等比由 `Shift` 控制，已有机制）
2. **写回 PDF**：符号是纯路径 → 走「多段线/多边形」写回（`/PolyLine`、`/Polygon`），
   旋转已经在 `pdfwrite` 里烘焙过，`Shape::rotated()` 只需补一个 `Symbol` 分支（把路径展开成点）。
3. **图库面板**：工具栏加一个「图库」按钮（图标 `building`），弹出可搜索面板：
   - 左侧分类、右侧缩略图网格（缩略图 = `place()` 到 64×64 再画）
   - 双击 / 拖到画布即放置；放置时按当前比例尺给一个默认尺寸（例如门宽 900mm）
4. **从图纸取符号**：选中一块区域 → 「存进图库」→ 弹出命名/分类，
   把该区域的标注转成归一化路径写入 `symbols/`。这是最实用的入口（用户图纸里的图例就是图库）。
5. **侧车**：符号标注存 `id + 两个角点 + 样式`，不存展开后的点，
   这样以后改图库（把门画得更好看）所有已放置的门都会跟着更新。

## 五、已经踩过的坑 / 约束

- **不要把符号做成图片**：写回要矢量化，且缩放会糊。
- **归一化坐标必须 y 向上**：和 PDF 一致，否则写回后上下颠倒（页面坐标是 y 向上的，屏幕才向下）。
- **符号 id 要稳定**：侧车只存 id，改名等于换符号。改样式请新增 id（`door-single-v2`）。
- **内置图例保持极简**：内置只在没有 `symbols/` 目录时兜底，别把一整套图例编进二进制。
