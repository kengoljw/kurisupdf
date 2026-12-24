# R-4 重构清单 — 已完成项与未完项

- 基线：`master` `4383d32`（v0.1.19 之上）
- 来源：`kurisupdf-R4重构清单-20261217.md`（第四轮盘点 + 第五轮补充）
- 说明：本文件只记录本轮落地的结果与剩余项的操作指引；原始行号和实测数据以原清单为准。

---

## 1. 已完成（提交 `4383d32`）

| 编号 | 改法 | 验证 |
|---|---|---|
| R4-4 | `push_undo` 快照旁存结构哈希（`UndoSnap { state, hash }`），栈顶比对不再重算 | `cargo test` 全绿 |
| R4-5 | 删除 3 处死代码：`geometry::has_self_intersection`、`AnnotStore::load_from_pdf`、`LineStyle::supports_cloud`（原清单第 4 处 `autosave_tick_legacy` 上游已移除） | 编译零警告 |
| R4-6 | bin 不再重复声明 `icons`/`icons_data`/`theme`，改为 `pub(crate) use kurisupdf::…`；测试数 321 → 315（R4-6 去掉 bin 内重复编译的 7 个测试，另新增 1 个视口裁剪测试） | `cargo test` |
| R4-7 | `img_tex` 改为 `HashMap<String, HashMap<bool, TextureHandle>>`，按 `&str` 查；新增 `icons::on_hover_text_lazy`，sidebar / 标签页 hover 文本延迟到真正悬停再生成 | `cargo test` |
| R4-9 | `app_paint` 每帧路径 3 处 `sample_arc` 改为 `for_each_arc_pt`（无分配） | `cargo test` |
| R4-10 | CSV 导出抽 `measure_value`，面积/长度各只算一次 | `cargo test` |
| R4-12 | `draw_annotations` 增加保守视口裁剪：`annotation_hull` 取控制点 + 弧控制点（`Shape::arc_ctrl`）包围盒，`annotation_visible` 转屏幕后判相交；选中/多选永不裁 | 新增测试 `viewport_culling_keeps_visible_and_selected` |

**未做但清单里标了「已完成」**：R4-1（`user_hash()` 改修订号）在本仓库代码里**并不存在**——`AnnotStore::user_hash` 仍是每帧 FNV 全量计算（`src/annotations/store.rs:285`），且没有 `rev` 字段。原清单引用的 `de765f1` 不在本仓库历史里。这不在本轮选定的范围内，如需要可按原清单 §1 的「约 40 个写入口 + 守卫」方案补做。

---

## 2. 未完项 A：R4-2 + R4-11 页面坐标 mesh 缓存（合并做）

### 目标

每帧不再重新三角化/描边三角化，改为：**页面坐标（PDF 点）预生成一次顶点/索引 → 每帧只做「缩放 + 平移」仿射后提交**。

- R4-2：填充（`geometry::fill_mesh` / `fill_mesh_uv`）改为页面坐标三角化 + 缓存。
- R4-11：绕过 egui tessellator，把描边/矩形的顶点在页面坐标预生成一次，每帧只做仿射并 `Mesh::add_triangle` 提交。

### 现状（本仓库当前代码）

| 位置 | 现状 |
|---|---|
| `src/app_paint.rs:156` `draw_annotations` | 每帧遍历全部标注（已有保守视口裁剪），逐条 `paint_shape` |
| `src/app_paint.rs:428` `paint_shape` | 每帧 `conv()` 做 `pdf_to_screen`，再用 `painter.add(egui::Shape::line/closed_line)` 交给 epaint 三角化 |
| `src/app_paint.rs:953` `paint_fill` | 每帧调 `geometry::fill_mesh` / `fill_mesh_uv`，lyon 重新三角化 |
| `src/app_paint.rs:1188` `paint_measure_area` | 同上：弧线采样 + `fill_mesh` 每帧重算 |
| `src/geometry.rs` `fill_mesh_sampled` | lyon `FillTessellator`，无缓存 |

### 建议做法

1. **缓存结构**：`HashMap<u64 /* annot id */, CachedMesh>`，每个条目存：
   - `geom_key`: 形状/旋转/样式的哈希（或直接用 `structural_hash` 局部字段），变了才失效；
   - `verts: Vec<egui::Pos2>`（页面坐标）、`indices: Vec<u32>`、`color` 等。
2. **失效点**：`get_mut` / `selected_mut` 的写入口（`src/annotations/store.rs:604,640`）、`apply_style_to_selected`、`undo`/`redo`、`load`/`clear`。建议按标注 id 失效：写入口调用 `invalidate(id)`；或者按 `geom_key` 惰性判等（简单且不会漏）。
3. **每帧仿射**：页面坐标 → 屏幕坐标是「缩放 + 平移 + 页面旋转（`rot_in_page`）」，把 `pdf_to_screen` 化简为对每个顶点做一次 `pos2(x * s + ox, (h - y) * s + oy)`（旋转按 90° 倍数分支），避免逐顶点调用 `page_origin`。
4. **羽化差异**：绕开 tessellator 后描边不再有 feathering/AA，视觉上会变硬边——**必须真机截图比对**，或先只做 R4-2（填充），R4-11 单独评估。

### 风险与验收

- 风险：高（失效点、旋转/缩放/平移下的坐标一致性、视觉 AA 差异）。
- 验收：
  - `KURISU_TIMING=1` 在密集图纸上对比改前改后帧耗时；
  - 同一批标注在缩放 25/100/400/1200%、平移、视图旋转 90/180/270° 下与改前**位置一致**（顶点允许 ±1e-3 误差）；
  - 几何/样式改动后立即重绘（无残留旧 mesh）；
  - `cargo test` 全绿。

---

## 3. 未完项 B：R4-3 拆 `handle_annotation_input`

### 现状

- 位置：`src/app_input.rs:31`，函数体约 **752 行**（`31`–`782` 行）。
- 结构：按优先级编号的六段链——0 测量文字拖动 / 0.5 旋转手柄 / 1 顶点手柄 / 2 边中点 / 3 线段弧高 / 4 边线；每段先 `hit_test` 再改状态、命中即 `return true`。

### 建议做法

照编号切成 5 个私有方法（`try_rotate_handle` / `try_vertex_handle` / `try_edge_mid` / `try_arc_handle` / `try_edge_line` 等），每个返回 `bool`；外层只保留「按顺序调用，任一返回 true 就收工」。每段都读写 `self.drag`/`self.draft`，所以只能传 `&mut self`，不换数据模型。

### 风险与验收

- 风险：中。命中顺序与早退必须**逐字保持**（顺序错了会出现「点顶点却拖了边」）。
- 验收：改前改后对同一串随机鼠标事件序列跑差分（事件流可复用 `dash_tests` 里现成的输入构造）；`cargo test` 全绿。

---

## 4. 复现 / 验证命令

```bash
cargo test
cargo build --release
KURISU_TIMING=1 target/release/kurisupdf.exe   # 真机看各阶段耗时
```

## 5. 参照数字（原清单，容器 Intel Celeron J4125 @ 2.00 GHz，`--release`）

| 项 | 现状 | 目标 |
|---|---|---|
| R4-2 填充 | 68 点弧多边形 `fill_mesh` 10 µs/条；512 点 135 µs/条 | 每帧 ~0.5 µs（仅仿射） |
| R4-11 epaint 三角化 | 200 条混样整帧 997 µs（45,680 顶点 / 68,400 三角） | 同批预算 mesh 330 → 90 µs；整帧 1.0–1.4 ms → ~250 µs |
| R4-12 视口裁剪 | 已实现（本轮） | 放大到 1200% 时省大头 |
