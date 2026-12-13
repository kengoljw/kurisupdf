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

## 启动基线（2026-12-13，G5：i7-9700 / 32GB / Win10 19045）

`KURISU_TIMING=1` 打出来的各阶段耗时。目的不是刷数字，而是**知道钱花在哪**：
每次加功能/改渲染都拿这张表对一遍，退化了能立刻看见。

| 文档 | 大小 | pdfium 打开 | 页面尺寸 | 侧栏 | 分块整页渲第 1 页 | **首页出图** |
|---|---|---|---|---|---|---|
| test_bookmarks.pdf（2 页小样） | 1 KB | <1 ms | 3 ms | <1 ms | 命中磁盘缓存 | **20 ms** |
| test_rot90.pdf（带 /Rotate） | 1 KB | <1 ms | 4 ms | <1 ms | 命中磁盘缓存 | **20 ms** |
| Syno_HIG_DS920_Plus_chs.pdf（真实手册） | 6.3 MB | 6 ms | 7 ms | 1 ms | 6 ms | **23 ms** |

读法：

- **首页出图 20–23 ms** 已经是"点开就有"的量级，瓶颈不在 CPU 也不在锁，
  而在**首次渲染必然要解析这一页的内容流**——这是 PDF 的物理成本，不是实现问题。
- 命中磁盘缓存时省掉的是整页渲染（真实图纸一页 0.3–5 s），启动只剩打开文件 +
  上传纹理，所以小样上两种情况的 20 ms 几乎一样。
- 真正的慢只在**密集图纸的第一次打开**：`分块整页` 那一列会跳到 3000–5000 ms。
  这条路已经没法再快（像素 × 页面复杂度），要改善体验只能"先给预览图再补全清"
  （已有）和"区域渲染彻底接管深放大"（11.1 图块缓存）。

**结论**：启动路径不值得继续优化；11.1（区域图块缓存）才是最后一块体感大坑。
