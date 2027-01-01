# Beta milestone 1: the app shell

> **History.** This is the plan as it was approved then, with what was built noted in it. The app
> has moved on: see the [README](../../README.md) and the [changelog](../../CHANGELOG.md).

Status: building (Omar asked on 2026-12-16 to start the real beta; review in the PR).

## What Omar asked for

- The home screen is as minimal as possible.
- An open file takes the whole screen. Bars and side panels stay hidden until the mouse goes to a screen edge, and can be pinned open and unpinned again.
- Light and dark mode, English and Arabic.
- Most or all of PDF24's tools (list below), plus the office interface, in later milestones.

## Home

- Centre: the app mark, one large **Open File** area (click or Ctrl+O), the five most recent files, and an **All Tools** button.
- Top corner: theme (light/dark), language (English/العربية) and, since 0.4, a gear that opens **Settings** (also Ctrl+,): look and language (each can follow the system), how typed dates are read, the name on comments, clearing recent and temporary files, what may reach outside the app, the update check, the version and the licences. Nothing else.
- **All Tools** opens a sheet with every tool in a grid and a search field (Ctrl+K). Tools not built yet are shown greyed with the milestone that brings them.

## Viewer

- The document fills the window. Pages scroll vertically, rendered by PDFium on a worker thread, a few pages at a time.
- **Edges** (mirrored in Arabic):
  - top edge: toolbar (Home, file name, page *n* of *m*, zoom out, zoom in, fit width, pin);
  - start edge (left in English, right in Arabic): page thumbnails, click to jump;
  - end edge: tools for this file.
- Moving the mouse into an 8-pixel strip at an edge shows that bar over the page. It hides again when the mouse leaves it, unless it is pinned. A pinned bar docks: the pages move out from under it, so nothing is covered.
- **Esc** hides every bar that is not pinned; a second Esc unpins all. **F11** switches the window to the operating system's full screen. Ctrl+Plus and Ctrl+Minus zoom; Page Up and Page Down move a page.
- On touch screens, each bar has a visible handle at its edge that opens and closes it; a tap on the page opens nothing (milestone 1 is desktop-first; touch is checked on Android later).

## Look

The HYPER-OCR "Apple style App" design system: grey ground, white grouped lists, system blue `#0071e3` (since 2027-01-01 the cyan of the logo, see [the brand page](../brand.md)), light and dark values from its tokens. Arabic uses Noto Sans Arabic and mirrors every row, panel and chevron.

## Commands (`hc`)

- `hc pdf info FILE`: pages, size of each page, title.
- `hc pdf render FILE PAGE OUT.png [--width N]`: draw one page to a PNG.

## Tools and milestones

| Milestone | Tools |
|---|---|
| 1. Shell | Open and read PDFs, thumbnails, zoom, light/dark, English/Arabic |
| 2. Pages | Organize PDFs, Merge, Split, Rotate pages, Remove pages, Extract pages, Sort pages, Crop, Pages per sheet, Change page size, Add page numbers, Add watermark, PDF overlay |
| 3. Text | PDF OCR (OCRia-nano-1) with the number check, Extract PDF images, Compare PDFs |
| 4. Security and edits | Protect, Unlock, Blacken (redact), Sign, Annotate, Edit PDF, Flatten, Create fillable form, Edit metadata, Remove metadata, Edit bookmarks, Edit viewer preferences, Repair, Compress, Web optimize |
| 5. Convert and office | Convert to PDF, Convert PDF to (Word, Excel, images, text), Images to PDF, PDF to images, open and view Word, Excel and PowerPoint |

Left out unless Omar wants them: PDF24's "Create invoice" and "Create PDF job application" (web form builders).

## Not in milestone 1

Dragging a file onto the window, printing, touch gestures, saving changes.
