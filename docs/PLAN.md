# Plan

Where Hypercube stands and which decisions hold. What each version brought is in
[CHANGELOG.md](../CHANGELOG.md); the specs in [specs/](specs) are the plans as they were approved.

## Phases

| Phase | State (December 2026) |
| --- | --- |
| 0. Foundations: workspace, CI, trials of the interface, PDF and OCR engines | done |
| 1. Viewer and shell: Home, tabs, fast PDF viewer, search | done |
| 2. PDF tools: merge, split, compress, protect, convert | done |
| 3. OCR and scanning: English and Arabic, camera, scanners, tables | done |
| 4. Image tools and screenshots | done (screenshots on Windows only) |
| 5. PDF editing: annotate, sign, forms, change text, redact | done |
| 6. Office files: Word, Excel and PowerPoint editors | built for 0.4, not released yet |
| 7. Apple | a Mac preview since 0.3; iPhone and iPad not started |

Open: a first try on real scanners, webcams and a Mac; a signed Windows installer; a download for
Linux.

## Decisions

| Topic | Decision |
| --- | --- |
| Licence | AGPL-3.0-only |
| Interface | Slint ([trial](spikes/ui-slint.md)) |
| PDF | PDFium through `pdfium-render`, with `lopdf` and `krilla` in Rust ([trial](spikes/pdf-engines.md)) |
| OCR | OCRia-nano 1.5.1 on ONNX Runtime, on the processor (models 12 MB, [trial](spikes/ocr.md)). Large models that need a graphics card are never the default. Its licence limits use at work, which the app and the README say. |
| OCR rule | Never trust confidence scores alone: a wrong `53` scored 96 in HYPER-OCR. Numbers are flagged for a person to check. |
| Office | The engines of WordCraft, GridCraft and DeckCraft, pinned to one version ([spec](specs/v0.4.md)) |
| Saving | Save changes the opened Office file and keeps a backup beside it |
| Network | Offline, except the update check (on by default, can be switched off), an update the user asks for, and three Office features that start switched off |
