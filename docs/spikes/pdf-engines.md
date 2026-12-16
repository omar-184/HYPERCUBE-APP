# Spike: PDF engine (PDFium vs hayro)

**Result:** PDFium stays the main PDF engine. Both engines rendered all 257 pages of the 20-file test
set with no failures and near-identical output, but only PDFium also gives text, forms and editing.
`hayro` is kept as a pure-Rust option, not added to the app now. One real problem surfaced: PDFium
returns Arabic text partly in reversed (visual) order, so Hypercube needs its own Arabic text
re-ordering layer before search and copy work in Arabic PDFs.

Run on 2026-12-16 in a 4-core Linux cloud container, at 150 dpi, one process per engine and file.
PDFium build 161.0.8206 (bblanchon/pdfium-binaries), `pdfium-render` 0.9.7, `hayro` 0.10.0.

## Test set

20 files, 257 pages ([fetch.sh](../../spikes/testset/fetch.sh) rebuilds it):

- 16 from the pdf.js test suite: a 14-page academic paper, a 23-page magazine review, Arabic CID
  fonts, transparency, CMYK JPEG, DeviceN colour, mixed font types, rotated pages, odd page sizes,
  and seven annotation and form-field files.
- 4 made for Hypercube: an English and an Arabic lab report with the numbers HYPER-OCR misread
  (`5.3`, `0.6`, `5 mg`), a mixed English and Arabic page, and a 200-page document.

## Results

| Measure | PDFium | hayro |
| --- | --- | --- |
| Pages rendered | 257 of 257 | 257 of 257 |
| Median time per page | 15.3 ms | 22.9 ms |
| Slowest file (per page) | 68.9 ms (mixed fonts) | 44.8 ms (CMYK JPEG) |
| 200-page document | 5.8 ms per page | 4.3 ms per page |
| Median peak memory | 25.9 MB | 17.7 MB |
| Highest peak memory | 40.6 MB | 32.1 MB |
| Text extraction | Yes | No |
| Forms, annotations editing, saving | Yes | No (render only) |
| Code | C++ library, 8.2 MB on Linux | Pure Rust, no unsafe |

Visual match: on page 1 of every file, fewer than 4% of pixels differ by more than a quarter of the
grey range, and the differences are anti-aliasing and a one-pixel page-size rounding. Arabic
shaping, joining and right-to-left table layout render the same in both:

![Arabic lab report, PDFium left, hayro right](img/pdf-arabic-pdfium-vs-hayro.png)

Both engines are far inside the Phase 1 target (a 100-page PDF visible in under 1 second): page 1
of every file rendered in under 70 ms.

## Arabic text extraction problem

PDFium's text for the Arabic lab report comes back with some words reversed, for example
`جئاتن ليلاحتلا` for «نتائج التحاليل», while other words on the same page are correct. Search,
copy and any text-based feature would break on Arabic PDFs if this text were used as is.

**Fix planned for `hc-pdf`:** read characters with their positions from PDFium, then rebuild each
line in logical order with the Unicode bidirectional algorithm (`unicode-bidi`). This goes into the
Phase 1 spec for search and copy, with the Arabic lab report as its test.

## Decision

- **PDFium** (via `pdfium-render`) is the engine for viewing, text, forms and editing.
  Prebuilt binaries exist for Windows, Linux, macOS, Android and iOS.
- **hayro** is not added now. It is a credible pure-Rust renderer and could replace PDFium for
  thumbnails or a web build later.
- **Writing PDFs** (merge, split, searchable-PDF text layer) is tested with `lopdf` and `krilla`
  in Phase 2, when the toolbox is built.

## Not covered here

- Timing on the 4 GB Windows laptop and a low-end Android phone: measured in the interface spike.
- Password-protected and damaged PDFs: added to the test set in Phase 2.
