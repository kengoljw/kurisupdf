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

kurisupdf 把高清图、真测量和标准 PDF 批注做进一个绿色 exe，全盘本地，不联网。

<p align="center">
  <a href="docs/img/plan.png"><img src="docs/img/plan.png" width="900" alt="在主界面里给一张平面图做审图批注"></a>
</p>

<p align="center"><sub>云线圈出楼梯间，引线写要求，箭头指到柱位，绿色两处是照比例尺量出来的长度和面积。</sub></p>

*   [放大不糊](docs/architecture.md) · [测量精准](docs/measure.md)：视口渲染 + 吸附 + 放大镜；尺寸/面积/角度/半径/坐标全变矢量
*   [十四种标注](docs/annotation-model.md)：云线、箭头、引线、手绘…全部矢量，写回标准 PDF，别人也能选中
*   [PDF 批注互操作](docs/review.md)：已有的文本、方块、云线都能选中、微调、复制粘贴；所有对象（含图库符号）可 `Ctrl+C/V` 原样拷贝
*   [图库与图章](docs/symbol-library.md)：门、窗、标高 YueYQArch 与立面索引、文字章、图片签名；点一下就盖，符号文字可编辑、可锁定、可默认
*   [改图纸](docs/pdf-edit.md)：多标签、提取/拆分/合并/旋转页面，图片直接开 جديدة页，加密导出，批注写回
*   [表单编辑](docs/forms.md)：AcroForm 文本、复选框、下拉在界面里改，保存即写回
*   [绿色无网](docs/install.md)：一个 exe 免安装，配置存在 exe 旁边，画质自选、签名由你

## 下载

Windows 10/11 x64：到 [Releases](https://github.com/kengoljw/kurisupdf/releases/latest) 拿 `KURISUpdf-win-x64.zip`，解压到任意目录，双击 `kurisupdf.exe`。`pdfium.dll` 和 `fonts/` 要跟 exe 待在一起，整个文件夹一起拷。

想自己编，见[构建说明](docs/build.md)：Rust 加 Windows SDK 的 `rc.exe`，`pdfium.dll` 放到 `lib/bin/`。

## 文档

[构建](docs/build.md) · [架构](docs/architecture.md) · [交互与快捷键](docs/interaction.md) · [测量与吸附](docs/measure.md) · [标注模型](docs/annotation-model.md) · [关键决策](docs/decisions.md)

## 许可

[kurisupdf](LICENSE) · [NOTICE](NOTICE) · [第三方声明](THIRD-PARTY-NOTICES.md)
