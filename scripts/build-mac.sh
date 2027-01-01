#!/usr/bin/env bash
# Build the Mac preview: Hypercube.app (the app, `hc`, PDFium and the OCR
# models inside) in an unsigned .dmg, for Apple silicon.
#
#   scripts/build-mac.sh PDFIUM_DIR OCR_MODELS OUT_DIR
#
# PDFIUM_DIR is the folder scripts/fetch-pdfium.sh mac-arm64 filled;
# OCR_MODELS is the folder scripts/fetch-ocr-models.sh filled. The app is
# not signed or notarised, so macOS asks once: right-click it, Open.
set -euo pipefail

pdfium="$1"
models="$2"
out="$3"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

cargo build --release --locked -p hc-app -p hc-start

app="$out/Hypercube.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# The app finds PDFium and the models next to its own program.
cp target/release/hypercube "$app/Contents/MacOS/"
# `hc` passes its work to the app, so the engines are in the download once.
cp target/release/hc-start "$app/Contents/MacOS/hc"
cp "$pdfium/lib/libpdfium.dylib" "$app/Contents/MacOS/"
cp -R "$models" "$app/Contents/MacOS/ocr-models"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp THIRD-PARTY-NOTICES.md "$app/Contents/Resources/THIRD-PARTY-NOTICES.txt"
mkdir "$app/Contents/Resources/licences"
cp licences/*.txt "$app/Contents/Resources/licences/"

# The icon, from its picture for Macs (tools/make-icons.py).
iconset="$out/hypercube.iconset"
mkdir -p "$iconset"
for s in 16 32 128 256 512; do
  sips -z "$s" "$s" crates/hc-app/icons/hypercube-mac.png --out "$iconset/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) crates/hc-app/icons/hypercube-mac.png --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/hypercube.icns"
rm -rf "$iconset"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Hypercube</string>
  <key>CFBundleDisplayName</key><string>Hypercube</string>
  <key>CFBundleIdentifier</key><string>app.hypercube.desktop</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleExecutable</key><string>hypercube</string>
  <key>CFBundleIconFile</key><string>hypercube</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>To record a slide show with your voice. It stays in the presentation.</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>ar</string></array>
</dict>
</plist>
EOF

# Ad-hoc signature only (Apple silicon will not run unsigned code at all).
codesign --force --deep --sign - "$app"

"$app/Contents/MacOS/hc" doctor
"$app/Contents/MacOS/hc" ocr text crates/hc-ocr/tests/data/pages/lab-en__clean.png "$out/check.md"
grep -qi "potassium" "$out/check.md"
rm -f "$out/check.md"

dmg="$out/Hypercube-$version-mac-arm64-preview.dmg"
rm -f "$dmg"
# The disk shows the app and a shortcut to Applications to drag it to.
stage="$out/dmg"
rm -rf "$stage"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "Hypercube $version" -srcfolder "$stage" -ov -format UDZO "$dmg"
rm -rf "$stage"
echo "$dmg"
