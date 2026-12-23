# Hypercube

One light, offline Rust app for PDF, OCR, scanning, screenshots and office files, for phones,
tablets and laptops. It replaces [Hypercube Office](https://github.com/omar-184/Hypercube-Office)
and [HYPER-OCR](https://github.com/omar-184/HYPER-OCR).

> **Status:** version 0.2: PDF tools, OCR (English and Arabic), scanning (photos, webcam,
> scanners, handwriting remover), Word, Excel (with charts), PowerPoint and Markdown on Windows
> and Android, and a first Mac preview.

## Install (Windows)

Download `Hypercube-x.y.z-windows-x64.msi` from the
[latest release](https://github.com/omar-184/HYPERCUBE-APP/releases/latest) and open it. The
installer is not signed yet, so Windows SmartScreen may warn first: choose **More info**, then
**Run anyway**. It adds Hypercube to the Start menu, offers it in **Open with** for PDF, Office,
Markdown and picture files (it never takes a file type over), and puts `hc` on the PATH.
Uninstall it from **Settings > Apps**.

## Install (Android)

Download `Hypercube-x.y.z-android-arm64.apk` from the same release on the phone or tablet
(Android 10 or newer, 64-bit) and open it. Android asks once to allow installing apps from the
browser or file manager you used. The APK is test-signed for now, so it is not in a store.
From version 0.2 the Android app asks for internet access only for the update check (switch it off
in Settings, the gear on the Home screen); everything else stays on the phone.

## Install (Mac, preview)

`Hypercube-x.y.z-mac-arm64-preview.dmg` is for Macs with Apple silicon (M1 or newer). It is not
signed by Apple, so macOS blocks it the first time: after that first try, open **System Settings >
Privacy & Security** and choose **Open Anyway** next to Hypercube (on older macOS, Control-click
the app and choose **Open**). It is a preview: it is built and tested by CI on a Mac, but
nobody has tried it by hand yet.

![Mind map of the plan](docs/assets/mindmap.png)

## Goals

- **Offline.** No accounts, no telemetry, no cloud. Only the update check goes online: each time
  the app opens it reads the latest release number from this repository (switch it off in
  Settings, the gear on the Home screen). Three Office features that reach outside the app start
  switched off: citations from Zotero, dictionary downloads, and control by other programs such
  as an AI assistant.
- **Light.** Runs well on a 4 GB RAM laptop and a low-end Android phone. No GPU needed, including OCR.
- **English and Arabic** first, with a full right-to-left interface.
- **Platforms:** Windows, Android and Linux first; a Mac preview now; iPhone and iPad later.

## Workspace

| Crate | Purpose | Phase |
| --- | --- | --- |
| `hc-core` | Jobs, progress, cancellation, component status | 0 |
| `hc-pdf` | Open, render, search, edit and build PDFs | 1 |
| `hc-ui` | Interface state, settings, recent files and the tool catalogue (no drawing code) | 1 |
| `hc-app` | The app itself (`hypercube`), drawn with Slint | 1 |
| `hc-platform` | Camera, screenshots, sharing and file access per system | 1 |
| `hc-ocr` | OCR (OCRia-nano-1 on CPU) with layout, tables and figures | 3 |
| `hc-imaging` | Edge detection, deskew, rotation, filters, conversion | 3 |
| `hc-office` | Word, Excel and PowerPoint | 6 |
| `hc-cli` | The `hc` command: every tool as a command | 0 |

## Development

Requires Rust 1.97 (installed automatically from `rust-toolchain.toml`).

PDF features need the PDFium library. Download the build for your system from
[pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F8179)
and point `HC_PDFIUM_DIR` at the folder holding `pdfium.dll` or `libpdfium.so`
(or put it next to the program).

```bash
cargo test --workspace
cargo run --bin hc -- doctor
cargo run --bin hypercube -- some.pdf   # the app
```

Every pull request builds the Windows app (a folder with the app, `hc`, PDFium and the OCR
models) and its installer, and checks that the installer installs and uninstalls cleanly:
open the pull request's **Checks**, then the CI run, and download
`Hypercube-<version>-windows-x64-installer` under Artifacts.

To publish a release, update `version` in `Cargo.toml`, write `docs/releases/vX.Y.Z.md`, and push
the tag `vX.Y.Z`: CI builds the installer and the Android app and creates the GitHub release with
them. Making the release on GitHub's Releases page instead (new tag `vX.Y.Z` on `main`) works
too: CI then adds the files and notes to it.

The Android app needs the Android SDK with its NDK (`ANDROID_HOME`), JDK 17, Gradle 8.9 or
newer and [cargo-ndk](https://github.com/bbqsrc/cargo-ndk):

```bash
rustup target add aarch64-linux-android
cargo install cargo-ndk
scripts/build-android.sh   # android/app/build/outputs/apk/release/app-release.apk
```

CI builds the APK on every pull request (artifact `Hypercube-android-arm64`) and adds it to the
release for a version tag.

## How work is reviewed

Every module goes through the same five steps: a written spec, a fresh review of that spec, the
owner's approval, the build with tests and a behaviour check against the old apps, and a demo the
owner signs off. See [docs/PLAN.md](docs/PLAN.md).

## License

[GNU Affero General Public License v3.0](LICENSE).
