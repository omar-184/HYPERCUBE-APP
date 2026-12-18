"""Made-up pages for the handwriting remover: printed text, lines and
tables, with handwriting (free handwriting fonts and drawn pen strokes,
English and Arabic) on top. Each tile comes with its handwriting mask.

    python gen.py FONTS_DIR OUT.npz COUNT SEED

Everything is drawn here; no real documents or photos are used, so the
model trained on it is our own. Fonts: see fonts.txt (all SIL OFL).
"""

import io
import math
import random
import sys
from multiprocessing import Pool
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont, features

SIZE = 256
RAQM = features.check("raqm")

PRINT_LATIN = ["Roboto", "Lato", "NotoSerif", "DejaVuSans", "DejaVuSerif", "DejaVuSansMono"]
PRINT_ARABIC = ["NotoNaskhArabic", "Amiri", "Cairo", "NotoSansArabic-Regular"]
HAND_LATIN = [
    "Caveat", "IndieFlower-Regular", "ReenieBeanie", "ShadowsIntoLight",
    "GloriaHallelujah", "NanumPenScript-Regular", "DancingScript", "Kalam-Regular",
]
HAND_ARABIC = ["ArefRuqaa-Regular", "Marhey"]

WORDS = (
    "patient name date result reference range glucose haemoglobin creatinine sodium potassium "
    "report page total invoice amount paid signature approved checked received copy original "
    "department clinic hospital laboratory sample serum urine blood pressure dose tablet daily "
    "the of and to in for with on by at from this that is was are be not please see note"
).split()
AR_WORDS = (
    "اسم المريض التاريخ النتيجة المعدل الطبيعي سكر الدم الهيموجلوبين الكرياتينين الصوديوم "
    "تقرير صفحة المجموع فاتورة المبلغ مدفوع توقيع موافق تمت المراجعة نسخة الأصل القسم العيادة "
    "المستشفى المختبر عينة البول ضغط الدم الجرعة قرص يوميا في من إلى على مع هذا ملاحظة"
).split()
HAND_NOTES = [
    "checked", "OK", "seen", "call me", "urgent", "repeat test", "normal", "follow up",
    "approved", "paid", "copy", "see notes", "no", "yes", "done", "Dr.", "sign here", "13/12",
]
AR_NOTES = ["تمت المراجعة", "موافق", "عاجل", "طبيعي", "إعادة التحليل", "تم الدفع", "نعم", "لا", "متابعة"]


def font(fonts, name, size):
    return ImageFont.truetype(str(fonts[name]), size)


def shape_ar(text):
    """Arabic for Pillow without Raqm: joined letters, right to left."""
    if RAQM:
        return text
    import arabic_reshaper
    from bidi.algorithm import get_display

    return get_display(arabic_reshaper.reshape(text))


def number(r):
    return r.choice(
        [f"{r.uniform(0, 200):.1f}", f"{r.randint(1, 999)}", f"{r.uniform(0, 9):.2f}",
         f"{r.randint(1, 28)}/{r.randint(1, 12)}/20{r.randint(10, 26)}", f"{r.uniform(3, 6):.1f}-{r.uniform(6, 9):.1f}"]
    )


def line_text(r, arabic):
    words = AR_WORDS if arabic else WORDS
    parts = []
    for _ in range(r.randint(2, 9)):
        parts.append(number(r) if r.random() < 0.2 else r.choice(words))
    t = " ".join(parts)
    if not arabic and r.random() < 0.3:
        t = t.capitalize()
    if not arabic and r.random() < 0.1:
        t = t.upper()
    return t


def draw_print(r, fonts, img):
    """Printed lines, sometimes a table, rules or a filled box."""
    d = ImageDraw.Draw(img)
    w, h = img.size
    y = r.randint(-10, 20)
    ink = lambda: (r.randint(0, 50),) * 3 if r.random() < 0.85 else tuple(r.randint(0, 120) for _ in range(3))
    size = r.randint(9, 30)
    while y < h:
        arabic = r.random() < 0.35
        name = r.choice(PRINT_ARABIC if arabic else PRINT_LATIN)
        if r.random() < 0.15:
            size = r.randint(9, 30)
        f = font(fonts, name, size)
        text = line_text(r, arabic)
        kw = {}
        if arabic:
            text = shape_ar(text)
            if RAQM:
                kw = {"direction": "rtl", "language": "ar"}
        x = r.randint(-20, 40)
        if arabic and r.random() < 0.7:
            tw = d.textlength(text, font=f, **kw)
            x = int(w - tw - r.randint(-20, 40))
        # headings: big and bold; sometimes slanted (italic) print
        big = r.random() < 0.12
        fs = f if not big else font(fonts, name, int(size * r.uniform(1.4, 2.4)))
        stroke = 1 if (big and r.random() < 0.7) or r.random() < 0.12 else 0
        c = ink()
        if r.random() < 0.1 and not arabic:
            layer = Image.new("L", (w + 80, int(fs.size * 2)), 0)
            ImageDraw.Draw(layer).text((40, 0), text, font=fs, fill=255, stroke_width=stroke, stroke_fill=255)
            layer = layer.transform(layer.size, Image.AFFINE, (1, 0.22, 0, 0, 1, 0), resample=Image.BILINEAR)
            img.paste(Image.new("RGB", layer.size, c), (x - 40, y), layer)
        else:
            d.text((x, y), text, font=fs, fill=c, stroke_width=stroke, stroke_fill=c, **kw)
        y += int(fs.size * r.uniform(1.2, 2.2))
    # rules and table lines
    for _ in range(r.choice([0, 0, 1, 2, 4])):
        c = ink()
        width = r.choice([1, 1, 1, 2, 3])
        if r.random() < 0.5:
            yy = r.randint(0, h)
            d.line([(r.randint(-20, 60), yy), (r.randint(w - 60, w + 20), yy)], fill=c, width=width)
        else:
            xx = r.randint(0, w)
            d.line([(xx, r.randint(-20, 60)), (xx, r.randint(h - 60, h + 20))], fill=c, width=width)
    if r.random() < 0.1:
        x0, y0 = r.randint(0, w - 40), r.randint(0, h - 30)
        d.rectangle([x0, y0, x0 + r.randint(20, 120), y0 + r.randint(10, 60)], fill=ink())
    if r.random() < 0.1:
        # a printed logo-like ring
        x0, y0, s = r.randint(0, w - 30), r.randint(0, h - 30), r.randint(20, 70)
        d.ellipse([x0, y0, x0 + s, y0 + s], outline=ink(), width=r.randint(2, 5))


def spline(points, steps=12):
    """Catmull-Rom through the points."""
    out = []
    p = [points[0]] + points + [points[-1]]
    for i in range(1, len(p) - 2):
        p0, p1, p2, p3 = p[i - 1], p[i], p[i + 1], p[i + 2]
        for s in range(steps):
            t = s / steps
            t2, t3 = t * t, t * t * t
            out.append(tuple(
                0.5 * ((2 * p1[k]) + (-p0[k] + p2[k]) * t + (2 * p0[k] - 5 * p1[k] + 4 * p2[k] - p3[k]) * t2
                       + (-p0[k] + 3 * p1[k] - 3 * p2[k] + p3[k]) * t3)
                for k in range(2)))
    out.append(points[-1])
    return out


def stroke(d, pts, width, r):
    """A pen line whose width wavers a little."""
    for a, b in zip(pts, pts[1:]):
        wv = max(1, int(round(width * r.uniform(0.8, 1.2))))
        d.line([a, b], fill=255, width=wv)
        if wv > 2:
            d.ellipse([b[0] - wv / 2, b[1] - wv / 2, b[0] + wv / 2, b[1] + wv / 2], fill=255)


def pen_marks(r, mask, scale):
    """Signatures, ticks, circles, underlines and arrows, drawn as strokes."""
    d = ImageDraw.Draw(mask)
    w, h = mask.size
    width = max(1, round(r.uniform(1.0, 3.2) * scale))
    kind = r.choice(["signature", "signature", "tick", "circle", "underline", "arrow", "scribble", "cross"])
    cx, cy = r.uniform(-20, w + 20), r.uniform(-20, h + 20)
    if kind == "signature":
        n = r.randint(6, 18)
        x = cx - r.uniform(30, 120) * scale
        pts = []
        for i in range(n):
            x += r.uniform(5, 25) * scale
            pts.append((x, cy + r.uniform(-18, 18) * scale + (10 * scale if i % 2 else -10 * scale)))
        stroke(d, spline(pts), width, r)
        if r.random() < 0.5:
            y = cy + r.uniform(10, 25) * scale
            stroke(d, spline([(pts[0][0], y), (pts[-1][0], y + r.uniform(-8, 8))], 6), width, r)
    elif kind == "tick":
        s = r.uniform(8, 30) * scale
        stroke(d, spline([(cx - s, cy), (cx - s / 3, cy + s * 0.7), (cx + s, cy - s)], 6), width, r)
    elif kind == "circle":
        rx, ry = r.uniform(20, 90) * scale, r.uniform(10, 40) * scale
        a0 = r.uniform(0, 6.28)
        pts = [(cx + rx * math.cos(a0 + t) * r.uniform(0.95, 1.05), cy + ry * math.sin(a0 + t) * r.uniform(0.95, 1.05))
               for t in np.linspace(0, 6.28 * r.uniform(1.0, 1.15), 14)]
        stroke(d, spline(pts, 6), width, r)
    elif kind == "underline":
        L = r.uniform(40, 200) * scale
        pts = [(cx + L * i / 6, cy + r.uniform(-3, 3) * scale) for i in range(7)]
        stroke(d, spline(pts, 6), width, r)
    elif kind == "arrow":
        L = r.uniform(30, 120) * scale
        a = r.uniform(0, 6.28)
        ex, ey = cx + L * math.cos(a), cy + L * math.sin(a)
        stroke(d, spline([(cx, cy), ((cx + ex) / 2 + r.uniform(-10, 10), (cy + ey) / 2 + r.uniform(-10, 10)), (ex, ey)], 8), width, r)
        for da in (2.6, -2.6):
            stroke(d, [(ex, ey), (ex + 12 * scale * math.cos(a + da), ey + 12 * scale * math.sin(a + da))], width, r)
    elif kind == "scribble":
        pts = [(cx + r.uniform(-50, 50) * scale, cy + r.uniform(-25, 25) * scale) for _ in range(r.randint(5, 14))]
        stroke(d, spline(pts, 8), width, r)
    else:
        s = r.uniform(8, 25) * scale
        stroke(d, [(cx - s, cy - s), (cx + s, cy + s)], width, r)
        stroke(d, [(cx + s, cy - s), (cx - s, cy + s)], width, r)


def hand_text(r, fonts, mask, scale):
    """Words in a handwriting font, tilted and wavy."""
    arabic = r.random() < 0.35
    name = r.choice(HAND_ARABIC if arabic else HAND_LATIN)
    size = int(r.uniform(16, 48) * scale)
    f = font(fonts, name, max(10, size))
    text = r.choice(AR_NOTES if arabic else HAND_NOTES)
    if r.random() < 0.3:
        text = number(r)
        arabic = False
        f = font(fonts, r.choice(HAND_LATIN), max(10, size))
    kw = {}
    if arabic:
        text = shape_ar(text)
        if RAQM:
            kw = {"direction": "rtl", "language": "ar"}
    layer = Image.new("L", (SIZE * 2, SIZE), 0)
    ld = ImageDraw.Draw(layer)
    sw = 1 if r.random() < 0.3 else 0
    ld.text((10, SIZE // 3), text, font=f, fill=255, stroke_width=sw, stroke_fill=255, **kw)
    # a wavy baseline: shift columns up and down a little
    arr = np.array(layer)
    amp, period, ph = r.uniform(0, 4) * scale, r.uniform(60, 200), r.uniform(0, 6.28)
    for x in range(arr.shape[1]):
        arr[:, x] = np.roll(arr[:, x], int(amp * math.sin(x / period * 6.28 + ph)))
    layer = Image.fromarray(arr).rotate(r.uniform(-14, 14), resample=Image.BILINEAR, expand=False)
    if r.random() < 0.5:
        layer = layer.transform(layer.size, Image.AFFINE, (1, r.uniform(-0.35, 0.15), 0, 0, 1, 0), resample=Image.BILINEAR)
    mask.paste(Image.new("L", layer.size, 255), (r.randint(-SIZE, SIZE - 40), r.randint(-SIZE // 2, SIZE // 2)), layer)


def tile(args):
    seed, fonts = args
    r = random.Random(seed)
    nr = np.random.default_rng(seed)
    paper = np.array([r.randint(215, 255)] * 3) - np.array([0, r.randint(0, 8), r.randint(0, 20)])
    page = Image.new("RGB", (SIZE, SIZE), tuple(int(v) for v in paper))
    if r.random() < 0.9:
        draw_print(r, fonts, page)
    if r.random() < 0.4:
        # a page photographed a little crooked: print and rules tilt too
        page = page.rotate(r.uniform(-4, 4), resample=Image.BILINEAR, fillcolor=tuple(int(v) for v in paper))
    mask = Image.new("L", (SIZE, SIZE), 0)
    scale = r.uniform(0.6, 1.6)
    n = r.choice([0, 1, 1, 2, 2, 3, 4])
    for _ in range(n):
        if r.random() < 0.5:
            hand_text(r, fonts, mask, scale)
        else:
            pen_marks(r, mask, scale)
    # ink: black, blue, dark blue, pencil grey, sometimes red or green
    inks = [(r.randint(0, 40),) * 3, (r.randint(10, 40), r.randint(20, 60), r.randint(90, 170)),
            (r.randint(10, 40), r.randint(10, 40), r.randint(50, 100)), (r.randint(70, 130),) * 3,
            (r.randint(150, 200), r.randint(10, 40), r.randint(10, 40)), (r.randint(10, 40), r.randint(90, 140), r.randint(30, 70))]
    ink = np.array(r.choices(inks, weights=[5, 3, 3, 1, 0.5, 0.3])[0], dtype=np.float32)
    m = np.array(mask.filter(ImageFilter.GaussianBlur(r.uniform(0.0, 0.7)))).astype(np.float32) / 255
    m *= r.uniform(0.75, 1.0)
    pg = np.array(page).astype(np.float32)
    # ink is darker than paper, and on print it darkens further
    out = pg * (1 - m[..., None]) + np.minimum(pg, ink) * m[..., None]
    label = (m > 0.3).astype(np.uint8)
    # light and camera
    yy, xx = np.mgrid[0:SIZE, 0:SIZE].astype(np.float32) / SIZE
    shade = 1 - r.uniform(0, 0.3) * (r.uniform(-1, 1) * xx + r.uniform(-1, 1) * yy + 1) / 2
    out = out * shade[..., None]
    img = Image.fromarray(np.clip(out, 0, 255).astype(np.uint8))
    if r.random() < 0.6:
        img = img.filter(ImageFilter.GaussianBlur(r.uniform(0.2, 1.1)))
    if r.random() < 0.3:
        k = r.uniform(0.5, 0.9)
        img = img.resize((int(SIZE * k), int(SIZE * k)), Image.BILINEAR).resize((SIZE, SIZE), Image.BILINEAR)
    arr = np.array(img).astype(np.float32) + nr.normal(0, r.uniform(0, 6), (SIZE, SIZE, 1))
    img = Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8))
    if r.random() < 0.7:
        b = io.BytesIO()
        img.save(b, "JPEG", quality=r.randint(45, 95))
        img = Image.open(io.BytesIO(b.getvalue())).convert("RGB")
    return np.array(img), label


def fonts_in(folder):
    found = {p.stem: p for p in Path(folder).glob("*.ttf")}
    for p in Path("/usr/share/fonts/truetype/dejavu").glob("DejaVu*.ttf"):
        found.setdefault(p.stem, p)
    repo = Path(__file__).resolve().parents[2] / "crates/hc-pdf/fonts/NotoSansArabic-Regular.ttf"
    found.setdefault(repo.stem, repo)
    return found


def main():
    folder, out, count, seed = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
    fonts = fonts_in(folder)
    missing = [n for n in PRINT_LATIN + PRINT_ARABIC + HAND_LATIN + HAND_ARABIC if n not in fonts]
    if missing:
        sys.exit(f"missing fonts: {missing}")
    with Pool() as pool:
        tiles = pool.map(tile, [(seed * 1_000_003 + i, fonts) for i in range(count)], chunksize=32)
    x = np.stack([t[0] for t in tiles])
    y = np.stack([t[1] for t in tiles])
    np.savez(out, x=x, y=y)
    print(f"{out}: {count} tiles, handwriting {y.mean():.3%} of pixels, raqm {RAQM}")


if __name__ == "__main__":
    main()
