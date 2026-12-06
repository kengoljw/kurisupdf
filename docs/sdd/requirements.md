# requirements.md

> 版本 `v0-retrofit` —— 由 `spec-driven-development` 技能（FredAntB/Spec-Driven-Development）
> 从现有代码逆向生成。**代码是真相**，本文件是"据代码描述今天系统已经做了什么"，
> 每条未经实测确认的推断都标记了「推断」。供未来新增功能时对齐，不当作超前承诺。

## 系统是什么（一句话）

kurisupdf：Windows 绿色版 PDF 图纸查看 / 批注 / 测量 / 轻量编辑工具，Rust + PDFium + egui。

## 功能需求（REQ，过去已实现 → 现在用 shall 重述为可验证契约）

### 文档查看
- REQ-001：程序 shall 打开并显示任意主流 PDF（含加密 PDF，复用原密码）。
  验收：`/tmp/tracemonkey.pdf`（真实 A4）与 heavy20（A1 密集图纸）均能打开。
- REQ-002：程序 shall 支持 100%–1200% 缩放，且 1200% 下视口清晰（区域渲染）。
  验收：1200% 下区域图往返 ≤ 300ms（实测 17–35ms 静态）。
- REQ-003：程序 shall 支持单页与连续滚动两种视图、视图旋转（R 键）、多标签多文档。
- REQ-004：程序 shall 提供缩略图侧栏、书签、文字搜索。

### 批注
- REQ-005：程序 shall 提供直线/多段线/矩形/椭圆/多边形/文字/高亮/删除线/云线/尺寸/面积/旋转等标注。
- REQ-006：程序 shall 支持测量：按预设比例（GB/T 50001-2010 / GB/T 50104 / ISO 129-1）标定，
  面积标签 `面积 x.xx sqm`、Arial Black、3.5mm。
- REQ-007：程序 shall 支持像素级吸附（全分辨率 + 线中心亚像素）。
- REQ-008：程序 shall 支持撤销/重做、多选、节点编辑（插点/删点/成弧/直线/重排）。
- REQ-009：程序 shall 支持符号库（归一化矢量路径，sidecar 只存 id）。【UI 未接线 — 见 tasks.md】

### 写回与文件操作
- REQ-010：程序 shall 支持标注写回 PDF，且**不直接写用户原文件**（内存副本 + 手动保存）。
- REQ-011：程序 shall 支持页面提取/拆分、文件/页操作。
- REQ-012：程序 shall 支持自己的 PDF 加密（R4 + AES-128）。
  验收：Adobe Reader 8+ 可打开；`pdfcrypt` 测试全过。

### 平台
- REQ-013：程序 shall 是纯绿色软件：不写注册表、不写 `%APPDATA%`，静态 CRT，`pdfium.dll`/`fonts/` 在 exe 旁。
- REQ-014：发布版 shall 是 GUI 子系统（无控制台窗口），但仍可 `--selftest` 作 CLI 自检。
- REQ-015：窗口标题 shall 精确为 `KURISUpdf`；默认主题浅栗色，可切深栗色。

## 非功能需求（NFR，可测量）

| NFR | 指标 | 现状（实测） |
|---|---|---|
| NFR-001 打开速度 | 打开不解析全文，首页出图 | 1.2s → ~60ms（懒加载） |
| NFR-002 内存 | 按物理 RAM 分层预算，非硬编码 | 空载 ~133MB；A1 单页 141MB；A1×20 连续 248MB；1200% 175MB |
| NFR-003 深度缩放 | 1200% 清晰且不申请几百 MB | 区域渲染，`MAX_REGION_PIXELS=12MP` |
| NFR-004 稳定性 | 大图纸滚动不崩 | 14 轮 900%+滚动 0 崩（pdfguard 锁） |
| NFR-005 低内存机 | `mem::low_memory()`（<8GB 总 / <1.2GB 空）减半预算 | 已实现，测试覆盖 |
| NFR-006 无副作用 | 不抢焦点、不污染剪贴板、不留进程 | 离屏快照 + CLIP_LOCK + watchdog |

## 明确不做（Out of Scope）

- 跨平台（macOS/Linux）—— 只发布 Windows x64。
- 32 位 Windows。
- 用户/所有者双密码 + `/P` 权限细粒度控制（当前 `/P = -1`）。
- 批处理加密 / 批量合并（已列为后续）。
- 真实笔画混合渲染（3.14b）、未正常退出检测（6.5）、`.pdf` 文件关联（7.5）。
- 建筑图库的 UI（符号库逻辑已就绪，UI 未接线）。

## 推断清单（请核对）

- **REQ-012 加密**：实现为"阻止随意查看"，**未对照 Adobe/参考实现做已知答案测试**；IV 种子非密码学随机（`pdfcrypt::seed_now`）。
- **REQ-002 深度缩放**：带 `/Rotate` 的页面回退整页渲染（区域渲染不处理页面自带旋转）——绝大多数工程图 `/Rotate=0`。
- **NFR-004 稳定性**：锁是全局单把 `pdfguard::lock`，所有 PDFium 调用串行化；这带来"清晰化中慢"的代价（见 review.md 守恒律）。
