# Hypercube

One light, offline Rust app for PDF, OCR, scanning, screenshots and office files, for phones,
tablets and laptops. It replaces [Hypercube Office](https://github.com/omar-184/Hypercube-Office)
and [HYPER-OCR](https://github.com/omar-184/HYPER-OCR).

> **Status:** Phase 0 (foundations and spikes). Nothing user-facing yet.

![Mind map of the plan](docs/assets/mindmap.png)

## Goals

- **Offline.** No accounts, no telemetry, no cloud. Only an opt-in update check goes online.
- **Light.** Runs well on a 4 GB RAM laptop and a low-end Android phone. No GPU needed, including OCR.
- **English and Arabic** first, with a full right-to-left interface.
- **Platforms:** Windows, Android and Linux first; macOS, iPhone and iPad later.

## Workspace

| Crate | Purpose | Phase |
| --- | --- | --- |
| `hc-core` | Jobs, progress, cancellation, component status | 0 |
| `hc-pdf` | Open, render, search, edit and build PDFs | 1 |
| `hc-ui` | Adaptive Slint interface for phone, tablet and desktop | 1 |
| `hc-platform` | Camera, screenshots, sharing and file access per system | 1 |
| `hc-ocr` | OCR (OCRia-nano-1 on CPU) with layout, tables and figures | 3 |
| `hc-imaging` | Edge detection, deskew, rotation, filters, conversion | 3 |
| `hc-office` | Word, Excel and PowerPoint | 6 |
| `hc-cli` | The `hc` command: every tool as a command | 0 |

## Development

Requires Rust 1.97 (installed automatically from `rust-toolchain.toml`).

```bash
cargo test --workspace
cargo run --bin hc -- doctor
```

Android builds need the Android NDK and [cargo-ndk](https://github.com/bbqsrc/cargo-ndk):

```bash
rustup target add aarch64-linux-android
cargo ndk --target arm64-v8a --platform 29 build --workspace --release
```

## How work is reviewed

Every module goes through the same five steps: a written spec, a fresh review of that spec, the
owner's approval, the build with tests and a behaviour check against the old apps, and a demo the
owner signs off. See [docs/PLAN.md](docs/PLAN.md).

## License

[GNU Affero General Public License v3.0](LICENSE).
