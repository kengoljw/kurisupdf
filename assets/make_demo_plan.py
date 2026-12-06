"""生成 README 演示图用的底图：一张 A1 横版平面图 + 一张 A4 空白页。

底图是脚本画出来的纯矢量图形（我们自己画的，不涉及任何第三方图纸版权），
专门用来当标注模块的"施工图"背景。

用法：
    python assets/make_demo_plan.py
产出：
    assets/demo_plan.pdf    A1 横版（2384×1684 pt）：轴网、墙、门、楼梯、尺寸链、标题栏
    assets/demo_legend.pdf  A4 竖版（595×842 pt）：空白页，用来铺标注图例
"""

import io
import os

import pikepdf

HERE = os.path.dirname(os.path.abspath(__file__))

# ---------------------------------------------------------------- 画图小工具


class Ink:
    """把 PDF 内容流攒成字符串。坐标原点在左下，y 向上。"""

    def __init__(self):
        self.ops = []

    def _c(self, rgb):
        r, g, b = rgb
        self.ops.append(f"{r/255:.4f} {g/255:.4f} {b/255:.4f} RG")
        self.ops.append(f"{r/255:.4f} {g/255:.4f} {b/255:.4f} rg")

    def line(self, x1, y1, x2, y2, w=1.0, rgb=(40, 40, 40), dash=None):
        self._c(rgb)
        self.ops.append(f"{w:.2f} w")
        self.ops.append(dash if dash else "[] 0 d")
        self.ops.append(f"{x1:.2f} {y1:.2f} m {x2:.2f} {y2:.2f} l S")

    def rect(self, x, y, w, h, stroke=1.0, rgb=(30, 30, 30), fill=None, dash=None):
        if fill is not None:
            self._c(fill)
            self.ops.append(f"{x:.2f} {y:.2f} {w:.2f} {h:.2f} re f")
        if stroke:
            self._c(rgb)
            self.ops.append(f"{stroke:.2f} w")
            self.ops.append(dash if dash else "[] 0 d")
            self.ops.append(f"{x:.2f} {y:.2f} {w:.2f} {h:.2f} re S")

    def poly(self, pts, close=False, w=1.0, rgb=(30, 30, 30), fill=None, dash=None):
        if fill is not None:
            self._c(fill)
            self.ops.append(f"{pts[0][0]:.2f} {pts[0][1]:.2f} m")
            for x, y in pts[1:]:
                self.ops.append(f"{x:.2f} {y:.2f} l")
            self.ops.append("h f" if close else "f")
        self._c(rgb)
        self.ops.append(f"{w:.2f} w")
        self.ops.append(dash if dash else "[] 0 d")
        self.ops.append(f"{pts[0][0]:.2f} {pts[0][1]:.2f} m")
        for x, y in pts[1:]:
            self.ops.append(f"{x:.2f} {y:.2f} l")
        self.ops.append("h S" if close else "S")

    def circle(self, cx, cy, r, w=1.0, rgb=(30, 30, 30), fill=None):
        k = 0.5523 * r
        if fill is not None:
            self._c(fill)
        else:
            self._c(rgb)
        self.ops.append(f"{w:.2f} w")
        self.ops.append(f"{cx - r:.2f} {cy:.2f} m")
        self.ops.append(
            f"{cx - r:.2f} {cy + k:.2f} {cx - k:.2f} {cy + r:.2f} {cx:.2f} {cy + r:.2f} c"
        )
        self.ops.append(
            f"{cx + k:.2f} {cy + r:.2f} {cx + r:.2f} {cy + k:.2f} {cx + r:.2f} {cy:.2f} c"
        )
        self.ops.append(
            f"{cx + r:.2f} {cy - k:.2f} {cx + k:.2f} {cy - r:.2f} {cx:.2f} {cy - r:.2f} c"
        )
        self.ops.append(
            f"{cx - k:.2f} {cy - r:.2f} {cx - r:.2f} {cy - k:.2f} {cx - r:.2f} {cy:.2f} c"
        )
        self.ops.append("f" if fill is not None else "S")

    def arc(self, cx, cy, r, a0, a1, w=1.0, rgb=(30, 30, 30)):
        import math

        steps = 24
        self._c(rgb)
        self.ops.append(f"{w:.2f} w")
        for i in range(steps + 1):
            a = a0 + (a1 - a0) * i / steps
            x, y = cx + r * math.cos(a), cy + r * math.sin(a)
            self.ops.append(f"{x:.2f} {y:.2f} {'m' if i == 0 else 'l'}")
        self.ops.append("S")

    def text(self, x, y, s, size=12, rgb=(30, 30, 30)):
        self._c(rgb)
        self.ops.append(f"BT /F1 {size:.2f} Tf {x:.2f} {y:.2f} Td ({s}) Tj ET")

    def build(self):
        return "\n".join(self.ops).encode("latin-1")


def save(path, w, h, content):
    pdf = pikepdf.new()
    page = pdf.add_blank_page(page_size=(w, h))
    page.Contents = pdf.make_stream(content)
    page.Resources = pdf.make_indirect(
        pikepdf.Dictionary(
            Font=pikepdf.Dictionary(
                F1=pikepdf.Dictionary(
                    Type=pikepdf.Name.Font,
                    Subtype=pikepdf.Name.Type1,
                    BaseFont=pikepdf.Name.Helvetica,
                )
            )
        )
    )
    pdf.save(path, compress_streams=True, object_stream_mode=pikepdf.ObjectStreamMode.disable)


# ---------------------------------------------------------------- A1 平面图

W, H = 2384.0, 1684.0
XS = [260.0, 660.0, 1060.0, 1460.0, 1860.0]   # 轴网 A..E
YS = [380.0, 720.0, 1060.0, 1400.0]           # 轴网 1..4
GREY = (150, 150, 150)
THIN = (90, 90, 90)


def plan():
    p = Ink()

    # 图框
    p.rect(40, 40, W - 80, H - 80, stroke=2.0, rgb=(35, 35, 35))
    p.rect(56, 56, W - 112, H - 112, stroke=0.8, rgb=(120, 120, 120))

    # 轴网：虚线 + 端部圆圈编号
    for i, x in enumerate(XS):
        p.line(x, YS[0] - 20, x, YS[-1] + 60, 0.5, GREY, dash="[8 4 2 4] 0 d")
        p.circle(x, YS[-1] + 92, 26, 0.8, THIN)
        p.text(x - 4, YS[-1] + 86, "ABCDE"[i], 13)
    for j, y in enumerate(YS):
        p.line(XS[0] - 60, y, XS[-1] + 20, y, 0.5, GREY, dash="[8 4 2 4] 0 d")
        p.circle(XS[0] - 92, y, 26, 0.8, THIN)
        p.text(XS[0] - 96, y - 5, str(j + 1), 13)

    # 柱
    for x in XS:
        for y in YS:
            p.rect(x - 15, y - 15, 30, 30, 1.0, (20, 20, 20), fill=(60, 60, 60))

    # 外墙（双线）+ 内墙
    def wall_rect(x0, y0, x1, y1, t=9.0):
        p.rect(x0, y0, x1 - x0, y1 - y0, 1.4, (20, 20, 20))
        p.rect(x0 + t, y0 + t, x1 - x0 - 2 * t, y1 - y0 - 2 * t, 1.4, (20, 20, 20))

    wall_rect(XS[0], YS[0], XS[-1], YS[-1])
    # 内隔墙：两道竖墙 + 一道横墙（双线）
    for x in (1060.0, 1460.0):
        for dx in (-4.5, 4.5):
            p.line(x + dx, YS[0] + 9, x + dx, YS[-1] - 9, 1.2)
    for dy in (-4.5, 4.5):
        p.line(XS[0] + 9, 720 + dy, 1060.0, 720 + dy, 1.2)

    # 门洞 + 开启弧线
    for hx, hy, a0 in ((1060.0, 560.0, 0.0), (1060.0, 900.0, 0.0), (1460.0, 470.0, 1.5708)):
        p.rect(hx - 5, hy, 10, 84, 1.0, (255, 255, 255), fill=(255, 255, 255))
        p.line(hx, hy, hx, hy + 84, 1.0)
        p.arc(hx, hy + 84, 84, a0 - 1.5708, a0, 0.8, THIN)

    # 窗（双线 + 细线）
    for x0, x1 in ((360.0, 560.0), (1560.0, 1760.0)):
        p.rect(x0, YS[-1] - 12, x1 - x0, 12, 0.9, (255, 255, 255), fill=(255, 255, 255))
        for dy in (0.0, 4.0, 8.0):
            p.line(x0, YS[-1] - 12 + dy, x1, YS[-1] - 12 + dy, 0.8)

    # 楼梯：踏步 + 上行箭头
    sx0, sy0, sw, sh = 1500.0, 760.0, 300.0, 260.0
    p.rect(sx0, sy0, sw, sh, 1.0, (40, 40, 40))
    for k in range(1, 11):
        y = sy0 + sh * k / 11.0
        p.line(sx0, y, sx0 + sw, y, 0.7, THIN)
    p.line(sx0 + 40, sy0 + 20, sx0 + 40, sy0 + sh - 20, 1.0, (30, 30, 30))
    p.poly(
        [(sx0 + 40, sy0 + sh - 10), (sx0 + 32, sy0 + sh - 30), (sx0 + 48, sy0 + sh - 30)],
        close=True,
        w=0.8,
        fill=(30, 30, 30),
    )
    p.text(sx0 + 58, sy0 + sh * 0.5, "UP", 11)

    # 房间名
    p.text(430, 980, "LOBBY", 26)
    p.text(430, 940, "1F  MAIN ENTRANCE", 12, GREY)
    p.text(700, 500, "OFFICE A", 22)
    p.text(700, 465, "120 sqm", 12, GREY)
    p.text(1200, 1200, "MEETING", 22)
    p.text(1200, 1165, "36 sqm", 12, GREY)
    p.text(1620, 1240, "STAIR", 22)
    p.text(1620, 640, "SERVICE", 22)

    # 详图索引圈
    p.circle(430, 620, 68, 0.9, THIN)
    p.line(362, 620, 498, 620, 0.6, THIN)
    p.text(408, 660, "02", 13)
    p.text(408, 592, "A-301", 9)

    # 底部尺寸链
    dy = 300.0
    p.line(XS[0], dy, XS[-1], dy, 0.8, (40, 40, 40))
    for x in XS:
        p.line(x - 6, dy - 6, x + 6, dy + 6, 0.9, (40, 40, 40))
        p.line(x, dy - 14, x, dy + 20, 0.5, GREY)
    for i in range(len(XS) - 1):
        cx = (XS[i] + XS[i + 1]) * 0.5
        p.text(cx - 14, dy + 8, "7800", 12)

    # 标题栏
    tb_x, tb_y, tb_w, tb_h = 1860.0, 56.0, 468.0, 244.0
    p.rect(tb_x, tb_y, tb_w, tb_h, 1.6, (25, 25, 25))
    for k in range(1, 4):
        p.line(tb_x, tb_y + tb_h * k / 4.0, tb_x + tb_w, tb_y + tb_h * k / 4.0, 0.8, (60, 60, 60))
    p.line(tb_x + 150, tb_y, tb_x + 150, tb_y + tb_h, 0.8, (60, 60, 60))
    rows = [
        ("PROJECT", "DEMO PLAN"),
        ("DRAWING", "L1 PLAN"),
        ("SCALE", "1:100"),
        ("SHEET", "A-101"),
    ]
    for k, (k1, v1) in enumerate(rows):
        y = tb_y + tb_h * (3 - k) / 4.0 + tb_h / 8.0 + 3
        p.text(tb_x + 10, y, k1, 9, GREY)
        p.text(tb_x + 162, y, v1, 12)

    # 图名
    p.text(260, 1490, "L1 PLAN", 34)
    p.line(260, 1476, 560, 1476, 2.4, (30, 30, 30))

    return p.build()


# ---------------------------------------------------------------- A4 空白


def main():
    plan_path = os.path.join(HERE, "demo_plan.pdf")
    legend_path = os.path.join(HERE, "demo_legend.pdf")

    save(plan_path, W, H, plan())
    save(legend_path, 595.0, 842.0, Ink().build())

    for f in (plan_path, legend_path):
        print(f"{os.path.basename(f)}: {os.path.getsize(f)} 字节")


if __name__ == "__main__":
    main()
