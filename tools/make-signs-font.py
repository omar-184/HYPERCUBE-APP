#!/usr/bin/env python3
"""Makes crates/hc-pdf/fonts/HypercubeSigns-Regular.ttf: one small font with
the signs and letters the built-in PDF fonts lack (Greek, Cyrillic, more
Latin letters, arrows, maths, ticks), from Noto Sans, Noto Sans Math, Noto
Sans Symbols and Noto Sans Symbols 2 (SIL Open Font License 1.1).

usage: pip install fonttools; make-signs-font.py FOLDER_WITH_THE_NOTO_FILES OUT
"""
import sys
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

PARTS = [
    ("NotoSans.ttf", [(0x20, 0x7E), (0xA0, 0x24F), (0x300, 0x36F), (0x370, 0x3FF),
                      (0x400, 0x4FF), (0x1E00, 0x1EFF), (0x2000, 0x206F),
                      (0x2070, 0x209F), (0x20A0, 0x20BF), (0x2100, 0x218B)]),
    ("NotoSansMath.ttf", [(0x2190, 0x21FF), (0x2200, 0x22FF), (0x2300, 0x2311),
                          (0x25A0, 0x25FF), (0x2070, 0x209F), (0x2032, 0x2037),
                          (0x27C0, 0x27FF), (0x2A7D, 0x2A7E)]),
    ("NotoSansSymbols2.ttf", [(0x2600, 0x2613), (0x26A0, 0x26A1), (0x2705, 0x2718), (0x2794, 0x27BE), (0x25A0, 0x25FF)]),
    ("NotoSansSymbols.ttf", [(0x2600, 0x26FF)]),
]

source, out = Path(sys.argv[1]), Path(sys.argv[2])
order, cmap, glyphs, widths = [".notdef"], {}, {}, {}


def take(font, name, new):
    """Copies one glyph, with any glyphs it is built from drawn in."""
    shapes = font.getGlyphSet()
    flat = DecomposingRecordingPen(shapes)
    shapes[name].draw(flat)
    pen = TTGlyphPen(None)
    flat.replay(pen)
    glyphs[new] = pen.glyph()
    widths[new] = font["hmtx"][name][0]


for part, (name, ranges) in enumerate(PARTS):
    font = TTFont(source / name)
    assert font["head"].unitsPerEm == 1000, name
    if part == 0:
        take(font, ".notdef", ".notdef")
    have = font.getBestCmap()
    seen = {}
    for code in sorted({c for a, b in ranges for c in range(a, b + 1)} & set(have) - set(cmap)):
        old = have[code]
        if old not in seen:
            seen[old] = f"u{code:04X}"
            take(font, old, seen[old])
            order.append(seen[old])
        cmap[code] = seen[old]

made = FontBuilder(1000, isTTF=True)
made.setupGlyphOrder(order)
made.setupCharacterMap(cmap)
made.setupGlyf(glyphs)
table = made.font["glyf"]
made.setupHorizontalMetrics({g: (widths[g], getattr(table[g], "xMin", 0)) for g in order})
made.setupHorizontalHeader(ascent=1069, descent=-293)
made.setupNameTable({
    "copyright": "Copyright 2022 The Noto Project Authors (https://github.com/notofonts)",
    "familyName": "Hypercube Signs",
    "styleName": "Regular",
    "uniqueFontIdentifier": "Hypercube Signs Regular",
    "fullName": "Hypercube Signs",
    "psName": "HypercubeSigns-Regular",
    "licenseDescription": "SIL Open Font License, Version 1.1",
    "licenseInfoURL": "https://openfontlicense.org",
})
made.setupOS2(sTypoAscender=1069, sTypoDescender=-293, usWinAscent=1069, usWinDescent=293, fsType=0)
made.setupPost(keepGlyphNames=False)
made.save(out)
print(out, out.stat().st_size, "bytes,", len(cmap), "letters")
