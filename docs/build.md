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

> `eframe` 刻意没开 `clipboard` / `links` 等默认特性：`clipboard` 会引入 Linux 的 `smithay-clipboard`。剪贴板用自己的 `src/clipboard.rs`。

## PDFium DLL

工程绑定 **PDFium 8125**（匹配 `pdfium-render 0.9.6`）：

```bash
curl -L --ssl-no-revoke \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-win-x64.tgz" \
  -o /tmp/pdfium-win-x64.tgz
tar xzf /tmp/pdfium-win-x64.tgz -C lib/
# → lib/bin/pdfium.dll

# 完整性校验（PDFium 8125 pdfium-win-x64.tgz）：
# sha256 = 9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b
```

运行时查找顺序：

1. 环境变量 `PDFIUM_LIB_PATH`
2. 可执行文件旁的 `pdfium.dll`
3. 可执行文件旁的 `lib/bin/pdfium.dll`
4. 项目 `lib/bin/pdfium.dll`（开发用）

## 字体

- 优先加载可执行文件旁的 `fonts/`（`.ttf/.ttc/.otf` 全部加载）
- 没有则回退系统字体
- 仓库自带 `fonts/NotoSansSC-{Regular,Bold}.otf` 用于中文

> 注意：字体里没有的字符会显示成方块。UI 文案**不要用 emoji**（📂🗑✅ 之类在中文包里是空白），必要时用单字或 ASCII 符号。

## 构建

```bash
cargo build             # debug：命令行子系统（日志/输出可见）
cargo build --release   # 发布：GUI 子系统（双击不弹黑框）
cargo test              # 308 个测试（含 9 个 #[ignore]，无 pdfium.dll 时默认不跑）
```

**子系统的区别只有一个属性**（`src/main.rs` 顶部）：

```rust
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
```

- debug 版是命令行子系统：`cargo run`、`--selftest` 的输出、panic 信息都在终端里
- release 版是 GUI 子系统：双击 exe 只有窗口，不会先闪一个黑色命令行窗口
- release 版仍要能当命令行用：`main()` 在 `--selftest` 分支先调 `console::attach_parent()`
  （有父控制台就挂回去；被 PowerShell 重定向到管道时句柄本来就有，直接用）
- GUI 子系统没有控制台，panic 消息会丢；所以装了 panic 钩子，追加写到
  `%TEMP%\kurisupdf-panic.log`（带 unix 时间戳），crash 后能查

`Cargo.toml` 里 `[profile.release] opt-level = 3, lto = "thin"`。

**静态 C 运行时**：`.cargo/config.toml` 里开了 `target-feature=+crt-static`，产出的 exe
不依赖 `vcruntime140.dll`（`objdump -p` 的导入表里只有系统 DLL），拷到任意 Windows 10/11
就能跑，不用装 VC++ 运行库。

## 应用图标

图标沿用 DSH「Makise Kurisu」皮肤里的 Amadeus 徽记（字母 A），
`python assets/make_app_icon.py` 会按尺寸（16/24/32/48/64/96/128/256）**分别超采样渲染**
写成 `assets/icon_<尺寸>.png`，外加 `assets/icon.png`（=256，窗口图标）和 `assets/icon.ico`（exe 资源）。
界面按实际像素尺寸挑对应的一张，所以 16px 的标题栏徽记和高 DPI 下都清晰。
挑档位的规则是「不小于需要的那一档」：宁可把 64 缩到 56，也不把 48 放大到 56——
放大必糊。空状态徽记干脆直接取 64，按 1:1 画，不做任何缩放。

`build.rs` 会去找 Windows SDK 的 `rc.exe`：找到就把 `assets/app_icon.rc` 编成 `.res`
用 `cargo:rustc-link-arg` 交给 MSVC 链接器，exe 带图标；**找不到就跳过**，
所以只有 Rust 没有 SDK 的机器上 `cargo build --offline` 依然能过（只是 exe 没图标）。

不引入 `winres` / `embed-resource` 这类 crate，就是为了离线构建不依赖新包。

## 绿色软件打包

发布目录结构：

```
kurisupdf/
├── kurisupdf.exe
├── pdfium.dll            # 或者 lib/bin/pdfium.dll
├── fonts/
│   └── NotoSansSC-Regular.otf
├── annot_defaults.conf   # 可选：用户默认样式（首次运行会自己生成）
└── assets/               # 不需要随包分发：光标位图已 include_bytes! 进 exe
```

- 光标位图是 `include_bytes!` 编进二进制的，`assets/` 只在**开发期**需要（重新生成光标时）
- 不写注册表、不依赖安装路径、无安装程序；`annot_defaults.conf` 写在 exe 同目录
- 不读写 `%APPDATA%`/注册表（代码里没有任何 `dirs::config`/`APPDATA` 调用）
- 标注存在 PDF 同目录的 `<名字>.kurisu.json`（也认旧的 `.scrib.json`），跟着文件走

## 命令行小工具

```bash
# 给 PDF 设打开密码（AES-128），自带 pdfium 独立验证
cargo run --example encrypt_pdf -- 原文件.pdf 加密后.pdf 密码
```

输出形如：

```
已加密：加密后.pdf（2 页，AES-128）
pdfium 核对：无密码打不开=true，错密码打不开=true，正确密码可读页数=2（应为 2）
```

## 发布前检查

```bash
cargo build --release
cargo test
powershell -ExecutionPolicy Bypass -File scripts/selftest.ps1
```

自验收脚本会用真实窗口截图，确认 GUI 在目标机器上能起来。

## 开发工具脚本

| 脚本 | 用途 |
|---|---|
| `scripts/selftest.ps1` | 自验收（构建 + 测试 + 系统边界自检 + 截图） |
| `assets/make_app_icon.py` | 生成应用图标 `icon.png` / `icon.ico`（Amadeus 徽记 A） |
| `assets/make_cursors.py` | 从 Tabler SVG 重新生成手型光标位图 |
| `assets/svg_mask.py` | 极简 SVG 路径解析 + 描边栅格化（被上面引用） |
| `assets/compare_cursors.py` | 多图标库对比出图（`assets/cursor_compare.png`） |

Python 侧需要 `pillow` 与 `fonttools`。
