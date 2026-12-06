"""对比 Tabler / Lucide / Phosphor 的手型图标，生成对比图。

用法：python assets/compare_cursors.py
输出：assets/cursor_compare.png（每组「张开 / 握紧」各一张 32px 光标，放大 5× 显示）
"""

import os
import re

from PIL import Image, ImageChops, ImageDraw, ImageFilter

from svg_mask import parse_path

HERE = os.path.dirname(os.path.abspath(__file__))
VENDOR = os.path.join(HERE, "vendor")

S = 32 * 6          # 6× 超采样
SIZE = 32
MARGIN_U = 1.6
U = S / 32


# ---------- 取路径数据 ----------

def lucide_paths(file):
    text = open(os.path.join(VENDOR, file), encoding="utf-8").read()
    return re.findall(r'd:\s*"([^"]+)"', text), (24.0, 24.0), "stroke", 2.0


def phosphor_path(file, name, weight):
    text = open(os.path.join(VENDOR, file), encoding="utf-8").read()
    # 每个 weight 一个 [ "<weight>", createElement(... path d: "..." ) ]
    m = re.search(
        r'\[\s*"' + weight + r'",.*?d:\s*"([^"]+)"', text, re.S
    )
    if not m:
        raise SystemExit(f"{file} 找不到 weight={weight}")
    return [m.group(1)], (256.0, 256.0), "fill", 0.0


def tabler_paths(svg):
    text = open(os.path.join(HERE, svg), encoding="utf-8").read()
    vb = re.search(r'viewBox="([\d.\- ]+)"', text).group(1).split()
    vb = tuple(float(v) for v in vb)
    sw = float(re.search(r'stroke-width="([\d.]+)"', text).group(1))
    ds = [
        d
        for d in re.findall(r'<path[^>]*\bd="([^"]+)"', text)
        if not d.strip().startswith("M0 0h24v24H0z")
    ]
    return ds, (vb[2], vb[3]), "stroke", sw


# ---------- 栅格化 ----------

def mask_of(paths, viewbox, mode, stroke_w, stroke_scale=1.0, margin=2.0):
    vw, vh = viewbox
    scale = (S - 2 * margin) / max(vw, vh)
    ox = (S - vw * scale) / 2
    oy = (S - vh * scale) / 2
    m = Image.new("L", (S, S), 0)
    d = ImageDraw.Draw(m)
    for path in paths:
        for contour in parse_path(path):
            pts = [(px * scale + ox, py * scale + oy) for px, py in contour]
            if len(pts) < 2:
                continue
            if mode == "stroke":
                w = max(1, int(round(stroke_w * scale * stroke_scale)))
                d.line(pts, fill=255, width=w, joint="curve")
                r = w / 2
                for (px, py) in (pts[0], pts[-1]):
                    d.ellipse([px - r, py - r, px + r, py + r], fill=255)
            else:
                layer = Image.new("L", (S, S), 0)
                ImageDraw.Draw(layer).polygon(pts, fill=255)
                m = ImageChops.difference(m, layer)
        if mode == "fill":
            pass
    return m


def compose(mask, thin_scale):
    """把图标遮罩做成光标观感：外环描边 + 白色渐变填充 + 内部细线 + 投影。"""
    inv = ImageChops.invert(mask)
    probe = inv.copy()
    ImageDraw.floodfill(probe, (0, 0), 128)
    outside = probe.point(lambda v: 255 if v == 128 else 0)
    interior = ImageChops.subtract(inv, outside)
    sil = ImageChops.lighter(mask, interior)

    erode_r = max(1, int(round(U * 1.25)))
    inner = sil.filter(ImageFilter.MinFilter(2 * erode_r + 1))
    ring = ImageChops.subtract(sil, inner)

    # 内部线条：把原遮罩收细一点
    er = max(1, int(round(U * 0.3)))
    thin = mask.filter(ImageFilter.MinFilter(2 * er + 1))
    if thin.getbbox() is None:
        thin = mask
    # 实心字形（如 Phosphor fill）没有内部结构，就别再画内部线条
    if interior.getbbox() is None:
        internal = Image.new("L", (S, S), 0)
    else:
        internal = ImageChops.multiply(thin, inner)

    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    shadow = sil.filter(ImageFilter.GaussianBlur(U * 1.0)).point(lambda v: int(v * 0.26))
    out.paste(Image.new("RGBA", (S, S), (0, 0, 0, 255)), (int(U * 0.5), int(U * 0.6)), shadow)
    out.paste(Image.new("RGBA", (S, S), (16, 16, 16, 255)), (0, 0), ring)
    grad = Image.new("L", (S, S), 255)
    dg = ImageDraw.Draw(grad)
    for y in range(S):
        t = min(max((y - 4 * U) / (24 * U), 0), 1)
        dg.line([(0, y), (S, y)], fill=int(255 - 18 * t))
    body = Image.new("RGBA", (S, S), (255, 255, 255, 255))
    body.putalpha(grad)
    out.paste(body, (0, 0), inner)
    lines = Image.new("RGBA", (S, S), (44, 44, 44, 255))
    lines.putalpha(internal)
    out.alpha_composite(lines)
    return out.resize((SIZE, SIZE), Image.BOX)


def main():
    margin = MARGIN_U * U
    groups = []

    for label, open_args, closed_args in [
        (
            "Tabler (current)",
            (tabler_paths("src_hand_stop.svg"), 1.0),
            (tabler_paths("src_hand_grab.svg"), 1.0),
        ),
        (
            "Lucide",
            (lucide_paths("lucide_hand.js"), 1.0),
            (lucide_paths("lucide_hand_grab.js"), 1.0),
        ),
        (
            "Phosphor regular",
            (phosphor_path("ph_hand_palm.js", "HandPalm", "regular"), 1.0),
            (phosphor_path("ph_hand_grabbing.js", "HandGrabbing", "regular"), 1.0),
        ),
        (
            "Phosphor fill",
            (phosphor_path("ph_hand_palm.js", "HandPalm", "fill"), 1.0),
            (phosphor_path("ph_hand_grabbing.js", "HandGrabbing", "fill"), 1.0),
        ),
    ]:
        tiles = []
        for args, scale in (open_args, closed_args):
            paths, viewbox, mode, sw = args
            m = mask_of(paths, viewbox, mode, sw, scale, margin=margin)
            tiles.append(compose(m, 1.0))
        groups.append((label, tiles))

    zoom = 5
    tile = SIZE * zoom
    pad = 18
    label_h = 22
    W = pad + (tile + pad) * 2
    H = pad + (tile + label_h + pad) * len(groups)
    sheet = Image.new("RGBA", (W, H), (238, 238, 238, 255))
    d = ImageDraw.Draw(sheet)
    y = pad
    for label, tiles in groups:
        d.text((pad, y), label, fill=(30, 30, 30, 255))
        y += label_h
        for i, t in enumerate(tiles):
            big = t.resize((tile, tile), Image.NEAREST)
            sheet.alpha_composite(big, (pad + i * (tile + pad), y))
        y += tile + pad
    out = os.path.join(HERE, "cursor_compare.png")
    sheet.save(out)
    print(out)


if __name__ == "__main__":
    main()
