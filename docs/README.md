# kurisupdf 开发文档

绿色版 PDF 图纸批注与测量工具。Rust + PDFium + egui，Windows only。

界面是**浅栗色**：旧纸与栗壳的暖褐，画布比面板深一档，强调色赭栗；夜间可切深栗色。所有命令都是
Tabler 线性图标，工具栏按窗口宽度自动折行。

## 从这里开始

| 想了解 | 看这里 |
|---|---|
| 代码怎么分层、一帧里发生了什么、坐标怎么换算 | [architecture.md](architecture.md) |
| 标注的数据结构、手柄语义、填充/线型规则 | [annotation-model.md](annotation-model.md) |
| 用户怎么操作：模式、工具、属性条、光标、快捷键 | [interaction.md](interaction.md) |
| 怎么测：单元测试、自验收脚本、截图/压测开关 | [testing.md](testing.md) |
| 为什么这么设计（踩过的坑） | [decisions.md](decisions.md) |
| 测量与吸附怎么工作 | [measure.md](measure.md) |
| 建筑图库（符号库）的设计与接口 | [symbol-library.md](symbol-library.md) |
| 整体审视报告（缺陷/性能/UI 打磨） | [review.md](review.md) |
| 模块规范与扩展点（加功能改哪里） | [spec.md](spec.md) |
| 规格：需求/设计/任务（SDD，v0-retrofit） | [sdd/requirements.md](sdd/requirements.md) · [sdd/design.md](sdd/design.md) · [sdd/tasks.md](sdd/tasks.md) |
| 复杂度/性能优化报告 | [performance.md](performance.md) |
| 界面打磨（Better UI） | [ui.md](ui.md) |
| 还差什么、下一步做什么 | [roadmap.md](roadmap.md) |
| 构建、打包、绿色分发 | [build.md](build.md) |
| 素材生成（图标、光标、界面图标） | [../assets/README.md](../assets/README.md) |

## 一分钟上手

```bash
# 1. 放好 PDFium（见 build.md）
#    得到 lib/bin/pdfium.dll

# 2. 跑起来
cargo run -- 某个图纸.pdf

# 3. 改完代码，交活前跑这两条
cargo test
powershell -ExecutionPolicy Bypass -File scripts/selftest.ps1   # exit 0 即通过
```

## 当前状态（2026-12）

| 项 | 值 |
|---|---|
| 代码 | ~1.95 万行（`src/main.rs` 约 1 万行，是 UI 与交互编排） |
| 测试 | **204 个**（118 lib + 86 bin），`cargo test` 全绿、0 警告 |
| 自验收 | `scripts/selftest.ps1` exit 0（构建 + 测试 + 系统边界自检 + 截图） |
| 构建 | `cargo build --release --offline`，静态 CRT，单 exe + `pdfium.dll` |
| 在建 | 建筑图库（接口已落地，见 [symbol-library.md](symbol-library.md)） |

## 文档约定

- **数字要能对上**：测试总数、图标数、行数这类数字改了代码就跟着改
  （`cargo test -- --list | grep -c ": test"` 可以数出来）
- **一份文档一件事**：架构讲"怎么组织"，交互讲"用户怎么用"，决策讲"为什么"，
  路线讲"还差什么"；同一个事实只在一处写详细内容，别处引用
- **新增功能要同时更新**：`interaction.md`（怎么用）+ `roadmap.md`（标 ✅）+ 必要的 ADR
- **不写"将要"**：已完成的写成现在时；没做的放 `roadmap.md` 的未完成表

## 项目约定

- **只做 Windows**，不做跨平台抽象；需要系统能力（剪贴板、自定义光标）时直接调 Win32 / egui 平台输出。
- **绿色软件**：不写注册表、不依赖安装路径；可执行文件同目录放 `pdfium.dll` / `fonts/` 即可带走。
- **纯函数优先**：几何、布局、虚线切分、属性条定位都做成不依赖 UI 的纯函数，方便单元测试。
- **断言可见效果**：测试断言"用户能看到的结果"（像素、剪贴板内容、几何量），不断言内部信号（详见 [testing.md](testing.md)）。

## 代码规模

| 文件 | 职责 | 行数 |
|---|---|---|
| `src/main.rs` | App 状态机、标题栏、工具栏、画布、标注交互与绘制、属性条、各弹窗 | ~10400 |
| `src/annotations.rs` | 标注数据模型、样式、命中、手柄、旋转、序列化 | ~3100 |
| `src/pdfedit.rs` | 页面级编辑（插/删/提取/拆分/旋转/换序）、解密、跨文档拷贝 | ~730 |
| `src/icons.rs` | SVG 路径 → lyon 描边 → 可着色矢量图标 | ~670 |
| `src/pdfwrite.rs` | 写回 PDF 标准注解（lopdf） | ~500 |
| `src/pdfcrypt.rs` | PDF 加密 R4/AES-128 | ~420 |
| `src/pdfffi.rs` | 直接调 pdfium C 接口做区域渲染（深度放大只画视口那一块） | ~450 |
| `src/sidebar.rs` | 缩略图 + 书签大纲（含拖拽换序） | ~380 |
| `src/geometry.rs` | 多边形填充（lyon）、三角化、自交检测 | ~350 |
| `src/winbar.rs` | 系统窗口栏上色（Win11/Win10） | ~330 |
| `src/symbols.rs` | 建筑图库：符号模型 + 放置几何 + 检索（**接口预留**） | ~450 |
| `src/softrender.rs` | 测试用 CPU 光栅化（离屏出图，不开窗口） | ~430 |
| `src/theme.rs` | 浅栗 / 深栗主题 | ~250 |
| `src/titlebar.rs` | 自定义窗口边框（Win32 回调） | ~210 |
| `src/textsel.rs` | 页面文字选择（含按行合并成矩形） | ~200 |
| `src/snap.rs` | 像素吸附（灰度降采样 + 梯度搜索） | ~180 |
| `src/fonts.rs` | 字体加载（含 Arial Black 字体族） | ~160 |
| `src/render.rs` | 后台渲染线程 | ~150 |
| `src/layout.rs` | 连续模式布局（纯函数） | ~140 |
| `src/clipboard.rs` | Win32 剪贴板 | ~130 |
| `src/search.rs` | 文本搜索 | ~130 |

总计约 **1.9 万行**。测试：**162 个**（96 个 lib + 66 个 bin）。
