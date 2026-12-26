# Third-party notices

The code, fonts and icons that Hypercube took from other projects. The rest is in
[`licences/`](licences): the packages the programs are built from, the engines of the Office
editors, PDFium, ONNX Runtime and the OCR models. Every copy of the app shows all of it in
Settings, Licences, and with `hc licences`.

## Reading text in pictures (OCR)

The OCR models are OCRia-nano 1.5.1 by LlamaIndex, Inc.
(https://huggingface.co/llamaindex/OCRia-nano), unchanged, under the OCRia-nano Model License
(`licences/ocr-models.txt`). It is not an open-source licence. Nobody may use the models, or the
text they read, at work when their employer earned more than 2 million US dollars in the last
year or raised more than that in total, except for personal use or research; nor in a product
that competes with LlamaIndex's own document tools; nor in any way that breaks the law. These
limits apply to everyone who gets a copy of Hypercube.

The code that runs them, `crates/hc-ocr/src/ocria/`, is adapted from LiteParse 2.25.0
(https://github.com/run-llama/liteparse), Copyright LlamaIndex, Inc., under the Apache License
2.0, whose words are in `licences/packages.txt`. The changes are listed at the top of
`crates/hc-ocr/src/ocria/mod.rs`.

The handwriting model `crates/hc-ocr/models/handwriting.onnx` is Hypercube's own.

## Parts of one system only

On Android the app also contains AndroidX (core, lifecycle and camera; Copyright The Android Open
Source Project) and Kotlin's standard library, under the Apache License 2.0, and the C++ runtime
of the Android NDK (the LLVM project, Apache License 2.0 with LLVM exceptions). The Windows
folder contains Microsoft's Visual C++ runtime, which Microsoft allows to be passed on with a
program.

## Office editors

Hypercube's Word editing is built on WordCraft (https://github.com/storytold/wordcraft),
its PowerPoint editing on DeckCraft (https://github.com/storytold/deckcraft), and both on
craft-libs (https://github.com/storytold/craft-libs), used here under the MIT License.
`vendor/deckcraft-pptx` is DeckCraft's own file reader and writer, slightly changed, and
`vendor/deckcraft-text` its setting of text, changed for equations.
`vendor/gridcraft-pdf` is the PDF writer of GridCraft (https://github.com/storytold/gridcraft),
on which the Excel editing is built, changed to carry its fonts, also under the MIT License.
`vendor/gridcraft-model` and `vendor/gridcraft-chart` are its workbook and its charts, changed
for the limits of axes, for error bars and for maps, and `vendor/gridcraft-functions` its worksheet
functions, changed for FILTERXML, all under the same licence.
`vendor/craft-font-store` is our own stand-in for their font downloader and never goes online. `vendor/unicode-bidi-mirroring` (https://github.com/RazrFalcon/unicode-bidi-mirroring,
MIT License, Copyright (c) 2020 Yevhenii Reizner) is that library with one repair.

The outlines of countries and states in `vendor/gridcraft-chart/data/world.bin` are made with
Natural Earth (https://www.naturalearthdata.com), which is in the public domain.

The fonts that come with WordCraft (Inter, Source Sans 3, Source Serif 4 and JetBrains
Mono), Noto Sans Arabic, and Hypercube Signs (cut from Noto Sans, Noto Sans Math, Noto
Sans Symbols and Noto Sans Symbols 2 by `tools/make-signs-font.py`) are under the SIL Open Font License 1.1, which follows the
MIT License below with each font's copyright line.

## MIT License (WordCraft, DeckCraft, craft-libs)

Copyright (c) 2026 ArtCraft Team and the WordCraft contributors

Copyright (c) 2026 ArtCraft Team and the DeckCraft contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Fonts

Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter)

Copyright 2010-2024 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source'. All Rights Reserved. Source is a trademark of Adobe in the United States and/or other countries.

Copyright 2014 - 2023 Adobe (http://www.adobe.com/), with Reserved Font Name ‘Source’. All Rights Reserved. Source is a trademark of Adobe in the United States and/or other countries.

Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono)

Copyright 2022 The Noto Project Authors (https://github.com/notofonts/arabic)

Copyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic,
https://github.com/notofonts/math and https://github.com/notofonts/symbols)

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
http://scripts.sil.org/OFL

-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION AND CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.

## ISC License (Lucide icon outlines inside DeckCraft's engine)

Copyright (c) 2026 Lucide Icons and Contributors. Some icons derive from Feather,
Copyright (c) 2013-present Cole Bemis, under the MIT License above.

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
