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

`Annotation` 上几个"不属于几何"的字段：

| 字段 | 作用 |
|---|---|
| `rot` | 绕自身包围盒中心的旋转（弧度）；绘制与写回时烘焙进几何，见下节 |
| `label_off` | 测量文字（长度/面积）相对默认位置的偏移，拖文字时改它 |
| `visible` / `locked` | 标注列表里的显示 / 锁定开关 |
| `from_pdf` | 是从 PDF 读回来的标注（只读，受「显示 PDF 自带标注」开关控制） |

## Shape

| 变体 | 语义 | 控制点 |
|---|---|---|
| `Rect { a, b }` | 轴对齐矩形 | **四个角**（a、(b.x,a.y)、b、(a.x,b.y)；几何仍是 a/b 两个对角） |
| `Ellipse { a, b }` | 椭圆（a,b 为包围盒角点） | a, b |
| `Line { a, b, bulge }` | 线段，`bulge` 为弧高（0=直线） | a, b + 弧手柄 |
| `Arrow { a, b, bulge }` | 箭头 | 同上 |
| `Polyline { points, bulges }` | 折线 | 每个顶点 |
| `Polygon { points, bulges }` | 闭合多边形 | 每个顶点 |
| `Label { pos, anchor, text }` | 标签：文字框左上角 + 引线指向点 | pos, anchor |
| `Text { pos, text }` | 纯文字 | pos |
| `Freehand { points }` | 自由绘制 | 所有点 |
| `MeasureLen { points }` | 测长（多点折线） | 每个顶点 |
| `MeasureArea { points, bulges }` | 测面积（闭合多边形） | 每个顶点 |
| `Dimension { a, b, gap }` | 尺寸标注，`gap` = 尺寸线偏移（带符号） | a, b, 尺寸线中点 |
| `TextMark { kind, rects }` | PDF 文字高亮 / 删除线（每行一个矩形） | 无（整块移动） |
| `Stamp { a, b, text }` | 文字图章（双线框 + 居中文字，可旋转缩放） | 四个角 |

### 弧线（bulge）

- `bulges[i]` 对应第 i 条边（`points[i] → points[i+1]`），长度为 0 表示直线
- 采样：`Shape::sample_arc(a, b, bulge)` → 二次贝塞尔，`ARC_SAMPLES = 32`
- **直线边只返回 2 个点**（`bulge.abs() < 1e-4`），避免轮廓/命中被无谓放大
- `edge_midpoint(i)` 对直线边做插值取中点（不是取采样数组中间那个端点）

### 不变量

- `bulges.len() <= points.len()`（多边形第 n 条是闭合边）
- `outline_points()` 对闭合多边形**去掉与首点重复的尾点**，否则填充会少一块
- `text_box(font_size)` 以字号估算文字框（中日韩 1 字宽、西文 0.6 字宽），供命中与选中框使用

## 云线是线型，不是形状

`LineStyle::Cloud`：矩形 / 多边形按轮廓生成一圈向外凸的半圆浪（`cloud_path`），
几何仍是矩形/多边形——所以命中检测、顶点编辑、旋转、写回全都照常工作。
写回 PDF 时是普通的 `/Square` / `/Polygon`（PDF 没有"修订云"这种注解类型）。

## 文字标记（TextMark）

`Shape::TextMark { kind: Highlight | Strikeout, rects: Vec<(Pt, Pt)> }`：
`rects` 是每行文字的范围，由「选字」模式的字符盒按行合并而来。

- 渲染：高亮 = 半透明色块；删除线 = 每行中线上一条线
- 没有可拖的控制点，整块移动走普通的 Moving
- 写回 PDF 时是标准 `/Highlight` / `/StrikeOut` + `/QuadPoints`（顺序：左上、右上、右下、左下）

## 旋转

`Annotation.rot`：绕自身包围盒中心旋转的弧度（正 = 屏幕上顺时针），默认 0。
它不在 `Shape` 里，好处是几何一点不用改：命中检测 / 手柄 / 吸附只要把点**反旋**回形状坐标系，
绘制则用 `Shape::rotated(center, rot)` 把旋转烘焙进几何再画（不烘焙的话
`Rect::from_two_pos` 这类轴对齐画法会把形状画歪）。

写回 PDF 复用同一个 `rotated()`：矩形 → 四边形 Polygon、椭圆 → 48 点 Polygon、
线/箭头/折线/多边形的点全部转过去（bulge 与弧线边不受影响）。

## Style

| 字段 | 说明 |
|---|---|
| `stroke: [u8;3]` | 描边色 / 文字色 |
| `fill: Option<[u8;3]>` + `fill_alpha` | 填充 |
| `fill_blend` | `Normal` 覆盖 / `Multiply` 正片叠底（**真逐像素**，见下） |
| `fill_even_odd` | 填充规则：false=非零环绕，true=奇偶 |
| `width` / `line_style` | 线宽、线型（实/虚/点/点划） |
| `opacity` | 整体不透明度（填充会与 `fill_alpha` 相乘） |
| `blend` | ⚠️ 叠加模式（正常/滤色/叠加/正片叠底）目前只对描边做近似调色，**不是真混合** |
| `font_size` / `text_bold` / `text_italic` / `text_align` | 文字 |
| `text_font` | 标注文字用哪族字体：默认 / 细体 / 宋体 / 仿宋 / 黑体 / 楷体（`TextFont`） |
| `len_meters` | 长度标注写法：`false`=毫米取整不带单位，`true`=米一位小数 + `m` |
| `text_frame` | 文字标注画边框（用 `stroke` + `width`；填充用 `fill`） |
| `label_anchor` / `label_pin` | 标签引线端点样式、引脚位置 |
| `cloud_scale` | 云线（线型）的波浪大小 |
| `screen_fixed` | 线宽/字号固定为屏幕像素（不随缩放） |

### 填充实现

- **普通填充**：`geometry::fill_mesh(poly, color, even_odd)` → lyon 路径填充 → `egui::Mesh`
  - lyon 支持凹多边形与自交，填充严格限制在轮廓内
- **正片叠底**：`geometry::fill_mesh_uv(poly, color, even_odd, page_texture_id, uv)` → 网格绑页面纹理
  - epaint 渲染带纹理网格时算 `纹理色 × 顶点色`，即 **页面像素 × 填充色**，真正逐像素相乘
  - 只在页面有非白内容时才有视觉差异（白底黑线图纸上两种模式本来就几乎一样）
- **颜色相乘必须用未预乘通道**：`Color32` 内部是预乘 alpha，直接读 `.r()` 会导致半透明颜色被二次预乘而变暗（`geometry::multiply_color` 注释里有说明）

### 样式持久化

`Style::to_conf()` / `from_conf()`：`key=value` 纯文本，写入 exe 同目录 `annot_defaults.conf`（「存默认」按钮）。没有用 serde，为了绿色软件零配置。

## 命中检测（`shape_hit`）

| 形状 | 判定 |
|---|---|
| 折线 | 点到每条边的距离 ≤ 容差 |
| 多边形 | 边距离 ≤ 容差 **或** 点在多边形内（射线法） |
| 线/箭头 | 沿弧线采样后逐段距离 |
| 自由绘制 | 相邻点连线的距离 |
| 文字/标签 | 估算文字框（整块可点），标签额外包含引线端点 |
| 其它（矩形/椭圆） | 包围盒 |

容差 = `6px / scale`。

`hit_test` 只给最上面那个；**`hit_test_all`** 把同一位置命中的整叠都列出来（最上层在前），
供「叠放处 Alt+点击轮换」和「候选列表」使用——否则大框盖住小框时小的永远选不到。

## 图层顺序

`AnnotStore.items` 的顺序就是绘制顺序（数组末尾 = 最上层，画在最上面、命中优先）。

- `reorder(&[id], LayerMove)`：`Forward` / `Backward` / `Front` / `Back`；
  多选时保持它们之间的相对顺序（`Forward` 从后往前扫，不会在整叠里自相残杀）
- `can_reorder(&[id], dir)`：先问一句能不能动，不能就别压撤销栈
- 顺序就是项目文件里的顺序，也会跟着写回 PDF（注解先后决定批注的叠放）

## 标签引线

`Shape::Label { pos, anchor, text }`：`pos` 是文字框左上角，`anchor` 是引线指向的图上位置，
两个都是可拖的手柄——标签的所有摆位都靠这两个手柄，属性条里没有引线选项。

绘制（`label_leader`，屏幕坐标）：

1. 按落点在框的哪一侧（左右优先看 |dx| 与 |dy| 谁大）选一条边，引脚**固定在那条边的中点**
2. 从引脚沿**该边的外法向**走一段"肩"（长度 ≈ 1.2 倍字号，夹在 10~30px）
3. 从肘点斜着指到落点

所以**和文字框接触的那一段永远平行于坐标轴**，引线不会斜着插进字里。

## 手柄语义（折线/多边形编辑）

| 你点的位置 | 结果 |
|---|---|
| 顶点（白圆点） | 选中该顶点 → 可拖动；Delete 删除 |
| 直线边中点（小方块） | 插入新顶点（单击） |
| 弧线边中点（橙圆点） | 拖动调曲率（不会误把直线变弧） |
| 边线上（非手柄） | 选中该边（蓝色高亮）→ 再点 `⌒` 才变弧线 |
| 图形内部空白 | 选中整个图形 → 整体拖动 |

优先级：`顶点 > 边中点 > 弧线手柄 > 边线 > 工具行为`。

## 从 PDF 导入的标注

`convert_pdf_annotation` 只显示页面上本就可见的标记：

| PDF 类型 | 显示 |
|---|---|
| Square / Circle | 矩形框（用作者颜色） |
| Highlight / Underline / Strikeout / Squiggly | 半透明色块 |
| Text / FreeText | 文字 |
| **Link / Popup / Widget / Stamp / Ink / Line / Polygon …** | **跳过** |

跳过是必须的：目录页里每一条目录都是 Link 注解，按矩形画出来整页就是黑框（见 `decisions.md`）。
导入的标注 `from_pdf = true`：只读、不参与删除/清空、不画 `content` 标签；整体可在右键菜单里关闭显示。

## AnnotStore 关键方法

| 方法 | 说明 |
|---|---|
| `add(page, shape, style) -> u64` | 新建，`from_pdf = false` |
| `hit_test(page, pt, tol)` | 返回最上层命中的 id |
| `hit_control_point / hit_edge_midpoint / hit_arc_handle / hit_edge_line` | 分档命中手柄 |
| `apply_style_to_selected()` | 把当前 `style` 写到选中标注 |
| `delete_selected()` / `clear_user()` | 删除选中 / 清空用户标注（保留 PDF 自带的） |
| `is_self_intersecting()` | 多边形自交检测（自交时填充按规则仍有效，但会提示） |
