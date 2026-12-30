# 路线图

状态：✅ 完成 / 🟡 部分 / ⬜ 未开始。历史推进过程见 `docs/decisions.md`。

## 已完成

| 阶段 | 内容 |
|---|---|
| 0–2 | 打开 PDF、渲染到窗口、缩放/平移；后台渲染线程 + 异步请求（只留最新批次）；键盘导航/自管理视口；缩略图侧栏、书签大纲、文本搜索、连续滚动 |
| 3.1–3.5b | 浏览模式 G/H/F + 自绘手型光标；选中/拖动/删除/清空；PDF 自带标注白名单 + 总开关；坐标换算（含视图旋转）；属性条（自动跟随/不压图形/不越界）+ 存默认；文字/标签编辑、加粗/倾斜/对齐、引线端点与引脚 |
| 3.6–3.13 | 节点/边编辑、弧线、实时预览、填充（凹/自交，非零/奇偶）；写回标准注解（Square/Circle/Line+箭头/PolyLine/Polygon/Ink/FreeText）另存并经 pdfium 读回；撤销/重做（快照栈 + 样式去抖 + 去重）；`<pdf>.kurisu.json` 1.5s 防抖自动保存 + `Ctrl+S`；多选、框选、批量改样式/删除、`Ctrl+D` 复制、`Ctrl+[ ]` 层级 |
| 3.14 | 移除误导性的「叠加/滤色」描边混合，只保留填充真·正片叠底（3.14b 见未完成项） |
| 4.1–4.6 | 比例尺 `ScaleCal { mm_per_pt }`（两点标定 / 直接 1:N）；测长（折线总长、mm/cm/m、随缩放重算）；测面积（含弧线边、质心、平方单位）；尺寸标注按 GB/T 50001（3.5mm 字高、2mm 界线间隙、45° 斜线、垂直字头朝左、可拖偏移）；小数位 0–4 + CSV（UTF-8 BOM）；面积标注 `面积 x.xx sqm` + Arial Black + 位置可拖 |
| 5.1–5.4 | 端点吸附页面像素；优先级已有顶点 > 页面像素、`Alt` 临时关闭、工具栏可关；绿色十字 + 圆环反馈；`Shift` 正交吸附 45° 倍数 |
| 6.1–6.16 | F1 帮助；右侧标注列表（显示/锁定、跳转、测量值）；深/浅主题 + 界面缩放 80/100/125/150%；视图旋转 `R` + 适合页面/高度；改名 KURISUpdf、浅栗色主题、图标菜单、工具栏折行；自绘标题栏、文字提交、标签引线、Manual 1:N、内置长度面积、Shift 等比例、页面先出小图；标注旋转（手柄 Shift 15°、面板角度、写回烘焙）；PDF 高亮/删除线 + 取色器/吸管；云线改线型 + 设置菜单 + 可搜索功能一览；模式快捷键 G/H/F、`Ctrl+1/2` 适应宽度/页面；关窗保存提示（标注哈希）；Amadeus 徽记图标（`build.rs` + rc.exe）；空窗口可点/拖入打开；设置面板居中；图标每尺寸 16× 超采样 + 预乘 alpha |
| 7.1–7.6 | `scripts/package.ps1`：release 构建 + 绿色打包 + 打包后自检 + zip；图标编进 exe + 标题栏版本；缺 `pdfium.dll` 引导窗可选 DLL；打包前自验收失败即停；纯绿色（静态 C 运行时、无注册表/APPDATA、旧项目文件兼容） |
| 8.1–8.8 | 内存编辑（插入/删除/提取/拆分/旋转/换序，`Ctrl+S` 写回，首次备份 `.bak.pdf`）；标签式多文档（独立状态 + 缩略图拖拽换序）；另存为、每页 PNG 导出、写回注解；加密打开/另存加密/沿用原密码（自有 R4/AES-128）；渲染落盘缓存（同页同宽秒开、LRU 400MB）+ 后台预加载下一页 + 缩略图复用整页图；自绘边缘缩放（去 `WS_CAPTION`/`WS_THICKFRAME`）；崩溃兜底（SEH 接住 + 现场日志 + 同页只记一次）；自带标注全读 `/C /IC /Vertices /InkList /Line /BS /CA /BM`，可改写接管 |

## 建筑图库（符号库）

接口 `src/symbols.rs`（数据模型 + 放置几何 + 目录加载 + 6 个单元测试），设计见 [symbol-library.md](symbol-library.md)。

| 编号 | 内容 | 状态 |
|---|---|---|
| 9.1 | `Shape::Symbol { id, a, b }`：绘制、命中、缩放、旋转 | ✅ |
| 9.2 | 写回 PDF：展开为 `/PolyLine` / `/Polygon` | ✅ |
| 9.3 | 图库面板 `Ctrl+Shift+Y`：分类 + 预览 + 点选落位（按当前比例尺给默认尺寸） | ✅ |
| 9.4 | 从面板拖到画布（10.7 已落地） | ✅ |
| 9.5 | 从图纸框选取符号存进图库（10.5 已落地） | ✅ |
| 9.6 | 侧车只存 `id + 角点 + 样式`，改符号全体跟着变 | ✅ |

## 后续路线（2026-12-12 起）

规模：S ≈ 半天，M ≈ 1–2 天，L ≈ 3 天以上。判断依据：补齐已做功能之间的缝、完成深度缩放链路、增加审图能力。

### P0 · 收口

| 编号 | 内容 | 状态 / 要点 |
|---|---|---|
| 10.1 | 渲不出来要看得见：画布提示「这一页渲不出来 / 点一下重试」，点击清退避重渲 | ✅ `KURISU_SEH_FAULT_PAGE=0` 验收；`sehsafe` 状态 |
| 10.2 | 诊断入口：设置「查看运行日志」「导出诊断报告…」（版本/系统/CPU/内存档位/pdfium 位置与加载份数/崩溃日志尾部）；`kurisupdf.exe --diag` | ✅ `app_dialogs` + `console`/`diag` |
| 10.3 | 崩溃恢复：未正常退出时恢复标签页/页码/缩放/滚动/旋转；已删/挪走的文件标签不恢复 | ✅ `%TEMP%\kurisupdf-session.json`，`clean` 标记，最多 2s 写一次且临时文件换名，带命令行文件启动不恢复，`KURISU_NO_RESTORE=1` 关闭 |
| 10.4 | pdfium 单实例检查：诊断报告按文件名统计加载份数，多份标「异常」并列出路径 | ✅ `pdfffi` |
| 10.5 | 图库取符号：选中图形 →「存进图库…」命名/分类 → `symbols/*.kurisu-symbol.json`，启动读回 | ✅ `symbols` + `app_dialogs` |
| 10.6 | 图库导入：面板「导入…」读 `.kurisu-symbol.json` 并拷进 `symbols/` | ✅ `symbols` |
| 10.7 | 拖放放置：按住图库符号拖到画布，半透明预览，松手落位，落点为中心，`Shift` 等比 | ✅ `app_input` |

### P1 · 性能

| 编号 | 内容 | 状态 / 要点 |
|---|---|---|
| 11.1 | 区域图块缓存：视口向外扩到 512px 网格请求，按像素总量 LRU；命中判覆盖 + 每点像素数留 3% 余量；缓存存原图，显示处理贴纹理时做 | ✅ `regioncache`；1200% A→B→回 A 第二趟 <30ms；`KURISU_NO_REGION_CACHE=1` 对照 |
| 11.2 | 缩略图降采样 | ✅ 已是 `max_size: 160` |
| 11.3 | 整页渲染流式分条上传：横条渲完立传独立纹理，CPU 不攒整幅；磁盘缓存边渲边写 `.tmp`，收齐改名；整页收齐才进正式纹理表 | ✅ `pdfffi::render_page_strips_streamed` + `pagecache::StripWriter` + 暂存区；当前页留 CPU 像素供吸附/吸管 |
| 11.4 | 页布局缓存：`page_tops` 按文档/页尺寸修订/旋转/缩放缓存；连续模式可见页仅在滚动/缩放/请求变化时算 | ✅ `main.rs::page_tops` + `dims_rev` |
| 11.5 | 文字搜索页缓存：后台抽 `PageText{chars, boxes}`（按 `doc_gen` 失效），之后纯内存匹配，不让路渲染线程 | ✅ 50 页全文搜索后续 <100ms |
| 11.6 | 启动基线：G5 实测三段耗时写入 `docs/performance.md`；首页出图 20–23ms，慢在密集图首次打开 | ✅ `console`/`main.rs` |
| 11.7 | `main.rs` 拆分：分批拆出 `app_init`/`app_open`/`app_render`/`app_props`/`app_ui`/`app_canvas`/`app_session`/`app_geom`/`console`/`dash_tests` 等 | ✅ 11.5k→约 1.56k 行，行为零变化，296 测试全过；见 [spec.md](spec.md) §5 |

### P2 · 功能缺口

| 编号 | 内容 | 状态 / 要点 |
|---|---|---|
| 12.1 | 两版图纸对比：独立窗口，A/B 同页 1200px 宽后台渲染；Split/Overlay/Diff 三模式；差异 >24 标红 (230,40,40)；页数/尺寸不同提示 | ✅ `compare_window`/`CompareState`/`diff_images`；`background_allowed` 让路最多 6s；矢量化差异后置 |
| 12.2 | 标注清单导出 CSV（整改单）：序号/图上编号/页/类型/坐标/测量值/说明，按读图顺序，UTF-8 BOM | ✅ 文件菜单；带截图 PDF 报告后置 |
| 12.3 | 角度/半径/坐标测量：三点角度、三点定圆半径、点坐标 | ✅ `Shape::Angle/Radius/Coord` + 工具栏/右键；写回 PolyLine/Line/FreeText，CSV 覆盖 |
| 12.4 | 图章与签名：文字章（常用章/自定义、双线红框、可旋转缩放）；图片章复用插入图片；写回 `/Stamp` | ✅ `Shape::Stamp`，默认 120×44pt，连续盖，Esc 取消 |
| 12.5 | 批量处理：多文件合并、批量导出图片、批量写回标注、批量加密；文件菜单，全后台 + 逐页拿锁 | ✅ `pdfedit::merge_files`，加密输入报错；输出 `序号-文件名-页号`；坏文件跳过并计数 |
| 12.6 | 表单填写（AcroForm）：懒加载字段面板，画布覆盖层显示/点选，保存写回 `/V` `/AS` + `/AP /N`，非 ASCII 用 UTF-16BE + `/NeedAppearances` | ✅ `src/form.rs` + `src/app_forms.rs`，纯 lopdf 不碰 PDFium；303 测试全过 |
| 12.7 | 文件关联/单实例：命名互斥体 + 临时交接目录；设置菜单可选关联/取消 `.pdf`，默认不写注册表 | ✅ `Local\KURISUpdf_SingleInstance`，`%TEMP%\kurisupdf-inbox\*.open`，500ms 监听，`KURISU_NO_SINGLE=1` 关闭 |
| 12.8 | 自定义快捷键：独立窗口，25 个动作，可清除/恢复默认，自动解冲突，存 exe 旁 `kurisupdf_keys.conf` | ✅ `src/shortcuts.rs`，不写注册表/APPDATA，改完立即生效 |

### P3 · 想清楚再做

- **打印**：决定不做（2026-12-12）；现有「导出每页 PNG」交系统打印。
- **OCR**：待评估后再启动（2026-12-12）；需 tesseract/onnx 模型几十 MB，破坏绿色版，先评估需求与体积/精度。
- **描边真实混合（3.14b）**：只有填充逐像素正片叠底；描边近似调色够用且已从 UI 移除。
- **多视口/分屏**：区域纹理按页一张会互相顶；等 11.1 图块缓存后可白送。
- **符号/表格自动识别**：重且误报率决定是否负价值。

## 用户新需求（2026-12-12）

| 编号 | 内容 | 状态 |
|---|---|---|
| 13.1 | 底图转灰度（写进文件 + 屏幕预览开关） | ✅ |
| 13.2 | 保留标注替换底图 | ✅ |
| 13.3 | 标签/文字样式：自动编号 + 下划线、行距（字体族已由 ADR-45 `Style::text_font` 提供） | ✅ |
| 13.4 | 插入图片 + 正片叠底 + 按参考点缩放 | ✅ |

### 13.1 底图转灰度
- 写文件：文件 →「底图转灰度（另存新文件）…」，`kurisupdf::graypdf`；改内容流颜色算子（`rg/RG/k/K/sc/scn/SC/SCN`→等亮度 `g/G`）及位图（DeviceRGB/DeviceCMYK→DeviceGray），矢量/文字/字体不动；Rec.601，CMYK 先转 RGB。
- 内容包括压缩内容流与嵌套 Form XObject（先解 Flate 再解析内容流，不再先标记 done 跳过）；JPEG（DCTDecode）位图解码后按 Rec.601 转灰度重编码为 DeviceGray；索引色/分离色/图案、16 位深位图、JPEG2000/渐变不动并计数报告；不动标注外观流；加密 PDF 用已解锁密码重写；命令行 `kurisupdf.exe --gray 源.pdf 目标.pdf`。
- 预览 + 保存：设置 → 显示 →「底图灰显（保存时写为灰度）」，上传时 CPU 做 `gray_in_place`（Rec.601，保 alpha），仅改屏幕纹理，`PageTex::color` 保持彩色；勾选后保存 / 另存为 / 写回 PDF 会把底图真正转成灰度写进文件（标注保持原色），「文件 → 底图转灰度」也会连同当前标注与未保存改动一起另存并打开；切开关清纹理重传（区域图重渲 0.1~0.3s）；缩略图随灰（`Sidebar::set_gray`）；`KURISU_GRAY=1` 启动开启。

### 13.2 保留标注替换底图
- 入口「文件 → 替换底图…」；复用 `open_pdf` 加 `keep_annotations`：不读新侧车、不清标注、不动 `page_index`/`offset`/缩放。
- 页数不同拒绝并说明；尺寸差 >2% 警告一次由用户决定；`doc_path`/`save_path` 切新文件并沿用 `saved_hash`；清 `pdf_annots_scanned`、`pdf_annot_colors`。

### 13.3 文字样式
- 自动编号：文档级 `AnnotStore::seq`（`SeqConfig { enabled, start, format, order }`）存项目文件；每条文字/标签 `Style::seq` 可用属性条 **№** 关闭；每帧 `seq_numbers_for` 重算不存标注；排序「按图上位置」/「按创建先后」；写法 `1`、`1.`、`(1)`、`①`（圈码到 ⑳，超出回退 `(n)`）；写回进 FreeText `/Contents`；8 条单测 + 1 条读回测试；`KURISU_SEQ_DEMO=1`。
- 下划线/行距：`Style::text_underline` / `Style::line_spacing`（默认 1.2），属性条 **U**，行距放「更多」（主样式行 238px）；屏幕用 `TextFormat::line_height` + `paint_underline`（去段前空格）。
- FreeText 写回：用到下划线或非默认行距才生成 `/AP` 外观流（逐行 `Td`/`Tj` + 下划线细矩形），否则保持原样；字宽用 Helvetica AFM（ASCII 95 个，中文按 1em 估）；测试 `underline_generates_an_appearance_stream`、`plain_text_keeps_the_viewers_own_layout`、`multi_line_text_gets_explicit_leading`、`helvetica_width_table_covers_ascii`。

### 13.4 插入图片 + 正片叠底
- 模型 `Shape::Image { asset: String, a: Pt, b: Pt }`，`asset` 为内容哈希；图片存 `<pdf>.kurisu-assets/<hash>.png`，侧车只存 id（绿色版拷文件夹仍可用）。
- 屏幕：`a→b` 放置框可拖动/缩放/旋转，正片叠底（`BlendMode::Multiply`），另有「正常覆盖」；粘贴/拖入图片直接落位（`Ctrl+V` 图片分支）。
- 写回：PNG 作 Image XObject（`/FlateDecode` + `/SMask` 保留透明）挂页资源，`/Stamp` 外观流绘制（`q <矩阵> cm /Img Do Q`，`/BM /Multiply` 用于叠加）。

## 下一阶段（2026-12-30 起）

总交接文档：[dev-roadmap-g5.md](dev-roadmap-g5.md)（MinerU 借鉴 P1–P8 + 设计文件导入 P9）。

| 编号 | 内容 | 状态 |
|---|---|---|
| 14.1 | 页面文字结构化导出（Markdown / 带坐标 JSON） | 🟡 WIP `textexport.rs` 已入库 |
| 14.2 | 图纸库跨文件离线全文搜索 | 🟡 WIP `library.rs` 已入库待接线 |
| 14.3 | 轻量多格式导入 docx/pptx/xlsx/txt/md → 可批注 PDF | 🟡 WIP `docimport.rs` 已入库 |
| 14.4 | OCR（Windows 自带，零打包） | ⬜ |
| 14.5 | 审阅报告（HTML：标注 + 页截图 + 附近原文） | ⬜ |
| 14.6 | 扫描件倾斜矫正（预览可撤） | ⬜ |
| 14.7 | 矢量表格抽取 CSV / Markdown | ⬜ |
| 14.8 | 收尾（性能 / 打包 / 文档 / 回归） | ⬜ |
| 15.1–15.13 | 设计文件导入 PSD/AI/SVG/EPS（读取 · 显示 · 批注导出），详规 [roadmap-vector-import.md](roadmap-vector-import.md) | ⬜ 暂缓（2026-12-30 用户指示） |

## 已知风险 / 已知限制

- 标注默认存 PDF 同目录 `<名字>.kurisu.json`；给别人看用「写回 PDF」另存（原件不动）。
- 写回只覆盖标准注解；云线是线型，写回为普通矩形/多边形（PDF 无修订云注解）。
- 描边「叠加/滤色」已从 UI 移除；真正逐像素混合只有填充「正片叠底」。
- PDF 自带 Ink / Line 注解暂不显示（需按路径绘制）。
- 吸附依赖已渲染页面位图；刚打开就画可能吸不上，缩放/滚动一次即可。
- 旋转视图后标注文字保持直立；标注旋转写回烘焙成几何（Rect→Polygon，`/Square` 降级 `/Polygon`）。
- 建筑图库符号放置后只记 `id`：改图库会改旧图纸，改语义必须换新 id。
