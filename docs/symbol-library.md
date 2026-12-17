# 建筑图库（符号库）

把建筑制图常用符号做成可拖放的**矢量图块**：门、窗、楼梯、洁具、家具、结构符号、索引号。放置后就是普通标注——可选中、缩放、旋转、改颜色，也能写回 PDF。

> 状态：**接口已落地，UI 未接**。`src/symbols.rs` 已有数据模型、放置几何、目录加载与 6 个单元测试；工具栏面板、拖放交互、写回映射按「待接入」补。

## 一、归一化路径（不是图片）

符号必须是**矢量**（缩放不糊，写回不嵌图片）。路径存**归一化坐标**（0..1，左下角原点，y 向上，与 PDF 一致），放置时按目标矩形拉伸：

```
SymbolPath.points: [(u, v), …]  ──place(a, b, rot)──►  Vec<Pt>（PDF 坐标）
```

一份符号适配任意图幅/比例；默认尺寸由用户在图上拖出的框决定。

## 二、数据结构（已实现）

```rust
pub struct SymbolDef {
    pub id: String,                       // "door-single"
    pub name: String,                     // "单开门"
    pub category: SymbolCategory,         // 门/窗/楼梯/洁具/家具/结构/符号/其它
    pub tags: Vec<String>,                // 检索用
    pub paths: Vec<SymbolPath>,           // 归一化路径
    pub texts: Vec<SymbolText>,           // 符号自带文字（编号、规格）
}
pub struct SymbolPath { points: Vec<(f32, f32)>, closed: bool, filled: bool }
pub struct SymbolText { at: (f32, f32), text: String, size_ratio: f32 }
pub struct SymbolLibrary { /* Vec<SymbolDef> */ }
```

- `SymbolLibrary`：`builtin()` 内置图例（单开门、双线窗）；`load_dir(path)` 读 `*.kurisu-symbol.json`（单对象或数组；目录不存在返回 0）；`add/get/all` 增查（重复/空 id 被拒）；`categories()` 分类+数量；`search(kw)` 名称/id/标签/分类名模糊搜
- `SymbolDef`：`place(a, b, rot)` 归一化路径 → PDF 点集 `(Vec<Pt>, closed, filled)`，绕矩形中心旋转；`place_texts(a, b, rot)` 文字位置 + 字号（= 符号高度 × `size_ratio`）；`normalized_bounds()` 列表缩略图用；`is_scale_sensitive()` 门/窗/洁具/家具按实际尺寸缩放

## 三、符号文件格式

JSON 放在 exe 旁 `symbols/` 目录（不存在就用内置图例），文件名规则 `<任意名字>.kurisu-symbol.json`：

```json
{
  "id": "door-single", "name": "单开门", "category": "Door",
  "tags": ["门", "平开"],
  "paths": [
    { "points": [[0,0],[0.82,0]], "closed": false, "filled": false },
    { "points": [[0,0],[0,1],[1,1]], "closed": true, "filled": false }
  ],
  "texts": [{ "at": [0.5,0.5], "text": "M1", "size_ratio": 0.12 }]
}
```

## 四、待接入（下一阶段）

1. **形状**：`Shape::Symbol { id: String, a: Pt, b: Pt }` + `Annotation.rot`（已有）。命中按 `place()` 路径距离或包围盒；绘制复用 `paint_path`，颜色跟样式；缩放拖角点改 `a`/`b`（`Shift` 等比，已有）
2. **写回 PDF**：纯路径走 `/PolyLine`、`/Polygon`；旋转已在 `pdfwrite` 烘焙，`Shape::rotated()` 补 `Symbol` 分支把路径展开成点
3. **图库面板**：工具栏加「图库」按钮（图标 `building`），可搜索面板（左侧分类、右侧缩略图网格：`place()` 到 64×64）；双击/拖到画布即放置，按当前比例尺给默认尺寸（如门宽 900mm）
4. **从图纸取符号**：选中区域 →「存进图库」→ 命名/分类，把区域标注转归一化路径写入 `symbols/`
5. **侧车**：符号标注存 `id + 两个角点 + 样式`，不存展开点；改图库后已放置符号自动更新

## 五、约束

- **不要把符号做成图片**：写回要矢量化，缩放会糊
- **归一化坐标必须 y 向上**：与 PDF 一致，否则写回上下颠倒
- **符号 id 要稳定**：侧车只存 id，改名等于换符号；改样式新增 id（`door-single-v2`）
- **内置图例保持极简**：只在没有 `symbols/` 时兜底，不把整套图例编进二进制
