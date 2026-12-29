# PDF editor: edit a PDF the way Adobe Acrobat does

Status: approved by Omar on 2026-12-29. Version 0.5 comes out after all six steps, as Omar chose.

Asked by Omar on 2026-12-29: "I need the same editing capability for PDF as, for example, Adobe
Acrobat and similar software do. The last app that we built, the Hypercube Office app, has some of
that functionality. You can start with that, but rebuild it in Rust."

Rules that still hold: offline, no GPU, core crates hold no interface code, every feature is also an
`hc` command with tests, right-to-left ready, English and Arabic.

## 1. In short

Today Hypercube changes a PDF through boxes: type the new words, drag a box over the old ones, save
a copy. The new editor works on the page itself: click text and type, click a picture and drag it,
see the result at once, undo it, save.

It is built in six steps, one pull request each. Steps 1 and 2 are what most people mean by
"editing a PDF"; the rest rounds it off.

## 2. Where we are

Read from the code of Hypercube 0.4 (`hc-pdf`, `hc-ui/marks.rs`, `hc-app/marking.rs`) and of the old
app (`Hypercube-Office/apps/pdf`). The Acrobat column is from general knowledge of Acrobat Pro; it
was not tested side by side.

| What | Acrobat | Old app | Hypercube 0.4 | Step |
| --- | --- | --- | --- | --- |
| Click text on the page and type | yes | yes | no: box and retype, one line | 1 |
| Paragraph wraps again as you type | yes | yes | no | 1 |
| Font, size, colour, bold, italic, alignment | yes | yes | no | 1 |
| Move or delete a block of text | yes | yes | delete only, through the box | 1 |
| Add text, then change it again | yes | yes | add once, size from the box | 1 |
| Undo and redo of edits | yes | yes | undo before saving only | 1 |
| Find and replace text | yes | no | `hc` command only | 1 |
| Save the pictures of a file | yes | no | yes, all at once, from All Tools | 2: also one by one |
| Move, resize, rotate, delete a picture | yes | yes | no: add only | 2 |
| Flip, crop, replace, transparency, order | yes | yes | no | 2 |
| Move or delete drawn lines and shapes | yes | no | no | 2 |
| Comments: pen, shapes, arrows, text boxes, colours | yes | yes | box and note, fixed colours | 3 |
| Comment list, replies, change or delete a comment | yes | yes | no (list by `hc`) | 3 |
| Stamps | yes | no | no | 3 |
| Links: add, change, remove | yes | yes | press only | 4 |
| Headers, footers, backgrounds, Bates numbers | yes | partly | page numbers and watermark | 4 |
| Radio buttons, signature fields, field settings | yes | yes | text, check box, dropdown | 5 |
| Find and blacken words, emails, phone numbers | yes | yes | blacken by box | 5 |
| Saved signatures | yes | yes | no | 5 |
| Signing with a certificate, checking signatures | yes | no | no | 5 |
| Edit a scanned page as text | yes | no | reads text, does not edit it | 6 |

Already there and kept: organize, merge, split, rotate, crop, page size, compress, protect, unlock,
compare, bookmarks, form filling, OCR, conversion to Word, Excel and pictures.

## 3. What gets built

### How it looks

Asked by Omar on 2026-12-29, after approving the plan: "Build a PDF interface similar to the Office
interface, with tabs and tools and full editing capabilities."

An open PDF gets the same row of tabs and tools as Word, Excel and PowerPoint, with undo and redo at
its start and "All tools" at its end. The tools that exist today move into the tabs, so nothing is
hidden behind Ctrl+K any more:

| Tab | Holds |
| --- | --- |
| Home | select, edit text, find and replace, font, size, colour, alignment |
| Insert | text, picture, link, shapes, signature, page numbers, header and footer, watermark |
| Comment | highlight, underline, strike out, note, pen, stamps, comment list |
| Pages | organize, rotate, crop, remove, extract, merge, split, page size |
| Form | fill in, fields, field settings |
| Protect | password, blacken, sign with a certificate, metadata |
| Convert | read text (OCR), to Word, Excel and pictures, compress, extract pictures |
| Picture | shows while a picture is picked: replace, crop, rotate, flip, order, save as a file |

The row can be folded away for reading, as in the Office editors. It lands with step 1, holding every
tool that works by then; each later step adds its own. On a phone the row scrolls, and the selected
thing's tools appear above the keyboard.

### Step 1: tabs and text

- Pointing at the page outlines its text blocks. A click puts the cursor in the text; typing changes
  it on the page. The paragraph wraps inside its block, and the block can be made wider or moved.
- Font, size, colour, bold, italic, underline, alignment and line spacing, for the block or for the
  selected words.
- "Add text": click anywhere and type. It is real text, found by search.
- Delete, copy, cut and paste of text blocks. Find and replace over the whole file.
- **Fonts.** The PDF's own font is kept when it holds every letter typed (many PDFs carry only the
  letters they use). If not, the same font from the computer is put in; if the computer does not
  have it, the closest one is used and the app says so before saving.
- **Arabic** wraps and joins from right to left, mixed lines included. A line whose order cannot be
  told for certain is refused with a reason, never scrambled (as today).
- If a longer paragraph would run over what is below it, the block shows a red edge. Nothing below
  moves by itself; Acrobat does the same.

### Step 2: pictures and shapes

- Click a picture: move, resize, rotate, flip, crop, replace, delete, transparency, bring forward or
  send back, save as a file. Add a picture by button, paste or drop.
- Drawn lines and shapes can be moved, resized, recoloured and deleted.
- Several things picked together, lined up and spaced evenly.

### Step 3: comments

- Pen, highlighter, line, arrow, rectangle, ellipse, text box, note and stamps (Approved, Draft,
  Confidential, your own text or picture), each with colour, thickness and transparency.
- A panel lists every comment with its author and page; reply, change, delete, filter. Comments made
  in Acrobat can be changed too.

### Step 4: links and page furniture

- Links to a web address or a page: add, change, remove.
- Headers and footers (page number, date, file name), Bates numbers, background colour or picture;
  changing or removing those that Hypercube added.

### Step 5: forms, blackening and signatures

- Radio buttons and signature fields; name, required, several lines, choices, default value, tab
  order. Move, resize and delete fields, also in forms made elsewhere.
- Find words, emails, phone and card numbers and mark them all for blackening, to be checked before
  they are removed.
- Signatures saved for next time (kept on this device only).
- Signing with a certificate file (`.pfx`) or one the app makes for you, and showing whether a signed
  PDF was changed since. A certificate made by the app shows as "not trusted" in Acrobat until the
  reader accepts it; that is true for any certificate not bought from an authority.

### Step 6: scanned pages

- "Edit this scan": OCR finds the text, the old ink is painted over with the paper colour, and real
  text is put in its place. Numbers are marked to be checked, as everywhere in our OCR. The page
  looks a little different, because the scanned letters are replaced by a font.

## 4. How it is built

- `hc-pdf` gets an `editor` module: a page as a list of blocks, pictures and shapes; one operation per
  change; and undo by operation. PDFium stays the engine. The old app edits through PDFium too, so its
  rules for finding paragraphs, choosing fonts and refusing unsafe edits are carried over to Rust. Its
  TypeScript is the guide, and its test files become ours.
- After every save the changed pages are read back and compared with what was asked. If they differ,
  the save is cancelled and the file stays as it was.
- `hc-ui` holds what is selected and the undo list; `hc-app` draws it. Edits run beside the window, so
  long files do not freeze it.
- Unsaved edits are covered by the existing safety copy.
- `hc edit blocks|set|move|add|delete|picture|link ...` does the same without the app.

## 5. Saving

Save writes into the opened PDF and keeps "NAME (Hypercube backup)", as Omar chose for Office files on
2026-12-23. "Save as a copy" stays beside it. Two exceptions always ask first:

- a PDF signed with a certificate, because any change breaks its signature;
- blackening, which always makes a new file, because a backup beside it would still hold the secret.

A PDF whose owner has forbidden changes is not edited until its owner password is given.

## 6. Left out

- Adobe's online parts: sending for signature, shared reviews, the AI assistant.
- Scripts inside forms, and forms of the old XFA kind.
- Print-shop checks (PDF/X), 3D, sound and video, accessibility tags. They can come later if wanted.
- Trusted time stamps on signatures: they need the internet.
- Text drawn as outlines (letters turned into shapes) cannot be typed in; it can be moved or deleted
  as a shape, or edited through step 6.

## 7. How each step is checked

- Tests in `hc-pdf` on English, Arabic and mixed files, turned pages, files with cut-down fonts, and
  the old app's test files.
- The app is run and photographed on Linux; Windows, Mac and Android builds run on GitHub.
- Results are opened in a second PDF reader. **Not possible here:** Acrobat itself, and trying it by
  hand on Windows or a tablet. Omar's look at each step covers that.
