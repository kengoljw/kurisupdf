<p align="center">
  <img src="docs/img/icon.png" width="120" height="120" alt="kurisupdf 图标">
</p>

<h1 align="center">kurisupdf</h1>

<p align="center">
  <b>给工程图纸用的 Windows 绿色版 PDF 阅读 / 批注 / 测量工具</b><br>
  Rust + PDFium + egui，单文件 exe，不写注册表、不装运行库，拷贝即用
</p>

<p align="center">
  <a href="docs/img/main.png"><img src="docs/img/main.png" width="900" alt="kurisupdf 主界面：连续滚动、缩略图侧栏、工具栏"></a>
</p>

工程图（A0/A1 总图、施工图、装配图）跟普通 PDF 不一样：要能放大到 1200% 看清尺寸标注，
要能量、要能吸准线、要在图上批注完还能写回 PDF 交回甲方。kurisupdf 就是按这个场景做的。

---

## 特性

### 看图纸
- **深度缩放不糊**：1200% 下只渲染视口里那一块（pdfium 区域渲染），几十毫秒出图，不申请几百 MB
- **连续滚动**、缩略图侧栏、书签大纲、文字搜索、视图旋转（`R`）
- **多标签**：同时开多份图纸，各自独立的页码/缩放/标注/密码
- 加密 PDF 直接打开（复用原密码）；自己也能加密导出（R4 + AES-128）

### 量图纸
- **按比例尺测量**：直接选 1:100 这类常用比例，或用两点标定
- **像素吸附**：全分辨率 + 线中心亚像素定位（带 6× 放大镜），量到线中心而不是线边缘
- 长度 / 面积（面积标签按 GB/T 50001-2010 写成 `面积 x.xx sqm`，Arial Black 3.5mm）
- **尺寸标注**按 ISO 129-1：尺寸界线、起止符号、数字基线，可在属性栏里调
- 测量结果可导出 CSV

### 批注
- 直线 / 箭头 / 折线（逐边弧线）/ 多边形（含凹多边形填充）/ 矩形 / 椭圆
- 文字、引线标签、自由手绘、云线（作为线型）
- 高亮 / 删除线：选中文字后直接标，写回时是标准 `/Highlight` `/StrikeOut`
- 多选、节点编辑（插点/删点/成弧/直线/重排）、旋转、图层上下移
- **建筑图库**：门/窗/楼梯/洁具等符号，拖进来就是矢量标注（`Ctrl+Shift+Y`）
- 撤销/重做、自动保存、`.bak.pdf` 备份，**从不直接改你的原文件**

### 文件
- 页面提取 / 拆分 / 插入 / 删除 / 换序 / 旋转
- 导出每页 PNG
- 标注写回 PDF（标准注解，Acrobat/Foxit/预览都能看）

---

## 下载与安装

到 [Releases](../../releases) 下载 `KURISUpdf-win-x64.zip`，解压到任意目录，双击 `kurisupdf.exe`。

```
KURISUpdf/
├─ kurisupdf.exe
├─ kurisupdf.ico       ← 做快捷方式/固定到任务栏时可以指定
├─ pdfium.dll          ← 渲染内核，必须和 exe 放一起
└─ fonts/              ← 中日韩字体（Noto Sans SC）
```

要求：Windows 10/11 x64。**不需要**安装 .NET / VC++ 运行库（静态链接 CRT）。

---

## 怎么用

| 想做的事 | 快捷键 |
|---|---|
| 打开 / 保存 / 另存为 | `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| 放大 / 缩小 / 100% | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |
| 适应宽度 / 适合整页 | `Ctrl+1` / `Ctrl+2` |
| 旋转视图 | `R` |
| 标注模式 / 手型 / 选字 | `G` / `H` / `F` |
| 撤销 / 重做 | `Ctrl+Z` / `Ctrl+Shift+Z` |
| 复制标注 / 原地复制 | `Ctrl+C` / `Ctrl+D` |
| 删除 | `Delete` |
| 建筑图库 | `Ctrl+Shift+Y` |
| 翻页 | `←` `→`、`PgUp` `PgDn`、`Home` `End` |

测量流程：选「标定」量一条已知长度的线段（或直接在设置里选比例尺）→ 选「测长/测面」拉线 →
结果实时按比例尺换算，`Esc` 结束。

完整快捷键：程序里 `帮助 → 快捷键与全部功能`。

更多截图：[建筑图库](docs/img/symbols.png) · [深色主题](docs/img/dark.png)

---

## 从源码构建

```bash
# 1. 准备 pdfium：把 pdfium.dll（x64，含 V8 的完整版）放到 lib/bin/
#    官方构建：https://github.com/bblanchon/pdfium-binaries/releases

# 2. 构建（需要 Rust 1.75+ 与 Windows SDK 的 rc.exe 编图标）
cargo build --release

# 3. 打包成绿色发布包 → dist/KURISUpdf
powershell -ExecutionPolicy Bypass -File scripts/package.ps1
```

### 测试

```bash
cargo test                                              # 204 个单元/集成测试
powershell -ExecutionPolicy Bypass -File scripts/selftest.ps1   # 端到端自验收，exit 0 即通过
```

自验收会离屏渲染整个界面做像素级回归（不弹窗、不抢焦点、不留进程）。

---

## 项目结构

```
src/
  main.rs          UI 状态 + 事件循环 + 命令粘合
  app_view.rs      绘制层：标注 / 画布 / 工具栏 / 标题栏 / 标签条
  app_input.rs     标注交互状态机（按下 / 拖动 / 松开 / 双击）
  app_cmds.rs      快捷键、命令分发、右键菜单
  app_dialogs.rs   设置 / 帮助 / 密码 / 页码范围 / 图库
  app_files.rs     保存 / 另存 / 加密 / 导出 / 提取 / 拆分
  doc_state.rs     单文档状态容器（标签切换整体换出/换入）
  annotations.rs   标注模型（形状、命中、序列化、写回数据）
  render.rs        整页渲染线程 + 区域渲染线程
  pdfffi.rs        直接调 pdfium C 接口做区域渲染 / 分块整页渲染
  pdfwrite.rs      标注写回 PDF（标准注解）
  pdfcrypt.rs      PDF 加密（R4 + AES-128，含已知答案测试）
  pdfedit.rs       页面读改、提取、拆分
  snap.rs          全分辨率 + 线中心亚像素吸附
  symbols.rs       建筑图库（归一化矢量符号）
  geometry.rs / layout.rs / mem.rs / pdfguard.rs / softrender.rs …
docs/              设计文档（架构、决策记录、交互、测试）
scripts/           构建、自验收、打包
```

**核心约束**：所有 PDFium 调用走同一把全局锁（`pdfguard`，PDFium 不是线程安全的），
主线程只用 `try_lock`，永不为渲染卡住界面。

---

## 文档

| 文档 | 内容 |
|---|---|
| [架构](docs/architecture.md) | 分层、一帧里发生了什么、坐标换算 |
| [决策记录](docs/decisions.md) | 32 条 ADR：为什么这么做、踩过什么坑 |
| [交互](docs/interaction.md) | 模式、工具、属性条、光标、快捷键 |
| [测量与吸附](docs/measure.md) | 比例尺、标定、亚像素吸附原理 |
| [标注模型](docs/annotation-model.md) | 数据结构、手柄语义 |
| [测试](docs/testing.md) | 204 个测试清单、调试开关 |
| [规格](docs/sdd/) | 需求 / 设计 / 任务（SDD） |
| [审视报告](docs/review.md) | 缺陷、性能、UI 打磨清单 |

---

## 已知限制

- 只支持 **Windows x64**（用了 Win32 API 与自绘标题栏，不做跨平台）。
- 页面自带 `/Rotate` 的 PDF 在深度放大时退回整页渲染（工程图绝大多数是 0°）。
- 加密导出暂时是单密码（`/P = -1`，不限制打印/复制）。
- 云线写回 PDF 后是普通形状（PDF 没有云线注解类型）。

---

## 许可证

本项目以 **Apache License 2.0** 发布，全文见 [LICENSE](LICENSE)。
它包含明确的专利授权与专利报复条款；使用时需保留版权声明、附许可副本、标注修改过的文件。
版权与第三方归属声明见 [NOTICE](NOTICE)。

分发的二进制里还包含第三方组件（PDFium、Noto Sans SC、图标集等），
它们的许可与必须随附的声明见 [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)
和 [NOTICE](NOTICE)（发布包 zip 里也都带了）。

## 第三方组件

| 组件 | 许可 |
|---|---|
| [PDFium](https://pdfium.googlesource.com/pdfium/) | BSD-3-Clause |
| [egui / eframe](https://github.com/emilk/egui) | MIT / Apache-2.0 |
| [pdfium-render](https://github.com/ajrcarey/pdfium-render) | MIT / Apache-2.0 |
| [lopdf](https://github.com/J-F-Liu/lopdf) | MIT |
| [Tabler Icons](https://github.com/tabler/tabler-icons) | MIT |
| [Noto Sans SC](https://fonts.google.com/noto) | SIL OFL 1.1 |

图标许可全文见 `assets/*-LICENSE.txt`。
