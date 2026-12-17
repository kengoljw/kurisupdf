<p align="center">
  <img src="docs/img/icon.png" alt="kurisupdf 图标" height="108">
</p>

<h1 align="center">kurisupdf</h1>

<p align="center"><strong>把图纸看清、量准，标完还是 PDF。</strong></p>

<p align="center">
  <a href="https://github.com/kengoljw/kurisupdf/releases/latest"><img src="https://img.shields.io/github/v/release/kengoljw/kurisupdf?label=stable" alt="stable release"></a>
  <a href="https://github.com/kengoljw/kurisupdf/actions/workflows/ci.yml"><img src="https://github.com/kengoljw/kurisupdf/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/kengoljw/kurisupdf/stargazers"><img src="https://img.shields.io/github/stars/kengoljw/kurisupdf?style=flat&amp;label=Stars" alt="GitHub Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="License: Apache-2.0"></a>
  <a href="https://github.com/kengoljw/kurisupdf/releases/latest"><img src="https://img.shields.io/badge/Windows-10%2F11%20x64-blue" alt="Windows 10/11 x64"></a>
  <a href="https://github.com/kengoljw/kurisupdf/releases/latest"><img src="https://img.shields.io/badge/%E7%BB%BF%E8%89%B2%E7%89%88-%E5%85%8D%E5%AE%89%E8%A3%85-brightgreen" alt="绿色版，免安装"></a>
</p>

kurisupdf 是一个增强型的 PDF 阅读器。它能快捷地在 PDF 上按任意比例尺标注出长度或面积；把你关心的内容圈出来、写上字，写完还能整份交回 PDF，对方拿 Acrobat、Foxit 或者手机预览都看得见。

工程图纸是它最常处理的场景：A0 总图、施工图、装配图丢进窗口，滚轮推到底放大到 1200%，尺寸线上的字还是清楚的。程序只有一个 exe 和几包依赖：默认不写注册表、不进 `%APPDATA%`、不装 VC++ 运行库，解压到 U 盘里换台机器照样开（主动点设置里的「关联 .pdf」才会写当前用户的文件关联）。

<p align="center">
  <a href="docs/img/plan.png"><img src="docs/img/plan.png" width="900" alt="在主界面里给一张平面图做审图批注"></a>
</p>

这是它平常的样子：云线圈出要改的楼梯间，引线标签写清要求，箭头指到具体柱位，绿色的那两处是照比例尺量出来的长度和面积。

## 下载与开始使用

- **Windows 10/11 x64**：到 [Releases](https://github.com/kengoljw/kurisupdf/releases/latest) 下载 `KURISUpdf-win-x64.zip`，解压到任意目录，双击 `kurisupdf.exe`。`pdfium.dll` 和 `fonts/` 必须跟 exe 待在一起，所以整个文件夹一起拷。
- 想自己编？见[构建说明](docs/build.md)：需要 Rust 和 Windows SDK 的 `rc.exe`，`pdfium.dll` 放到 `lib/bin/`。

打开图纸时侧栏会先把全部页列出来，缩略图随后填进去。放大不会变糊，也不会为了看清一条尺寸线吃你几百 MB 内存——1200% 下只渲染视口里那一小块，几十毫秒出图，这对只有 8G 内存的办公机挺要紧。想转过来看就按 `R`，那只是视图旋转，不动文件。

## 标注模块长什么样

<p align="center">
  <img src="docs/img/annot.png" width="540" alt="标注模块的十四种形状">
</p>

上面这十四样东西都是这个模块自己画的，不是贴图：每条线都是矢量，能拖节点、能旋转、能改线型和叠放顺序；写回 PDF 时变成标准注解，别人用 Acrobat、Foxit 或者手机预览都看得见，也能再选中。

这张图本身也是可重现的：底图由 `assets/make_demo_plan.py` 画出来，标注由 `src/demo.rs` 铺上去，跑一遍脚本就能重出——改了标注模型、换了配色，一眼就能看出示意图还对不对。

## 你会用到的几件事

测量：先选比例尺（`1:100` 这类），或者用两点标定。吸附落在线中心而不是线边缘，旁边有个 6 倍放大镜帮你确认。尺寸标注按 ISO 129-1 的起止符号和数字基线画；面积标签按 GB/T 50001-2010 写成 `面积 12.35 sqm`。三点角度、圆/弧半径、点坐标也能量，测量结果都能导出 CSV，还能把全部标注导成带编号、坐标和测量值的整改清单 CSV。

批注：直线、箭头、逐边带弧的折线、带填充的凹多边形、矩形、椭圆、文字、引线标签、手绘、云线（当线型用）。选中文字能直接标高亮和删除线，写回时是标准注解。多选、拖节点、加删点、旋转、调图层都在属性栏里。

建筑图库按 `Ctrl+Shift+Y`，门、窗之类的符号点一下再点到图上，落下来就是矢量标注，放多大都不糊；侧车文件里只存符号名，以后改符号路径不用重存图纸。细节见[图库说明](docs/symbol-library.md)。审图常用的「已审」「作废」文字章和图片签名在工具栏「图章」里，点一下再点图纸就盖上去，写回还是标准 PDF 图章。

<p align="center">
  <img src="docs/img/symbols.png" width="760" alt="建筑图库面板与放到图上的门窗符号">
</p>

文件：多标签同开几份图，页面提取、拆分、插入、删除、换序、旋转，导出每页 PNG，标注写回标准注解，加密 PDF 也能直接打开（复用原密码），自己也能加密导出。多份图还能合并，或批量导出图片 / 批量写回标注 / 批量加密（都在文件菜单，后台跑）。审图时用「两版图纸对比」把新旧两版同一页放在一起：左右分屏拖分割线、半透明叠加或差异高亮。

表单：甲方发来的可填写 PDF 表单（AcroForm）点工具栏「表单」即可填写：文本、复选框、单选、下拉/列表都在面板里改，点页面上的字段也能选中；保存或另存时写回 PDF（同时生成外观流，别的阅读器打开也能看到新值）。详见[表单说明](docs/forms.md)。

```text
第 2 页 / 共 6 页      1250%      1:100      长 12480 mm
```

顶栏的页码与缩放、右下角的比例尺和测量结果，凑起来就是当前的全部处境。

加密导出目前是单密码，不限制对方打印和复制；深度放大的清晰度上限看机器内存（低配机器会自动降一档）。

## 数据与隐私

kurisupdf 不联网。打开、渲染、测量、批注、写回都在你的机器上完成：没有账号，没有遥测，不上传任何文件——图纸本来也不该出内网。

你的原文件也不会被直接改写。页面改动走内存副本，保存时先写临时文件再替换，并在旁边留一份 `.bak.pdf`；标注单独存在同名侧车文件里，删掉它等于撤掉自己加的全部标注。

## 出问题了怎么办

设置 → 诊断：「查看运行日志」直接打开崩溃记录，「导出诊断报告…」生成一份文本（版本、系统、内存档位、pdfium 的位置和加载了几份、崩溃日志尾部）。提 issue 时把这份附上，能省掉大半轮来回。命令行 `kurisupdf.exe --diag` 打印同一份，不开窗口。

某一页渲不出来时，画布上会直接写「这一页渲不出来 / 点一下重试」，点一下就重渲——不会只剩一块空白让人猜。

## 文档、反馈与参与开发

- [构建](docs/build.md) · [架构](docs/architecture.md) · [交互与快捷键](docs/interaction.md) · [测量与吸附](docs/measure.md) · [标注模型](docs/annotation-model.md)
- 为什么这么做、踩过哪些坑：[关键决策记录](docs/decisions.md)（58 条）和[缺陷审视](docs/review.md)
- 测试怎么跑：[测试说明](docs/testing.md)。308 个测试，含离屏渲染整界面做像素回归
- 上面的示意图怎么重出：`python assets/make_demo_plan.py` 画底图，程序加 `KURISU_DEMO=legend|plan|symbols` 铺标注
- 发现问题请[提 issue](https://github.com/kengoljw/kurisupdf/issues/new)

## 许可

kurisupdf 以 [Apache-2.0](LICENSE) 发布，可以自由使用、修改和再分发。分发时请保留版权声明与许可副本，改动过的文件要标注。项目名称与图标不在代码授权范围内。

随包还含第三方组件：PDFium（BSD-3-Clause）、Noto Sans SC（SIL OFL 1.1）、若干图标集与 Rust crate，各自的来源与必须随附的声明见 [NOTICE](NOTICE) 和[第三方声明](THIRD-PARTY-NOTICES.md)。
