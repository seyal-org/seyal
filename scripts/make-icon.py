#!/usr/bin/env python3
"""Deterministically draws the app icon (a rounded dark square with a prompt chevron and cursor) using only
the standard library. No fonts, no external assets.

  make-icon.py [--dev] out.png [size]  PNG, rounded square (the macOS app icon; default size 1024)
  make-icon.py --svg out.svg           the same geometry as a scalable SVG (website favicon)
  make-icon.py --web-set DIR           the website set: favicon-32.png, apple-touch-icon.png (180, opaque),
                                       icon-192.png, icon-512.png, icon-maskable-512.png (full bleed), icon.svg
"""
import os, struct, sys, zlib

# Geometry in units of the icon size, shared by the PNG and SVG outputs.
INSET, RADIUS = 0.06, 0.22
CHEVRON = ((.30, .34), (.48, .50), (.30, .66))
CHEVRON_W = .075
CURSOR = (.54, .625, .72, .685)            # x0, y0, x1, y1
GLYPH = (120, 220, 170)
DEV_GLYPH = (240, 180, 80)
TOP, BOTTOM = (24, 28, 42), (42, 48, 72)    # vertical gradient, top to bottom

def _colour(y):
    return (24 + int(18 * y), 28 + int(20 * y), 42 + int(30 * y))

def png_bytes(n, maskable=False):
    """maskable: full-bleed square (no rounded corners, no transparent edge) for OS-applied masks."""
    def inside(x, y):  # rounded square
        if maskable:
            return True
        r = n * RADIUS; m = n * INSET
        cx = min(max(x, m + r), n - m - r); cy = min(max(y, m + r), n - m - r)
        return (x - cx) ** 2 + (y - cy) ** 2 <= r * r
    def seg(x, y, ax, ay, bx, by, w):
        dx, dy = bx - ax, by - ay
        t = max(0, min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)))
        return (x - ax - t * dx) ** 2 + (y - ay - t * dy) ** 2 <= (w / 2) ** 2
    rows = []
    for j in range(n):
        row = bytearray([0])
        for i in range(n):
            cov = 0
            for sy in (0.25, 0.75):          # 2x2 supersampling
                for sx in (0.25, 0.75):
                    x, y = (i + sx) / n, (j + sy) / n
                    X, Y = x * n, y * n
                    if inside(X, Y):
                        cov += 1
            if cov == 0:
                row += bytes((0, 0, 0, 0)); continue
            x, y = (i + .5) / n, (j + .5) / n
            col = _colour(y)
            u = n
            (ax, ay), (bx, by), (cx, cy) = CHEVRON
            if seg(x * u, y * u, ax * u, ay * u, bx * u, by * u, CHEVRON_W * u) or \
               seg(x * u, y * u, bx * u, by * u, cx * u, cy * u, CHEVRON_W * u) or \
               (CURSOR[0] * u <= x * u <= CURSOR[2] * u and CURSOR[1] * u <= y * u <= CURSOR[3] * u):
                col = GLYPH
            row += bytes(col) + bytes((255 * cov // 4,))
        rows.append(bytes(row))
    raw = b"".join(rows)
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)) \
        + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")

def svg_text():
    s = 1024
    f = lambda v: f"{v * s:g}"
    hex_ = lambda c: "#%02x%02x%02x" % c
    (ax, ay), (bx, by), (cx, cy) = CHEVRON
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {s} {s}" width="{s}" height="{s}">\n'
        f'<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{hex_(TOP)}"/>'
        f'<stop offset="1" stop-color="{hex_(BOTTOM)}"/></linearGradient></defs>\n'
        f'<rect x="{f(INSET)}" y="{f(INSET)}" width="{f(1 - 2 * INSET)}" height="{f(1 - 2 * INSET)}" rx="{f(RADIUS)}" fill="url(#g)"/>\n'
        f'<polyline points="{f(ax)},{f(ay)} {f(bx)},{f(by)} {f(cx)},{f(cy)}" fill="none" stroke="{hex_(GLYPH)}" '
        f'stroke-width="{f(CHEVRON_W)}" stroke-linecap="round" stroke-linejoin="round"/>\n'
        f'<rect x="{f(CURSOR[0])}" y="{f(CURSOR[1])}" width="{f(CURSOR[2] - CURSOR[0])}" height="{f(CURSOR[3] - CURSOR[1])}" fill="{hex_(GLYPH)}"/>\n'
        '</svg>\n'
    )

def main(argv):
    global GLYPH
    if argv[:1] == ["--dev"]:            # a development build's icon: amber, to tell the two apart
        GLYPH, argv = DEV_GLYPH, argv[1:]
    if argv[:1] == ["--svg"]:
        open(argv[1], "w").write(svg_text())
    elif argv[:1] == ["--web-set"]:
        d = argv[1]; os.makedirs(d, exist_ok=True)
        for name, size, maskable in (("favicon-32.png", 32, False), ("apple-touch-icon.png", 180, True),
                                     ("icon-192.png", 192, False), ("icon-512.png", 512, False),
                                     ("icon-maskable-512.png", 512, True)):
            open(os.path.join(d, name), "wb").write(png_bytes(size, maskable))
        open(os.path.join(d, "icon.svg"), "w").write(svg_text())
    else:
        open(argv[0], "wb").write(png_bytes(int(argv[1]) if len(argv) > 1 else 1024))

main(sys.argv[1:])
