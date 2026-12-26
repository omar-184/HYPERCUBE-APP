#!/usr/bin/env python3
"""Makes the world map that Excel's map charts are drawn from:
vendor/gridcraft-chart/data/world.bin

    python3 tools/make-world.py COUNTRIES.geojson STATES.geojson

The two files are Natural Earth's, which are in the public domain
(https://www.naturalearthdata.com, https://github.com/nvkelso/natural-earth-vector):
geojson/ne_50m_admin_0_countries.geojson and
geojson/ne_50m_admin_1_states_provinces.geojson.

The countries are those of ISO 3166. Natural Earth draws who holds the ground:
places it shows apart from the country ISO 3166 counts them to are put
together with it here.

The file: a count of places (u16, as all numbers here little-endian), then for
each: its kind (0 a country, 1 a state or province), its country's two letters,
its names (a u16 length, then UTF-8 with a line for each; the first two are
the English and the Arabic one to show), a count of rings (u16), and for each
ring the count of its points and their steps from the one before, in
hundredths of a degree, as zigzag numbers of 7 bits a byte.
"""

import json
import struct
import sys
from pathlib import Path

OUT = Path(__file__).parent.parent / "vendor/gridcraft-chart/data/world.bin"

# Places Natural Earth shows on their own, and the country they belong to.
PART_OF = {"Somaliland": "SO", "N. Cyprus": "CY"}
CRIMEA = (32.0, 44.0, 37.0, 46.5)

# What people call them, beside the names in the data.
ALSO = {
    "US": ["USA", "US", "America", "أمريكا", "الولايات المتحدة الأمريكية"],
    "GB": ["UK", "Britain", "Great Britain", "بريطانيا"],
    "AE": ["UAE", "Emirates", "الإمارات"],
    "SA": ["KSA", "المملكة العربية السعودية"],
    "KR": ["Korea", "Republic of Korea", "Korea, South", "Korea, Rep."],
    "KP": ["DPRK", "Korea, North"],
    "CZ": ["Czech Republic", "التشيك"],
    "CD": ["DRC", "DR Congo", "Congo-Kinshasa", "Congo, Dem. Rep."],
    "CG": ["Congo", "Congo-Brazzaville", "Republic of Congo", "Congo, Rep."],
    "CI": ["Ivory Coast", "Cote d'Ivoire", "كوت ديفوار"],
    "NL": ["Holland", "هولندا"],
    "MM": ["Burma", "بورما"],
    "SZ": ["Swaziland"],
    "MK": ["Macedonia", "مقدونيا"],
    "CV": ["Cape Verde"],
    "VA": ["Vatican City", "Holy See"],
    "TR": ["Türkiye", "Turkiye"],
    "TL": ["East Timor"],
    "RU": ["Russian Federation"],
    "IR": ["Iran, Islamic Rep."],
    "SY": ["Syrian Arab Republic", "سورية"],
    "EG": ["Egypt, Arab Rep."],
    "YE": ["Yemen, Rep."],
    "VE": ["Venezuela, RB"],
    "VN": ["Viet Nam"],
    "LA": ["Lao PDR"],
    "BN": ["Brunei Darussalam"],
    "GM": ["Gambia"],
    "BS": ["Bahamas"],
    "MA": ["المغرب"],
    "PS": ["West Bank and Gaza", "State of Palestine"],
    "HK": ["Hong Kong", "هونغ كونغ"],
    "MO": ["Macau", "Macao"],
    "MD": ["Republic of Moldova"],
    "TZ": ["United Republic of Tanzania"],
}


def rings(feature):
    """The outlines of a feature, without the holes: what lies in one is
    drawn over it."""
    shape = feature["geometry"]
    parts = shape["coordinates"]
    return [p[0] for p in ([parts] if shape["type"] == "Polygon" else parts)]


def size(ring):
    return abs(sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(ring, ring[1:]))) / 2


def middle(ring):
    return [(min(p[i] for p in ring) + max(p[i] for p in ring)) / 2 for i in (0, 1)]


def in_crimea(ring):
    x, y = middle(ring)
    return CRIMEA[0] < x < CRIMEA[2] and CRIMEA[1] < y < CRIMEA[3]


def number(n):
    n = n * 2 if n >= 0 else -n * 2 - 1
    out = bytearray()
    while n > 127:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def packed(ring):
    points = []
    for x, y in ring:
        p = (round(x * 100), round(y * 100))
        if not points or points[-1] != p:
            points.append(p)
    if len(points) > 1 and points[0] == points[-1]:
        points.pop()
    if len(points) < 3:
        return None
    out, at = bytearray(struct.pack("<H", len(points))), (0, 0)
    for p in points:
        out += number(p[0] - at[0]) + number(p[1] - at[1])
        at = p
    return bytes(out)


def main(countries, states):
    places = {}
    crimea = []
    for f in json.load(open(countries, encoding="utf-8"))["features"]:
        p = f["properties"]
        code = PART_OF.get(p["NAME"], p["ISO_A2_EH"])
        own = rings(f)
        if code == "RU":
            crimea = [r for r in own if in_crimea(r)]
            own = [r for r in own if not in_crimea(r)]
        key = p["NAME"] if code == "-99" else code
        place = places.setdefault(key, {"code": code, "names": [], "rings": []})
        place["rings"] += own
        if p["ISO_A2_EH"] == "AU" and p["TYPE"] == "Dependency":
            continue
        if p["NAME"] in PART_OF or code == "-99":
            continue
        long = p["NAME_LONG"] or p["NAME"]
        names = [long, p["NAME_AR"], p["NAME"], p["NAME_EN"], p["ADMIN"]]
        names += [p["FORMAL_EN"], p["NAME_SORT"], p["NAME_ALT"], p["NAME_FR"]]
        names += [p["ABBREV"], code, p["ISO_A3_EH"], *ALSO.get(code, [])]
        place["names"] = names
    if not crimea:
        sys.exit("Crimea is not a ring of its own any more: see to it by hand")
    places["UA"]["rings"] += crimea

    all_places = [(0, p) for p in places.values()]
    for f in json.load(open(states, encoding="utf-8"))["features"]:
        p = f["properties"]
        own, code = rings(f), p["iso_a2"]
        if all(in_crimea(r) for r in own):
            code = "UA"
        names = [p["name"], p["name_ar"], p["name_en"], p["name_fr"], p["name_local"]]
        names += [p["name_alt"], p["gn_name"], p["abbrev"], p["iso_3166_2"]]
        if code in ("US", "CA", "AU", "BR"):
            names.append(p["postal"])
        all_places.append((1, {"code": code, "names": names, "rings": own}))

    # The large ones first: what lies within another is drawn over it.
    all_places.sort(key=lambda p: (p[0], -sum(map(size, p[1]["rings"]))))
    out = bytearray(struct.pack("<H", len(all_places)))
    for kind, place in all_places:
        names = []
        for i, name in enumerate(place["names"]):
            # Several stand in one, parted by a stroke.
            for one in (name or "").split("|") if i > 1 else [name or ""]:
                if i < 2 or (one and one not in names):
                    names.append(one.strip())
        text = "\n".join(names).encode()
        shapes = [r for r in map(packed, place["rings"]) if r]
        code = place["code"] if len(place["code"]) == 2 else "--"
        out += struct.pack("<B2sH", kind, code.encode(), len(text)) + text
        out += struct.pack("<H", len(shapes)) + b"".join(shapes)
    OUT.parent.mkdir(exist_ok=True)
    OUT.write_bytes(out)
    print(f"{len(all_places)} places, {len(out)} bytes")


if __name__ == "__main__":
    main(*sys.argv[1:])
