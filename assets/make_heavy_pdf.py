"""生成一张矢量密集的 A1 假图纸，用来量打开/缩放耗时。

用法：python assets/make_heavy_pdf.py <输出路径> [页数]
"""
import sys, random

W, H = 1684, 2384          # A1，单位 pt
def make(pages=1, lines=26000, seed=7):
    rnd = random.Random(seed)
    objs = []
    # 1: Catalog, 2: Pages, 3..: 每页 Page + Contents
    kids = " ".join(f"{3 + i * 2} 0 R" for i in range(pages))
    objs.append(f"<< /Type /Catalog /Pages 2 0 R >>")
    objs.append(f"<< /Type /Pages /Kids [{kids}] /Count {pages} >>")
    for i in range(pages):
        ops = []
        for _ in range(lines):
            x1, y1 = rnd.uniform(0, W), rnd.uniform(0, H)
            x2, y2 = x1 + rnd.uniform(-400, 400), y1 + rnd.uniform(-400, 400)
            ops.append(f"{x1:.1f} {y1:.1f} m {x2:.1f} {y2:.1f} l S")
        # 再加一批填充多边形，模拟填充
        for _ in range(200):
            cx, cy = rnd.uniform(0, W), rnd.uniform(0, H)
            pts = " ".join(f"{cx + rnd.uniform(-30,30):.1f} {cy + rnd.uniform(-30,30):.1f} l"
                           for _ in range(6))
            ops.append(f"0.85 0.85 0.85 rg {cx:.1f} {cy:.1f} m {pts} f")
        stream = "\n".join(ops).encode()
        objs.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] "
                    f"/Resources << >> /Contents {4 + i * 2} 0 R >>")
        objs.append((f"<< /Length {len(stream)} >>\nstream\n", stream, "\nendstream"))
    out = bytearray(b"%PDF-1.7\n")
    offs = []
    for n, o in enumerate(objs, start=1):
        offs.append(len(out))
        out += f"{n} 0 obj\n".encode()
        if isinstance(o, tuple):
            out += o[0].encode() + o[1] + o[2].encode()
        else:
            out += o.encode()
        out += b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objs)+1}\n0000000000 65535 f \n".encode()
    for off in offs:
        out += f"{off:010d} 00000 n \n".encode()
    out += (f"trailer\n<< /Size {len(objs)+1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").encode()
    return bytes(out)

if __name__ == "__main__":
    path = sys.argv[1] if len(sys.argv) > 1 else "heavy.pdf"
    pages = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    data = make(pages)
    open(path, "wb").write(data)
    print(f"{path}: {len(data)/1e6:.1f} MB, {pages} 页")
