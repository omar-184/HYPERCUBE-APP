"""Checks page finding (hc scan edges) against make_photos.py's photos.

Usage: python3 score.py PATH/TO/hc PHOTO_DIR [-v]
A page counts as found when every corner is within 2.5% of the page's
diagonal. Pages running out of the photo are shown but not counted.
"""
import json, os, subprocess, sys, numpy as np
hc, folder = sys.argv[1], sys.argv[2]
cases = json.load(open(os.path.join(folder, "truth.json")))
ok = 0; per = {}
for c in cases:
    out = subprocess.run([hc, "scan", "edges", os.path.join(folder, c["file"])], capture_output=True, text=True).stdout.strip()
    truth = np.array(c["corners"])
    # where the page runs off the photo, the right answer is its part inside the frame: judge only corners inside
    inside = (truth[:, 0] > 0) & (truth[:, 0] < 1600) & (truth[:, 1] > 0) & (truth[:, 1] < 1200)
    try:
        got = np.array([[float(v) for v in p.split(",")] for p in out.split(";")])
        err = np.linalg.norm(got - truth, axis=1)
        diag = np.linalg.norm(truth[0] - truth[2])
        e = (err[inside].max() if inside.any() else 0) / diag
    except Exception:
        e = 9
    if not inside.all():
        if "-v" in sys.argv: print(c["file"], "(page runs off the photo, not counted)", round(float(e),3))
        continue
    good = e < 0.025
    ok += good
    k = c["file"].split("-")[0]; per.setdefault(k, []).append(good)
    if "-v" in sys.argv: print(c["file"], "ok" if good else "MISS", round(float(e), 3), out[:60])
print("found", ok, "of", sum(len(v) for v in per.values()), {k: f"{sum(v)}/{len(v)}" for k, v in per.items()})
