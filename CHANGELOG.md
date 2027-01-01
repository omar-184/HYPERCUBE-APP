# Changelog

What changed for the people who use Hypercube. The full notes of each release are on the
[releases page](https://github.com/omar-184/HYPERCUBE-APP/releases) and in
[docs/releases](docs/releases).

## 0.5.1

A new logo, and a new color through the whole app. It installs over 0.4.0, 0.4.1 and 0.5.0.
[Notes](docs/releases/v0.5.1.md)

### Changed

- A new logo and icon: a sheet of paper in a turning cube, for Hypercube's name and what it does. It is the
  app's icon on Windows, Android and Mac, and stands on Home with the name in its own letters. On Android it
  also follows the color theme of the home screen, where that is switched on.
- A new color through the whole app: the cyan of the logo in place of blue. On light ground it is deep enough
  to read, in dark mode it shines. Frames and selections on a page keep one color in both, so they can be
  seen on white paper. Search boxes and text fields follow it too; they used to take the color set in
  Windows or macOS.

## 0.5.0

A PDF editor, and many more Office tools. It installs over 0.4.0 and 0.4.1.
[Notes](docs/releases/v0.5.0.md)

### New

- PDF: the text of a page can be changed on the page itself. "Edit PDF" shows what can be changed: click a
  paragraph, a heading or a cell of a table and type. Lines wrap again as you type, and the block can be
  made wider or narrower, moved, and deleted. Font, size, color, bold, italic, underline, strike-out,
  alignment, direction and line spacing work on what is selected. "Add text" writes anywhere on a page. The
  PDF's own font is kept when it has the letters; when it does not, the app says which font it uses instead.
  Arabic is written and joined from right to left.
- PDF: the pictures and drawn shapes of a page can be changed too. Click one to move it, pull its corners
  to resize it, or turn it by the knob. The Picture tab, which shows while a picture is picked, replaces it,
  crops it, turns and flips it, makes it see-through, puts it over or under other things, and saves it as a
  file of its own. The Shape tab changes the fill color, line color and thickness of a drawn shape. Shift
  or a box drawn with the mouse picks several, to line them up or space them evenly. Pictures are added by
  the button in Insert, by paste, or by dropping a file on the page while editing. Copy and paste work
  across pages and PDFs, the arrow keys move what is picked, and things drawn as one group can be taken apart.
- `hc edit things`, `hc edit picture` and `hc edit thing` do the same from the command line.
- PDF: comments, as in Acrobat. The Comment tab highlights, underlines and strikes out words, and adds notes,
  text boxes, stamps (Approved, Draft, Confidential and more, your own words or a picture), pen and
  highlighter strokes, lines, arrows, boxes and ellipses. Click a comment to move it, resize it, change its
  color, fill, thickness, transparency and text size, or delete it. "All comments" opens a list beside the
  pages with who wrote what and when: find, filter, answer, change and delete there. Comments made in
  Acrobat and other apps can be changed too. The name on your comments is the one in Settings.
- `hc comment` lists, adds, answers, changes and deletes the comments of a PDF.
- PDF: links. "Links" in the Insert tab frames the links of the pages: draw a box to add one, to a web page,
  a mail address or a page of the file, click one to change or remove it, drag it to move or resize it.
- PDF: headers and footers with the page number, the number of pages, the date and the file name; Bates
  numbers, which go on in the next file; and a color or a picture behind the pages. Each can be changed or
  removed later, also after the file was saved and opened again.
- `hc link`, `hc header`, `hc bates` and `hc background` do the same from the command line.
- PDF: forms. The Form tab adds round buttons and signature fields beside text boxes, check boxes and lists.
  Click a field to change its name, choices, default value, whether it must be filled in or takes several
  lines; drag it to move or resize it; set the order of the Tab key; or delete it. This works in forms
  made elsewhere too.
- PDF: Blacken finds words, email addresses, phone numbers and card numbers in the whole file and marks
  them. Look the marks over and press one to take it off before anything is removed.
- PDF: signing with a certificate. "Sign with a Certificate" in the Protect tab uses a .pfx or .p12 file, or
  makes a certificate for you, in a box you draw or in a signature field. The password is never kept. Other
  programs show a certificate made here as not trusted until the reader accepts it. "Check Signatures" says
  who signed a PDF and whether it was changed since; the app works offline, so it does not ask an authority
  whether a certificate is real or was withdrawn.
- PDF: a drawn, typed or photographed signature can be kept for next time, on this device only.
- `hc pdf form` adds and changes fields, `hc pdf sign` with `--pfx` signs with a certificate, `hc pdf cert`
  makes and shows one, and `hc pdf signatures` checks the signatures of a file.
- PDF: a scanned page can become text that can be changed. "Edit This Scan" reads the page, paints the paper
  over the ink and puts real letters in its place, in Arabic and English. First it shows the numbers that may
  be read wrong beside their picture; a line with a number nobody confirmed stays a picture, and so does what
  could not be read well. The page looks a little different after it, and the reading can be wrong: compare it
  with the original, which Undo shows again. `hc ocr edit` does the same from the command line.
- PDF: damaged files that other apps show without a word can now be changed as well. Before, some were
  refused, and in a few a change could leave out what a page showed.
- PDF: tabs over an open PDF, as in Word, Excel and PowerPoint: Home, Insert, Comment, Pages, Form, Protect
  and Convert, with every PDF tool in them.
- PDF: undo and redo, find and replace, and Save into the opened file, which is kept beside it as
  "NAME (Hypercube backup)". "Save as a copy" is in the Home tab. Highlights, notes, pictures, signatures
  and form boxes now go into the open PDF too, and can be undone; before, each made another file.
  Blackening still makes a new file, because a backup would keep what was hidden.
- PDF: changes that are not saved come back after the app was stopped, as for Office files. A PDF signed with
  a certificate is changed only after the app asks, because any change breaks the signature.
- `hc edit` lists, changes, styles, moves, adds and deletes the text of a PDF.
- Excel charts: the smallest and largest value of an axis, the step between its labels and their
  number format, for the value axis, the secondary one and the horizontal one of a scatter chart. A
  series can be put on the secondary axis.
- Excel charts: error bars, by a fixed amount, a percentage, the standard deviation, the standard
  error, or from cells. These and the axes are read from Excel files, saved in them and printed.
- Excel: map charts, in the charts menu of the Insert tab. They color the countries of the world, or the
  states and provinces of nine large ones, by a value or a word, from names in English or Arabic. The map
  is in the app, so it works offline. "Map Options" sets the colors, the area and the names. Map charts of
  Excel files are read and saved; before, saving a file dropped them.
- Excel: pies, columns and bars in 3-D, clustered, stacked or 100% stacked, and pie of pie and bar of
  pie, in the charts menu of the Insert tab. "Change to 3-D or Pie of Pie" makes one of a chart that is
  there, "3-D Rotation" turns it, and "Second Plot of the Pie" chooses the slices that go apart. Those of
  Excel files are shown as they are and saved; before, they were shown flat, and changing one made it flat
  in the file.
- Excel: queries, as in Power Query. "Get Data from a File" in the Data tab brings a CSV or Excel file in as a
  table, and the "Query" tab cleans it up: headers, types, removing, renaming and splitting columns,
  filtering, sorting, removing duplicates, replacing values, and groups with totals. "Refresh" reads the
  file again and does the same steps; columns you added beside them stay. Each step can be taken out. The
  queries are saved as Excel's own. A file you did not pick yourself is read only after the app asks.
- `hc office queries` lists the queries of a workbook, and `hc office refresh` runs them again.
- Word: "Split Window" in the View tab shows two parts of a document, one above the other. Each scrolls on
  its own, and a click in either one writes there. The line between them can be dragged; pressing it
  twice, or dragging it to an end, makes the document whole again.
- Word, Excel and PowerPoint, on Windows: "Screenshot" in the Insert tab adds a picture of an open window,
  of the whole screen, or of a part of it that you drag over. Hypercube steps aside while the screen is
  taken, and the picture goes nowhere but into the file.
- Word, Excel and PowerPoint: 3D models. "3D Model" in the Insert tab adds a GLB, glTF, OBJ, STL, PLY, FBX
  or 3MF file, and the "3D Model" tab shows it from a side or turns it. Models of Office files stay
  models when the file is saved; before, only their picture was left. Everything is drawn on the device,
  without a graphics card.
- `hc scan screenshot` takes `--part X,Y,W,H` for a part of the picture.
- PowerPoint: equations. "Equation" in the Insert tab takes LaTeX, the typed form of Word or a ready
  one, on its own or in a line of text. Equations of a PowerPoint file show as they are written, with
  their fractions, roots and sums, on screen, in the show and in print, and "Edit Equation" changes
  them.
- SVG pictures can be added to Word, Excel and PowerPoint files. A PowerPoint file keeps the SVG itself,
  sharp at any size, also when it came from PowerPoint; before, saving left only a copy made of dots.
- Excel: FILTERXML works. It takes values out of XML text with an XPath, as in
  `=FILTERXML(A1,"//name")`; before, it always gave #VALUE!.
- Excel: slicers of tables are read from Excel files and saved in them. Before, saving a file dropped
  its slicers, also the ones added here.
- Excel: slicers and timelines for PivotTables, in the "PivotTable Analyze" tab. A slicer filters the
  report by the buttons pressed; a timeline by a period of years, quarters, months or days. Both are
  read from Excel files and saved in them.
- Excel: slicers, timelines and check boxes on a sheet are printed and are in the PDF.
- PowerPoint: presenter view, with the notes, the next slide, a clock and a timer. With a second
  screen the audience sees only the slides there; without one it opens with its button or Alt+F5.
- In a slide show: a pen, a highlighter, an eraser, a laser pointer, a black or white screen, all
  slides to jump to, and a number and Enter to go to that slide. Drawings can stay on the slides.
- "Zoom" in the Insert tab: in the show a click moves into the slide in the picture, and with "Return to
  Zoom" back out of it. The picture follows its slide when that changes. "Zoom Options" sets the way
  back, the seconds of the movement and the background. Zooms of PowerPoint files are read and saved
  as zooms; before, saving left a plain picture with a link.
- "Create a Video" saves a slide show as an MP4 file, with its transitions, animations, voices, sounds
  and films, 480 to 2160 pixels high. Slides without a time of their own stay for 5 seconds, or as
  many as you say. It is made on the device while you go on working.
- "Record Slide Show" records your voice and the time of each slide. Both stay on the slides, so the
  show runs by itself with your voice, in PowerPoint too. "Narration from a File" uses a sound file
  instead, and "Clear Narration" takes the voices off. Android asks for the microphone the first time;
  what it hears stays in the presentation.
- "Rehearse Timings" measures each slide, and the show can then run by itself.
- F5 now starts a show with the first slide, as in PowerPoint; Shift+F5 and the button start with the
  slide in view.
- `hc office presenter` lists each slide of a show with its steps, time and notes.

### Fixed

- The toolbar over an open file no longer puts buttons on each other on phones and upright tablets, and
  the name of the file can be read again. Buttons without room are in its "More" menu.
- PDF: a code such as HC-0042 in an Arabic line with a date is found, copied and changed as it is written;
  before, it was read as 0042-HC.

## 0.4.1

The repair of a freeze on Android, and Office tools in tabs. It installs over 0.4.0.
[Notes](docs/releases/v0.4.1.md)

### Changed

- The tools of Word, Excel and PowerPoint files stand in tabs (Home, Insert, Layout and so on), as in
  Microsoft Office. A group's name opens the rest of its tools, and tabs for a table, picture, shape
  or chart show while one is picked.

### Fixed

- Android: the app froze when a new file was made, when photos were scanned, and about a minute
  after something was typed, and then opened on a blank page. What the freeze left on the device is
  cleared.
- On phones and tablets a tap on the page of a Word file, or in a text on a slide, opens the screen
  keyboard again after it was closed.
- Phones and tablets: the tabs that open the menus no longer cover cells, text or buttons of an open
  sheet, document, presentation or text file. They have a strip of their own above it.

## 0.4.0

Full editors for Word, Excel and PowerPoint, updates from inside the app, and the repairs from a full
check of the app. On Android the older app has to be uninstalled first, this one time: get your files
out before. [Notes](docs/releases/v0.4.0.md)

### New

- Word, Excel and PowerPoint files are edited on their own pages, sheets and slides, with the
  tools of the WordCraft, GridCraft and DeckCraft engines.
- Slide shows play transitions, animations, sound and film.
- Three Office features that reach outside the app, each off until you switch it on: dictionary and
  font downloads, citations from Zotero, and control by other programs such as an AI assistant.
- Save changes the opened Office file and keeps a backup beside it. Unsaved work is offered again
  when the app stopped before it was saved (`hc recover`).
- PDF: pick and copy text, search, contents and links in the viewer; Organize with page pictures;
  crop by dragging; a picture as watermark; progress and Stop for long jobs; Show in folder.
- Scan: file name, page size and expected size before saving; drag pages into order.
- Markdown: the headings listed beside the pages.
- A Settings menu, updates from inside the app, and menu handles on phones and tablets.
- Look and language follow the system unless you choose. Settings also has the order of typed
  dates, your name on comments and changes, and clearing of recent and temporary files
  (`hc clean`).
- The licences of everything inside the app, in Settings and with `hc licences`.

### Changed

- The app says that the OCR models have limits on use at work, and what they are.
- Temporary copies are removed when they are no longer needed.

### Fixed

- Many errors found in a full check of the app, among them: Arabic in PDF files and tables,
  dates and numbers in sheets, damaged files, and saving on Android.

## 0.3.0

New files from Home, tabs, undo on the Scan screen, the first Mac preview, and fixes from testing 0.2 on Windows and a
tablet. [Notes](docs/releases/v0.3.0.md)

## 0.2.0

Excel charts, curled pages, webcams and scanners on Windows, the handwriting remover and printing
on Android. [Notes](docs/releases/v0.2.0.md)

## 0.1.0

The first version: PDF tools, OCR in English and Arabic, scanning and Office files on Windows and
Android. [Notes](docs/releases/v0.1.0.md)
