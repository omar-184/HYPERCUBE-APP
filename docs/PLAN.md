# Plan

The living plan is the "Hypercube App: Rust build plan" document in the project. This file keeps
the decisions contributors need offline.

## Phases

0. **Foundations:** workspace and CI, then three spikes (interface, PDF engine, OCR) and design mock-ups.
1. **Viewer and shell:** library, tabs, search, fast PDF viewer on Windows and Android.
2. **PDF toolbox:** merge, split, compress, protect, convert, batch mode.
3. **OCR and scanning:** OCRia-nano pipeline, camera scan, deskew, tables and figures out.
4. **Image tools and screenshots.**
5. **PDF editing:** annotate, sign, forms, edit text, redaction, Arabic-safe edits.
6. **Office files:** view Word, Excel and PowerPoint, convert to PDF; editing after.
7. **Apple platforms and release.**

## Decisions so far

| Topic | Decision |
| --- | --- |
| Licence | AGPL-3.0-only (assumed until confirmed) |
| Default OCR | OCRia-nano-1 (ONNX, about 70 MB, CPU). Large GPU models such as OXR are never the default. |
| OCR rule | Never trust confidence scores alone: a wrong `53` scored 96 in HYPER-OCR. |
| Interface | Slint, to be confirmed by the Phase 0 spike; egui is the fallback |
| PDF | PDFium via `pdfium-render`, with pure-Rust `hayro`, `lopdf`, `krilla`; confirmed by spike |
| Network | Offline except an opt-in update check |

## Phase 0 checklist

- [x] Cargo workspace, crate skeletons and CI for Windows, Linux and Android
- [ ] Interface spike: Slint, 200-page PDF scroll, Arabic right-to-left, on 4 GB laptop and low-end Android
- [ ] PDF spike: PDFium and `hayro` on the 20-file test set
- [ ] OCR spike: OCRia-nano via `ort` and via LiteParse, English and Arabic, against Tesseract
- [ ] Design mock-ups for phone, tablet and desktop in English and Arabic
- [ ] Phase 1 specs written and reviewed
