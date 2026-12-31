# 构建与分发

## 依赖

| crate | 用途 |
|---|---|
| `pdfium-render 0.9.6` | PDF 解析与渲染（需配套 pdfium.dll） |
| `eframe / egui 0.38` | 窗口与即时模式 UI（`glow` 后端，`default-features = false`） |
| `rfd 0.18` | 文件选择对话框 |
| `lyon_tessellation` / `lyon_path` | 多边形路径填充 |
| `image 0.25` | 光标位图解码 |
| `lopdf 0.47` | 写回 PDF（路线图 3.10，尚未启用） |

`eframe` 刻意未开 `clipboard` / `links` 等默认特性（`clipboard` 引入 Linux `smithay-clipboard`）；剪贴板用 `src/clipboard.rs`。

## PDFium DLL

绑定 **PDFium 8125**（匹配 `pdfium-render 0.9.6`）：

```bash
curl -L --ssl-no-revoke \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-win-x64.tgz" \
  -o /tmp/pdfium-win-x64.tgz
tar xzf /tmp/pdfium-win-x64.tgz -C lib/
# → lib/bin/pdfium.dll
# 完整性校验（PDFium 8125 pdfium-win-x64.tgz）：
# sha256 = 9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b
```

运行时查找顺序：① 环境变量 `PDFIUM_LIB_PATH` ② 可执行文件旁 `pdfium.dll` ③ 可执行文件旁 `lib/bin/pdfium.dll` ④ 项目 `lib/bin/pdfium.dll`（开发用）。

## 字体

优先加载可执行文件旁 `fonts/`（`.ttf/.ttc/.otf` 全部加载），没有则回退系统字体；仓库自带 `fonts/NotoSansSC-{Regular,Bold}.otf` 用于中文。字体缺失字符显示为方块；UI 文案**不要用 emoji**（中文包里为空白），用单字或 ASCII 符号。

## 构建

```bash
cargo build             # debug：命令行子系统（日志/输出可见）
cargo build --release   # 发布：GUI 子系统（双击不弹黑框）
cargo test              # 320 个测试（含 9 个 #[ignore]，无 pdfium.dll 时默认不跑）
```

子系统区别只有一个属性（`src/main.rs` 顶部）：

```rust
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
```

- debug 版是命令行子系统：`cargo run`、`--selftest` 输出、panic 信息都在终端
- release 版是 GUI 子系统：双击只有窗口；仍可当命令行用：`main()` 在 `--selftest` 分支先调 `console::attach_parent()`（有父控制台就挂回；PowerShell 重定向到管道时句柄已有，直接用）
- GUI 子系统无控制台，panic 消息会丢；panic 钩子追加写到 `%TEMP%\kurisupdf-panic.log`（带 unix 时间戳）

`Cargo.toml` 里 `[profile.release] opt-level = 3, lto = false, incremental = true`（关闭 thin LTO 以换取小机器上的分钟级增量打包，运行期重活由 PDFium 承担）。`.cargo/config.toml` 开 `target-feature=+crt-static`，exe 不依赖 `vcruntime140.dll`（`objdump -p` 导入表只有系统 DLL），拷到任意 Windows 10/11 即可跑。

## 应用图标

图标为 DSH「Makise Kurisu」皮肤里的 Amadeus 徽记（字母 A）。`python assets/make_app_icon.py` 按尺寸（16/24/32/48/64/96/128/256）分别超采样渲染，写出 `assets/icon_<尺寸>.png`、`assets/icon.png`（=256，窗口图标）和 `assets/icon.ico`（exe 资源）。界面按实际像素挑「不小于需要的那一档」（只缩不放），空状态徽记直接取 64 按 1:1 画。`build.rs` 查找 Windows SDK 的 `rc.exe`：找到就把 `assets/app_icon.rc` 编成 `.res` 经 `cargo:rustc-link-arg` 交给 MSVC 链接器；找不到就跳过，只有 Rust 没有 SDK 时 `cargo build --offline` 仍能过（exe 无图标）。不引入 `winres` / `embed-resource`。

## 绿色软件打包

```
kurisupdf/
├── kurisupdf.exe
├── pdfium.dll            # 或者 lib/bin/pdfium.dll
├── fonts/NotoSansSC-Regular.otf
├── annot_defaults.conf   # 可选：用户默认样式（首次运行会自己生成）
└── assets/               # 不随包分发：光标位图已 include_bytes! 进 exe
```

`assets/` 仅开发期需要；不写注册表、不依赖安装路径、无安装程序；`annot_defaults.conf` 写在 exe 同目录；不读写 `%APPDATA%`；标注存在 PDF 同目录 `<名字>.kurisu.json`（也认旧 `.scrib.json`）。

## 命令行工具、发布检查与脚本

```bash
# 给 PDF 设打开密码（AES-128），自带 pdfium 独立验证
cargo run --example encrypt_pdf -- 原文件.pdf 加密后.pdf 密码

# 发布前检查
cargo build --release
cargo test
powershell -ExecutionPolicy Bypass -File scripts/selftest.ps1
```

`encrypt_pdf` 输出形如 `已加密：加密后.pdf（2 页，AES-128）`、`pdfium 核对：无密码打不开=true，错密码打不开=true，正确密码可读页数=2（应为 2）`。自验收脚本用真实窗口截图，确认 GUI 在目标机器上能起来。

脚本：`scripts/selftest.ps1`（转发到 Python 的 `scripts/selftest.py`，构建+测试+系统边界自检+截图）、`scripts/package.ps1`（转发到 `scripts/package.py`，并行打包）；`assets/make_app_icon.py`（生成 `icon.png`/`icon.ico`，Amadeus 徽记 A）；`assets/make_cursors.py`（Tabler SVG 重生成手型光标位图）；`assets/svg_mask.py`（SVG 路径解析+描边栅格化，被上面引用）；`assets/compare_cursors.py`（多图标库对比出图 `assets/cursor_compare.png`）。Python 侧需要 `pillow` 与 `fonttools`。
