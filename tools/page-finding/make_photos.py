"""Makes photos of a page on different tables, with the page's true corners.

Usage: python3 make_photos.py FLAT_PAGE.jpg OUT_DIR [SEED]
FLAT_PAGE is a straight picture of a page (hc scan flatten makes one).
Writes 48 photos (wooden, dark, pale, white, patterned and tiled tables;
tilt, perspective, light falling off, hand shadows, lamp colour, blur)
and truth.json. score.py checks hc scan edges against them.
"""
import json, sys, numpy as np
from PIL import Image, ImageFilter, ImageDraw
OUT = sys.argv[2]
rng = np.random.default_rng(int(sys.argv[3]) if len(sys.argv) > 3 else 7)
page = Image.open(sys.argv[1]).convert("RGB")
W, H = 1600, 1200
def background(kind):
    y, x = np.mgrid[0:H, 0:W].astype(np.float32)
    if kind == "wood":
        g = 120 + 40*np.sin(x/9 + 6*np.sin(y/140)) + rng.normal(0, 8, (H, W))
        bg = np.stack([g*1.0, g*0.7, g*0.45], -1)
    elif kind == "dark":
        g = 40 + rng.normal(0, 6, (H, W)); bg = np.stack([g, g, g*1.1], -1)
    elif kind == "light":       # pale grey desk: low contrast with paper
        g = 185 + rng.normal(0, 5, (H, W)); bg = np.stack([g, g*0.99, g*0.96], -1)
    elif kind == "white":       # white sheet under white paper
        g = 215 + rng.normal(0, 4, (H, W)); bg = np.stack([g, g, g], -1)
    elif kind == "cloth":
        g = 110 + 50*((np.floor(x/24)+np.floor(y/24)) % 2) + rng.normal(0, 10, (H, W))
        bg = np.stack([g*0.6, g*0.75, g], -1)
    else:  # tiles with grout lines
        g = 160 + rng.normal(0, 6, (H, W)); g[(x % 200) < 6] = 90; g[(y % 200) < 6] = 90
        bg = np.stack([g, g*0.95, g*0.9], -1)
    return bg
def homography(src, dst):
    A = []
    for (x, y), (u, v) in zip(src, dst):
        A += [[x, y, 1, 0, 0, 0, -u*x, -u*y, -u], [0, 0, 0, x, y, 1, -v*x, -v*y, -v]]
    _, _, vt = np.linalg.svd(np.array(A)); return (vt[-1] / vt[-1][-1]).reshape(3, 3)
cases = []
kinds = ["wood", "dark", "light", "white", "cloth", "tiles"]
n = 0
for kind in kinds:
    for variant in range(8):
        bg = background(kind)
        cx, cy = W/2 + rng.uniform(-150, 150), H/2 + rng.uniform(-100, 100)
        ph = rng.uniform(0.6, 0.9) * H if variant != 7 else 1.25 * H   # 7: page runs off the photo
        pw = ph * 0.707
        ang = rng.uniform(-0.35, 0.35)
        corners = []
        for dx, dy in [(-1, -1), (1, -1), (1, 1), (-1, 1)]:
            x, y = dx*pw/2*rng.uniform(0.85, 1.0), dy*ph/2*rng.uniform(0.88, 1.0)
            corners.append([cx + x*np.cos(ang) - y*np.sin(ang), cy + x*np.sin(ang) + y*np.cos(ang)])
        Hm = homography(corners, [[0, 0], [page.width, 0], [page.width, page.height], [0, page.height]])
        warped = page.transform((W, H), Image.PERSPECTIVE, tuple(Hm.flatten()[:8]), Image.BILINEAR)
        mask = Image.new("L", (W, H), 0); ImageDraw.Draw(mask).polygon([tuple(c) for c in corners], fill=255)
        m = np.asarray(mask, np.float32)[..., None] / 255
        img = bg*(1-m) + np.asarray(warped, np.float32)*m
        # light falls off across the photo; sometimes a hand's shadow
        y, x = np.mgrid[0:H, 0:W].astype(np.float32)
        light = 1 - 0.35*rng.uniform(0, 1)*((x/W)*np.cos(ang*3) + (y/H)*np.sin(ang*3 + 1))
        img = img * light[..., None]
        if variant % 3 == 0:
            sh = np.exp(-(((x - rng.uniform(0, W))/400)**2 + ((y - H)/300)**2)); img *= (1 - 0.45*sh)[..., None]
        if variant % 4 == 1:   # warm lamp
            img *= np.array([1.05, 0.97, 0.82])
        img = Image.fromarray(np.clip(img, 0, 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(rng.uniform(0.5, 1.8)))
        name = f"{kind}-{variant}.jpg"
        img.save(f"{OUT}/{name}", quality=85)
        cases.append({"file": name, "corners": corners, "off_frame": variant == 7})
json.dump(cases, open(f"{OUT}/truth.json", "w"))
print(len(cases))
