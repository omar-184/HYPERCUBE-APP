<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img alt="Hypercube" src="docs/assets/logo.svg" width="420">
  </picture>
</h1>

One light, offline Rust app for PDF, OCR, scanning, screenshots and office files, for phones,
tablets and laptops. It replaces [Hypercube Office](https://github.com/omar-184/Hypercube-Office)
and [HYPER-OCR](https://github.com/omar-184/HYPER-OCR).

> **Status:** version 0.5 is for Windows and Android, with a Mac preview: a PDF editor and PDF
> tools, OCR (English and Arabic), scanning (photos, webcam, scanners, handwriting remover), full
> editors for Word, Excel and PowerPoint, and Markdown. What changed in each version is in
> [CHANGELOG.md](CHANGELOG.md).

<p>
  <img alt="Hypercube on a computer: a Word file open in its editor, with three files in tabs" src="docs/img/desktop.png" width="70%">
  <img alt="Hypercube on a phone, in Arabic: the Home screen" src="docs/img/phone-arabic.png" width="24%">
</p>

## Install (Windows)

Download `Hypercube-x.y.z-windows-x64.msi` from the
[latest release](https://github.com/omar-184/HYPERCUBE-APP/releases/latest) and open it. The
installer is not signed yet, so Windows SmartScreen may warn first: choose **More info**, then
**Run anyway**. It adds Hypercube to the Start menu, offers it in **Open with** for PDF, Office,
Markdown and picture files (it never takes a file type over), and puts `hc` on the PATH.
Uninstall it from **Settings > Apps**.

## Updating

On Windows and Android the app looks for a newer version as it opens, and Home says when one is
out; on Mac and Linux, look at the
[latest release](https://github.com/omar-184/HYPERCUBE-APP/releases/latest). **Update** downloads it (checked against the size and
SHA-256 GitHub lists) and **Install now** puts it in place; files with unsaved changes are asked
about first.

- **Windows:** the app closes, Windows asks once to allow the change, and the app opens again.
  A folder unpacked from the .zip is not replaced: Home links to the release instead.
- **Android:** Android asks before the app is replaced (from Android 12 it may stop asking once the
  app has updated itself). It accepts only an update signed with the same key as the installed app;
  see [Android signing key](#android-signing-key).

In a terminal: `hc update`, `hc update download`, `hc update install`.

## Install (Android)

Download `Hypercube-x.y.z-android-arm64.apk` from the same release on the phone or tablet
(Android 10 or newer, 64-bit) and open it. Android asks once to allow installing apps from the
browser or file manager you used. It is not in a store.
The Android app uses internet access only for the update check (switch it off in Settings, the gear
on the Home screen) and for downloading an update you ask for; everything else stays on the phone.

Versions 0.1.0, 0.2.0 and 0.3.0 were each signed with a different key, so Android will not put a
newer version over them: the old app has to be uninstalled first, once. Later versions update from
inside the app.

> **Before you uninstall Hypercube on Android, get your files out.** Uninstalling deletes everything
> saved inside the app: saved files, scans, and the copies of files you opened. Open each file you
> need and press **Share** to send it to Drive, Files, or yourself, and check that it opens there.
> Only then uninstall.

## Install (Mac, preview)

`Hypercube-x.y.z-mac-arm64-preview.dmg` is for Macs with Apple silicon (M1 or newer). It is not
signed by Apple, so macOS blocks it the first time: after that first try, open **System Settings >
Privacy & Security** and choose **Open Anyway** next to Hypercube (on older macOS, Control-click
the app and choose **Open**). It is a preview: it is built and tested by CI on a Mac, but
nobody has tried it by hand yet.

## Linux

There is no download for Linux yet. The app builds and is tested on it: see
[Development](#development).

## Reading text in pictures: limits on use at work

The models that read text in pictures and scans, OCRia-nano by
[LlamaIndex](https://huggingface.co/llamaindex/OCRia-nano), are free for personal use and for
research, but they are not open source. Under
[their licence](licences/ocr-models.txt) nobody may use them, or the text they read:

- at work, if their employer earned more than 2 million US dollars in the last year, or raised
  more than that in total (personal use and research are still allowed);
- in a product that competes with LlamaIndex's own document tools.

This also counts for the copy inside Hypercube. Everything else in the app has no such limit. To
ask for more, write to [LlamaIndex](https://www.llamaindex.ai/contact).

## What the app does

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/mindmap-dark.png">
  <img alt="Mind map of what Hypercube does today" src="docs/assets/mindmap.png">
</picture>

## Goals

- **Offline.** No accounts, no telemetry, no cloud. Only updates go online: each time
  the app opens on Windows or Android it reads the latest release number from this repository (switch it off in
  Settings, the gear on the Home screen), and it downloads the new version only when you press
  Update. Three Office features that reach outside the app start switched off, each with its own switch in Settings: citations from
  Zotero, dictionary and font downloads, and control by other programs such as an AI assistant.
- **Light.** Runs well on a 4 GB RAM laptop and a low-end Android phone. No GPU needed, including OCR.
- **English and Arabic** first, with a full right-to-left interface.
- **Platforms:** downloads for Windows and Android, and a Mac preview; Linux builds from source;
  iPhone and iPad later.

## Workspace

| Crate | Purpose |
| --- | --- |
| `hc-core` | Safe saving, progress and stopping of long jobs, licences, what the other crates share |
| `hc-pdf` | Open, render, search, edit and build PDFs |
| `hc-ocr` | OCR (OCRia-nano on the CPU) with layout, tables and figures |
| `hc-imaging` | Edge detection, deskew, rotation, filters, conversion |
| `hc-office` | Word, Excel and PowerPoint |
| `hc-ui` | Interface state, settings, recent files and the tool catalogue (no drawing code) |
| `hc-app` | The app itself (`hypercube`), drawn with Slint |
| `hc-android` | The app as an Android library, with the Java side in `android/` |
| `hc-platform` | Webcam, scanners, printing, updates and file access per system |
| `hc-cli` | The `hc` command: every tool as a command |
| `hc-start` | The small `hc` in a download, which passes its work to the app beside it |

## Development

Requires Rust 1.97 (installed automatically from `rust-toolchain.toml`).

PDF features need the PDFium library, and OCR needs its models. Two scripts fetch them and check
them against fixed checksums (on Windows, run them in Git Bash, with `win-x64`):

```bash
scripts/fetch-pdfium.sh linux-x64 .pdfium
scripts/fetch-ocr-models.sh ocr-models
export HC_PDFIUM_DIR=$PWD/.pdfium/lib    # on Windows .pdfium/bin
export HC_OCR_MODELS=$PWD/ocr-models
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

### Android signing key

Android replaces an app only with one signed with the same key. This repository's key is stored in
its secrets; releases from 0.4.0 on are signed with it. The key was made once, like this (keep the
file and its password safe: without them no later version can update the app). Never make a new one:

```bash
keytool -genkeypair -storetype PKCS12 -keystore hypercube.p12 -alias hypercube \
  -keyalg RSA -keysize 4096 -validity 20000 -dname "CN=Hypercube"
base64 -w0 hypercube.p12 | gh secret set ANDROID_KEYSTORE_BASE64
gh secret set ANDROID_KEYSTORE_PASSWORD   # asks for the password
```

CI then signs the APKs of `main` and of version tags with it. Pull requests never get the key.

## How work is reviewed

Every module goes through the same five steps: a written spec, a fresh review of that spec, the
owner's approval, the build with tests and a behaviour check against the old apps, and a demo the
owner signs off. See [docs/PLAN.md](docs/PLAN.md).

## License

[GNU Affero General Public License v3.0](LICENSE). The parts by other people keep their own
licences: see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) and [`licences/`](licences), or
**Settings > Licences** in the app. The OCR models have
[limits on use at work](#reading-text-in-pictures-limits-on-use-at-work).

After adding or updating a package, run `tools/make-licences.py`; a test fails until you do.
