# 测试与自验收

## 交活前的两条命令

```bash
cargo test
powershell -ExecutionPolicy Bypass -File scripts/selftest.ps1   # exit 0 才算过
```

自验收脚本做四件事，缺一不可：

1. `cargo build` + `cargo test`
2. `kurisupdf.exe --selftest` —— 跑**系统边界**功能（剪贴板写入、默认样式文件写→读→解析），输出 `SELFTEST PASS/FAIL`
3. **用 PowerShell `Get-Clipboard` 独立读剪贴板**，核对程序真的写进去了
4. 启动真实 GUI 并截图（`KURISU_SNAPSHOT`），检查文件大小，防止「窗口空白也算跑起来」

> 屏幕锁定或剪贴板被别的程序独占时，Windows 不允许访问剪贴板（连 `Set-Clipboard` 都失败）。第 2/3 步标「跳过」而非失败——解锁后再跑一次才是真的核对过。

## 三条铁律与系统边界

1. **断言用户看得见的效果，不断言内部信号**：如直接读**系统剪贴板**内容，而非只验证发出了 `CopyText` 命令
2. **构建配置必须与发布一致**：`eframe` 用了 `default-features = false`；不开 `clipboard` feature 时 `copy_text` 是**静默空操作**，单测覆盖不到，只能真跑一次
3. **读回状态要换通道**：剪贴板→PowerShell；渲染→截图 + 像素统计；光标→平台输出 + `GetCursorInfo`；绝不用被测代码自己的读取函数证明写成功

| 碰什么 | 怎么做到无害 |
|---|---|
| **窗口** | 截图/压测模式把窗口放到屏幕外 `(-30000,-30000)` + `with_active(false)` 不抢焦点，存完立刻退出；20s 看门狗兜底。界面像素断言走 `softrender` CPU 光栅化，**不开窗口** |
| **剪贴板** | 两个复制测试先存用户原内容 → 跑 → 原样写回（写回在断言之前，失败也不会留下 "SENTINEL"）；用 `CLIP_LOCK` 串行。`selftest.ps1` 同样先存后还 |
| **文件** | 只写 `target/`、系统临时目录（`%TEMP%\kurisupdf_selftest.conf`、临时 PDF 镜像）和测试自己的临时目录；不写注册表、`%APPDATA%` |

历史教训：复制测试原来先写 `SENTINEL` 再读"原内容"，跑完剪贴板只剩 `SENTINEL`；现在先读后写。

## 低配/慢机兼容性（T450 一类）

1. **快机模拟慢机**：`set KURISU_SLOW=1` 启动（内存预算按低配档、区域超时放宽、缩略图只排 1 张），再叠 `KURISU_RENDER_MP=6`、`KURISU_CACHE_MP=12`
2. **压着后台任务操作**：打开大图纸后趁「渲染中/清晰化中」拖入另一个 PDF、缩放、画尺寸标注（看放大镜）、点关闭；窗口应始终能重绘，不出现"未响应"
3. **卡住看日志**：真机卡住等 5 秒，`%TEMP%\kurisupdf-hang.log` 记录卡在哪个阶段、PDFium 锁被占多久、显卡驱动版本；设置面板「导出诊断报告」/ `--diag` 也会带上

对应回归测试：`opening_defers_instead_of_blocking_the_ui_thread`、`view_reload_defers_instead_of_blocking_the_ui_thread`、`loupe_paints_from_region_texture_without_page_texture`。

## 测试清单（314 个）

### lib（173 个）

| 模块 | 覆盖 |
|---|---|
| `annotations`（32+4+6+5+2） | 弧线往返/采样、包围盒、删除、自交、边手柄、命中（折线按边距、多边形内部+边）、插点、多点编辑、标签控制点、轮廓不重复首尾、PDF 注解分类、文字框；符号包围盒/serde/命中/随框旋转；旋转往返与命中/`rot` 序列化；面积 `面积 x sqm` 换算与小面积小数、高亮/删除线包围盒/命中/可旋转/序列化；等比例缩放 |
| `form` / `pdfedit` / `layout` / `geometry`（4/13/8/7） | AcroForm 提取、写回 `/V`/`/AS`/`/AP`、非 ASCII UTF-16 + `/NeedAppearances`、失效字段报错；插入/删除/跨文档拷贝/指定页/旋转累加/重排/落盘往返/提取/拆分/继承属性/加密要密码；页面堆叠/总高/可见页/滚动定位；凸凹三角化/面积守恒/自交双填充规则/退化输入 |
| `symbols` / `softrender` / `snap`（6/4/7） | 归一化路径放置、旋转 180°/90°、文字位置字号、去重/检索/分类、内置门、`*.kurisu-symbol.json` 加载与序列化往返；CPU 光栅化填充/裁剪/文字/纹理 uv；细线中心(3px 取最暗)、亚像素 50% 交叉、白纸 None、搜索半径、45° 斜线、退化小图不 panic |
| `pdfcrypt` / `pdfwrite` / `render` / `icons` / `theme`（6/4/1/3+1/2） | AES-128-CBC 往返、RC4 已知向量、对象密钥、无明文、**R4 已知答案（/O /U 对齐 qpdf）**、两把密码；5 种形状写回读回与 pdfium 重开注解数、旋转矩形多边形、QuadPoints；被顶掉请求批量回传取消结果保证 busy 平衡；63 图标三角化不越界、相对命令/圆弧、缺失不 panic、工具栏图标名存在；对比度、两套主色色相落在栗色区间（10°–40°） |

### bin（135 个）

> 定位：`main.rs` 的 `#[cfg(test)] mod dash_tests`（历史名，实为交互/渲染回归集）。

| 分组（数量） | 覆盖 |
|---|---|
| 虚线/填充/两点工具/交互/指针门控（9/4/1/7/2） | 段数预算、零长段、旧算法死循环回归、百万像素单段、整页图元上限；颜色不二次预乘、乘白恒等、UV 映射；两点工具草稿/预览/确定并切回选择；画矩形生成标注、样式落到标注、拖动跟手、手型不画图、光标映射、面板不压图形/不越界/给拾色器留空；画布不被误判浮层 |
| 光标/剪贴板/图标/主题/工具栏/表单/页面编辑/加密（2/2/3/2/1/2/11/5） | 平台光标请求与位图尺寸热点合法、按下松开不同；松开自动复制（读真实剪贴板）、Ctrl+C；63 图标三角化；对比度与色相；工具栏图标名存在；AcroForm 懒加载→改值→flush 写回副本→保存落盘往返（含 `.bak.pdf` 与 pdfium 校验）、字段命中含跨页；插页/删页拒绝删最后一页、跨文档深拷贝、只插指定页、旋转累加、重排、真实落盘往返、提取、拆分 2/2/1、继承属性、加密要密码；AES/RC4/对象密钥/无明文/错密码、pdfium 能打开我们加密的文件 |
| 比例尺/空状态/应用图标/关窗口/云线与快捷键/并发/内存/图库（1/1/1/1/4/1/3/1） | 比例尺方式推断与 1:100 同步；`empty_click_opens` 与三帧 egui；icon.png 256×256 四角透明/渐变/白色 A、icon.ico 多尺寸；`needs_close_confirm` 真值表 + `any_unsaved()`；KEYMAP 分组非空/功能名唯一/关键绑定正确/旋转无快捷键；云线为线型可存盘、矩形仍按矩形命中；G/H/F 切换且 Ctrl 组合不抢；PDFium 锁互斥；内存读取/缓存>单页/环境变量覆盖；选符号生成 `Shape::Symbol`、连续放、取消不落位 |
| 区域渲染/打开缩放（4/11） | 分块拼整页与整页逐像素一致（含 y 翻转反向验证）、夹取/覆盖；缩放不清位图、区域不可用退回整页、非当前页 CPU 位图省掉后补一次、连续模式翻页不超预算且不删当前页、深度放大视口换算≈屏幕像素（含旋转 90°）、网格铺满页面不变形、深度放大宽度封顶 8000px（A1 400% 到位、32× 不涨）、缩放不闪白屏、首帧按需要宽度（页面≈窗口一次到位、深放大先一屏 ≥900）、`looks_encrypted` 只扫尾部（20 万字节 0ms）、"渲染中"只画可见区域且小页面不画、PDF 自带标注不算未保存 |
| 离屏/属性面板/标定吸附/制图标准/旋转/交互细节/内存编辑/页码/标签/页旋转/其它（2/2/4/10/7/5/2/2/1/3/6） | 折线属性面板比矩形多一行且颜色数够、整界面离屏渲染工具栏浅栗色；高度估算随行数（折线多 30px）、两帧端到端出现「节点/插点/删点/成弧」且不超估算；尺寸端点吸住（容差 12 屏幕像素，吸 a/b 不吸偏移 gap 的尺寸线）、标定两端点各画圈、放大镜 uv 与网格一致、十字偏移按屏幕坐标；面积/尺寸数字写法、选字按行合并、高亮可选中/可拖动、写回标准注解 pdfium 读回；旋转 90° 写回矩形变多边形；文字工具落点开编辑框、键盘输入进编辑框后点画布提交、标签锚点可拖文字框不动、Shift 角点等比缩放；页面编辑后原文件字节不变、保存才落盘并生成 `.bak.pdf`、插页后 pdfium 立刻渲染；`1-3,5` 解析（去重/全角逗号/越界倒序报错）、拖动换页序标注页码置换；切换标签整体换出换入、关闭落相邻标签；页内旋转往返、四角度 pdf↔屏幕往返、旋转后宽高互换与适合页面；云线路径凸出方向与平滑度、标签引脚、正片叠底配色数学 |

符号库（接口预留）：见 `symbols::tests`（lib 侧 6 个），UI 与写回接入后补端到端用例。

## 调试与压测开关

| 环境变量 | 作用 |
|---|---|
| `PDFIUM_LIB_PATH` | 指定 pdfium.dll 路径（优先于目录查找） |
| `KURISU_CONTINUOUS=1` | 以连续模式启动 |
| `KURISU_BENCH=1` / `KURISU_BENCH_N=<n>` | 压测：自动放标注，跑 60 帧后打印 `avg_ms/max_ms` 并退出（窗口挪到屏幕外）；放多少个点线标注（默认 20） |
| `KURISU_NO_SEED=1` / `KURISU_BENCH_SELECT=1` / `KURISU_BENCH_EDIT=1` / `KURISU_BENCH_LIST=1` | 只压 GUI 不塞示例标注 / 选中一个正片叠底矩形 / 打开文字编辑窗 / 打开右侧标注列表面板 |
| `KURISU_BENCH_LIGHT=1` / `KURISU_BENCH_DARK=1` | 以浅栗色（默认）/ 深栗色主题启动 |
| `KURISU_WIN=900x600` | 指定启动窗口尺寸（验证窄窗口工具栏折行） |
| `KURISU_ICON_SHEET=1` / `KURISU_MENU_PREVIEW=1` | 打开「图标总览」窗口逐个预览 / 把画布右键菜单单独显示成窗口 |
| `KURISU_SHOW_SETTINGS=1` | 启动时打开设置面板 |
| `KURISU_BENCH_ROTATE=90` | 启动时视图旋转到指定角度（0/90/180/270） |
| `KURISU_BENCH_TOOL=hand\|text\|其它` | 指定启动工具（`hand`/`text`，其它值落到「选择」；验证光标） |
| `KURISU_SNAPSHOT=<png>` | 第 20 帧截图并保存，**存完立刻退出**；窗口默认屏幕外、不抢焦点（`ctx.request_screenshot`，不读 framebuffer） |
| `KURISU_SNAPSHOT_ONSCREEN=1` | 让截图窗口留在屏幕上 |
| `KURISU_NO_THUMBS=1` | 不生成侧栏缩略图（二分并发崩） |
| `KURISU_DRAG_DEMO=1` / `KURISU_CAPTURE_DEMO=1` / `KURISU_SYMBOLS=1` | 假装从图库拖符号（配 `KURISU_CURSOR`）/ 画矩形+对角线并打开「存进图库」弹窗 / 启动打开建筑图库面板 |
| `KURISU_SEARCH=<词>` / `KURISU_SEARCH2=<词>` | 打开就搜这个词（配 `KURISU_TIMING` 看首次抽取 vs 二次命中）/ 第一次搜完再接一个词（验证文本层已缓存） |
| `KURISU_NO_RESTORE=1` | 不恢复上次会话（核对空启动） |
| `KURISU_SCALE_DEMO=1` | 插图章图并把「按参考点缩放」点到第二步（配 `KURISU_CURSOR` 看橡皮线/预览框） |
| `KURISU_IMAGE_DEMO=<png>` | 把图片按正片叠底插进当前页 |
| `KURISU_FAIL_PAGE=<页>` | 让该页（从 0 数）固定"渲染失败"，核对「这一页渲不出来 / 点一下重试」；命中磁盘缓存也照样失败 |
| `KURISU_NO_REGION=1` / `KURISU_NO_REGION_CACHE=1` | 完全不走区域渲染 / 关掉区域图缓存（与默认做 A/B） |
| `KURISU_REGION_LOG=1` | 打印区域请求/命中缓存日志，以及每次超时/失败/请求和整页渲染重试退避 |
| `KURISU_PAN_DEMO=1` | 第 30 帧平移 500px、第 45 帧移回来 |
| `KURISU_SNAPSHOT_FRAME=<n>` | 第 n 帧再截图（默认 20） |
| `KURISU_ZOOM=<倍数>` | 打开后直接设该缩放（等视口就绪生效，对准页面中心） |
| `KURISU_REGION_DUMP=1` / `KURISU_LOUPE_DUMP=1` | 区域渲染位图 / 放大镜高清图存到 `%TEMP%\kurisu_region_dump.png` / `%TEMP%\kurisu_loupe_dump.png` |
| `KURISU_SNAPSHOT_TIMEOUT=<秒>` | 截图模式看门狗，默认 20s，超时强制退出 |
| `KURISU_CALIB_DEMO=1` | 加尺寸标注并切到标定工具（核对端点标记 + 放大镜） |
| `KURISU_CURSOR=x,y` | 假光标位置（截图无真鼠标时用） |
| `KURISU_PICK_DEMO=1` | 两个叠放矩形 + 已弹出的候选列表 |
| `KURISU_HEAVY=black` | 面积标注用 Arial Black（默认 Arial Bold，小字号更清楚） |
| `KURISU_SLOW=1` | 强制慢机档（低配预算/更宽容区域超时/缩略图先只排 1 张；`0` 强制关闭） |
| `KURISU_DIAG=1` | 启动时打印硬件档位；卡顿日志仍写 `%TEMP%\kurisupdf-hang.log` |
| `KURISU_NO_LOUPE=1` / `KURISU_LOUPE_DEBUG=1` | 关掉标定时的放大镜 / 每帧打印放大镜 raw/target/uv |
| `KURISU_ZOOM_SEQ=4,8,12` / `KURISU_ZOOM_SEQ_DELAY=<帧>` | 逐级放大（每级 40 帧），验证放大后是否重新渲染区域图；第一次前等待帧数（默认 40） |
| `KURISU_DEMO=legend\|plan\|symbols` | 铺演示标注/符号，用来出 README 示意图（见 `src/demo.rs`） |
| `--selftest` | 不开窗口，跑系统边界自检，退出码 0/1 |

示例：

```bash
KURISU_BENCH=1 KURISU_BENCH_N=60 cargo run -- 图纸.pdf
KURISU_BENCH=1 KURISU_NO_SEED=1 KURISU_SNAPSHOT=out.png cargo run -- 图纸.pdf
```

## 视觉回归怎么做

**先离屏，再考虑真窗口**：① 纯逻辑/布局用纯函数 + 单测（`place_panel`、`cloud_pts`、`props_panel_height`）；② 像素用 `src/softrender.rs` CPU 光栅化——`ctx.run_ui(RawInput, ...)` 跑几帧，把 `FullOutput` 三角化后用 CPU 画图，**不开窗口、不碰显卡驱动**；③ 真窗口截图（最后手段，只用于窗口/GPU 相关如标题栏配色、自定义光标）用 `KURISU_SNAPSHOT=<png>`，窗口放屏幕外、`with_active(false)`、存完退出（20s 看门狗）。

```rust
let ctx = egui::Context::default();
let mut tex = softrender::Textures::new();
for _ in 0..3 {                                // 3 帧：字体图集/主题/面板位置稳定
    let mut out = ctx.run_ui(raw.clone(), |ui| app.ui_impl(ui));
    let canvas = softrender::render(&ctx, &out, &mut tex, 2);  // 2× 超采样
    out.textures_delta.clear();
}
```

留图：`KURISU_KITTEST_OUT=1 cargo test offscreen`，图片在 `target/offscreen/`。

不用 `egui_kittest`：它靠 wgpu 离屏渲染，在 Quadro P1000 + 2021 驱动上创建设备直接 `STATUS_ACCESS_VIOLATION`（dx12/vulkan/gl 一样）；Docker 也不行（Win10 家庭版不支持 Windows 容器，Linux 容器跑不了 Win32 且无桌面/合成器）。用 Python/PIL 对**具体区域**做统计断言（如正片叠底 vs 覆盖的中位数亮度、属性条矩形不与选中包围盒相交、折线面板比矩形多一行比较"内容最低行"）。

## 加测试的约定

- 几何/布局/样式 → `lib` 的 `#[cfg(test)] mod tests`，只依赖数据
- 交互流程 → 用 `test_app()` 构造 `PdfApp`（不需窗口和 pdfium），直接调 `handle_annotation_input` / `handle_text_select`
- 真实 egui 语义（图层、光标、命令）→ `ctx.run_ui(RawInput, |_| ...)` 跑一帧读 `FullOutput`
- 涉及系统资源（剪贴板）→ 加互斥锁串行，结束时**恢复用户原内容**
