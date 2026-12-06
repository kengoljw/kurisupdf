# 架构

## 一张图

```
                 ┌──────────────── main.rs: PdfApp (eframe::App) ───────────────┐
                 │                                                             │
  winit 事件 ──► │  ui()                                                       │
                 │   ├─ collect_render()      取回后台渲染好的页面位图 → 纹理   │
                 │   ├─ toolbar()             自适应折行的图标工具栏            │
                 │   ├─ settings_window()     比例/单位/显示项/界面缩放        │
                 │   ├─ viewer()              ← 画布主体（下面展开）            │
                 │   ├─ handle_search_keys()  Enter / Shift+Enter 跳命中         │
                 │   ├─ props_window()        选中图形后的迷你属性条             │
                 │   ├─ text_editor_window()  文字编辑弹窗                      │
                 │   ├─ apply_cursor()        帧末统一设置光标（避免被覆盖）     │
                 │   └─ be_snapshot()         调试截图（环境变量开启）           │
                 └─────────────────────────────────────────────────────────────┘
                                              │
                        ┌─────────────────────┴──────────────────────┐
                        ▼                                            ▼
              lib: annotations / geometry                     render.rs（独立线程）
              纯数据 + 纯函数，可单测                          pdfium 渲染 → ColorImage
```

## 模块职责

| 模块 | 属于 | 职责 | 不做什么 |
|---|---|---|---|
| `main.rs` | bin | UI 状态 + 事件循环 + 命令分发 | 不实现几何算法，不直接调 pdfium 渲染，**不往 painter 上画** |
| `app_view.rs` | bin | 绘制层：标注、画布、缩略图区、工具栏、标题栏、标签条 | **不改交互状态**（只读 `PdfApp`，只画） |
| `doc_state.rs` | bin | 单文档状态容器（标签切换整体换出/换入） | 不含任何逻辑 |
| `app_input.rs` | bin | 标注交互状态机（按下/拖动/松开/双击） | 不画图、不发命令 |
| `app_cmds.rs` | bin | 快捷键、命令分发、右键菜单 | 不直接改几何 |
| `app_dialogs.rs` | bin | 设置/帮助/密码/页码范围/图库等对话框 | 不碰渲染线程 |
| `app_files.rs` | bin | 保存/另存/加密/导出/提取/拆分 | **绝不直接写原文件** |
| `annotations.rs` | lib | 标注数据模型、样式、命中检测、手柄语义、样式序列化 | 不画 UI、不做坐标换算 |
| `geometry.rs` | lib | 多边形填充（lyon）、耳切三角化、自交检测、颜色相乘 | 不持有标注 |
| `layout.rs` | lib | 连续模式的页面堆叠/可见性/滚动定位（**纯函数**） | 不接触渲染 |
| `render.rs` | lib | 后台渲染线程，批量请求，最新批次语义 | 不碰 UI 线程状态 |
| `snap.rs` | lib | 全分辨率亚像素吸附（梯度 + 线心 + 抛物线插值） | 不做坐标换算 |
| `softrender.rs` | lib | **测试用** CPU 光栅化：egui 三角化结果 → PNG，不开窗口 | 不进界面，不参与发布路径 |
| `textsel.rs` | lib | 页面字符边界提取与选择区间 | 不画高亮（由 main 画） |
| `search.rs` | lib | 全文搜索、命中矩形 | — |
| `sidebar.rs` | lib | 缩略图列表 + 书签树 | — |
| `clipboard.rs` | bin | Win32 剪贴板读写 | — |
| `fonts.rs` | bin | 加载 `fonts/` 或系统中文/等宽字体 | — |
| `icons.rs` | lib | SVG 路径解析 → lyon 描边 → 可着色矢量图标 | 不做布局 |
| `icons_data.rs` | lib | 图标路径数据（`assets/gen_icons.py` 生成，勿手改） | — |
| `theme.rs` | lib | 浅栗色 / 深栗色主题配色与间距 | 不含任何界面逻辑 |
| `pdfedit.rs` | lib | 页面级编辑（插入/删除/提取/拆分/旋转/重排）、解密、跨文档深拷贝 | 不碰界面 |
| `pdfguard.rs` | 全局 PDFium 互斥锁（PDFium 不是线程安全的库） |
| `mem.rs` | 物理内存探测，决定位图预算档位（低内存机器自动减半） |
| `pdfffi.rs` | 直接调 pdfium 的 C 接口做**区域渲染**（深度放大只画视口那一块）；矩阵已实测校验 |
| `pdfcrypt.rs` | lib | PDF 加密（R4/AES-128）：`/O` `/U` /文件密钥 /对象密钥、逐对象加密 | 不做页面操作 |
| `titlebar.rs` | bin | 接管窗口边框（`WM_NCCALCSIZE`/`WM_NCHITTEST`），自绘标题栏才能改色 | 不画按钮内容 |
| `winbar.rs` | bin | 给系统窗口栏上色（Win11 DWM / Win10 组合属性兜底） | — |
| `symbols.rs` | lib | **建筑图库**：符号数据模型、归一化路径放置、目录加载、检索（UI 未接，见 [symbol-library.md](symbol-library.md)） | 不画界面、不写 PDF |

## 内存编辑（工作副本）

页面编辑**不动用户文件**：

```rust
struct WorkingDoc { doc: lopdf::Document, temp: PathBuf, dirty: bool }
```

- 打开 PDF 时建一份 `lopdf` 工作副本；插入/删除/提取/旋转/换序全部只改它
- 改完把副本写到**系统临时目录**的镜像文件，再让 pdfium 从镜像重读一遍（用户文件始终不变）
- `Ctrl+S`/「保存」才把副本写回原文件，第一次写回前备份 `<名字>.bak.pdf`
- 有未保存改动时标签上显示 `*`，关标签会二次确认
- 退出时清理临时镜像

## 多文档（标签页）

`PdfApp` 只有一个"活动文档"的字段（`doc/page_index/annot/...`），标签页靠**整体换出/换入**实现：

```rust
struct DocState { doc, page_index, page_dims, page_textures, annot, search, ... }  // 一个文档的全部状态
struct Tab { title, path, state: Option<DocState> }   // state == None 表示它正"活在" PdfApp 里

park_active_tab()  // 把 self 的文档字段整体搬进当前标签
switch_tab(i)      // 搬出 → 搬入
```

- 优点：几千行既有逻辑不用从 `self.annot` 改成 `self.doc.annot`
- 渲染结果用 `doc_gen` 代次区分：切标签/重载后旧的渲染结果直接丢弃，不会串图
- 标注、页码、缩放、搜索、侧栏各自独立，`tabs_swap_document_state` 回归测试盯着这条

## 坐标系（最容易出错的地方）

| 空间 | 单位 | 原点 | y 方向 |
|---|---|---|---|
| PDF 点 | pt（1/72 inch） | 页面左下角 | **向上** |
| 屏幕像素 | px | 窗口左上角 | **向下** |

换算（`PdfApp`）：

```rust
// 先算"未旋转"的页面内偏移，再按视图旋转（rotation = 0/90/180/270）
local  = vec2(pt.x * scale, (page_h - pt.y) * scale)
screen = page_origin(page, avail) + rot_in_page(vec2(w*scale, h*scale), rotation, local)

local  = unrot_in_page(vec2(w*scale, h*scale), rotation, pos - page_origin(page, avail))
pt     = vec2(local.x / scale, page_h - local.y / scale)
```

- `rotation` 只影响显示：90°/270° 时布局用 `view_dims()` 把宽高互换，`page_tops/page_screen_rect/page_at_screen` 全部自动正确；PDF 文件与标注坐标一律不变

- `scale`：1.0 = 72 DPI
- `page_origin`：单页模式 = `avail.min + offset`；连续模式 = 居中 + 滚动偏移（`layout::page_tops`）
- 页面的屏幕矩形统一由 `page_screen_rect(page, avail)` 给出，**正片叠底填充的 UV 映射也用它**，保证与页面绘制严格一致

## 线程模型

- **UI 线程**：egui 即时模式，每帧重建。
- **渲染线程**（`render.rs`）：
  - 接收 `RenderReq { page, width_px }` 批次，只保留最新批次（快速缩放/滚动不堆积）
  - 结果通过 mpsc 回到 UI 线程，`collect_render()` 里换成 `egui::TextureHandle`
  - 结果自带 `width_px`，与当前缩放不符即丢弃（防止旧尺寸纹理贴错）
- **缩略图**：`sidebar.rs` 在渲染线程完成后再降采样，避免拖动侧栏卡顿。

## 一帧的顺序（`viewer()`）

顺序是有讲究的，改之前先看这里：

1. `handle_keys()` —— 键盘（复制/Esc 在最前，不受输入框焦点影响）
2. 侧边栏（必须先于中央面板声明，才能正确占位）
3. 画布：
   1. 计算 `avail`、滚轮缩放/滚动、中键平移
   2. `allocate_rect` 拿到画布 response；**右键菜单**挂在它上面（标注/手型/选字 + 显示 PDF 标注开关 + 删除）
   3. **指针门控**：`layer_id_at(pos) != 画布层` 就认为指针在弹层上，不转发给画布
   4. 按模式分流：`手型`→不处理；`选字`→`handle_text_select`；其它→`handle_annotation_input`
   5. 平移视图（左键拖空白 / 中键拖动）、请求渲染
   6. 画页面图 → 画标注 → 画文字选中 → 画提示 toast → 画搜索高亮
   7. 光标由 `apply_cursor()` 在**帧末**统一设置
4. 属性条 / 文字编辑窗（它们是 `egui::Window`，属于更高图层，会挡住画布点击——见下）

### 为什么指针门控用图层而不是矩形

属性条是个 `Window`，拾色器是它弹出的 `Area`，下拉是 `Popup`。用矩形枚举永远会漏（拾色器比属性条大得多）。改成：

```rust
let canvas_layer = ui.layer_id();               // 画布所在层（Background）
let over_ui = ctx.layer_id_at(pos) != canvas_layer;
```

只要指针下的图层比画布高，就不把点击转发给画布。副作用：点击属性条不会清除选中、拖动时掠过面板也不打断。

## 状态：`PdfApp` 主要字段

| 字段 | 说明 |
|---|---|
| `doc` / `page_dims` / `page_count` | 文档与页面尺寸（PDF 点） |
| `scale` / `offset` / `scroll_y` | 视图状态 |
| `page_textures` / `requested` | 页面纹理与在途请求 |
| `annot` | `AnnotStore`：标注集合 + 当前工具 + 当前样式 + 默认样式 + 选中/子选中 |
| `drag` | 交互临时状态：移动 / 顶点 / 弧高 / 绘制 |
| `textsel` / `chars_cache` | 文字选择与每页字符边界缓存 |
| `props_rect` / `menu_rect` / `editor_rect` / `props_slot` | 浮动窗几何（用于门控与防抖定位） |
| `cursors` | 手型自定义光标位图（32/48） |
| `status` / `status_time` | 底部临时提示（复制成功等） |

## 持久化与自动保存

- 打开 PDF 时，尝试加载同目录的 `<name>.kurisu.json`（`AnnotStore::load_project`）
- 每次改动后由 `autosave_tick()` 用**结构哈希**（`AnnotStore::structural_hash`）判断是否变化，1.5s 防抖后写盘
- `Ctrl+S` / 工具栏「保存」立即写盘
- 撤销栈（`undo`/`redo`/`style_undo_key`）标了 `#[serde(skip)]`，不写入文件
- 工程文件只保存**用户标注**（`from_pdf == false`）；PDF 自带的标注每次打开重新读取

## 扩展点

- **加一个标注形状**：`Shape` 加枚举 → `annotations.rs` 补齐 `bounds_points / control_points / set_control_point / translate_shape / is_degenerate / shape_hit` → `app_view.rs` 的 `paint_shape` 加分支 → `Tool` 加枚举
- **加一个工具**：`Tool` 加枚举 + `is_drag/is_multi_point/uses_page_annotation` → `handle_annotation_input` 分支
- **加一个属性**：`Style` 加字段 → `Default` → `to_conf/from_conf` → 属性条里加控件（记得 `.on_hover_text()`）
- **加一个自定义光标**：`assets/hand_*.png` → `HandCursors::load()` → `apply_cursor`
- **接建筑图库**：`symbols.rs` 的数据模型与放置几何已经就绪，按
  [symbol-library.md](symbol-library.md) 的四步接入（`Shape::Symbol` → 写回 → 图库面板 → 从图纸取符号）
