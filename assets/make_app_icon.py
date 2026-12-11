"""生成 KURISUpdf 的应用图标：沿用 DSH 「Makise Kurisu」皮肤里的 Amadeus 徽记（字母 A）。

设计取自 dsh-skin-kurisu（lib/index.js 的 .badge 规则）：
  19×19、圆角 6px、linear-gradient(135deg, #e0919c, #3ed9c5)、白色粗体 A。

每个尺寸都**单独超采样渲染**（16×），再按预乘 alpha 降采样，
这样小尺寸（16/24/32）也不会糊、不会出现透明边的黑边。

输出：
  assets/icon_16.png … icon_256.png   按尺寸预渲染，界面按实际像素挑一张（清晰）
  assets/icon.png                     256×256（窗口图标，编进 exe）
  assets/icon.ico                     多尺寸（exe 资源 / 快捷方式）

用法：python assets/make_app_icon.py
"""

import io
import os
import struct
import sys

from PIL import Image, ImageDraw, ImageFont

# 皮肤里的两个品牌色：领带绯红 → Amadeus 青绿
C_START = (224, 145, 156)  # #e0919c
C_END = (62, 217, 197)     # #3ed9c5

SS = 16                     # 超采样倍数（小尺寸也要足够精细）
RADIUS_RATIO = 6 / 19       # 皮肤的 6px / 19px
GLYPH_RATIO = 0.665         # 字母占方块的比例
SIZES = [16, 24, 32, 48, 64, 96, 128, 256]

FONT_CANDIDATES = [
    r"C:\Windows\Fonts\consolab.ttf",   # Consolas Bold（皮肤用的等宽字体）
    r"C:\Windows\Fonts\arialbd.ttf",
    r"C:\Windows\Fonts\segoeuib.ttf",
]

_font_cache = {}


def load_font(px):
    if px in _font_cache:
        return _font_cache[px]
    font = None
    for path in FONT_CANDIDATES:
        if os.path.exists(path):
            font = ImageFont.truetype(path, px)
            break
    if font is None:
        font = ImageFont.load_default()
    _font_cache[px] = font
    return font


def gradient(size):
    """135° 线性渐变：左上 #e0919c → 右下 #3ed9c5（逐像素，浮点算完再取整）。"""
    img = Image.new("RGB", (size, size))
    px = img.load()
    denom = 2.0 * (size - 1) if size > 1 else 1.0
    for y in range(size):
        for x in range(size):
            t = (x + y) / denom
            px[x, y] = (
                int(round(C_START[0] + (C_END[0] - C_START[0]) * t)),
                int(round(C_START[1] + (C_END[1] - C_START[1]) * t)),
                int(round(C_START[2] + (C_END[2] - C_START[2]) * t)),
            )
    return img


def premultiplied_resize(img, size):
    """按预乘 alpha 缩放 RGBA，避免半透明边缘发黑/发灰。"""
    if img.size == (size, size):
        return img
    src = img.convert("RGBA")
    sw, sh = src.size
    spx = src.load()

    pre = Image.new("RGBA", (sw, sh), (0, 0, 0, 0))
    ppx = pre.load()
    for y in range(sh):
        for x in range(sw):
            cr, cg, cb, ca = spx[x, y]
            f = ca / 255.0
            ppx[x, y] = (int(cr * f), int(cg * f), int(cb * f), ca)

    small = pre.resize((size, size), Image.LANCZOS)
    kpx = small.load()

    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    opx = out.load()
    for y in range(size):
        for x in range(size):
            cr, cg, cb, ca = kpx[x, y]
            if ca == 0:
                opx[x, y] = (0, 0, 0, 0)
            else:
                f = 255.0 / ca
                opx[x, y] = (
                    min(255, int(round(cr * f))),
                    min(255, int(round(cg * f))),
                    min(255, int(round(cb * f))),
                    ca,
                )
    return out


def bleed_edges(img):
    """把半透明边缘像素的 RGB 换成邻近不透明像素的颜色（alpha 保持不变）。

    **为什么**：Lanczos 缩放有负瓣，边缘处预乘色会过冲；再除回 alpha 时，
    alpha 很小而色值被顶到 255，边缘就出现一圈白（在浅色背景上就是"白边"）。
    图标工具链的标准做法不是改 alpha，而是把颜色"渗"过去——只动 RGB，
    alpha 一像素不改，形状和抗锯齿完全不变。
    """
    w, h = img.size
    src = img.load()
    out = img.copy()
    dst = out.load()
    for y in range(h):
        for x in range(w):
            a = src[x, y][3]
            if a == 0 or a >= 250:
                continue
            acc = [0, 0, 0]
            n = 0
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    nx, ny = x + dx, y + dy
                    if 0 <= nx < w and 0 <= ny < h:
                        r, g, b, na = src[nx, ny]
                        if na >= 250:
                            acc[0] += r
                            acc[1] += g
                            acc[2] += b
                            n += 1
            if n:
                dst[x, y] = (acc[0] // n, acc[1] // n, acc[2] // n, a)
    return out


def write_ico(path, frames, sizes):
    """自己拼 ICO：PIL 的 ICO 保存会把 256 那张缩放成所有尺寸，
    把按尺寸预渲染的清晰度全丢掉（16/24/32 尤其明显）。这里每档塞自己的 PNG。"""
    blobs = []
    for s in sizes:
        buf = io.BytesIO()
        frames[s].save(buf, "PNG", optimize=True)
        blobs.append(buf.getvalue())

    header = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    entries = b""
    for s, blob in zip(sizes, blobs):
        wh = 0 if s >= 256 else s
        entries += struct.pack("<BBBBHHII", wh, wh, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)

    with open(path, "wb") as f:
        f.write(header + entries + b"".join(blobs))



def render(size):
    big = size * SS
    grad = gradient(big).convert("RGBA")

    # 圆角遮罩（先按 4 倍超采样画，再降采样，圆角才顺滑）
    mask_big = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask_big).rounded_rectangle(
        [0, 0, big - 1, big - 1], radius=int(round(big * RADIUS_RATIO)), fill=255
    )
    mask = mask_big.resize((size * 2, size * 2), Image.LANCZOS)

    icon_big = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    icon_big.paste(grad, (0, 0), mask_big)

    # 字母 A：白色，按字符墨迹盒做光学居中
    draw = ImageDraw.Draw(icon_big)
    font = load_font(int(round(big * GLYPH_RATIO)))
    box = draw.textbbox((0, 0), "A", font=font)
    tw, th = box[2] - box[0], box[3] - box[1]
    tx = (big - tw) / 2.0 - box[0]
    # 视觉重心略偏上一点点
    ty = (big - th) / 2.0 - box[1] - big * 0.012
    draw.text((tx, ty), "A", font=font, fill=(255, 255, 255, 255))

    return bleed_edges(premultiplied_resize(icon_big, size))


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    frames = {}

    for s in SIZES:
        im = render(s)
        frames[s] = im
        path = os.path.join(here, "icon_%d.png" % s)
        im.save(path, "PNG")
    print("按尺寸写出 icon_%s.png（%s）" % ("/icon_".join(["{%d}" % s for s in SIZES]),
                                          ", ".join(str(s) for s in SIZES)))

    # 256 作为「标准」图标名（窗口图标 / include_bytes!）
    png_path = os.path.join(here, "icon.png")
    frames[256].save(png_path, "PNG")
    print("写出 %s（256×256）" % png_path)

    ico_path = os.path.join(here, "icon.ico")
    write_ico(ico_path, frames, SIZES)
    print("写出 %s（每档都是单独渲染的原图，不是 256 缩出来的）" % ico_path)

    # 预览（1:1 + 放大，方便看锯齿）
    prev = Image.new("RGBA", (420, 300), (243, 233, 222, 255))
    x = 10
    for s, scale in [(16, 4), (24, 4), (32, 3), (48, 2), (96, 1)]:
        im = frames[s].resize((s * scale, s * scale), Image.NEAREST)
        prev.alpha_composite(im, (x, 10))
        x += im.width + 12
    # 1:1 原尺寸
    x = 10
    for s in SIZES:
        prev.alpha_composite(frames[s], (x, 200))
        x += s + 8
    prev_path = os.path.join(here, "_icon_preview.png")
    prev.save(prev_path)
    print("预览 %s" % prev_path)


if __name__ == "__main__":
    sys.exit(main())
