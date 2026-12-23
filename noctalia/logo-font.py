"""Makes the font of the plugin from the logo of the program, because a bar widget can only draw text in theme colors.

    nix shell --impure --expr 'with import <nixpkgs> { }; python3.withPackages (p: [ p.fonttools ])' \
        -c python3 noctalia/logo-font.py

"a" and "b" are the two halves of the logo, which have a color each. "a" takes no room, so "ab" is the whole logo.
"""

import re
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

HERE = Path(__file__).parent
SOURCE = HERE.parent / "data/io.github.nixtify.nix_manager.svg"
TARGET = HERE / "nix-manager/fonts/logo.ttf"
CREDIT = "The NixOS logo by Simon Frankau, Tim Cuthbertson and Daniel Baker, CC BY 4.0, as a font."
EM = 1000

halves = [
    [[tuple(map(float, point.split())) for point in shape.split("L")] for shape in re.findall(r"M([^z]+)z", path)]
    for path in re.findall(r'<path [^>]*d="([^"]+)"', SOURCE.read_text())
]
points = [point for half in halves for shape in half for point in shape]
left, right = min(x for x, _ in points), max(x for x, _ in points)
bottom = max(y for _, y in points)
scale = EM / (right - left)
top = round((bottom - min(y for _, y in points)) * scale)


def draw(shapes=()):
    pen = TTGlyphPen(None)
    for shape in shapes:
        corners = [(round((x - left) * scale), round((bottom - y) * scale)) for x, y in shape]
        # Fonts fill what runs clockwise.
        area = sum(x * v - u * y for (x, y), (u, v) in zip(corners, corners[1:] + corners[:1]))
        corners = corners if area < 0 else corners[::-1]
        pen.moveTo(corners[0])
        for corner in corners[1:]:
            pen.lineTo(corner)
        pen.closePath()
    return pen.glyph()


font = FontBuilder(EM, isTTF=True)
font.setupGlyphOrder([".notdef", "a", "b"])
font.setupCharacterMap({ord("a"): "a", ord("b"): "b"})
font.setupGlyf({".notdef": draw(), "a": draw(halves[0]), "b": draw(halves[1])})
glyphs = font.font["glyf"]
font.setupHorizontalMetrics({name: (EM if name == "b" else 0, getattr(glyphs[name], "xMin", 0)) for name in glyphs.keys()})
font.setupHorizontalHeader(ascent=top, descent=0)
font.setupNameTable({"copyright": CREDIT, "familyName": "Nix Manager Logo", "styleName": "Regular"})
font.setupOS2(sTypoAscender=top, sTypoDescender=0, usWinAscent=top, usWinDescent=0)
font.setupPost()
font.font["head"].created = font.font["head"].modified = 0  # The same logo makes the same file.
font.font.recalcTimestamp = False
TARGET.parent.mkdir(exist_ok=True)
font.save(TARGET)
