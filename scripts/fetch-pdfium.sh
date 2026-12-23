#!/usr/bin/env bash
# Fetch PDFium, the library that draws and changes PDF files, into OUT.
#
#   scripts/fetch-pdfium.sh SYSTEM [OUT]
#
# SYSTEM is linux-x64, win-x64, mac-arm64, android-arm64 or android-x64; OUT
# is .pdfium unless given. The library ends up in OUT/lib (OUT/bin on
# Windows) with its licences beside it. Used by CI and by every script that
# builds a download; each file is checked against its SHA-256.
#
# The release must match pdfium-render's `pdfium_latest` bindings. After
# changing it here, run tools/make-licences.py.
set -euo pipefail

release=chromium/8179
system="${1:?which system? linux-x64, win-x64, mac-arm64, android-arm64 or android-x64}"
out="${2:-.pdfium}"
case "$system" in
  linux-x64) sum=b4766a6bf2856efbcc6c3cc7d6ae9022bdc6bb36ddc1acdd92d1f1873f773f4b ;;
  win-x64) sum=836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6 ;;
  mac-arm64) sum=44b7c6f55dd33454d0909728bd0adf6c86a8e141b36f07a6b6f50e228e1dfb46 ;;
  android-arm64) sum=e74f8d3deb968dcf7e09a15152f19393df932ffc4e519149e61e8e0ee15c9753 ;;
  android-x64) sum=fd7f3afdae094549e77b44a95e88ff00cb59e84ba5eb5fc79470ccf10c85ccf9 ;;
  *) echo "no PDFium is pinned for $system" >&2; exit 1 ;;
esac

# (macOS has shasum instead of sha256sum)
sha() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

mkdir -p "$out"
# Relative names: Windows tar reads the "D:" of a full path as another computer.
cd "$out"
file="pdfium-$system.tgz"
if [ ! -f "$file" ] || [ "$(sha "$file")" != "$sum" ]; then
  url="https://github.com/bblanchon/pdfium-binaries/releases/download/${release/\//%2F}/$file"
  echo "downloading $url"
  curl -fsSL --retry 6 --retry-delay 20 -o "$file.part" "$url"
  if [ "$(sha "$file.part")" != "$sum" ]; then
    echo "checksum mismatch: $url" >&2
    rm -f "$file.part"
    exit 1
  fi
  mv "$file.part" "$file"
fi
tar -xzf "$file"
echo "PDFium $release for $system is in $out"
