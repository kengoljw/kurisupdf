# 架构

## 一张图

```
  winit 事件 ──► main.rs: PdfApp (eframe::App) 的 ui()
                 ├─ collect_render()   取回后台页面位图 → 纹理
                 ├─ toolbar()          自适应折行图标工具栏
                 ├─ settings_window()  比例/单位/显示项/界面缩放
                 ├─ viewer()           画布主体（见下）
                 ├─ handle_search_keys() Enter / Shift+Enter 跳命中
                 ├─ props_window() / text_editor_window() 属性条/编辑窗
                 ├─ apply_cursor()     帧末统一设置光标
                 └─ be_snapshot()      调试截图（环境变量开启）
        ▼                                     ▼
  lib: annotations / geometry            render.rs（独立线程）
  纯数据 + 纯函数，可单测                 pdfium 渲染 → ColorImage
```

## 模块职责

| 模块 | 属于 | 职责 | 不做什么 |
|---|---|---|---|
| `main.rs` / `app_view.rs` / `doc_state.rs` | bin | `main`: UI 状态、事件循环、命令分发；`app_view`: 绘制标注/画布/工具栏/标题栏/标签（只读 `PdfApp`）；`doc_state`: 单文档状态容器 | `main` 不算几何、不直接调 pdfium 渲染、不往 painter 画；`app_view` 不改状态 |
| `app_input.rs` / `app_cmds.rs` / `app_dialogs.rs` / `app_files.rs` | bin | 标注交互状态机；快捷键/命令/右键菜单；设置/帮助/密码/页码范围/图库对话框；保存/另存/加密/导出/提取/拆分 | 不画图、不发命令；不直接改几何；不碰渲染线程；**绝不直接写原文件** |
| `annotations.rs` / `geometry.rs` / `layout.rs` | lib | 标注模型、样式、命中、手柄、序列化；lyon 填充、耳切三角化、自交检测、颜色相乘；连续模式页面堆叠/可见性/滚动定位（纯函数） | 不画 UI、不做坐标换算；不持有标注；不接触渲染 |
| `render.rs` / `snap.rs` / `pdfffi.rs` | lib | 后台渲染线程、批量请求、最新批次语义；全分辨率亚像素吸附（梯度 + 线心 + 抛物线插值）；调 pdfium C 接口做**区域渲染**（矩阵已实测校验） | 不碰 UI 状态；不做坐标换算 |
| `softrender.rs` / `textsel.rs` / `search.rs` / `sidebar.rs` | lib | **测试用** CPU 光栅化 → PNG（不开窗口）；字符边界与选择区间；全文搜索命中矩形；缩略图 + 书签树 | `softrender` 不参与发布路径；`textsel` 不画高亮 |
| `clipboard.rs` / `fonts.rs` / `titlebar.rs` / `winbar.rs` | bin | Win32 剪贴板；加载 `fonts/` 或系统字体；接管窗口边框（`WM_NCCALCSIZE`/`WM_NCHITTEST`）；系统窗口栏上色（Win11 DWM / Win10 组合属性） | — |
| `icons.rs` / `icons_data.rs` / `theme.rs` / `mem.rs` / `pdfguard.rs` | lib | SVG → lyon 描边 → 可着色矢量图标；图标数据（`assets/gen_icons.py` 生成，勿手改）；浅栗/深栗配色与间距；物理内存探测决定位图预算档位（低内存减半）；PDFium 全局互斥锁 | 不做布局；不含界面逻辑 |
| `pdfedit.rs` / `pdfwrite.rs` / `pdfcrypt.rs` | lib | 页面编辑（插入/删除/提取/拆分/旋转/重排）、解密、跨文档深拷贝；标注写回 PDF；加密 R4/AES-128（`/O` `/U`/文件密钥/对象密钥、逐对象加密） | 不碰界面；不做页面操作/证书公钥 |
| `symbols.rs` | lib | 建筑图库：符号模型、归一化路径放置、目录加载、检索（UI 未接，见 [symbol-library.md](symbol-library.md)） | 不画界面、不写 PDF |

## 内存编辑（工作副本）

```rust
struct WorkingDoc { doc: lopdf::Document, temp: PathBuf, dirty: bool }
```

- 打开 PDF 时建 `lopdf` 工作副本；插入/删除/提取/旋转/换序只改它；改完写系统临时目录镜像让 pdfium 重读（用户文件始终不变）
- `Ctrl+S`/「保存」才写回原文件，首次写回前备份 `<名字>.bak.pdf`；有未保存改动时标签显示 `*`，关标签二次确认；退出清理临时镜像

## 多文档（标签页）

`PdfApp` 只保留活动文档字段（`doc/page_index/annot/...`），标签页靠整体换出/换入：`DocState { doc, page_index, page_dims, page_textures, annot, search, ... }`；`Tab { title, path, state: Option<DocState> }`（`state == None` 表示活在 `PdfApp` 里）；`park_active_tab()` 把 `self` 的文档字段搬进当前标签，`switch_tab(i)` 搬出 → 搬入。渲染结果用 `doc_gen` 区分，切标签/重载后丢弃旧结果；标注、页码、缩放、搜索、侧栏各自独立（`tabs_swap_document_state` 回归测试）。

## 坐标系（最容易出错的地方）

| 空间 | 单位 | 原点 | y 方向 |
|---|---|---|---|
| PDF 点 | pt（1/72 inch） | 页面左下角 | **向上** |
| 屏幕像素 | px | 窗口左上角 | **向下** |

换算（`PdfApp`，`rotation = 0/90/180/270`）：

```rust
local  = vec2(pt.x * scale, (page_h - pt.y) * scale)
screen = page_origin(page, avail) + rot_in_page(vec2(w*scale, h*scale), rotation, local)
local  = unrot_in_page(vec2(w*scale, h*scale), rotation, pos - page_origin(page, avail))
pt     = vec2(local.x / scale, page_h - local.y / scale)
```

- `rotation` 只影响显示：90°/270° 用 `view_dims()` 互换宽高；PDF 与标注坐标不变
- `scale`：1.0 = 72 DPI；`page_origin`：单页 = `avail.min + offset`；连续 = 居中 + 滚动偏移（`layout::page_tops`）
- 页面屏幕矩形统一由 `page_screen_rect(page, avail)` 给出；正片叠底 UV 也用它

## 线程模型

- **UI 线程**：egui 即时模式，每帧重建
- **渲染线程**（`render.rs`）：接收 `RenderReq { page, width_px }`，只保留最新批次；结果经 mpsc 回 UI，`collect_render()` 转 `egui::TextureHandle`；结果自带 `width_px`，与当前缩放不符即丢弃
- **缩略图**：`sidebar.rs` 在渲染线程完成后再降采样，避免拖动侧栏卡顿

## 一帧的顺序（`viewer()`）

1. `handle_keys()` —— 复制/Esc 在最前，不受输入框焦点影响
2. 侧边栏（先于中央面板声明以正确占位）
3. 画布：计算 `avail`、滚轮缩放/滚动、中键平移 → `allocate_rect` 拿 response（右键菜单挂其上）→ **指针门控**（`layer_id_at(pos) != 画布层` 即不转发）→ 按模式分流（`手型`不处理；`选字`→`handle_text_select`；其它→`handle_annotation_input`）→ 平移视图、请求渲染 → 画页面图 → 标注 → 文字选中 → toast → 搜索高亮
4. 光标由 `apply_cursor()` 在帧末统一设置；属性条 / 文字编辑窗（`egui::Window`，更高图层）

### 为什么指针门控用图层而不是矩形

属性条是 `Window`，拾色器是 `Area`，下拉是 `Popup`，矩形枚举必漏：`canvas_layer = ui.layer_id()`（画布层 Background），`over_ui = ctx.layer_id_at(pos) != canvas_layer`。指针下图层高于画布就不转发；副作用：点属性条不清选中，拖动掠过面板不打断。

## 状态与持久化

- `PdfApp` 字段：`doc` / `page_dims` / `page_count`（文档与页面尺寸）；`scale` / `offset` / `scroll_y`（视图）；`page_textures` / `requested`（纹理与在途请求）；`annot`（`AnnotStore`：标注 + 工具 + 当前/默认样式 + 选中/子选中）；`drag`（移动 / 顶点 / 弧高 / 绘制）；`textsel` / `chars_cache`（文字选择与每页字符边界缓存）；`props_rect` / `menu_rect` / `editor_rect` / `props_slot`（浮动窗几何，门控与防抖定位）；`cursors`（手型位图 32/48）；`status` / `status_time`（底部提示）
- 打开 PDF 时尝试加载同目录 `<name>.kurisu.json`（`AnnotStore::load_project`）；`Ctrl+S` / 工具栏「保存」立即写盘
- 每次改动后 `autosave_tick()` 用结构哈希（`AnnotStore::structural_hash`）判断变化，1.5s 防抖后写盘
- 撤销栈（`undo`/`redo`/`style_undo_key`）标 `#[serde(skip)]`，不写文件；工程文件只保存用户标注（`from_pdf == false`），PDF 自带标注每次重新读取

## 扩展点

- **加标注形状**：`Shape` 加枚举 → `annotations.rs` 补齐 `bounds_points / control_points / set_control_point / translate_shape / is_degenerate / shape_hit` → `app_view.rs` 的 `paint_shape` 加分支 → `Tool` 加枚举
- **加工具**：`Tool` 加枚举 + `is_drag/is_multi_point/uses_page_annotation` → `handle_annotation_input` 分支
- **加属性**：`Style` 加字段 → `Default` → `to_conf/from_conf` → 属性条控件（加 `.on_hover_text()`）
- **加自定义光标**：`assets/hand_*.png` → `HandCursors::load()` → `apply_cursor`
- **接建筑图库**：按 [symbol-library.md](symbol-library.md) 四步接入（`Shape::Symbol` → 写回 → 图库面板 → 从图纸取符号）
