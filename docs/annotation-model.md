# 标注数据模型

全部在 `src/annotations.rs`：**纯数据 + 纯函数**，不依赖 UI，可单测。

## 三个核心类型

```rust
Pt { x, y }                    // PDF 点，y 向上
Shape                          // 几何（见下表）
Style                          // 外观（颜色/线型/字/填充…）
Annotation { id, page, shape, style, content, from_pdf, visible, locked, rot, label_off }
AnnotStore { items, tool, style, default_style, selected, sub, draft, next_id, measure_unit, scale }
```

非几何字段：`rot` 绕自身包围盒中心旋转（弧度，绘制与写回时烘焙进几何）；`label_off` 测量文字相对默认位置的偏移（拖文字时改）；`visible` / `locked` 标注列表显示/锁定；`from_pdf` 从 PDF 读回（只读，受「显示 PDF 自带标注」开关控制）。

## Shape

| 变体 | 语义 | 控制点 |
|---|---|---|
| `Rect { a, b }` | 轴对齐矩形 | **四个角**（a、(b.x,a.y)、b、(a.x,b.y)；几何仍是 a/b 两个对角） |
| `Ellipse { a, b }` | 椭圆（a,b 为包围盒角点） | a, b |
| `Line { a, b, bulge }` / `Arrow { a, b, bulge, start_anchor, end_anchor }` | 线段 / 箭头，`bulge` 为弧高（0=直线）；箭头默认终点为 `Arrow`，旧 json 缺字段自动兼容 | a, b + 弧手柄 |
| `Polyline { points, bulges, start_anchor, end_anchor }` / `Polygon { points, bulges }` | 折线 / 闭合多边形；折线始末点可选 无/圆点/箭头/方块 | 每个顶点 |
| `Label { pos, anchor, text }` | 标签：文字框左上角 + 引线指向点 | pos, anchor |
| `Text { pos, text }` / `Freehand { points }` | 纯文字 / 自由绘制 | pos / 所有点 |
| `MeasureLen { points }` / `MeasureArea { points, bulges }` | 测长（多点折线）/ 测面积（闭合多边形） | 每个顶点 |
| `Dimension { a, b, gap }` | 尺寸标注，`gap` = 尺寸线偏移（带符号） | a, b, 尺寸线中点 |
| `TextMark { kind, rects }` | PDF 文字高亮 / 删除线（每行一个矩形） | 无（整块移动） |
| `Stamp { a, b, text }` | 文字图章（双线框 + 居中文字，可旋转缩放） | 四个角 |

### 弧线（bulge）与不变量

- `bulges[i]` 对应第 i 条边（`points[i] → points[i+1]`），0 表示直线；`Shape::sample_arc(a, b, bulge)` → 二次贝塞尔，`ARC_SAMPLES = 32`，直线边只返回 2 个点（`bulge.abs() < 1e-4`）；`edge_midpoint(i)` 对直线边插值取中点（不是采样数组中间端点）
- `bulges.len() <= points.len()`（多边形第 n 条是闭合边）；`outline_points()` 对闭合多边形去掉与首点重复的尾点，否则填充少一块；`text_box(font_size)` 中日韩 1 字宽、西文 0.6 字宽（供命中与选中框）

## 云线与文字标记

- **云线是线型，不是形状**：`LineStyle::Cloud` 让矩形/多边形按轮廓生成向外凸的半圆浪（`cloud_path`），几何不变，命中/顶点编辑/旋转/写回照常；写回 PDF 为普通 `/Square` / `/Polygon`
- **TextMark**：`Shape::TextMark { kind: Highlight | Strikeout, rects: Vec<(Pt, Pt)> }`，`rects` 由选字模式字符盒按行合并。高亮=半透明色块，删除线=每行中线；无可拖控制点，整块移动；写回标准 `/Highlight` / `/StrikeOut` + `/QuadPoints`（顺序：左上、右上、右下、左下）

## 旋转

`Annotation.rot`：绕自身包围盒中心旋转的弧度（正 = 屏幕顺时针），默认 0，在 `Shape` 之外：

- 命中/手柄/吸附先把点反旋回形状坐标系；绘制用 `Shape::rotated(center, rot)` 烘焙进几何（否则轴对齐画法会歪）
- 写回复用 `rotated()`：矩形 → 四边形 Polygon、椭圆 → 48 点 Polygon、线/箭头/折线/多边形的点全部转换（bulge 与弧线边不受影响）

## Style

| 字段 | 说明 |
|---|---|
| `stroke: [u8;3]` / `fill: Option<[u8;3]>` + `fill_alpha` | 描边/文字色；填充与透明度 |
| `fill_blend` / `fill_even_odd` | `Normal` 覆盖 / `Multiply` 正片叠底（真逐像素）；false=非零环绕，true=奇偶 |
| `width` / `line_style` / `opacity` / `blend` | 线宽、线型（实/虚/点/点划/云线）、整体不透明度（填充会与 `fill_alpha` 相乘）；`blend` 叠加模式：面板提供「常规 / 多重（正片叠底）」两项，填充用页面纹理逐像素相乘，描边/文字仍走近似调色；闭合图形填充写回 `/IC` 和外观流 `B`/`B*`（含 `/ca` 填充透明度），叠加模式写回 `/BM /Multiply` |
| `font_size` / `text_bold` / `text_italic` / `text_align` / `text_font` | 文字；字体：默认 / 细体 / 宋体 / 仿宋 / 黑体 / 楷体（`TextFont`） |
| `len_meters` / `text_frame` / `label_anchor` / `label_pin` | `false`=毫米取整不带单位，`true`=米一位小数 + `m`；文字边框（`stroke` + `width`，填充用 `fill`）；标签引线端点样式、引脚位置 |
| `cloud_scale` / `screen_fixed` | 云线波浪大小；线宽/字号固定为屏幕像素 |

- **填充**：`geometry::fill_mesh(poly, color, even_odd)` → lyon 路径填充 → `egui::Mesh`（支持凹/自交）；正片叠底 `geometry::fill_mesh_uv(poly, color, even_odd, page_texture_id, uv)` 网格绑页面纹理，epaint 按 `纹理色 × 顶点色` 逐像素相乘
- **颜色相乘用未预乘通道**：`Color32` 内部预乘 alpha，直接读 `.r()` 会二次预乘变暗（见 `geometry::multiply_color`）
- **样式持久化**：`Style::to_conf()` / `from_conf()` 写 `key=value` 到 exe 同目录 `annot_defaults.conf`（「存默认」），不用 serde

## 命中检测（`shape_hit`）

| 形状 | 判定 |
|---|---|
| 折线 / 自由绘制 | 点到每条边 / 相邻点连线的距离 ≤ 容差 |
| 多边形 | 边距离 ≤ 容差 **或** 点在多边形内（射线法） |
| 线/箭头 | 沿弧线采样后逐段距离 |
| 文字/标签 | 估算文字框（整块可点），标签额外包含引线端点 |
| 其它（矩形/椭圆） | 包围盒 |

容差 = `6px / scale`。`hit_test` 只给最上层；`hit_test_all` 列出叠放处全部命中（最上层在前），供 `Alt+点击` 轮换和候选列表使用。

## 图层顺序、标签引线与手柄

- **图层顺序**：`AnnotStore.items` 顺序即绘制顺序（数组末尾 = 最上层，命中优先）。`reorder(&[id], LayerMove)`：`Forward` / `Backward` / `Front` / `Back`，多选保持相对顺序；`can_reorder(&[id], dir)` 先判断能否移动，不能就不压撤销栈；顺序即项目文件顺序，也随写回 PDF 决定批注叠放
- **标签引线**：`Shape::Label { pos, anchor, text }` 的 `pos`（文字框左上角）与 `anchor`（引线指向点）都是可拖手柄，属性条无引线选项。绘制（`label_leader`，屏幕坐标）：按落点所在侧（左右优先看 |dx| 与 |dy|）选边，引脚固定在该边中点；沿该边外法向走"肩"（≈ 1.2 倍字号，夹在 10~30px）；再从肘点斜指落点。与文字框接触段永远平行坐标轴

### 手柄语义（折线/多边形编辑）

| 点的位置 | 结果 |
|---|---|
| 顶点（白圆点） | 选中该顶点 → 可拖动；Delete 删除 |
| 直线边中点（小方块） / 弧线边中点（橙圆点） | 插入新顶点（单击） / 拖动调曲率（不误把直线变弧） |
| 边线上（非手柄） | 选中该边（蓝色高亮）→ 再点 `⌒` 才变弧线 |
| 图形内部空白 | 选中整个图形 → 整体拖动 |

优先级：`顶点 > 边中点 > 弧线手柄 > 边线 > 工具行为`。

## 从 PDF 导入的标注

`convert_pdf_annotation` 只显示页面本就可见的标记：Square / Circle → 矩形框（作者颜色）；Highlight / Underline / Strikeout / Squiggly → 半透明色块；Text / FreeText → 文字；**Link / Popup / Widget / Stamp / Ink / Line / Polygon … 跳过**（否则目录页 Link 会满页黑框，见 `decisions.md`）。导入标注 `from_pdf = true`：只读、不参与删除/清空、不画 `content` 标签；整体可在右键菜单关闭显示。

## AnnotStore 关键方法

| 方法 | 说明 |
|---|---|
| `add(page, shape, style) -> u64` | 新建，`from_pdf = false` |
| `hit_test(page, pt, tol)` / `hit_control_point / hit_edge_midpoint / hit_arc_handle / hit_edge_line` | 返回最上层命中 id / 分档命中手柄 |
| `apply_style_to_selected()` | 把当前 `style` 写到选中标注 |
| `delete_selected()` / `clear_user()` | 删除选中 / 清空用户标注（保留 PDF 自带） |
| `is_self_intersecting()` | 多边形自交检测（自交时填充仍有效，但会提示） |
