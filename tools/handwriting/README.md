# Handwriting remover: training tools

The model in `crates/hc-ocr/models/handwriting.onnx` (about 1 MB, 269k
weights, runs on the CPU) was made with these scripts. It was trained
only on made-up pages (`gen.py`): no real documents or photos.

Needs Python 3 with torch (CPU build), numpy, Pillow (with raqm for
Arabic), onnx and onnxruntime, and the fonts listed in `fonts.txt`.

    python gen.py FONTS train.npz 10000 1
    python gen.py FONTS val.npz 800 2
    python train.py train.npz val.npz first.onnx        # 8 epochs
    # then a fine-tune, from the first run's epoch-3 weights, on pages
    # that include tilted print and rules
    python gen.py FONTS train2.npz 8000 3
    python train.py train2.npz val.npz model.onnx 3 EPOCH3.pt 0.001

The shipped model was made this way (10,000 + 8,000 training tiles of
256 pixels, 800 for checking); the seeds and the fine-tune's peak rate
above are a recipe, not a record, so a rerun gives a close model, not
the same bytes. Training took about 3 hours on 4 CPU cores.

`train.py` keeps `OUT.last.pt` after every epoch, so a stopped run can go
on from it; `export.py` turns a `.pt` file into ONNX.

## The pass test

    HC_PDFIUM_DIR=... HC_OCR_MODELS=... python check.py path/to/hc FONTS WORK

On each page in `crates/hc-ocr/tests/data/pages` it checks that the
remover leaves a clean page alone and, after drawing handwriting on it,
removes the handwriting without taking printed ink. A model ships only
if every page passes. `sweep.py` tries other cut-offs on check.py's output.

The 0.2.0 model with the guards below: all six pages pass, on the sharp page and as the
app's Scan screen sees it (preview size, resampled):

| Page | Print painted (clean page) | Handwriting removed | Print lost | App: removed | App: print lost |
|---|---|---|---|---|---|
| lab-en clean | 0.00% | 97.4% | 0.00% | 100.0% | 0.00% |
| lab-ar clean | 0.00% | 95.0% | 0.00% | 95.5% | 0.00% |
| lab-en photo | 0.02% | 89.9% | 0.02% | 82.9% | 0.00% |
| lab-ar photo | 0.00% | 98.3% | 0.00% | 99.8% | 0.05% |
| lab-en noisy | 0.00% | 83.2% | 0.00% | 89.4% | 0.00% |
| lab-ar 200 dpi | 0.00% | 97.1% | 0.00% | 99.9% | 0.00% |

Three guards in the Rust code made these numbers: the page is looked at
three times (as is, moved 7 by 5 pixels, a tenth bigger) and only
pixels found every time count, and printed table rules are protected in `hc_imaging::marks::paint_paper`:
without that, the noisy page lost 0.69% of its print where a pen line
crossed a rule. The third (`handwriting/print.rs`) keeps single printed signs the
model never met (≤, ×, arrows), which it took for pen strokes.
