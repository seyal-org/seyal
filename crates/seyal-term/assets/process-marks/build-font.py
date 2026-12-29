# /// script
# requires-python = ">=3.10"
# dependencies = ["fonttools==4.61.1", "skia-pathops==0.9.1"]
# ///
"""Build the two-glyph chrome font. Run with uv run build-font.py."""
from math import pi
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.misc.transform import Identity
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import SVGPath
from pathops import FillType, LineCap, LineJoin, Path as Outline, PathOp, op


HERE = Path(__file__).resolve().parent
UNITS = 1000


def artwork(name):
    svg = SVGPath(filename=HERE / f"{name}.svg")
    if name == "git":
        # The source translates and rotates the path -45°. Centering below
        # supplies the translation in font units.
        svg.root[0].attrib.pop("transform")
        svg.transform = Identity.rotate(-pi / 4)
        return svg
    # Rust's outer gear is stroked on top of its fill. Convert that stroke to
    # an outline and union it with the inner badge before making a font glyph.
    inner, gear = [Outline(), Outline()]
    for element, outline in zip(svg.root, (inner, gear), strict=True):
        layer = SVGPath.fromstring(f'<svg xmlns="http://www.w3.org/2000/svg"><path d="{element.get("d")}"/></svg>')
        layer.draw(outline.getPen())
    inner.fillType = FillType.EVEN_ODD
    gear.fillType = FillType.EVEN_ODD
    stroke = Outline(gear)
    stroke.stroke(3, LineCap.ROUND_CAP, LineJoin.ROUND_JOIN, 4)
    stroke.convertConicsToQuads(0.05)

    outline = op(op(inner, gear, PathOp.UNION), stroke, PathOp.UNION)
    outline.convertConicsToQuads(0.05)
    return outline


def glyph(name):
    source = artwork(name)
    bounds = BoundsPen(None)
    source.draw(bounds)
    xmin, ymin, xmax, ymax = bounds.bounds
    scale = 960 / max(xmax - xmin, ymax - ymin)
    dx = (UNITS - scale * (xmin + xmax)) / 2
    dy = (UNITS + scale * (ymin + ymax)) / 2
    pen = TTGlyphPen(None)
    source.draw(TransformPen(Cu2QuPen(pen, max_err=1, reverse_direction=True),
                             (scale, 0, 0, -scale, dx, dy)))
    return pen.glyph()


font = FontBuilder(UNITS, isTTF=True)
marks = {0xE000: "git", 0xE001: "rust"}
glyphs = {".notdef": TTGlyphPen(None).glyph(), **{name: glyph(name) for name in marks.values()}}
font.setupGlyphOrder(list(glyphs))
font.setupCharacterMap(marks)
font.setupGlyf(glyphs)
font.setupHorizontalMetrics({name: (UNITS, getattr(outline, "xMin", 0)) for name, outline in glyphs.items()})
font.setupHorizontalHeader(ascent=UNITS, descent=0)
font.setupNameTable({
    "familyName": "Seyal Process Marks",
    "styleName": "Regular",
    "uniqueFontIdentifier": "Seyal Process Marks 1.0",
    "fullName": "Seyal Process Marks",
    "psName": "SeyalProcessMarks-Regular",
})
font.setupOS2(sTypoAscender=UNITS, sTypoDescender=0, sTypoLineGap=0, usWinAscent=UNITS, usWinDescent=0)
font.setupPost()
font.font.recalcTimestamp = False
font.font["head"].created = font.font["head"].modified = 3660681600
font.save(HERE / "process-marks.ttf")
