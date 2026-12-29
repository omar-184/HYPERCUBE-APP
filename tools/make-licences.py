#!/usr/bin/env python3
"""Make the licence texts that every copy of Hypercube carries.

    tools/make-licences.py          (needs `cargo install cargo-about --locked --features cli`)

Run it after a package was added, removed or updated, or when PDFium, ONNX
Runtime or the OCR models change; a test in hc-core says when that was
forgotten. It writes, into licences/:

  packages.txt     the Rust packages inside the programs, and their licences
  editors.txt      the notices of the engines the Office editors are built on
  pdfium.txt       PDFium and the libraries inside it
  onnxruntime.txt  ONNX Runtime and the libraries inside it
  ocr-models.txt   the OCR models' own licence

The files are kept in the repository, so building needs neither this script
nor a connection.
"""

import io
import json
import re
import subprocess
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "licences"
RULE = "=" * 72


def package_mark(lock: str) -> str:
    """The packages of Cargo.lock in one number (FNV-1a, 64 bits). Our own
    are left out: their number changes with every release. The same sum is in
    crates/hc-core/src/licences.rs."""
    mark = 0xCBF29CE484222325
    for block in lock.split("[[package]]")[1:]:
        name = re.search(r'^name = "(.*)"', block, re.M)[1]
        version = re.search(r'^version = "(.*)"', block, re.M)[1]
        if name.startswith("hc-"):
            continue
        for byte in f"{name} {version}\n".encode():
            mark = ((mark ^ byte) * 0x100000001B3) % (1 << 64)
    return f"{mark:016x}"


def section(title: str, text: str) -> str:
    return f"{RULE}\n{title}\n{RULE}\n\n{text.strip()}\n\n"


def write(name: str, text: str) -> None:
    text = "\n".join(line.rstrip() for line in text.splitlines()).strip() + "\n"
    (OUT / name).write_text(text, encoding="utf-8", newline="\n")
    print(f"licences/{name}: {len(text.encode()) // 1024} KB")


def packages() -> None:
    made = subprocess.run(
        ["cargo", "about", "generate", "--offline", "--workspace", "--format", "json"]
        + ["-c", str(OUT / "about.toml")],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    )  # fmt: skip
    texts: dict[str, tuple[str, set[str]]] = {}
    kinds: dict[str, set[str]] = {}
    for licence in json.loads(made.stdout)["licenses"]:
        for use in licence["used_by"]:
            crate = use["crate"]
            if crate["name"].startswith("hc-") and crate["source"] is None:
                continue
            who = f"{crate['name']} {crate['version']}"
            kinds.setdefault(who, set()).add(licence["id"])
            text = licence["text"].strip()
            texts.setdefault(" ".join(text.split()), (text, set()))[1].add(who)
    lock = (ROOT / "Cargo.lock").read_text(encoding="utf-8")
    out = (
        f"{len(kinds)} packages by other people are inside Hypercube's programs. Each is\n"
        "listed with its licence; the licences' words follow, each once, with the\n"
        "packages they belong to.\n\n"
        f"(Made by tools/make-licences.py. Packages: {package_mark(lock)})\n\n"
    )
    for who in sorted(kinds):
        out += f"{who}: {', '.join(sorted(kinds[who]))}\n"
    out += "\n"
    for text, users in sorted(texts.values(), key=lambda t: (-len(t[1]), min(t[1]))):
        out += section("\n".join(sorted(users)), text)
    write("packages.txt", out)


def checkouts() -> dict[str, Path]:
    """Where cargo unpacked the engines, by the name of their repository."""
    made = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    )  # fmt: skip
    found = {}
    for package in json.loads(made.stdout)["packages"]:
        source = package["source"] or ""
        if match := re.search(r"storytold/([\w-]+?)(?:\.git)?\?", source):
            folder = Path(package["manifest_path"]).parent
            while not (folder / "NOTICE").exists():
                folder = folder.parent
            found[match[1]] = folder
    return found


def editors() -> None:
    folders = checkouts()
    out = (
        "The Word, Excel and PowerPoint editors are built on these four projects.\n"
        "Their notices follow, as their authors wrote them. They also name parts\n"
        "that Hypercube does not use.\n\n"
    )
    for name in ("wordcraft", "gridcraft", "deckcraft", "craft-libs"):
        notice = folders[name] / "NOTICE"
        out += section(f"{name} (https://github.com/storytold/{name})", notice.read_text("utf-8"))
    libs = folders["craft-libs"]
    for title, file in (
        ("English spelling words (SCOWL)", "crates/text/assets/spell/LICENSE-SCOWL.txt"),
        ("Fonts for PDF files (Foxit)", "licenses/pdf-backend/hayro-interpret/assets/LICENSE_FOXIT"),
        ("Letter tables for PDF files (Adobe)", "licenses/pdf-backend/hayro-cmap/LICENSE.txt"),
        ("Colour profiles (Compact ICC Profiles)", "licenses/pdf-writer/LICENSE-ICC.txt"),
    ):
        out += section(title, (libs / file).read_text("utf-8"))
    write("editors.txt", out)


def fetch(address: str) -> bytes:
    print(f"downloading {address}")
    with urllib.request.urlopen(address) as answer:
        return answer.read()


def pinned(file: str, pattern: str) -> str:
    return re.search(pattern, (ROOT / file).read_text("utf-8"), re.M)[1]


def pdfium() -> None:
    release = pinned("scripts/fetch-pdfium.sh", r"^release=(\S+)")
    made = fetch(
        "https://github.com/bblanchon/pdfium-binaries/releases/download/"
        f"{release.replace('/', '%2F')}/pdfium-linux-x64.tgz"
    )
    out = (
        "Hypercube reads and draws PDF files with PDFium (https://pdfium.googlesource.com/pdfium/),\n"
        f"built by https://github.com/bblanchon/pdfium-binaries (release {release}).\n\n"
    )
    with tarfile.open(fileobj=io.BytesIO(made)) as tar:
        names = sorted(n for n in tar.getnames() if n == "LICENSE" or n.startswith("licenses/"))
        for name in names:
            member = tar.extractfile(name)
            if member is None:
                continue
            title = "The build" if name == "LICENSE" else Path(name).stem
            out += section(title, member.read().decode("utf-8", "replace"))
    write("pdfium.txt", out)


def onnxruntime() -> None:
    version = pinned("scripts/fetch-ocr-models.sh", r"^ort=.*/download/v([\d.]+)")
    folder = f"onnxruntime-linux-x64-{version}"
    made = fetch(
        f"https://github.com/microsoft/onnxruntime/releases/download/v{version}/{folder}.tgz"
    )
    out = (
        "Hypercube runs its OCR models with ONNX Runtime "
        f"{version}\n(https://github.com/microsoft/onnxruntime).\n\n"
    )
    with tarfile.open(fileobj=io.BytesIO(made)) as tar:
        for name in ("LICENSE", "ThirdPartyNotices.txt"):
            text = tar.extractfile(f"{folder}/{name}").read().decode("utf-8", "replace")
            out += section("ONNX Runtime" if name == "LICENSE" else "The libraries inside it", text)
    write("onnxruntime.txt", out)


def ocr_models() -> None:
    models = pinned("scripts/fetch-ocr-models.sh", r'^models="(.*)"')
    write("ocr-models.txt", fetch(f"{models}/LICENSE").decode("utf-8"))


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    subprocess.run(["cargo", "fetch", "--locked"], cwd=ROOT, check=True)
    pdfium()
    onnxruntime()
    ocr_models()
    editors()
    packages()
