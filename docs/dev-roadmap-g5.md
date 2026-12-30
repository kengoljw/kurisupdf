# kurisupdf 下一阶段开发路线图（MinerU 借鉴版）

> 交接对象：在 G5 上继续开发的会话/人。  
> 编写日期：2026-12-29。  
> 目标版本：0.2.x。  
> 本文是独立交接文档，读完即可开工；对应总览见 `docs/roadmap.md`。

## 0. 一句话目标

把 MinerU 里“对图纸审阅真正有用”的思路，用**轻量、纯本地、纯 Rust**的方式并入 kurisupdf：

1. 页面文字结构化导出（Markdown / 带坐标 JSON）；
2. 跨 PDF 的图纸库离线全文搜索；
3. 轻量多格式导入（Word / PPT / Excel / TXT / MD → 可批注 PDF）；
4. 后续：系统自带 OCR、扫描件纠偏、审阅报告、矢量表格抽取。

**明确不做**：引入 Python/ONNX 模型包、联网 API、WebUI、公式识别、整套版面分析模型；不复制 MinerU 源码（其许可证为 Apache 2.0 + 附加条款，仅可借鉴设计）。

## 1. 不可破坏的约束

- **绿色单 exe**：Windows 10/11 x64，配置/缓存放 exe 同目录或 `%TEMP%`，不写注册表/APPDATA，不要求安装。
- **全本地离线**：任何新功能不得联网（索引、导入、OCR、导出都在本地完成）。
- **体积极简**：不新增重型依赖；当前 `Cargo.toml` 只有 pdfium-render / eframe / rfd / image / lopdf / flate2 / lyon_* / serde / aes 等。DOCX/PPTX/XLSX 的 ZIP 读取已用 `flate2` 手写（`src/docimport.rs`），不引入 `zip`/Office 库。
- **中文优先**：写 PDF 文字统一用 `src/pdfcjk.rs::CjkFont`（嵌入系统黑体子集，后续 `finalize`），不要另造字体嵌入。
- **线程安全**：所有 PDFium 调用必须包在 `kurisupdf::pdfguard::lock()` 里；后台批量抽字/渲染在循环里用 `pdfguard::background_allowed(ms)` 主动让路，不能卡 UI 渲染。
- **不改行为红线**：已有测量/标注/表单/写回/加密/会话恢复等功能行为不变；已有测试必须全绿。
- **提交纪律**：用户要求“改完别急着推送 GitHub，等用户点头”。每阶段本地提交即可，**不要自动 push**。

## 2. 当前仓库状态（2026-12-29，重要）

工作区里已有未提交改动（含本阶段 WIP 和此前用户改动）。开工第一步先看：

```powershell
git status --short
git diff --stat
cargo check --offline
cargo test --lib --offline
```

本次（MinerU 借鉴第一阶段）已写出的 WIP：

| 文件 | 状态 | 说明 |
|---|---|---|
| `src/textexport.rs` | ✅ 已加入 `lib.rs`，库测试通过 | `PageText` 按位置聚行/段 → `group_blocks`；`to_markdown(title, pages)`；`to_json(title, pages)`（块含 `bbox`）；3 个单测 |
| `src/docimport.rs` | ✅ 已加入 `lib.rs`，库测试通过 | 手写最小 ZIP（store/deflate）+ XML 文本抽取：DOCX/PPTX/XLSX/TXT/MD/CSV/JSON；`text_pages_to_pdf(title, pages)` 用 `CjkFont` 排 A4 多页 PDF；4 个单测（含 lopdf 回读页数）。有一个 `collect_tag_text` 未使用告警，可删 |
| `src/library.rs` | 🟡 已写文件，**尚未在 `src/main.rs` 声明 `mod library;`，未编译验证** | 离线索引 + 后台 worker + egui 窗口 `LibraryState::window()`；需要接线与联调（见阶段 2） |

已验证基线（本机 2026-12-29）：

```text
cargo test --lib --offline  => 204 passed; 0 failed
cargo check --offline       => ok（仅 dead_code/unused_mut 警告）
```

> 注意：`src/main.rs` 目前**没有** `mod library;`，因此 `library.rs` 还未参与编译；接入后先修编译错误再继续。  
> `src/lib.rs` 已包含 `pub mod docimport;` 与 `pub mod textexport;`。

## 3. 建议实施顺序（每阶段可独立交付、独立提交）

| 阶段 | 内容 | 预估 | 依赖 |
|---|---|---|---|
| P1 | 页面文字结构化导出接线（Markdown/JSON） | 0.5–1 天 | WIP `textexport.rs` |
| P2 | 图纸库离线全文搜索接线 + 联调 | 1–2 天 | WIP `library.rs` |
| P3 | 轻量多格式导入接线 + 真实文件回归 | 1–2 天 | WIP `docimport.rs` |
| P4 | OCR（Windows 自带，按需、零打包） | 2–4 天 | P1/P3 的保留区/叠加层 |
| P5 | 审阅报告（标注 + 页截图 + 附近原文） | 1–2 天 | P1/P2 |
| P6 | 扫描件倾斜矫正（预览可撤） | 1–2 天 | 无 |
| P7 | 矢量表格抽取 CSV/Markdown | 2–4 天 | 无 |
| P8 | 体验收尾、性能/打包/文档 | 1 天 | 全部 |

---

## P1 页面文字结构化导出（接入 `textexport.rs`）

### 目标
文件菜单能把当前文档的**页面文字**按位置聚成块，导出：
- Markdown：`# 标题` / `## 第 N 页` / 段落；
- JSON：`{ "title", "generator": "kurisupdf", "pages": [{ "page": 1, "blocks": [{ "text", "bbox": [l,t,r,b] }] }] }`，bbox 为 PDF 坐标（点，y 向上）。

附带价值：给图纸说明、设计说明、审图记录做可搜索/可引用的文字底稿；后续审阅报告/OCR 也能复用 `textexport::group_blocks`。

### 落点与做法
1. `src/app_cmds.rs`：
   - `Cmd` 枚举（实际定义在 `src/main.rs`）：新增 `ExportTextMd`、`ExportTextJson`。
   - `menu_body` 的 `MenuKind::File` →「保存与导出」二级菜单里加两项（图标用现成 `save`/`pdf` 均可）：
     - `导出页面文字 Markdown…`
     - `导出页面文字 JSON（含坐标）…`
   - `run_cmd` 里分派到新增方法。
2. `src/app_files.rs`（或新 `app_files` 方法）：
   - 先 `rfd::FileDialog::new().add_filter(...).set_file_name("<stem>-文字.md").save_file()` 选路径；无文档时禁用。
   - 在后台线程抽取：拿当前 `self.doc.clone()`（`Arc<PdfDocument<'static>>`）和标题（优先 `doc_path` 的 file_stem，纯内存文档用 tab 标题去掉 `.pdf`）。
   - 抽字函数复用 `search::extract_page` + `pdfguard::lock()` + `background_allowed` 让路；建议把 `search.rs::ensure_layers` 里的抽字循环抽成公开函数：
     ```rust
     pub fn extract_document_pages(doc: &Arc<PdfDocument<'static>>) -> Vec<kurisupdf::textlayer::PageText>
     ```
   - 线程内完成后 `std::fs::write`（UTF-8，Markdown 可加 BOM 或不加，与现有 CSV 约定区分；建议不加 BOM）并通过已有 `self.export_rx` 回传 `Result<String, String>`（`app_ui.rs` 已统一轮询 toast）。
   - 成功 toast：`已导出 N 页文字 → <path>`。
3. 纯函数测试已在 `textexport.rs`；如需集成测试，可用 `test_bookmarks.pdf` / `test_nested.pdf` 在 `#[test]` 里调用抽取并校验非空（注意 pdfium 测试需 `PDFIUM_LIB_PATH` 或 `lib/bin/pdfium.dll`）。

### 验收标准
- 打开任意含文字的 PDF，文件菜单导出 Markdown：中文正常、按页分节、顺序基本符合视觉从上到下。
- 导出 JSON 能被 `serde_json` 解析，`pages[0].blocks[0].bbox` 为 4 个有限数字；同页文字 bbox 与 `pdfium` 页面坐标同量纲（PDF 点，y 向上）。
- 大文档导出期间 UI 不冻结，可继续缩放/切页；失败有 toast。
- `cargo test --lib --offline` 与全量 `cargo test --offline` 通过。

### 风险/注意
- `PageText` 的 `chars`/`boxes` 下标对齐；无框字符（NaN）已经被 `group_blocks` 收集为尾部块，不要让空块污染输出。
- 扫描件没有文本层，导出结果为空：给明确 toast「这份 PDF 没有可抽取的文字（可能是扫描件）」，不要生成空文件（或仅写标题并在 toast 说明）。

---

## P2 图纸库跨文件离线搜索（接入 `library.rs`）

### 目标
菜单打开「图纸库搜索」窗口：选一个文件夹（递归 `.pdf`），后台抽字建立本地索引；输入关键词跨文件、跨页搜索；点结果打开对应 PDF（已有标签则切换）并跳到对应页，同时触发文档内搜索高亮命中。

### 已有 WIP（`src/library.rs`）设计
- 索引文件：exe 同目录 `kurisupdf-library.json`（不可写时退回 `%TEMP%`）；结构：
  ```json
  { "version": 0, "docs": { "<规范化小写路径>": { "size": 123, "mtime_ms": 1700000000000, "pages": ["第1页文字块...", "..."] } } }
  ```
- `collect_pdfs` 递归深度 ≤ 8、最多 2000 文件；按 `路径+大小+mtime` 复用缓存，仅对新增/变化文件重新抽字。
- `search_hits(index, folder, query, limit)` 纯内存不区分大小写子串匹配，单页最多 5 条、总上限 300；上下文前后截取 + 省略号。
- 后台线程名 `kurisu-library`，命令：`SearchFolder{folder,query,pdfium}` / `Search{query}`；消息：`Progress` / `Results` / `Error`。
- UI：`LibraryState::window(ctx, pdfium)` 返回被点击的 `Option<LibHit>`。

### 待完成接线
1. `src/main.rs`：加 `mod library;`；`PdfApp` 字段 `library: library::LibraryState`；`app_init.rs` 初始化 `library: library::LibraryState::new()`。
2. `Cmd::LibrarySearch`：`main.rs` 枚举 + `app_cmds.rs` 文件菜单项「图纸库搜索…」（可放文件菜单顶部或「保存与导出」附近，图标用 `open`/`search` 现成图标）；`run_cmd` 里 `self.library.open(None)`。
3. `app_ui.rs` 每帧调用：
   ```rust
   if let Some(hit) = self.library.window(&ctx, self.pdfium) {
       self.open_library_hit(hit, &ctx);
   }
   ```
   放在其他 `*_window(&ctx)` 调用附近。
4. 实现 `PdfApp::open_library_hit(&mut self, hit: LibHit, ctx)`：
   - `self.open_in_tab(&hit.path, ctx)`（同文件会切过去；文件已被删则 toast 提示并刷新索引）。
   - `self.goto_page(hit.page.min(self.page_count.saturating_sub(1)))`。
   - 设置 `self.search.query = hit.context 里搜的关键词`？更稳的是 `LibHit` 增加 `query: String` 字段，或者调用处传入窗口当前 query；把该关键词写入 `self.search.query = q; self.search.skip_debounce(); self.search.trigger_search = true;`，让页面内搜索高亮 + 定位到该页第一个命中。注意当前页内命中可能不在 hit.page 之前的页，最好在面板里保留；或直接给 `jump_to_search_hit` 定位到该页命中。
5. `library.rs` 自身联调要点：
   - `mod library;` 接入后先 `cargo check --offline`，修复可能的借用/类型问题（例如 `window` 里 `self.hits` 迭代时修改 `self` 的字段不会发生——`issue` / `chosen` 是局部变量，OK；`self.issue_search(pdfium,..)` 在 closure 外调用，注意 `ui` closure 借用结束后调用）。
   - `canonical_key` 里 `to_lowercase` 仅 Windows；`retain` 清理旧条目的前缀判断写得较绕（有一行多余 `prefix` 变量和 `let _`），顺手改成清晰实现：
     ```rust
     let prefix = format!("{folder_key}{}", std::path::MAIN_SEPARATOR);
     index.docs.retain(|k, _| !k.starts_with(&prefix));
     ```
     并保留当前仍存在的键（先收集 `seen: HashSet<String>` 再 retain）。
   - `worker` 里 `doc.into()` 转 `Arc` 的类型需与 `extract_pdf_pages(&PdfDocument<'static>)` 对上（当前直接从 `pdfium.load_pdf_from_file` 得到的 `PdfDocument` 生命周期可能不是 `'static`；按 `src/app_open.rs` 现有 `open_pdf` 的转换方式处理，必要时改成 `PdfDocument<'static>` 的 `Arc` 或直接在该函数内完成抽字再释放）。
   - worker 的 `SearchFolder` 对每个文件抽字时持锁段落要短：`load_pdf_from_file` 在 `pdfguard::lock()` 内、`extract_pdf_pages` 内部已按页加锁/让路；不要在持锁时做 UI 相关事。
   - 关闭窗口（`x`）只隐藏不清索引；再次打开保留上次文件夹/结果。
   - 索引保存是原子写（临时文件 + rename）；索引不写注册表/APPDATA。
6. 单测：`library.rs` 已有 3 个纯函数测试（跨文件/跨页、空查询、上下文截断）。再补：
   - 缓存过期判定：不同 mtime/size 触发重抽（可拆出纯函数 `entry_fresh(entry, size, mtime)` 来测）。
   - 索引 JSON 读写 round-trip。
7. 可选增强（先不做）：关键词输入时先显示缓存命中，再后台补齐新文件；按文件名/路径过滤；最近搜索历史。

### 验收标准
- 选一个含 3+ PDF 的文件夹：首次有进度条，完成后状态栏显示文件数/页数/命中数/耗时；再次搜索（同文件夹无文件变化）秒回且不重抽。
- 对文件做修改/替换后再次搜索，只重抽变化文件。
- 点击结果打开对应文件并跳到正确页，页面内搜索框也能见关键词命中；同文件已打开时不重复开标签。
- 索引文件位于 exe 旁（或 `%TEMP%`），可删除重建；无网络访问。
- 2000 个文件/大量扫描件的极端情况下 UI 不卡死，失败文件跳过不崩。

---

## P3 轻量多格式导入（接入 `docimport.rs`）

### 目标
把常见文档的**文字**在本地转成可批注 PDF 标签页，不依赖 Office/LibreOffice：
- 支持：`.txt` `.md` `.markdown` `.csv` `.tsv` `.log` `.json` `.docx` `.pptx` `.xlsx`；
- 明确不支持并给出说明：`.dwg`（二进制专有格式，需 AutoCAD/ODA）、旧版 `.doc/.ppt/.xls`（二进制 OLE，不在轻量范围；可提示另存为 docx/pptx/xlsx）、PDF（走现有打开）。
- 每个逻辑页（PPT 每张幻灯片、Excel 每个工作表、其余自动分页）排成 A4 纵向 PDF，内嵌系统中文字体子集。

### 落点与做法
1. `src/app_files.rs` 现有 `new_pdf_from_template` 是占位实现（`src/app_cmds.rs` 文件菜单「新建 PDF（Word/PPT/Excel/DWG 模板）…」）。替换为真实实现：
   - `rfd::FileDialog::new().add_filter("文档", &kurisupdf::docimport::IMPORT_EXTS + &["pdf"]?)...pick_files()`；
   - 每个文件：`docimport::import_file(path)` → `docimport::text_pages_to_pdf(&title, &pages)` → `self.open_in_memory_tab(bytes, format!("{title}.pdf"), ctx)`；
   - 多文件依次开标签；空文件/扫描型 docx 报错 toast；`.dwg` 单独提示；
   - 步骤较重（大 docx/pptx）时放后台线程 + `export_rx`/类似通道回传，或先限制单文件大小（如 > 50MB 提示）。
   - 菜单文案改成「从文档新建 PDF（Word/PPT/Excel/TXT/MD）…」，避免再提 DWG 模板。
2. 复用打开入口：
   - `app_ui.rs` 拖放过滤目前只接受 `.pdf`；扩展为 `pdf` + `docimport::can_import(ext)`，非 PDF 文件走“导入为内存标签”。
   - `app_cmds.rs` `Cmd::Open` 的 rfd filter 增加文档类型；选中非 PDF 时同样走导入。
   - 可新增统一 helper：`PdfApp::open_any_path(path, ctx)`：`pdf` → `open_in_tab`；`can_import` → 导入后 `open_in_memory_tab`；否则 toast「不支持的类型」。
   - 命令行启动参数/单实例收件箱如已有打开路径逻辑，也走该 helper（先 grep `open_in_tab` / `open_initial` / `pending_open`）。
3. `docimport.rs` 真实文件验证：
   - 现有单测只覆盖手造 ZIP/XML；在 G5 上用 Word/WPS/PowerPoint/Excel 各造 2–3 个真实文件测试（中文段落、表格、项目符号、多页、多 sheet、多 slide）。
   - 重点检查：`word/document.xml` 中 `<w:t>` 跨 run 拼接、`w:tab/w:br/w:cr`、表格 `w:tc/w:tr`；`a:t` 中的换行；XLSX 中 `t="inlineStr"`、`t="s"`、`t="str"`、空单元格列号对齐、`sharedStrings` 富文本多个 `<r><t>`（现在会拼，但注意 `<rPh>` 注音噪声可忽略）；超大 sheet 限制行/列数防爆内存。
   - 清理 `docimport.rs` 告警：删除未用 `collect_tag_text`；`attr` 改为严谨属性边界匹配（当前查找子串 key，虽检查了后接 `=`，仍可能误命中属性名尾段如 `sst` 中的 `t`，建议前面必须是空白）。
4. 扩展（可选，按价值）：
   - `.dxf` 文字抽取：DXF 是文本组码格式，抽 `TEXT/MTEXT` 的组码 1/3 即可；不处理 DWG。
   - `.rtf` 纯文本降级抽取（去控制字）。
   - LibreOffice 仅作为“用户本机已装则调用”的可选外部加速，**不能成为依赖**；默认仍走内置路径。

### 验收标准
- 菜单/拖放/打开对话框三条入口都能导入 docx/pptx/xlsx/txt/md，生成新标签页（未写盘，Ctrl+S 可另存），中文显示正常不豆腐块。
- 生成的 PDF 页数：TXT 按内容自动分页；PPT 每张幻灯片至少 1 页；XLSX 每工作表至少 1 页；用 pdfium 回读页数正确（已有单测覆盖基础）。
- 不支持类型（.dwg/.doc/.ppt/.xls）给出清晰中文提示并注明替代做法，不弹崩溃。
- 大文件不冻结 UI；失败不影响其它文件导入。
- `cargo test --offline` 通过；新增至少 2 条真实结构 fixture 测试（比如带内联表格的 docx XML 字符串、多 sheet xlsx）。

---

## P4 OCR（Windows 自带，零打包）

### 目标与边界
roadmap 旧结论“OCR 需几十 MB 模型破坏绿色版”依然成立；因此**不打包任何 ONNX/Tesseract 模型**。利用 Windows 10/11 自带 `Windows.Media.Ocr`（系统语言包，中文系统已带简体中文识别），按需对当前页/选区 OCR，本地离线、零分发体积。

### 做法
1. 入口：选页右键/工具菜单「识别本页文字（OCR）」；结果先进入一个只读浮动层/窗口，显示识别文本，可一键复制或导出。
2. 技术路线（优先级从稳到险）：
   - **A. PowerShell/WinRT 小助手**（推荐先验证）：把一个 `.ps1` 通过 `powershell -NoProfile -Command` 调 `[Windows.Media.Ocr.OcrEngine]`（需 `Add-Type -AssemblyName System.Runtime.WindowsRuntime` 的 await 技巧），传入已渲染的页面 PNG/TEMP 文件，输出 UTF-8 文本 + 每行 bbox。纯本地、无 Cargo 新依赖；注意只在 Windows、系统语言包缺失时给出明确提示。
   - **B. 直接 Rust WinRT 绑定**（`windows` crate）会显著增加编译体积/依赖，暂不作为首选；如做需单独 feature/binary 评估。
3. 结果回填画布：可复用 `textexport::group_blocks` 的块模型；点击 OCR 块/行高亮到页面对应区域（坐标换算注意 OCR 像素坐标 → PDF 点，取渲染倍率与页面尺寸换算）。
4. 缓存：按 `文件+页+缩放档` 存识别结果到 exe 旁/临时缓存，避免每次重跑。
5. 可选外部 Tesseract：仅当用户设置里指定本机 tesseract.exe 路径时调用；缺失不报错。

### 验收标准
- 中文系统下，对 2–3 份扫描图纸/扫描说明运行 OCR，能抽出中英文文本并复制成功。
- 无语言包/非 Windows 时给出明确提示且不崩溃。
- 无新增运行时下载、无模型文件进安装包；发布 zip 体积不显著增长。
- 不阻塞渲染线程（后台执行 + `background_allowed`）。

---

## P5 审阅报告（标注 + 截图 + 附近原文）

### 目标
把现有「标注清单 CSV」升级出一个自包含审阅报告：
- 每条标注：序号/图上编号/页/类型/测量值/说明 + 所在页局部截图 + 该位置附近 `textexport::group_blocks` 抽出的原文；
- 输出单文件 HTML（内嵌 base64 PNG，浏览器直接看/打印）或后续 PDF；HTML 无依赖、最轻。

### 做法
- 复用 `app_files.rs::export_annot_list_csv` 的遍历与排序逻辑（按读图顺序）；
- 后台用 pdfium 渲染每条标注所在页区域（可复用现有页面渲染/区域渲染函数；注意锁与让路）；
- 文字定位：取标注 bbox 中心/外扩，找 `group_blocks` 中相交块作为“附近原文”；
- 模板内联，HTML 转义标注说明；文件存用户选择路径；
- 菜单项：「导出审阅报告（HTML）…」。

### 验收
- 临时项目上导出 HTML，浏览器打开中文正常、截图与标注对应、测量值与 CSV 一致；
- 标注很多（100+）时后台生成、进度提示、不卡 UI。

---

## P6 扫描件倾斜矫正（deskew，预览可撤）

### 目标
扫描图纸/说明经常歪斜：提供“仅预览/按需应用”的纠偏，不自动改底图。

### 做法
- 对当前页（或当前视口区域）已有 rendered 位图/整页图做纯 Rust 投影法/霍夫估计角度（灰度化 → 若干候选角 −5°..+5° 逐 0.1° 投影，取边缘投影方差最大者）；
- UI：菜单/工具按钮「纠偏预览」，显示估计角度 + 应用/取消；应用仅作用于当前标签的显示视图或“另存新文件”时真正旋转（与现有 `graypdf` 另存流程类似，不破坏原 PDF）；
- 阈值：估计角 < 0.2° 视为不需要；误判有撤销/关闭。

### 验收
- 构造/扫描 2°, 5° 倾斜图纸测试，估计误差 ≤ 0.3°；取消后原图零改动；
- “另存新文件”后页面旋转正确（用 pdfium 渲染对比或目视）。

---

## P7 矢量表格抽取（CSV/Markdown）

### 目标
从 PDF 矢量线框识别表格（建筑图纸中的明细表/门窗表等），导出 CSV/Markdown；不做 ML 识别。

### 做法
- 解析页面内容流（参考 `src/graypdf.rs` 已有的内容流解析能力）取水平/垂直直线段（`re`、`m/l/S`）；
- 按坐标聚类线位 → 合并成网格 → 单元格划分 → 用 `textlayer` 字符框把文字填入单元格；
- 选中区域限定可减少误报；导出 UTF-8 BOM CSV，保持与现有 Excel 兼容约定；
- 先在有明确线框的测试页验证，避免把图形线条当表格。

### 验收
- 自制线框表格 PDF（含合并单元格基本处理）识别行列正确；无表格页面不误报或极少误报；
- 导出 CSV 可在 Excel 打开中文不乱码。

---

## P9 设计文件导入（PSD/AI/SVG/EPS，暂缓）

> 2026-12-30 用户立项并要求**暂缓实施**；本节为摘要，权威详规（选型/保真口径/15.1–15.13 阶段/样张/回滚）见 [roadmap-vector-import.md](roadmap-vector-import.md)。

### 目标与边界
- **做**：PSD/AI/SVG/EPS（及经桥接的 EMF/WMF/CDR 等）读入 → 当一页图纸显示（缩放/缩略图/多开标签）→ 用现有十四种标注/测量批注 → 另存 PDF / 逐页 PNG / 打印 / 侧车输出。
- **不做**：矢量节点编辑、图层内容修改、文字重排；CDR/DWG 原生解析进后置池。
- 只读 + 批注 + 导出，与 P3（文档→文字 PDF）共用 `open_any_path` 统一分派。

### 选型摘要
| 格式 | 首选 | 说明 |
|---|---|---|
| SVG | `resvg`（usvg + tiny-skia） | MPL-2.0，纯 Rust 无 C 依赖 |
| PSD | `psd` crate | MIT；图层树 + 自合成，文字/形状层栅格化 |
| AI | PDF 兼容版直接走 pdfium | 仅扩扩展名 + 魔数判断，零新依赖 |
| EPS | Ghostscript 进程外 | AGPL，绝不进 Cargo；未装则给引导 |
| EMF/WMF/CDR/CGM | Inkscape CLI 桥转 PDF/SVG | GPL，进程外；转换结果缓存 |

### 三档（暂缓，等用户发话）
| 档 | 内容 |
|---|---|
| V0 最小可用 | 15.1 导入分派地基 `vecimport`；15.2 SVG；15.3 PSD 图层合成；15.4 输出打通 |
| V1 格式扩展 | 15.5 AI 直开 + Gerber 段尽力解析；15.6 EPS；15.7 Inkscape 桥；15.8 SVG 矢量级渲染；15.9 DXF/DWG spike |
| V2 增强 | 15.10 智能对象占位；15.11 导出倍率/批量；15.12 图层显隐；15.13 批量转换 CLI |

### 与其他阶段的依赖
- 依赖 P3 落地的 `PdfApp::open_any_path(path, ctx)`：`docimport`（文档→文字 PDF）与 `vecimport`（设计文件→渲染页）两个分支；
- 复用 10.1 渲染失败可见提示、11.1 区域图深度缩放、`pagecache`/`regioncache` 缓存、`pdfwrite` 图片页导出路径——显示/批注/导出链路零改动。

---

## P8 收尾清单

- [ ] 更新 `docs/roadmap.md`：把 14.x 阶段标 ✅/🟡 并记录关键决策（15.x 暂缓不动）；新增 `docs/decisions.md` 条目（为何不引模型/为何 Windows OCR 等）。
- [ ] `cargo fmt` / `cargo clippy --offline`（若项目已用）无新增严重告警。
- [ ] 全量测试：`cargo test --offline`；库测试；如有脚本自验收：`scripts/package.ps1` 打包 + 自检。
- [ ] 回归：打开/批注/测量/写回/表单/加密/多标签/会话恢复/对比/灰度/多格式导入/导出搜索各走一遍。
- [ ] 绿色检查：新缓存/索引不写注册表/APPDATA；断网可用；生成 zip 体积对比记录。
- [ ] 更新 README/功能一览（`KEYMAP` 如有新快捷键同步更新并跑相关测试）。
- [ ] loop8 交付自证：触发/执行/验收/留痕/复检/处置/归口/沉淀，附验证命令输出与提交号；不要自动 push，等用户确认。

## 4. 关键代码地图（方便 G5 快速定位）

| 需求 | 文件 |
|---|---|
| 页面文字抽取 | `src/search.rs`（`extract_page`、`ensure_layers`）、`src/textlayer.rs`（`PageText`） |
| 文字聚块/导出（WIP 已完成） | `src/textexport.rs` |
| 多格式解析/生成 PDF（WIP 已完成） | `src/docimport.rs`、`src/pdfcjk.rs`（`CjkFont`）、`src/pdfedit.rs`（`insert_blank_page`/`page_ids`） |
| 图纸库搜索（WIP 待接线） | `src/library.rs` |
| 设计文件导入（暂缓） | `docs/roadmap-vector-import.md`（15.x 详规）；将来 `src/vecimport.rs`（P9） |
| 菜单/命令 | `src/main.rs`（`Cmd`/`PdfApp` 字段）、`src/app_cmds.rs`（`menu_body`/`run_cmd`） |
| 窗口每帧轮询 | `src/app_ui.rs`（`export_rx` 轮询、各 `*_window(&ctx)` 调用） |
| 文件操作/导出 | `src/app_files.rs`（CSV/图片/合并/模板占位） |
| 初始化 | `src/app_init.rs` |
| 打开文件/拖放/收件箱 | `src/app_open.rs`、`src/app_ui.rs`（dropped files）、`src/app_cmds.rs`（`Open`） |
| PDFium 锁与让路 | `kurisupdf::pdfguard::{lock, background_allowed}` |
| 测试风格 | 各模块底部 `#[cfg(test)]`；`src/dash_tests/`（UI/集成） |

## 5. 常见坑清单

1. `PageText.chars` 与 `boxes` 必须下标对齐；UTF-8 字节偏移和字符下标转换别搞混（搜索/上下文截取均按字符）。
2. `CjkFont` 必须先 `encode`/`text_width` 收集字形，最后 `finalize` 一次；`finalize` 消费 self，放在 `doc.save_to` 之前。
3. `lopdf` 的 `Document::save_to` 之前确保页面 `/Resources /Font` 引用的是 `cjk.font_ref.clone()`；`insert_blank_page` 后要用 `page_ids` 重新定位页对象。
4. PDFium 的 `PdfDocument` 生命周期：后台线程拿 `Arc<PdfDocument<'static>>`；不要在小函数里 release 时还被线程引用；`load_pdf_from_file` 需要 pdfium 实例活着（主程序 `Box::leak` 的 `'static Pdfium` 可传引用）。
5. egui `Window::open(&mut self.show)` 与闭包里借用 `self` 字段冲突：把要修改的 state 放局部变量，闭包结束后再操作 `self`（`library.rs` 已按此写）。
6. `rfd` 文件对话框在主线程同步调用（项目现有做法如此）。
7. 不要引入联网 crate/资源；不要写 APPDATA/注册表；缓存放 exe 旁或 `%TEMP%`。
8. 现有 `docs/roadmap.md` 的“OCR 待评估 / 符号表格自动识别重且误报”结论未删；若实施 P4/P7，同步更新该文档并写决策记录。

## 6. 开工前 5 分钟检查单（G5）

```powershell
cd <kurisupdf 仓库>
git status --short
cargo check --offline
cargo test --lib --offline
# 确认 lib/bin/pdfium.dll 或 PDFIUM_LIB_PATH 可用
```

然后按 P1 → P2 → P3 顺序推进（P9 暂缓，等用户发话）；每完成一项：
- 补/跑对应单测与全量测试；
- 在 `docs/roadmap.md` 或本文对应条目标记状态；

完成后把结果（提交号、测试输出、未完成项）回报给用户，**等待用户指示再 push**。
