#!/usr/bin/env bash
# Builds the 20-file PDF test set used by the Phase 0 spikes into ./set
# 16 files come from the pdf.js test suite (Apache-2.0); 4 are generated here.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p set gen
base=https://raw.githubusercontent.com/mozilla/pdf.js/master/test/pdfs
for f in tracemonkey TAMReview alphatrans ArabicCIDTrueType annotation-highlight annotation-freetext \
         annotation-text-widget annotation-stamp annotation-choice-widget rotation cmykjpeg devicen \
         mixedfonts sizes asciihexdecode arial_unicode_ab_cidfont; do
  [ -f "set/$f.pdf" ] || curl -sfL -o "set/$f.pdf" "$base/$f.pdf"
done
# Generated pages need Chromium (Playwright) and an Arabic font such as IBM Plex Sans Arabic.
(cd gen && python3 ../make_pages.py)
OUT="$PWD/set" node print_pdf.js "$PWD/gen" gen-lab-en gen-lab-ar gen-mixed-en-ar gen-long-200
