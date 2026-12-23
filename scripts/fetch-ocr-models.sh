#!/usr/bin/env bash
# Fetch the OCR models Hypercube ships (OCRia-nano-1 v1.5.1: detector,
# router, Latin and right-to-left readers) and ONNX Runtime 1.31.1 for this
# system into OUT (default: ocr-models). Used by CI and to build the
# installer; the app itself never downloads anything.
#
# Every file is checked against the SHA-256 that LiteParse 2.25.0 pins.
set -euo pipefail

out="${1:-ocr-models}"
models="https://huggingface.co/llamaindex/OCRia-nano/resolve/v1.5.1"
ort="https://github.com/microsoft/onnxruntime/releases/download/v1.31.1"

files="
1b02389ed66947eedf208dbf8547491d8c03a929b4e17b9529a9b601a21f7f83 det.onnx
ada6b3c5de0800eb43fa81dbec714d47cd2a712a22952ef23cf38c805b27350e det.meta.json
daccb2e3ce3891b7cb95037ada3861e05fd288d7678d2a1e662d9483e04dd361 router.onnx
5e97fcd6a2ce80dc0dbf7f5765d1536344dd6f89bb83444861b6d9432940db10 rec_latin.onnx
28750343723775058ac5f5455bca5d23bd31a9f93d887ae70260e3ac029988d0 rec_latin.charset.json
955ab1af09fed77c7da9449693e4a1aab79ca50c9fb258a4c431e9acec0e21dd rec_latin.meta.json
672586fdadcd5666887eafa9b58809644ec2e6d966884b3fcb16f2dfe6ed1637 rec_rtl.onnx
8ad9b8f6c1bdc17b42a2351948e84a73c487f5bed7f783bc5e8474efad126a80 rec_rtl.charset.json
1094046ecf470064c93cf757f569691e81f664fb62fbd1cbca0cc8421dd8c488 rec_rtl.meta.json
"

# (macOS has shasum instead of sha256sum)
sha() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

fetch() { # url file sha
  if [ -f "$2" ] && [ "$(sha "$2")" = "$3" ]; then return; fi
  echo "downloading $1"
  curl -fsSL --retry 10 --retry-delay 30 -o "$2.part" "$1"
  if [ "$(sha "$2.part")" != "$3" ]; then
    echo "checksum mismatch: $1" >&2
    rm -f "$2.part"
    exit 1
  fi
  mv "$2.part" "$2"
}

mkdir -p "$out/runtime"
echo "$files" | while read -r sum name; do
  if [ -n "$name" ]; then fetch "$models/$name" "$out/$name" "$sum"; fi
done
# the model licence travels with the models (its use restrictions apply)
[ -f "$out/LICENSE" ] || curl -fsSL --retry 6 --retry-delay 20 -o "$out/LICENSE" "$models/LICENSE"

case "$(uname -s)" in
  Linux)
    archive=onnxruntime-linux-x64-1.31.1.tgz
    sum=c849e36a1ef3e22d4ff217b9d1ce4a3cf5b9467b975610913ae959ad5b16bdc9
    lib=onnxruntime-linux-x64-1.31.1/lib/libonnxruntime.so.1.31.1
    dest=libonnxruntime.so ;;
  MINGW* | MSYS* | CYGWIN*)
    archive=onnxruntime-win-x64-1.31.1.zip
    sum=5869e26bb25314375f2d5ef1877e3ea06b1543d6c710e6e4a1ec2f7177ab4b2c
    lib=onnxruntime-win-x64-1.31.1/lib/onnxruntime.dll
    dest=onnxruntime.dll ;;
  Darwin)
    # ONNX Runtime 1.31 is built for Apple silicon only.
    if [ "$(uname -m)" != arm64 ]; then echo "ONNX Runtime 1.31 has no Intel Mac build" >&2; exit 1; fi
    archive=onnxruntime-osx-arm64-1.31.1.tgz
    sum=2e1344a1926ee50eb25b38153cb6992c3567515aef0e677a1a520a1798896d6f
    lib=onnxruntime-osx-arm64-1.31.1/lib/libonnxruntime.1.31.1.dylib
    dest=libonnxruntime.dylib ;;
  *) echo "no ONNX Runtime pinned for $(uname -s)" >&2; exit 1 ;;
esac
if [ ! -f "$out/runtime/$dest" ]; then
  tmp="$(mktemp -d)"
  fetch "$ort/$archive" "$tmp/$archive" "$sum"
  case "$archive" in
    *.tgz) tar -xzf "$tmp/$archive" -C "$tmp" ;;
    *.zip)
      # Git Bash on Windows has no unzip; the runners have 7-Zip.
      if command -v unzip >/dev/null; then unzip -q "$tmp/$archive" -d "$tmp"
      else
        # 7z is a Windows program: give it Windows paths.
        win() { cygpath -w "$1"; }
        7z x -y -o"$(win "$tmp")" "$(win "$tmp/$archive")" >/dev/null
      fi ;;
  esac
  cp "$tmp/$lib" "$out/runtime/$dest"
  cp "$tmp/${lib%%/*}/LICENSE" "$out/runtime/ONNXRUNTIME-LICENSE.txt"
  rm -rf "$tmp"
fi
echo "OCR models and ONNX Runtime are in $out"
