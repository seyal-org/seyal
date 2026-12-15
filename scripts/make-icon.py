#!/usr/bin/env python3
"""Deterministically draws the app icon (a rounded dark square with a prompt chevron and cursor)
and writes it as a PNG using only the standard library. Usage: make-icon.py out.png [size]."""
import struct, sys, zlib

def png(path, n):
    def inside(x, y):  # rounded square
        r = n * 0.22; m = n * 0.06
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
            col = (24 + int(18 * y), 28 + int(20 * y), 42 + int(30 * y))
            u = n
            if seg(x * u, y * u, .30 * u, .34 * u, .48 * u, .50 * u, .075 * u) or \
               seg(x * u, y * u, .48 * u, .50 * u, .30 * u, .66 * u, .075 * u) or \
               (.54 * u <= x * u <= .72 * u and .625 * u <= y * u <= .685 * u):
                col = (120, 220, 170)
            row += bytes(col) + bytes((255 * cov // 4,))
        rows.append(bytes(row))
    raw = b"".join(rows)
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)) \
        + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(data)

png(sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 1024)
