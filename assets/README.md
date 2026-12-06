# 应用图标

**一张图纸 + 一条尺寸线**：栗色圆角方块里放一张折了角的米色纸，
纸面上横一条双箭头（"量"最通用的记法），右上角一个红点（"标"）。
只用三个元素，是为了 16px 下还认得出来 —— 任务栏和 Alt+Tab 里就是这个尺寸。

配色直接取程序自己的栗色主题（`src/theme.rs`）：
深栗 `#5A2712` → 亮栗 `#C87A4E` 的 135° 渐变、纸面用画布米色 `#F7EDE1`、
尺寸线深栗 `#6B351A`、标注红 `#C0392B`。

最早这里放的是 DSH「Makise Kurisu」皮肤的 Amadeus 徽记（字母 A），
后来换掉了：字母徽记说明不了这个程序是干什么的，而且白字在缩小后只剩一团糊。

- `python assets/make_app_icon.py` 生成
  - `icon_16.png … icon_256.png`：**每个尺寸单独用 16× 超采样渲染再按预乘 alpha 降采样**。
    界面按实际像素挑最接近的一张（标题栏 16px、空状态 56px→64），所以小尺寸也不糊、没有黑边
  - `icon.png`（= 256，运行时窗口图标，`include_bytes!` 编进 exe）
  - `icon.ico`（16/24/32/48/64/96/128/256，exe 资源 + 快捷方式）
  - `_icon_preview.png`（各尺寸预览，方便核对，可删）
- 测试会检查：每个尺寸的文件尺寸对不对、**边缘有没有发黑**（预乘 alpha 做错时会发黑）
- `app_icon.rc` + 根目录 `build.rs`：找到 Windows SDK 的 `rc.exe` 就把 ico 编成
  `.res` 交给链接器，exe 从此带图标；找不到就安静跳过（离线构建不受影响）

# 光标素材

手型工具的鼠标光标（32/48px，含 HiDPI）。

- 图形来源：**Tabler Icons**（MIT）—— `hand-stop` 用作「张开手掌」，`hand-grab` 用作「握拳」
  - 原始 SVG：`src_hand_stop.svg` / `src_hand_grab.svg`，许可证见 `TABLER-LICENSE.txt`
- 生成：`python assets/make_cursors.py`
  - `svg_mask.py`：极简 SVG 路径解析 + 描边光栅化（只用到 Tabler 这几条命令）
  - 流程：描边遮罩 → 填实内部得到外轮廓 → 外环描边（1.25u）→ 白色渐变填充 → 压上细描边作手指分界 → BOX 缩到 32/48
- 换了图标只要替换这两个 SVG（保持 24×24 viewBox、fill=none/stroke 描边风格），重跑脚本即可

# 界面图标

工具栏/窗口用到的 63 个图标（全部 Tabler outline，MIT）。

- 源文件：NAS 上的 `@tabler/icons` 离线副本（`icons/outline/*.svg`）
- `gen_icons.py`：只抽取真正描边用的 `<path d="...">`，跳过 `stroke="none"` 的背景方框，
  拼成 `src/icons_data.rs`（名称 → 路径数组）。**不栅格化**。
- `src/icons.rs`：运行时把路径描边成矢量网格（lyon，round cap/join，线宽 2/24），
  按当前主题着色。因为是矢量，界面缩放 80%–150%、高 DPI 都清晰；换主题只换顶点颜色。
- 想换某个图标：改 `gen_icons.py` 里的映射表，重跑脚本即可（`KURISU_ICON_SHEET=1`
  可以打开图标总览窗口逐个核对）。

许可：`TABLER-LICENSE.txt`（MIT）。`LUCIDE-LICENSE.txt` / `PHOSPHOR-LICENSE.txt` 是早期
挑选光标时比较用的，未进入最终产物。
