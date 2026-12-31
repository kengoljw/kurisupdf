"""从 Tabler Icons（NAS 上的离线副本）生成 `src/icons_data.rs`。

只做一件事：把每个 SVG 里真正描边用的路径取出来，拼成 Rust 静态数组。
不做栅格化——描边由软件里的 lyon 现场三角化，任意尺寸/任意配色都清晰。

用法：python assets/gen_icons.py
"""

import io
import os
import re

TABLER = r"Y:\hermes\data\projects\it-tools\node_modules\@tabler\icons\icons\outline"

# 命令名 → (Tabler 文件名, 中文悬停说明)
ICONS = [
    ("keyboard", "keyboard", "快捷键一览"),
    ("eyedropper", "color-picker", "吸管取色"),
    ("highlight", "highlight", "高亮选中文字"),
    ("strikeout", "strikethrough", "删除线"),
    ("open", "folder-open", "打开 PDF"),
    ("sidebar", "layout-sidebar-left-expand", "侧边栏"),
    ("prev", "chevron-left", "上一页"),
    ("next", "chevron-right", "下一页"),
    ("zoom_out", "zoom-out", "缩小"),
    ("zoom_in", "zoom-in", "放大"),
    ("fit_width", "arrows-horizontal", "适应宽度"),
    ("fit_page", "maximize", "适合页面"),
    ("fit_height", "arrows-vertical", "适合高度"),
    ("rotate", "rotate-clockwise", "顺时针旋转 90°"),
    ("continuous", "layout-rows", "连续模式"),
    ("search", "search", "搜索"),
    ("mode_select", "pointer", "标注模式（选择/画图）"),
    ("mode_hand", "hand-stop", "手型模式（拖动页面）"),
    ("mode_text", "cursor-text", "选字模式（选中即复制）"),
    ("rect", "square", "矩形"),
    ("ellipse", "circle", "椭圆"),
    ("line", "line", "线段"),
    ("arrow", "arrow-up-right", "箭头"),
    ("polyline", "route", "折线"),
    ("polygon", "polygon", "多边形"),
    ("cloud", "cloud", "云线"),
    ("label", "tag", "标签（带引线）"),
    ("freehand", "pencil", "自由绘制"),
    ("text", "typography", "文字"),
    ("calibrate", "ruler-measure-2", "校准比例"),
    ("measure_len", "ruler-3", "测长度"),
    ("measure_area", "chart-area", "测面积"),
    ("dimension", "dimensions", "尺寸标注"),
    ("undo", "arrow-back-up", "撤销"),
    ("redo", "arrow-forward-up", "重做"),
    ("save", "device-floppy", "保存标注"),
    ("export", "file-export", "写回 PDF"),
    ("delete", "trash", "删除选中"),
    ("clear", "eraser", "清空我的标注"),
    ("snap", "magnet", "吸附"),
    ("list", "list", "标注列表"),
    ("csv", "file-spreadsheet", "导出 CSV"),
    ("theme_dark", "moon", "深色"),
    ("theme_light", "sun", "浅色"),
    ("settings", "settings", "设置"),
    ("help", "help-circle", "帮助"),
    ("close", "x", "关闭"),
    ("check", "check", "确定"),
    ("minus", "minus", "最小化"),
    ("window_max", "window-maximize", "最大化"),
    ("more", "dots", "更多"),
    ("pdf", "file-type-pdf", "PDF"),
    ("lock", "lock", "加密"),
    ("file", "file-text", "文件"),
    ("pages", "file-stack", "页面"),
    ("edit", "edit", "编辑"),
    ("select_all", "select-all", "全选"),
    ("copy", "copy", "复制"),
    ("paste", "clipboard", "粘贴"),
    ("photo", "photo", "导出图片"),
    ("save_as", "file-download", "另存为"),
    ("page_new", "file-plus", "插入空白页"),
    ("page_import", "file-import", "从 PDF 插入页面"),
]

# 图标库里没有的新图标：直接写路径（重出生成时不会被覆盖）
LOCAL_ICONS = [
    ("angle", ["M4 19l7 -12", "M4 19l15 -5", "M8 15a5 5 0 0 1 4 -3"]),
    ("radius", ["M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0", "M12 12l6.5 -6.5", "M12 12m-1.5 0a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0 -3 0"]),
    ("coord", ["M4 4v16h16", "M7 17l10 -10", "M14 7h3v3"]),
    ("stamp", ["M5 21h14", "M6 17h12v4h-12z", "M9 17c0 -3 1 -4 1 -7a2 2 0 1 1 4 0c0 3 1 4 1 7"]),
    ("form", ["M9 5h10", "M9 12h10", "M9 19h10", "M5 5l1.5 1.5l2 -2.5", "M5 12l1.5 1.5l2 -2.5", "M5 19l1.5 1.5l2 -2.5"]),
    ("unit_mm", ["M3 17v-7", "M3 13.5c0 -2 .9 -3 2.2 -3c1.3 0 2.2 1 2.2 3v3.5", "M7.4 13.5c0 -2 .9 -3 2.2 -3c1.3 0 2.2 1 2.2 3v3.5", "M12 17v-7", "M12 13.5c0 -2 .9 -3 2.2 -3c1.3 0 2.2 1 2.2 3v3.5", "M16.4 13.5c0 -2 .9 -3 2.2 -3c1.3 0 2.2 1 2.2 3v3.5"]),
    ("unit_m", ["M7 17v-9", "M7 12c0 -2.5 1.2 -3.8 2.8 -3.8c1.6 0 2.8 1.3 2.8 3.8v5", "M12.6 12c0 -2.5 1.2 -3.8 2.8 -3.8c1.6 0 2.8 1.3 2.8 3.8v5"]),
    ("layer", ["M12 4l-8 4l8 4l8 -4l-8 -4", "M4 12l8 4l8 -4", "M4 16l8 4l8 -4"]),
    ("blend", ["M10 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0", "M6 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0"]),
    ("font", ["M4 19l5 -14l5 14", "M6.2 14h5.6", "M15 11h4v8", "M19 14.5a2.5 2.5 0 1 0 -3.5 2.2"]),
    ("text_frame", ["M4 5a1 1 0 0 1 1 -1h14a1 1 0 0 1 1 1v14a1 1 0 0 1 -1 1h-14a1 1 0 0 1 -1 -1l0 -14", "M9 8h6", "M12 8l0 7"]),
    ("list_ordered", ["M11 6h9", "M11 12h9", "M11 18h9", "M4 6h1v4", "M4 10h2", "M6 18h-2a2 2 0 0 1 2 -4h1v4", "M4 14a2 2 0 0 1 2 -2h1"]),
    ("list_bullets", ["M9 6l11 0", "M9 12l11 0", "M9 18l11 0", "M5 6l0 .01", "M5 12l0 .01", "M5 18l0 .01"]),
]

PATH_RE = re.compile(r"<path\b[^>]*>", re.S)
ATTR_RE = re.compile(r'([a-zA-Z-]+)\s*=\s*"([^"]*)"')


def path_data(svg: str):
    out = []
    for tag in PATH_RE.findall(svg):
        attrs = dict(ATTR_RE.findall(tag))
        d = attrs.get("d", "").strip()
        if not d:
            continue
        # Tabler 的图标都带一个 stroke="none" 的背景方框，跳过它
        if attrs.get("stroke") == "none" or attrs.get("fill") == "none" and d.startswith("M0 0"):
            continue
        if attrs.get("stroke") == "none":
            continue
        # 统一压缩空白
        out.append(re.sub(r"\s+", " ", d))
    return out


def main():
    rows = []
    missing = []
    for name, fname, _tip in ICONS:
        path = os.path.join(TABLER, fname + ".svg")
        if not os.path.exists(path):
            missing.append(name)
            continue
        svg = io.open(path, encoding="utf-8").read()
        ds = path_data(svg)
        if not ds:
            missing.append(name)
            continue
        rows.append((name, ds))

    rows.extend(LOCAL_ICONS)

    lines = [
        "//! 图标路径数据（由 `assets/gen_icons.py` 从 Tabler Icons 生成，勿手改）。",
        "//!",
        "//! Tabler Icons 采用 MIT 许可：https://github.com/tabler/tabler-icons",
        "",
        "/// (名称, 24×24 视口内的 SVG 路径)",
        "pub static ICONS: &[(&str, &[&str])] = &[",
    ]
    for name, ds in rows:
        ds_s = ", ".join('"%s"' % d.replace('\\', '\\\\').replace('"', '\\"') for d in ds)
        lines.append('    ("%s", &[%s]),' % (name, ds_s))
    lines.append("];")
    lines.append("")

    io.open("src/icons_data.rs", "w", encoding="utf-8", newline="\n").write("\n".join(lines))
    print("生成 %d 个图标 → src/icons_data.rs" % len(rows))
    if missing:
        print("缺失：", ", ".join(missing))


if __name__ == "__main__":
    main()
