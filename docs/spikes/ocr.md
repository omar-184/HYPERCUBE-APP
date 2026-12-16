# Phase 0 spike: OCR engine

**Question.** Can OCRia-nano-1 be the default OCR of the Rust app: small, CPU only, offline, good on English and Arabic pages with tables, and callable from Rust?

**Answer.** Yes, with one condition. It is far better than Tesseract on every page type we tried and runs from Rust through the `liteparse` crate at about 1 second a page on a plain CPU. It does **not** reach the 100% pass mark on Arabic numbers, so the app must show a number check view before OCR text is trusted (see "What this means for the app").

## Set-up

- Engine: OCRia-nano-1 (8.1M parameters) through LiteParse 2.25.0, ONNX Runtime 1.31.1. Baseline: Tesseract 5.3.4 with `eng+ara`.
- Machine: 4-core cloud container, no GPU.
- Test set: 3 generated documents (English lab report, Arabic lab report, mixed Arabic and English page) × 7 conditions (clean 300 dpi, 200 dpi, noisy JPEG, tilted 1°, tilted 2°, upside down, phone-photo style with perspective and shading) = 21 pages. Each lab page has a 6-row results table and 16 numbers that must come out exactly; the mixed page has 5.
- Scoring: exact number tokens found, share of words recovered, and whether a Markdown table came out. Scripts are in `spikes/ocr/scripts/`, raw scores in `ocr-results.json`.
- Rust check: `spikes/ocr` is a 50-line program that calls `liteparse` with the OCRia-nano backend. Its output was scored the same way.

## Results

| Document (7 pages each) | Engine | Numbers exact | Words found | Tables found |
|---|---|---|---|---|
| English lab | OCRia-nano (Rust) | **108 / 112** | **100%** | **7 / 7** |
| English lab | Tesseract | 55 / 112 | 71% | 3 / 7 |
| Arabic lab | OCRia-nano (Rust) | **88 / 112** | **94%** | **7 / 7** |
| Arabic lab | Tesseract | 53 / 112 | 48% | 4 / 7 |
| Mixed AR + EN | OCRia-nano (Rust) | 19 / 35 | **89%** | n/a |
| Mixed AR + EN | Tesseract | 20 / 35 | 77% | n/a |

The Rust program gave the same scores as the LiteParse command line on all 21 pages.

**Hard pages.** OCRia-nano read the upside-down and phone-photo pages almost as well as clean ones (it turns pages itself). Tesseract returned almost nothing for them and still made the old HYPER-OCR mistake 5.3 → 53.

**Speed and memory** (one worker, models loaded once):

| Build | Time per page | Peak memory | Binary |
|---|---|---|---|
| ONNX Runtime (`ocria-nano`) | 0.9 to 1.2 s (first page 3 s with model load) | 450 to 500 MB | 23 MB |
| Pure Rust (`ocria-tract`) | 5 to 9 s | 590 to 680 MB | 56 MB |
| Tesseract | ~0.65 s | ~110 MB | system package |

An 18-page scanned PDF took 15.5 s with 1 worker (566 MB) and 8.6 s with 4 workers (1.07 GB).

**Model size.** All OCRia-nano files are 78 MB. English and Arabic need only the detector, router, Latin and RTL recognisers and the table model: about 37 MB (the int8 `.u8` copies are the same size here, so no saving from them yet).

## Where it fails

Almost every miss is in the **reference-range column** of the Arabic table and in small mixed-script tokens:

- `5.1 - 3.5` → `3.1  3.5`, `1.3 - 0.7` → `1.7  0.7`, `99 - 70` → `799 - 70`: the hyphen in a right-to-left range gets read as a digit or dropped.
- `×10⁹/L` → garbage; `mg 5` → `5` (unit lost).
- Mixed page: `2026` → `1026`, `AB-17/x` scrambled, `تجريبي` → `تجريي`.
- Arabic tables come out in visual column order (right to left), which is correct for display but must be marked as RTL when exported.

The values in the **result column** (13.8, 5.3, 0.6, 104, 250) were right on every page.

## What this means for the app

1. **Default OCR: OCRia-nano-1 through the `liteparse` crate, ONNX Runtime build.** Pure-Rust tract stays as a fallback for platforms where ONNX Runtime will not load.
2. **Tesseract is not worth shipping as a fallback**: it loses on every document and fails completely on photos.
3. **Number check view (required).** Every number OCR finds is listed beside a crop of where it came from, low-confidence and range cells first, and the user confirms them. Exports of OCR text say "not checked" until this is done. This closes the HYPER-OCR audit failures (5.3 → 53, 0.6 → 06, 5 mg → 5 9).
4. **Range rule.** A cell that looks like a range but has no separator (`3.1  3.5`) or a number that jumps an order of magnitude next to its neighbours (`799 - 70`) is flagged automatically.
5. **Memory.** Plan for about 0.5 GB while OCR runs with one worker; use more workers only on machines with 8 GB or more.
6. **Licence.** OCRia-nano-1 is free below USD 2M revenue or funding and must not be used to build a competitor to LlamaParse or LlamaCloud. Fine for Hypercube today; recheck before any paid release.

## Not tested yet

- Pulling figures and photos out of scanned pages (LiteParse has image extraction; to be tested with real scans in the OCR phase).
- Real scans from Omar's documents and stamps (HYPER-OCR failure F8). The generated set is clean typography; real scans will score lower.
- Windows and Android builds of ONNX Runtime with these models.

## Reproduce

```
lit models pull ocria-nano                      # once, ~78 MB
cd spikes/ocr && cargo build --release
./target/release/spike-ocr page1.png page2.pdf  # one JSON line per file
```

If the `pdfium-sys` build script cannot download PDFium behind a proxy, download it yourself and set `PDFIUM_LIB_PATH` and `PDFIUM_INCLUDE_PATH`.
