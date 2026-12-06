"""生成手型工具的自定义光标位图（张开手掌 / 握拳）。

用法：python assets/make_cursors.py
输出：assets/hand_open_{32,48}.png、assets/hand_closed_{32,48}.png

图形来自社区图标库 **Tabler Icons**（MIT，见 assets/TABLER-LICENSE.txt）：
  * 张开手掌 = `hand-stop.svg`
  * 握拳     = `hand-grab.svg`
用 `svg_mask.py` 里的小型 SVG 路径解析器把描边栅格化成遮罩，然后：

1. 描边围出的内部填实 → 手的整体轮廓（silhouette）
2. 向外膨胀一点画深色外描边
3. 内部填白→浅灰渐变
4. 再把（细一点的）图标描边压上去 → 手指分界、掌纹

在 6× 分辨率上绘制，用 BOX 采样缩到 32/48（整数倍），保证 1px 描边不发灰。
"""

import os
import sys

from PIL import Image, ImageChops, ImageDraw, ImageFilter

from svg_mask import stroke_mask

HERE = os.path.dirname(os.path.abspath(__file__))

UNITS = 32
SUPERSAMPLE = 6
MARGIN_U = 1.6

SOURCES = [
    ("hand_open", "src_hand_stop.svg"),
    ("hand_closed", "src_hand_grab.svg"),
]


def silhouette(mask):
    """把描边围出的内部一起填实，得到手的外轮廓。"""
    inv = ImageChops.invert(mask)
    probe = inv.copy()
    ImageDraw.floodfill(probe, (0, 0), 128)
    outside = probe.point(lambda v: 255 if v == 128 else 0)
    interior = ImageChops.subtract(inv, outside)
    return ImageChops.lighter(mask, interior)


def compose(svg, size):
    S = size * SUPERSAMPLE
    u = S / UNITS
    margin = MARGIN_U * u

    thick, _ = stroke_mask(svg, S, stroke_scale=1.0, margin=margin)
    thin, _ = stroke_mask(svg, S, stroke_scale=0.38, margin=margin)

    sil = silhouette(thick)

    # 外环（描边）：直接用图标自身的轮廓，不再额外膨胀，避免出现双线
    erode_r = max(1, int(round(u * 1.25)))
    inner = sil.filter(ImageFilter.MinFilter(2 * erode_r + 1))
    ring = ImageChops.subtract(sil, inner)
    # 内部线条（手指分界、掌纹）：细描边里去掉外环那部分
    internal = ImageChops.multiply(thin, inner)

    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))

    # 柔和投影
    shadow = sil.filter(ImageFilter.GaussianBlur(u * 1.0)).point(lambda v: int(v * 0.28))
    out.paste(
        Image.new("RGBA", (S, S), (0, 0, 0, 255)),
        (int(round(u * 0.5)), int(round(u * 0.6))),
        shadow,
    )

    # 外描边
    out.paste(Image.new("RGBA", (S, S), (16, 16, 16, 255)), (0, 0), ring)

    # 主体：上白下浅灰
    grad = Image.new("L", (S, S), 255)
    dg = ImageDraw.Draw(grad)
    for y in range(S):
        t = min(max((y - 4 * u) / (24 * u), 0), 1)
        dg.line([(0, y), (S, y)], fill=int(255 - 18 * t))
    body = Image.new("RGBA", (S, S), (255, 255, 255, 255))
    body.putalpha(grad)
    # 只填内部的白色，保留外环的深色描边
    out.paste(body, (0, 0), inner)

    # 内部线条
    lines = Image.new("RGBA", (S, S), (44, 44, 44, 255))
    lines.putalpha(internal)
    out.alpha_composite(lines)

    return out.resize((size, size), Image.BOX)


def main():
    for name, svg in SOURCES:
        for size in (32, 48):
            out = os.path.join(HERE, f"{name}_{size}.png")
            compose(os.path.join(HERE, svg), size).save(out)
            print(out)


if __name__ == "__main__":
    sys.exit(main())
