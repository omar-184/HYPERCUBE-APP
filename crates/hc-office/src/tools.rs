//! Every tool of the Office engines, as data.
//!
//! The engines name each of their commands and describe in a line of text
//! what it can be told (`{"rows": n, "style"?: string}`). This module reads
//! those lines into [`Tool`]s, so that the app can show a button and a small
//! form for each, and `hc` can run it, without either listing a thousand
//! commands by hand. Tools that are not offered this way are named in
//! `left_out`, with the reason; a test keeps that list complete.

use serde_json::{Map, Value, json};

use crate::{OfficeError, Result};

/// What a tool can be told.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Yes or no.
    Switch,
    /// A number.
    Number,
    /// Which one in a row, counted from 1 (the engines count from 0).
    Place,
    /// One of these words.
    Choice(Vec<String>),
    /// A colour, `RRGGBB`.
    Color,
    /// Any text.
    Text,
    /// Lines of text.
    Lines,
    /// Several in a row, counted from 1: `1, 3-5`.
    Places,
    /// Rows of a table: a line each, tabs or commas between the cells.
    Rows,
    /// Files to read, a line each.
    Files,
    /// A file to read.
    File,
    /// A file whose contents go into the document.
    Picture,
}

/// One thing a tool asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// Its name in the engine.
    pub key: String,
    /// The name for people.
    pub label: String,
    /// What may be given.
    pub kind: Kind,
    /// The unit or range of a number, where the engine says: `pt`, `0 to 1`.
    pub hint: String,
    /// Whether the tool does nothing without it.
    pub needed: bool,
}

/// One tool.
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    /// The engine's name for it: `references.toc`.
    pub id: &'static str,
    /// The name for people: `Table of Contents`.
    pub label: &'static str,
    /// The toolbar tab it belongs to: `References`.
    pub tab: String,
    /// The group in that tab: `Table of Contents`.
    pub group: String,
    /// What it asks for; empty when a press is enough.
    pub asks: Vec<Ask>,
}

impl Tool {
    /// Whether every one of these words is in its names or its place.
    pub fn matches(&self, words: &str) -> bool {
        let all = format!("{} {} {} {}", self.id, self.label, self.tab, self.group).to_lowercase();
        words
            .to_lowercase()
            .split_whitespace()
            .all(|w| all.contains(w))
    }
}

/// A command as an engine lists it.
pub(crate) struct Raw {
    /// Its engine: `W` for Word, `D` for presentations.
    pub engine: char,
    pub id: &'static str,
    pub label: &'static str,
    pub place: String,
    pub params: &'static str,
}

/// Reads an engine's command into a tool.
pub(crate) fn tool(raw: Raw) -> Tool {
    let mut parts = raw.place.split(" › ").filter(|p| !p.is_empty());
    // Those the engine gives no place stand with their kind: `guide.add`.
    let tab = parts.next().map_or_else(
        || words(raw.id.split('.').next().unwrap_or_default()),
        str::to_string,
    );
    let group = parts.next().unwrap_or(&tab).to_string();
    let tab = match TABS.iter().find(|(from, _)| *from == tab) {
        Some((_, to)) => to.to_string(),
        None => tab,
    };
    let mut asks = asks(raw.params);
    for (id, key, spec) in FIXES {
        let (engine, id) = id.split_at(2);
        if id != raw.id || !engine.starts_with(raw.engine) {
            continue;
        }
        let at = asks.iter().position(|a| a.key == *key);
        let needed = spec.starts_with('!');
        match (kind_of("", spec.trim_start_matches('!')), at) {
            _ if *spec == "-" => asks.retain(|a| a.key != *key),
            (Some(kind), Some(at)) => {
                asks[at].kind = kind;
                asks[at].needed |= needed;
            }
            (Some(kind), None) => asks.push(Ask {
                key: key.to_string(),
                label: ask_name(key),
                kind,
                hint: hint(spec),
                needed,
            }),
            (None, _) => {}
        }
    }
    asks.sort_by_key(|a| !a.needed);
    Tool {
        id: raw.id,
        label: raw.label,
        asks,
        tab,
        group,
    }
}

/// Where the tools go that the engines keep in side panes and menus.
const TABS: [(&str, &str); 20] = [
    ("Animation", "Animations"),
    ("Animation Pane", "Animations"),
    ("Arrange", "Shape Format"),
    ("Comments", "Review"),
    ("Edit", "Home"),
    ("Editing", "Home"),
    ("Font", "Home"),
    ("Format", "Home"),
    ("Format Background", "Design"),
    ("Format Shape", "Shape Format"),
    ("Navigation", "Home"),
    ("Picture right-click menu", "Picture Format"),
    ("Quick Access Toolbar", "Home"),
    ("Section", "Home"),
    ("Selection Pane", "Shape Format"),
    ("Shape", "Shape Format"),
    ("Slide", "Home"),
    ("SmartArt Design", "Diagram Design"),
    ("Status Bar", "Review"),
    ("Tools", "Developer"),
];

/// Where the engines' lines say too little, or ask for a structure: the
/// engine and tool, the ask, and its kind in the same words (`!` before one
/// that is needed, `-` to leave it out). A name with a dot goes inside the
/// one before the dot.
const FIXES: &[(&str, &str, &str)] = &[
    (
        "D:insert.chart",
        "type",
        "column|stackedColumn|percentColumn|bar|stackedBar|percentBar|line|lineMarkers|stackedLine|area|stackedArea|pie|doughnut|scatter|bubble|radar|filledRadar|waterfall|funnel|histogram|pareto|treemap|sunburst|boxWhisker|stock|surface|combo",
    ),
    (
        "W:references.noteOptions",
        "pos",
        "pageBottom|beneathText|sectEnd|docEnd",
    ),
    ("W:smartArt.promote", "index", "place"),
    ("W:smartArt.demote", "index", "place"),
    ("W:smartArt.itemColor", "index", "place"),
    ("W:insert.chart", "data.rows", "rows"),
    ("W:chart.legend", "pos", "right|left|top|bottom|none"),
    ("W:mailings.recipients", "sheet", "text"),
    ("W:developer.chooseItem", "index", "place"),
    ("D:shape.action", "slide", "place"),
    ("D:shape.quickStyle", "index", "!place"),
    ("D:guide.add", "pos", "number"),
    ("D:design.variant", "index", "!place"),
    ("D:insert.chart", "rows", "rows"),
    ("W:para.bullets", "kind", "text"),
    ("W:references.caption", "label", "text"),
    ("W:select.text", "text", "text"),
    (
        "W:table.cellAlign",
        "value",
        "!topLeft|topCenter|topRight|centerLeft|center|centerRight|bottomLeft|bottomCenter|bottomRight",
    ),
    (
        "W:layout.size",
        "name",
        "Letter|Legal|Tabloid|Executive|A3|A4|A5",
    ),
    ("W:references.addText", "level", "!0|1|2|3|4|5|6|7|8|9"),
    (
        "W:text.typeCode",
        "ansi",
        "1252|1250|1251|1253|1254|1255|1256|1257|1258|874",
    ),
    (
        "W:format.highlight",
        "color",
        "yellow|brightGreen|turquoise|pink|blue|red|darkBlue|teal|green|violet|darkRed|darkYellow|gray50|gray25|black|none",
    ),
    ("W:format.font", "name", "text"),
    ("W:format.font", "eastAsia", "text"),
    ("W:para.borders", "sides", "-"),
    ("W:design.pageBorders", "sides", "-"),
    ("W:para.lineSpacing", "value", "number"),
    ("W:para.tabs", "set", "-"),
    ("W:para.tabs", "tabs", "-"),
    ("W:para.tabs", "clear", "-"),
    ("W:para.tabs", "set.pos", "number"),
    ("W:para.tabs", "set.align", "left|center|right|decimal|bar"),
    (
        "W:para.tabs",
        "set.leader",
        "none|dot|hyphen|underscore|middleDot",
    ),
    ("W:table.newStyle", "name", "!text"),
    (
        "W:table.newStyle",
        "part",
        "wholeTable|headerRow|lastRow|firstColumn|lastColumn|bandedRows|band2Horz|bandedColumns|band2Vert|nwCell|neCell|swCell|seCell",
    ),
    ("W:table.newStyle", "para", "-"),
    (
        "W:table.modifyStyle",
        "part",
        "!wholeTable|headerRow|lastRow|firstColumn|lastColumn|bandedRows|band2Horz|bandedColumns|band2Vert|nwCell|neCell|swCell|seCell",
    ),
    ("W:table.modifyStyle", "para", "-"),
    ("W:table.modifyStyle", "style", "text"),
    (
        "W:review.trackingOptions",
        "moveFromMark",
        "strikethrough|doubleStrikethrough|hidden|caret|hash|underline|doubleUnderline|bold|italic|colorOnly|none",
    ),
    (
        "W:review.trackingOptions",
        "moveToMark",
        "underline|doubleUnderline|bold|italic|strikethrough|colorOnly|none",
    ),
    (
        "W:mailings.envelopes",
        "size",
        "Envelope 10|Envelope 9|Envelope Monarch|Envelope DL|Envelope C4|Envelope C5|Envelope C6|Envelope B5",
    ),
    ("W:mailings.recipients", "path", "!file"),
    ("W:mailings.recipients", "csv", "-"),
    ("W:mailings.recipients", "fields", "-"),
    ("W:mailings.recipients", "data", "-"),
    ("W:mailings.filterRecipients", "rules", "-"),
    ("W:mailings.filterRecipients", "sort", "-"),
    ("W:mailings.filterRecipients", "rules.field", "text"),
    (
        "W:mailings.filterRecipients",
        "rules.op",
        "equal|notEqual|less|greater|lessOrEqual|greaterOrEqual|blank|notBlank|contains|notContains",
    ),
    ("W:mailings.filterRecipients", "rules.value", "text"),
    ("W:references.sources", "add", "-"),
    ("W:references.sources", "import", "file"),
    ("W:references.sources", "add.tag", "text"),
    (
        "W:references.sources",
        "add.kind",
        "article|book|bookSection|periodical|conference|report|website|film|other",
    ),
    ("W:references.sources", "add.author", "text"),
    ("W:references.sources", "add.title", "text"),
    ("W:references.sources", "add.year", "text"),
    ("W:references.sources", "add.journal", "text"),
    ("W:references.sources", "add.volume", "text"),
    ("W:references.sources", "add.issue", "text"),
    ("W:references.sources", "add.pages", "text"),
    ("W:references.sources", "add.doi", "text"),
    ("W:references.sources", "add.publisher", "text"),
    ("W:references.sources", "add.city", "text"),
    ("W:references.sources", "add.edition", "text"),
    ("W:references.sources", "add.editor", "text"),
    ("W:references.sources", "add.corporate", "text"),
    ("W:references.sources", "add.url", "text"),
    ("W:references.sources", "add.accessed", "text"),
    ("W:references.citation", "tag", "text"),
    ("W:references.citation", "source", "-"),
    (
        "W:references.noteOptions",
        "footnoteFormat",
        "decimal|lowerLetter|upperLetter|lowerRoman|upperRoman",
    ),
    (
        "W:references.noteOptions",
        "endnoteFormat",
        "decimal|lowerLetter|upperLetter|lowerRoman|upperRoman",
    ),
    (
        "W:references.noteOptions",
        "numFmt",
        "decimal|lowerLetter|upperLetter|lowerRoman|upperRoman",
    ),
    (
        "W:layout.pageNumberFormat",
        "format",
        "decimal|lowerLetter|upperLetter|lowerRoman|upperRoman",
    ),
    (
        "W:shape.effects",
        "shadow",
        "offsetBottomRight|offsetBottom|offsetBottomLeft|offsetRight|offsetCenter|offsetLeft|offsetTopRight|offsetTop|offsetTopLeft",
    ),
    ("W:shape.effects", "glow", "number"),
    (
        "W:format.textEffects",
        "shadow",
        "offsetBottomRight|offsetBottom|offsetBottomLeft|offsetRight|offsetCenter|offsetLeft|offsetTopRight|offsetTop|offsetTopLeft",
    ),
    ("W:format.textEffects", "glow", "number"),
    ("W:format.textEffects", "transform", "-"),
    (
        "W:shape.change",
        "kind",
        "!rectangle|roundedRectangle|ellipse|flowchartOr|triangle|rightTriangle|diamond|line|arrow|arrowLeft|arrowUp|arrowDown|star|heart|frame",
    ),
    (
        "W:insert.shape",
        "kind",
        "!rectangle|roundedRectangle|ellipse|flowchartOr|triangle|rightTriangle|diamond|line|arrow|arrowLeft|arrowUp|arrowDown|star|heart|frame|straightConnector|elbowConnector|curvedConnector",
    ),
    ("W:insert.smartArt", "items", "lines"),
    (
        "W:insert.smartArt",
        "colors",
        "colorful|accent1|accent2|accent3|accent4|accent5|accent6",
    ),
    ("W:smartArt.items", "items", "!lines"),
    (
        "W:insert.wordArt",
        "style",
        "solid|outlined|hollow|gradient|shadowed|glowing|reflected|sunset",
    ),
    (
        "W:insert.wordArt",
        "transform",
        "textArchUp|textArchDown|textCircle|textWave1|textSlantUp|textSlantDown|textInflate|textDeflate|textChevron|textChevronInverted|textTriangle|textTriangleInverted",
    ),
    (
        "W:wordArt.transform",
        "transform",
        "textArchUp|textArchDown|textCircle|textWave1|textSlantUp|textSlantDown|textInflate|textDeflate|textChevron|textChevronInverted|textTriangle|textTriangleInverted",
    ),
    ("W:format.language", "lang", "text"),
    ("W:review.language", "lang", "text"),
    ("W:review.language.preferred", "lang", "text"),
    ("W:review.compare", "path", "!file"),
    ("W:review.compare", "original", "file"),
    ("W:review.compare", "text", "-"),
    ("W:review.compare", "moves", "-"),
    ("W:review.compare", "comments", "-"),
    ("W:review.combine", "path", "!file"),
    ("W:review.combine", "original", "file"),
    ("W:review.combine", "text", "-"),
    ("W:review.combine", "moves", "-"),
    ("W:review.combine", "comments", "-"),
    ("W:styles.copyFrom", "styles", "!lines"),
    ("W:styles.rename", "name", "!text"),
    ("W:file.versions", "restore", "place"),
    ("W:developer.control", "control", "-"),
    ("W:developer.control", "at", "-"),
    ("W:developer.toggleCheckBox", "control", "-"),
    ("W:developer.toggleCheckBox", "at", "-"),
    ("W:developer.chooseItem", "control", "-"),
    ("W:developer.chooseItem", "at", "-"),
    ("W:developer.setDate", "control", "-"),
    ("W:developer.setDate", "at", "-"),
    ("W:developer.removeControl", "control", "-"),
    ("W:developer.removeControl", "at", "-"),
    ("W:developer.properties", "control", "-"),
    ("W:developer.properties", "at", "-"),
    ("W:insert.spreadsheet", "style", "-"),
    ("W:chart.editData", "data", "-"),
    ("W:chart.editData", "data.rows", "!rows"),
    ("W:shape.fill", "color", "color"),
    ("W:shape.fill", "gradient", "-"),
    ("W:shape.fill", "gradient.from", "color"),
    ("W:shape.fill", "gradient.to", "color"),
    (
        "W:shape.fill",
        "gradient.type",
        "linear|radial|rectangular|path",
    ),
    ("W:shape.fill", "gradient.angle", "number"),
    ("D:shape.fill", "gradient.from", "color"),
    ("D:shape.fill", "gradient.to", "color"),
    (
        "D:shape.fill",
        "gradient.kind",
        "linear|radial|rectangular|path",
    ),
    ("D:shape.fill", "gradient.angle", "number"),
    ("D:shape.fill", "tile", "-"),
    ("D:shape.fill", "offsetX", "-"),
    ("D:shape.fill", "offsetY", "-"),
    ("D:shape.fill", "scaleX", "-"),
    ("D:shape.fill", "scaleY", "-"),
    ("D:shape.fill", "align", "-"),
    ("D:shape.fill", "mirror", "-"),
    ("D:shape.fill", "rotateWithShape", "-"),
    ("D:shape.fill", "pictureProps.tile", "bool"),
    ("D:shape.fill", "pictureProps.scaleX", "number"),
    ("D:shape.fill", "pictureProps.scaleY", "number"),
    (
        "D:shape.fill",
        "pictureProps.align",
        "tl|t|tr|l|ctr|r|bl|b|br",
    ),
    ("D:shape.fill", "pictureProps.mirror", "none|x|y|xy"),
    ("D:design.background", "color", "color"),
    ("D:design.background", "gradient", "-"),
    ("D:design.background", "style", "1|2|3|4|5|6|7|8|9|10|11|12"),
    ("D:design.background", "gradient.from", "color"),
    ("D:design.background", "gradient.to", "color"),
    (
        "D:design.background",
        "gradient.kind",
        "linear|radial|rectangular|path",
    ),
    ("D:design.background", "gradient.angle", "number"),
    ("D:design.background", "copy", "-"),
    ("D:shape.effects", "shadow", "none|outer|inner|perspective"),
    ("D:shape.effects", "glow", "-"),
    (
        "D:shape.effects",
        "bevel",
        "none|circle|relaxedInset|cross|coolSlant|angle|softRound|convex|slope|divot|riblet|hardEdge|artDeco",
    ),
    ("D:shape.effects", "shadowProps.color", "color"),
    ("D:shape.effects", "shadowProps.blur", "number"),
    ("D:shape.effects", "shadowProps.dist", "number"),
    ("D:shape.effects", "shadowProps.dir", "number"),
    ("D:shape.effects", "glowProps.color", "color"),
    ("D:shape.effects", "glowProps.radius", "number"),
    ("D:shape.effects", "threeD.rotX", "number"),
    ("D:shape.effects", "threeD.rotY", "number"),
    ("D:shape.effects", "threeD.rotZ", "number"),
    ("D:shape.effects", "threeD.depth", "number"),
    (
        "D:shape.effects",
        "threeD.material",
        "warmMatte|matte|plastic|metal|dkEdge|softEdge|flat|legacyWireframe|powder|translucentPowder|clear|softmetal",
    ),
    (
        "D:shape.effects",
        "threeD.lighting",
        "threePt|balanced|soft|harsh|flood|contrasting|morning|sunrise|sunset|chilly|freezing|flat",
    ),
    ("D:insert.smartArt", "items", "lines"),
    (
        "D:insert.dateTime",
        "format",
        "datetime1|datetime2|datetime3|datetime4|datetime5|datetime6|datetime7|datetime8|datetime9|datetime10|datetime11|datetime12|datetime13",
    ),
    (
        "D:insert.dateTime",
        "language",
        "en-US|en-GB|fr-FR|ja-JP|sv-SE",
    ),
    ("D:insert.wordArt", "style", "number"),
    ("D:insert.hyperlink", "slide", "place"),
    ("D:font.replace", "from", "!text"),
    ("D:font.replace", "to", "!text"),
    ("D:format.languageAll", "lang", "text"),
    ("D:format.language", "lang", "text"),
    (
        "D:format.textWarp",
        "preset",
        "!none|textArchUp|textArchDown|textCircle|textWave1|textSlantUp|textSlantDown|textInflate|textDeflate|textChevron|textChevronInverted|textTriangle|textTriangleInverted",
    ),
    ("D:format.textWarp", "adj", "-"),
    ("D:format.tabs", "set", "-"),
    ("D:format.tabs", "add", "-"),
    ("D:format.tabs", "move", "-"),
    ("D:format.tabs", "add.pos", "number"),
    ("D:format.tabs", "add.align", "l|ctr|r|dec"),
    ("D:format.tabs", "remove", "number"),
    ("D:design.colors", "colors", "-"),
    ("D:design.colors", "opened", "-"),
    ("D:design.colors", "name", "!text"),
    ("D:design.fonts", "opened", "-"),
    ("D:design.theme", "name", "!text"),
    ("D:design.slideSize", "preset", "widescreen|standard"),
    ("D:text.replace", "at", "-"),
    ("D:media.posterFrame", "ms", "number"),
    (
        "D:chart.type",
        "type",
        "!column|stackedColumn|percentColumn|bar|stackedBar|percentBar|line|lineMarkers|stackedLine|area|stackedArea|pie|doughnut|scatter|bubble|radar|filledRadar|waterfall|funnel|histogram|pareto|treemap|sunburst|boxWhisker|stock|surface|combo",
    ),
    ("D:chart.data", "categories", "-"),
    ("D:chart.data", "levels", "-"),
    ("D:chart.data", "series", "-"),
    ("D:chart.data", "rows", "!rows"),
    ("D:smartArt.setNodes", "nodes", "-"),
    ("D:smartArt.setNodes", "index", "-"),
    ("D:smartArt.setNodes", "text", "-"),
    ("D:smartArt.setNodes", "lines", "!lines"),
    ("D:slide.reuse", "path", "!file"),
    ("D:slide.reuse", "data", "-"),
    ("D:slide.reuse", "slides", "places"),
    ("D:insert.zoom", "slides", "places"),
    ("D:insert.zoom", "sections", "places"),
    ("D:show.customShow", "slides", "places"),
    ("D:show.customShow", "name", "!text"),
    ("D:show.setup", "noNarration", "bool"),
    ("D:show.setup", "noAnimation", "bool"),
    ("D:show.setup", "useTimings", "bool"),
    ("D:show.setup", "showMediaControls", "bool"),
    ("D:show.setup", "custom", "text"),
    ("D:review.compare", "path", "!file"),
    ("D:review.compare", "name", "-"),
    ("D:review.compare", "data", "-"),
    ("D:insert.photoAlbum", "pictures", "files"),
    ("D:guide.add", "defaults", "-"),
];

/// Why a command is not among the tools a person is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Typing, moving, selecting, and what the app's own buttons do.
    OwnWay,
    /// Needs a place on the page: done with the mouse or a finger there.
    Pointer,
    /// For programs that drive the engine, or for its own window.
    Program,
    /// Uses a connection, which the app does not.
    Online,
    /// Needs a screen of its own that is not built yet.
    Later,
}

/// The commands kept out of the tools: an id, or the start of several with
/// a `*` at the end.
pub(crate) type LeftOut = &'static [(&'static str, Why)];

/// Whether, and why, a command is kept out.
pub(crate) fn why_out(id: &str, left_out: LeftOut) -> Option<Why> {
    left_out
        .iter()
        .find(|(name, _)| match name.strip_suffix('*') {
            Some(start) => id.starts_with(start),
            None => id == *name,
        })
        .map(|(_, why)| *why)
}

/// The tools among an engine's commands.
pub(crate) fn offered(all: impl Iterator<Item = Raw>, left_out: LeftOut) -> Vec<Tool> {
    all.filter(|raw| why_out(raw.id, left_out).is_none())
        .map(tool)
        .collect()
}

/// The tool with this name.
pub(crate) fn find<'a>(tools: &'a [Tool], id: &str) -> Result<&'a Tool> {
    tools
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| OfficeError(format!("{id}: there is no such tool")))
}

pub(crate) const WORD_LEFT_OUT: LeftOut = &[
    ("caret.*", Why::OwnWay),
    ("text.insert", Why::OwnWay),
    ("text.newParagraph", Why::OwnWay),
    ("text.lineBreak", Why::OwnWay),
    ("text.pageBreak", Why::OwnWay),
    ("text.tab", Why::OwnWay),
    ("text.backTab", Why::OwnWay),
    ("text.insertTab", Why::OwnWay),
    ("text.backspace", Why::OwnWay),
    ("text.delete*", Why::OwnWay),
    ("select.all", Why::OwnWay),
    ("select.word", Why::OwnWay),
    ("select.line", Why::OwnWay),
    ("edit.undo*", Why::OwnWay),
    ("edit.redo", Why::OwnWay),
    ("edit.cut", Why::OwnWay),
    ("edit.copy", Why::OwnWay),
    ("edit.paste", Why::OwnWay),
    ("edit.pasteText", Why::OwnWay),
    ("edit.find", Why::OwnWay),
    ("edit.findNext", Why::OwnWay),
    ("edit.findPrevious", Why::OwnWay),
    ("edit.findReplace", Why::OwnWay),
    ("edit.replace", Why::OwnWay),
    ("edit.goBack", Why::OwnWay),
    ("file.new", Why::OwnWay),
    ("file.open", Why::OwnWay),
    ("file.save", Why::OwnWay),
    ("file.saveAs", Why::OwnWay),
    ("file.close", Why::OwnWay),
    ("file.exportPdf", Why::OwnWay),
    ("file.print", Why::OwnWay),
    ("file.autosave", Why::OwnWay),
    ("file.share", Why::OwnWay),
    ("view.zoom*", Why::OwnWay),
    ("view.onePage", Why::OwnWay),
    ("view.multiplePages", Why::OwnWay),
    ("view.pageWidth", Why::OwnWay),
    ("view.fullScreen*", Why::OwnWay),
    ("view.darkMode", Why::OwnWay),
    ("view.interfaceTheme", Why::OwnWay),
    ("view.focus", Why::OwnWay),
    ("view.immersive", Why::OwnWay),
    ("view.state", Why::OwnWay),
    ("view.newWindow", Why::OwnWay),
    ("view.switchWindows", Why::OwnWay),
    ("view.split", Why::OwnWay),
    ("view.arrangeAll", Why::OwnWay),
    ("view.sideBySide", Why::OwnWay),
    ("view.syncScroll", Why::OwnWay),
    ("view.vertical", Why::OwnWay),
    ("view.sideToSide", Why::OwnWay),
    ("view.ruler", Why::OwnWay),
    ("view.navigationPane", Why::OwnWay),
    ("format.fontDialog", Why::OwnWay),
    ("para.dialog", Why::OwnWay),
    ("font.loadSystem", Why::OwnWay),
    ("select.range", Why::Pointer),
    ("select.dragUnit", Why::Pointer),
    ("select.column", Why::Pointer),
    ("select.collapse", Why::Pointer),
    ("select.addObject", Why::Pointer),
    ("select.objects", Why::Pointer),
    ("select.member", Why::Pointer),
    ("select.extend", Why::Pointer),
    ("table.draw", Why::Pointer),
    ("table.eraser", Why::Pointer),
    ("table.resizeDrag", Why::Pointer),
    ("table.selectAt", Why::Pointer),
    ("table.insertAt", Why::Pointer),
    ("table.moveDrag", Why::Pointer),
    ("table.fitColumn", Why::Pointer),
    ("table.borderPainter", Why::Pointer),
    ("draw.*", Why::Pointer),
    ("shape.connect", Why::Pointer),
    ("shape.link", Why::Pointer),
    ("arrange.copyTo", Why::Pointer),
    ("canvas.member", Why::Pointer),
    ("para.outlineLevel", Why::Pointer),
    ("document.*", Why::Program),
    ("format.state", Why::Program),
    ("list.get", Why::Program),
    ("styles.list", Why::Program),
    ("styles.pane", Why::Program),
    ("styles.inspect", Why::Program),
    ("styles.apply", Why::Program),
    ("tools.search", Why::Program),
    ("tools.customizeKeyboard", Why::Program),
    ("tools.customizeRibbon", Why::Program),
    ("outline.state", Why::Program),
    ("fields.selected", Why::Program),
    ("fields.setCode", Why::Program),
    ("equation.get", Why::Program),
    ("equation.gallery", Why::Program),
    ("equation.structureActions", Why::Program),
    ("link.targets", Why::Program),
    ("file.closeDocument", Why::Program),
    ("file.strictReport", Why::Program),
    ("file.options", Why::Program),
    ("file.privacy", Why::Program),
    ("file.printPdf", Why::Program),
    ("file.exportPng", Why::Program),
    ("file.recover", Why::Program),
    ("file.rename", Why::Program),
    ("file.listTemplates", Why::Program),
    ("tools.templates", Why::Program),
    ("font.list", Why::Program),
    ("format.set", Why::Program),
    ("format.setDefault", Why::Program),
    ("para.set", Why::Program),
    ("para.setDefault", Why::Program),
    ("layout.pageSetup", Why::Program),
    ("layout.section", Why::Program),
    ("layout.setDefault", Why::Program),
    ("styles.setDefault", Why::Program),
    ("design.setDefault", Why::Program),
    ("defaults.reset", Why::Program),
    ("readAloud.status", Why::Program),
    ("view.textSmoothing", Why::Program),
    ("view.formatShapePane", Why::Program),
    ("view.accessibilityPane", Why::Program),
    ("view.altTextPane", Why::Program),
    ("view.commentsPane", Why::Program),
    ("view.stylesPane", Why::Program),
    ("view.stylesPaneDock", Why::Program),
    ("styles.inspector", Why::Program),
    ("review.proofing", Why::Program),
    ("mailings.editRecipients", Why::Program),
    ("mailings.matchFields", Why::Program),
    ("smartArt.textPane", Why::Program),
    ("review.comments", Why::Program),
    ("references.researcher", Why::Program),
    ("references.notes", Why::Program),
    ("edit.clipboardPane", Why::Program),
    ("edit.clipboardItems", Why::Program),
    ("review.markup", Why::Program),
    ("review.editor", Why::Program),
    ("review.changes", Why::Program),
    ("arrange.selectionPane", Why::Program),
    ("insert.createHeader", Why::Program),
    ("insert.createFooter", Why::Program),
    ("review.issues", Why::Program),
    ("review.suggestions", Why::Program),
    ("proof.*", Why::Online),
    ("equation.edit", Why::Later),
    ("equation.exit", Why::Later),
    ("equation.type", Why::Later),
    ("equation.move", Why::Later),
    ("equation.backspace", Why::Later),
    ("equation.delete", Why::Later),
    ("equation.deleteSurrounding", Why::Later),
    ("equation.enter", Why::Later),
    ("equation.structure", Why::Later),
    ("edit.pasteNestedTable", Why::Later),
    ("edit.pasteMerge", Why::Later),
    ("edit.pasteSpecial", Why::Later),
    ("edit.pasteClipboardItem", Why::Later),
    ("edit.pasteAllClipboard", Why::Later),
    ("edit.deleteClipboardItem", Why::Later),
    ("edit.clearClipboard", Why::Later),
    ("edit.advancedFind", Why::Later),
    ("list.define", Why::Later),
    ("review.reply", Why::Later),
    ("review.editComment", Why::Later),
    ("review.resolveComment", Why::Later),
    ("file.encrypt", Why::Later),
    ("view.markdownSource*", Why::Later),
    ("wordArt.textOutline", Why::Later),
    ("view.read*", Why::Later),
    ("view.paperColor", Why::Later),
    ("view.hideWhiteSpace", Why::Later),
    ("view.gridlines", Why::Later),
    ("table.viewGridlines", Why::Later),
    ("caret.pastCitation", Why::Later),
];

pub(crate) const DECK_LEFT_OUT: LeftOut = &[
    ("file.new", Why::OwnWay),
    ("file.templates", Why::OwnWay),
    ("file.open", Why::OwnWay),
    ("file.save", Why::OwnWay),
    ("file.saveAs", Why::OwnWay),
    ("file.close", Why::OwnWay),
    ("file.export", Why::OwnWay),
    ("file.revert", Why::OwnWay),
    ("window.next", Why::OwnWay),
    ("edit.undo", Why::OwnWay),
    ("edit.redo", Why::OwnWay),
    ("edit.cut", Why::OwnWay),
    ("edit.copy", Why::OwnWay),
    ("edit.paste", Why::OwnWay),
    ("edit.pasteText", Why::OwnWay),
    ("edit.delete", Why::OwnWay),
    ("edit.selectAll", Why::OwnWay),
    ("edit.deselect", Why::OwnWay),
    ("edit.select", Why::OwnWay),
    ("slide.go", Why::OwnWay),
    ("slide.next", Why::OwnWay),
    ("slide.previous", Why::OwnWay),
    ("slide.first", Why::OwnWay),
    ("slide.last", Why::OwnWay),
    ("slide.notes", Why::OwnWay),
    ("text.edit", Why::OwnWay),
    ("text.exit", Why::OwnWay),
    ("text.insert", Why::OwnWay),
    ("text.delete*", Why::OwnWay),
    ("text.move", Why::OwnWay),
    ("text.select*", Why::OwnWay),
    ("text.set", Why::OwnWay),
    ("text.find", Why::OwnWay),
    ("show.fromStart", Why::OwnWay),
    ("show.fromCurrent", Why::OwnWay),
    ("format.fontDialog", Why::OwnWay),
    ("format.paragraphDialog", Why::OwnWay),
    ("insert.photoAlbumEdit", Why::OwnWay),
    ("slide.colorAt", Why::Pointer),
    ("slide.selectRange", Why::Pointer),
    ("slide.selectSlides", Why::Pointer),
    ("shape.connect", Why::Pointer),
    ("shape.freeform", Why::Pointer),
    ("shape.sites", Why::Pointer),
    ("shape.setBounds", Why::Pointer),
    ("shape.adjust", Why::Pointer),
    ("shape.points", Why::Pointer),
    ("shape.movePoint", Why::Pointer),
    ("shape.addPoint", Why::Pointer),
    ("shape.pointType", Why::Pointer),
    ("shape.moveHandle", Why::Pointer),
    ("shape.deletePoint", Why::Pointer),
    ("shape.deleteSegment", Why::Pointer),
    ("shape.segmentType", Why::Pointer),
    ("shape.openPath", Why::Pointer),
    ("shape.closePath", Why::Pointer),
    ("shape.editPoints", Why::Pointer),
    ("guide.set", Why::Pointer),
    ("table.selectCells", Why::Pointer),
    ("table.drawLine", Why::Pointer),
    ("table.eraseLine", Why::Pointer),
    ("selection.select", Why::Pointer),
    ("draw.inkToShape", Why::Pointer),
    ("arrange.reorder", Why::Pointer),
    ("file.list", Why::Program),
    ("file.adopt", Why::Program),
    ("file.openBytes", Why::Program),
    ("file.saveBytes", Why::Program),
    ("file.render", Why::Program),
    ("file.recovery.*", Why::Program),
    ("file.saveTemplate", Why::Program),
    ("font.add", Why::Program),
    ("font.rescan", Why::Program),
    ("text.compose", Why::Program),
    ("text.commit", Why::Program),
    ("text.get", Why::Program),
    ("format.state", Why::Program),
    ("format.ruler", Why::Program),
    ("design.themes", Why::Program),
    ("design.variants", Why::Program),
    ("transition.list", Why::Program),
    ("animation.list", Why::Program),
    ("animation.get", Why::Program),
    ("shape.presets", Why::Program),
    ("insert.icons", Why::Program),
    ("picture.styles", Why::Program),
    ("picture.recolors", Why::Program),
    ("slide.reuseList", Why::Program),
    ("slide.inspect", Why::Program),
    ("slide.actions", Why::Program),
    ("shape.inspect", Why::Program),
    ("document.inspect", Why::Program),
    ("commands.list", Why::Program),
    ("review.revisions", Why::Program),
    ("review.spellingChange", Why::Program),
    ("review.dictionary", Why::Program),
    ("comment.list", Why::Program),
    ("guide.list", Why::Program),
    ("guide.move", Why::Program),
    ("guide.delete", Why::Program),
    ("smartArt.nodes", Why::Program),
    ("design.ideas", Why::Program),
    ("design.applyIdea", Why::Program),
    ("media.info", Why::Program),
    ("media.seek", Why::Program),
    ("media.play", Why::Program),
    ("media.pause", Why::Program),
    ("media.toggle", Why::Program),
    ("media.stop", Why::Program),
    ("media.gifPlay", Why::Program),
    ("smartArt.picture", Why::Later),
    ("edit.pasteSpecial", Why::Later),
    ("table.merge", Why::Later),
];

/// Asks that say which one in a row, counted from 0 by the engines.
const PLACES: [&str; 11] = [
    "index", "row", "col", "column", "from", "to", "at", "after", "segment", "layout", "item",
];

/// Asks that are numbers though the engine's line does not say so.
const NUMBERS: [&str; 16] = [
    "x", "y", "w", "h", "dx", "dy", "deg", "by", "scale", "ms", "pt", "rows", "cols", "scaleW",
    "scaleH", "size",
];

/// Things a tool takes from what is selected when it is not told them.
const FROM_SELECTION: [&str; 19] = [
    "id",
    "ids",
    "index",
    "slide",
    "sheet",
    "range",
    "cell",
    "cells",
    "chart",
    "pivot",
    "table",
    "pos",
    "story",
    "replace",
    "slicer",
    "layoutIndex",
    "master",
    "data",
    "rect",
];

/// Reads the engine's description of what a command can be told.
pub(crate) fn asks(params: &str) -> Vec<Ask> {
    let mut out: Vec<Ask> = Vec::new();
    let forms = braces(params);
    for form in &forms {
        let fields: Vec<(&str, &str)> = split(form, ',').into_iter().filter_map(field_of).collect();
        for (i, (name, kind)) in fields.iter().enumerate() {
            let optional = name.ends_with('?') || forms.len() > 1;
            let key = name.trim_end_matches('?').trim_matches('"').to_string();
            if key.is_empty()
                || !key.chars().all(|c| c.is_ascii_alphanumeric())
                || out.iter().any(|a| a.key == key)
                || (optional && FROM_SELECTION.contains(&key.as_str()))
            {
                continue;
            }
            // `left?, top?: pt` says the kind once, for both.
            let kind = match kind.is_empty().then(|| plain(&key)) {
                None => kind_of(&key, kind),
                Some(Some(kind)) => Some(kind),
                Some(None) => fields[i..]
                    .iter()
                    .map(|f| f.1)
                    .find(|k| !k.is_empty())
                    .and_then(|k| kind_of(&key, k))
                    .filter(|k| matches!(k, Kind::Switch | Kind::Number | Kind::Color))
                    .or(Some(Kind::Text)),
            };
            if let Some(kind) = kind {
                out.push(Ask {
                    hint: hint(fields[i].1),
                    label: ask_name(&key),
                    key,
                    kind,
                    needed: !optional,
                });
            }
        }
    }
    out
}

/// What the engine must be told that the form cannot ask for.
pub(crate) fn beyond(params: &str) -> Vec<String> {
    let forms = braces(params);
    if forms.len() != 1 {
        return Vec::new();
    }
    let known = asks(params);
    split(&forms[0], ',')
        .into_iter()
        .filter_map(field_of)
        .map(|(name, _)| name.trim_matches('"').to_string())
        .filter(|n| !n.ends_with('?') && n.chars().all(|c| c.is_ascii_alphanumeric()))
        .filter(|n| !known.iter().any(|a| a.key == *n))
        .collect()
}

/// The insides of the outermost braces before any `→` (what comes back).
fn braces(text: &str) -> Vec<String> {
    let text = text.split('→').next().unwrap_or_default();
    let (mut depth, mut round, mut start) = (0, 0, 0);
    let mut out = Vec::new();
    for (i, c) in text.char_indices() {
        match c {
            '(' if depth == 0 => round += 1,
            ')' if depth == 0 => round -= 1,
            '{' if round <= 0 => {
                if depth == 0 {
                    start = i + 1;
                }
                depth += 1;
            }
            '}' if round <= 0 && depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    out.push(text[start..i].to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// The unit or range in an ask's description: `pt`, `0 to 1`.
fn hint(text: &str) -> String {
    let word = text.split([' ', '(', '|']).next().unwrap_or_default();
    match word {
        "pt" | "%" | "deg" | "ms" | "px" => return word.to_string(),
        _ => {}
    }
    text.split([' ', '(', ')', ','])
        .find_map(|w| {
            let (a, b) = w.split_once("..")?;
            (a.parse::<f64>().is_ok() && b.parse::<f64>().is_ok()).then(|| format!("{a} to {b}"))
        })
        .unwrap_or_default()
}

/// The kind of an ask the engine only names.
fn plain(key: &str) -> Option<Kind> {
    if key == "path" {
        return Some(Kind::File);
    }
    if PLACES.contains(&key) {
        return Some(Kind::Place);
    }
    if NUMBERS.contains(&key) {
        return Some(Kind::Number);
    }
    match key {
        "matchCase" | "wholeWords" | "rewind" | "noNarration" | "noAnimation" => Some(Kind::Switch),
        "color" => Some(Kind::Color),
        "lang" | "preset" | "text" | "with" | "name" | "title" | "effect" | "class" | "option"
        | "word" | "style" | "value" | "family" | "major" | "minor" | "url" | "subject"
        | "author" | "tooltip" => Some(Kind::Text),
        _ => None,
    }
}

/// Splits at `by` where no bracket or quote is open.
fn split(text: &str, by: char) -> Vec<&str> {
    let (mut depth, mut quoted, mut start) = (0i32, false, 0);
    let mut out = Vec::new();
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            c if c == by && depth == 0 => {
                out.push(text[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(text[start..].trim());
    out
}

/// A field's name (with its `?`) and its description.
fn field_of(field: &str) -> Option<(&str, &str)> {
    let field = split(field, '|').first().copied().map_or(field, |first| {
        // `rows?: "2:5" | cols?: "B:C"` is two fields; the first is enough.
        if first.contains(':') { field } else { first }
    });
    match split(field, ':').first() {
        Some(name) if name.len() < field.len() => {
            Some((name.trim(), field[name.len() + 1..].trim()))
        }
        _ => Some((field.trim(), "")),
    }
}

fn kind_of(key: &str, text: &str) -> Option<Kind> {
    // Notes in round brackets say more, but are not the kind.
    let mut bare = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth == 0 => bare.push(c),
            _ => {}
        }
    }
    let bare = bare.split(" = ").next().unwrap_or_default().trim();
    let lower = key.to_lowercase();
    match bare {
        "file" => return Some(Kind::File),
        "files" => return Some(Kind::Files),
        "lines" => return Some(Kind::Lines),
        "rows" => return Some(Kind::Rows),
        "places" => return Some(Kind::Places),
        "place" => return Some(Kind::Place),
        "color" => return Some(Kind::Color),
        _ => {}
    }
    if key == "path" {
        return Some(Kind::File);
    }
    if key == "picture" {
        return Some(Kind::Picture);
    }
    if bare.starts_with("bool")
        || matches!(bare, "true" | "false")
        || matches!(
            key,
            "on" | "none" | "autoplay" | "loop" | "rewind" | "acrossSlides" | "hide" | "fullScreen"
        )
    {
        return Some(Kind::Switch);
    }
    if PLACES.contains(&key) && (bare.is_empty() || bare.contains("index") || bare == "n") {
        return Some(Kind::Place);
    }
    if (bare.is_empty() || bare == "deg") && NUMBERS.contains(&key) {
        return Some(Kind::Number);
    }
    if bare.contains("RRGGBB") || bare.starts_with("hex") || lower.ends_with("color") {
        return Some(Kind::Color);
    }
    if bare.contains("Props") || matches!(bare, "Part" | "Source") {
        return None;
    }
    if bare.contains("base64") || bare.starts_with('{') || bare.contains("Pos") {
        return None;
    }
    if let Some(items) = bare.strip_prefix('[') {
        return items
            .trim_start()
            .starts_with("string")
            .then_some(Kind::Lines);
    }
    let mut words: Vec<String> = Vec::new();
    for w in bare.split('|') {
        let w = w.trim().trim_matches('"').trim();
        if w == "1-9" && bare.contains('|') {
            words.extend((1..=9).map(|n| n.to_string()));
        } else if !w.is_empty() && !matches!(w, "…" | "null") && !words.iter().any(|x| x == w) {
            words.push(w.to_string());
        }
    }
    let word = |w: &String| {
        w.chars().any(|c| c.is_ascii_alphanumeric())
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || " .-%/()'".contains(c))
            && !matches!(w.as_str(), "string" | "number" | "pt" | "n")
    };
    if words.len() > 1 && words.iter().all(word) {
        // `fade|fly|…`: the engine has more; `choices` lists them.
        return Some(if bare.contains('…') {
            Kind::Text
        } else {
            Kind::Choice(words)
        });
    }
    let first = words.first().map(String::as_str).unwrap_or_default();
    if first.starts_with("string") || first.starts_with("text") {
        return Some(Kind::Text);
    }
    let number = [
        "number",
        "pt",
        "n",
        "px",
        "ms",
        "deg",
        "percent",
        "int",
        "non-negative",
        "%",
        "fraction",
        "a",
    ]
    .iter()
    .any(|n| first == *n || first.starts_with(&format!("{n} ")))
        || first.starts_with(|c: char| c.is_ascii_digit() || c == '-');
    if number {
        return Some(Kind::Number);
    }
    Some(Kind::Text)
}

/// `spaceBefore` as `Space before`.
fn words(key: &str) -> String {
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Names for asks whose engine name says too little.
const ASKED: &[(&str, &str)] = &[
    ("pos", "Position"),
    ("scope", "Where"),
    ("gradient.from", "Gradient from"),
    ("gradient.to", "Gradient to"),
    ("gradient.type", "Gradient kind"),
    ("gradient.kind", "Gradient kind"),
    ("gradient.angle", "Gradient angle"),
    ("shadowProps.color", "Shadow color"),
    ("shadowProps.blur", "Shadow blur"),
    ("shadowProps.dist", "Shadow distance"),
    ("shadowProps.dir", "Shadow direction"),
    ("glowProps.color", "Glow color"),
    ("glowProps.radius", "Glow size"),
    ("threeD.rotX", "Turn up or down"),
    ("threeD.rotY", "Turn left or right"),
    ("threeD.rotZ", "Spin"),
    ("threeD.depth", "Depth"),
    ("threeD.material", "Surface"),
    ("threeD.lighting", "Light"),
    ("data.rows", "Data"),
    ("doi", "DOI"),
    ("corporate", "Organization as author"),
    ("import", "Bibliography file"),
    ("rules.op", "Condition"),
    ("noNarration", "Without narration"),
    ("noAnimation", "Without animation"),
    ("alt", "Description"),
    ("cols", "Columns"),
    ("col", "Column"),
    ("w", "Width"),
    ("h", "Height"),
    ("x", "Across"),
    ("y", "Down"),
    ("dx", "Move across"),
    ("dy", "Move down"),
    ("deg", "Degrees"),
    ("rot", "Degrees"),
    ("rotate", "Degrees"),
    ("ms", "Milliseconds"),
    ("pt", "Points"),
    ("jc", "Alignment"),
    ("valign", "Vertical alignment"),
    ("vAlign", "Vertical alignment"),
    ("char", "Character"),
    ("instr", "Field code"),
    ("adj", "Bend"),
    ("op", "How to merge"),
    ("ansi", "Windows code"),
    ("oem", "DOS code page"),
    ("ruby", "Reading"),
    ("kinsoku", "Asian line breaking"),
    ("overflowPunct", "Hang punctuation"),
    ("topLinePunct", "Compress punctuation at line start"),
    ("autoSpaceDE", "Space Asian and Latin text"),
    ("autoSpaceDN", "Space Asian text and numbers"),
    ("eastAsia", "Asian font"),
    ("complexScript", "Arabic font"),
    ("maxDeltaPt", "Shrink at most (points)"),
    ("stepPt", "Step (points)"),
    ("widthPct", "Width in percent"),
    ("rowHeightRule", "Row height kind"),
    ("rtl", "Right to left"),
    ("numFmt", "Number format"),
    ("numStart", "Start at"),
    ("numRestart", "Start again"),
    ("tcFields", "TC fields"),
    ("csv", "List as text"),
    ("lang", "Language"),
    ("url", "Address"),
    ("ppi", "Dots per inch"),
    ("scaleW", "Width in percent"),
    ("scaleH", "Height in percent"),
    ("softEdge", "Soft edges"),
    ("dir", "Direction"),
    ("flipH", "Flip horizontally"),
    ("flipV", "Flip vertically"),
    ("query", "Search"),
    ("latex", "LaTeX"),
    ("linear", "Typed form"),
    ("capsLock", "Fix Caps Lock"),
    ("wrap", "Wrap text"),
    ("mark", "Mark"),
    ("by", "By"),
    ("at", "Place"),
    ("class", "Kind of effect"),
    ("countBy", "Count by"),
    ("pageBy", "Pages at a time"),
    ("rows", "Rows"),
    ("descending", "From the end"),
    ("major", "Heading font"),
    ("minor", "Body font"),
    ("closed", "Close the path"),
    ("path", "File"),
    ("eachSect", "Each section"),
];

/// Names for choices whose engine name says too little.
const CHOICES: &[(&str, &str)] = &[
    ("en-US", "English (US)"),
    ("sectEnd", "Section end"),
    ("docEnd", "Document end"),
    ("en-GB", "English (UK)"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("fr-FR", "French"),
    ("ja-JP", "Japanese"),
    ("sv-SE", "Swedish"),
    ("flowchartOr", "Circle with a cross"),
    ("nwCell", "Top left cell"),
    ("neCell", "Top right cell"),
    ("swCell", "Bottom left cell"),
    ("seCell", "Bottom right cell"),
    ("band2Horz", "Every second row"),
    ("band2Vert", "Every second column"),
    ("threePt", "Three points"),
    ("dkEdge", "Dark edge"),
    ("softmetal", "Soft metal"),
    ("dec", "Decimal point"),
    ("sng", "Single"),
    ("dbl", "Double"),
    ("heavy", "Thick"),
    ("sm", "Small"),
    ("med", "Medium"),
    ("lg", "Large"),
    ("lgDash", "Long dashes"),
    ("lgDashDot", "Long dashes and dots"),
    ("lgDashDotDot", "Long dashes and two dots"),
    ("dashDot", "Dashes and dots"),
    ("dotDash", "Dashes and dots"),
    ("dotDotDash", "Dashes and two dots"),
    ("sysDash", "Short dashes"),
    ("sysDot", "Short dots"),
    ("sysDashDot", "Short dashes and dots"),
    ("sysDashDotDot", "Short dashes and two dots"),
    ("dash", "Dashes"),
    ("dashed", "Dashes"),
    ("dot", "Dots"),
    ("dotted", "Dots"),
    ("rnd", "Round"),
    ("sq", "Square"),
    ("flat", "Flat"),
    ("horz", "Horizontal"),
    ("vert", "Turned right"),
    ("vert270", "Turned left"),
    ("rotate90", "Turned right"),
    ("rotate270", "Turned left"),
    ("wordArtVert", "Stacked"),
    ("t", "Top"),
    ("ctr", "Middle"),
    ("b", "Bottom"),
    ("l", "Left"),
    ("r", "Right"),
    ("tl", "Top left"),
    ("tr", "Top right"),
    ("bl", "Bottom left"),
    ("br", "Bottom right"),
    ("x", "Across"),
    ("y", "Down"),
    ("xy", "Both ways"),
    ("rect", "Rectangle"),
    ("roundRect", "Rounded rectangle"),
    ("star5", "Star"),
    ("hBulletList", "Horizontal bullet list"),
    ("pictureHList", "Horizontal picture list"),
    ("eachSect", "Each section"),
    ("textArchUp", "Arch up"),
    ("textArchDown", "Arch down"),
    ("textCircle", "Circle"),
    ("textWave1", "Wave"),
    ("textSlantUp", "Slant up"),
    ("textSlantDown", "Slant down"),
    ("textInflate", "Inflate"),
    ("textDeflate", "Deflate"),
    ("textChevron", "Chevron"),
    ("textChevronInverted", "Chevron, upside down"),
    ("textTriangle", "Triangle"),
    ("textTriangleInverted", "Triangle, upside down"),
    ("arabic", "1, 2, 3"),
    ("ARABIC", "1, 2, 3"),
    ("decimal", "1, 2, 3"),
    ("hindi", "١، ٢، ٣"),
    ("alphabetic", "a, b, c"),
    ("ALPHABETIC", "A, B, C"),
    ("lowerLetter", "a, b, c"),
    ("upperLetter", "A, B, C"),
    ("lowerLetterDot", "a. b. c."),
    ("roman", "i, ii, iii"),
    ("ROMAN", "I, II, III"),
    ("lowerRoman", "i, ii, iii"),
    ("upperRoman", "I, II, III"),
    ("arabicPeriod", "1."),
    ("arabicParenR", "1)"),
    ("romanUcPeriod", "I."),
    ("romanLcPeriod", "i."),
    ("alphaUcPeriod", "A."),
    ("alphaLcParenR", "a)"),
    ("alphaLcPeriod", "a."),
    ("trig1", "Trigonometry 1"),
    ("trig2", "Trigonometry 2"),
    ("insideH", "Inside, across"),
    ("insideV", "Inside, down"),
    ("diagDown", "Diagonal down"),
    ("diagUp", "Diagonal up"),
    ("artisticBlur", "Blur"),
    ("artisticPencilGrayscale", "Pencil grayscale"),
    ("artisticLineDrawing", "Line drawing"),
    ("artisticFilmGrain", "Film grain"),
    ("artisticCutout", "Cutout"),
    ("artisticGlowEdges", "Glow edges"),
    ("artisticPhotocopy", "Photocopy"),
    ("swap", "Swap both"),
    ("none", "None"),
    ("asOne", "All at once"),
    ("byParagraph", "By paragraph"),
    ("byWord", "By word"),
    ("byLetter", "By letter"),
    ("justifyLow", "Justify low"),
    ("linesAndChars", "Lines and characters"),
    ("snapToChars", "Snap to characters"),
    ("range23", "Accents 2 to 3"),
    ("range34", "Accents 3 to 4"),
    ("range45", "Accents 4 to 5"),
    ("range56", "Accents 5 to 6"),
];

/// The name of an ask, for people.
fn ask_name(key: &str) -> String {
    match key.rsplit_once('.') {
        Some((_, last)) if !ASKED.iter().any(|(from, _)| *from == key) => named(last, ASKED),
        _ => named(key, ASKED),
    }
}

/// The name of a [`Kind::Choice`], for people.
pub fn choice_name(choice: &str) -> String {
    named(choice, CHOICES)
}

fn named(word: &str, names: &[(&str, &str)]) -> String {
    match names.iter().find(|(from, _)| *from == word) {
        Some((_, to)) => to.to_string(),
        // Codes and names stay: `A4`, `ISO 690`, `letter-3x10`.
        None if word.contains(' ')
            || word.contains(|c: char| c.is_ascii_digit())
            || word.chars().all(|c| !c.is_lowercase()) =>
        {
            word.replace("accent", "Accent ")
        }
        None => words(&word.replace('-', " ")),
    }
}

/// Turns what a person gave into what the engine reads. Empty answers are
/// left out, so that the engine uses its own.
pub(crate) fn params(tool: &Tool, given: &[(String, String)]) -> Result<Value> {
    let mut map = Map::new();
    for (key, value) in given {
        let ask = tool
            .asks
            .iter()
            .find(|a| a.key == *key)
            .ok_or_else(|| OfficeError(format!("{}: there is no {key} to give", tool.id)))?;
        if value.is_empty() {
            continue;
        }
        let bad = |what: &str| OfficeError(format!("{}: {key} must be {what}", tool.id));
        let read = match &ask.kind {
            Kind::Switch => match value.as_str() {
                "yes" | "true" | "on" => json!(true),
                "no" | "false" | "off" => json!(false),
                _ => return Err(bad("yes or no")),
            },
            Kind::Number => {
                let n: f64 = value.parse().map_err(|_| bad("a number"))?;
                if !n.is_finite() {
                    return Err(bad("a number"));
                }
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    json!(n as i64)
                } else {
                    json!(n)
                }
            }
            Kind::Place => {
                let n: u32 = value.parse().map_err(|_| bad("a whole number"))?;
                json!(n.checked_sub(1).ok_or_else(|| bad("1 or more"))?)
            }
            Kind::Choice(words) => {
                if !words.contains(value) {
                    return Err(bad(&format!("one of {}", words.join(", "))));
                }
                match (value.parse::<i64>(), value.parse::<f64>()) {
                    (Ok(n), _) => json!(n),
                    (_, Ok(n)) if n.is_finite() => json!(n),
                    _ => json!(value),
                }
            }
            Kind::Color | Kind::Text => json!(value),
            Kind::Lines => json!(value.lines().collect::<Vec<_>>()),
            Kind::Places => json!(places(value).ok_or_else(|| bad("numbers, such as 1, 3-5"))?),
            Kind::Rows => table(value).ok_or_else(|| {
                bad("rows with a name and numbers, under a first row of column names")
            })?,
            Kind::Files => {
                let files: Vec<&str> = value.lines().filter(|l| !l.is_empty()).collect();
                if let Some(gone) = files.iter().find(|f| !std::path::Path::new(f).is_file()) {
                    return Err(OfficeError(format!("{gone}: there is no such file")));
                }
                json!(files.iter().map(|f| json!({"path": f})).collect::<Vec<_>>())
            }
            Kind::File => {
                if !std::path::Path::new(value).is_file() {
                    return Err(OfficeError(format!("{value}: there is no such file")));
                }
                json!(value)
            }
            Kind::Picture => {
                let data =
                    std::fs::read(value).map_err(|e| OfficeError(format!("{value}: {e}")))?;
                json!(crate::word::base64(&data))
            }
        };
        match (key.split_once('.'), read) {
            // The columns and names of a chart's table are two answers.
            (inside, Value::Object(table)) if ask.kind == Kind::Rows => match inside {
                Some((outer, _)) => {
                    map.insert(outer.into(), Value::Object(table));
                }
                None => map.extend(table),
            },
            (Some((outer, inner)), read) => {
                map.entry(outer).or_insert_with(|| json!({}))[inner] = read;
            }
            (None, read) => {
                map.insert(key.clone(), read);
            }
        }
    }
    if let Some(ask) = tool
        .asks
        .iter()
        .find(|a| a.needed && !given.iter().any(|(k, v)| *k == a.key && !v.is_empty()))
    {
        return Err(OfficeError(format!("{}: give {}", tool.id, ask.key)));
    }
    assemble(tool.id, &mut map);
    Ok(Value::Object(map))
}

/// Puts parts given one by one into the shapes the engines read.
fn assemble(id: &str, map: &mut Map<String, Value>) {
    // These take a list; the form gives one.
    for (tool, key) in [("para.tabs", "set"), ("mailings.filterRecipients", "rules")] {
        if tool == id
            && let Some(one) = map.remove(key)
        {
            map.insert(key.into(), json!([one]));
        }
    }
    // A gradient goes from one colour to another.
    if let Some(Value::Object(gradient)) = map.get_mut("gradient") {
        let from = gradient.remove("from").unwrap_or(json!("FFFFFF"));
        let to = gradient.remove("to").unwrap_or(json!("0070C0"));
        let stops = if gradient.contains_key("type") {
            json!([{"pos": 0, "color": from}, {"pos": 100, "color": to}])
        } else {
            json!([[0, from], [1, to]])
        };
        gradient.insert("stops".into(), stops);
    }
}

/// `1, 3-5` as places counted from 0.
fn places(text: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for part in text.split([',', '،', ' ']).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
        if a == 0 || b < a || b - a > 5000 {
            return None;
        }
        out.extend(a - 1..b);
    }
    (!out.is_empty()).then_some(out)
}

/// A chart's table: the first row names the series, the first column the
/// categories.
fn table(text: &str) -> Option<Value> {
    let rows: Vec<Vec<&str>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let by = if l.contains('\t') { '\t' } else { ',' };
            l.split(by).map(str::trim).collect()
        })
        .collect();
    let (head, body) = rows.split_first()?;
    if head.len() < 2 || body.is_empty() {
        return None;
    }
    let mut series = Vec::new();
    for (i, name) in head.iter().enumerate().skip(1) {
        let mut values = Vec::new();
        for row in body {
            values.push(match row.get(i) {
                None | Some(&"") => Value::Null,
                Some(v) => json!(v.parse::<f64>().ok().filter(|n| n.is_finite())?),
            });
        }
        series.push(json!({"name": name, "values": values}));
    }
    let names: Vec<&str> = body.iter().map(|r| r[0]).collect();
    Some(json!({"categories": names, "series": series}))
}

/// What a tool that changed the document says beside the change itself.
const NEWS: [&str; 12] = [
    "replaced",
    "count",
    "changed",
    "removed",
    "updated",
    "skipped",
    "missing",
    "warnings",
    "errors",
    "sheets",
    "message",
    "savedBytes",
];

/// What a tool answered, in lines for people; empty when it only says where
/// the caret now is. After a change (`changed`) most answers are the names of
/// new things, which the page shows better.
pub(crate) fn tell(answer: &Value, changed: bool) -> String {
    if changed {
        let news: Map<String, Value> = answer
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| NEWS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        return tell(&Value::Object(news), false);
    }
    fn put(v: &Value, name: &str, deep: usize, out: &mut Vec<String>) {
        if out.len() >= 200 || deep > 4 {
            return;
        }
        let pad = "  ".repeat(deep.saturating_sub(1));
        let line = |text: String| match name {
            "" => format!("{pad}{text}"),
            _ => format!("{pad}{name}: {text}"),
        };
        match v {
            Value::Null => {}
            Value::Bool(b) => out.push(line(if *b { "yes" } else { "no" }.into())),
            Value::Number(n) => out.push(line(n.to_string())),
            Value::String(t) if t.is_empty() || t.len() > 2000 => {}
            Value::String(t) => out.push(line(t.clone())),
            Value::Array(items) => {
                if items.iter().all(|i| !i.is_object() && !i.is_array()) {
                    let list: Vec<String> = items
                        .iter()
                        .map(|i| i.as_str().map_or_else(|| i.to_string(), str::to_string))
                        .collect();
                    if !list.is_empty() {
                        out.push(line(list.join(", ")));
                    }
                } else {
                    if !name.is_empty() {
                        out.push(format!("{pad}{name}: {}", items.len()));
                    }
                    for item in items {
                        put(item, "", deep + 1, out);
                    }
                }
            }
            Value::Object(map) => {
                if !name.is_empty() {
                    out.push(format!("{pad}{name}"));
                }
                for (k, v) in map {
                    // Places and numbers only the engine understands.
                    if !matches!(
                        k.as_str(),
                        "anchor" | "focus" | "pos" | "path" | "id" | "ids" | "story" | "selection"
                    ) {
                        put(v, &words(k), deep + usize::from(!name.is_empty()), out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    put(answer, "", 0, &mut out);
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(params: &str) -> Vec<(String, Kind, bool)> {
        asks(params)
            .into_iter()
            .map(|a| (a.key, a.kind, a.needed))
            .collect()
    }

    #[test]
    fn reads_what_the_engines_say_a_tool_can_be_told() {
        let choice = |w: &[&str]| Kind::Choice(w.iter().map(|s| s.to_string()).collect());
        assert_eq!(
            kinds(r#"{"rows": n, "cols": n, "style"?: string}"#),
            [
                ("rows".into(), Kind::Number, true),
                ("cols".into(), Kind::Number, true),
                ("style".into(), Kind::Text, false)
            ]
        );
        assert_eq!(
            kinds("{range?, on?, style?: single|double} → {done: bool}"),
            [
                ("on".into(), Kind::Switch, false),
                ("style".into(), choice(&["single", "double"]), false)
            ]
        );
        assert_eq!(
            kinds(r#"{"color": "RRGGBB" | null}"#),
            [("color".into(), Kind::Color, true)]
        );
        assert_eq!(
            kinds(
                r#"{"levels"?: 1-9, "title"?: string (at most 1024, so {short}), "bold"?: bool}"#
            ),
            [
                ("levels".into(), Kind::Number, false),
                ("title".into(), Kind::Text, false),
                ("bold".into(), Kind::Switch, false)
            ]
        );
        assert_eq!(places("1, 3-5"), Some(vec![0, 2, 3, 4]));
        assert_eq!(places("0"), None);
        assert_eq!(places("x"), None);
        assert_eq!(
            table("\t2024\t2025\nCairo\t3\t\nGiza\t4.5\t6"),
            Some(json!({
                "categories": ["Cairo", "Giza"],
                "series": [
                    {"name": "2024", "values": [3.0, 4.5]},
                    {"name": "2025", "values": [null, 6.0]},
                ]
            }))
        );
        assert_eq!(table("a,b\nc,many"), None);
        assert_eq!(hint("0..1 (opaque)"), "0 to 1");
        assert_eq!(hint("pt"), "pt");
        assert_eq!(beyond(r#"{"page": n, "points": [[x, y], …]}"#), ["points"]);
        assert_eq!(words("spaceBefore"), "Space before");
    }
}

#[cfg(test)]
mod probe {
    use super::*;
    use crate::deck::Deck;
    use crate::word::Word;
    fn sample(id: &str, a: &Ask, dyn_: &[String]) -> Vec<String> {
        if !dyn_.is_empty() {
            return dyn_.to_vec();
        }
        match &a.kind {
            Kind::Switch => vec!["yes".into()],
            Kind::Number => vec!["3".into(), "1".into(), "0".into(), "30".into()],
            Kind::Place => vec!["1".into(), "2".into()],
            Kind::Choice(w) => w.clone(),
            Kind::Color => vec!["C00000".into()],
            Kind::Text => vec!["Word".into(), "1".into(), "First Name".into()],
            Kind::Lines => vec!["One\nTwo".into()],
            Kind::Places => vec!["1".into()],
            Kind::Rows => vec!["\t2024\t2025\nNorth\t3\t4\nSouth\t5\t".into()],
            Kind::Files => vec!["/tmp/t/p.png".into()],
            Kind::File if id.ends_with("sources") => vec!["/tmp/t/r.csv".into()],
            Kind::Picture => vec!["/tmp/t/p.png".into()],
            Kind::File if id.contains("ecipients") => vec!["/tmp/t/r.csv".into()],
            Kind::File => vec![
                "/tmp/t/a.txt".into(),
                "/tmp/t/p.png".into(),
                "/tmp/t/a.docx".into(),
                "/tmp/t/a.pptx".into(),
            ],
        }
    }
    trait Ed {
        fn mk(c: &[(&str, &str)]) -> Self;
        fn go(&mut self, id: &str, g: &[(String, String)]) -> Result<String>;
        fn ch(&mut self, id: &str, k: &str) -> Vec<String>;
    }
    fn setup<E: Ed>(e: &mut E, c: &[(&str, &str)]) {
        for (id, p) in c {
            let g: Vec<_> = p
                .split(';')
                .filter(|p| !p.is_empty())
                .map(|p| {
                    let (k, v) = p.split_once('=').unwrap();
                    (k.to_string(), v.to_string())
                })
                .collect();
            if let Err(e) = e.go(id, &g) {
                eprintln!("setup {id}: {e:?}");
            }
        }
    }
    impl Ed for Word {
        fn mk(c: &[(&str, &str)]) -> Self {
            let blank = crate::new::blank(crate::new::Kind::Word, false).unwrap();
            let mut w = Word::open("a.docx", &blank).unwrap();
            w.edit(&crate::word::Edit::Type("Word one two\nWord three".into()))
                .unwrap();
            if c.is_empty() {
                w.select_all();
            }
            setup(&mut w, c);
            w
        }
        fn go(&mut self, id: &str, g: &[(String, String)]) -> Result<String> {
            self.use_tool(id, g)
        }
        fn ch(&mut self, id: &str, k: &str) -> Vec<String> {
            self.choices(id, k)
        }
    }
    impl Ed for Deck {
        fn mk(c: &[(&str, &str)]) -> Self {
            let blank = crate::new::blank(crate::new::Kind::PowerPoint, false).unwrap();
            let mut w = Deck::open("a.pptx", &blank).unwrap();
            w.act("add:Title and Content").ok();
            let id = w.things(w.current())[0].id;
            w.set_text(id, "Word one two").unwrap();
            w.pick(id);
            setup(&mut w, c);
            w
        }
        fn go(&mut self, id: &str, g: &[(String, String)]) -> Result<String> {
            self.use_tool(id, g)
        }
        fn ch(&mut self, id: &str, k: &str) -> Vec<String> {
            self.choices(id, k)
        }
    }
    fn all<E: Ed>(name: &str, tools: &[Tool], ctx: &[&[(&str, &str)]], out: &mut String) {
        use std::fmt::Write;
        for t in tools {
            let asks: Vec<(Ask, Vec<String>)> = {
                let mut e = E::mk(&[]);
                t.asks
                    .iter()
                    .map(|a| {
                        let d = e.ch(t.id, &a.key);
                        (a.clone(), sample(t.id, a, &d))
                    })
                    .collect()
            };
            // every ask (or none), every value: is there a context where it works?
            let mut cases: Vec<(String, Vec<Vec<(String, String)>>)> = Vec::new();
            let base = |skip: &str| -> Vec<Vec<(String, String)>> {
                (0..4)
                    .map(|n| {
                        asks.iter()
                            .filter(|(a, _)| a.needed && a.key != skip)
                            .map(|(a, v)| (a.key.clone(), v[n.min(v.len() - 1)].clone()))
                            .collect()
                    })
                    .collect()
            };
            if asks.iter().all(|(a, _)| !a.needed) {
                cases.push(("-".into(), vec![vec![]]));
            }
            for (a, vs) in &asks {
                let one = |v: &String| {
                    base(&a.key)
                        .into_iter()
                        .map(|mut b| {
                            b.push((a.key.clone(), v.clone()));
                            b
                        })
                        .collect::<Vec<_>>()
                };
                if matches!(a.kind, Kind::Choice(_))
                    || (vs.len() > 4 && !matches!(a.kind, Kind::File))
                {
                    for v in vs.iter().take(60) {
                        cases.push((format!("{}={v}", a.key), one(v)));
                    }
                } else {
                    cases.push((format!("{}=?", a.key), vs.iter().flat_map(one).collect()));
                }
            }
            for (label, tries) in cases {
                let mut errs: Vec<String> = Vec::new();
                let mut ok = false;
                'c: for c in ctx {
                    let mut seen: Vec<&Vec<(String, String)>> = Vec::new();
                    for g in &tries {
                        if seen.contains(&g) {
                            continue;
                        }
                        seen.push(g);
                        let r = std::panic::catch_unwind(|| {
                            let mut e = E::mk(c);
                            e.go(t.id, g)
                        });
                        match r {
                            Ok(Ok(_)) => {
                                ok = true;
                                break 'c;
                            }
                            Ok(Err(e)) => {
                                let e = e.to_string();
                                if !errs.contains(&e) {
                                    errs.push(e);
                                }
                            }
                            Err(_) => errs.push(format!("PANIC {g:?}")),
                        }
                    }
                }
                if !ok || errs.iter().any(|e| e.starts_with("PANIC")) {
                    errs.sort_by_key(|e| !e.starts_with("PANIC"));
                    let l: String = errs.join(" / ").chars().take(260).collect();
                    writeln!(out, "{name}\t{}\t{label}\t{ok}\t{l}", t.id).unwrap();
                }
            }
        }
    }
    #[test]
    #[ignore]
    fn names() {
        use std::fmt::Write;
        let mut out = String::new();
        for (n, tools) in [("W", Word::tools()), ("D", Deck::tools())] {
            for t in tools {
                writeln!(out, "L\t{}\nT\t{}\nG\t{}", t.label, t.tab, t.group).unwrap();
                writeln!(
                    out,
                    "#\t{n}\t{}\t{:?}",
                    t.id,
                    t.asks
                        .iter()
                        .map(|a| (&a.key, &a.kind, a.needed))
                        .collect::<Vec<_>>()
                )
                .unwrap();
                for a in &t.asks {
                    writeln!(out, "A\t{}", a.label).unwrap();
                    if let Kind::Choice(c) = &a.kind {
                        for c in c {
                            writeln!(out, "C\t{}", choice_name(c)).unwrap();
                        }
                    }
                }
            }
        }
        std::fs::write("/tmp/names.tsv", out).unwrap();
    }
    #[test]
    #[ignore]
    fn probe() {
        std::fs::write(
            "/tmp/t/a.docx",
            crate::new::blank(crate::new::Kind::Word, false).unwrap(),
        )
        .unwrap();
        std::fs::write(
            "/tmp/t/a.pptx",
            crate::new::blank(crate::new::Kind::PowerPoint, false).unwrap(),
        )
        .unwrap();
        let (a, b) = std::thread::scope(|s| {
            let a: Vec<_> = Word::tools()
                .chunks(Word::tools().len().div_ceil(3))
                .map(|part| {
                    s.spawn(move || {
                        let mut out = String::new();
                        all::<Word>(
                            "W",
                            part,
                            &[
                                &[],
                                &[("text.registered", "")],
                                &[("insert.table", "rows=3;cols=3")],
                                &[("insert.table", "rows=3;cols=3"), ("table.selectTable", "")],
                                &[("insert.picture", "path=/tmp/t/p.png")],
                                &[("insert.shape", "kind=rectangle")],
                                &[("view.outline", "")],
                                &[("developer.checkBox", "")],
                                &[("developer.datePicker", "")],
                                &[(
                                    "references.sources",
                                    "add.tag=First Name;add.title=X;add.author=A, B",
                                )],
                                &[("insert.bookmark", "name=Word")],
                                &[("insert.chart", "")],
                                &[("insert.smartArt", "")],
                                &[("insert.wordArt", "text=Hi")],
                                &[("insert.canvas", "")],
                                &[("insert.equation", "linear=a/b")],
                                &[
                                    ("mailings.start", "kind=letters"),
                                    ("mailings.recipients", "path=/tmp/t/r.csv"),
                                ],
                                &[
                                    ("review.trackChanges", "value=yes"),
                                    ("text.registered", ""),
                                ],
                                &[("review.newComment", "text=Hi")],
                                &[("para.heading1", "")],
                                &[("para.numbering", "")],
                                &[("insert.dateField", "")],
                                &[("insert.header", "text=Hi"), ("insert.editHeader", "")],
                                &[("developer.dropDown", "")],
                                &[("references.footnote", "")],
                            ],
                            &mut out,
                        );
                        out
                    })
                })
                .collect();
            let b = s.spawn(|| {
                let mut out = String::new();
                all::<Deck>(
                    "D",
                    Deck::tools(),
                    &[
                        &[],
                        &[("insert.table", "rows=3;cols=3")],
                        &[("insert.picture", "path=/tmp/t/p.png")],
                        &[("shape.insert", "preset=rect")],
                        &[("insert.chart", "")],
                        &[("insert.smartArt", "kind=list")],
                        &[("view.slideMaster", "")],
                        &[("animation.set", "effect=fade")],
                        &[("comment.add", "text=Hi")],
                        &[("section.add", "")],
                        &[("insert.video", "path=/tmp/t/p.png")],
                    ],
                    &mut out,
                );
                out
            });
            (
                a.into_iter().map(|a| a.join().unwrap()).collect::<String>(),
                b.join().unwrap(),
            )
        });
        std::fs::write("/tmp/probe2.tsv", a + &b).unwrap();
    }
}
