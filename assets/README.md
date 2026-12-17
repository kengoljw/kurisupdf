# 应用图标

Amadeus 徽记（圆角方块 + 135° 绯红 `#e0919c` → 青绿 `#3ed9c5` 渐变 + 白色粗体 A）。

- `python assets/make_app_icon.py` 生成各尺寸 PNG（独立 16× 超采样 + 预乘 alpha 降采样）、`icon.png`（256，编进 exe）、`icon.ico`（手写 ICONDIR，每档用各自渲染的 PNG）与预览图。
- 测试检查各尺寸文件及边缘是否发黑。
- `app_icon.rc` + `build.rs`：找到 Windows SDK `rc.exe` 时嵌入图标，否则跳过。

# 光标素材

手型光标（32/48px，含 HiDPI）：Tabler `hand-stop` / `hand-grab`，源 SVG 为 `src_hand_stop.svg` / `src_hand_grab.svg`。

- `python assets/make_cursors.py` 生成：`svg_mask.py` 解析描边 → 填实轮廓 → 外环与白色渐变 → 缩到 32/48。
- 换图标时替换 SVG（24×24、描边风格）后重跑脚本。

# 界面图标

工具栏/窗口用到的 63 个 Tabler outline 图标（MIT）。

- `gen_icons.py` 从 `@tabler/icons` 的 `icons/outline/*.svg` 抽取 `<path d>`（跳过背景框），生成 `src/icons_data.rs`。
- `src/icons.rs` 运行时用 lyon 描边成矢量网格并按主题着色；换图标改映射表后重跑脚本即可（`KURISU_ICON_SHEET=1` 可查看总览）。

许可：`TABLER-LICENSE.txt`。`LUCIDE-LICENSE.txt` / `PHOSPHOR-LICENSE.txt` 为早期对比用，未进入产物。
