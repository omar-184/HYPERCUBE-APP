#!/usr/bin/env python3
"""Writes crates/hc-office/data/fonts.tsv.gz: the fonts that can be downloaded.

    tools/make-fonts-list.py CRAFT_LIBS/crates/font-store/index

The Craft project's font index (Google Fonts and Noto, each at one commit)
says for every file its size and SHA-256. Kept here of each family: the files
for regular, bold, italic and bold italic. A family is one line of fields
between tabs: name, licence, "Arab" when it has Arabic letters, then for each
file its address under raw.githubusercontent.com, its size and its SHA-256.
"""

import gzip
import json
import pathlib
import sys

# The most the editor takes (wordcraft-fonts, MAX_FONT_FILE_BYTES).
MOST = 50 << 20
OUT = pathlib.Path(__file__).parent.parent / "crates/hc-office/data/fonts.tsv.gz"


def fits(file, weight, italic):
    axes = {a["tag"]: a for a in file.get("axes", [])}
    has = lambda tag, value: tag in axes and axes[tag]["min"] <= value <= axes[tag]["max"]
    width = file.get("width", 100.0) == 100.0 or has("wdth", 100.0)
    slant = (file.get("style", "normal") == "italic") == italic
    return width and slant and (file["weight"] == weight or has("wght", weight))


def main():
    index = pathlib.Path(sys.argv[1])
    lines = {}
    for source in json.loads((index / "sources.json").read_text())["indexes"]:
        with gzip.open(index / source["gz_path"]) as f:
            data = json.load(f)
        for family in data["families"]:
            files = [
                f
                for f in family["files"]
                if f["size"] <= MOST and not f["path"].lower().endswith((".ttc", ".otc"))
            ]
            kept = []
            for weight, italic in [(400, False), (700, False), (400, True), (700, True)]:
                file = next((f for f in files if fits(f, weight, italic)), None)
                if file and file not in kept:
                    kept.append(file)
            kept = kept or files[:1]
            if not kept or family["family"] in lines:
                continue
            fields = [
                family["family"],
                family["license"],
                "Arab" if "Arab" in family["scripts"] else "",
            ]
            for f in kept:
                repo = f.get("repo") or family.get("repo") or data["repo"]
                ref = f.get("ref") or family.get("ref") or data["ref"]
                fields += [f"{repo}/{ref}/{f['path']}", str(f["size"]), f["sha256"]]
            assert not any("\t" in x or "\n" in x for x in fields)
            lines[family["family"]] = "\t".join(fields)
    text = "\n".join(lines[k] for k in sorted(lines, key=str.lower)) + "\n"
    OUT.write_bytes(gzip.compress(text.encode(), 9, mtime=0))
    print(len(lines), "families,", OUT.stat().st_size, "bytes")


main()
