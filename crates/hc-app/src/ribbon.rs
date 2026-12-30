//! The ribbon over a Word file, a workbook, a presentation or a PDF. In the
//! Office editors it has the engines'
//! tools by tab and group, as people know them from Microsoft Office. A group
//! has its everyday tools as buttons, then a menu with all of its tools, so
//! none is more than a tab and a menu away.

use std::cell::RefCell;

use hc_office::book::Book;
use hc_office::tools::{PASSING, Tool};
use hc_ui::Language;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::all_tools::{self, name, off, tools};
use crate::ui::{AppWindow, RibbonBridge, RibbonTool, ToolLine};
use crate::{deck, language, with_state, word};

/// The tabs in the order of Microsoft Office. Those not here follow.
const TABS: [&str; 17] = [
    "Home",
    "Insert",
    "Draw",
    "Design",
    "Layout",
    "Page Layout",
    "References",
    "Mailings",
    "Formulas",
    "Data",
    "Transitions",
    "Animations",
    "Slide Show",
    "Review",
    "View",
    "Automate",
    "Developer",
];

/// The everyday tools: a tab, a group, and its buttons in order. A name is an
/// action of the editor (see `OWN`) or, after `tool:`, a tool of the engine.
/// The groups of a tab come in this order; those not here follow.
type Everyday = &'static [(&'static str, &'static str, &'static [&'static str])];

#[rustfmt::skip]
const WORD: Everyday = &[
    ("Home", "Clipboard", &["paste", "cut", "copy", "tool:edit.formatPainter"]),
    ("Home", "Font", &["font", "size", "bold", "italic", "underline", "strike", "color", "highlight", "clear-format"]),
    ("Home", "Paragraph", &["bullets", "numbers", "outdent", "indent", "left", "center", "right", "justify", "ltr", "rtl", "spacing"]),
    ("Home", "Styles", &["style"]),
    ("Home", "Editing", &["find"]),
    ("Insert", "Pages", &["page-break", "tool:insert.coverPage"]),
    ("Insert", "Tables", &["table"]),
    ("Insert", "Illustrations", &["picture", "screenshot", "tool:insert.model3d", "tool:insert.shape", "tool:insert.chart"]),
    ("Insert", "Links", &["link-bar"]),
    ("Insert", "Header & Footer", &["tool:insert.header", "tool:insert.footer", "tool:insert.pageNumber"]),
    ("Insert", "Text", &["tool:insert.textBox"]),
    ("Insert", "Symbols", &["tool:insert.equation", "tool:insert.symbol"]),
    ("Draw", "Pens", &["draw"]),
    ("Draw", "Tools", &["tool:draw.erase", "tool:draw.lasso"]),
    ("Design", "Document Formatting", &["tool:design.theme"]),
    ("Design", "Page Background", &["tool:design.watermark", "tool:design.pageColor", "tool:design.pageBorders"]),
    ("Layout", "Page Setup", &["tool:layout.margins", "tool:layout.orientation", "tool:layout.size", "tool:layout.columns"]),
    ("Layout", "Paragraph", &["tool:para.spacing"]),
    ("References", "Table of Contents", &["tool:references.toc", "tool:references.updateToc"]),
    ("References", "Footnotes", &["tool:references.footnote"]),
    ("References", "Citations & Bibliography", &["tool:references.citation", "tool:references.bibliography"]),
    ("References", "Captions", &["tool:references.caption"]),
    ("Mailings", "Start Mail Merge", &["tool:mailings.start", "tool:mailings.recipients"]),
    ("Mailings", "Write & Insert Fields", &["tool:mailings.insertField"]),
    ("Mailings", "Preview Results", &["tool:mailings.preview"]),
    ("Mailings", "Finish", &["tool:mailings.finish"]),
    ("Review", "Proofing", &["tool:review.spelling", "tool:review.wordCount"]),
    ("Review", "Comments", &["tool:review.newComment"]),
    ("Review", "Tracking", &["tool:review.trackChanges"]),
    ("Review", "Changes", &["tool:review.accept", "tool:review.reject"]),
    ("View", "Views", &["tool:view.printLayout", "tool:view.readMode", "tool:view.outline"]),
    ("View", "Show", &["tool:view.gridlines"]),
    ("View", "Window", &["tool:view.split"]),
    ("Table Layout", "Rows & Columns", &["tool:table.insertRowBelow", "tool:table.insertColumnRight", "tool:table.deleteRow", "tool:table.deleteColumn"]),
    ("Table Layout", "Merge", &["tool:table.merge", "tool:table.split"]),
    ("Table Design", "Table Styles", &["tool:table.style", "tool:table.shading"]),
    ("Table Design", "Borders", &["tool:table.borders"]),
    ("Picture Format", "Size", &["tool:picture.crop", "tool:picture.size"]),
    ("Picture Format", "Adjust", &["tool:picture.corrections"]),
    ("Shape Format", "Shape Styles", &["tool:shape.fill", "tool:shape.outline"]),
    ("Header & Footer", "Header & Footer", &["tool:insert.closeHeader"]),
    ("Outlining", "Close", &["tool:outline.close"]),
    ("3D Model", "3D Model Views", &["tool:model3d.view"]),
    ("3D Model", "Rotate", &["tool:model3d.left", "tool:model3d.right", "tool:model3d.up", "tool:model3d.down", "tool:model3d.rotate"]),
];

#[rustfmt::skip]
const SHEET: Everyday = &[
    ("Home", "Clipboard", &["paste", "cut", "copy", "painter"]),
    ("Home", "Font", &["font", "size", "bold", "italic", "underline", "strike", "color", "fill", "borders"]),
    ("Home", "Alignment", &["left", "center", "right", "place", "wrap", "merge"]),
    ("Home", "Number", &["format", "percent", "more-decimals", "fewer-decimals"]),
    ("Home", "Styles", &["tool:home.conditionalFormat", "tool:home.formatAsTable"]),
    ("Home", "Cells", &["cells"]),
    ("Home", "Editing", &["sum", "data", "find"]),
    ("Insert", "Tables", &["tool:insert.pivotTable", "table"]),
    ("Insert", "Charts", &["charts"]),
    ("Insert", "Illustrations", &["picture-file", "screenshot", "tool:insert.model3d", "tool:insert.shape"]),
    ("Insert", "Controls", &["tool:insert.checkbox"]),
    ("Insert", "Links", &["tool:insert.link"]),
    ("Insert", "Text", &["tool:insert.textBox"]),
    ("Insert", "Symbols", &["tool:insert.equation", "tool:insert.symbol"]),
    ("Draw", "Tools", &["draw"]),
    ("Page Layout", "Page Setup", &["tool:pageLayout.margins", "tool:pageLayout.orientation", "tool:pageLayout.size", "tool:pageLayout.printArea"]),
    ("Page Layout", "Scale to Fit", &["tool:pageLayout.scaleToFit"]),
    ("Formulas", "Function Library", &["sum", "tool:formulas.insertFunction"]),
    ("Formulas", "Defined Names", &["tool:formulas.nameManager"]),
    ("Formulas", "Formula Auditing", &["tool:formulas.tracePrecedents", "tool:formulas.showFormulas"]),
    ("Data", "Sort & Filter", &["sort-up", "sort-down", "filter"]),
    ("Data", "Data Tools", &["tool:data.removeDuplicates", "tool:data.textToColumns", "tool:data.validation"]),
    ("Data", "Get & Transform Data", &["tool:data.fromTextCsv", "tool:query.fromFile"]),
    ("Data", "Queries & Connections", &["tool:data.refreshAll"]),
    ("Review", "Proofing", &["tool:review.spelling"]),
    ("Review", "Comments", &["tool:review.newComment"]),
    ("Review", "Notes", &["tool:review.newNote"]),
    ("Review", "Protect", &["tool:review.protectSheet"]),
    ("View", "Workbook Views", &["tool:view.normal", "tool:view.pageLayout", "tool:view.pageBreakPreview"]),
    ("View", "Window", &["freeze"]),
    ("View", "Show", &["tool:view.gridlines", "tool:view.headings"]),
    ("View", "Macros", &["tool:macro.record"]),
    ("Automate", "Macros", &["tool:macro.run"]),
    ("Table Design", "Table Styles", &["tool:table.style"]),
    ("Table Design", "Table Style Options", &["tool:table.totalRow"]),
    ("Chart Design", "Type", &["tool:chart.changeType", "tool:chart.solidType"]),
    ("Chart Design", "Chart Layouts", &["tool:chart.addElement", "tool:chart.axisValue", "tool:chart.errorBars", "tool:chart.mapOptions", "tool:chart.rotation3D", "tool:chart.secondPlot"]),
    ("Chart Design", "Data", &["tool:chart.selectData"]),
    ("Shape Format", "Arrange", &["tool:object.move", "tool:object.delete"]),
    ("PivotTable Analyze", "PivotTable", &["tool:pivot.addField"]),
    ("PivotTable Analyze", "Filter", &["tool:pivot.insertSlicer", "tool:pivot.insertTimeline"]),
    ("PivotTable Analyze", "Data", &["tool:pivot.refresh"]),
    ("Slicer", "Slicer", &["tool:slicer.clear"]),
    ("Slicer", "Timeline", &["tool:timeline.period", "tool:timeline.level"]),
    ("Query", "Query", &["tool:query.refresh", "tool:query.changeSource", "tool:query.removeStep"]),
    ("Query", "Transform", &["tool:query.headers", "tool:query.type", "tool:query.replaceValues", "tool:query.splitColumn", "tool:query.groupBy"]),
    ("Query", "Columns and Rows", &["tool:query.removeColumns", "tool:query.renameColumn", "tool:query.filterRows", "tool:query.sortRows", "tool:query.removeDuplicates"]),
    ("3D Model", "3D Model Views", &["tool:model3d.view"]),
    ("3D Model", "Rotate", &["tool:model3d.left", "tool:model3d.right", "tool:model3d.up", "tool:model3d.down", "tool:model3d.rotate"]),
];

#[rustfmt::skip]
const DECK: Everyday = &[
    ("Home", "Slides", &["add", "slide"]),
    ("Home", "Clipboard", &["paste", "cut", "copy", "tool:format.painter"]),
    ("Home", "Font", &["font", "size", "bold", "italic", "underline", "color"]),
    ("Home", "Paragraph", &["bullets", "numbers", "left", "center", "right", "paragraph"]),
    ("Home", "Drawing", &["fill", "line", "arrange"]),
    ("Home", "Editing", &["find"]),
    ("Insert", "Tables", &["table"]),
    ("Insert", "Images", &["picture", "screenshot"]),
    ("Insert", "Illustrations", &["shape", "tool:insert.model3d", "tool:insert.chart", "tool:insert.smartArt", "tool:insert.icon"]),
    ("Insert", "Text", &["text-box", "tool:insert.slideNumber"]),
    ("Insert", "Links", &["link-bar", "tool:insert.zoom"]),
    ("Insert", "Symbols", &["tool:insert.equation"]),
    ("Insert", "Media", &["tool:insert.video", "tool:insert.audio"]),
    ("Draw", "Draw", &["draw"]),
    ("Design", "Themes", &["theme"]),
    ("Design", "Variants", &["tool:design.colors", "tool:design.fonts"]),
    ("Design", "Customize", &["background", "tool:design.slideSize"]),
    ("Transitions", "Transition to This Slide", &["tool:transition.set"]),
    ("Transitions", "Timing", &["tool:transition.timing", "tool:transition.applyAll"]),
    ("Animations", "Animation", &["tool:animation.set"]),
    ("Animations", "Advanced Animation", &["tool:animation.add"]),
    ("Animations", "Timing", &["tool:animation.timing"]),
    ("Slide Show", "Start Slide Show", &["show", "tool:show.presenterView"]),
    ("Slide Show", "Set Up", &["tool:slide.hide", "tool:show.setup", "tool:show.rehearse"]),
    ("Slide Show", "Recording", &["tool:show.record", "tool:show.clearNarration", "tool:file.video"]),
    ("Review", "Proofing", &["tool:review.spelling"]),
    ("Review", "Comments", &["tool:comment.add"]),
    ("View", "Master Views", &["tool:view.slideMaster"]),
    ("View", "Show", &["notes", "tool:view.guides"]),
    ("Table Layout", "Rows & Columns", &["tool:table.insertRowBelow", "tool:table.insertColumnRight", "tool:table.deleteRow", "tool:table.deleteColumn"]),
    ("Table Layout", "Merge", &["tool:table.merge", "tool:table.split"]),
    ("Table Design", "Table Styles", &["tool:table.style", "tool:table.cellFill"]),
    ("Table Design", "Draw Borders", &["tool:table.borders"]),
    ("Picture Format", "Size", &["tool:picture.crop"]),
    ("Picture Format", "Adjust", &["tool:picture.adjust"]),
    ("Shape Format", "Shape Styles", &["fill", "line", "tool:shape.effects"]),
    ("Shape Format", "Arrange", &["arrange", "tool:arrange.group"]),
    ("Chart Design", "Data", &["tool:chart.data"]),
    ("Chart Design", "Type", &["tool:chart.type"]),
    ("Playback", "Preview", &["tool:media.play", "tool:media.stop"]),
    ("Slide Master", "Close", &["tool:view.closeMaster"]),
    ("3D Model", "3D Model Views", &["tool:model3d.view"]),
    ("3D Model", "Rotate", &["tool:model3d.left", "tool:model3d.right", "tool:model3d.up", "tool:model3d.down", "tool:model3d.rotate"]),
];

/// The editors' own actions: the icon (or a letter, or nothing for one that
/// shows a value), and the name in English and Arabic.
type Own = (&'static str, &'static str, &'static str, &'static str);

#[rustfmt::skip]
const OWN: &[Own] = &[
    ("edit-text", "M4 5h10 M9 5v10 M7 15h4 M13 19l1-3 5-5 2 2-5 5z", "Edit PDF", "تحرير PDF"),
    ("add-text", "M4 6V4h12v2 M10 4v12 M8 16h4 M18 14v6 M15 17h6", "Add text", "إضافة نص"),
    ("delete-text", "M5 7h14 M10 7V4h4v3 M7 7l1 13h8l1-13 M10 11v5 M14 11v5", "Delete this text", "حذف هذا النص"),
    ("save-copy", "M8 8h12v12H8z M4 16V4h12 M14 11v6 M11 14h6", "Save as a copy", "حفظ كنسخة"),
    ("add-picture", "M4 5h16v14H4z M4 16l5-5 4 4 3-3 4 4 M15 9h0.100", "Picture", "صورة"),
    ("pic-replace", "M4 5h10v8H4z M4 11l3-3 4 4 M17 7h3v13H9v-3 M12 14l-3 3 3 3", "Replace", "استبدال"),
    ("pic-save", "M4 4h13l3 3v13H4z M8 4v5h7V4 M8 20v-6h8v6", "Save as a file", "حفظ كملف"),
    ("pic-crop", "M7 3v14h14 M3 7h14v14", "Crop", "اقتصاص"),
    ("pic-whole", "M8 4H4v4 M16 4h4v4 M20 16v4h-4 M8 20H4v-4 M8 8h8v8H8z", "Uncrop", "إلغاء الاقتصاص"),
    ("cover", "M4 4h16v16H4z M4 12h8V4 M12 12h8 M12 12v8 M8 4v8 M4 8h8", "Transparency", "الشفافية"),
    ("turn", "M20 5v5h-5 M19.500 10a8 8 0 1 0 0.500 4", "Turn", "تدوير"),
    ("order", "M4 4h11v11H4z M15 9h5v11H9v-5", "Order", "الترتيب"),
    ("line-up", "M4 3v18 M7 6h13v4H7z M7 14h8v4H7z", "Line up", "محاذاة"),
    ("double", "M4 4h11v11H4z M9 19v1h11V9h-1 M9.500 7v5 M7 9.500h5", "Duplicate", "تكرار"),
    ("apart", "M4 4h6v6H4z M14 14h6v6h-6z M14 4h6v6h-6z M4 14h6v6H4z", "Take apart", "تفكيك"),
    ("delete-thing", "M5 7h14 M10 7V4h4v3 M7 7l1 13h8l1-13 M10 11v5 M14 11v5", "Delete", "حذف"),
    ("thing-fill", "M10 4l8 8-7 7-7-7z M20 15c1.300 2 1.300 4 0 4s-1.300-2 0-4z", "Fill color", "لون التعبئة"),
    ("thing-line", "M4 20h16 M7 15l9-10 3 2.700-9 9-3.600 0.900z", "Line color", "لون الخط"),
    ("thick", "M4 6h16 M4 11h16v1H4z M4 16h16v3H4z", "Line thickness", "سُمك الخط"),
    ("note-list", "M4 5h16v11h-9l-4 4v-4H4z M8 9h8 M8 12h5", "All comments", "كل التعليقات"),
    ("note:highlight", "M4 21h16 M8 17v-4l8-9 4 3.5-8 9.500z M8 13l4 3.500", "Highlight", "تظليل"),
    ("note:underline", "M7 4v7a5 5 0 0 0 10 0V4 M5 20h14", "Underline", "تسطير"),
    ("note:strike", "M4 12h16 M16 7a4 4 0 0 0-4-3c-2.500 0-4 1.500-4 3.500 0 1.500 1 2.500 2 3 M8 16a4 4 0 0 0 4 4c2.500 0 4.500-1.500 4.500-4 0-1-0.300-1.500-0.800-2", "Strike out", "شطب"),
    ("note:note", "M4 4h16v12h-8l-4 4v-4H4z M12 7v6 M9 10h6", "Note", "ملاحظة"),
    ("note:text", "M4 5h16v14H4z M8 10V9h8v1 M12 9v7 M10.500 16h3", "Text box", "مربع نص"),
    ("stamp", "M9 14l1-4a3.500 3.500 0 1 1 4 0l1 4 M5 14h14v4H5z M5 21h14", "Stamp", "ختم"),
    ("note:pen", "M4 20l1-4L16 5l3 3L8 19z M14 7l3 3", "Pen", "قلم"),
    ("note:marker", "M9 15l-1 4H4l4-4z M8 14l8-10 4 3.500-8 9.500z M13 20h7", "Highlighter", "قلم تظليل"),
    ("note:line", "M5 19L19 5", "Line", "خط"),
    ("note:arrow", "M5 19L19 5 M11 5h8v8", "Arrow", "سهم"),
    ("note:box", "M4 6h16v12H4z", "Box", "مربع"),
    ("note:ellipse", "M3 12a9 6 0 1 0 18 0a9 6 0 1 0-18 0", "Ellipse", "شكل بيضوي"),
    ("note-color", "M4 20h16 M7 15l9-10 3 2.700-9 9-3.600 0.900z", "Color", "اللون"),
    ("note-fill", "M10 4l8 8-7 7-7-7z M20 15c1.300 2 1.300 4 0 4s-1.300-2 0-4z", "Fill color", "لون التعبئة"),
    ("note-thick", "M4 6h16 M4 11h16v1H4z M4 16h16v3H4z", "Line thickness", "سُمك الخط"),
    ("note-cover", "M4 4h16v16H4z M4 12h8V4 M12 12h8 M12 12v8 M8 4v8 M4 8h8", "Transparency", "الشفافية"),
    ("note-size", "M3 18l4.500-12L12 18 M4.500 14h6 M14 18l3-8 3 8 M15 15.500h4", "Text size", "حجم النص"),
    ("note-delete", "M5 7h14 M10 7V4h4v3 M7 7l1 13h8l1-13 M10 11v5 M14 11v5", "Delete comment", "حذف التعليق"),
    ("cut", "M3 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0 M3 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0 M20 4L8.1 15.9 M14.5 14.5L20 20 M8.1 8.1L12 12", "Cut", "قص"),
    ("copy", "M9 9h11v11H9z M5 15H4V4h11v1", "Copy", "نسخ"),
    ("paste", "M9 4H6v17h12V4h-3 M9 2h6v4H9z", "Paste", "لصق"),
    ("style", "", "Style", "الشكل"),
    ("font", "", "Font", "الخط"),
    ("size", "", "Text size", "حجم النص"),
    ("bold", "B", "Bold", "غامق"),
    ("italic", "I", "Italic", "مائل"),
    ("underline", "U", "Underline", "تحته خط"),
    ("strike", "S", "Strikethrough", "يتوسطه خط"),
    ("color", "A", "Text color", "لون النص"),
    ("highlight", "M4 21h16 M8 17v-4l8-9 4 3.5-8 9.500z M8 13l4 3.500", "Highlight", "تمييز"),
    ("clear-format", "M4 7V4h13v3 M10.500 4L8 17 M14 14l6 6 M20 14l-6 6", "Clear formatting", "إزالة التنسيق"),
    ("left", "M4 6h16 M4 10h10 M4 14h16 M4 18h10", "Align left", "محاذاة لليسار"),
    ("center", "M4 6h16 M7 10h10 M4 14h16 M7 18h10", "Center", "توسيط"),
    ("right", "M4 6h16 M10 10h10 M4 14h16 M10 18h10", "Align right", "محاذاة لليمين"),
    ("justify", "M4 6h16 M4 10h16 M4 14h16 M4 18h16", "Align both sides", "ضبط الجانبين"),
    ("ltr", "M11 3v10 M15 3v10 M17 3H10a3 3 0 0 0 0 6h1 M4 18h16 M17 15l3 3-3 3", "Left to right", "من اليسار إلى اليمين"),
    ("rtl", "M11 3v10 M15 3v10 M17 3H10a3 3 0 0 0 0 6h1 M4 18h16 M7 15l-3 3 3 3", "Right to left", "من اليمين إلى اليسار"),
    ("bullets", "M9 6h11 M9 12h11 M9 18h11 M4.500 6h0.100 M4.500 12h0.100 M4.500 18h0.100", "Bullets", "نقاط"),
    ("numbers", "M10 6h10 M10 12h10 M10 18h10 M4 4.500l1.500-1v5 M4 15.500a1.300 1.300 0 0 1 2.400 0.800c0 1-2.400 2-2.400 3.200h2.600", "Numbered list", "قائمة مرقمة"),
    ("outdent", "M4 5h16 M12 10h8 M12 14h8 M4 19h16 M7.500 9L4 12l3.500 3", "Less indent", "تقليل المسافة البادئة"),
    ("indent", "M4 5h16 M12 10h8 M12 14h8 M4 19h16 M4 9l3.500 3L4 15", "More indent", "زيادة المسافة البادئة"),
    ("spacing", "M11 6h9 M11 12h9 M11 18h9 M5 4v16 M3 6l2-2 2 2 M3 18l2 2 2-2", "Line spacing", "تباعد الأسطر"),
    ("table", "M4 5h16v14H4z M4 10h16 M4 14.500h16 M10 5v14 M15 5v14", "Table", "جدول"),
    ("picture", "M4 5h16v14H4z M4 16l5-5 4 4 3-3 4 4 M15 9h0.100", "Picture", "صورة"),
    ("screenshot", "M4 8V4h4 M16 4h4v4 M20 16v4h-4 M8 20H4v-4 M8 9h8v6H8z", "Screenshot", "لقطة شاشة"),
    ("draw", "M4 20l1-4L16 5l3 3L8 19z M14 7l3 3", "Draw", "رسم"),
    ("link-bar", "M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1 M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1", "Link", "رابط"),
    ("page-break", "M6 3v6h12V3 M6 21v-6h12v6 M3 12h3 M10.500 12h3 M18 12h3", "New page", "صفحة جديدة"),
    ("find", "M11 4a7 7 0 1 0 0 14a7 7 0 1 0 0-14 M16 16l5 5", "Find and replace", "بحث واستبدال"),
    ("add", "M4 6h12v9H4z M8 19h12v-9 M10 8v5 M7.500 10.500h5", "New slide", "شريحة جديدة"),
    ("slide", "", "Slide", "الشريحة"),
    ("text-box", "M4 4h16v16H4z M8 9V8h8v1 M12 8v8 M10.500 16h3", "Text box", "مربع نص"),
    ("shape", "M4 4h9v9H4z M10 15a5 5 0 1 0 5-5", "Shape", "شكل"),
    ("paragraph", "M11 6h9 M11 12h9 M11 18h9 M5 4v16 M3 6l2-2 2 2 M3 18l2 2 2-2", "Paragraph", "الفقرة"),
    ("fill", "M10 4l8 8-7 7-7-7z M20 15c1.300 2 1.300 4 0 4s-1.300-2 0-4z", "Fill color", "لون التعبئة"),
    ("line", "M4 20h16 M7 15l9-10 3 2.700-9 9-3.600 0.900z", "Outline", "المخطط الخارجي"),
    ("arrange", "M4 4h10v10H4z M10 14v6h10V10h-6", "Arrange", "ترتيب"),
    ("theme", "M12 3a9 9 0 1 0 0 18c2 0 2-1.500 1.500-2.500-0.800-1.500 0.300-2.500 1.500-2.500h2a4 4 0 0 0 4-4c0-5-4-9-9-9z M8 11h0.100 M12 7.500h0.100 M16 11h0.100", "Theme", "السمة"),
    ("background", "M4 5h16v14H4z M4 14l10-9 M4 19L20 5 M11 19l9-8", "Background", "الخلفية"),
    ("notes", "M4 4h16v9H4z M4 17h16 M4 21h10", "Speaker notes", "ملاحظات المتحدث"),
    ("painter", "M5 4h12v5H5z M17 6h3v6h-9v3 M9 15h4v6H9z", "Format painter", "نسخ التنسيق"),
    ("sum", "M18 5H6l7 7-7 7h12", "Sum", "المجموع"),
    ("borders", "M4 4h16v16H4z M4 12h16 M12 4v16", "Borders", "الحدود"),
    ("place", "M4 4h16 M4 20h16 M12 7v10 M9 10l3-3 3 3 M9 14l3 3 3-3", "Place in the cell", "الموضع في الخلية"),
    ("wrap", "M4 6h16 M4 12h13a3 3 0 0 1 0 6h-4 M15 15.500l-2.500 2.500 2.500 2.500 M4 18h5", "Wrap text", "التفاف النص"),
    ("merge", "M4 5h16v14H4z M7 12h4 M9.500 10l2 2-2 2 M17 12h-4 M14.500 10l-2 2 2 2", "Join cells", "دمج الخلايا"),
    ("format", "", "Number format", "تنسيق الأرقام"),
    ("percent", "M6 18L18 6 M5 7.500a2 2 0 1 0 4 0a2 2 0 1 0-4 0 M15 16.500a2 2 0 1 0 4 0a2 2 0 1 0-4 0", "Percent", "نسبة مئوية"),
    ("more-decimals", "M4 17h0.100 M8 9.500a2 2 0 0 1 4 0v5a2 2 0 0 1-4 0z M15 9.500a2 2 0 0 1 4 0v2 M17 14v6 M14 17h6", "More decimals", "منازل عشرية أكثر"),
    ("fewer-decimals", "M4 17h0.100 M8 9.500a2 2 0 0 1 4 0v5a2 2 0 0 1-4 0z M14 17h6", "Fewer decimals", "منازل عشرية أقل"),
    ("cells", "M4 4h16v5H4z M4 15h16v5H4z M12 10v4 M10 12h4", "Rows and columns", "الصفوف والأعمدة"),
    ("data", "M4 5h16l-6 7v6l-4 2v-8z", "Sort and filter", "ترتيب وتصفية"),
    ("freeze", "M4 4h16v16H4z M4 9h16 M9 4v16 M4 4l5 5", "Freeze rows and columns", "تجميد الصفوف والأعمدة"),
    ("charts", "M4 4v16h16 M8 16v-5 M12 16V7 M16 16v-7", "Chart", "مخطط"),
    ("picture-file", "M4 5h16v14H4z M4 16l5-5 4 4 3-3 4 4 M15 9h0.100", "Picture", "صورة"),
    ("sort-up", "M7 5v14 M4 16l3 3 3-3 M13 10l2.500-6 2.500 6 M14 8h3 M13 14h5l-5 6h5", "Sort A to Z", "ترتيب تصاعدي"),
    ("sort-down", "M7 5v14 M4 16l3 3 3-3 M13 4h5l-5 6h5 M13 20l2.500-6 2.500 6 M14 18h3", "Sort Z to A", "ترتيب تنازلي"),
    ("filter", "M4 5h16l-6 7v6l-4 2v-8z", "Filter", "تصفية"),
    ("show", "M4 4h16v11H4z M10 7l4 2.500-4 2.500z M12 15v3 M8 21l4-3 4 3", "Start the show", "بدء العرض"),
];

/// The tabs over a PDF: every tool that works on an open PDF is in one.
/// `pdf:ID` is a tool of the app; the others are the PDF editor's own.
#[rustfmt::skip]
const PDF: Everyday = &[
    ("Home", "Edit", &["edit-text", "add-text", "pdf:edit-scan"]),
    ("Home", "Clipboard", &["paste", "cut", "copy"]),
    ("Home", "Font", &["font", "size", "bold", "italic", "underline", "strike", "color"]),
    ("Home", "Paragraph", &["left", "center", "right", "justify", "ltr", "rtl", "spacing"]),
    ("Home", "Block", &["delete-text"]),
    ("Home", "Editing", &["find"]),
    ("Home", "File", &["save-copy"]),
    ("Insert", "Text", &["add-text"]),
    ("Insert", "Illustrations", &["add-picture"]),
    ("Insert", "Sign", &["pdf:sign"]),
    ("Insert", "Links", &["pdf:links", "pdf:bookmarks"]),
    ("Insert", "Pages", &["pdf:header", "pdf:page-numbers", "pdf:bates"]),
    ("Insert", "Paper", &["pdf:background", "pdf:watermark", "pdf:overlay"]),
    ("Comment", "List", &["note-list"]),
    ("Comment", "Text", &["note:highlight", "note:underline", "note:strike"]),
    ("Comment", "Write", &["note:note", "note:text", "stamp"]),
    ("Comment", "Draw", &["note:pen", "note:marker", "note:line", "note:arrow", "note:box", "note:ellipse"]),
    ("Comment", "Look", &["note-color", "note-fill", "note-thick", "note-cover", "note-size"]),
    ("Comment", "Comment", &["note-delete"]),
    ("Pages", "Order", &["pdf:organize", "pdf:rotate", "pdf:sort"]),
    ("Pages", "Files", &["pdf:merge", "pdf:split", "pdf:extract-pages", "pdf:remove-pages"]),
    ("Pages", "Size", &["pdf:crop", "pdf:page-size", "pdf:n-up"]),
    ("Form", "Fill", &["pdf:fill-form"]),
    ("Form", "Fields", &["pdf:form", "pdf:text-field", "pdf:check-box", "pdf:round-button", "pdf:dropdown", "pdf:sign-field"]),
    ("Form", "Finish", &["pdf:flatten"]),
    ("Protect", "Hide", &["pdf:redact"]),
    ("Protect", "Certificate", &["pdf:certificate", "pdf:signatures"]),
    ("Protect", "Lock", &["pdf:protect", "pdf:unlock"]),
    ("Protect", "Data", &["pdf:metadata", "pdf:remove-metadata"]),
    ("Convert", "Read", &["pdf:ocr", "pdf:ocr-area"]),
    ("Convert", "To", &["pdf:from-pdf", "pdf:pdf-to-images", "pdf:extract-images"]),
    ("Convert", "File", &["pdf:compress", "pdf:web-optimize", "pdf:repair"]),
    ("Convert", "Look", &["pdf:compare", "pdf:viewer-prefs"]),
    ("Picture", "File", &["pic-replace", "pic-save"]),
    ("Picture", "Crop", &["pic-crop", "pic-whole"]),
    ("Picture", "Turn", &["turn"]),
    ("Picture", "Look", &["cover"]),
    ("Picture", "Order", &["order"]),
    ("Picture", "Place", &["line-up"]),
    ("Picture", "Thing", &["double", "apart", "delete-thing"]),
    ("Shape", "Look", &["thing-fill", "thing-line", "thick", "cover"]),
    ("Shape", "Turn", &["turn"]),
    ("Shape", "Order", &["order"]),
    ("Shape", "Place", &["line-up"]),
    ("Shape", "Thing", &["double", "apart", "delete-thing"]),
];

/// The tabs that are there only while something is picked.
const PDF_PASSING: [&str; 2] = ["Picture", "Shape"];

/// The names of its tabs that the Office editors do not have.
const PDF_TABS: [(&str, &str); 9] = [
    ("Home", "الرئيسية"),
    ("Insert", "إدراج"),
    ("Comment", "التعليقات"),
    ("Pages", "الصفحات"),
    ("Form", "النماذج"),
    ("Protect", "الحماية"),
    ("Convert", "التحويل"),
    ("Picture", "الصورة"),
    ("Shape", "الشكل"),
];

/// The buttons of the PDF's tabs that draw one kind of field, or change them.
#[rustfmt::skip]
const PDF_KINDS: &[Own] = &[
    ("form", "M3 6h10v6H3z M12 11l8 4-3.500 1-1.500 3.500z", "Edit fields", "تعديل الحقول"),
    ("text-field", "M3 7h18v10H3z M7 10v4 M6 10h2 M6 14h2", "Text box", "مربع نص"),
    ("check-box", "M4 4h16v16H4z M8 12l3 3 5-6", "Check box", "مربع اختيار"),
    ("dropdown", "M3 7h18v10H3z M14 11l2 2 2-2", "Dropdown", "قائمة منسدلة"),
    ("round-button", "M12 4a8 8 0 1 0 0 16 8 8 0 1 0 0-16 M12 9.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 1 0 0-5", "Round button", "زر اختيار"),
    ("sign-field", "M3 6h18v12H3z M6 15h12 M7 12c1-3 2.500-3 2 0 1.500-2 2.500-2 2.500 0h2", "Signature field", "حقل توقيع"),
];

/// The own actions that open a menu, and show it with an arrow where their
/// name stands beside them.
const MENUS: [&str; 14] = [
    "stamp",
    "table",
    "charts",
    "sum",
    "slide",
    "theme",
    "background",
    "cover",
    "turn",
    "order",
    "line-up",
    "thing-fill",
    "thing-line",
    "thick",
];

/// The icons of the engines' tools that have a button.
#[rustfmt::skip]
const ICONS: &[(&[&str], &str)] = &[
    (&["edit.formatPainter", "format.painter"], "M5 4h12v5H5z M17 6h3v6h-9v3 M9 15h4v6H9z"),
    (&["pivot.insertSlicer"], "M5 3h14v18H5z M5 7.500h14 M8 11h8 M8 14.500h8 M8 18h8"),
    (&["pivot.insertTimeline"], "M3 6h18v12H3z M3 10h18 M8 14h7 M8 12.500v3 M15 12.500v3"),
    (&["query.fromFile"], "M4 6c0-1.700 3.600-3 8-3s8 1.300 8 3-3.600 3-8 3-8-1.300-8-3z M4 6v12c0 1.700 3.600 3 8 3 M20 6v5 M4 12c0 1.700 3.600 3 8 3 M18 14v7 M14.500 17.500h7"),
    (&["query.refresh", "data.refreshAll"], "M20 12a8 8 0 1 1-2.300-5.700 M20 3v5h-5"),
    (&["query.changeSource"], "M6 3h8l4 4v5 M14 3v4h4 M6 3v18h5 M14 17h7 M18 14l3 3-3 3"),
    (&["query.removeStep"], "M4 6h12 M4 11h8 M4 16h8 M15 14l6 6 M21 14l-6 6"),
    (&["query.headers"], "M4 4h16v16H4z M4 9h16 M4 14.500h16 M12 9v11 M8 6.500h8"),
    (&["query.type"], "M4 7V4h9v3 M8.500 4v10 M6.500 14h4 M14 12h6 M14 16h6 M14 20h6"),
    (&["query.replaceValues"], "M4 4h7v7H4z M13 13h7v7h-7z M15 4h2a3 3 0 0 1 3 3v3 M18 8l2 2 2-2 M9 20H7a3 3 0 0 1-3-3v-3 M2 16l2-2 2 2"),
    (&["query.splitColumn"], "M9 4H4v16h5 M15 4h5v16h-5 M12 3v3 M12 9v3 M12 15v3 M12 20v1"),
    (&["query.groupBy"], "M4 5h7 M4 10h7 M4 15h7 M4 20h7 M13 5h2v5h-2 M13 15h2v5h-2 M15 7.500h5 M15 17.500h5"),
    (&["query.removeColumns"], "M4 4h10v16H4z M9 4v16 M16 13l5 5 M21 13l-5 5"),
    (&["query.renameColumn"], "M4 4h16v5H4z M4 9v11h7 M12 9v5 M14 20l1-3 5-5 2 2-5 5z"),
    (&["query.filterRows"], "M4 5h16l-6 7v7l-4-2v-5z"),
    (&["query.sortRows"], "M7 4v16 M4 17l3 3 3-3 M13 6h8 M13 11h6 M13 16h4"),
    (&["query.removeDuplicates"], "M4 4h12v4H4z M4 11h12v4H4z M15 18l5 0 M4 18h7"),
    (&["slicer.clear"], "M4 5h16l-6 7v7l-4-2v-5z M16 15l5 5 M21 15l-5 5"),
    (&["timeline.period"], "M4 5h16v15H4z M4 9h16 M8 3v4 M16 3v4 M8 14.500h8"),
    (&["timeline.level"], "M4 7h16 M4 5v4 M20 5v4 M4 16h16 M4 14v4 M9.300 14v4 M14.700 14v4 M20 14v4"),
    (&["insert.coverPage"], "M6 3h12v18H6z M9 8h6 M9 11h6 M10.500 17h3"),
    (&["insert.shape"], "M4 4h9v9H4z M10 15a5 5 0 1 0 5-5"),
    (&["insert.chart", "chart.type", "chart.changeType"], "M4 4v16h16 M8 16v-5 M12 16V7 M16 16v-7"),
    (&["insert.header"], "M6 3h12v18H6z M6 8h12 M9 5.500h6"),
    (&["insert.footer"], "M6 3h12v18H6z M6 16h12 M9 18.500h6"),
    (&["insert.pageNumber", "insert.slideNumber"], "M6 3h12v18H6z M10 9h5 M10 13h5 M11.500 7l-1 8 M14.500 7l-1 8"),
    (&["insert.textBox"], "M4 4h16v16H4z M8 9V8h8v1 M12 8v8 M10.500 16h3"),
    (&["insert.equation"], "M3 13h3l3 6 4-15h8 M14 11l5 6 M19 11l-5 6"),
    (&["insert.symbol"], "M5 20h5v-3a6.500 6.500 0 1 1 4 0v3h5"),
    (&["draw.erase"], "M4 15L14 5l6 6-9 9H8z M9 10l6 6 M11 20h9"),
    (&["draw.lasso"], "M12 4c5 0 8 2.500 8 5.500s-3 5.500-8 5.500-8-2.500-8-5.500 3-5.500 8-5.500 M7 14c-2 1-2 4 0 4s2 2 1 3"),
    (&["design.theme", "design.colors"], "M12 3a9 9 0 1 0 0 18c2 0 2-1.500 1.500-2.500-0.800-1.500 0.300-2.500 1.500-2.500h2a4 4 0 0 0 4-4c0-5-4-9-9-9z M8 11h0.100 M12 7.500h0.100 M16 11h0.100"),
    (&["design.fonts"], "M4 19L10 5l6 14 M6 14.500h8 M17 19v-6 M20 19v-6 M17 16h3"),
    (&["design.watermark"], "M6 3h12v18H6z M9 15l6-6 M9 11l2-2 M13 15l2-2"),
    (&["design.pageColor"], "M6 3h12v18H6z M6 15l12-8 M6 19l12-8 M6 11l12-8"),
    (&["design.pageBorders"], "M4 3h16v18H4z M7 6h10v12H7z"),
    (&["layout.margins", "pageLayout.margins"], "M5 3h14v18H5z M8.500 3v18 M15.500 3v18 M5 7h14 M5 17h14"),
    (&["layout.orientation", "pageLayout.orientation"], "M4 3h9v12H4z M15 12h5v8H8v-3"),
    (&["layout.size", "pageLayout.size", "design.slideSize"], "M4 8h12v12H4z M4 4h12 M6 2.500L4 4l2 1.500 M14 2.500L16 4l-2 1.500 M20 8v12 M18.500 10L20 8l1.500 2 M18.500 18l1.500 2 1.500-2"),
    (&["layout.columns", "data.textToColumns"], "M4 5h6 M4 9h6 M4 13h6 M4 17h6 M14 5h6 M14 9h6 M14 13h6 M14 17h6"),
    (&["para.spacing"], "M11 6h9 M11 12h9 M11 18h9 M5 4v16 M3 6l2-2 2 2 M3 18l2 2 2-2"),
    (&["references.toc"], "M4 6h10 M4 10h10 M7 14h7 M7 18h7 M18 6h2 M18 10h2 M18 14h2 M18 18h2"),
    (&["references.updateToc", "pivot.refresh"], "M20 12a8 8 0 1 1-2.500-5.800 M20 3v4h-4"),
    (&["references.footnote"], "M4 5h12 M4 9h12 M4 15h6 M19 4v5 M17.500 5l1.500-1 M6 19h10"),
    (&["references.citation"], "M5 8h5v5H5z M10 13c0 3-2 4-4 4 M14 8h5v5h-5z M19 13c0 3-2 4-4 4"),
    (&["references.bibliography"], "M5 4h4v16H5z M9 4h4v16H9z M14 5l4-1 3 15-4 1z"),
    (&["references.caption"], "M4 4h16v11H4z M4 12l5-4 4 4 3-2 4 3 M7 19h10"),
    (&["mailings.start", "mailings.finish"], "M4 6h16v12H4z M4 7l8 6 8-6"),
    (&["mailings.recipients"], "M9 11a3.500 3.500 0 1 0 0-7 3.500 3.500 0 1 0 0 7 M3 20c0-4 2.500-6 6-6s6 2 6 6 M16 4.500a3.500 3.500 0 0 1 0 6 M18 14.500c2 0.800 3 2.700 3 5.500"),
    (&["mailings.insertField"], "M8 6l-5 6 5 6 M16 6l5 6-5 6 M10 12h4"),
    (&["mailings.preview", "view.readMode"], "M3 12c3-5 6-7 9-7s6 2 9 7c-3 5-6 7-9 7s-6-2-9-7 M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6"),
    (&["review.spelling"], "M3 13L7 4l4 9 M4.500 10h5 M10 17l3.500 3.500L21 11"),
    (&["review.wordCount"], "M4 5h16 M4 9h10 M5 14v6 M9 14v6 M4 16h6 M4 18.500h6 M14 14h4v3h-4v3h4"),
    (&["review.newComment", "comment.add"], "M4 5h16v11h-9l-4 4v-4H4z M12 8v5 M9.500 10.500h5"),
    (&["review.newNote"], "M5 4h14v10l-5 6H5z M14 20v-6h5 M8 8h8 M8 11h5"),
    (&["review.trackChanges"], "M5 3h9l5 5v4 M5 3v18h6 M8 9h5 M8 13h4 M13 20l1-4 5-5 3 3-5 5z"),
    (&["review.accept"], "M4 12l5 5L20 6"),
    (&["review.reject", "insert.closeHeader", "outline.close", "view.closeMaster"], "M6 6l12 12 M18 6L6 18"),
    (&["review.protectSheet"], "M6 11h12v9H6z M8.500 11V7.500a3.500 3.500 0 0 1 7 0V11"),
    (&["view.printLayout", "view.normal"], "M6 3h12v18H6z M9 8h6 M9 12h6 M9 16h6"),
    (&["view.pageLayout"], "M4 3h16v18H4z M7 7h10v10H7z M12 7v10 M7 12h10"),
    (&["view.pageBreakPreview"], "M4 4h16v16H4z M12 4v3 M12 9.500v3 M12 15v5 M4 12h3 M9.500 12h2 M15 12h5"),
    (&["view.outline"], "M4 6h16 M8 11h12 M12 16h8 M4 11h0.100 M8 16h0.100"),
    (&["view.gridlines", "view.headings", "view.guides"], "M4 4h16v16H4z M4 9.500h16 M4 14.500h16 M9.500 4v16 M14.500 4v16"),
    (&["view.slideMaster"], "M4 4h16v12H4z M7 8h10 M7 12h6 M8 20h8"),
    (&["table.insertRowBelow"], "M4 4h16v8H4z M12 4v8 M12 15v6 M9 18h6"),
    (&["table.insertColumnRight"], "M4 4h8v16H4z M4 12h8 M15 12h6 M18 9v6"),
    (&["table.deleteRow"], "M4 4h16v8H4z M12 4v8 M9.500 15.500l5 5 M14.500 15.500l-5 5"),
    (&["table.deleteColumn"], "M4 4h8v16H4z M4 12h8 M15.500 9.500l5 5 M20.500 9.500l-5 5"),
    (&["table.merge"], "M4 5h16v14H4z M7 12h4 M9.500 10l2 2-2 2 M17 12h-4 M14.500 10l-2 2 2 2"),
    (&["table.split"], "M4 5h16v14H4z M12 5v14 M10 12H6.500 M8 10l-2 2 2 2 M14 12h3.500 M16 10l2 2-2 2"),
    (&["table.style", "home.formatAsTable", "insert.pivotTable", "chart.selectData", "chart.data"], "M4 5h16v14H4z M4 10h16 M10 5v14"),
    (&["table.shading", "table.cellFill", "shape.fill"], "M10 4l8 8-7 7-7-7z M20 15c1.300 2 1.300 4 0 4s-1.300-2 0-4z"),
    (&["table.borders"], "M4 4h16v16H4z M4 12h16 M12 4v16"),
    (&["picture.crop"], "M7 2v15h15 M2 7h15v15"),
    (&["picture.corrections", "picture.adjust"], "M12 8a4 4 0 1 0 0 8 4 4 0 1 0 0-8 M12 2.500v2 M12 19.500v2 M2.500 12h2 M19.500 12h2 M5.500 5.500l1.300 1.300 M17.200 17.200l1.300 1.300 M18.500 5.500l-1.300 1.300 M6.800 17.200l-1.300 1.300"),
    (&["shape.outline"], "M4 20h16 M7 15l9-10 3 2.700-9 9-3.600 0.900z"),
    (&["insert.link"], "M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1 M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1"),
    (&["insert.checkbox"], "M4 4h16v16H4z M8 12l3 3 5-6"),
    (&["home.conditionalFormat"], "M4 4h16v16H4z M4 9h10 M4 14h6 M4 4v16"),
    (&["pageLayout.printArea"], "M7 9V4h10v5 M7 17H4V9h16v8h-3 M7 14h10v6H7z"),
    (&["pageLayout.scaleToFit", "picture.size"], "M4 9V4h5 M20 15v5h-5 M4 4l6 6 M20 20l-6-6"),
    (&["formulas.insertFunction", "formulas.showFormulas"], "M14 4c-3 0-3.500 2-4 5l-1.500 8c-0.500 2.500-1.500 3-3 3 M6 10h7 M14 12l5 6 M19 12l-5 6"),
    (&["formulas.nameManager"], "M4 5h9l7 7-7 7H4z M8 12h0.100"),
    (&["formulas.tracePrecedents"], "M4 6h0.100 M4 6l14 11 M18 12v5h-5"),
    (&["data.removeDuplicates"], "M4 4h9v7H4z M4 14h9v6H4z M16 14.500l5 5 M21 14.500l-5 5"),
    (&["data.validation"], "M4 5h16v6H4z M7 8h6 M6 17l3 3 6-6"),
    (&["data.fromTextCsv"], "M6 3h8l4 4v14H6z M14 3v4h4 M12 10v7 M9.500 14.500l2.500 2.500 2.500-2.500"),
    (&["macro.record"], "M12 5a7 7 0 1 0 0 14 7 7 0 1 0 0-14 M12 10a2 2 0 1 0 0 4 2 2 0 1 0 0-4"),
    (&["macro.run", "media.play"], "M7 4l12 8-12 8z"),
    (&["media.stop"], "M6 6h12v12H6z"),
    (&["insert.smartArt"], "M9 3h6v5H9z M3 16h6v5H3z M15 16h6v5h-6z M12 8v4 M6 16v-4h12v4"),
    (&["insert.icon"], "M12 3l2.700 5.700 6.300 0.800-4.600 4.300 1.200 6.200L12 17l-5.600 3 1.200-6.200L3 9.500l6.300-0.800z"),
    (&["insert.video"], "M3 6h12v12H3z M15 11l6-4v10l-6-4z"),
    (&["insert.audio"], "M4 9h4l5-4v14l-5-4H4z M16 9c1.500 2 1.500 4 0 6 M18.500 6.500c3 3.500 3 7.500 0 11"),
    (&["transition.set"], "M4 5h10v14H4z M10 12h10 M17 9l3 3-3 3"),
    (&["transition.timing", "animation.timing"], "M12 4a8 8 0 1 0 0 16 8 8 0 1 0 0-16 M12 8v4l3 2"),
    (&["transition.applyAll"], "M4 4h11v9H4z M7 16h11V7 M10 19h11v-9"),
    (&["animation.set", "animation.add"], "M14 5l2 4.500 4.500 0.500-3.500 3 1 4.500-4-2.300-4 2.300 1-4.500-3.500-3 4.500-0.500z M3 8h4 M2 12h3 M3 16h4"),
    (&["slide.hide"], "M4 5h16v14H4z M3 3l18 18"),
    (&["arrange.group"], "M3 3h4v4H3z M17 3h4v4h-4z M3 17h4v4H3z M17 17h4v4h-4z M7 5h10 M7 19h10 M5 7v10 M19 7v10"),
    (&["shape.effects"], "M8 8h12v12H8z M16 8V4H4v12h4"),
    (&["table.totalRow"], "M4 4h16v16H4z M4 15h16 M10 15v5 M15 15v5"),
    (&["chart.addElement", "pivot.addField"], "M4 4h16v16H4z M12 8v8 M8 12h8"),
    (&["chart.axisValue"], "M6 3v18h15 M4 6h4 M4 11h4 M4 16h4 M12 17V9 M17 17V6"),
    (&["chart.errorBars"], "M4 21h16 M8 5v11 M5.500 5h5 M5.500 16h5 M16 9v8 M13.500 9h5 M13.500 17h5"),
    (&["chart.solidType"], "M4 20V9l3-3h4v11l-3 3z M4 9h4v11 M8 9l3-3 M13 20v-7l3-3h4v7l-3 3z M13 13h4v7 M17 13l3-3"),
    (&["chart.rotation3D"], "M12 3l7 4v8l-7 4-7-4V7z M5 7l7 4 7-4 M12 11v8 M3 19c3 3 15 3 18 0"),
    (&["insert.model3d"], "M12 3l7 4v9l-7 4-7-4V7z M5 7l7 4 7-4 M12 11v9"),
    (&["model3d.view"], "M12 6l5 3v6l-5 3-5-3V9z M7 9l5 3 5-3 M12 12v6 M3 7V3h4 M17 3h4v4 M21 17v4h-4 M7 21H3v-4"),
    (&["model3d.left"], "M12 5l5 3v5l-5 3-5-3V8z M7 8l5 3 5-3 M20 16c-3 5-11 5-15 2 M8 21l-3-3 3.500-1.500"),
    (&["model3d.right"], "M12 5l5 3v5l-5 3-5-3V8z M7 8l5 3 5-3 M4 16c3 5 11 5 15 2 M16 21l3-3-3.500-1.500"),
    (&["model3d.up"], "M10 7l5 3v5l-5 3-5-3v-5z M5 10l5 3 5-3 M18 20c4-3 4-12 1-15 M16 8l3-3 2.500 3.500"),
    (&["model3d.down"], "M10 7l5 3v5l-5 3-5-3v-5z M5 10l5 3 5-3 M18 4c4 3 4 12 1 15 M16 16l3 3 2.500-3.500"),
    (&["model3d.rotate"], "M12 3v9 M12 12l8 5 M12 12l-8 5 M9.500 5.500L12 3l2.500 2.500 M17 18.500l3-1.500-0.500-3.500 M7 18.500L4 17l0.500-3.500"),
    (&["view.split"], "M4 4h16v16H4z M4 12h16 M7 8h10 M7 16h10"),
    (&["chart.secondPlot"], "M8 5a6.500 6.500 0 1 0 0 14a6.500 6.500 0 0 0 0-14z M8 12l6-3 M8 12l6 3 M18 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"),
    (&["chart.mapOptions"], "M3 6l6-2 6 2 6-2v14l-6 2-6-2-6 2z M9 4v14 M15 6v14"),
    (&["object.move"], "M12 3v18 M3 12h18 M9.500 5.500L12 3l2.500 2.500 M9.500 18.500L12 21l2.500-2.500 M5.500 9.500L3 12l2.500 2.500 M18.500 9.500L21 12l-2.500 2.500"),
    (&["object.delete"], "M4 7h16 M9 7V4h6v3 M6 7l1 13h10l1-13 M10 11v5 M14 11v5"),
    (&["show.setup"], "M4 4h16v11H4z M12 15v3 M8 21l4-3 4 3 M8 9.500h8"),
    (&["show.presenterView"], "M3 4h18v14H3z M6 7h7v5H6z M16 7h2 M16 10h2 M6 15h12 M9 21h6"),
    (&["insert.zoom"], "M3 4h18v14H3z M12 11h6v4.500h-6z M10.500 9.500L6 6.500 M6 9.500v-3h3.500 M9 21h6"),
    (&["file.video"], "M3 6h12v12H3z M15 10.500l6-3.500v10l-6-3.500"),
    (&["show.record"], "M12 5a7 7 0 1 0 0 14 7 7 0 1 0 0-14 M12 9.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 1 0 0-5"),
    (&["show.clearNarration"], "M9 6a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0z M6 11a6 6 0 0 0 12 0 M12 17v4 M4 4l16 16"),
    (&["show.rehearse"], "M12 6a7 7 0 1 0 0 14 7 7 0 1 0 0-14 M12 9.500V13l2.500 1.500 M9.500 3h5 M12 3v3"),
];

/// The tabs of these tools, in order.
pub(crate) fn tabs(tools: &[Tool]) -> Vec<&str> {
    let has = |tab: &str| tools.iter().any(|t| t.tab == tab);
    let mut all: Vec<&str> = TABS.into_iter().filter(|t| has(t)).collect();
    for tab in tools.iter().map(|t| t.tab.as_str()) {
        if !all.contains(&tab) && !PASSING.contains(&tab) {
            all.push(tab);
        }
    }
    // The passing ones come last, where they push nothing aside.
    all.extend(PASSING.into_iter().filter(|t| has(t)));
    all
}

/// The passing tabs that are of use now.
fn passing() -> Vec<&'static str> {
    with_state(|s| match (&s.word, &s.deck, &s.sheet) {
        (Some(st), ..) => st.word.passing_tabs(),
        (_, Some(st), _) => st.deck.passing_tabs(),
        (.., Some(st)) => st.book.passing_tabs(),
        _ => Vec::new(),
    })
}

fn everyday() -> Everyday {
    if word::is_open() {
        WORD
    } else if deck::is_open() {
        DECK
    } else if crate::pdf_edit::is_open() {
        PDF
    } else {
        SHEET
    }
}

/// The groups of a tab, in order.
fn groups<'a>(tools: &'a [Tool], everyday: Everyday, tab: &str) -> Vec<&'a str> {
    let mut all: Vec<&str> = everyday
        .iter()
        .filter(|e| e.0 == tab)
        .map(|e| e.1)
        .collect();
    for t in tools.iter().filter(|t| t.tab == tab) {
        if !all.contains(&t.group.as_str()) {
            all.push(&t.group);
        }
    }
    all
}

/// The tools of a group.
fn of_group<'a>(tools: &'a [Tool], tab: &str, group: &str) -> Vec<&'a Tool> {
    tools
        .iter()
        .filter(|t| t.tab == tab && t.group == group && !Book::is_debug_step(t.id))
        .collect()
}

fn said(english: &'static str, arabic: &'static str, lang: Language) -> &'static str {
    match lang {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// The icon of one of the editors' own actions.
pub fn icon(id: &str) -> &'static str {
    (OWN.iter().find(|o| o.0 == id)).map_or("", |o| o.1)
}

fn button(id: &str, words: bool, tools: &[Tool], lang: Language) -> Option<RibbonTool> {
    if let Some(tool) = id.strip_prefix("tool:") {
        let tool = tools.iter().find(|t| t.id == tool)?;
        let icon = ICONS.iter().find(|i| i.0.contains(&tool.id));
        return Some(RibbonTool {
            id: id.into(),
            icon: icon.map(|i| i.1).unwrap_or_default().into(),
            label: name(tool.label, lang).into(),
            words: words || icon.is_none(),
            ..RibbonTool::default()
        });
    }
    if let Some(tool) = id.strip_prefix("pdf:") {
        let (icon, label) = match PDF_KINDS.iter().find(|k| k.0 == tool) {
            Some((_, icon, english, arabic)) => (*icon, said(english, arabic, lang)),
            None => (
                hc_ui::tool_words::about(tool)?.icon,
                hc_ui::tools::TOOLS
                    .iter()
                    .find(|t| t.id == tool)?
                    .name(lang),
            ),
        };
        return Some(RibbonTool {
            id: id.into(),
            icon: icon.into(),
            label: label.into(),
            words,
            ..RibbonTool::default()
        });
    }
    let (_, icon, english, arabic) = OWN.iter().find(|o| o.0 == id)?;
    let letter = icon.chars().count() == 1;
    let value_w = match id {
        "style" | "format" => 110.0,
        "font" => 120.0,
        "size" => 56.0,
        _ => 0.0,
    };
    let words = words
        || matches!(
            id,
            "slide" | "edit-text" | "add-text" | "save-copy" | "note-list" | "stamp"
        );
    Some(RibbonTool {
        id: id.into(),
        icon: if letter { "" } else { icon }.into(),
        letter: if letter { icon } else { "" }.into(),
        label: said(english, arabic, lang).into(),
        words,
        menu: words && MENUS.contains(&id),
        value_w,
        ..RibbonTool::default()
    })
}

/// The row of a tab.
fn row(tools: &[Tool], everyday: Everyday, tab: &str, lang: Language) -> Vec<RibbonTool> {
    let mut row = Vec::new();
    // These have the most, and icons that people know.
    let words = tab != "Home" && tab != "Comment";
    for group in groups(tools, everyday, tab) {
        if !row.is_empty() {
            row.push(RibbonTool {
                line: true,
                ..RibbonTool::default()
            });
        }
        let named = everyday.iter().filter(|e| (e.0, e.1) == (tab, group));
        row.extend(
            named
                .flat_map(|e| e.2)
                .filter(|id| **id != "screenshot" || crate::capture::available())
                .filter_map(|id| button(id, words, tools, lang)),
        );
        if !of_group(tools, tab, group).is_empty() {
            row.push(RibbonTool {
                id: group.into(),
                label: name(group, lang).into(),
                words: true,
                menu: true,
                group: true,
                ..RibbonTool::default()
            });
        }
    }
    row
}

/// What the strip shows now, to change it only when that changes.
#[derive(Default, PartialEq)]
struct Shown {
    /// 1 Word, 2 presentation, 3 workbook, 4 PDF.
    kind: u8,
    lang: Option<Language>,
    tabs: Vec<String>,
    /// The open tab.
    tab: String,
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::default();
}

/// The open tab, by its English name.
pub fn tab() -> String {
    SHOWN.with_borrow(|s| s.tab.clone())
}

/// After any change to the open file or to what is selected.
pub fn refresh(ui: &AppWindow) {
    let tools = tools();
    let pdf = crate::pdf_edit::is_open();
    if tools.is_empty() && !pdf {
        return;
    }
    let kind = if word::is_open() {
        1
    } else if deck::is_open() {
        2
    } else if pdf {
        4
    } else {
        3
    };
    let now = passing();
    let there: Vec<String> = if pdf {
        let own = crate::pdf_edit::pick::tab();
        (PDF_TABS.iter().map(|t| t.0))
            .filter(|t| !PDF_PASSING.contains(t) || own == Some(*t))
            .map(str::to_string)
            .collect()
    } else {
        tabs(tools)
            .into_iter()
            .filter(|t| !PASSING.contains(t) || now.contains(t))
            .map(str::to_string)
            .collect()
    };
    let lang = language();
    let tab = SHOWN.with_borrow(|s| {
        if s.kind == kind && there.contains(&s.tab) {
            s.tab.clone()
        } else {
            "Home".to_string()
        }
    });
    show(
        ui,
        tools,
        Shown {
            kind,
            lang: Some(lang),
            tabs: there,
            tab,
        },
    );
}

/// Opens a tab by its English name, if it is there.
pub fn go(ui: &AppWindow, tab: &str) {
    let now = SHOWN.with_borrow(|s| Shown {
        kind: s.kind,
        lang: s.lang,
        tab: tab.to_string(),
        tabs: s.tabs.clone(),
    });
    if now.tabs.contains(&now.tab) {
        show(ui, tools(), now);
    }
}

fn show(ui: &AppWindow, tools: &[Tool], now: Shown) {
    let bridge = ui.global::<RibbonBridge>();
    let (new_tabs, new_row) = SHOWN.with_borrow(|s| {
        let other = s.kind != now.kind || s.lang != now.lang;
        (other || s.tabs != now.tabs, other || s.tab != now.tab)
    });
    if !new_tabs && !new_row {
        return;
    }
    let lang = now.lang.unwrap_or(Language::English);
    if new_tabs {
        let names: Vec<SharedString> = (now.tabs.iter())
            .map(
                |t| match PDF_TABS.iter().find(|p| now.kind == 4 && p.0 == t) {
                    Some((english, arabic)) => said(english, arabic, lang).into(),
                    None => name(t, lang).into(),
                },
            )
            .collect();
        bridge.set_tabs(ModelRc::new(VecModel::from(names)));
    }
    let at = now.tabs.iter().position(|t| *t == now.tab).unwrap_or(0);
    bridge.set_at(at as i32);
    if new_row {
        bridge.set_group("".into());
        let row = row(tools, everyday(), &now.tab, lang);
        bridge.set_row(ModelRc::new(VecModel::from(row)));
    }
    SHOWN.with_borrow_mut(|s| *s = now);
}

/// Forgets the open tab: another file starts at Home.
pub fn close(ui: &AppWindow) {
    ui.global::<RibbonBridge>().set_group("".into());
    SHOWN.with_borrow_mut(|s| {
        s.tab.clear();
        s.kind = 0;
    });
}

/// Shows a tab of Word, with or without the menu of a group, as with a file
/// open.
#[cfg(test)]
pub fn example(ui: &AppWindow, tab: &str, group: &str, lang: Language) {
    let tools = hc_office::word::Word::tools();
    let bridge = ui.global::<RibbonBridge>();
    let tabs = tabs(tools);
    bridge.set_at(tabs.iter().position(|t| *t == tab).unwrap() as i32);
    let names: Vec<SharedString> = tabs.iter().map(|t| name(t, lang).into()).collect();
    bridge.set_tabs(ModelRc::new(VecModel::from(names)));
    bridge.set_row(ModelRc::new(VecModel::from(row(tools, WORD, tab, lang))));
    let lines: Vec<ToolLine> = of_group(tools, tab, group)
        .into_iter()
        .map(|t| all_tools::line(t, lang, |_| false))
        .collect();
    bridge.set_lines(ModelRc::new(VecModel::from(lines)));
    bridge.set_group_x(ui.window().size().width as f32 - 60.0);
    bridge.set_group(group.into());
}

fn open_group(ui: &AppWindow, group: &str) {
    let bridge = ui.global::<RibbonBridge>();
    let lang = language();
    let lines: Vec<ToolLine> = of_group(tools(), &tab(), group)
        .into_iter()
        .map(|t| all_tools::line(t, lang, |id| off(id).is_some()))
        .collect();
    bridge.set_lines(ModelRc::new(VecModel::from(lines)));
    bridge.set_group(group.into());
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<RibbonBridge>();
    let w = ui.as_weak();
    bridge.on_show_tab(move |i| {
        let ui = w.unwrap();
        let tab = SHOWN.with_borrow(|s| s.tabs.get(i.max(0) as usize).cloned());
        let tab = tab.unwrap_or_default();
        let pdf = crate::pdf_edit::is_open();
        if pdf {
            crate::pdf_edit::notes::tab_pressed(&ui, &tab);
        }
        let now = SHOWN.with_borrow(|s| Shown {
            kind: s.kind,
            lang: s.lang,
            tab,
            tabs: s.tabs.clone(),
        });
        show(&ui, tools(), now);
        if pdf {
            crate::pdf_edit::refresh(&ui);
        }
    });
    let w = ui.as_weak();
    bridge.on_open_group(move |group| open_group(&w.unwrap(), &group));
    let w = ui.as_weak();
    bridge.on_press(move |id| {
        let ui = w.unwrap();
        ui.global::<RibbonBridge>().set_group("".into());
        all_tools::use_tool(&ui, id.strip_prefix("tool:").unwrap_or(&id));
    });
}

/// Shows a tab of a PDF, as with a file open.
#[cfg(test)]
pub fn pdf_example(ui: &AppWindow, tab: &str, lang: Language) {
    let bridge = ui.global::<RibbonBridge>();
    let names: Vec<SharedString> = PDF_TABS
        .iter()
        .map(|t| said(t.0, t.1, lang).into())
        .collect();
    bridge.set_at(PDF_TABS.iter().position(|t| t.0 == tab).unwrap() as i32);
    bridge.set_tabs(ModelRc::new(VecModel::from(names)));
    bridge.set_row(ModelRc::new(VecModel::from(row(&[], PDF, tab, lang))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_office::deck::Deck;
    use hc_office::word::Word;

    fn all() -> [(&'static [Tool], Everyday); 3] {
        [
            (Word::tools(), WORD),
            (Deck::tools(), DECK),
            (Book::tools(), SHEET),
        ]
    }

    #[test]
    fn every_tool_is_in_a_group_of_a_tab() {
        for (tools, _) in all() {
            let mut listed = 0;
            for tab in tabs(tools) {
                for group in groups(tools, &[], tab) {
                    listed += of_group(tools, tab, group).len();
                }
            }
            // Those that go on with a macro have buttons of their own.
            let own = tools.iter().filter(|t| Book::is_debug_step(t.id)).count();
            assert_eq!(listed + own, tools.len());
            assert_eq!(tabs(tools)[..2], ["Home", "Insert"]);
        }
    }

    #[test]
    fn every_pdf_tool_is_in_the_tabs() {
        for (tab, _, ids) in PDF {
            assert!(PDF_TABS.iter().any(|t| t.0 == *tab), "{tab}");
            for id in *ids {
                for lang in [Language::English, Language::Arabic] {
                    let b = button(id, true, &[], lang).unwrap_or_else(|| panic!("{id}"));
                    let shown = !b.icon.is_empty() || !b.letter.is_empty() || b.value_w > 0.0;
                    assert!(shown && !b.label.is_empty(), "{id}");
                }
                if let Some(tool) = id.strip_prefix("pdf:") {
                    let kind = tool == "form" || crate::pdf_edit::placed::makes_field(tool);
                    assert_eq!(kind, PDF_KINDS.iter().any(|k| k.0 == tool), "{tool}");
                }
            }
        }
        // Those that begin with other files are on Home; editing and
        // comments have a button for each thing they do.
        let elsewhere = [
            "read",
            "office",
            "to-pdf",
            "images-to-pdf",
            "edit",
            "annotate",
            "picture",
        ];
        for tool in hc_ui::tools::TOOLS.iter().filter(|t| t.available()) {
            let there = PDF.iter().any(|e| {
                e.2.iter()
                    .any(|id| id.strip_prefix("pdf:") == Some(tool.id))
            });
            assert!(there != elsewhere.contains(&tool.id), "{}", tool.id);
        }
    }

    #[test]
    fn the_buttons_are_there_and_in_their_group() {
        for (tools, everyday) in all() {
            for (tab, group, ids) in everyday {
                let here = of_group(tools, tab, group);
                assert!(!here.is_empty() || *tab == "Home", "{tab}, {group}");
                for id in *ids {
                    assert!(button(id, true, tools, Language::Arabic).is_some(), "{id}");
                    if let Some(tool) = id.strip_prefix("tool:") {
                        assert!(here.iter().any(|t| t.id == tool), "{tab}, {group}: {id}");
                        assert!(ICONS.iter().any(|i| i.0.contains(&tool)), "{id}: no icon");
                    }
                }
            }
        }
        for id in ICONS.iter().flat_map(|i| i.0) {
            let used = all()
                .iter()
                .flat_map(|a| a.1.iter())
                .flat_map(|e| e.2.iter())
                .any(|u| u.strip_prefix("tool:") == Some(id));
            assert!(used, "{id}: an icon without a button");
        }
    }
}
