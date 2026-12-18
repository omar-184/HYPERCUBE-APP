"""How the cut-off on the model's numbers trades handwriting removed for
print touched, on the pages check.py wrote:

    python sweep.py MODEL.onnx CHECK_DIR
"""

import sys
from pathlib import Path

import numpy as np
import onnxruntime as ort
from PIL import Image

WORK = 1240


def logits(sess, img):
    w, h = img.size
    if w > WORK:
        img = img.resize((WORK, round(h * WORK / w)), Image.BILINEAR)
    a = np.asarray(img.convert("RGB"), np.float32) / 255
    H, W = a.shape[:2]
    ph, pw = -H % 16, -W % 16
    a = np.pad(a, ((0, ph), (0, pw), (0, 0)), mode="edge")
    out = sess.run(None, {"page": a.transpose(2, 0, 1)[None]})[0][0, 0, :H, :W]
    return Image.fromarray(out).resize((w, h), Image.BILINEAR)


def main():
    sess = ort.InferenceSession(sys.argv[1], providers=["CPUExecutionProvider"])
    d = Path(sys.argv[2])
    for plain in sorted(d.glob("*-plain.png")):
        stem = plain.name[: -len("-plain.png")]
        orig = np.asarray(Image.open(plain).convert("L")).astype(int)
        ink = orig < np.percentile(orig, 90) - 60
        written = Image.open(d / f"{stem}-written.png")
        truth_ink = np.asarray(written.convert("L")).astype(int) < orig - 30
        lp = np.asarray(logits(sess, Image.open(plain)))
        lw = np.asarray(logits(sess, written))
        row = []
        for t in (0.0, 1.0, 2.0, 3.0):
            painted = ((lp > t) & ink).sum() / max(ink.sum(), 1)
            found = ((lw > t) & truth_ink).sum() / max(truth_ink.sum(), 1)
            row.append(f"t={t:.0f}: print {painted:.2%} hw {found:.1%}")
        print(f"{stem:18}", " | ".join(row), flush=True)


if __name__ == "__main__":
    main()
