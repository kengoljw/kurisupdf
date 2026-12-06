"""Tabler 图标 SVG → 光标用的位图遮罩（迷你 SVG 路径解析 + 描边光栅化）。"""

import math
import re


def parse_path(d):
    """把 SVG path 的 d 解析成若干条折线（只处理常见命令，够 Tabler 用）。"""
    tokens = re.findall(r"[MmLlHhVvCcSsQqTtAaZz]|-?\d*\.?\d+(?:[eE][-+]?\d+)?", d)
    i = 0
    contours = []
    cur = []
    x = y = 0.0
    start = (0.0, 0.0)
    cmd = None

    def num():
        nonlocal i
        v = float(tokens[i])
        i += 1
        return v

    def arc_to(p0, rx, ry, phi, large, sweep, p1, steps=24):
        # 圆形/椭圆弧采样（Tabler 里只用到 rx==ry 的圆弧）
        (x0, y0), (x1, y1) = p0, p1
        if abs(x0 - x1) < 1e-9 and abs(y0 - y1) < 1e-9:
            return []
        rx, ry = abs(rx), abs(ry)
        phi = math.radians(phi)
        cos_p, sin_p = math.cos(phi), math.sin(phi)
        dx2, dy2 = (x0 - x1) / 2, (y0 - y1) / 2
        x1p = cos_p * dx2 + sin_p * dy2
        y1p = -sin_p * dx2 + cos_p * dy2
        # 修正半径
        lam = (x1p**2) / (rx**2) + (y1p**2) / (ry**2)
        if lam > 1:
            s = math.sqrt(lam)
            rx, ry = rx * s, ry * s
        num_ = max(rx**2 * ry**2 - rx**2 * y1p**2 - ry**2 * x1p**2, 0.0)
        den = rx**2 * y1p**2 + ry**2 * x1p**2
        coef = math.sqrt(num_ / den) if den else 0.0
        if large == sweep:
            coef = -coef
        cxp = coef * rx * y1p / ry
        cyp = -coef * ry * x1p / rx
        cx = cos_p * cxp - sin_p * cyp + (x0 + x1) / 2
        cy = sin_p * cxp + cos_p * cyp + (y0 + y1) / 2
        def ang(ux, uy):
            return math.atan2(uy, ux)
        t1 = ang((x1p - cxp) / rx, (y1p - cyp) / ry)
        t2 = ang((-x1p - cxp) / rx, (-y1p - cyp) / ry)
        dth = t2 - t1
        if sweep and dth < 0:
            dth += 2 * math.pi
        elif not sweep and dth > 0:
            dth -= 2 * math.pi
        pts = []
        for k in range(1, steps + 1):
            t = t1 + dth * k / steps
            px = cos_p * rx * math.cos(t) - sin_p * ry * math.sin(t) + cx
            py = sin_p * rx * math.cos(t) + cos_p * ry * math.sin(t) + cy
            pts.append((px, py))
        return pts

    while i < len(tokens):
        t = tokens[i]
        if re.match(r"[A-Za-z]", t):
            cmd = t
            i += 1
        # 无参数命令
        if cmd in ("Z", "z"):
            if len(cur) > 1:
                cur.append(start)
                contours.append(cur)
            cur = []
            x, y = start
            cmd = None
            continue

        rel = cmd.islower()
        c = cmd.upper()
        if c == "M":
            nx, ny = num(), num()
            if rel:
                nx, ny = x + nx, y + ny
            if len(cur) > 1:
                contours.append(cur)
            cur = [(nx, ny)]
            x, y = nx, ny
            start = (nx, ny)
            cmd = "l" if rel else "L"
        elif c == "L":
            nx, ny = num(), num()
            if rel:
                nx, ny = x + nx, y + ny
            cur.append((nx, ny))
            x, y = nx, ny
        elif c == "H":
            nx = num()
            if rel:
                nx += x
            cur.append((nx, y))
            x = nx
        elif c == "V":
            ny = num()
            if rel:
                ny += y
            cur.append((x, ny))
            y = ny
        elif c == "C":
            x1, y1, x2, y2, nx, ny = (num() for _ in range(6))
            if rel:
                x1, y1, x2, y2, nx, ny = x + x1, y + y1, x + x2, y + y2, x + nx, y + ny
            for k in range(1, 13):
                tt = k / 12
                mt = 1 - tt
                cur.append(
                    (
                        mt**3 * x + 3 * mt * mt * tt * x1 + 3 * mt * tt * tt * x2 + tt**3 * nx,
                        mt**3 * y + 3 * mt * mt * tt * y1 + 3 * mt * tt * tt * y2 + tt**3 * ny,
                    )
                )
            x, y = nx, ny
        elif c == "Q":
            qx, qy, nx, ny = (num() for _ in range(4))
            if rel:
                qx, qy, nx, ny = x + qx, y + qy, x + nx, y + ny
            for k in range(1, 13):
                tt = k / 12
                mt = 1 - tt
                cur.append(
                    (
                        mt * mt * x + 2 * mt * tt * qx + tt * tt * nx,
                        mt * mt * y + 2 * mt * tt * qy + tt * tt * ny,
                    )
                )
            x, y = nx, ny
        elif c == "A":
            rx, ry, rot, large, sweep, nx, ny = (num() for _ in range(7))
            if rel:
                nx, ny = x + nx, y + ny
            cur.extend(arc_to((x, y), rx, ry, rot, int(large), int(sweep), (nx, ny)))
            x, y = nx, ny
        else:
            i += 1
    if len(cur) > 1:
        contours.append(cur)
    return contours


def stroke_mask(svg_path, size, stroke_scale=1.0, margin=1.0):
    """把 SVG 里的描边画成 size×size 遮罩（白=墨）。"""
    from PIL import Image, ImageDraw

    text = open(svg_path, encoding="utf-8").read()
    vb = re.search(r'viewBox="([\d.\- ]+)"', text)
    vx, vy, vw, vh = [float(v) for v in vb.group(1).split()] if vb else (0, 0, 24, 24)
    sw = re.search(r'stroke-width="([\d.]+)"', text)
    stroke_w = float(sw.group(1)) if sw else 2.0

    ds = re.findall(r'<path[^>]*\bd="([^"]+)"', text)
    ds = [d for d in ds if not d.strip().startswith("M0 0h24v24H0z")]

    scale = (size - 2 * margin) / max(vw, vh)
    ox = (size - vw * scale) / 2 - vx * scale
    oy = (size - vh * scale) / 2 - vy * scale
    w = max(1, int(round(stroke_w * scale * stroke_scale)))

    m = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(m)
    for path in ds:
        for contour in parse_path(path):
            pts = [(px * scale + ox, py * scale + oy) for px, py in contour]
            if len(pts) > 1:
                d.line(pts, fill=255, width=w, joint="curve")
            r = w / 2
            for (px, py) in (pts[0], pts[-1]):
                d.ellipse([px - r, py - r, px + r, py + r], fill=255)
    return m, scale
