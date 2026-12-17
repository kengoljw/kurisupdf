# kurisupdf 开发文档

绿色版 PDF 图纸批注与测量工具。Rust + PDFium + egui，Windows only。浅栗色界面（画布比面板深一档、强调赭栗），夜间可切深栗色；命令用 Tabler 线性图标，工具栏按窗口宽度自动折行。

## 从这里开始

| 想了解 | 看这里 |
|---|---|
| 代码分层、一帧流程、坐标换算 | [architecture.md](architecture.md) |
| 标注数据结构、手柄语义、填充/线型规则 | [annotation-model.md](annotation-model.md) |
| 模式、工具、属性条、光标、快捷键 | [interaction.md](interaction.md) |
| 单元测试、自验收、截图/压测开关 | [testing.md](testing.md) |
| 设计原因 | [decisions.md](decisions.md) |
| 测量与吸附 | [measure.md](measure.md) |
| 建筑图库设计与接口 | [symbol-library.md](symbol-library.md) |
| 整体审视报告 | [review.md](review.md) |
| 模块规范与扩展点 | [spec.md](spec.md) |
| 规格 SDD（v0-retrofit） | [sdd/requirements.md](sdd/requirements.md) · [sdd/design.md](sdd/design.md) · [sdd/tasks.md](sdd/tasks.md) |
| 复杂度/性能优化报告 | [performance.md](performance.md) |
| 界面打磨（Better UI） | [ui.md](ui.md) |
| 还差什么、下一步 | [roadmap.md](roadmap.md) |
| 构建、打包、绿色分发 | [build.md](build.md) |
| 素材生成（图标、光标、界面图标） | [../assets/README.md](../assets/README.md) |

## 一分钟上手

```bash
# 1. 放好 PDFium（见 build.md）→ lib/bin/pdfium.dll
cargo run -- 某个图纸.pdf
cargo test
powershell -ExecutionPolicy Bypass -File scripts/selftest.ps1   # exit 0 即通过
```

## 当前状态（2026-12）

| 项 | 值 |
|---|---|
| 代码 | ~1.95 万行（`src/main.rs` 约 1 万行，UI 与交互编排） |
| 测试 | **204 个**（118 lib + 86 bin），`cargo test` 全绿、0 警告 |
| 自验收 | scripts/selftest.ps1 exit 0（构建 + 测试 + 系统边界自检 + 截图） |
| 构建 | `cargo build --release --offline`，静态 CRT，单 exe + `pdfium.dll` |
| 在建 | 建筑图库（接口已落地，见 [symbol-library.md](symbol-library.md)） |

## 约定

- **数字要能对上**：测试数、图标数、行数随代码更新（`cargo test -- --list | grep -c ": test"`）。
- **一份文档一件事**：架构讲组织，交互讲用法，决策讲原因，路线讲后续；同一事实只在一处详写。
- **新增功能同步更新**：`interaction.md` + `roadmap.md` + 必要 ADR；不写"将要"，未完成放 `roadmap.md`。
- **只做 Windows**，直接调 Win32 / egui 平台输出；**绿色软件**（不写注册表、不依赖安装路径，同目录放 `pdfium.dll` / `fonts/` 即可带走）。
- **纯函数优先**：几何、布局、虚线切分、属性条定位不依赖 UI。
- **断言可见效果**：测试断言像素、剪贴板、几何量等（见 [testing.md](testing.md)）。

## 代码规模

`src/main.rs` ~10400（状态机/标题栏/工具栏/画布/交互/属性条/弹窗）· `annotations.rs` ~3100 · `pdfedit.rs` ~730 · `icons.rs` ~670 · `pdfwrite.rs` ~500 · `pdfffi.rs` ~450 · `symbols.rs` ~450（接口预留）· `softrender.rs` ~430 · `pdfcrypt.rs` ~420 · `sidebar.rs` ~380 · `geometry.rs` ~350 · `winbar.rs` ~330 · `theme.rs` ~250 · `titlebar.rs` ~210 · `textsel.rs` ~200 · `snap.rs` ~180 · `fonts.rs` ~160 · `render.rs` ~150 · `layout.rs` ~140 · `clipboard.rs` ~130 · `search.rs` ~130。总计约 **1.9 万行**。
