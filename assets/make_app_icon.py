"""生成 KURISUpdf 的应用图标：一张图纸 + 一条尺寸线。

想表达的就两件事：它是看**图纸**的，它的本事是**量**和**标**。
所以图形只用两个元素——折了角的纸、横跨纸面的一条双箭头尺寸线，
外加一个红点当"标注"，保证 16px 下还认得出来。

配色取自程序自己的栗色主题（theme.rs）：深栗 #7A3A1E → 亮栗 #C87A4E，
纸面用画布那种米色 #F7EDE1，标注红 #C0392B。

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

from PIL import Image, ImageDraw, ImageFilter

# 栗色主题（theme.rs 里的 CHESTNUT_DEEP / CHESTNUT_BRIGHT 一系）
BG_FROM = (0x5A, 0x27, 0x12)   # 深栗（左上）
BG_TO = (0xC8, 0x7A, 0x4E)     # 亮栗（右下）
PAPER = (0xF7, 0xED, 0xE1)     # 纸面：画布米色
PAPER_FOLD = (0xE3, 0xD2, 0xBC)  # 折角背面
INK = (0x6B, 0x35, 0x1A)       # 尺寸线：更深的栗（在米色上够对比）
MARK = (0xC0, 0x39, 0x2B)      # 标注红

SS = 16                        # 超采样倍数
RADIUS_RATIO = 0.225           # 圆角（Windows 磁贴那种 squircle 感）
SIZES = [16, 24, 32, 48, 64, 96, 128, 256]


def gradient(size):
    """135° 线性渐变（逐像素，浮点算完再取整）。"""
    img = Image.new("RGB", (size, size))
    px = img.load()
    denom = 2.0 * (size - 1) if size > 1 else 1.0
    for y in range(size):
        for x in range(size):
            t = (x + y) / denom
            # 轻微伽马，让渐变中间不至于发灰
            t = t ** 1.08
            px[x, y] = (
                int(round(BG_FROM[0] + (BG_TO[0] - BG_FROM[0]) * t)),
                int(round(BG_FROM[1] + (BG_TO[1] - BG_FROM[1]) * t)),
                int(round(BG_FROM[2] + (BG_TO[2] - BG_FROM[2]) * t)),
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


def draw_icon(big):
    """在 big×big 的画布上画图标（返回 RGBA）。所有尺寸都按比例算。"""
    n = float(big)

    # --- 底：圆角渐变方块
    grad = gradient(big).convert("RGBA")
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [0, 0, big - 1, big - 1], radius=int(round(n * RADIUS_RATIO)), fill=255
    )
    icon = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    icon.paste(grad, (0, 0), mask)

    # 顶部一道极淡的内高光，让方块不那么平
    hi = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    ImageDraw.Draw(hi).rounded_rectangle(
        [int(n * 0.02), int(n * 0.02), big - int(n * 0.02), int(n * 0.30)],
        radius=int(round(n * RADIUS_RATIO)),
        fill=(255, 255, 255, 26),
    )
    icon.alpha_composite(Image.composite(hi, Image.new("RGBA", (big, big), (0, 0, 0, 0)), mask))

    # --- 纸：横向一张，右上角折起
    left, right = n * 0.150, n * 0.850
    top, bottom = n * 0.210, n * 0.790
    rad = n * 0.030
    fold = n * 0.140          # 折角边长

    # 影子：先画一张整块的，模糊后垫在纸下面
    shadow = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle(
        [left, top + n * 0.022, right, bottom + n * 0.022],
        radius=rad,
        fill=(40, 16, 6, 90),
    )
    shadow = shadow.filter(ImageFilter.GaussianBlur(n * 0.022))
    icon.alpha_composite(shadow)

    # 纸面：右上角**真的切掉**一块（用蒙版，不是盖一层透明色——PIL 里那样等于没画）
    paper_mask = Image.new("L", (big, big), 0)
    pmd = ImageDraw.Draw(paper_mask)
    pmd.rounded_rectangle([left, top, right, bottom], radius=rad, fill=255)
    pmd.polygon(
        [
            (right - fold, top - n * 0.02),
            (right + n * 0.02, top - n * 0.02),
            (right + n * 0.02, top + fold - n * 0.02),
        ],
        fill=0,
    )
    paper = Image.new("RGBA", (big, big), PAPER + (255,))
    icon.paste(paper, (0, 0), paper_mask)
    # 翻起的折角：一小块比纸略深的三角，贴着切口
    flap = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    ImageDraw.Draw(flap).polygon(
        [
            (right - fold, top),
            (right - fold, top + fold),
            (right, top + fold),
        ],
        fill=PAPER_FOLD + (235,),
    )
    icon.alpha_composite(flap)

    # --- 尺寸线：横跨纸面的一条双箭头（"量"这件事最通用的记法）
    cy = n * 0.600
    x0, x1 = left + n * 0.090, right - n * 0.090
    w = n * 0.046
    head = n * 0.098          # 箭头长
    half = n * 0.048          # 箭头半高

    d = ImageDraw.Draw(icon)
    d.line([(x0 + head * 0.5, cy), (x1 - head * 0.5, cy)],
           fill=INK + (255,), width=int(round(w)))
    d.polygon([(x0, cy), (x0 + head, cy - half), (x0 + head, cy + half)], fill=INK + (255,))
    d.polygon([(x1, cy), (x1 - head, cy - half), (x1 - head, cy + half)], fill=INK + (255,))

    # --- 标注红点：纸面右上角，一眼看出"这是被标过的图"
    r = n * 0.058
    cx, cyy = right - n * 0.165, top + n * 0.175
    d.ellipse([cx - r, cyy - r, cx + r, cyy + r], fill=MARK + (255,))
    # 红点外一圈淡光晕，避免小尺寸下糊成一团
    halo = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    ImageDraw.Draw(halo).ellipse(
        [cx - r * 1.9, cyy - r * 1.9, cx + r * 1.9, cyy + r * 1.9],
        fill=MARK + (40,),
    )
    halo = halo.filter(ImageFilter.GaussianBlur(n * 0.012))
    out = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    out.alpha_composite(halo)
    out.alpha_composite(icon)
    return out


def write_ico(path, frames, sizes):
    """自己拼 ICO：PIL 的 ICO 保存会把 256 那张缩放成所有尺寸，
    把按尺寸预渲染的清晰度全丢了（32px 以下尤其明显）。这里每档塞自己的 PNG。"""
    import struct

    blobs = []
    for s in sizes:
        buf = io.BytesIO()
        frames[s].save(buf, "PNG", optimize=True)
        blobs.append(buf.getvalue())

    header = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    entries = b""
    for s, blob in zip(sizes, blobs):
        w = 0 if s >= 256 else s
        h = 0 if s >= 256 else s
        entries += struct.pack("<BBBBHHII", w, h, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)

    with open(path, "wb") as f:
        f.write(header + entries + b"".join(blobs))


def render(size):
    return premultiplied_resize(draw_icon(size * SS), size)


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    frames = {}

    for s in SIZES:
        im = render(s)
        frames[s] = im
        im.save(os.path.join(here, "icon_%d.png" % s), "PNG")
    print("按尺寸写出 icon_{%s}.png" % ",".join(str(s) for s in SIZES))

    png_path = os.path.join(here, "icon.png")
    frames[256].save(png_path, "PNG")
    print("写出 %s（256×256）" % png_path)

    ico_path = os.path.join(here, "icon.ico")
    write_ico(ico_path, frames, SIZES)
    print("写出 %s（每档都是单独渲染的原图，不是 256 缩出来的）" % ico_path)

    # 预览：放大看锯齿 + 1:1 原尺寸，底色用程序的浅栗面板
    prev = Image.new("RGBA", (440, 300), (0xE7, 0xD3, 0xBE, 255))
    x = 12
    for s, scale in [(16, 4), (24, 4), (32, 3), (48, 2), (96, 1)]:
        im = frames[s].resize((s * scale, s * scale), Image.NEAREST)
        prev.alpha_composite(im, (x, 12))
        x += im.width + 12
    x = 12
    for s in SIZES:
        prev.alpha_composite(frames[s], (x, 210))
        x += s + 8
    prev_path = os.path.join(here, "_icon_preview.png")
    prev.save(prev_path)
    print("预览 %s" % prev_path)


if __name__ == "__main__":
    sys.exit(main())
