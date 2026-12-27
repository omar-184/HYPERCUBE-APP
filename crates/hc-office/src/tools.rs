//! Every tool of the Office engines, as data.
//!
//! The engines name each of their commands and describe in a line of text
//! what it can be told (`{"rows": n, "style"?: string}`). This module reads
//! those lines into [`Tool`]s, so that the app can show a button and a small
//! form for each, and `hc` can run it, without either listing a thousand
//! commands by hand. Tools that are not offered this way are named in
//! `left_out`, with the reason; a test keeps that list complete.

pub(crate) mod grid;

use hc_core::digits;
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
    /// Points on a page, in points from its corner: `72,90 100,120`.
    Points,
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
        let mut all = format!("{} {} {} {}", self.id, self.label, self.tab, self.group);
        // The pens are one tool: "highlighter" finds it too.
        for ask in self.asks.iter().filter(|a| a.key == "tool") {
            if let Kind::Choice(words) = &ask.kind {
                all = format!("{all} {}", words.join(" "));
            }
        }
        let all = all.to_lowercase();
        words
            .to_lowercase()
            .split_whitespace()
            .all(|w| all.contains(w))
    }
}

/// A command as an engine lists it.
pub(crate) struct Raw {
    /// Its engine: `W` for Word, `D` for presentations, `E` for Excel.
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
    let form = (raw.engine == 'E')
        .then(|| grid::FORMS.iter().find(|(id, _)| *id == raw.id))
        .flatten();
    let mut asks = match form {
        Some((_, form)) => asked(form),
        None => asks(raw.params),
    };
    for (id, key, spec) in FIXES {
        let (engine, id) = id.split_at(2);
        if id != raw.id || !engine.starts_with(raw.engine) {
            continue;
        }
        let at = asks.iter().position(|a| a.key == *key);
        let needed = spec.starts_with('!');
        match (kind_of("", spec.trim_start_matches(['!', '?'])), at) {
            _ if *spec == "-" => asks.retain(|a| a.key != *key),
            (Some(kind), Some(at)) => {
                asks[at].kind = kind;
                asks[at].needed = needed || asks[at].needed && !spec.starts_with('?');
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

/// Puts a tool where people look for it in Microsoft Office. The engines
/// also have tabs and groups of their own, which Office does not.
fn settle(tool: &mut Tool) {
    let (tab, group) = home_of(tool.id, &tool.tab, &tool.group);
    if (tab, group) != (tool.tab.as_str(), tool.group.as_str()) {
        (tool.tab, tool.group) = (tab.to_string(), group.to_string());
    }
}

fn home_of<'a>(id: &str, tab: &'a str, group: &'a str) -> (&'a str, &'a str) {
    let by_id = match id {
        "edit.selectAll" | "edit.autoFill" | "edit.repeat" => ("Home", "Editing"),
        "edit.duplicate" | "slide.delete" | "slide.duplicate" => ("Home", "Slides"),
        "format.caps" => ("Home", "Font"),
        "format.paragraph" => ("Home", "Paragraph"),
        "format.painterApply" => ("Home", "Clipboard"),
        "sheet.moveColumns" => ("Home", "Cells"),
        "chart.formatSelection" | "chart.shapeFill" | "chart.shapeOutline" => {
            ("Chart Design", "Shape Styles")
        }
        "insert.chartRecommendations" => ("Insert", "Charts"),
        "equation.edit" => ("Insert", "Symbols"),
        "review.replyComment" | "review.resolveComment" => ("Review", "Comments"),
        "review.addToDictionary"
        | "review.changeSpelling"
        | "review.replaceWord"
        | "text.autocorrect" => ("Review", "Proofing"),
        "review.hideInk" => ("Draw", "Tools"),
        "data.filterBy" => ("Data", "Sort & Filter"),
        "data.showLevels" => ("Data", "Outline"),
        "formulas.deleteName" => ("Formulas", "Defined Names"),
        id if id.starts_with("data.solver") => ("Data", "Analysis"),
        id if id.starts_with("data.scenario") => ("Data", "Forecast"),
        _ => ("", ""),
    };
    if !by_id.0.is_empty() {
        return by_id;
    }
    match (tab, group) {
        ("Range" | "Selection" | "Cell", _) | ("Home", "Navigation") => ("Home", "Editing"),
        ("Home", "Home") => ("Home", "Alignment"),
        ("Home", "Slide" | "Section") | ("Insert", "Slides From") => ("Home", "Slides"),
        ("Home", "Fonts") | ("Review", "Status Bar") => ("Home", "Font"),
        ("Home", "Designer") => ("Design", "Variants"),
        ("Insert", "Shapes") => ("Insert", "Illustrations"),
        ("Insert", "Cell Controls") | ("Control", _) => ("Insert", "Controls"),
        ("Table", "Table") => ("Table Design", "Table Style Options"),
        ("Table", group) => ("Table Design", group),
        ("Chart", _) => ("Chart Design", "Data"),
        ("Object", _) => ("Shape Format", "Arrange"),
        ("Word art", _) => ("Shape Format", "Shape Styles"),
        ("Data", "Data") | ("Analysis", _) => ("Data", "Analysis"),
        ("Formulas", "Formulas") => ("Formulas", "Function Library"),
        ("Layout", "Breaks") => ("Layout", "Page Setup"),
        ("View", "View" | "Guide" | "Display") => ("View", "Show"),
        ("Options" | "App", _) => ("File", "Options"),
        ("Macro", _) => ("Automate", "Macros"),
        ("Pivot", _) => ("PivotTable Analyze", "PivotTable"),
        ("Media", _) => ("Playback", "Preview"),
        ("Video Format", _) => ("Playback", "Playback"),
        place => place,
    }
}

/// Puts all of an editor's tools in their places.
pub(crate) fn settled(mut all: Vec<Tool>) -> Vec<Tool> {
    all.iter_mut().for_each(settle);
    all
}

/// Tabs that are of use only while something is open or picked: the caret is
/// in a table, a picture is picked. Each editor's `passing_tabs` tells which
/// of them are now.
pub const PASSING: [&str; 18] = [
    "Table Design",
    "Table Layout",
    "Picture Format",
    "Shape Format",
    "Diagram Design",
    "Chart Design",
    "Equation",
    "Header & Footer",
    "Outlining",
    "Reading",
    "Slide Master",
    "Handout Master",
    "Notes Master",
    "Playback",
    "PivotTable Analyze",
    "PivotTable Design",
    "Slicer",
    "Query",
];

/// Where the tools go that the engines keep in side panes and menus.
const TABS: [(&str, &str); 21] = [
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
    ("Guide", "View"),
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
/// that is needed, `?` before one that is not after all, `-` to leave it
/// out). A name with a dot goes inside the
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
    // On when it was off, and the other way round.
    ("W:view.hideWhiteSpace", "value", "-"),
    ("W:view.gridlines", "value", "-"),
    ("W:table.viewGridlines", "value", "-"),
    ("W:draw.replay", "value", "-"),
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
        "Envelope #10|Envelope #9|Envelope Monarch|Envelope DL|Envelope C4|Envelope C5|Envelope C6|Envelope B5",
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
        "preset",
        "!none|textArchUp|textArchDown|textCircle|textWave1|textSlantUp|textSlantDown|textInflate|textDeflate|textChevron|textChevronInverted|textTriangle|textTriangleInverted",
    ),
    ("W:review.language", "lang", "text"),
    ("W:review.language.preferred", "lang", "text"),
    ("W:review.compare", "path", "!file"),
    ("W:review.compare", "original", "file"),
    ("W:review.compare", "text", "-"),
    ("W:review.combine", "path", "!file"),
    ("W:review.combine", "original", "file"),
    ("W:review.combine", "text", "-"),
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
    ("D:design.colors", "name", "text"),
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
    ("D:smartArt.setNodes", "index", "place"),
    ("D:smartArt.setNodes", "text", "text"),
    ("D:smartArt.setNodes", "lines", "lines"),
    ("D:slide.reuse", "path", "!file"),
    ("D:slide.reuse", "data", "-"),
    ("D:slide.reuse", "slides", "places"),
    ("D:insert.zoom", "kind", "slide|section|summary"),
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
    ("W:para.borders", "top", "-"),
    ("D:shape.freeform", "points", "?points"),
    ("D:shape.freeform", "mode", "freeform|curve|scribble"),
    ("D:table.drawLine", "from", "!points"),
    ("D:table.drawLine", "to", "!points"),
    ("D:table.eraseLine", "at", "!points"),
    ("D:table.eraseLine", "tol", "-"),
    ("D:table.merge", "from", "?text"),
    ("D:table.merge", "to", "?text"),
    ("D:shape.movePoint", "path", "place"),
    ("D:shape.movePoint", "index", "!place"),
    ("D:shape.movePoint", "x", "!number"),
    ("D:shape.movePoint", "y", "!number"),
    ("D:shape.addPoint", "path", "place"),
    ("D:shape.addPoint", "segment", "?place"),
    ("D:shape.addPoint", "t", "number"),
    ("D:shape.pointType", "path", "place"),
    ("D:shape.pointType", "index", "?place"),
    ("D:shape.deletePoint", "path", "place"),
    ("D:shape.deletePoint", "index", "?place"),
    ("D:shape.deleteSegment", "path", "place"),
    ("D:shape.deleteSegment", "segment", "?place"),
    ("D:shape.segmentType", "path", "place"),
    ("D:shape.segmentType", "segment", "?place"),
    ("D:shape.openPath", "path", "place"),
    ("D:shape.openPath", "index", "?place"),
    ("D:shape.closePath", "path", "place"),
    ("D:shape.closePath", "index", "?place"),
    ("D:selection.select", "ids", "-"),
    ("D:selection.select", "id", "!text"),
    ("D:arrange.reorder", "id", "!text"),
    ("D:arrange.reorder", "index", "!place"),
    ("D:shape.connect", "id", "-"),
    ("D:shape.connect", "from", "!text"),
    ("D:shape.connect", "to", "!text"),
    ("D:shape.connect", "fromSite", "place"),
    ("D:shape.connect", "toSite", "place"),
    ("D:smartArt.picture", "index", "!place"),
    ("D:smartArt.picture", "path", "file"),
    ("D:smartArt.picture", "data", "-"),
    ("D:slide.selectSlides", "ids", "-"),
    ("D:slide.selectSlides", "anchor", "-"),
    ("D:slide.selectSlides", "indices", "!places"),
    ("D:guide.move", "index", "!place"),
    ("D:guide.move", "pos", "!number"),
    ("D:guide.delete", "index", "!place"),
    ("D:design.applyIdea", "id", "!text"),
    ("W:para.borders", "left", "-"),
    ("W:para.borders", "bottom", "-"),
    ("W:para.borders", "right", "-"),
    ("W:para.borders", "between", "-"),
    ("W:para.tabs", "clear", "number"),
    ("W:styles.modify", "chr.font", "text"),
    ("W:styles.modify", "chr.size", "number"),
    ("W:styles.modify", "chr.bold", "bool"),
    ("W:styles.modify", "chr.italic", "bool"),
    (
        "W:styles.modify",
        "chr.underline",
        "none|single|words|double|thick|dotted|dash|wave",
    ),
    ("W:styles.modify", "chr.color", "color"),
    ("W:styles.modify", "chr.strike", "bool"),
    ("W:styles.modify", "chr.smallCaps", "bool"),
    ("W:styles.modify", "chr.caps", "bool"),
    ("W:styles.modify", "chr.fontCs", "text"),
    ("W:styles.modify", "chr.sizeCs", "number"),
    ("W:styles.modify", "para.align", "left|center|right|justify"),
    ("W:styles.modify", "para.spaceBefore", "number"),
    ("W:styles.modify", "para.spaceAfter", "number"),
    ("W:styles.modify", "para.lineSpacing", "number"),
    ("W:styles.modify", "para.indentLeft", "number"),
    ("W:styles.modify", "para.indentRight", "number"),
    ("W:styles.modify", "para.indentFirst", "number"),
    ("W:styles.modify", "para.keepNext", "bool"),
    ("W:styles.modify", "para.keepLines", "bool"),
    ("W:styles.modify", "para.pageBreakBefore", "bool"),
    (
        "W:styles.modify",
        "para.outlineLevel",
        "0|1|2|3|4|5|6|7|8|9",
    ),
    ("W:styles.modify", "para.shading", "color"),
    ("W:styles.modify", "para.bidi", "bool"),
    ("W:insert.icon", "id", "!text"),
    ("W:insert.icon", "query", "-"),
    ("W:insert.icon", "category", "-"),
    ("W:equation.insertStructure", "id", "text"),
    (
        "W:insert.dateTime",
        "format",
        "M/d/yyyy|d/M/yyyy|yyyy-MM-dd|d MMMM yyyy|MMMM d, yyyy|dddd, d MMMM yyyy|dddd, MMMM d, yyyy|d-MMM-yy|HH:mm|h:mm am/pm|M/d/yyyy h:mm am/pm",
    ),
    ("W:insert.quickParts", "in", "document"),
    ("W:insert.autoText", "in", "document"),
    (
        "W:insert.crossReference",
        "to",
        "!heading|bookmark|figure|table|equation",
    ),
    ("W:insert.crossReference", "target", "!text"),
    (
        "W:insert.crossReference",
        "show",
        "text|page|number|aboveBelow",
    ),
    ("W:insert.link", "text", "text"),
    ("W:mailings.labels", "single.row", "number"),
    ("W:mailings.labels", "single.col", "number"),
    ("W:mailings.recipients", "rows", "-"),
    ("W:tools.autocorrect", "add.from", "text"),
    ("W:tools.autocorrect", "add.to", "text"),
    (
        "W:file.inspect",
        "remove",
        "comments|revisions|properties|hidden|headers",
    ),
    ("W:file.properties", "custom.name", "text"),
    ("W:file.properties", "custom.value", "text"),
    ("W:review.restrict", "lockedStyles", "lines"),
    ("D:shape.fill", "pattern", "-"),
    (
        "D:shape.fill",
        "pattern.preset",
        "pct5|pct10|pct20|pct25|pct30|pct40|pct50|pct60|pct70|pct75|pct80|pct90|horz|vert|dnDiag|upDiag|cross|diagCross|ltHorz|ltVert|dkHorz|dkVert|ltDnDiag|ltUpDiag|dkDnDiag|dkUpDiag|wdDnDiag|wdUpDiag|smGrid|lgGrid|smCheck|lgCheck|horzBrick|diagBrick|weave|plaid|trellis|zigZag|wave|sphere|dotGrid|dotDmnd|openDmnd|solidDmnd|shingle|divot",
    ),
    ("D:shape.fill", "pattern.fg", "color"),
    ("D:shape.fill", "pattern.bg", "color"),
    ("D:design.background", "pattern", "-"),
    (
        "D:design.background",
        "pattern.preset",
        "pct5|pct10|pct20|pct25|pct30|pct40|pct50|pct60|pct70|pct75|pct80|pct90|horz|vert|dnDiag|upDiag|cross|diagCross|ltHorz|ltVert|dkHorz|dkVert|ltDnDiag|ltUpDiag|dkDnDiag|dkUpDiag|wdDnDiag|wdUpDiag|smGrid|lgGrid|smCheck|lgCheck|horzBrick|diagBrick|weave|plaid|trellis|zigZag|wave|sphere|dotGrid|dotDmnd|openDmnd|solidDmnd|shingle|divot",
    ),
    ("D:design.background", "pattern.fg", "color"),
    ("D:design.background", "pattern.bg", "color"),
    ("D:design.background", "transparency", "number (0..1)"),
    ("D:design.background", "picture", "-"),
    ("D:design.background", "picture", "picture"),
    ("D:design.background", "pictureProps.tile", "bool"),
    ("D:smartArt.addNode", "index", "place"),
    ("D:smartArt.removeNode", "index", "!place"),
    ("D:smartArt.promote", "index", "!place"),
    ("D:smartArt.demote", "index", "!place"),
    (
        "D:table.borders",
        "dash",
        "solid|sysDot|sysDash|dash|dashDot|lgDash|lgDashDot|lgDashDotDot",
    ),
    ("D:review.accept", "index", "place"),
    ("D:review.reject", "index", "place"),
    ("D:text.autocorrect", "add", "-"),
    ("D:text.autocorrect", "add.from", "text"),
    ("D:text.autocorrect", "add.to", "text"),
    ("D:transition.sound", "name", "-"),
    ("D:design.colors", "colors.dk1", "color"),
    ("D:design.colors", "colors.lt1", "color"),
    ("D:design.colors", "colors.dk2", "color"),
    ("D:design.colors", "colors.lt2", "color"),
    ("D:design.colors", "colors.accent1", "color"),
    ("D:design.colors", "colors.accent2", "color"),
    ("D:design.colors", "colors.accent3", "color"),
    ("D:design.colors", "colors.accent4", "color"),
    ("D:design.colors", "colors.accent5", "color"),
    ("D:design.colors", "colors.accent6", "color"),
    ("D:design.colors", "colors.hlink", "color"),
    ("D:design.colors", "colors.folHlink", "color"),
    ("D:format.tabs", "move.from", "number"),
    ("D:format.tabs", "move.to", "number"),
    ("W:edit.pasteMerge", "text", "-"),
    ("W:edit.pasteMerge", "html", "-"),
    ("W:edit.pasteMerge", "rtf", "-"),
    ("W:edit.pasteMerge", "privateClipboard", "-"),
    ("W:edit.pasteNestedTable", "text", "-"),
    ("W:edit.pasteNestedTable", "html", "-"),
    ("W:edit.pasteNestedTable", "rtf", "-"),
    ("W:edit.pasteNestedTable", "privateClipboard", "-"),
    ("W:edit.pasteSpecial", "as", "formatted|html|text"),
    ("W:edit.pasteSpecial", "text", "-"),
    ("W:edit.pasteSpecial", "html", "-"),
    ("W:edit.pasteSpecial", "rtf", "-"),
    ("W:edit.pasteSpecial", "picture", "-"),
    ("W:edit.pasteSpecial", "privateClipboard", "-"),
    ("W:edit.pasteClipboardItem", "index", "!text"),
    ("W:edit.deleteClipboardItem", "index", "!text"),
    ("W:review.reply", "id", "!text"),
    ("W:review.editComment", "id", "!text"),
    ("W:review.resolveComment", "id", "text"),
    ("W:list.define", "levels", "!lines"),
    ("W:file.encrypt", "password", "?text"),
    ("W:list.define", "num", "-"),
    ("W:list.define", "apply", "-"),
    ("W:edit.advancedFind", "matchCase", "bool"),
    ("W:edit.advancedFind", "wholeWord", "bool"),
    ("W:edit.advancedFind", "matchPrefix", "bool"),
    ("W:edit.advancedFind", "matchSuffix", "bool"),
    ("W:edit.advancedFind", "ignorePunct", "bool"),
    ("W:edit.advancedFind", "ignoreSpace", "bool"),
    ("W:edit.advancedFind", "wildcards", "bool"),
    ("W:edit.advancedFind", "regex", "bool"),
    ("W:equation.structure", "action", "!text"),
    ("W:equation.structure", "level", "-"),
    ("W:draw.stroke", "points", "!points"),
    ("W:draw.stroke", "page", "!place"),
    ("W:draw.lasso", "points", "points"),
    ("W:draw.lasso", "page", "place"),
    ("W:draw.erase", "page", "!place"),
    ("W:table.draw", "page", "!place"),
    ("W:table.eraser", "page", "!place"),
    ("W:table.draw", "story", "-"),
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

/// An engine's words for what went wrong, without its names for things.
pub(crate) fn plainly(e: OfficeError) -> OfficeError {
    let text = e.0;
    // A macro that came with the file is not run without a yes.
    let asks = text
        .strip_prefix("approve: ")
        .and_then(|t| t.strip_suffix(" (run again with `approve: true`)"));
    if let Some(asks) = asks {
        return OfficeError(format!("{asks} Choose Yes under Approve to allow it"));
    }
    let short = text
        .strip_prefix("bad parameters: ")
        .or_else(|| {
            let rest = text
                .strip_prefix("invalid parameters for ")
                .or_else(|| text.strip_prefix("command "))
                .or_else(|| text.strip_prefix("not available: "))?;
            rest.split_once(": ").map(|(_, why)| why)
        })
        .unwrap_or(&text);
    // `unexpected Op("*")` names the sign the engine's own way.
    let short = short.replace('`', "").replace("Op(\"", "\"");
    OfficeError(if text.contains("Op(\"") {
        short.replace("\")", "\"")
    } else {
        short
    })
}

/// What may be given for an ask, for people.
fn told(kind: &Kind) -> String {
    match kind {
        Kind::Switch => "yes or no".into(),
        Kind::Number => "a number".into(),
        Kind::Place => "which one, from 1".into(),
        Kind::Choice(words) => words.join(", "),
        Kind::Color => "a color, RRGGBB".into(),
        Kind::Text => "text".into(),
        Kind::Lines => "lines of text".into(),
        Kind::Places => "which ones, such as 1, 3-5".into(),
        Kind::Points => "points on the page, such as 72,90 100,120".into(),
        Kind::Rows => "rows, with tabs or commas between the cells".into(),
        Kind::File | Kind::Picture => "a file".into(),
        Kind::Files => "files, a line each".into(),
    }
}

/// The tools with these words, by tab and group; a tool's own name tells
/// all that it can be told. The error is for people, a line.
pub fn list(tools: &[Tool], words: &str) -> std::result::Result<String, String> {
    if let Some(tool) = tools.iter().find(|t| t.id == words) {
        let mut out = format!(
            "{}: {} ({}, {})\n",
            tool.id, tool.label, tool.tab, tool.group
        );
        for ask in &tool.asks {
            let needed = if ask.needed { " (needed)" } else { "" };
            out.push_str(&format!("  {}={}{needed}\n", ask.key, told(&ask.kind)));
        }
        return Ok(out);
    }
    let mut out = String::new();
    let mut place = None;
    let mut found: Vec<&Tool> = tools.iter().filter(|t| t.matches(words)).collect();
    // Tabs and groups in the order they are first met.
    let first = |t: &Tool| {
        (
            tools.iter().position(|o| o.tab == t.tab),
            tools
                .iter()
                .position(|o| o.tab == t.tab && o.group == t.group),
        )
    };
    found.sort_by_key(|t| first(t));
    for tool in &found {
        let here = (&tool.tab, &tool.group);
        if place != Some(here) {
            out.push_str(&format!("{}, {}\n", tool.tab, tool.group));
            place = Some(here);
        }
        out.push_str(&format!("  {:<34} {}\n", tool.id, tool.label));
    }
    if found.is_empty() {
        return Err(format!("{words}: no tool has these words\n"));
    }
    out.push_str(&format!("{} tools\n", found.len()));
    Ok(out)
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
    // As fonts.file and fonts.remove, which PowerPoint shares.
    ("font.add", Why::OwnWay),
    ("font.remove", Why::OwnWay),
    ("select.range", Why::Pointer),
    ("select.dragUnit", Why::Pointer),
    ("select.column", Why::Pointer),
    ("select.collapse", Why::Pointer),
    ("select.addObject", Why::Pointer),
    ("select.objects", Why::Pointer),
    ("select.member", Why::Pointer),
    ("select.extend", Why::Pointer),
    ("table.resizeDrag", Why::Pointer),
    ("table.selectAt", Why::Pointer),
    ("table.insertAt", Why::Pointer),
    ("table.moveDrag", Why::Pointer),
    ("table.fitColumn", Why::Pointer),
    ("table.borderPainter", Why::OwnWay),
    ("draw.select", Why::Pointer),
    ("draw.eraser", Why::Pointer),
    ("draw.pen", Why::Pointer),
    ("draw.pencil", Why::Pointer),
    ("draw.highlighter", Why::Pointer),
    ("draw.addPen", Why::Program),
    ("draw.removePen", Why::Program),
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
    ("proof.*", Why::OwnWay),
    ("equation.edit", Why::OwnWay),
    ("equation.exit", Why::OwnWay),
    ("equation.type", Why::OwnWay),
    ("equation.move", Why::OwnWay),
    ("equation.backspace", Why::OwnWay),
    ("equation.delete", Why::OwnWay),
    ("equation.deleteSurrounding", Why::OwnWay),
    ("equation.enter", Why::OwnWay),
    // Markdown files open in their own editor, which shows their source.
    ("view.markdownSource*", Why::OwnWay),
    ("caret.pastCitation", Why::OwnWay),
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
    ("slide.colorAt", Why::OwnWay),
    ("slide.selectRange", Why::OwnWay),
    ("shape.sites", Why::Program),
    ("shape.adjust", Why::Pointer),
    ("shape.points", Why::Program),
    ("shape.moveHandle", Why::Pointer),
    ("guide.set", Why::Pointer),
    ("table.selectCells", Why::Pointer),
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
    ("smartArt.nodes", Why::Program),
    ("design.ideas", Why::Program),
    ("media.info", Why::Program),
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
        let fields = fields(form);
        for (i, (name, kind, either)) in fields.iter().enumerate() {
            let optional = name.ends_with('?') || *either || forms.len() > 1;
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

/// Reads a form written here: each ask with its kind, and an example after
/// ` = `.
fn asked(form: &str) -> Vec<Ask> {
    let inside = form.trim_start_matches('{');
    let inside = inside.strip_suffix('}').unwrap_or(inside);
    split(inside, ',')
        .into_iter()
        .filter_map(|field| {
            let (name, kind) = field.split_once(": ")?;
            let (kind, example) = kind.split_once(" = ").unwrap_or((kind, ""));
            let key = name.trim_end_matches('?');
            Some(Ask {
                key: key.to_string(),
                label: ask_name(key),
                kind: match kind {
                    "text" => Kind::Text,
                    "number" => Kind::Number,
                    "bool" => Kind::Switch,
                    k if k.contains('|') => {
                        Kind::Choice(k.split('|').map(str::to_string).collect())
                    }
                    k => kind_of("", k)?,
                },
                hint: example.to_string(),
                needed: !name.ends_with('?'),
            })
        })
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
/// The names in one form, with what is said of each, and whether another
/// can be given instead of it.
fn fields(form: &str) -> Vec<(&str, &str, bool)> {
    let bare = |name: &str| {
        let name = name.trim().trim_end_matches('?').trim_matches('"');
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())
    };
    let mut out = Vec::new();
    for field in split(form, ',') {
        let (head, kind) = named_kind(field);
        // `"a"|"b"?: bool` says one thing of several.
        let several = split(head, '|');
        if several.len() > 1 && several.iter().all(|n| n.trim().starts_with('"') && bare(n)) {
            let optional = head.trim_end().ends_with('?');
            out.extend(several.iter().map(|n| (n.trim(), kind, optional)));
            continue;
        }
        // `rows?: "2:5" | cols?: "B:C" | none?` is three fields, but
        // `kind: a|b|c` is one.
        let parts = split(field, '|');
        let starts: Vec<usize> = (0..parts.len())
            .filter(|i| {
                let (name, kind) = named_kind(parts[*i]);
                *i == 0
                    || (bare(name)
                        && !name.trim().starts_with(|c: char| c.is_ascii_digit())
                        && (name.trim_end().ends_with('?') || !kind.is_empty()))
            })
            .collect();
        for (n, start) in starts.iter().enumerate() {
            let end = starts.get(n + 1).copied().unwrap_or(parts.len());
            // The parts lie one after another in `field`.
            let from = parts[*start].as_ptr() as usize - field.as_ptr() as usize;
            let last = parts[end - 1];
            let to = last.as_ptr() as usize - field.as_ptr() as usize + last.len();
            let (name, kind) = named_kind(&field[from..to]);
            out.push((name, kind, starts.len() > 1));
        }
    }
    out
}

/// A field's name and what is said of it.
fn named_kind(field: &str) -> (&str, &str) {
    match split(field, ':').first() {
        Some(name) if name.len() < field.len() => (name.trim(), field[name.len() + 1..].trim()),
        // `"bottom"? (a fraction)`: the name, with a note on what it is.
        _ => match field.split_once(" (") {
            Some((name, _)) if field.trim_end().ends_with(')') => (name.trim(), ""),
            _ => (field.trim(), ""),
        },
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
        "points" => return Some(Kind::Points),
        "place" => return Some(Kind::Place),
        "picture" => return Some(Kind::Picture),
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
    ("indices", "Slides"),
    ("fg", "Color"),
    ("bg", "Second color"),
    ("chars", "Width in characters"),
    ("ids", "Which ones"),
    ("multi", "Keep the others"),
    ("func", "Worked out by"),
    ("set", "Cell to reach the value"),
    ("changing", "Cell to change"),
    ("centerH", "Center across the page"),
    ("centerV", "Center down the page"),
    ("titleRows", "Rows on every page"),
    ("titleCols", "Columns on every page"),
    ("grandTotalsRows", "Grand totals for rows"),
    ("grandTotalsCols", "Grand totals for columns"),
    ("xTitle", "Horizontal axis title"),
    ("yTitle", "Vertical axis title"),
    ("xRange", "Horizontal values"),
    ("inputX", "Input X"),
    ("inputY", "Input Y"),
    ("nonNegative", "No negative numbers"),
    ("segment", "Side"),
    ("use", "Colors"),
    ("mode", "Drawn as"),
    ("chr.fontCs", "Arabic font"),
    ("chr.sizeCs", "Arabic size"),
    ("chr.caps", "All capitals"),
    ("para.bidi", "Right to left"),
    ("para.keepNext", "Keep with next"),
    ("para.keepLines", "Keep lines together"),
    ("para.indentFirst", "First line indent"),
    ("para.lineSpacing", "Lines apart"),
    ("pattern.preset", "Pattern"),
    ("pattern.fg", "Pattern color"),
    ("pattern.bg", "Pattern background"),
    ("add.from", "Replace"),
    ("add.to", "With"),
    ("move.from", "Move from"),
    ("move.to", "Move to"),
    ("id", "Which"),
    ("twoInitialCaps", "Correct two capitals"),
    ("capSentences", "Capital at a sentence's start"),
    ("capCells", "Capital in table cells"),
    ("capDays", "Capital on days"),
    ("borderLines", "Lines from dashes"),
    ("autoAddInitialCaps", "Learn capital exceptions"),
    ("headersFooters", "Headers and footers"),
    ("lockedStyles", "Styles nobody may use"),
    ("custom.name", "Own property"),
    ("custom.value", "Its value"),
    ("ignorePunct", "Ignore punctuation"),
    ("ignoreSpace", "Ignore spaces"),
    ("matchPrefix", "Only at the start of words"),
    ("matchSuffix", "Only at the end of words"),
    ("regex", "Regular expression"),
    ("single.row", "Only the label in row"),
    ("single.col", "And column"),
    ("colors.dk1", "Text 1"),
    ("colors.lt1", "Background 1"),
    ("colors.dk2", "Text 2"),
    ("colors.lt2", "Background 2"),
    ("colors.hlink", "Link"),
    ("colors.folHlink", "Visited link"),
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
    ("column3D", "3-D columns"),
    ("columnStacked3D", "3-D stacked columns"),
    ("columnStacked100In3D", "3-D 100% stacked columns"),
    ("bar3D", "3-D bars"),
    ("barStacked3D", "3-D stacked bars"),
    ("barStacked100In3D", "3-D 100% stacked bars"),
    ("pie3D", "3-D pie"),
    ("pieOfPie", "Pie of pie"),
    ("barOfPie", "Bar of pie"),
    ("lessThan", "Less than"),
    ("lessThanPercent", "Less than, in percent"),
    ("asc", "Ascending"),
    ("desc", "Descending"),
    ("cols", "Columns"),
    ("counta", "Count all"),
    ("countNums", "Count numbers"),
    ("var", "Variance"),
    ("varP", "Variance (all)"),
    ("stdDevP", "Standard deviation (all)"),
    ("grg", "GRG nonlinear"),
    ("simplex", "Simplex LP"),
    ("anovaTwoFactorWith", "Anova two factor, repeated"),
    ("anovaTwoFactorWithout", "Anova two factor, not repeated"),
    ("dnDiag", "Falling lines"),
    ("upDiag", "Rising lines"),
    ("diagCross", "Crossed diagonals"),
    ("ltHorz", "Thin horizontal"),
    ("ltVert", "Thin vertical"),
    ("dkHorz", "Thick horizontal"),
    ("dkVert", "Thick vertical"),
    ("ltDnDiag", "Thin falling lines"),
    ("ltUpDiag", "Thin rising lines"),
    ("dkDnDiag", "Thick falling lines"),
    ("dkUpDiag", "Thick rising lines"),
    ("wdDnDiag", "Wide falling lines"),
    ("wdUpDiag", "Wide rising lines"),
    ("smGrid", "Small grid"),
    ("lgGrid", "Large grid"),
    ("smCheck", "Small checks"),
    ("lgCheck", "Large checks"),
    ("horzBrick", "Bricks"),
    ("diagBrick", "Slanted bricks"),
    ("zigZag", "Zigzag"),
    ("dotGrid", "Dotted grid"),
    ("dotDmnd", "Dotted diamonds"),
    ("openDmnd", "Open diamonds"),
    ("solidDmnd", "Diamonds"),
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

/// Whether a word is a language with its country: `ar-EG`.
pub fn language_tag(word: &str) -> bool {
    word.split_once('-').is_some_and(|(language, country)| {
        language.len() == 2
            && country.len() == 2
            && language.chars().all(|c| c.is_ascii_lowercase())
            && country.chars().all(|c| c.is_ascii_uppercase())
    })
}

fn named(word: &str, names: &[(&str, &str)]) -> String {
    match names.iter().find(|(from, _)| *from == word) {
        Some((_, to)) => to.to_string(),
        // Codes and names stay: `A4`, `ISO 690`, `letter-3x10`, `ar-EG`.
        None if word.contains(' ')
            || language_tag(word)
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
    let mut drawn = None;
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
                let n: f64 = digits::number(value).ok_or_else(|| bad("a number"))?;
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
                let n: u32 = digits::number(value).ok_or_else(|| bad("a whole number"))?;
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
            Kind::Places => json!(
                places(&digits::western(value)).ok_or_else(|| bad("numbers, such as 1, 3-5"))?
            ),
            Kind::Points => {
                json!(
                    points(&digits::western(value))
                        .ok_or_else(|| bad("points, such as 72,90 100,120"))?
                )
            }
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
                if crate::svg::is_svg(&data) {
                    let made = crate::svg::draw(&data)?;
                    let png = json!(crate::word::base64(&made.png));
                    drawn = Some(made);
                    png
                } else {
                    json!(crate::word::base64(&data))
                }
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
    crate::svg::in_place_of_path(tool.id, &mut map)?;
    if let Some(made) = drawn.filter(|_| tool.id == "insert.picture") {
        let said = |key: &str| map.get(key).and_then(Value::as_f64);
        let (w, h) = crate::svg::on_sheet(&made, said("width"), said("height"));
        map.insert("width".into(), json!(w));
        map.insert("height".into(), json!(h));
    }
    Ok(Value::Object(map))
}

/// Puts parts given one by one into the shapes the engines read.
fn assemble(id: &str, map: &mut Map<String, Value>) {
    // These take a list; the form gives one.
    for (tool, key) in [
        ("para.tabs", "set"),
        ("para.tabs", "clear"),
        ("mailings.filterRecipients", "rules"),
        ("file.inspect", "remove"),
    ] {
        if tool == id
            && let Some(one) = map.remove(key)
        {
            map.insert(key.into(), json!([one]));
        }
    }
    // Line spacing is given in lines.
    if id == "styles.modify"
        && let Some(lines) = map.get_mut("para").and_then(|p| p.get_mut("lineSpacing"))
    {
        *lines = json!({"rule": "multiple", "value": lines});
    }
    // A property of the person's own: its name, then what it says.
    if id == "file.properties"
        && let Some(own) = map.remove("custom")
        && let Some(name) = own["name"].as_str()
    {
        map.insert("custom".into(), json!({ name: own["value"] }));
    }
    // The looks of a table style belong to a part of the table.
    if matches!(id, "table.newStyle" | "table.modifyStyle") && !map.contains_key("part") {
        let whole = ["name", "basedOn", "style", "bandSize", "apply"];
        if map.keys().any(|k| !whole.contains(&k.as_str())) {
            map.insert("part".into(), json!("wholeTable"));
        }
    }
    if id == "text.autocorrect"
        && let Some(add) = map.remove("add")
    {
        map.insert("add".into(), json!([add["from"], add["to"]]));
    }
    if id == "smartArt.setNodes" && map.contains_key("lines") {
        map.remove("index");
        map.remove("text");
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

/// Points on a page: `72,90 100,120`.
fn points(value: &str) -> Option<Vec<[f32; 2]>> {
    value
        .split_whitespace()
        .map(|p| {
            let (x, y) = p.split_once(',')?;
            let (x, y): (f32, f32) = (x.parse().ok()?, y.parse().ok()?);
            (x.is_finite() && y.is_finite()).then_some([x, y])
        })
        .collect()
}

/// `1, 3-5` as places counted from 0.
fn places(text: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for part in text.split([',', ' ']).filter(|p| !p.is_empty()) {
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
            let by: &[char] = if l.contains('\t') {
                &['\t']
            } else {
                &[',', '،']
            };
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
                Some(v) => json!(digits::number::<f64>(v).filter(|n| n.is_finite())?),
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
    // What a switch says: how it stands now.
    if let Some(map) = answer.as_object().filter(|m| m.len() == 1)
        && let Some(on) = map.get("value").and_then(Value::as_bool)
    {
        return if on { "On" } else { "Off" }.into();
    }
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
pub(crate) mod tests {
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
        assert_eq!(words("spaceBefore"), "Space before");
    }

    /// What the engine must be told that a form does not ask for.
    pub(crate) fn beyond(tool: &Tool, params: &str) -> Vec<String> {
        let forms = braces(params);
        let [form] = forms.as_slice() else {
            return Vec::new();
        };
        fields(form)
            .into_iter()
            .filter(|(name, _, either)| !either && !name.ends_with('?'))
            .map(|(name, ..)| name.trim_matches('"').to_string())
            .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric()))
            // Without a place, a new shape lands in the middle.
            .filter(|n| n != "rect")
            // What an object is follows from which one it is.
            .filter(|n| {
                n != "kind"
                    || !tool.asks.iter().any(|a| {
                        matches!(a.key.as_str(), "id" | "ids") || tool.id == "chart.shapeOutline"
                    })
            })
            // The debugger's own tools say these.
            .filter(|n| !(tool.id == "macro.debug" && matches!(n.as_str(), "action" | "step")))
            // Our own spelling check corrects the cell in view.
            .filter(|n| !(tool.id == "review.changeSpelling" && n == "cell"))
            // `2–8,760` is a number, not a name.
            .filter(|n| n.parse::<f64>().is_err())
            .filter(|n| {
                let inside = format!("{n}.");
                !tool
                    .asks
                    .iter()
                    .any(|a| a.key == *n || a.key.starts_with(&inside))
            })
            .collect()
    }

    /// Nothing the engines can do goes missing unseen: each command is a
    /// tool here or is left out for a reason.
    fn complete(all: &[(&str, &str)], tools: &[Tool], left_out: LeftOut) {
        for (id, params) in all {
            match tools.iter().find(|t| t.id == *id) {
                Some(tool) => {
                    assert!(why_out(id, left_out).is_none(), "{id}: both");
                    let gone = beyond(tool, params);
                    assert!(gone.is_empty(), "{id}: cannot be told {gone:?}");
                }
                None => assert!(why_out(id, left_out).is_some(), "{id}: missing"),
            }
        }
        for (name, _) in left_out {
            let used = all.iter().any(|(id, _)| match name.strip_suffix('*') {
                Some(start) => id.starts_with(start),
                None => id == name,
            });
            assert!(used, "{name}: the engine has no such command");
        }
        for (i, tool) in tools.iter().enumerate() {
            assert!(
                !tool.label.is_empty() && !tool.tab.is_empty(),
                "{}",
                tool.id
            );
            assert!(tools[..i].iter().all(|t| t.id != tool.id), "{}", tool.id);
        }
    }

    #[test]
    fn every_command_of_the_engines_is_a_tool_or_left_out_for_a_reason() {
        let word: Vec<(&str, &str)> = wordcraft_engine::cmd::registry()
            .all()
            .iter()
            .map(|c| (c.id, c.params))
            .collect();
        complete(&word, crate::word::Word::tools(), WORD_LEFT_OUT);
        let deck: Vec<(&str, &str)> = deckcraft_engine::Session::new()
            .commands()
            .iter()
            .map(|c| (c.id, c.params))
            .collect();
        complete(&deck, crate::deck::Deck::tools(), DECK_LEFT_OUT);
        let grid: Vec<(&str, &str)> = gridcraft_engine::Session::new()
            .commands()
            .iter()
            .map(|c| (c.id, c.params))
            .collect();
        complete(&grid, crate::book::Book::tools(), grid::LEFT_OUT);
        for (id, form) in grid::FORMS {
            let tool = crate::book::Book::tools().iter().find(|t| t.id == *id);
            let tool = tool.unwrap_or_else(|| panic!("{id}: a form for no tool"));
            assert_eq!(tool.asks.len(), form.matches(": ").count(), "{id}");
        }
        // Each repair is of a tool there is.
        for (id, key, _) in FIXES {
            let (engine, id) = id.split_at(2);
            let all = if engine == "W:" { &word } else { &deck };
            assert!(all.iter().any(|(i, _)| *i == id), "{id} {key}");
        }
    }
}

#[cfg(test)]
mod place_tests {
    use crate::book::Book;
    use crate::deck::Deck;
    use crate::new::{Kind, blank};
    use crate::word::{Edit, Word};

    #[test]
    fn passing_tabs_come_with_what_they_are_for() {
        let none: [&str; 0] = [];

        let mut w = Word::open("a.docx", &blank(Kind::Word, false).unwrap()).unwrap();
        assert_eq!(w.passing_tabs(), none);
        w.use_tool("insert.editHeader", &[]).unwrap();
        assert_eq!(w.passing_tabs(), ["Header & Footer"]);
        w.use_tool("insert.closeHeader", &[]).unwrap();
        w.edit(&Edit::named("table:2x2").unwrap()).unwrap();
        assert_eq!(w.passing_tabs(), ["Table Design", "Table Layout"]);

        let mut d = Deck::open("a.pptx", &blank(Kind::PowerPoint, false).unwrap()).unwrap();
        assert_eq!(d.passing_tabs(), none);
        d.act("table:2x2").unwrap();
        assert_eq!(d.passing_tabs(), ["Table Design", "Table Layout"]);
        d.act("text-box").unwrap();
        assert_eq!(d.passing_tabs(), ["Shape Format"]);
        d.use_tool("view.slideMaster", &[]).unwrap();
        assert_eq!(d.passing_tabs(), ["Slide Master"]);

        let mut b = Book::blank(false);
        assert_eq!(b.passing_tabs(), none);
        b.enter("1").unwrap();
        b.act("chart:pie").unwrap();
        let chart = b.objects().first().map(|o| o.id);
        b.choose(chart);
        assert_eq!(b.passing_tabs(), ["Chart Design"]);
        b.choose(None);
        b.act("table").unwrap();
        assert_eq!(b.passing_tabs(), ["Table Design"]);
    }

    /// Every tab but the passing ones is one that Microsoft Office has.
    #[test]
    fn tools_are_where_office_has_them() {
        let known = [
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
            "File",
        ];
        for tool in [Word::tools(), Deck::tools(), Book::tools()].concat() {
            let tab = tool.tab.as_str();
            assert!(
                known.contains(&tab) || super::PASSING.contains(&tab),
                "{}: {tab}",
                tool.id
            );
        }
    }
}
