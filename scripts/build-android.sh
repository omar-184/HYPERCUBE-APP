#!/usr/bin/env bash
# Build Hypercube for Android (arm64 phones and tablets) into
# android/app/build/outputs/apk/release/app-release.apk.
# HC_ABI=x86_64 builds for the x86_64 emulator instead (used by CI to start
# the app and check it opens).
#
# Needs: the Android SDK (ANDROID_HOME) with an NDK, JDK 17, Gradle 8.9 or
# newer, `rustup target add aarch64-linux-android` and `cargo install
# cargo-ndk`. Used by CI; the app itself never downloads anything.
#
# Steps: the Rust app as libhypercube.so; PDFium and ONNX Runtime for
# Android (pinned, checked by SHA-256); the OCR models into the APK's
# assets; then Gradle.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
app="$root/android/app/src/main"
abi="${HC_ABI:-arm64-v8a}"
case "$abi" in
  arm64-v8a) pdfium_asset=pdfium-android-arm64.tgz
             pdfium_sum=e74f8d3deb968dcf7e09a15152f19393df932ffc4e519149e61e8e0ee15c9753 ;;
  x86_64) pdfium_asset=pdfium-android-x64.tgz
          pdfium_sum=fd7f3afdae094549e77b44a95e88ff00cb59e84ba5eb5fc79470ccf10c85ccf9 ;;
  *) echo "HC_ABI must be arm64-v8a or x86_64" >&2; exit 1 ;;
esac
rm -rf "$app/jniLibs"
libs="$app/jniLibs/$abi"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"
pdfium_release="chromium/8179"
ort_version=1.31.1
ort_sum=d4d50660300ed2c4f38ffdfd5ab5bfa3a22f995f282dda24f42ea3ea55467b49

sha() { sha256sum "$1" | cut -d' ' -f1; }
fetch() { # url file sha
  if [ -f "$2" ] && [ "$(sha "$2")" = "$3" ]; then return; fi
  curl -fsSL --retry 6 --retry-delay 20 -o "$2.part" "$1"
  if [ "$(sha "$2.part")" != "$3" ]; then
    echo "checksum mismatch: $1" >&2
    rm -f "$2.part"
    exit 1
  fi
  mv "$2.part" "$2"
}

mkdir -p "$libs" "$root/target/android-downloads"
# Slint's Android backend compiles a Java helper against android.jar; use the
# newest SDK platform (not the minimum, 29, which may not be installed).
if [ -z "${ANDROID_JAR:-}" ]; then
  ANDROID_JAR="$(ls -d "${ANDROID_HOME:?set ANDROID_HOME}"/platforms/android-*/android.jar | sort -V | tail -1)"
  export ANDROID_JAR
fi
dl="$root/target/android-downloads"

# The newest installed NDK builds the app and gives its C++ runtime: Slint's
# Android renderer (Skia) comes prebuilt against a recent libc++, and an
# older runtime lacks symbols it needs (the 0.1.0 APK stopped as it opened).
ndk="$(ls -d "${ANDROID_HOME:?set ANDROID_HOME}"/ndk/* | sort -V | tail -1)"
export ANDROID_NDK_HOME="$ndk" ANDROID_NDK_ROOT="$ndk"
echo "using NDK $ndk"

# 1. the app (16 KB pages, as Android 15 devices may use)
# C++ parts are linked against the NDK's shared C++ runtime, which ships in
# the APK (the 0.1.0 APK did not link it and stopped as it opened).
CXXSTDLIB=c++_shared \
RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-lc++_shared" \
  cargo ndk --target "$abi" --platform 29 --output-dir "$app/jniLibs" --link-libcxx-shared \
  build -p hc-android --release --locked
# pdfium-render also comes out as a library of its own, which nothing opens
rm -f "$libs"/libpdfium_render*.so
# ... and that NDK's runtime itself, next to the app
case "$abi" in arm64-v8a) triple=aarch64-linux-android ;; x86_64) triple=x86_64-linux-android ;; esac
cp "$ndk/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/$triple/libc++_shared.so" "$libs/"
bin="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
"$bin/llvm-readelf" -d "$libs/libhypercube.so" | grep NEEDED
if ! "$bin/llvm-readelf" -d "$libs/libhypercube.so" | grep -q 'libc++_shared.so'; then
  echo "libhypercube.so does not link libc++_shared.so: it would not open on Android" >&2
  exit 1
fi
# every C++ symbol the app needs must be in the runtime that ships with it
missing="$(comm -23 \
  <("$bin/llvm-nm" -D --undefined-only "$libs/libhypercube.so" | awk '{print $2}' | grep '__ndk1' | sort -u) \
  <("$bin/llvm-nm" -D --defined-only "$libs/libc++_shared.so" | awk '{print $3}' | sort -u))"
if [ -n "$missing" ]; then
  echo "the C++ runtime lacks symbols the app needs:" >&2
  echo "$missing" | head -20 >&2
  exit 1
fi

# the Java side's native methods must be exported, or its answers (files
# picked, camera frames) never reach the app
for f in onPicked onFrame onPhoto onTest onInstall; do
  if ! "$bin/llvm-nm" -D --defined-only "$libs/libhypercube.so" | grep -q "Java_app_hypercube_HypercubeActivity_$f\$"; then
    echo "libhypercube.so does not export HypercubeActivity.$f" >&2
    exit 1
  fi
done

# 2. PDFium for Android
fetch "https://github.com/bblanchon/pdfium-binaries/releases/download/${pdfium_release/\//%2F}/$pdfium_asset" \
  "$dl/$pdfium_asset" "$pdfium_sum"
rm -rf "$dl/lib"
tar -xzf "$dl/$pdfium_asset" -C "$dl" lib/libpdfium.so
cp "$dl/lib/libpdfium.so" "$libs/libpdfium.so"

# 3. ONNX Runtime for Android (only the library; its Java part is not used)
fetch "https://repo1.maven.org/maven2/com/microsoft/onnxruntime/onnxruntime-android/$ort_version/onnxruntime-android-$ort_version.aar" \
  "$dl/onnxruntime-android.aar" "$ort_sum"
unzip -o -q -j "$dl/onnxruntime-android.aar" "jni/$abi/libonnxruntime.so" -d "$libs"

# 4. the OCR models (and their licence) into the APK
"$root/scripts/fetch-ocr-models.sh" "$dl/ocr-models"
mkdir -p "$app/assets/ocr-models"
for f in "$dl"/ocr-models/*; do
  [ -f "$f" ] && cp "$f" "$app/assets/ocr-models/"
done

# 5. the APK
gradle -p "$root/android" --no-daemon -PhcVersion="$version" -PhcAbi="$abi" assembleRelease
ls -l "$root/android/app/build/outputs/apk/release/"
