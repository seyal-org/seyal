#!/usr/bin/env python3
"""Deterministically draws the app icon (a rounded dark square with the "prompt S": a prompt and
cursor in the accent colour, and a white top line that turns the prompt into an S) using only
the standard library. No fonts, no external assets.

  make-icon.py [--beta|--dev] out.png [size]  PNG, rounded square (the macOS app icon; default size 1024)
  make-icon.py --svg out.svg           the same geometry as a scalable SVG (website favicon)
  make-icon.py --web-set DIR           the website set: favicon-32.png, favicon.png (48), apple-touch-icon.png (180, opaque),
                                       icon-192.png, icon-512.png, icon-maskable-512.png (full bleed), icon.svg
  make-icon.py --brand DIR             the logo on its own (square and round, SVG and 1024 PNG) and beside the name, for dark
                                       and light backgrounds
"""
import os, struct, sys, zlib

# Geometry in units of the icon size, shared by the PNG and SVG outputs.
INSET, RADIUS = 0.06, 0.22
# The mark is designed on a 100 unit grid and drawn at 88 percent of the icon.
def _p(x, y):
    return (round((6 + .88 * x) / 100, 4), round((6 + .88 * y) / 100, 4))

TOP_LINE = (_p(60, 19), _p(30, 39))
PROMPT = (_p(30, 39), _p(60, 60), _p(30, 81))
CURSOR = (_p(66, 81), _p(82, 81))
STROKE = 12.5 * .88 / 100                   # round caps and joins
MASKABLE_SCALE = .88                        # keeps the cursor inside the 80 percent safe circle
WHITE = (255, 255, 255)
# The round logo: the same mark, centred on its own bounds (the square icon keeps its cursor to the
# right of centre, which a circle would show) and drawn at 90 percent.
ROUND_SCALE = .9
ROUND_CENTRE = ((PROMPT[0][0] - STROKE / 2 + CURSOR[1][0] + STROKE / 2) / 2,
                (TOP_LINE[0][1] - STROKE / 2 + CURSOR[1][1] + STROKE / 2) / 2)
GLYPH = (120, 220, 170)
DEV_GLYPH = (240, 180, 80)
BETA_GLYPH = (130, 170, 255)
TOP, BOTTOM = (24, 28, 42), (42, 48, 72)    # vertical gradient, top to bottom

def _colour(y):
    return (24 + int(18 * y), 28 + int(20 * y), 42 + int(30 * y))

def png_bytes(n, maskable=False, circle_safe=False, circle=False):
    """maskable: full-bleed square (no rounded corners, no transparent edge) for OS-applied masks.
    circle_safe: shrink the mark for masks that may crop to a circle.
    circle: the round logo, a full-width disc on a transparent background."""
    def inside(x, y):  # rounded square
        if maskable:
            return True
        if circle:
            return (x - n / 2) ** 2 + (y - n / 2) ** 2 <= (n / 2) ** 2
        r = n * RADIUS; m = n * INSET
        cx = min(max(x, m + r), n - m - r); cy = min(max(y, m + r), n - m - r)
        return (x - cx) ** 2 + (y - cy) ** 2 <= r * r
    k = ROUND_SCALE if circle else MASKABLE_SCALE if circle_safe else 1
    ox, oy = ROUND_CENTRE if circle else (.5, .5)
    def place(p):  # unit coordinates to pixels
        return ((.5 + (p[0] - ox) * k) * n, (.5 + (p[1] - oy) * k) * n)
    half = STROKE * k * n / 2
    def segments(points):
        return [(place(a), place(b)) for a, b in zip(points, points[1:])]
    layers = ((WHITE, segments(TOP_LINE)), (GLYPH, segments(PROMPT)), (GLYPH, segments(CURSOR)))
    def coverage(x, y, segs):  # antialiased: 1 inside the stroke, fading over one pixel at its edge
        best = 0
        for (ax, ay), (bx, by) in segs:
            dx, dy = bx - ax, by - ay
            t = max(0, min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)))
            d = ((x - ax - t * dx) ** 2 + (y - ay - t * dy) ** 2) ** .5
            best = max(best, min(1, half + .5 - d))
        return best
    rows = []
    for j in range(n):
        row = bytearray([0])
        for i in range(n):
            cov = 0
            for sy in (0.25, 0.75):          # 2x2 supersampling of the square's edge
                for sx in (0.25, 0.75):
                    if inside(i + sx, j + sy):
                        cov += 1
            if cov == 0:
                row += bytes((0, 0, 0, 0)); continue
            col = _colour((j + .5) / n)
            for ink, segs in layers:
                c = coverage(i + .5, j + .5, segs)
                if c > 0:
                    col = tuple(int(round(u + (v - u) * c)) for u, v in zip(col, ink))
            row += bytes(col) + bytes((255 * cov // 4,))
        rows.append(bytes(row))
    raw = b"".join(rows)
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)) \
        + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")

def svg_text(circle=False):
    s = 1024
    f = lambda v: f"{v * s:g}"
    hex_ = lambda c: "#%02x%02x%02x" % c
    def path(points, ink):
        d = "M" + "L".join(f"{f(x)} {f(y)}" for x, y in points)
        return (f'<path d="{d}" fill="none" stroke="{hex_(ink)}" stroke-width="{f(STROKE)}" '
                'stroke-linecap="round" stroke-linejoin="round"/>\n')
    mark = path(TOP_LINE, WHITE) + path(PROMPT, GLYPH) + path(CURSOR, GLYPH)
    tile = (f'<rect x="{f(INSET)}" y="{f(INSET)}" width="{f(1 - 2 * INSET)}" height="{f(1 - 2 * INSET)}" '
            f'rx="{f(RADIUS)}" fill="url(#g)"/>\n')
    if circle:
        tile = f'<circle cx="{f(.5)}" cy="{f(.5)}" r="{f(.5)}" fill="url(#g)"/>\n'
        ox, oy = ROUND_CENTRE
        mark = (f'<g transform="translate({f(.5)} {f(.5)}) scale({ROUND_SCALE}) translate({f(-ox)} {f(-oy)})">\n'
                f'{mark}</g>\n')
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {s} {s}" width="{s}" height="{s}">\n'
        f'<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{hex_(TOP)}"/>'
        f'<stop offset="1" stop-color="{hex_(BOTTOM)}"/></linearGradient></defs>\n'
        + tile + mark +
        '</svg>\n'
    )

# The name beside the icon uses the website's monospace stack, so the letter shapes follow the machine
# that renders it; textLength keeps the width the same everywhere.
MONO = "ui-monospace, 'SF Mono', SFMono-Regular, Menlo, Monaco, Consolas, monospace"
NAME_INK = {"dark": "#ececf0", "light": "#1c1c1f"}     # the website's text colours

def lockup_svg(background):
    """The icon with "seyal" to its right, for a `background` of "dark" or "light"."""
    tile = 1 - 2 * INSET
    height, gap, width = 160, 51, 548
    mark = svg_text().split("\n", 1)[1].rsplit("</svg>", 1)[0]
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" '
        'role="img" aria-label="Seyal">\n<title>Seyal</title>\n'
        f'<g transform="scale({height / (1024 * tile):.6f}) translate({-1024 * INSET:g} {-1024 * INSET:g})">\n{mark}</g>\n'
        f'<text x="{height + gap}" y="114" font-family="{MONO}" font-size="112" font-weight="600" '
        f'textLength="{width - height - gap}" lengthAdjust="spacingAndGlyphs" fill="{NAME_INK[background]}">seyal</text>\n'
        '</svg>\n'
    )

def main(argv):
    global GLYPH
    palettes = {"--beta": BETA_GLYPH, "--dev": DEV_GLYPH}
    if argv and argv[0] in palettes:
        GLYPH, argv = palettes[argv[0]], argv[1:]
    if argv[:1] == ["--svg"]:
        open(argv[1], "w").write(svg_text())
    elif argv[:1] == ["--brand"]:
        d = argv[1]; os.makedirs(d, exist_ok=True)
        open(os.path.join(d, "seyal-logo.svg"), "w").write(svg_text())
        open(os.path.join(d, "seyal-logo-1024.png"), "wb").write(png_bytes(1024))
        open(os.path.join(d, "seyal-logo-round.svg"), "w").write(svg_text(circle=True))
        open(os.path.join(d, "seyal-logo-round-1024.png"), "wb").write(png_bytes(1024, circle=True))
        for background in NAME_INK:
            open(os.path.join(d, f"seyal-logo-name-on-{background}.svg"), "w").write(lockup_svg(background))
    elif argv[:1] == ["--web-set"]:
        d = argv[1]; os.makedirs(d, exist_ok=True)
        for name, size, maskable in (("favicon-32.png", 32, False), ("favicon.png", 48, False),
                                     ("apple-touch-icon.png", 180, True),
                                     ("icon-192.png", 192, False), ("icon-512.png", 512, False),
                                     ("icon-maskable-512.png", 512, True)):
            open(os.path.join(d, name), "wb").write(
                png_bytes(size, maskable, circle_safe="maskable" in name))
        open(os.path.join(d, "icon.svg"), "w").write(svg_text())
    else:
        open(argv[0], "wb").write(png_bytes(int(argv[1]) if len(argv) > 1 else 1024))

main(sys.argv[1:])
