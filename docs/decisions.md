# 关键决策记录（ADR）

按历史编号顺序；每条只保留仍有效的决定、约束与回归测试。详细排查过程已删除。

---

## 1. 渲染内核用 PDFium，不自己解析 PDF
- 使用 `pdfium-render 0.9.6` + PDFium 8125 DLL（Chrome 同款）。
- 代价：分发 ~10MB DLL；DLL 与 crate 版本必须匹配（`pdfium_latest` 特性）。

## 2. 渲染放独立线程，队列只留最新批次
- `render.rs` 独立渲染线程；UI 只投递 `{page, width_px}` 批次，新批次丢弃旧批次；回包换纹理，`width_px` 不匹配丢弃。
- 代价：维护 `requested` 在途表并处理过期结果。

## 3. 连续模式布局做成纯函数
- `layout.rs`：`page_tops / doc_height / visible_pages / page_at_scroll`，输入输出均为数字。
- 8 个单元测试覆盖。

## 4. 虚线用 f64 步进 + 段数预算
- 根因：f32 `t += draw` 在 t≈2.0 时加法不前进，while 死循环卡死 UI。
- 弧长累计用 f64 并每周期折回；迭代上限 `seg + 4`；每形最多 600 段虚线，超出转实线。
- 代价：极长线段虚线退化为实线。

## 5. 多边形填充用 lyon，不自己三角化
- 用 `lyon_tessellation` 路径填充，支持非零/奇偶规则，填充严格限制在轮廓内。
- 代价：多两个依赖；自交多边形提示并提供「⟳ 修正顺序」按钮。

## 6. 正片叠底走「网格 UV 贴页面纹理」
- 填充网格 UV 映射到页面纹理，epaint 得 `页面像素 × 填充色` 真正逐像素相乘。
- 代价：只能与页面相乘，不能与更早标注相乘（需离屏合成）。

## 7. 颜色相乘必须用未预乘通道
- `multiply_color` 用 `to_srgba_unmultiplied()` 取 straight 通道相乘再重建（`Color32` 内部预乘 alpha）。
- 代价：低 alpha 下有 ±5 量化误差。

## 8. 指针门控用 egui 图层，不用矩形枚举
- `ctx.layer_id_at(pos) != 画布层` 即视为指针在 UI 上，不转发画布点击；画布层为 `LayerId::background()`（已验证）。

## 9. 不用 egui 的 `copy_text`，自己调 Win32 剪贴板
- 原因：`eframe` 关 `clipboard` feature 时 `copy_text` 为空实现；开启会引入 Linux `smithay-clipboard`。
- `src/clipboard.rs` 直接调 `OpenClipboard / EmptyClipboard / SetClipboardData`，占用重试 8 次；提供 `get_text()`。
- Windows only。

## 10. 手型光标用内嵌位图，不用系统光标
- `egui::CustomCursorImage` + 内嵌 PNG `assets/hand_open/closed_{32,48}.png`，按 DPI 选尺寸，热点在掌心。
- 图形来自 Tabler Icons `hand-stop`/`hand-grab`，经 `assets/svg_mask.py` 栅格化；改图跑 `python assets/make_cursors.py`。

## 11. 属性条只放控件，不放文字标签
- 只放色块/图标/下拉框 + `.on_hover_text()` 说明；高级项收进 `≡`。
- 代价：可发现性下降，靠悬停提示弥补。

## 12. PDF 自带标注只显示「可见标记」
- 白名单：Square/Circle→框，Highlight/Underline/Strikeout/Squiggly→半透明块，Text/FreeText→文字，其它跳过；有「显示 PDF 自带标注」总开关。
- 代价：Ink 等批注暂不显示。

## 13. 测试要断言「效果」，不是「信号」
- 用 `scripts/selftest.ps1`：build + test + `--selftest` + 外部 `Get-Clipboard` 核对 + 真实截图；写入 README。

## 14. 只做 Windows，直接调 Win32
- 不追求跨平台；系统能力用 `extern "system"` 直调 Win32，零额外依赖。
- 代价：移植需重写 `clipboard.rs` 与光标部分。

## 15. 页面编辑走「内存工作副本 + 手动保存」
- 打开建 `lopdf::Document` 工作副本，页面操作只改副本；pdfium 读系统临时目录镜像，用户文件不动。
- `Ctrl+S` 才写回，首次写回前备份 `<名字>.bak.pdf`；代价：多一份内存文档，页面改动需序列化并重开 pdfium（几十毫秒）。
- 不用 `load_pdf_from_byte_slice`：要求 `'static` 缓冲，只能 `Box::leak` 泄漏内存。

## 16. 自己实现 PDF 加密，而不是用 lopdf
- 按 PDF 32000-1 §7.6.3 自实现 `/O` `/U`/文件密钥/对象密钥，AES-128-CBC（`/V 4 /R 4 /CFM /AESV2`）逐对象加密。
- 加密文件一律写传统 xref 表（xref 流不加密，易被阅读器误解密）。
- 用 pdfium 端到端验收：无密码/错密码打不开，正确密码可打开并渲染。

## 17. 标注旋转存在 Annotation 上、写回时烘焙
- `Annotation.rot` 独立保存，绕未旋转包围盒中心；绘制/写回用 `Shape::rotated(center, rot)` 烘焙进几何。
- 命中/手柄只需把点反旋一次；代价：矩形/椭圆旋转后写回为 `/Polygon`（语义降级）。
- 云线改线型（ADR-18）后不再有此问题。

## 18. 云线改成线型
- 删除 `Shape::Cloud`/`Tool::Cloud`，新增 `LineStyle::Cloud`；矩形/多边形轮廓交给 `cloud_path()` 生成半圆浪。
- 命中、顶点编辑、弧线边、旋转、吸附、写回沿用原几何。
- 代价：写回为普通 `/Square` `/Polygon`，云线外观仅保留在 `.kurisu.json` 侧车。

## 19. 建筑图库的符号存归一化矢量路径，侧车只记 id
- 符号存归一化矢量路径（0..1，y 向上），放置按目标框拉伸并绕中心旋转；侧车只记 `id + 两个角点 + 样式`。
- 改图库会同步改已放置符号（统一改门样式），改语义必须换新 id（`door-v2`）；坐标必须 y 向上。

## 20. 发布版切到 GUI 子系统，但保住命令行用法
- 仅 release 用 GUI 子系统：`#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`；debug 保持 console。
- `--selftest` 用 `AttachConsole(ATTACH_PARENT_PROCESS)` + `SetStdHandle(CONOUT$)` 挂父控制台；panic 追加到 `%TEMP%\kurisupdf-panic.log`。
- debug/release 都必须验 `--selftest`（PE `subsystem`：2=GUI，3=console）；依赖 std 每次写 stdout 重取 `GetStdHandle`。

## 21. 像素吸附改成全分辨率和亚像素，别降采样
- 直接用全分辨率 `PageTex.color` 在窗口内算梯度；找最陡像素后沿梯度剖面取最暗处（细线中心）并抛物线插值亚像素，无色块核心退化 50% 交叉点。
- 顶点容差 12 屏幕像素，标定时画端点圈 + 6× 放大镜；放大镜 uv 需与页面网格一致（y 翻转）并有单测。
- 依赖已渲染位图；文字密集区域用 `Alt` 临时关闭吸附。

## 22. 像素测试用自己写的 CPU 光栅化
- `src/softrender.rs` 用 `Context::tessellate` 的三角形做纯 CPU 光栅化（纹理采样 + 预乘 alpha，2× 超采样后缩小），约 430 行、4 个单测，不开窗、不依赖驱动。
- `ui()` 拆出 `ui_impl(ui)`，测试可直接跑整个界面。
- 代价：与 OpenGL 有细微差异，仅用于断言/核对；真窗口截图保留；全界面一帧约 2~3 秒。

## 23. 打开图纸不做全量预扫；缩放不清纹理
- 尺寸与 PDF 标注懒加载：`ensure_page_dims` / `scan_pdf_annots`，打开只问第一页（20 页密集图打开 1.2s→60ms）。
- 缩放保留旧纹理拉伸显示；首帧宽度按窗口 `first_render_width`；无位图时显示「渲染中…」；加密检查改扫尾部 64KB（`pdfedit::looks_encrypted`）。
- 代价：其余页尺寸先按第一页估、翻页可能跳一下；自带标注翻到才读；缩放中看到拉伸旧图。

## 24. 深度放大用「区域渲染」，而不是整页位图
- 显示坐标系用屏幕页面矩形 `view_rect`，`page_height_px` 从 `page_width_px` 推，任何缩放不变形。
- 深度放大只渲视口：`pdfffi` 用 `GetProcAddress` 取 `FPDF_RenderPageBitmapWithMatrix`；矩阵 `a=sx, d=sy, e=-x*sx, f=-y*sy`（y 向下、原点左上）；整页图只作占位底图；区域与整页请求放同一批次；位图先铺白底。
- 验证 `pdfffi::tests`：整页逐像素 mean 0.00、子区域 0.56；代价：需第二份文档句柄，平移超范围重渲（余量先 8%，见 ADR-40）；`/Rotate` 限制已被 ADR-37 推翻。

## 25. 内存按物理内存自动选档，而不是固定预算
- `mem` 用 `GlobalMemoryStatusEx`：正常单页 16MP/缓存 40MP；低内存（<8GB 总量或可用 <1.2GB）单页 10MP/缓存 16MP；可用 `KURISU_RENDER_MP` / `KURISU_CACHE_MP` 调。
- CPU 位图仅当前页保留 `PageTex.color: Option<Arc<ColorImage>>`，缺时 `color_refill` 补渲；超预算淘汰离当前页最远且不在屏幕的页；区域第二文档空闲 45 批关闭。
- 实测峰值工作集：空窗 133MB、A4 单页 141MB、A1 20 页翻页 248MB、A1 1200% 175MB（基线约 130MB）。

## 26. 区域渲染必须有独立线程，缩放不能清纹理
- `render::RegionRenderer` 独立线程 + 独立 pdfium 文档句柄；`zoom_at` 不清纹理，`region_requested` 按区域+宽度去重；深度放大不再请求整页大图。
- 独立线程只留最新区域请求，空闲 45 批关文档；迟到旧结果只用于显示、不清新请求挂起标记；等图显示「清晰化中…」。
- 兜底：区域失败或 3s 无回音置 `region_unavailable`，`deep_zoom()` 回退整页渲到上限（超时策略见 ADR-36）；测试 `zooming_keeps_the_old_bitmap_as_backdrop`、`deep_zoom_falls_back_when_region_render_is_unavailable`。

## 27. PDFium 不是线程安全的：所有调用走同一把全局锁
- 事故根因：缩略图线程与页面渲染线程并发调 PDFium 致 `pdfium.dll+0x1ae69` 崩溃；`AddVectoredExceptionHandler` + `RtlCaptureStackBackTrace` 写 `%TEMP%\kurisupdf-crash.log`。
- `pdfguard` 全局互斥锁：后台线程 `lock()`，主线程 `try_lock()` 拿不到下一帧重试；`load_page_from_pdf`/书签解析可重试（`Sidebar::tick`）；`is_busy()` 驱动持续重绘。
- 验证 900% + 滚动压力 0/45 崩溃；代价：后台任务排队，深缩放区域图最坏等一次整页渲染。

## 28. 整页渲染分块 + 后台让路
- 整页渲染拆横条 `PdfFfi::render_page_strips`（约 0.6MP/条），条间释放锁并检查新请求提前放弃；测试 `chunked_page_matches_full_render` mean 0.00。
- `pdfguard::urgent` / `background_allowed`：区域线程抢锁前标 urgent，整页/缩略图让路；缩略图看 `note_input` 最近 400ms 不抢锁；主线程 PDFium 调用一律 `try_lock`。
- 效果：区域图 17~35ms（静态）/213~280ms（后台整页时）；代价：大图纸缩略图变慢、分块略多开销。

## 29. 被顶掉的渲染请求要「回传取消」，不能悄悄丢
- 被顶掉批次经 `cancel_reqs` 回传 `RenderResult { cancelled: true, image: None }`，平衡 `busy` 并清在途标记。
- `request_batch` 递增 `req_gen: Arc<AtomicU64>`，渲染线程在横条边界检查到变化即放弃且不回退整页。
- 区分取消与失败：区域收到取消只清标记不置 `region_unavailable`；测试 `cancel_reqs_reports_every_superseded_request`（195 测试，0 警告）。

## 30. 建筑图库接上 UI 与写回：符号是「矢量标注」
- `Shape::Symbol { id, a, b }`；侧车只存 id 与放置框，路径来自图库；`paint_shape` 用 `def.place(a,b,rot)` 逐子路径填/描边，文字走 `place_texts`；旋转不烘焙（避免双重旋转）。
- 写回：闭合+填充子路径→`/Polygon`（带 `/IC`），其余→`/PolyLine`；多子路径写回为单条折线（PDF 限制）；图库文件缺失时跳过并报数。
- 面板 `Ctrl+Shift+Y`/右键「建筑图库…」，默认 48pt，可连续放置，`Esc` 结束；自定义图库 `symbols/*.kurisu-symbol.json` 已支持加载。

## 31. 自己算的 PDF 加密：`/O` 少做了 50 次 MD5
- 根因：R3/R4 的 `/O` 须把 owner 密码 MD5 再迭代 50 次（共 51 次），旧实现共 2 次；用户密码路径自洽掩盖问题。
- 修复补 50 次迭代，保留已知答案测试 `r4_matches_reference_implementation`（对齐 qpdf/pikepdf 的 `/O /U /P /ID[0]`）。

## 32. 按「只画不决策」切 main.rs：绘制层先搬走
- 判据：只读状态/只往 painter 画 → 搬；改交互状态、选择、编辑、命令分发 → 留。
- 搬出 `app_view.rs`(1914)、`app_cmds.rs`(834)、`app_dialogs.rs`(841)、`app_input.rs`(614)、`app_files.rs`(576)、`doc_state.rs`(93)；`main.rs` 12537→7870 行（-37%），204 测试全过。
- 粘合层（`PdfApp`、`ui`、吸附、搜索、属性面板、增删改、测试）留主文件；后续拆分见 ADR-57。

## 33. 缩略图列表按「页数」铺：请求队列一条都不丢
- 根因：`thumb_loop` 的 `try_recv` 丢掉下一页请求；侧栏按已生成纹理而非页数铺，未渲染页缺失错位。
- 队列 `VecDeque` + `next_request` / `drain_queue` / `yield_to_foreground`，让路期间只入队不丢弃；`Sidebar` 用 `page_count` 铺 `0..page_count`，无纹理画页码占位框；`tick()` 锁空时采样前 24 页 `page_aspect`。
- 回归测试 `yielding_never_drops_queued_requests`、`next_request_prefers_the_queue`、`next_request_ends_when_the_channel_closes`；207 测试全过。

## 34. 折线测量的「总长」标签算错了位置
- 根因：`paint_measure_len` 累加 n-1 段中点却除以 n 个点。
- 两点测长不再重复画总长；三点以上总长写折线水平中点、最高点上方 20px，直接取顶点坐标。
- 验证 `docs/img/annot.png`、`docs/img/plan.png`；207 测试与 selftest 全过。

## 35. 图标看着粗糙：不是画得不够细，是放大了
- 根因：`app_icon_tex` 在 48/64 等距时 `min_by_key` 取 48 放大约 17%；`icon.ico` 由 256 降采样生成。
- 改法：挑档位用 `find(|s| *s >= want)`（宁可缩小不放大）；空状态徽记取 64 按 1:1 画；`icon.ico` 手写 ICONDIR，每档塞独立渲染的 PNG。
- 图案保持 Amadeus 字母 A 徽记（DSH kurisu 皮肤）。

## 36. 深度放大「不再重绘」：区域渲染不能被一次超时永久否决
- 根因：一次 3s 超时永久置 `region_unavailable`；等待阈值写死；区域复用比较纹理总宽度而非每页面点像素。
- 改法：`region_stall` 连续 3 次无结果才退回整页；任何结果回车清零，阈值按 `max(3s, 4×往返)`（上限 30s）；换缩放/翻页 `retry_region_after_slow()` 重试，仅硬失败不重试；慢失败每 2s 重试一次。
- 缩放菜单补 800%/1200%，提示注明「区域图」或「已按整页最大分辨率」；排障 `KURISU_REGION_LOG=1` 或 `KURISU_TIMING=1`。

## 37. 区域渲染支持页面自带 `/Rotate`：那个接口其实会转
- 实测 `FPDF_RenderPageBitmapWithMatrix` 自带处理 `/Rotate`，`FPDF_GetPageWidth/Height` 返回旋转后显示尺寸；探针 `KURISU_REGION_ROT=0..3` 证 rot=0 差 0.00。
- 删除 `render_region` 与 `render_page_strips` 的旋转拒绝，直接把显示坐标线性映射，不再叠旋转。
- 测试 `rotated_page_region_matches_rotated_full_render` 只统计有内容像素，整页/分块/子区域 mean 0.00；真机 1200% 清晰。

## 38. 大图纸「一直转圈」：被顶掉的渲染不能当失败
- 根因：渲染被顶掉按失败回报→主线程清在途标记→重发→再次顶掉，形成死循环。
- 改法：取消回报不动主线程在途标记；真失败记 `(page,width)->时刻`，800ms 内不重发。
- 测试 `failed_full_render_backs_off_before_retrying`；215 测试全过；1200% 区域图往返 434~662ms。

## 39. 「首次放大很慢」：整页图渲得太大、且每滚一格重渲
- 根因：整页像素上限远超屏幕（可到 4757px）；每次滚轮缩放清在途并重渲。
- 改法：`page_width_px` 加第三条上限「屏幕 2 倍（下限 1600）」；缩放 250ms 防抖，停手再补整页；区域请求照常发。
- 取舍：不切碎条带（A2 980 宽 1 条 2.7s vs 6 条 4.4s，每块重走内容）；测试 `render_width_is_capped`；215 测试全过。

## 40. 渲染慢的真正大头：每次调用都 `FPDF_LoadPage`
- 根因：密集页 `FPDF_LoadPage` 单次约 417ms，真正光栅化仅几毫秒。
- 改法：`PdfFfi` 每份文档缓存最多 4 个页面句柄 LRU（锁内读写，`Drop` 统一关）；区域视口余量 8%→45%；区域输出宽乘设备像素比 `ppp`。
- 效果：`page_size()` 5 次 2085→≈0ms；区域 1200% 415→15~33ms；首屏 4049→897ms；测试 `page_hands_are_cached_per_document`；215 测试过。

## 41. 四件「再快一点」的尝试：量完只留下两件
- 回退 ① `FPDF_GetPageSizeByIndexF` 不加载页面（端到端无收益）；② 打开先渲视口区域（浅缩放≈整页且多一次加载）；留待「主线程专用文档句柄」重做。
- 保留 ③ 缩略图只预排前 3 页，其余在 `ui.is_rect_visible` 时才排，日志 `TIMING 缩略图 第N页`；④ 首屏后发 `Warm(下一页)`，仅后台 1.2s 无输入且无待渲批次时执行，日志 `TIMING 预热第2页 884ms（OK）`。
- 教训：性能必须交错 A/B 看最小值（同图整页 500~1800ms 波动）；端到端未变不保留。

## 42. 叠在一起怎么选：候选列表 + 图层顺序
- `hit_test_all` 按最上层在前列整叠；单击（按下/松开移动 ≤4 屏幕像素）弹候选列表（序号 + 类型 + 描边色块 + 文字前缀）；`Alt`+点击轮换；画布标 ①②，悬停列表行对应粗框。
- 图层：`LayerMove { Forward, Backward, Front, Back }` + `reorder(&ids, dir)`（多选保相对顺序）+ `can_reorder`；入口属性条「图层」、标注列表（最上层在前）、`Ctrl+]`/`Ctrl+[`（加 `Shift` 顶到底）。
- 候选列表打开时属性条收起，避免浮层互挡。

## 43. 放大镜要真的看得清，十字要对准捕捉点
- 放大镜由 `loupe_renderer`（复用 `RegionRenderer`、独立线程与文档句柄）按 6 倍屏幕像素渲约 8×8pt 小块，请求区域大 30%；旧图 uv 夹取兜底，连续 2s 不用释放文档句柄。
- 实测 8pt 小块 13~18ms；`loupe_cross_offset` 补 `× 0.5`（取图中心为光标与吸附点中点）；单测钉住 2pt×6=12px→6px。

## 44. 面积/长度跟着弧走、文字能带框、字别那么粗
- 面积/长度按 `sample_arc` 采样轮廓计算（与 `shape_area_pt2`/`shape_length_pt` 一致），分段长度标在弧的中点。
- 文字/标签支持底色 `fill` 与 `Style::text_frame` 边框；FreeText 写回 `/C` 底色、`/BS` 边框宽、`/DA` 字号与文字颜色。
- 面积字体改 Arial Bold（`KURISU_HEAVY=black` 恢复 Arial Black）；文字「细体」`Style::text_light` 走 `Dengl.ttf`→`msyhl.ttc`→`fonts/NotoSansSC-Light.otf`；矩形 `Shape::Rect` 4 个角手柄（`set_control_point` 换算 a/b，写回仍 `/Square`）。

## 45. 放大镜更清、别压属性条；符号旋转；引线接边中点；字体可选；长度两种写法
- 放大镜按显示像素 2 倍出图 + mipmap，旧块 uv 夹取；属性条避让在光标八方位选不压且不出界的位置。
- 符号不烘焙旋转（`bakes_rotation()=false`、`rotated()=None`），由 `SymbolDef::place()` 刚性旋转并同规则写回；引线引脚固定在边中点 `label_leader`。
- 字体 `Style::text_font`（默认/细体/宋体/仿宋/黑体/楷体），优先 exe 旁 `fonts/`，再系统 `Dengl/msyhl`、`simsun`、`simfang`、`simhei`、`simkai`；长度 `Style::len_meters`：毫米整数无单位或米一位小数带 `m`。

## 46. 折线的长度标注按建筑制图标准画（GB/T 50001-2017）
- 尺寸界线外 2mm/越 2mm；尺寸线偏移 3mm（ADR-47 改 8mm）；45° 中粗斜线起止符；字高 3.5mm，横向字头朝上/竖向朝左/斜向沿尺寸线；放不下引出线；统一放上方/左侧。
- 数值 mm 取整无单位或 m 一位小数；折线另写「总长 xxx」。
- 参数收在 `dimstd`：`TEXT_MM` / `WITNESS_GAP_MM` / `WITNESS_OVER_MM` / `TICK_MM` / `TEXT_GAP_MM`，新增 `DIM_LINE_GAP_MM = 3.0`（后改 8mm）。

## 47. 分段尺寸标注收尾 + 画图时手柄别抢吸附到的点
- 尺寸线偏移改 8mm（建筑相邻尺寸线 7~10mm）；总长不画图上，选中折线后属性面板「显示长度」右侧显示 `总长 xxxx`。
- 画图形工具生效时手柄不抢点击（`drawing_geom`），要拖手柄切回「选择」；回归测试 `drawing_tool_click_wins_over_vertex_handle`。

## 48. 慢机器（T450）上拖文件/关窗口卡死、放大镜不出：别让 UI 线程等后台
- 根因：UI 线程 `open_pdf`/`load_view_from`/`replace_base` 直接 `pdfguard::lock()`；拖文件仅空画布处理；放大镜/吸附依赖精确宽度整页 CPU 位图；保存退出在 UI 线程重写 PDF；侧栏同步调 PDFium。
- 改法：这些入口 `try_lock`，失败排队 40ms 重试并 `set_urgent(true)`；`dropped_files` 任意状态可开、多文件排队、只收 `.pdf`；侧栏 `set_document(doc, page_count, ctx)` 不调 PDFium，书签/页尺寸懒加载重试（`needs_work()`）。
- 慢机档 `mem::slow_machine()`（2~4 线程/≤9GB/低内存，`KURISU_SLOW=1` 模拟）：条带 0.35MP、区域超时初值 8s、侧栏先排 1 张、预算收紧；放大镜可用区域图，吸附按 ≤4px/texel 精度；保存退出/PNG 导出后台化；`src/diag.rs` 1s 看门狗 4s 无帧写 `%TEMP%\kurisupdf-hang.log`，`--diag` 附带；测试 `opening_defers_instead_of_blocking_the_ui_thread`、`view_reload_defers_instead_of_blocking_the_ui_thread`、`loupe_paints_from_region_texture_without_page_texture`。

## 49. 角度 / 半径 / 坐标测量（12.3）+ 页布局缓存（11.4）
- 新增 `Tool::MeasureAngle/MeasureRadius/MeasureCoord` 与 `Shape::Angle/Radius/Coord`：角度顶点+两边点；半径三点定圆 `circumcenter`（共线拒绝）；坐标以页面左下角为原点随比例尺/单位；写回 PolyLine/Line/FreeText，CSV 覆盖。
- 页布局缓存：`page_tops()` 按 `doc_gen`、`dims_rev`、视图旋转、缩放位缓存 `Rc<Vec<f32>>`，尺寸变更递增修订号。

## 50. 标注清单 CSV（12.2）
- `annotations::annot_list_csv` 纯函数：可见自有标注按页→y 降序→x 升序，输出 `序号,图上编号,页,类型,坐标X,坐标Y,单位,测量值,说明`，UTF-8 BOM，含逗号/引号按 CSV 转义。
- 坐标取标注中心（文字/标签取落点，坐标标注取标注点）按当前比例尺换算；入口文件菜单，工具栏原 CSV 按钮仍导出纯测量表。

## 51. 批量处理（12.5）
- `pdfedit::merge_files(paths)` 用 `load_with_password` 读第一个、`insert_pages_from(..., None)` 追加，加密输入直接报错。
- 四个批量入口在文件菜单，后台线程结果走 `export_rx` 回 toast；批量导出逐页拿 `pdfguard` 锁（文件名 `序号-文件名-页号`）。
- 批量导出图片 / 批量写回标注 / 批量加密在已有打开文档时直接针对当前文件（分别复用单文件导出、写回、加密流程），不再先弹多选目标 PDF 的文件框；只有未打开文档时才走多选批量。
- 批量写回读 `.kurisu.json`（旧 `.scrib.json` 兜底），无侧车/无可见标注跳过计数；批量加密复用 `PwdDialog`（`NewPassword` + `batch`）调 `pdfcrypt::save_encrypted`。

## 52. 图章与签名（12.4）
- `Shape::Stamp { a, b, text }`，面板「图章与签名」；默认 120×44pt，连续盖章；不在 `rotated()` 烘焙（`bakes_rotation=false`），屏幕/写回按角度旋转，BBox 取旋转外接框。
- 写回 `/Subtype /Stamp` + Form XObject 外观流（双线框 + 居中文字），`/Contents` 存章字；图片章走 `Shape::Image` 的 `/Stamp` + Image XObject；不触碰 PDFium 锁。

## 53. 单实例交接与可选文件关联（12.7）
- 单实例互斥体 `Local\KURISUpdf_SingleInstance`（`CreateMutexW` + `ERROR_ALREADY_EXISTS`）；第二实例把绝对路径原子写 `%TEMP%\kurisupdf-inbox\<时间戳>-<pid>.open` 后退出；主实例每 500ms 查目录，有文件才 `request_repaint()`，启动清空目录。
- 文件关联仅设置菜单主动点击时用 `reg.exe` 写 `HKCU\Software\Classes\KURISUpdf.pdf` 默认值/图标/命令并改 `.pdf` 默认值；操作前备份原值到临时文件，取消时恢复/删除；命令构造拆纯函数可测。
- 自动化模式不参与单实例；`KURISU_NO_SINGLE=1` 关闭。

## 54. 整页渲染流式分条上传（11.3）
- `PdfFfi::render_page_strips_streamed(page, width, abort, on_strip)` 每条回调；旧 `render_page_strips` 保留为收集拼接包装。
- `RenderResult` 增加 `progress: Option<RenderProgress>` 与 `streamed: bool`；中间横条走同一 mpsc 通道，`Renderer::poll` 见 `progress` 不扣 `busy`，最终 `streamed=true, image=None`。
- 主线程横条上传到 `streaming_page` 暂存区，`strips_cover` 盖满整页才替换 `page_textures`，被顶掉丢弃暂存区；`pagecache::StripWriter` 边渲边写 `.tmp`（校验 y 连续）写完改名并后台裁目录；当前页保留整页 CPU 像素供吸附/吸管。

## 55. 两版图纸对比 v1（12.1）
- `compare_window` + `CompareState`：A/B 同页后台渲染，固定目标宽 1200px；Split（B 铺底、A `clip_rect` 左侧）、Overlay（A `Color32::from_white_alpha`）、Diff（差异纹理）。
- `diff_images` 纯函数：重叠区通道最大差 >24 标红 `(230,40,40)`，其余按 B 灰度淡化，返回变化像素数；页数/尺寸不同提示。
- 渲染前 `pdfguard::background_allowed` 让路（最多等 6s），开文档与渲染分别拿锁；结果 mpsc 回主线程，请求带 id 丢弃过期结果。

## 56. 自定义快捷键（12.8）
- `src/shortcuts.rs`：`Action`（25 个动作含默认组合键）、`Combo { ctrl, shift, alt, key }`、`ShortcutMap` 存 `Vec<Combo>`（重做默认 Ctrl+Y 与 Ctrl+Shift+Z）。
- `set` 自动移除其它动作相同组合；`load`/`save` 读写 exe 旁 `kurisupdf_keys.conf`（`id = combo / combo`，空不绑定），坏行忽略，先写 `.tmp` 再改名；不写注册表/APPDATA。
- 设置面板「自定义快捷键」捕获按键（Esc 取消、Backspace 清除，捕获时 `handle_keys` 直接返回）；`handle_keys`/`apply_mode_keys` 查 `ShortcutMap::matches`，普通 `+ - 0` 保留习惯行为。

## 57. main.rs 拆分：渲染管线搬到 app_render.rs（11.7 第一批）
- 分批搬 `main.rs` 到 `app_render.rs`(~860)、`app_props.rs`(~750)、`app_ui.rs`(~630)、`dash_tests.rs`(~3300)、`app_canvas.rs`(~600)、`app_session.rs`(~350)、`app_open.rs`(~1000)、`app_init.rs`(~600)、`app_geom.rs`、`console.rs` 等；仅改可见性/导入，逻辑不动，每批 `cargo test` 全过。
- `main.rs` 降至约 1.56k 行，只留 `main()`、`PdfApp` 字段、枚举/常量与声明；296 测试全过。

## 58. 表单填写（AcroForm，12.6）
- 新增 `src/form.rs`（仅 lopdf）：从页面 `/Annots` 的 `/Subtype /Widget` 沿 `/Parent` 建 `FormField`，支持 `/Tx` 文本（多行/密码/最大长度）、`/Btn` 复选/单选（`/AP /N` 开状态名，关为 `Off`）、`/Ch` 下拉/列表（`/Ff` Combo/Edit、`/Opt` 导出/显示值对）；记录只读/必填与 `/Rect`。
- `apply_to_document` 写 `/V`（非 ASCII 用 UTF-16BE + BOM；按钮用 `/Name`）、`/AS`，生成 `/AP /N` Form XObject（文本白底细灰框折行 + Helvetica；复选/单选含 Off 与开状态），`/AcroForm /DR /Font` 补 `Helv`；含非 ASCII 置 `/NeedAppearances true`。
- `src/app_forms.rs` 面板懒加载（首次 `ensure_working_for_forms()` 建 lopdf 副本），修改置 `forms_dirty`，保存/另存/关闭前 `flush_forms_to_working()`，插删重排前先 flush 并作废索引；不碰 PDFium 锁和渲染线程，不增加启动开销，保存才落盘。

## 59. 矩形/椭圆/线段/箭头改为两点点击（交互统一）
- `Tool::Rect/Ellipse/Line/Arrow` 两点单击：首次单击留草稿，移动实时跟随（吸附/Shift 正交），第二次单击成图、选中并切回 `Tool::Select`；重复点起点 <2 屏幕像素忽略，`Esc` 清草稿。
- 兼容拖曳：按下拖动 >4 屏幕像素再松开立即成图；≤4px 抖动松开进入等第二次点击。
- 实现位于 `app_input.rs`：`is_two_click_shape`/`two_point_span` 等；修复 `tool if tool.is_drag()` 吞掉 `Tool::Dimension` 分支；测试 `two_click_shapes_start_then_confirm_on_second_click`，共 303 测试全过。

## 60. 标注规范与交互收尾（尺寸/灰显/方向键/线段尺寸/拖动漂移）
- 尺寸标注统一走 `paint_dim_core`：尺寸线与尺寸界线细实线、起止符 45° 中粗斜线“/”、字高 3.5mm；方向规范化（横向字头朝上/尺寸在上、竖向字头朝左/尺寸在左、斜向沿尺寸线），数字放不下才移到起端外加引出线；`Shape::Dimension` 的 `gap` 法线与屏幕换算修正（正偏移=上方/左侧）并默认 8mm；修掉 `paint_standard_dim` 界线起笔误沿被测段方向的错误。
- 底图灰显勾选后不再只是预览：保存/另存为/写回 PDF 把底图真正写成灰度（`pdfwrite::write_annotations_opts` 先 `graypdf::gray_document`，标注保持原色；保存并退出也生效）；「文件 → 底图转灰度」复用 `write_current_copy` 带上未保存改动与标注。
- 线段 `Shape::Line` 属性条新增「标记尺寸」（复用 `Style.show_measure`），按标准画出长度尺寸；折线/线段共用 `paint_measure_len`。
- 选中标注时方向键按屏幕像素微调（1px，Shift 10px，按视图旋转换算并走撤销；不再滚动视图），打开文件时保留侧车用户标注（只清旧 PDF 自带标注）。
- 拖动漂移：拖动顶点/手柄/旋转/标签时吸附排除自身旧位置；面积文字 `label_off.y` 改回 PDF y 向上取反；中键/手型平移先更新偏移再换算指针并清吸附提示/请求重绘；`paint_quad` 旋转 90/270 时用未旋转宽高修页面底图与标注错位。

## 61. 拖文件进窗口改走原生 WM_DROPFILES
- 关掉 winit 的 OLE 拖放（`with_drag_and_drop(false)`）：它在拖曳悬停期间让 egui 持续要求重绘（`raw.hovered_files` 非空），在复杂图纸/低配机上像死机。
- 窗口过程接管 `WM_DROPFILES`：`DragQueryFileW` 只把路径放进全局队列并 `request_repaint`，立刻返回，绝不在窗口过程里打开/解析文件；`titlebar::take_dropped_files()` 由主线程更新时取走，过滤 `.pdf` 后沿用待打开队列（多文件排队、等 PDFium 锁重试）。
- 实测拖动文件悬停/松手不再卡住，中文路径与多标签打开正常；非 Windows 仍走 egui `dropped_files`。

## 62. 底图转灰度修真实 PDF：先解压缩再解析 + 递归 Form + JPEG
- 根因 1：`lopdf::Stream::decode_content()` 只解析裸 `content`，不会先解 `/Filter`；真实 PDF 的内容流几乎都是 FlateDecode，旧代码把压缩字节当内容流解析失败后静默跳过（报告 0 处颜色）。改为 `decompressed_content()` 后再 `Content::decode()`，`count_color_ops` 同步修。
- 根因 2：`gray_resources` 处理 Form 前先 `done.insert(id)`，随后 `gray_content_stream` 又检查 `done.insert` 直接 return，Form 内容全部没转；改为由 `gray_content_stream` 自己记账。
- 根因 3：DCTDecode（JPEG）位图原来全部跳过；`image` 启用 `jpeg`，解码后 `to_luma8()` 重编码为单通道灰度 JPEG（保持 `/DCTDecode` + `/ColorSpace /DeviceGray`）。
- 实测 2.1MB 真实幕墙图纸：33 处颜色算子、114 张 JPEG 转灰，渲染页面彩色像素 30%→0；新增 `compressed_form_colors_are_grayed` 回归测试。
- 另修：改内容流后要用 `set_plain_content` 清掉旧 `/Filter` 再压，否则原 FlateDecode 流写进明文内容会读不出来；位图同样先清单 Filter 再压。

## 63. 打开失败在欢迎页显示为底部黑底提示
- 之前 `self.status` 直接画在欢迎语下方，和“点击任意位置打开 PDF”重叠成乱码感；改成在欢迎页底部画黑底 alpha 215 圆角矩形 + 白字（仅 status 非“就绪”前缀时）。

## 64. 拖入打开首屏提速：先交渲染再扫标注
- 根因：`open_pdf` 旧顺序为「扫 PDF 自带标注 → 提交首屏渲染」，两者串行。`read_annot_info` 用 lopdf 把整份 PDF 再解一遍（200 页带标注 212ms，40 页 32ms），且都在 UI 线程，拖入大图纸时首屏要等「标注扫描 + 整页渲染」。
- 改动：先 `request_render()` 把首屏交给后台渲染线程，再 `scan_page_annots(&doc,0)`；两者并行，首屏 ≈ max(渲染, 标注扫描) 而非两者之和。实测 200 页带标注文件首屏 388ms→268ms；无标注图纸本就即时返回，不受影响。

## 65. R-4 重构：低风险单点项 + 视口裁剪

- R4-4：`push_undo` 的快照连同结构哈希一起存（`UndoSnap { state, hash }`），与栈顶比对时不再重算一次 `structural_hash`。
- R4-5：删掉 3 处各只出现一次的过期实现：`geometry::has_self_intersection`、`AnnotStore::load_from_pdf`、`LineStyle::supports_cloud`（原清单里的 `autosave_tick_legacy` 上游已不存在）。
- R4-6：bin 不再重复 `mod icons/icons_data/theme`，改 `pub(crate) use kurisupdf::{icons, theme}`，去掉重复编译与重复跑的 7 个测试（测试数 321→315）。
- R4-7：`img_tex` 改为 `HashMap<String, HashMap<bool, TextureHandle>>`，按 `&str` 查、不再每帧 clone；新增 `icons::on_hover_text_lazy`，侧栏/标签页 hover 文案延迟到实际悬停时才 `format!`。
- R4-9：`app_paint` 每帧路径的 3 处 `sample_arc` 改为 `for_each_arc_pt`（无分配）。
- R4-10：CSV 导出抽出 `measure_value`，面积/长度各只算一次。
- R4-12：`draw_annotations` 增加保守视口裁剪——`annotation_hull` 取控制点 + 弧控制点（`Shape::arc_ctrl`）包围盒，`annotation_visible` 依次套用标注旋转与视图旋转后与视口求交，外扩 64px 余量；选中/多选标注永不裁；未改几何、未改渲染。
- 未做（记在 `docs/refactor-r4-remaining.md`）：R4-2+R4-11（页面坐标 mesh 缓存，风险高，需真机比对 AA/羽化）、R4-3（拆 `handle_annotation_input` 752 行）。
- 另注：原清单标「已完成」的 R4-1（`user_hash` 改修订号）在本仓库代码里并不存在（`user_hash` 仍是每帧 FNV 全量计算），本轮未在范围内。

## 66. R4-3：拆 `handle_annotation_input`

- 原先 `src/app_input.rs` 的 `handle_annotation_input` 约 750 行，按下分支里的取色与编辑手柄链（0 测量文字 / 0.5 旋转 / 1 顶点 / 2 边中点 / 3 弧高 / 4 边线）全部内联。
- 改为 `try_pressed_handles` 总入口 + `try_pick_color` / `try_label_drag` / `try_rotate_handle` / `try_vertex_handle` / `try_edge_midpoint_handle` / `try_arc_handle` / `try_edge_line_handle`，优先级与早退保持原顺序；其余交互逻辑未动。
- 验证：`cargo test` 全绿（lib 175 + bin 131，9 ignored）。

## 67. R4-1：`user_hash()` 改修订号缓存

- `AnnotStore` 新增 `#[serde(skip)] rev: u64` 与 `#[serde(skip)] user_hash_cache: Cell<Option<(u64, u64)>>`；`user_hash()` 命中缓存时直接返回，不再每帧 FNV 全量重算（释放构建生效）。
- `touch()` 推进修订号并清缓存；`get_mut`（含 `selected_mut`）、`add`、`delete_selected`、`clear_user`、`reorder`、`undo`/`redo` 自动调用；直接改字段的比例尺/单位/自动编号（`app_cmds`/`app_dialogs`/`app_ui`/`app_init`/`app_open`/`demo`）、`remap_annot_pages`、显隐锁定切换补显式 `touch()`。
- 调试构建在修订号未变时仍重算一次并 `debug_assert_eq!`，若漏掉 `touch()` 立刻报错（守卫）。哈希覆算公式未改，`saved_hash` 口径不变。
- 验证：新增 `user_hash_tracks_edits_undo_and_redo`、`user_hash_ignores_pdf_annotations_without_touch`；`cargo test` 全绿（lib 177 + bin 131，9 ignored）。

## 68. R4-2 + R4-11：页面局部坐标矢量网格缓存

- 新增 `src/app_mesh_cache.rs`：`AnnotStore` 标注靠 `cache_id` 进 `PdfApp::mesh_cache`（`RefCell<ShapeMeshCache>`）；在「页面局部像素坐标」（未叠视图旋转、未叠平移、已乘缩放、原点在页面左上角）里用 egui `Tessellator` 预先三角化一次（保留羽化 AA），每帧只做视图 90° 旋转 + 平移写回顶点，`painter.add(Shape::mesh)`，不再每帧 lyon 三角化或重走描边三角化。
- 覆盖：Rect、Ellipse、Line、Arrow、Polyline、Polygon（含云线/弧边）、Freehand、TextMark、MeasureArea（质心与 pt² 面积一并缓存，文字每帧按比例尺重算）。
- 失效：缓存项比对 page/页尺寸/缩放/像素密度/羽化参数/烘焙后形状/样式，变了才重建；删除标注在 `draw_annotations` 清理；平移与标准 90° 视图旋转不重建。
- 取舍：文字/标签/图章/尺寸/角度/半径/坐标/符号/图片/正片叠底填充仍走原路径；缓存的三角化关闭了像素网格对齐（`round_line_segments_to_pixels=false`、`round_rects_to_pixels=false`，否则结果依赖绝对屏幕坐标、平移会跳），保留羽化；视觉差异需真机确认。
- 验证：新增 `mesh_cache_reuses_geometry_and_tracks_view_rotation`（0/90/180/270° 顶点与 `pdf_to_screen` 对齐、只建 1 次、改缩放/样式重建）、`mesh_cache_only_covers_vector_only_shapes`、`offscreen_cached_annotation_really_paints`（CPU 离屏渲染确实画出填充、多帧只建 1 次）；`cargo test` 全绿（lib 177 + bin 134，9 ignored）。

## 69. 打开文件按图幅自动规范化标注/符号大小（只做一次）

- 打开 PDF（含侧车恢复）后调用 `PdfApp::auto_size_annotations_to_sheet`：按第一页/各页图幅用 `SymbolDef::gb_text_mm_for_page`（A4/A3=3.5mm，A2/A1=5mm，A0=7mm，超 A0 等比放大）把 Text/Label 的 `style.font_size` 设为推荐字高换算点数；带国标规则的图库符号按 `auto_size_box` 重设放置框（锁定尺寸的符号不动）；`default_style.font_size` 同步。
- 尺寸/测量类文字改用 `PdfApp::sheet_text_mm(page)`/`sheet_text_px(page)`（`sheet_text_mm` 回退 `dimstd::TEXT_MM`），随图幅变化。
- 只在首次打开规范化：`AnnotStore.auto_sized`（`#[serde(default)]`，随 `.kurisu.json` 持久化）置位后跳过，保留用户手动调整的大小；旧项目文件缺字段时会补做一次。

## 70. 填充窗格、节点命令浮条、面积命令按钮

- 属性面板填充不再有 `■/□` 开关按钮：和边框一样的色块窗格（`compact_color_button` 新增 `empty`/`clearable` 参数，返回 `ColorPick::{None,Changed,Cleared}`）；未填充时画斜线空态，弹窗内「无填充」清除。
- 折线/多边形的节点操作（插点/删点/成弧|直线/重排）移出主属性面板：`PdfApp::node_bar_window` 在选中顶点/边后用 `egui::Area` 浮在最近节点（或边中点）旁；`props_body` 不再画节点行。
- 显示面积/长度复选框改为底栏命令按钮（艺术字斜体「A」，与保存/锁定/删除同一行，仅折线/多边形）；画布面积文字去掉“面积”前缀（`area_text` 输出 `12.34 sqm`）。
- `props_panel_height` 去掉 `is_poly` 的 +30 节点行高度（签名改为 `(has_text_row, extra_line)`）；测试同步更新并在 `node_commands_float_near_node_and_panel_has_no_node_row` / `offscreen_node_bar_floats_near_node` 验证浮条位置与绘制。

## 71. 折线长度：L 前缀 + 各段尺寸线同一侧

- 折线/测长/线段「标记尺寸」的长度数值加 `L` 前缀（`L 78` / `L 12.5m`，与半径 `R=` 一致）；折线底栏命令按钮长度用「L」、面积用「A」。
- 折线各段尺寸线改为沿**绘图行进方向左侧法线**偏移（不再把方向规范化成“向右/向上”再取法线）：整条折线所有分段在同一侧（同一 offset 方向），不会因横竖规范化在图形内外跳；数字取向仍由 `paint_dim_core` 统一（横平竖直）。
- 回归测试 `polyline_len_uses_L_and_same_offset_side`：断言每段标签 `L ` 前缀且在行进方向左侧；`line_show_measure_draws_dimension_value` 改断言 `L 71`。
- 顺带把 flaky 的 `pdfguard::tests::lock_is_exclusive` 改为释放后短时重试再判定（并行测试瞬时抢锁导致偶发失败）。

## 72. v0.1.28：标注交互细节与真·正片叠底

- 折线/长度尺寸标注：去掉 `L ` 前缀、尺寸线统一放在偏移较长一侧、属性面板加尺寸线偏移滑竿（默认 10mm，按 GB/T 50001 限制 10–50mm）；长度尺寸线按图幅字高决定线宽，不再受标注线宽影响。
- 图层面板改为底栏图标弹出菜单；属性面板说明/数字/滑竿三列对齐，滑竿最多约 80px，不再随底栏按钮无限拉长；含填充与不透明度真正作用于面积显示与文字。
- 属性面板总长改为悬停时在光标旁显示 3 秒；新建空白 PDF 支持 A0–A4 与纵/横向；箭头/折线支持起点/终点形状（无/圆点/箭头/方块）；「叠加」「填充规则」与端点形状改为底栏图标菜单。
- 正片叠底：真实窗口用 OpenGL `DST_COLOR` 混合直接作用于帧缓冲，页面内容与下层标注一起相乘；无 GL 的离屏渲染仍用页面纹理采样兜底。PDF 写回闭合图形填充 `/IC`、外观流 `B`/`B*`、`/ca` 填充透明度与 `/BM /Multiply`，重开可恢复。
