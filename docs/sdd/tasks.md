# tasks.md

> 版本 `v0-retrofit`。**不列已完成的活**（历史在 git 里）。只列：
> Phase 1 规格核对、Phase 2 下一阶段功能、Phase 3 结构性还债。
> 每条任务 `**TASK-xx**` 行内引用 `[REQ-x / NFR-x]`，并带可执行的验收步骤。

## Phase 1 — 规格核对（确认 requirements/design 与代码一致）

> ✅ **已完成（2026-12-06）**：TASK-01 发现并修掉一个真实加密 bug（ADR-31）；
> TASK-02 加了 `test_rot90.pdf` 与拒绝区域渲染的测试；TASK-03 低内存档 selftest 通过。

- **TASK-01** [REQ-012] 给 `pdfcrypt` 加一条已知答案测试向量（/O /U /文件密钥各一）。
  验收：`cargo test --lib pdfcrypt` 通过；若与参考值不符则修并记 ADR。
- **TASK-02** [REQ-002] ~~确认 `/Rotate` 页面的回退行为~~ → 已改为直接支持：接口本身会转，删掉拒绝即可（ADR-37）。
  验收：旋转 90°/180° 的 PDF 打开、缩放、截图正常。
- **TASK-03** [NFR-005] 用低内存环境（`KURISU_CACHE_MP=12`）跑 selftest，确认预算生效。
  验收：`KURISU_CACHE_MP=12 pwsh -NoProfile -File scripts/selftest.ps1` exit 0，峰值内存下降。

## Phase 2 — 修复 review.md 的 P1/P2 缺陷（先修，再谈新功能）

> ✅ **已完成（2026-12-06）**：TASK-04/05/06/07 全部落地，见 ADR-28。

- ~~**TASK-04**~~ ✅ [NFR-004, NFR-005] 修 `busy` 计数器泄漏：被顶掉的批次回传"取消"结果。
  验收：`render::tests::cancel_reqs_reports_every_superseded_request` 通过。
- ~~**TASK-05**~~ ✅ [NFR-003] 修 `abort` 死代码：`req_gen` 在 `request_batch` 时递增，渲染期间读它。
- ~~**TASK-06**~~ ✅ [NFR-004] `pdfffi` 卫生：`page_count()` 加锁、`FreeLibrary`、`init_library` 不变量注释明确。
- ~~**TASK-07**~~ ✅ [NFR-006] 修 `note_input` 无效守卫：只对真实交互记输入。

## Phase 3 — 结构化还债（spec 落地）

> ✅ **TASK-08 已完成（2026-12-06）**：`main.rs` **12537 → 7870 行（-37%）**，行为不变（ADR-32）。
> 拆出 6 个模块：`doc_state.rs`（状态容器）、`app_view.rs`（绘制层）、`app_input.rs`（交互状态机）、
> `app_cmds.rs`（快捷键/命令分发/右键菜单）、`app_dialogs.rs`（对话框）、`app_files.rs`（文件与页面操作）。
> 剩下的 `PdfApp` 字段、`ui_impl` 主循环、吸附/搜索/属性面板/标注增删改属于粘合层，再拆收益递减。

- **TASK-08** [设计约束] `main.rs` 拆分（分阶段，每步 `cargo test`）：
  ① `app/state.rs`（`PdfApp` 字段 + `DocState`）→ ② `app/view.rs`（画布/侧栏/工具栏绘制）
  → ③ `app/input.rs`（事件分发 + `KEYMAP`）→ ④ `app/features/*`。
  验收：拆完 194+ 测试全过、selftest exit 0、行为无变化。
- **TASK-09** [REQ-005] `Tool` 枚举从 `main.rs` 下沉到 `annotations`，与新标注类型共居一处。
  验收：`cargo build` 通过；加新工具不再碰 UI 巨石。

## Phase 4 — 建筑图库（roadmap 9.1–9.6）

> ✅ **已完成（2026-12-06）**：TASK-10/11/12 全部落地（ADR-30）。

- **TASK-10** [REQ-009] `Shape::Symbol{id,a,b}` 变体 + 命中/包围盒/序列化。
  验收：`cargo test --lib annotations symbols` 通过。
- **TASK-11** [REQ-009] 符号写回 `/PolyLine`/`/Polygon`（`pdfwrite`）。
  验收：写回后重开 PDF，符号仍在、位置一致。
- **TASK-12** [REQ-009] 图库面板 + 拖放 + "把选择存进图库"（sidecar 只存 id）。
  验收：拖入符号 → 放置 → 保存 → 重开 → 符号可再次使用。

## 未排期（后续按需）

- 3.14b 真实笔画混合、6.5 未正常退出检测、7.5 `.pdf` 关联、批量加密、用户/所有者密码 + `/P`、打印。
- 设置面板「省内存」开关（低内存机器可见入口，建议紧随 Phase 2）。
