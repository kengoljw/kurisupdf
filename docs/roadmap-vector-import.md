---
topic: DOCIMPORT-VECTOR
触发：规划/实现/验收「PSD、AI、SVG、EPS 等设计文件导入」时读；排期对照、依赖选型、验收样张先查本文。
复检：90 天
---

# 设计文件导入路线图：PSD / AI / 矢量（读取 · 显示 · 转换导出 · 批注输出）

主路线图 [roadmap.md](roadmap.md) 的 15.x 阶段，2026-12-30 立项；并入 [dev-roadmap-g5.md](dev-roadmap-g5.md) 下一阶段总计划（P9），**暂缓实施**（2026-12-30 用户指示）。

## 1 需求边界

**做**：把 PSD / AI / SVG / EPS（及经桥接的 EMF/WMF/CDR 等）读进来 → 当一页图纸显示（缩放平移、缩略图、多开标签）→ 用现有十四种标注/测量直接批注 → 输出（另存 PDF、逐页 PNG、打印、侧车 `<文件>.kurisu.json`）。

**不做**（超出边界，不排期）：矢量节点编辑、图层内容修改、文字重排/字体替换、CDR/DWG 原生解析（走桥或 spike 后再定）。

保真口径（诚实清单，进帮助页）：

- PSD 文字层/形状层按栅格化显示（初版）；智能对象/调整层显示占位 + 名称清单；
- 混合模式初版只精确支持 Normal + 不透明度，其余按 Normal 近似并计数报告；
- CMYK/Lab 统一转 sRGB；16 位/浮点色深降到 8 位；
- 新 AI（PDF 兼容格式）按 PDF 直接打开；老 AI（EPS 流）不解析，给「转存 PDF/SVG 后打开」引导；
- .ai 的 Adobe 私有数据不还原，导出以栅格化页面为准。

## 2 架构定位（改动集中在「打开」一处，其余复用）

渲染 → 缓存 → 批注 → 导出全链路已存在：新增格式只需在 `open_pdf` 之前加一层「导入分派」，把非 PDF 文件变成「页尺寸已知的一批页面」，之后显示/批注/导出零改动。

| 环节 | 复用的现有设施 | 新增 |
|---|---|---|
| 打开分派 | 14.3（G5 计划 P3）将落地的 `open_any_path` 统一入口、文件 filter、空窗口拖入 | `docimport` 同级新模块 `vecimport`：`ImportKind` 分支挂进 `open_any_path`，按扩展名/魔数分派 |
| 页面模型 | `doc_state` 页尺寸/修订/旋转 | 导入页修订号 = 源文件 mtime + 导入档版本 |
| 显示 | 整页位图纹理 + 11.3 流式分条；11.1 区域图深度缩放 | 导入格式按页面粒度提供「渲染任务」回调 |
| 缓存 | `pagecache`/`regioncache`（LRU 400MB） | 缓存键加 `ImportKind` 与源哈希 |
| 批注/测量 | 十四种标注 + 侧车 + 写回标准 PDF | 无 |
| 导出 | `pdfwrite` 图片页路径、逐页 PNG、打印 | 无 |
| 错误与诊断 | 10.1 渲不出来的可见提示、10.2 `--diag` | 解析失败原因写诊断日志 |

## 3 技术选型（ADR 摘要，结论按惯例进 decisions.md）

| 格式 | 首选 | 许可证 | 备选 | 说明 |
|---|---|---|---|---|
| SVG | `resvg`（usvg + tiny-skia） | MPL-2.0，deny.toml 允许 | — | 官方参考实现；usvg 可拆矢量层供 15.8；纯 Rust 无 C 依赖 |
| PSD | `psd` crate | MIT | 外部转 PNG | 纯 Rust 读图层树；合成（含混合模式）自己做，见 §1 口径 |
| AI | PDF 兼容版走 pdfium（已有） | 无新依赖 | — | 扩展名放行 + 魔数判断；Gerber 私有段解析为后手 |
| EPS | Ghostscript（进程外） | AGPL，只可外部进程 | Inkscape 桥 | 不可作为 Cargo 依赖（license allowlist）；未安装给引导 |
| 通用桥 | Inkscape CLI（EMF/WMF/CDR/CGM/SK1…） | GPL，进程外 | LibreOffice Draw | 设置页检测 + 指引；转 PDF 后走现有链路 |
| DXF/DWG | 先 spike：`dxf` crate vs `ez-dxf` 侧车 vs ODA 转换器 | MIT / 外部 | — | 15.9 出结论再立项 |

## 4 阶段计划（主路线图的 15.x；G5 总计划的 P9，暂缓实施）

规模沿用主路线图：S ≈ 半天，M ≈ 1–2 天，L ≈ 3 天以上。

### V0 · 最小可用（暂缓，排期待定）

| 编号 | 内容 | 规模 | 状态 |
|---|---|---|---|
| 15.1 | 导入分派地基：`vecimport` 模块 + `ImportKind{Svg,Psd,AiPdf,Eps,External}`；`open_any` 按扩展名/魔数分派（`.ai` 头部判 `%PDF` 走 pdfium）；失败走 10.1 可见错误；文件 filter/拖入扩展 | S | ⬜ |
| 15.2 | SVG 导入：resvg 渲整页；viewBox→pt 页尺寸；SVG 单页无多页概念；后任务网格 + 11.1 区域图深度缩放 | S | ⬜ |
| 15.3 | PSD 导入：`psd` 读图层树；光栅层合成；文字/形状层栅格化 + 效果层提示清单；只读图层清单面板（组折叠仅影响清单） | M | ⬜ |
| 15.4 | 输出打通：另存 `<文件>.pdf`（图片页路径）；逐页 PNG；打印；批注照常（侧车 + 写回标准 PDF 一路径） | S | ⬜ |

V0 验收：`cargo test`（新增：SVG 尺寸解析 / PSD 图层树 / `.ai` 分派 / 导入缓存键单测）+ §6 样张清单 + `cargo deny check licenses` + `python scripts/check_docimport-roadmap.py --json` = 0。

### V1 · 格式扩展与保真（暂缓，排期待定）

| 编号 | 内容 | 规模 | 状态 |
|---|---|---|---|
| 15.5 | AI 增强：PDF 兼容 .ai 放行直开（图标 + 类型显示「AI」）；Gerber 私有段解析出真矢量/图层（尽力而为，失败回退 PDF 渲染） | M | ⬜ |
| 15.6 | EPS 导入：Ghostscript 进程外转换（检测安装 → 转换 → 缓存 → 打开）；多页 DSC；未安装给引导文案不崩 | M | ⬜ |
| 15.7 | Inkscape 桥：EMF/WMF/CDR/CGM 等经 CLI 转 PDF/SVG 后打开；设置页「桥接转换器」检测与指引；转换结果缓存 | M | ⬜ |
| 15.8 | SVG 矢量级渲染：usvg 路径接矢量层输出（文字转路径，帮助页免责）；路径数超阈值降级整页位图 | M | ⬜ |
| 15.9 | DXF/DWG spike：三种方案 PoC 对比（保真/工作量/许可），结论只记本文，不直接进版 | S | ⬜ |

### V2 · 增强（按反馈排序）

| 编号 | 内容 | 规模 | 状态 |
|---|---|---|---|
| 15.10 | PSD 智能对象/调整层：包围盒占位 + 名称/参数列表 | M | ⬜ |
| 15.11 | 导出 PNG/JPEG 倍率选择 + 批量页 | S | ⬜ |
| 15.12 | 图层显隐控制（PSD 图层、SVG id）：只控制显示与导出，不改内容 | M | ⬜ |
| 15.13 | 批量转换 CLI：`kurisupdf.exe --convert <目录> --to pdf` | S | ⬜ |

### 后置池（不排期）

CDR 原生解析（格式私有、无维护库）→ 15.7 桥；DWG 原生（ODA SDK 许可/闭源）→ 15.9 结论；CGM/HPGL/SHP → 15.7 桥按需逐个验证；InDesign/Office 图形页 → 另立 topic。

## 5 里程碑

| 档 | 内容 | 出口判据 |
|---|---|---|
| V0 | 15.1–15.4：SVG + PSD 可开、可标、可出 PDF | 判据脚本 0 + 样张清单全过 + cargo deny 过 |
| V1 | 15.5–15.9：AI/EPS/桥 + 矢量级 SVG + DXF/DWG spike | 同上 + EPS 样张过 |
| V2 | 15.10–15.13 按反馈排序 | 按单项验收 |

排期：暂缓实施（2026-12-30 用户指示），等 MinerU 主线（14.x / P1–P8）收尾或用户发话后开工；版本号实施时定，不占 0.2.x。

## 6 验收样张（`assets/samples/import/`，入库前确认无版权问题）

sample.svg（文字+渐变+嵌套组）、sample-layers.psd（≥3 光栅层 + 1 文字层 + 1 组 + 1 调整层）、sample-ai.pdf（Illustrator 存 PDF 兼容）、sample-old.ai（EPS 流老 AI）、sample.eps（单页/多页各一）、sample.emf、sample.wmf、sample.dxf。每张配一行「期望显示 / 已知偏差」记录在本文附表，人工验收逐行打勾。

## 7 已知限制（对用户可见，帮助页引用）

1. 老 AI（EPS 流）不解析，引导转存 PDF/SVG 后打开；
2. PSD 文字层显示与导出均为栅格；
3. 混合模式仅 Normal 精确，其余近似；
4. CMYK/Lab→sRGB、16bpc→8bit 有色差；
5. Adobe 私有数据（.ai 私有段、PSD 效果）尽力而为；
6. EPS/桥格式依赖外部程序（Ghostscript/Inkscape），缺失时给指引；
7. CDR/DWG 不在 0.1.28–0.1.30 承诺内。

## 8 回滚

本路线图为规划文档，不影响运行时行为：

```
git revert <提交号>                    # 撤销本文件与 roadmap.md 指针、判据脚本的提交
git checkout HEAD -- docs/roadmap.md   # 单独恢复主路线图
```

（git 本机已验证可用；功能代码阶段回滚按 spec.md 通用流程，15.1 起每阶段独立提交。本路线图已并入 dev-roadmap-g5.md（P9）并推送远端；回滚合并本身同样 `git revert <合并提交号>` 后推送。）

## 9 八环自证

| 环 | 物证 |
|---|---|
| 触发 | 本文档头三行 |
| 执行 | 两段基线提交：5950217（本路线图入库）、59ab0fd（MinerU WIP + G5 文档）；合并改动在其上，git 历史即留底 |
| 验收 | `python scripts/check_docimport-roadmap.py --json`（0 过 / 1 破 / 2 未查） |
| 留痕 | `~/Projects/cindy-dev-sync/loop-log.jsonl`（本机台账；权威桌面台账在另一台电脑不可达，已在交付汇报注明） |
| 复检 | 90 天，对照主 roadmap.md 15.x 状态列 |
| 处置 | §8 回滚 |
| 归口 | topic DOCIMPORT-VECTOR 全库唯一；主 roadmap.md 留 15.x 指针，dev-roadmap-g5.md P9 只留摘要 + 指针 |
| 沉淀 | 每阶段完成后的经验进 docs/decisions.md；许可红线（EPS/Inkscape 不得进 Cargo 依赖）已写 §3 |
