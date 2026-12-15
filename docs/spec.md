# 模块规范与扩展点（Spec-Driven）

> 用 spec-driven 方式把现有代码结构规范成"模块边界 + 职责 + 扩展点"，
> 目标是：以后加功能时知道**往哪个模块加、改哪个枚举/表、不碰哪块**。
> 与 `architecture.md` 互补——那份讲"为什么这么设计"，这份讲"边界和改法"。

## 1. 分层

```
┌─ UI 胶水（bin）────────────────────────────────────────────┐
│ main.rs（状态+事件循环+特性接线）· sidebar · search ·        │
│ textsel · winbar · titlebar · snap · theme · icons · fonts  │
│ app_forms（表单面板/覆盖层）                                 │
├─ 领域模型（lib，纯数据/纯函数，可独立测试）─────────────────┤
│ geometry · annotations · symbols · layout                   │
├─ 渲染（lib）────────────────────────────────────────────────┤
│ render（线程+请求通道）· pdfffi（裸 FFI）· softrender（CPU） │
├─ PDF I/O（lib）─────────────────────────────────────────────┤
│ pdfedit（读/解析）· pdfwrite（写回）· pdfcrypt（加密）· form  │
├─ 平台/进程（lib）───────────────────────────────────────────┤
│ mem · pdfguard · clipboard · console                         │
└─ 资源：icons_data（生成）· fonts · lib/bin/pdfium.dll        │
```

**依赖方向**：上层（UI）→ 领域/渲染/IO → 平台。**禁止**领域模型反向依赖 UI 或 PDFium。

## 2. 模块职责与不变量

| 模块 | 职责（只做这些） | 必须保持的不变量 |
|---|---|---|
| `geometry` | 点/矩形/变换/曲线采样 | 纯函数、无状态、可 fuzz |
| `annotations` | `Annotation` 模型 + `Shape` 枚举 + 命中测试 + `AnnotStore` 持久化 | `Annotation.id` 全局唯一；`Shape::rotated` 烘焙旋转不改原形 |
| `symbols` | `SymbolPath`（0..1 归一化 y-up）+ `SymbolDef::place` + `SymbolLibrary` | 路径归一化；sidecar 只存 `id` |
| `layout` | 页排列/可见页计算 | 无 PDFium 依赖 |
| `render` | 请求通道 + 两个渲染线程 + `RegionRenderer` | 结果按 `gen` 丢弃旧代次；**busy 计数器必须与"实际发送的结果数"一致**（见 review #1） |
| `pdfffi` | `Region` + `PdfFfi`（LoadLibrary/GetProcAddress/区域渲染/分块整页） | 所有 PDFium 调用持 `pdfguard` 锁；`/Rotate` 由 `...WithMatrix` 自己处理，region 用显示坐标直接映射 |
| `pdfedit` | 读页面尺寸/标注/加密探测 | 懒加载，open 不解析全文 |
| `form` | AcroForm 字段读取（`extract_fields`）+ 写回（`apply_to_document`：`/V`、`/AS`、`/AP` 外观流） | 纯 lopdf，不碰 PDFium 锁；按需加载；非 ASCII 用 UTF-16BE + `/NeedAppearances` |
| `pdfwrite` | 标注写回 PDF | 不直接写用户原文件（内存副本 + 手动保存） |
| `pdfcrypt` | R4 + AES-128（/O /U /密钥/对象密钥） | 只做标准安全处理器，不做证书/公钥 |
| `mem` | 物理内存探测 + 缓存/渲染预算 | 预算按 RAM 分层，非硬编码 |
| `pdfguard` | PDFium 全局锁 + urgent 优先级 + 输入时间 | 主线程只用 `try_lock`；后台用 `lock` |

## 3. 加新功能的固定路径

| 要加什么 | 改哪里 | 不碰哪里 |
|---|---|---|
| 新标注类型 | ① `Shape` 加变体 → ② `annotations` 命中/包围盒/序列化 → ③ `pdfwrite` 写回 → ④ 工具栏 `Tool` + 图标 | `render`/`pdfffi`/`pdfguard` |
| 建筑图库 UI | ① `symbols::SymbolLibrary` 已就绪 → ② `Shape::Symbol{id,a,b}` → ③ 图库面板 + 拖放 → ④ 写回 `/PolyLine`/`/Polygon` | 渲染线程 |
| 新工具（如角度测量） | ① `Tool` 加变体 → ② `snap`/命中 → ③ 画布 `paint` → ④ `KEYMAP`（若要快捷键） | — |
| 新快捷键 | 只改 `KEYMAP` 单一来源 | 事件分发逻辑 |
| 批量操作（合并/批量加密） | ① `pdfwrite` 增加新写回函数 → ② UI 对话框 | `annotations` 模型 |
| 新文件格式/导入 | `pdfedit` 加解析器 | 渲染/UI |
| 新表单字段类型 | `form::FormKind` + `extract_fields` 解析 + `apply_to_document` 写回/外观 → `app_forms` 面板与覆盖层 | 渲染线程 / `pdfffi` |

## 4. 关键枚举（扩展点清单）

- `Shape`（annotations.rs）——标注形状的唯一入口
- `Tool`（main.rs，建议下沉到 annotations）——交互工具
- `RenderReq.region: Option<Region>`——区域 vs 整页的分水岭
- `KEYMAP`——快捷键单一来源
- `SymbolCategory` / `SymbolPath`（symbols.rs）——符号库

## 5. 当前最需要规范化的三处

1. **`main.rs`（~1.56k 行；只留入口/字段定义/类型常量，逻辑已拆入 `app_*.rs` / `console.rs` / `dash_tests.rs`）**：建议拆成
   `app/state.rs`（`PdfApp` 字段 + `DocState`）、`app/view.rs`（画布/侧栏/工具栏绘制）、
   `app/input.rs`（事件分发 + `KEYMAP`）、`app/features/*`（各特性接线）。
   分阶段做：先搬状态结构体（纯移动），再搬绘制，最后拆事件。每步 `cargo test` 兜底。
2. ~~`Tool` 枚举与 `Shape` 的边界~~ —— **已核实：`Tool` 本来就在 `annotations.rs`**（本文档早前写错了）。
   `Shape::Symbol` 也已加入，符号与普通标注共用同一条模型/写回路径。
3. **`render` 的 `busy` 计数器**：语义是"在途请求数"，但实现靠"发几条加几、收一条减一"，
   被"只保留最新批次"破坏（review #1）。规范为：**用"在途代次"而非"在途计数"**，
   或每次顶掉旧批次时显式回退差额。

## 6. 新增测试落点

| 模块 | 测试放哪 |
|---|---|
| lib 模块 | 各模块 `#[cfg(test)] mod tests` |
| bin（main.rs）| `dash_tests` 模块 |
| 集成/截图 | `scripts/selftest.ps1` + `target/offscreen/` |

规则：**领域模型和 IO 逻辑的测试必须能 `cargo test --lib` 跑**，不依赖窗口。
