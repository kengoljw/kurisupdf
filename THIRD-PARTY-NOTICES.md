# 第三方组件声明（THIRD-PARTY NOTICES）

kurisupdf 自身以 **Apache License 2.0** 发布（见 `LICENSE`）。
它分发或链接了下列第三方组件，各自的许可与要求如下。**分发二进制时必须随附本文件。**

---

## PDFium

- 用途：PDF 渲染内核（`pdfium.dll`）
- 项目：https://pdfium.googlesource.com/pdfium/
- 许可：BSD-3-Clause

```
Copyright 2014 The PDFium Authors. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### pdfium-binaries（预编译包来源）

- 用途：提供 `pdfium.dll` 的 Windows x64 预编译构建
- 项目：https://github.com/bblanchon/pdfium-binaries
- 许可：MIT — `Copyright 2014-2025 Benoit Blanchon`

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## Noto Sans SC

- 用途：中日韩字体（`fonts/NotoSansSC-Regular.otf`、`fonts/NotoSansSC-Bold.otf`）
- 项目：https://github.com/notofonts/noto-cjk
- 许可：SIL Open Font License 1.1 — 全文见 `fonts/OFL.txt`（随包分发）

---

## Rust 依赖（静态编译进 exe）

| 组件 | 许可 | 项目 |
|---|---|---|
| eframe / egui | MIT OR Apache-2.0 | https://github.com/emilk/egui |
| pdfium-render | MIT OR Apache-2.0 | https://github.com/ajrcarey/pdfium-render |
| lopdf | MIT | https://github.com/J-F-Liu/lopdf |
| lyon_path / lyon_tessellation | MIT OR Apache-2.0 | https://github.com/nical/lyon |
| serde / serde_json | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| image | MIT OR Apache-2.0 | https://github.com/image-rs/image |
| rfd | MIT | https://github.com/PolyMeilex/rfd |
| aes / cbc / md-5 | MIT OR Apache-2.0 | https://github.com/RustCrypto |
| winit / glow / wgpu（eframe 依赖） | MIT OR Apache-2.0 | https://github.com/rust-windowing |

各依赖的完整许可文本可通过 `cargo install cargo-about && cargo about generate` 生成，
或查阅每个 crate 源码包内的 `LICENSE*` 文件。

---

## 图标

| 来源 | 许可 | 文件 |
|---|---|---|
| Tabler Icons | MIT | `assets/TABLER-LICENSE.txt` |
| Lucide | ISC | `assets/LUCIDE-LICENSE.txt` |
| Phosphor Icons | MIT | `assets/PHOSPHOR-LICENSE.txt` |
