<p align="center">
  <img src="docs/img/icon.png" alt="kurisupdf 图标" height="108">
</p>

<h1 align="center">kurisupdf</h1>

<p align="center"><strong>图纸看得清，尺寸量得准，标完交回还是 PDF。</strong></p>

<p align="center">
  <a href="https://github.com/kengoljw/kurisupdf/releases/latest"><img src="https://img.shields.io/github/v/release/kengoljw/kurisupdf?label=stable" alt="stable release"></a>
  <a href="https://github.com/kengoljw/kurisupdf/actions/workflows/ci.yml"><img src="https://github.com/kengoljw/kurisupdf/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/kengoljw/kurisupdf/stargazers"><img src="https://img.shields.io/github/stars/kengoljw/kurisupdf?style=flat&amp;label=Stars" alt="GitHub Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="License: Apache-2.0"></a>
  <a href="https://github.com/kengoljw/kurisupdf/releases/latest"><img src="https://img.shields.io/badge/Windows-10%2F11%20x64-blue" alt="Windows 10/11 x64"></a>
  <a href="https://github.com/kengoljw/kurisupdf/releases/latest"><img src="https://img.shields.io/badge/%E7%BB%BF%E8%89%B2%E7%89%88-%E5%85%8D%E5%AE%89%E8%A3%85-brightgreen" alt="绿色版，免安装"></a>
</p>

审一张 A0 施工图，要三件事：看清、量准、把意见留在图上。

kurisupdf 把这三件事做进一个程序。滚轮推到 1200%，尺寸线上那行小字还是清楚的；圈出要改的楼梯间，拉一条按比例尺算出来的尺寸，写上「净宽不足 1200，改」；存盘。对方拿 Acrobat、Foxit 或者手机预览打开，看见的就是你留在上面的东西，还能选中、还能改。

<p align="center">
  <a href="docs/img/plan.png"><img src="docs/img/plan.png" width="900" alt="在主界面里给一张平面图做审图批注"></a>
</p>

<p align="center"><sub>云线圈出楼梯间，引线写要求，箭头指到柱位，绿色两处是照比例尺量出来的长度和面积。</sub></p>

## 放大不糊，也不吃内存

只渲染视口里那一小块，所以到 1200% 也能几十毫秒出图，8G 内存的办公机扛得住。按 `R` 旋转视图，不动文件本身。

## 量出来的数，是算出来的

先定比例尺（`1:100` 这类），或者两点标定。吸附落在线中心而不落在边缘，旁边一只 6 倍放大镜帮你确认落点。尺寸标注按 ISO 129-1 的起止符号和数字基线画，面积按 GB/T 50001-2010 写成 `面积 12.35 sqm`。三点角度、圆/弧半径、点坐标也能量。测量结果导 CSV；全部批注还能导成带编号、坐标和测量值的整改清单。

## 十四种批注，全是矢量

<p align="center">
  <img src="docs/img/annot.png" width="540" alt="标注模块的十四种形状">
</p>

云线与带弧折线、带填充的凹多边形、箭头与直线、矩形与椭圆、文字与引线标签、手绘、高亮与删除线：每一条都是模块自己画的，能拖节点、能旋转、能改线型、能调叠放顺序。写回 PDF 时变成标准注解，别人的阅读器里看得见，也能再选中。

PDF 里原有的批注也当作自己的批注来用：选中、方向键微调、改内容、复制粘贴都行。所有对象（含建筑图库的符号）都能 `Ctrl+C` / `Ctrl+V` 原样复制，符号文字、旋转和锁定状态一并保留。写回时每一条都带自己生成的外观流并嵌入中文字体，其他阅读器里不会变成红块或乱码。

## 图库和图章，点一下就盖上去

`Ctrl+Shift+Y` 打开建筑图库，门、窗之类的符号点一下，再点到图上，落下来就是矢量，放多大都不糊。内置从源泉（YQArch）图库整理来的标高、立面索引等符号；标高符号按 GB/T 50001 图幅自动取字高，默认文字 `±0.000`，符号里的文字都能直接改，尺寸可以锁定并存为默认。符号还可以复制粘贴、拆开成独立线条。侧车文件里只存符号名，以后改符号路径不用重存图纸。「已审」「作废」的文字章和图片签名在工具栏「图章」里，盖上去写回仍是标准 PDF 图章。细节见[图库说明](docs/symbol-library.md)。

<p align="center">
  <img src="docs/img/symbols.png" width="760" alt="建筑图库面板与放到图上的门窗符号">
</p>

## 图纸本身也能改

多标签同开几份图。页面能提取、拆分、插入、删除、换序、旋转，也能导出每页 PNG；图片文件能直接开成新标签页，按 1 像素 = 1 PDF 点无损嵌入、自动适合页面，标签名就是图片文件名；多份图能合并，批量导出、批量写回、批量加密都在文件菜单里，后台跑；也能直接送系统打印机。审图最费神的是对版本：「两版图纸对比」把同一页摆在一起，左右分屏、半透明叠加、差异高亮都行。加密 PDF 直接打开，沿用原密码；自己也能加密导出。

## 甲方的可填表单，直接在 PDF 上填

AcroForm 的文本、复选框、单选、下拉/列表都在「表单」面板里改，点页面上的字段也能选中。保存时写回 PDF 并生成外观流，别的阅读器打开就看得到新值。详见[表单说明](docs/forms.md)。

## 一个 exe，绿色版

默认不写注册表、不进 `%APPDATA%`、不装 VC++ 运行库，配置和快捷键存在 exe 旁边。解压到 U 盘，换台机器照样开。要关联 `.pdf` 是你自己点设置里那一下，它才写当前用户的文件关联。

## 不联网

打开、渲染、测量、批注、写回都在你机器上完成。没有账号，没有遥测，不上传任何文件。图纸本来也不该出内网。

保存前会在文件旁边留一份 `.bak.pdf`。标注另存在同名的侧车文件里，删掉它，等于撤掉自己加的全部标注。

## 出了事，它会说在哪

设置 → 诊断：「查看运行日志」直接打开崩溃记录，「导出诊断报告…」生成一份文本（版本、系统、内存档位、pdfium 的位置和加载了几份、崩溃日志尾部），提 issue 时附上能省掉大半轮来回。命令行 `kurisupdf.exe --diag` 打印同一份，不开窗口。某一页渲不出来，画布上就写「这一页渲不出来 / 点一下重试」，点一下重渲，不留一块空白让人猜。

## 边界也写清楚

只做 Windows 10/11 x64。加密导出是单密码，默认允许对方打印、复制、批注和填表（不允许修改正文）。深度放大的清晰度上限看机器内存，低配机器会自动降一档。

## 下载

Windows 10/11 x64：到 [Releases](https://github.com/kengoljw/kurisupdf/releases/latest) 拿 `KURISUpdf-win-x64.zip`，解压到任意目录，双击 `kurisupdf.exe`。`pdfium.dll` 和 `fonts/` 要跟 exe 待在一起，整个文件夹一起拷。

想自己编，见[构建说明](docs/build.md)：Rust 加 Windows SDK 的 `rc.exe`，`pdfium.dll` 放到 `lib/bin/`。

## 文档

- [构建](docs/build.md) · [架构](docs/architecture.md) · [交互与快捷键](docs/interaction.md) · [测量与吸附](docs/measure.md) · [标注模型](docs/annotation-model.md)
- 为什么这么做、踩过哪些坑：[关键决策记录](docs/decisions.md)（68 条）和[缺陷审视](docs/review.md)
- 测试怎么跑：[测试说明](docs/testing.md)。331 个测试，含离屏渲染整界面做像素回归
- 示意图怎么重出：`python assets/make_demo_plan.py` 画底图，程序加 `KURISU_DEMO=legend|plan|symbols` 铺标注
- 发现问题请[提 issue](https://github.com/kengoljw/kurisupdf/issues/new)

## 许可

kurisupdf 以 [Apache-2.0](LICENSE) 发布，可以自由使用、修改和再分发。分发时请保留版权声明与许可副本，改动过的文件要标注。项目名称与图标不在代码授权范围内。

随包还含第三方组件：PDFium（BSD-3-Clause）、Noto Sans SC（SIL OFL 1.1）、若干图标集与 Rust crate，各自的来源与必须随附的声明见 [NOTICE](NOTICE) 和[第三方声明](THIRD-PARTY-NOTICES.md)。
