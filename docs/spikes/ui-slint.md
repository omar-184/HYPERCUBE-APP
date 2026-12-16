# Phase 0 spike: interface toolkit (Slint)

**Question.** Can Slint carry the Hypercube interface: scroll a long PDF smoothly on a modest machine without a GPU, and draw Arabic correctly?

**Answer.** Yes for both, with one gap we fill ourselves: Slint shapes Arabic and orders mixed Arabic, English and numbers correctly, but it does **not** mirror layouts for right-to-left. Our own components will take an `rtl` setting and flip rows, icons and check boxes.

## Set-up

- `spikes/ui-slint`: Slint 1.19 window with a 200-page PDF in a `ListView` and an Arabic panel (title, paragraph with English words and numbers, button row, a results table, a text box, a check box).
- Pages are rendered by PDFium only when the list asks for them, at 660 px wide, with a 12-page cache. Nothing is rendered ahead.
- The test PDF is 200 pages made from the PDF spike's test set (Arabic, forms, annotations, scans).
- Machine: 4-core cloud container, no GPU, virtual X display. `AUTOSCROLL=1` scrolls 60 px every 16 ms (about 3,700 px a second, a fast fling) from the first page to the last and prints a report.

## Results

| Renderer | Pages drawn | Frame ticks | Longest pause | Page render (median / max) | Peak memory |
|---|---|---|---|---|---|
| Software (CPU only) | 200 / 200 | 2,990 in 48.6 s (≈ 61 per second) | 42 ms | 5.6 / 38 ms | **94 MB** |
| OpenGL (femtovg, here emulated on CPU) | 200 / 200 | 2,990 in 51.6 s | 58 ms | 5.0 / 40 ms | 239 MB |

- Window opens in 13 ms after the PDF is loaded. Release binary: 37 MB (not stripped).
- The software renderer kept up with a fast fling over 200 pages. The one long pause (42 ms, about 2 dropped frames) is a heavy page rendered on the interface thread. The app will render pages on a worker thread so this cannot happen.
- The OpenGL numbers are not meaningful here, because the container has no GPU and emulates one. They have to be measured on a real laptop.

## Arabic

![Slint window: PDF page on the left, Arabic panel on the right](img/ui-slint-arabic.png)

- Letters join correctly (Noto Naskh Arabic), including in the text box.
- Mixed lines are ordered correctly: `OCRia-nano-1`, `CPU`, `GPU`, `5.3` and `(3.5 - 5.1)` sit where an Arabic reader expects.
- A range typed as `13.0 - 17.0` shows as `17.0 - 13.0` when read left to right. That is the correct Unicode behaviour for an Arabic line, and it is exactly what confused the OCR in the OCR spike. Export and the number check view must keep the logical order.
- **Gap:** rows and check boxes are not mirrored. The button row and table look right only because I listed them in visual order, and the check box still has its box on the left. Our component library (`hc-ui`) will flip them from one `rtl` setting.

## What this means for the app

1. **Slint is the interface toolkit.** egui stays as the fallback only if the Android test fails.
2. **Default to the software renderer** on Windows and low-end Android (94 MB for 200 pages). Use the GPU renderer only where it measures faster.
3. **Render pages off the interface thread** with a small cache, as here.
4. **Build our own RTL-aware row, toolbar, table and check box** in `hc-ui`.

## Not tested yet

- Real 4 GB Windows laptop and a low-end Android phone. Android needs the app build added to the Android CI job.
- Arabic text selection and cursor movement inside long mixed lines.
- Screen readers.

## Reproduce

```
cd spikes/ui-slint && cargo build --release
PDFIUM_DIR=/path/to/pdfium/lib ./target/release/spike-ui-slint long.pdf
PDFIUM_DIR=... AUTOSCROLL=1 SLINT_BACKEND=winit-software ./target/release/spike-ui-slint long.pdf
```
