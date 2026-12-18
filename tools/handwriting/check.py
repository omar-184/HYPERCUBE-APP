"""The pass test for the handwriting remover, on the repository's own test
pages (real renders and photos of printed pages, never used in training).

    python check.py HC FONTS_DIR WORK_DIR

1. Printed pages without handwriting: at most 0.2% of the printed ink
   may be painted over.
2. The same pages with handwriting drawn on (black and blue pen, English
   and Arabic notes, signatures, ticks): at least 80% of the handwriting
   must go, and at most 0.5% of the printed ink away from it may be lost.
3. OCR of the cleaned pages keeps at least 95% of the words read before.
   (Not stricter: OCR's reading of these pages already changes by a few
   words when 1,200 paper pixels are made 3 levels lighter.)
4. 1 and 2 again on the page as the app's Scan screen sees it: shrunk to
   its 1600-pixel preview and resampled the way flattening does. The
   model is touchier on softened pages, so this catches what the sharp
   page hides.

HC is the `hc` program (HC_OCR_MODELS and HC_PDFIUM_DIR set).
"""

import collections
import random
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

import gen

ROOT = Path(__file__).resolve().parents[2]
PAGES = ["lab-en__clean.png", "lab-ar__clean.png", "lab-en__photo.jpg", "lab-ar__photo.jpg",
         "lab-en__noisy.jpg", "lab-ar__200dpi.png"]


def ocr_words(hc, picture, work):
    md = work / (Path(picture).stem + ".md")
    subprocess.run([hc, "ocr", "text", str(picture), str(md)], check=True, capture_output=True)
    text = md.read_text()
    words = [w.strip("|*#>:·,.()") for w in text.split()]
    return collections.Counter(w for w in words if len(w) > 1 and "checked" not in w.lower())


def kept(before, after):
    total = sum(before.values())
    return sum(min(n, after[w]) for w, n in before.items()) / max(total, 1)


def clean(hc, picture, out, mask):
    subprocess.run([hc, "scan", "remove-handwriting", str(picture), str(out), "--mask", str(mask)],
                   check=True, capture_output=True)


def draw_handwriting(img, fonts, seed):
    """Pen notes, a signature and ticks at page scale; gives the mask."""
    r = random.Random(seed)
    w, h = img.size
    scale = w / 1240 * 1.2
    mask = Image.new("L", img.size, 0)
    for k in range(6):
        sub = Image.new("L", (gen.SIZE, gen.SIZE), 0)
        if k % 2 == 0:
            gen.hand_text(r, fonts, sub, 1.0)
        else:
            gen.pen_marks(r, sub, 1.0)
        sub = sub.resize((int(gen.SIZE * scale), int(gen.SIZE * scale)), Image.BILINEAR)
        mask.paste(sub, (r.randint(0, max(1, w - sub.width)), r.randint(0, max(1, h - sub.height))), sub)
    ink = (20, 20, 25) if seed % 2 == 0 else (25, 40, 150)
    m = np.array(mask).astype(np.float32)[..., None] / 255
    arr = np.array(img.convert("RGB")).astype(np.float32)
    arr = arr * (1 - m) + np.minimum(arr, np.array(ink, np.float32)) * m
    return Image.fromarray(arr.astype(np.uint8)), (np.array(mask) > 76)


def app_like(img):
    """The page as the Scan screen's preview: 1600 pixels on its long side,
    then resampled a hair (a flatten whose corners are the picture's)."""
    w, h = img.size
    k = 1600 / max(w, h)
    img = img.resize((round(w * k), round(h * k)), Image.BILINEAR)
    return img.transform(img.size, Image.AFFINE, (1.0004, 0, 0.37, 0, 1.0001, 0.21), Image.BILINEAR)


def grown(mask, k):
    return np.array(Image.fromarray(mask.astype(np.uint8) * 255).filter(ImageFilter.MaxFilter(k))) > 0


def app_path(hc, page, written, truth, work, stem):
    """Rule 4: (print painted on the plain page, handwriting removed,
    print lost away from it) on the preview-sized, resampled page."""
    plain = app_like(Image.open(page).convert("RGB"))
    orig = np.array(plain.convert("L")).astype(int)
    ink = orig < np.percentile(orig, 90) - 60
    pp, pc = work / f"{stem}-app-plain.png", work / f"{stem}-app-clean.png"
    plain.save(pp)
    clean(hc, pp, pc, work / f"{stem}-app-mask.png")
    changed = np.abs(np.array(Image.open(pc).convert("L")).astype(int) - orig) > 30
    hurt1 = (changed & ink).sum() / max(ink.sum(), 1)
    tr = np.array(app_like(Image.fromarray(truth.astype(np.uint8) * 255).convert("RGB")).convert("L")) > 100
    wp, wc, wm = (work / f"{stem}-app-{k}.png" for k in ("written", "written-clean", "written-mask"))
    app_like(written).save(wp)
    clean(hc, wp, wc, wm)
    found = grown(np.array(Image.open(wm).convert("L")) > 0, 3)
    removed = (found & tr).sum() / max(tr.sum(), 1)
    away = ~grown(tr, 7)
    after = np.array(Image.open(wc).convert("L")).astype(int)
    hurt2 = ((np.abs(after - orig) > 30) & ink & away).sum() / max((ink & away).sum(), 1)
    return hurt1, removed, hurt2


def main():
    hc, fonts, work = sys.argv[1], gen.fonts_in(sys.argv[2]), Path(sys.argv[3])
    work.mkdir(parents=True, exist_ok=True)
    ok = True
    for i, name in enumerate(PAGES):
        page = ROOT / "crates/hc-ocr/tests/data/pages" / name
        stem = Path(name).stem
        # the page as a PNG, so the only difference OCR sees is the cleaning
        plain = work / f"{stem}-plain.png"
        Image.open(page).convert("RGB").save(plain)
        before = ocr_words(hc, plain, work)
        cleaned = work / f"{stem}-clean.png"
        clean(hc, plain, cleaned, work / f"{stem}-mask.png")
        k1 = kept(before, ocr_words(hc, cleaned, work))
        orig = np.array(Image.open(plain).convert("L")).astype(int)
        ink = orig < np.percentile(orig, 90) - 60
        changed = np.abs(np.array(Image.open(cleaned).convert("L")).astype(int) - orig) > 30
        hurt1 = (changed & ink).sum() / max(ink.sum(), 1)
        # with handwriting drawn on
        written, truth = draw_handwriting(Image.open(page), fonts, i)
        wpath = work / f"{stem}-written.png"
        written.save(wpath)
        wclean = work / f"{stem}-written-clean.png"
        wmask = work / f"{stem}-written-mask.png"
        clean(hc, wpath, wclean, wmask)
        found = np.array(Image.open(wmask).convert("L")) > 0
        # one pixel of slack: the painter also takes the rim
        grown = np.array(Image.fromarray(found.astype(np.uint8) * 255).filter(
            __import__("PIL.ImageFilter", fromlist=["x"]).MaxFilter(3))) > 0
        removed = (grown & truth).sum() / max(truth.sum(), 1)
        k2 = kept(before, ocr_words(hc, wclean, work))
        away = ~np.array(Image.fromarray(truth.astype(np.uint8) * 255).filter(
            __import__("PIL.ImageFilter", fromlist=["x"]).MaxFilter(7))).astype(bool)
        after = np.array(Image.open(wclean).convert("L")).astype(int)
        hurt2 = ((np.abs(after - orig) > 30) & ink & away).sum() / max((ink & away).sum(), 1)
        a1, a_removed, a2 = app_path(hc, page, written, truth, work, stem)
        good = (hurt1 <= 0.002 and removed >= 0.80 and hurt2 <= 0.005 and min(k1, k2) >= 0.95
                and a1 <= 0.002 and a_removed >= 0.80 and a2 <= 0.005)
        ok &= good
        print(f"{name:20} print painted {hurt1:6.2%}, OCR words kept {k1:6.1%} | handwriting "
              f"removed {removed:6.1%}, print lost {hurt2:6.2%}, OCR words kept {k2:6.1%} | "
              f"app: painted {a1:5.2%}, removed {a_removed:6.1%}, lost {a2:5.2%}  "
              f"{'pass' if good else 'FAIL'}", flush=True)
    print("PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
