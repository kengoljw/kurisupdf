# performance.md — 复杂度/性能优化报告

> 应用 `complexity-optimizer` 技能产出。扫描器 `analyze_complexity.py` 不支持 Rust，以下为人工热点分析（读过源码）。**报告模式：未改任何文件**。

## 基线

Rust + PDFium（FFI）+ egui；测试 `cargo test`，构建 `cargo build --release`。性能敏感路径：渲染线程（render.rs）、区域渲染（pdfffi.rs）、缩略图（sidebar.rs）、连续滚动请求（main.rs `request_continuous`）、吸附（snap.rs）、画布绘制（paint_*）。

## 排名发现（按影响）

| # | 位置 | 现状与代价 | 建议 | 风险/验证 |
|---|---|---|---|---|
| 1 | `render.rs:99` `request_batch` / `:321` `request` | `busy.fetch_add(n)`，被顶掉批次不发结果、`poll` 不减 → `is_busy()` 永久为真 → 每帧 `request_repaint()`，永不空闲（常驻 CPU） | 顶掉旧批时回退差额，或改"在途代次"标志 | 低；新测试 + 任务管理器看 CPU 回落 |
| 2 | `render.rs:237-239` `abort` | `batch_gen` 只在批次间变，渲染期不 `try_recv` → `abort()` 恒 false，被顶掉慢整页没被打断（白烧锁几秒） | `request_batch` 递增 `Arc<AtomicU64>` 代次，横条边界读 | 低；新测试 + `KURISU_TIMING` |
| 3 | `pdfffi.rs:230` `render_page_strips` | 满幅 `Color32` 一次性分配（16MP≈64MB），整页渲染主导分配 | 流式逐条上传；低内存档降满幅上限（已有 `max_render_pixels`） | 中；`KURISU_CACHE_MP=12` 测峰值 |
| 4 | `main.rs:2718` `request_continuous` | 每帧重算 `visible_pages` + 每可见页 `region_request_if_needed` | 缓存可见集，仅视口变化时重算 | 低；滚动压测看 CPU |
| 5 | `pdfffi.rs:341` `render_region` | BGRA→RGBA 每像素 swap + `from_rgba_unmultiplied` 再拷一遍 | 渲染成 RGBA 或跳过第二次拷贝 | 低；区域渲染往返时间 |
| 6 | `pdfffi.rs:232` 横条 0.6MP | 魔数，低内存机单条偏大（锁占用 0.1–0.3s） | 按 `mem::low_memory()` 自适应（低内存 0.3MP） | 低；低内存档测「清晰化中」时长 |
| 7 | `sidebar.rs:366` `thumb_loop` | 每张缩略图解析整页（大图纸 0.5–3s/张） | 已有 `background_allowed(400)` 让路；可再按缩略图尺寸降采样目标宽 | 低；20 页图纸侧栏填满时间 |

**结论**：**#1、#2 是唯一"常驻"级问题**（CPU 不回落 + 白烧锁），互相关联，建议一起修。

## 启动基线（2026-12-13，G5：i7-9700 / 32GB / Win10 19045）

`KURISU_TIMING=1` 各阶段耗时：

| 文档 | 大小 | pdfium 打开 | 页面尺寸 | 侧栏 | 分块整页渲第 1 页 | **首页出图** |
|---|---|---|---|---|---|---|
| test_bookmarks.pdf（2 页小样） | 1 KB | <1 ms | 3 ms | <1 ms | 命中磁盘缓存 | **20 ms** |
| test_rot90.pdf（带 /Rotate） | 1 KB | <1 ms | 4 ms | <1 ms | 命中磁盘缓存 | **20 ms** |
| Syno_HIG_DS920_Plus_chs.pdf（真实手册） | 6.3 MB | 6 ms | 7 ms | 1 ms | 6 ms | **23 ms** |

首页出图 20–23 ms 已是"点开就有"；命中磁盘缓存省掉整页渲染（真实图纸一页 0.3–5 s）；密集图纸首次打开的分块整页跳到 3000–5000 ms。**结论：启动路径不值得继续优化；11.1 区域图块缓存才是最后一块体感大坑**。

## 区域图块缓存（11.1，2026-12-13）

视口区域先**往外扩到 512 px 网格**再请求，结果按像素总量 LRU（对齐让平移后命中同一块缓存）。A/B 实测（grid_test.pdf，1200%，第 30 帧平移 500 px、第 45 帧移回来，`KURISU_REGION_LOG=1`）：

| | 平移出去 | 平移回来 |
|---|---|---|
| 有缓存 | 新块，渲一次（~15 ms/块 2048×1536） | **命中缓存，0 次 PDFium 调用** |
| `KURISU_NO_REGION_CACHE=1` | 新块，渲一次 | 又渲一次（白烧 15~300 ms） |

密集图纸单块 0.1–0.3 s。

## 全文搜索：文本层缓存（11.5，2026-12-13）

每页抽成"字符 + 包围盒"存入内存（后台线程，按 `doc_gen` 失效），之后搜索为纯字符串匹配（首次需 `FPDFText_LoadPage` 解析整页）。实测（`KURISU_TIMING=1`，同一进程内连搜两个词）：

| 文档 | 首次（含抽取全部页） | 第二次（纯匹配） |
|---|---|---|
| test_bookmarks.pdf（2 页） | 173 ms | **18 ms** |
| Syno HIG 手册（23 页 / 7.4 MB） | 418 ms | **14 ms** |

首次耗时只出现在该文档第一次搜索；密集图纸（一页几十万字符）数秒级，但跑在后台线程，界面不冻。

## 整页渲染流式分条（11.3，2026-12-14）

- `pdfffi::render_page_strips_streamed` 每条渲完立刻回调，经同一结果通道发回主线程（中间结果带 `progress`，不占在途计数），主线程收到即 `load_texture` 上传成独立纹理，放进每页暂存区 `streaming_page`；未收齐不替换正式纹理（旧图继续顶着）
- 横条首尾相接盖满整页（`strips_cover`）后，最终流式完成结果把暂存区整页挪进 `page_textures`；多条纹理按 y 依次贴（`paint_page_tex` / `paint_page_uv_in_rect`），正片叠底在无单张纹理时退回普通填充近似
- 磁盘缓存用 `pagecache::StripWriter` 边渲边写 `.tmp`，最后一条写完才原子改名；中途放弃/失败 `Drop` 删掉 `.tmp`
- CPU 像素：只有**当前页**仍攒一份整页（吸附/吸管需要），其余页只留纹理；渲染线程和非当前页的整页临时大 buffer 已消失
