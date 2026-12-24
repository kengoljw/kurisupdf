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
| R4-3 | 拆 `handle_annotation_input`：按下时的取色/手柄链拆为 `try_pressed_handles` + `try_pick_color` / `try_label_drag` / `try_rotate_handle` / `try_vertex_handle` / `try_edge_midpoint_handle` / `try_arc_handle` / `try_edge_line_handle`，优先级顺序保持 0 → 0.5 → 1 → 2 → 3 → 4 | `cargo test` 全绿（315 项口径不变，9 ignored） |
| R4-1 | `user_hash()` 走修订号缓存：`AnnotStore` 新增 `#[serde(skip)] rev` 与 `user_hash_cache: Cell<Option<(u64,u64)>>`；写入口（`get_mut`/`selected_mut`、`add`、`delete_selected`、`clear_user`、`reorder`、`undo`/`redo`）及比例尺/单位/自动编号等直接改字段处调用 `touch()`；调试构建在修订号未变时重算并 `debug_assert_eq!` 守卫 | 新增 `user_hash_tracks_edits_undo_and_redo`、`user_hash_ignores_pdf_annotations_without_touch`；`cargo test` 全绿（lib 177 + bin 131，9 ignored） |

R4-1 原先在代码里并不存在（`user_hash()` 每帧 FNV 全量计算，无 `rev` 字段），现已按「写入口 + 守卫」方案补做，见上表。

---

## 2. 已完成项 A：R4-2 + R4-11 页面局部坐标网格缓存

- 已落地：新增 `src/app_mesh_cache.rs`，每标注 id 一条 `CachedMesh`，在页面局部像素坐标里用 egui `Tessellator` 预三角化一次（保留羽化 AA），每帧只做视图 90° 旋转 + 平移写回顶点，跳过每帧 lyon 填充三角化与描边三角化。
- 覆盖：Rect、Ellipse、Line、Arrow、Polyline、Polygon（含云线/弧边）、Freehand、TextMark、MeasureArea（质心与 pt² 面积一并缓存，文字每帧按比例尺重算）。
- 失效：比对 page/页尺寸/缩放/像素密度/羽化参数/烘焙后形状/样式，变了才重建；平移与 90° 视图旋转不重建；删除标注在 `draw_annotations` 清缓存。
- 取舍：文字/标签/图章/尺寸/角度/半径/坐标/符号/图片/正片叠底填充仍走原路径。缓存三角化关闭像素网格对齐（否则结果依赖绝对屏幕坐标、平移会跳），羽化保留，需真机确认视觉。
- 验证：`cargo test` 全绿（lib 177 + bin 134，9 ignored）；新增 `mesh_cache_reuses_geometry_and_tracks_view_rotation`、`mesh_cache_only_covers_vector_only_shapes`、`offscreen_cached_annotation_really_paints`。

---

## 3. 已完成项 B：R4-3 拆 `handle_annotation_input`

- 已落地：按下时的取色与六段手柄链拆成 `try_pressed_handles` 及 7 个 `try_*` 私有方法（`src/app_input.rs`），命中顺序与早退逐段保持；未改数据模型与交互行为。
- 验证：`cargo test` 全绿（lib 175 + bin 131，9 ignored）。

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
