#!/usr/bin/env python3
"""Draw the app's icon in every size and form, from the numbers below.

    python3 tools/make-icons.py        (needs Pillow)

The icon is a hypercube as it is usually drawn, a small square inside a big
one with the corners joined, with the small one turned: a sheet of paper in a
turning cube. The big square is the icon itself. Written here:

    crates/hc-app/icons/hypercube.svg        the drawing, also on Home
    crates/hc-app/icons/hypercube.png        the window's icon
    crates/hc-app/icons/hypercube.ico        Windows, 16 to 256 pixels
    crates/hc-app/icons/hypercube-mac.png    Mac, with the room macOS wants
    docs/assets/icon-one-colour.svg          for print, stamps, engraving
    android/app/src/main/res/drawable/       the launcher's icon and its
                                             one-colour form for themes

The name beside it (crates/hc-app/icons/name.svg) is drawn by hand.
"""

import math
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "crates/hc-app/icons"
DRAWABLE = ROOT / "android/app/src/main/res/drawable"

# The walls, from the top, as the clock goes. Light falls from above.
WALLS = ["#03D7E4", "#049BAC", "#014A59", "#006A7C"]
SHEET = "#FFFFFF"
SIDE = 256
ROUND = 57
TURN = 15
# Wide and tall. The smallest icons get a bigger sheet.
USUAL = (92, 122)
SMALL = (104, 136)


def sheet(size):
    """The four corners of the turned sheet, from the top start corner."""
    c, s = math.cos(math.radians(TURN)), math.sin(math.radians(TURN))
    w, h = size[0] / 2, size[1] / 2
    middle = SIDE / 2
    return [
        (middle + x * c - y * s, middle + x * s + y * c)
        for x, y in ((-w, -h), (w, -h), (w, h), (-w, h))
    ]


CORNERS = [(0, 0), (SIDE, 0), (SIDE, SIDE), (0, SIDE)]


def cross(a, b, c, d):
    """Where the line through a and b meets the line through c and d."""
    ux, uy, vx, vy = b[0] - a[0], b[1] - a[1], d[0] - c[0], d[1] - c[1]
    t = ((c[0] - a[0]) * vy - (c[1] - a[1]) * vx) / (ux * vy - uy * vx)
    return a[0] + ux * t, a[1] + uy * t


def seam(i, by, inner):
    """The line from corner i to the sheet, moved by `by` as the clock goes."""
    (ax, ay), (bx, by_) = CORNERS[i], inner[i]
    long = math.hypot(bx - ax, by_ - ay)
    nx, ny = (by_ - ay) / long * by, -(bx - ax) / long * by
    return (ax + nx, ay + ny), (bx + nx, by_ + ny)


def on_round(i, line, radius):
    """Where a seam leaves the icon: on the arc of corner i."""
    (ax, ay), (bx, by) = line
    cx = radius if CORNERS[i][0] == 0 else SIDE - radius
    cy = radius if CORNERS[i][1] == 0 else SIDE - radius
    long = math.hypot(bx - ax, by - ay)
    ux, uy = (bx - ax) / long, (by - ay) / long
    along = (cx - ax) * ux + (cy - ay) * uy
    off2 = (cx - ax - along * ux) ** 2 + (cy - ay - along * uy) ** 2
    t = along - math.sqrt(radius**2 - off2)
    return ax + t * ux, ay + t * uy


def num(v):
    # (adding 0 turns "-0" into "0")
    return f"{round(v, 2) + 0:.2f}".rstrip("0").rstrip(".")


def point(p):
    return f"{num(p[0])} {num(p[1])}"


def wall(i, before, after, under, inner, radius=ROUND, place=lambda p: p, scale=1.0):
    """Wall i as a path. Its two seams are moved in by `before` and `after`
    (out when below 0), its inner edge goes `under` the sheet."""
    j = (i + 1) % 4
    first, last = seam(i, before, inner), seam(j, -after, inner)
    (ax, ay), (bx, by) = inner[i], inner[j]
    long = math.hypot(bx - ax, by - ay)
    nx, ny = -(by - ay) / long * under, (bx - ax) / long * under
    edge = ((ax + nx, ay + ny), (bx + nx, by + ny))
    a, b = CORNERS[i], CORNERS[j]
    ux, uy = (b[0] - a[0]) / SIDE, (b[1] - a[1]) / SIDE
    r = num(radius * scale)
    return (
        f"M{point(place(on_round(i, first, radius)))}"
        f" A{r} {r} 0 0 1 {point(place((a[0] + ux * radius, a[1] + uy * radius)))}"
        f" L{point(place((b[0] - ux * radius, b[1] - uy * radius)))}"
        f" A{r} {r} 0 0 1 {point(place(on_round(j, last, radius)))}"
        f" L{point(place(cross(*last, *edge)))} L{point(place(cross(*first, *edge)))} Z"
    )


def polygon(points):
    return "M" + " L".join(point(p) for p in points) + " Z"


def colour_svg(size):
    inner = sheet(size)
    # Each wall reaches a little under the next, so no light shows between.
    parts = [
        f'<path fill="{WALLS[3]}" d="{wall(3, -1, -1, 1, inner)}"/>',
        f'<path fill="{WALLS[0]}" d="{wall(0, 0, -1, 1, inner)}"/>',
        f'<path fill="{WALLS[1]}" d="{wall(1, 0, -1, 1, inner)}"/>',
        f'<path fill="{WALLS[2]}" d="{wall(2, 0, 0, 1, inner)}"/>',
        f'<path fill="{SHEET}" d="{polygon(inner)}"/>',
    ]
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{SIDE}" height="{SIDE}"'
        f' viewBox="0 0 {SIDE} {SIDE}"><title>Hypercube</title>{"".join(parts)}</svg>\n'
    )


def one_colour(gap, **where):
    """The walls apart from each other; the sheet is the hole between them."""
    return " ".join(wall(i, gap / 2, gap / 2, 0, sheet(USUAL), **where) for i in range(4))


def raster(pixels, size, room=0.0, radius=ROUND):
    """The icon as a picture; `room` is the part left empty on each side."""
    fine = 8 if pixels >= 512 else 16
    whole = pixels * fine
    start = room * whole
    k = (whole - 2 * start) / SIDE
    im = Image.new("RGBA", (whole, whole))
    draw = ImageDraw.Draw(im)
    inner = sheet(size)

    def put(points, colour):
        draw.polygon([(start + x * k, start + y * k) for x, y in points], fill=colour)

    for i in range(4):
        j = (i + 1) % 4
        put([CORNERS[i], CORNERS[j], inner[j], inner[i]], WALLS[i])
    put(inner, SHEET)
    mask = Image.new("L", (whole, whole))
    ImageDraw.Draw(mask).rounded_rectangle(
        (start, start, whole - start - 1, whole - start - 1), radius * k, fill=255
    )
    # The colours under the cut corners stay, so no dark line shows there.
    im.putalpha(mask)
    return im.resize((pixels, pixels), Image.BOX)


def vector(note, paths):
    body = "".join(
        f'    <path\n        android:fillColor="{c}"\n        android:pathData="{d}" />\n' for c, d in paths
    )
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        f"<!-- {note} Made by tools/make-icons.py. -->\n"
        '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
        '    android:width="108dp"\n    android:height="108dp"\n'
        '    android:viewportWidth="108"\n    android:viewportHeight="108">\n'
        f"{body}</vector>\n"
    )


def android():
    # A launcher shows the middle 72 of 108 and cuts its own shape from it.
    k = 72 / SIDE
    inner = sheet(USUAL)
    place = lambda p: (18 + p[0] * k, 18 + p[1] * k)
    # The seams go on past the corners: some launchers move the picture.
    far = [(c[0] + 2 * (c[0] - s[0]), c[1] + 2 * (c[1] - s[1])) for c, s in zip(CORNERS, inner)]
    middle = (SIDE / 2, SIDE / 2)
    whole = "M0 0 L108 0 L108 108 L0 108 Z"
    paths = [("#FF" + WALLS[3][1:], whole)]
    for i in range(3):
        j = (i + 1) % 4
        # As far as the middle, under the sheet; the next wall covers the seam.
        paths.append(("#FF" + WALLS[i][1:], polygon([place(p) for p in (far[i], far[j], inner[j], middle, inner[i])])))
    paths.append(("#FF" + SHEET[1:], polygon([place(p) for p in inner])))
    DRAWABLE.joinpath("ic_launcher_foreground.xml").write_text(
        vector("The app's icon: a sheet in a turning cube, to the edges.", paths), encoding="utf-8"
    )
    # In one colour, for themed icons: inside the circle every launcher shows.
    side = 50
    s = side / SIDE
    mono = one_colour(13, place=lambda p: (54 + (p[0] - 128) * s, 54 + (p[1] - 128) * s), scale=s)
    DRAWABLE.joinpath("ic_launcher_monochrome.xml").write_text(
        vector("The app's icon in one colour, which Android tints.", [("#FFFFFFFF", mono)]), encoding="utf-8"
    )


def main():
    ICONS.joinpath("hypercube.svg").write_text(colour_svg(USUAL), encoding="utf-8")
    raster(256, USUAL).save(ICONS / "hypercube.png", optimize=True)
    sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
    frames = [raster(s, SMALL if s <= 24 else USUAL) for s in sizes]
    frames[-1].save(
        ICONS / "hypercube.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1]
    )
    # Apple's grid: 824 of 1024, corners of 185.
    raster(1024, USUAL, room=100 / 1024, radius=185 * SIDE / 824).save(
        ICONS / "hypercube-mac.png", optimize=True
    )
    ROOT.joinpath("docs/assets/icon-one-colour.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {SIDE} {SIDE}"><title>Hypercube</title>'
        f'<path fill="#00171F" d="{one_colour(10)}"/></svg>\n',
        encoding="utf-8",
    )
    android()


if __name__ == "__main__":
    main()
