# performance.md — 复杂度/性能优化报告

> 应用 `complexity-optimizer` 技能（Kappaemme-git/codex-complexity-optimizer）产出。
> 该技能自带扫描器 `analyze_complexity.py` **不支持 Rust**，故以下为人工热点分析，
> 结论均读过源码。**报告模式：未改任何文件**，只列排名与建议。

## 基线

- 语言/框架：Rust + PDFium（FFI）+ egui；测试 `cargo test`，构建 `cargo build --release`。
- 性能敏感路径：渲染线程（render.rs）、区域渲染（pdfffi.rs）、缩略图（sidebar.rs）、
  连续滚动请求（main.rs `request_continuous`）、吸附（snap.rs）、画布绘制（paint_*）。

## 排名发现（按影响）

| # | 位置 | 现状与代价 | 现复杂度 | 建议 | 改后 | 风险 | 验证 |
|---|---|---|---|---|---|---|---|
| 1 | `render.rs:99` `request_batch` / `:321` `request` | `busy.fetch_add(n)`，被顶掉的批次不发结果、`poll` 不减 → `is_busy()` 永久为真 → 每帧 `request_repaint()`，**永不空闲**（常驻 CPU） | 计数泄漏（无界增长） | 顶掉旧批时回退差额，或改"在途代次"标志 | O(1)，不再泄漏 | 低（局部） | 新增测试 + 任务管理器看 CPU 回落 |
| 2 | `render.rs:237-239` `abort` | `batch_gen` 只在批次间变，渲染期间不 `try_recv` → `abort()` 恒 false → 被顶掉的慢整页**没被真正打断**，白烧锁几秒 | 死代码 | `request_batch` 递增 `Arc<AtomicU64>` 代次，横条边界读 | 过期渲染立即终止 | 低 | 新测试 + `KURISU_TIMING` 观察 |
| 3 | `pdfffi.rs:230` `render_page_strips` | 满幅 `Color32` 一次性分配（16MP≈64MB），整页渲染的**主导分配**，低内存机直接顶到预算 | O(w·h) 内存 | 流式逐条上传；低内存档降满幅上限（已有 `max_render_pixels`） | 峰值内存减半 | 中（涉及纹理上传时序） | `KURISU_CACHE_MP=12` 测峰值 |
| 4 | `main.rs:2718` `request_continuous` | 每帧重算 `visible_pages` + 每可见页 `region_request_if_needed` | O(可见页) 每帧 | 缓存可见集，仅视口变化时重算 | 减少每帧重复 | 低 | 滚动压测看 CPU |
| 5 | `pdfffi.rs:341` `render_region` | BGRA→RGBA 每像素 swap + `from_rgba_unmultiplied` 再拷一遍 | O(像素)×2 | 渲染成 RGBA 或跳过第二次拷贝（微优化） | 省一次全量拷贝 | 低 | 区域渲染往返时间对比 |
| 6 | `pdfffi.rs:232` 横条 0.6MP | 魔数，低内存机单条仍偏大（锁占用 0.1–0.3s） | 常量 | 按 `mem::low_memory()` 自适应（低内存 0.3MP） | 锁占用更短 | 低 | 低内存档测「清晰化中」时长 |
| 7 | `sidebar.rs:366` `thumb_loop` | 每张缩略图解析整页（大图纸 0.5–3s/张） | O(页数×页复杂度) | 已加 `background_allowed(400)` 让路；可再按缩略图尺寸降采样目标宽 | 侧栏更快填充 | 低 | 20 页图纸侧栏填满时间 |

## 结论

- **#1、#2 是唯一"常驻"级问题**（CPU 不回落 + 白烧锁），且互相关联，建议一起修，收益最大。
- 其余是常数因子/峰值内存项，不改变大 O，但对"低内存公司机"有实际体感收益，按需做。
- **未改动任何文件**（报告模式）。
