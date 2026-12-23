//! Tools that change a file's structure rather than its pages' drawing:
//! bookmarks, viewer preferences and compression. They work on the file's
//! bytes with lopdf, because PDFium cannot write these parts.

use std::collections::{BTreeMap, HashSet};

use lopdf::{Dictionary, Object, ObjectId, SaveOptions};

use crate::{PdfError, Result};

pub(crate) fn fail(e: impl Into<Box<dyn std::error::Error>>) -> PdfError {
    crate::told::working(e)
}

pub(crate) fn load(bytes: &[u8]) -> Result<lopdf::Document> {
    let doc = lopdf::Document::load_mem(bytes).map_err(crate::told::opening)?;
    if doc.is_encrypted() {
        return Err(PdfError::Open(
            "the file has a password; unlock it first".into(),
        ));
    }
    Ok(doc)
}

pub(crate) fn write(doc: &mut lopdf::Document) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(fail)?;
    Ok(out)
}

/// Decodes a PDF text string: UTF-16 with a byte-order mark, UTF-8 with
/// one, or PDFDocEncoding (read as Latin-1, which matches it for letters).
pub(crate) fn text_string(bytes: &[u8]) -> String {
    let utf16 = |be: bool| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| {
                if be {
                    u16::from_be_bytes([c[0], c[1]])
                } else {
                    u16::from_le_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFE, 0xFF, ..] => utf16(true),
        [0xFF, 0xFE, ..] => utf16(false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

// ---------------------------------------------------------------- bookmarks

/// One entry of the bookmark list (the file's outline).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    /// Nesting level, 1 for the top.
    pub level: usize,
    /// The text shown.
    pub title: String,
    /// The page it opens (from 1), or 0 when it points nowhere this tool
    /// understands (a web link, a script).
    pub page: usize,
}

/// Bookmarks deeper than this are cut off (a guard against broken files).
const MAX_DEPTH: usize = 32;

/// Reads the bookmark list, in order, children after their parent.
pub fn bookmarks(bytes: &[u8]) -> Result<Vec<Bookmark>> {
    let doc = load(bytes)?;
    let pages: BTreeMap<ObjectId, usize> = doc
        .get_pages()
        .into_iter()
        .map(|(n, id)| (id, n as usize))
        .collect();
    Ok(items(&doc, &pages).into_iter().map(|(_, b)| b).collect())
}

/// The outline's entries with their objects, as [`bookmarks`] lists them.
fn items(doc: &lopdf::Document, pages: &BTreeMap<ObjectId, usize>) -> Vec<(ObjectId, Bookmark)> {
    let mut out = Vec::new();
    let Ok(catalog) = doc.catalog() else {
        return out;
    };
    let Some(first) = catalog
        .get(b"Outlines")
        .ok()
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok())
        .and_then(|d| d.get(b"First").ok())
        .and_then(|o| o.as_reference().ok())
    else {
        return out;
    };
    let mut seen = HashSet::new();
    walk(doc, pages, first, 1, &mut seen, &mut out);
    out
}

fn walk(
    doc: &lopdf::Document,
    pages: &BTreeMap<ObjectId, usize>,
    first: ObjectId,
    level: usize,
    seen: &mut HashSet<ObjectId>,
    out: &mut Vec<(ObjectId, Bookmark)>,
) {
    if level > MAX_DEPTH {
        return;
    }
    let mut next = Some(first);
    while let Some(id) = next {
        if !seen.insert(id) {
            return;
        }
        let Ok(item) = doc.get_dictionary(id) else {
            return;
        };
        let title = item
            .get(b"Title")
            .ok()
            .and_then(|t| doc.dereference(t).ok())
            .and_then(|(_, t)| t.as_str().ok())
            .map(text_string)
            .unwrap_or_default();
        let mark = Bookmark {
            level,
            title: title.trim().to_string(),
            page: target_page(doc, pages, item).unwrap_or(0),
        };
        out.push((id, mark));
        if let Ok(child) = item.get(b"First").and_then(Object::as_reference) {
            walk(doc, pages, child, level + 1, seen, out);
        }
        next = item.get(b"Next").and_then(Object::as_reference).ok();
    }
}

/// The page an outline item opens: its `Dest`, or a `GoTo` action's `D`.
pub(crate) fn target_page(
    doc: &lopdf::Document,
    pages: &BTreeMap<ObjectId, usize>,
    item: &Dictionary,
) -> Option<usize> {
    let dest = match item.get(b"Dest") {
        Ok(d) => d,
        Err(_) => {
            let (_, action) = doc.dereference(item.get(b"A").ok()?).ok()?;
            let action = action.as_dict().ok()?;
            if action.get(b"S").and_then(Object::as_name).ok()? != b"GoTo" {
                return None;
            }
            action.get(b"D").ok()?
        }
    };
    let dest = resolve_named(doc, dest, 0)?;
    let first = dest.as_array().ok()?.first()?;
    match first {
        Object::Reference(id) => pages.get(id).copied(),
        // Some writers give a page index (from 0) instead of a reference.
        Object::Integer(i) => usize::try_from(*i).ok().map(|i| i + 1),
        _ => None,
    }
}

/// Follows a named destination (a name or string) to its array.
pub(crate) fn resolve_named<'a>(
    doc: &'a lopdf::Document,
    dest: &'a Object,
    depth: u8,
) -> Option<&'a Object> {
    if depth > 4 {
        return None;
    }
    let (_, dest) = doc.dereference(dest).ok()?;
    let found = match dest {
        Object::Array(_) => return Some(dest),
        Object::Dictionary(d) => return resolve_named(doc, d.get(b"D").ok()?, depth + 1),
        Object::Name(name) => {
            let dests = doc.catalog().ok()?.get(b"Dests").ok()?;
            let (_, dests) = doc.dereference(dests).ok()?;
            dests.as_dict().ok()?.get(name).ok()?
        }
        Object::String(name, _) => {
            let names = doc.catalog().ok()?.get(b"Names").ok()?;
            let (_, names) = doc.dereference(names).ok()?;
            let tree = names.as_dict().ok()?.get(b"Dests").ok()?;
            find_in_name_tree(doc, tree, name, 0)?
        }
        _ => return None,
    };
    resolve_named(doc, found, depth + 1)
}

fn find_in_name_tree<'a>(
    doc: &'a lopdf::Document,
    node: &'a Object,
    key: &[u8],
    depth: u8,
) -> Option<&'a Object> {
    if depth > 16 {
        return None;
    }
    let (_, node) = doc.dereference(node).ok()?;
    let node = node.as_dict().ok()?;
    if let Ok(names) = node.get(b"Names").and_then(Object::as_array) {
        for pair in names.chunks_exact(2) {
            let (_, name) = doc.dereference(&pair[0]).ok()?;
            if name.as_str().ok() == Some(key) {
                return Some(&pair[1]);
            }
        }
    }
    if let Ok(kids) = node.get(b"Kids").and_then(Object::as_array) {
        for kid in kids {
            if let Some(found) = find_in_name_tree(doc, kid, key, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

/// Replaces the bookmark list. An empty list removes all bookmarks. Those
/// that were there before keep where exactly they go: a place in the page,
/// a web page, or nowhere (page 0). Levels that jump (1 then 3) are treated
/// as one step deeper.
pub fn set_bookmarks(bytes: &[u8], list: &[Bookmark]) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let pages = doc.get_pages();
    let last = pages.len();
    if last == 0 {
        return Err(fail("the file has no pages"));
    }
    if let Some(b) = list.iter().find(|b| b.page > last) {
        return Err(PdfError::NoSuchPage {
            page: b.page,
            pages: last,
        });
    }
    let numbers: BTreeMap<ObjectId, usize> =
        pages.iter().map(|(n, id)| (*id, *n as usize)).collect();
    let mut before: Vec<Option<(Bookmark, Dictionary)>> = items(&doc, &numbers)
        .into_iter()
        .filter_map(|(id, b)| Some(Some((b, doc.get_dictionary(id).ok()?.clone()))))
        .collect();
    let kept = keep(&mut before, list);
    doc.catalog_mut().map_err(fail)?.remove(b"Outlines");
    // Parents on the way down: (level, lopdf's bookmark id).
    let mut stack: Vec<(usize, u32)> = Vec::new();
    for b in list {
        while stack.last().is_some_and(|&(level, _)| level >= b.level) {
            stack.pop();
        }
        let page_id = pages[&(b.page.max(1) as u32)];
        let entry = lopdf::Bookmark::new(b.title.trim().to_string(), [0.0; 3], 0, page_id);
        let id = doc.add_bookmark(entry, stack.last().map(|&(_, id)| id));
        stack.push((b.level, id));
    }
    if let Some(outline) = doc.build_outline() {
        let catalog = doc.catalog_mut().map_err(fail)?;
        catalog.set("Outlines", outline);
        if catalog.get(b"PageMode").is_err() {
            catalog.set("PageMode", Object::Name(b"UseOutlines".to_vec()));
        }
        let made: Vec<ObjectId> = items(&doc, &numbers)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for ((id, b), old) in made.into_iter().zip(list).zip(kept) {
            let item = doc.get_dictionary_mut(id).map_err(fail)?;
            if old.is_some() || b.page == 0 {
                item.remove(b"Dest");
                item.remove(b"A");
            }
            for key in [&b"Dest"[..], b"A", b"C", b"F"] {
                if let Some(value) = old.as_ref().and_then(|o| o.get(key).ok()) {
                    item.set(key, value.clone());
                }
            }
        }
    }
    doc.prune_objects();
    write(&mut doc)
}

/// The old entry each new one stands for: the same words and page, else,
/// for one that goes to no page, the next such one.
fn keep(
    before: &mut [Option<(Bookmark, Dictionary)>],
    list: &[Bookmark],
) -> Vec<Option<Dictionary>> {
    let mut take = |fits: &dyn Fn(&Bookmark) -> bool| {
        before
            .iter_mut()
            .find(|o| o.as_ref().is_some_and(|(old, _)| fits(old)))
            .and_then(Option::take)
            .map(|(_, item)| item)
    };
    let mut kept: Vec<Option<Dictionary>> = list
        .iter()
        .map(|b| take(&|old| old.page == b.page && old.title == b.title.trim()))
        .collect();
    for (b, kept) in list.iter().zip(&mut kept) {
        if b.page == 0 && kept.is_none() {
            *kept = take(&|old| old.page == 0);
        }
    }
    kept
}

/// Writes bookmarks as editable text: one per line, the page number, a
/// space, then the title; two spaces of indent per level below the top.
/// Page 0 is one that goes elsewhere, such as to a web page.
pub fn format_bookmarks(list: &[Bookmark]) -> String {
    let mut out = String::new();
    for b in list {
        out.push_str(&"  ".repeat(b.level.saturating_sub(1)));
        out.push_str(&format!("{} {}\n", b.page, b.title));
    }
    out
}

/// Reads the text [`format_bookmarks`] writes. A tab counts as one level;
/// Arabic-Indic page numbers are accepted. Blank lines are skipped.
pub fn parse_bookmarks(text: &str) -> std::result::Result<Vec<Bookmark>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let mut indent = 0;
        for c in line.chars() {
            match c {
                ' ' => indent += 1,
                '\t' => indent += 2,
                _ => break,
            }
        }
        let body = line.trim();
        let (number, title) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        let page: usize = hc_core::digits::western(number)
            .parse()
            .map_err(|_| format!("line {}: start with the page number, then the title", n + 1))?;
        let title = title.trim();
        out.push(Bookmark {
            level: indent / 2 + 1,
            title: title.to_string(),
            page,
        });
    }
    Ok(out)
}

// ------------------------------------------------------- viewer preferences

/// How pages are laid out when the file opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// One page at a time.
    SinglePage,
    /// One column, scrolling.
    Continuous,
    /// Two pages side by side, first page alone (like a book).
    Facing,
    /// Two columns, scrolling, first page alone.
    FacingContinuous,
}

impl Layout {
    /// All layouts, in menu order.
    pub const ALL: [Layout; 4] = [
        Layout::SinglePage,
        Layout::Continuous,
        Layout::Facing,
        Layout::FacingContinuous,
    ];

    /// The command-line name.
    pub fn name(self) -> &'static str {
        match self {
            Layout::SinglePage => "single",
            Layout::Continuous => "continuous",
            Layout::Facing => "facing",
            Layout::FacingContinuous => "facing-continuous",
        }
    }

    fn pdf(self) -> &'static [u8] {
        match self {
            Layout::SinglePage => b"SinglePage",
            Layout::Continuous => b"OneColumn",
            Layout::Facing => b"TwoPageRight",
            Layout::FacingContinuous => b"TwoColumnRight",
        }
    }

    fn from_pdf(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"SinglePage" => Layout::SinglePage,
            b"OneColumn" => Layout::Continuous,
            b"TwoPageLeft" | b"TwoPageRight" => Layout::Facing,
            b"TwoColumnLeft" | b"TwoColumnRight" => Layout::FacingContinuous,
            _ => return None,
        })
    }
}

/// What the viewer shows beside the pages when the file opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// Pages only.
    None,
    /// The bookmark list.
    Bookmarks,
    /// Page thumbnails.
    Thumbnails,
    /// Full screen, no panels or toolbars.
    FullScreen,
}

impl Panel {
    /// All choices, in menu order.
    pub const ALL: [Panel; 4] = [
        Panel::None,
        Panel::Bookmarks,
        Panel::Thumbnails,
        Panel::FullScreen,
    ];

    /// The command-line name.
    pub fn name(self) -> &'static str {
        match self {
            Panel::None => "none",
            Panel::Bookmarks => "bookmarks",
            Panel::Thumbnails => "thumbnails",
            Panel::FullScreen => "full-screen",
        }
    }

    fn pdf(self) -> &'static [u8] {
        match self {
            Panel::None => b"UseNone",
            Panel::Bookmarks => b"UseOutlines",
            Panel::Thumbnails => b"UseThumbs",
            Panel::FullScreen => b"FullScreen",
        }
    }

    fn from_pdf(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"UseNone" => Panel::None,
            b"UseOutlines" => Panel::Bookmarks,
            b"UseThumbs" => Panel::Thumbnails,
            b"FullScreen" => Panel::FullScreen,
            _ => return None,
        })
    }
}

/// How other PDF viewers should open the file. `None` and `false` mean
/// "the viewer's own default".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewerPrefs {
    /// Page to open on (from 1).
    pub open_page: Option<usize>,
    /// Page layout.
    pub layout: Option<Layout>,
    /// Panel shown beside the pages.
    pub panel: Option<Panel>,
    /// Size the window to the first page.
    pub fit_window: bool,
    /// Put the window in the middle of the screen.
    pub center_window: bool,
    /// Hide the viewer's toolbar.
    pub hide_toolbar: bool,
    /// Hide the viewer's menu bar.
    pub hide_menubar: bool,
    /// Show the document title, not the file name, in the title bar.
    pub show_title: bool,
    /// Pages read right to left (Arabic books): facing pages are swapped.
    pub right_to_left: bool,
}

impl Layout {
    /// Looks a layout up by its command-line name.
    pub fn from_name(name: &str) -> Option<Self> {
        Layout::ALL.into_iter().find(|l| l.name() == name)
    }
}

impl Panel {
    /// Looks a panel up by its command-line name.
    pub fn from_name(name: &str) -> Option<Self> {
        Panel::ALL.into_iter().find(|p| p.name() == name)
    }
}

const FLAGS: [&[u8]; 5] = [
    b"FitWindow",
    b"CenterWindow",
    b"HideToolbar",
    b"HideMenubar",
    b"DisplayDocTitle",
];

/// Reads the viewer preferences stored in a file.
pub fn viewer_prefs(bytes: &[u8]) -> Result<ViewerPrefs> {
    let doc = load(bytes)?;
    let catalog = doc.catalog().map_err(fail)?;
    let name = |key: &[u8]| catalog.get(key).and_then(Object::as_name).ok();
    let mut p = ViewerPrefs {
        layout: name(b"PageLayout").and_then(Layout::from_pdf),
        panel: name(b"PageMode").and_then(Panel::from_pdf),
        ..ViewerPrefs::default()
    };
    if let Ok(action) = catalog.get(b"OpenAction") {
        let pages: BTreeMap<ObjectId, usize> = doc
            .get_pages()
            .into_iter()
            .map(|(n, id)| (id, n as usize))
            .collect();
        let mut holder = Dictionary::new();
        holder.set("Dest", action.clone());
        p.open_page = target_page(&doc, &pages, &holder).or_else(|| {
            let mut a = Dictionary::new();
            a.set("A", action.clone());
            target_page(&doc, &pages, &a)
        });
    }
    if let Some(vp) = catalog
        .get(b"ViewerPreferences")
        .ok()
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok())
    {
        let flag = |key: &[u8]| vp.get(key).and_then(Object::as_bool).unwrap_or(false);
        p.fit_window = flag(FLAGS[0]);
        p.center_window = flag(FLAGS[1]);
        p.hide_toolbar = flag(FLAGS[2]);
        p.hide_menubar = flag(FLAGS[3]);
        p.show_title = flag(FLAGS[4]);
        p.right_to_left = vp.get(b"Direction").and_then(Object::as_name).ok() == Some(b"R2L");
    }
    Ok(p)
}

/// Stores viewer preferences. Choices left at `None` remove the file's own
/// setting; an open page past the end opens the last page.
pub fn set_viewer_prefs(bytes: &[u8], p: &ViewerPrefs) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let pages = doc.get_pages();
    let open_target = p
        .open_page
        .map(|n| pages[&(n.clamp(1, pages.len().max(1)) as u32)]);
    let mut vp = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"ViewerPreferences").ok())
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok().cloned())
        .unwrap_or_default();
    let values = [
        p.fit_window,
        p.center_window,
        p.hide_toolbar,
        p.hide_menubar,
        p.show_title,
    ];
    for (key, on) in FLAGS.iter().zip(values) {
        if on {
            vp.set(*key, true);
        } else {
            vp.remove(key);
        }
    }
    if p.right_to_left {
        vp.set("Direction", Object::Name(b"R2L".to_vec()));
    } else {
        vp.remove(b"Direction");
    }
    let catalog = doc.catalog_mut().map_err(fail)?;
    match p.layout {
        Some(l) => catalog.set("PageLayout", Object::Name(l.pdf().to_vec())),
        None => {
            catalog.remove(b"PageLayout");
        }
    }
    match p.panel {
        Some(m) => catalog.set("PageMode", Object::Name(m.pdf().to_vec())),
        None => {
            catalog.remove(b"PageMode");
        }
    }
    if let Some(page) = open_target {
        catalog.set(
            "OpenAction",
            vec![Object::Reference(page), Object::Name(b"Fit".to_vec())],
        );
    }
    if vp.is_empty() {
        catalog.remove(b"ViewerPreferences");
    } else {
        catalog.set("ViewerPreferences", vp);
    }
    write(&mut doc)
}

// -------------------------------------------------------------- compression

/// How hard [`compress`] tries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    /// Nothing that changes how the file looks: packs the file's parts and
    /// drops unused ones.
    Lossless,
    /// Also re-saves large pictures as JPEG, quality 80, at most 150 dpi.
    Balanced,
    /// Pictures at JPEG quality 60, at most 100 dpi.
    Strong,
}

impl Strength {
    /// All strengths, in menu order.
    pub const ALL: [Strength; 3] = [Strength::Lossless, Strength::Balanced, Strength::Strong];

    /// The command-line name.
    pub fn name(self) -> &'static str {
        match self {
            Strength::Lossless => "lossless",
            Strength::Balanced => "balanced",
            Strength::Strong => "strong",
        }
    }

    /// Looks a strength up by its command-line name.
    pub fn from_name(name: &str) -> Option<Self> {
        Strength::ALL.into_iter().find(|s| s.name() == name)
    }

    /// JPEG quality and the most dots per inch kept; `None` for lossless.
    fn pictures(self) -> Option<(u8, f32)> {
        match self {
            Strength::Lossless => None,
            Strength::Balanced => Some((80, 150.0)),
            Strength::Strong => Some((60, 100.0)),
        }
    }
}

/// What [`compress`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressReport {
    /// Size of the file before, in bytes.
    pub before: usize,
    /// Size after, in bytes. Never more than `before`: when nothing helps,
    /// the original bytes are returned.
    pub after: usize,
    /// How many pictures were made smaller.
    pub pictures: usize,
}

/// Makes a file smaller. Pictures are only ever replaced by smaller ones;
/// their size limit assumes a picture fills at most the largest page.
pub fn compress(bytes: &[u8], strength: Strength) -> Result<(Vec<u8>, CompressReport)> {
    let mut doc = load(bytes)?;
    let mut pictures = 0;
    if let Some((quality, dpi)) = strength.pictures() {
        let longest = largest_page_side(&doc).unwrap_or(842.0);
        let max_px = (longest / 72.0 * dpi).round().max(256.0) as u32;
        let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
        let all = ids.len();
        for (i, id) in ids.into_iter().enumerate() {
            crate::step(i, all)?;
            if let Some(Object::Stream(stream)) = doc.objects.get_mut(&id)
                && shrink_picture(stream, quality, max_px)
            {
                pictures += 1;
            }
        }
    }
    doc.delete_zero_length_streams();
    doc.prune_objects();
    doc.compress();
    doc.renumber_objects();
    let mut out = Vec::new();
    let options = SaveOptions::builder()
        .use_object_streams(true)
        .use_xref_streams(true)
        .build();
    doc.save_with_options(&mut out, options).map_err(fail)?;
    let report = CompressReport {
        before: bytes.len(),
        after: out.len().min(bytes.len()),
        pictures: if out.len() < bytes.len() { pictures } else { 0 },
    };
    if out.len() >= bytes.len() {
        return Ok((bytes.to_vec(), report));
    }
    Ok((out, report))
}

fn largest_page_side(doc: &lopdf::Document) -> Option<f32> {
    let mut longest: f32 = 0.0;
    for id in doc.get_pages().values() {
        // MediaBox may be inherited from the page tree.
        let mut node = doc.get_dictionary(*id).ok();
        let mut hops = 0;
        while let Some(d) = node {
            if let Ok(b) = d.get(b"MediaBox").and_then(Object::as_array) {
                let n: Vec<f32> = b.iter().filter_map(|v| v.as_float().ok()).collect();
                if n.len() == 4 {
                    longest = longest.max((n[2] - n[0]).abs()).max((n[3] - n[1]).abs());
                }
                break;
            }
            hops += 1;
            node = d
                .get(b"Parent")
                .and_then(Object::as_reference)
                .ok()
                .filter(|_| hops < 32)
                .and_then(|p| doc.get_dictionary(p).ok());
        }
    }
    (longest > 0.0).then_some(longest)
}

/// Re-saves one picture as a smaller JPEG when that helps. Pictures it does
/// not fully understand (masks, palettes, CMYK, odd bit depths, decode
/// arrays) are left alone.
fn shrink_picture(stream: &mut lopdf::Stream, quality: u8, max_px: u32) -> bool {
    let dict = &stream.dict;
    if dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Image")
        || dict
            .get(b"ImageMask")
            .and_then(Object::as_bool)
            .unwrap_or(false)
        || dict.has(b"Decode")
        || dict.has(b"Mask")
        || dict.get(b"BitsPerComponent").and_then(Object::as_i64).ok() != Some(8)
    {
        return false;
    }
    let channels = match dict.get(b"ColorSpace") {
        Ok(Object::Name(n)) if n == b"DeviceRGB" => 3,
        Ok(Object::Name(n)) if n == b"DeviceGray" => 1,
        _ => return false,
    };
    let (Ok(w), Ok(h)) = (
        dict.get(b"Width").and_then(Object::as_i64),
        dict.get(b"Height").and_then(Object::as_i64),
    ) else {
        return false;
    };
    let (Ok(w), Ok(h)) = (u32::try_from(w), u32::try_from(h)) else {
        return false;
    };
    let filters: Vec<Vec<u8>> = stream
        .filters()
        .map(|f| f.into_iter().map(<[u8]>::to_vec).collect())
        .unwrap_or_default();
    let picture = match filters.as_slice() {
        [f] if f == b"DCTDecode" => {
            match image::load_from_memory_with_format(&stream.content, image::ImageFormat::Jpeg) {
                Ok(p) => p,
                Err(_) => return false,
            }
        }
        [] | [_] => {
            if let [f] = filters.as_slice()
                && f != b"FlateDecode"
            {
                return false;
            }
            let Ok(raw) = stream.decompressed_content() else {
                return false;
            };
            let expected = w as usize * h as usize * channels;
            if raw.len() < expected {
                return false;
            }
            let raw = raw[..expected].to_vec();
            let made = if channels == 3 {
                image::RgbImage::from_raw(w, h, raw).map(image::DynamicImage::ImageRgb8)
            } else {
                image::GrayImage::from_raw(w, h, raw).map(image::DynamicImage::ImageLuma8)
            };
            match made {
                Some(p) => p,
                None => return false,
            }
        }
        _ => return false,
    };
    // Small pictures (icons, logos) are not worth the loss.
    if u64::from(w) * u64::from(h) < 64 * 64 {
        return false;
    }
    let picture = if w.max(h) > max_px {
        picture.resize(max_px, max_px, image::imageops::FilterType::Triangle)
    } else {
        picture
    };
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    let encoded = if channels == 3 {
        encoder.encode_image(&picture.to_rgb8())
    } else {
        encoder.encode_image(&picture.to_luma8())
    };
    if encoded.is_err() || out.len() * 10 >= stream.content.len() * 9 {
        return false;
    }
    let (nw, nh) = (picture.width(), picture.height());
    stream
        .dict
        .set("Filter", Object::Name(b"DCTDecode".to_vec()));
    stream.dict.remove(b"DecodeParms");
    stream.dict.set("Width", i64::from(nw));
    stream.dict.set("Height", i64::from(nh));
    stream.set_content(out);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_strings_decode() {
        assert_eq!(text_string(b"Intro"), "Intro");
        assert_eq!(text_string(&[0xFE, 0xFF, 0x06, 0x45, 0x06, 0x2A]), "مت");
        assert_eq!(text_string(&[0xEF, 0xBB, 0xBF, b'a']), "a");
        assert_eq!(text_string(&[0xE9]), "é");
    }

    #[test]
    fn bookmark_text_round_trips() {
        let list = vec![
            Bookmark {
                level: 1,
                title: "Introduction".into(),
                page: 1,
            },
            Bookmark {
                level: 2,
                title: "المقدمة 2".into(),
                page: 3,
            },
            Bookmark {
                level: 1,
                title: "Results".into(),
                page: 10,
            },
        ];
        let text = format_bookmarks(&list);
        assert_eq!(parse_bookmarks(&text).unwrap(), list);
        // Arabic-Indic page numbers and tabs.
        let parsed = parse_bookmarks("١٢ الفصل\n\t٣ قسم\n\n").unwrap();
        assert_eq!(parsed[0].page, 12);
        assert_eq!(parsed[1].level, 2);
        assert!(parse_bookmarks("Intro 3").is_err());
        assert_eq!(parse_bookmarks("3").unwrap()[0].title, "");
    }

    #[test]
    fn names_round_trip() {
        for l in Layout::ALL {
            assert_eq!(Layout::from_name(l.name()), Some(l));
            assert_eq!(Layout::from_pdf(l.pdf()), Some(l));
        }
        for p in Panel::ALL {
            assert_eq!(Panel::from_name(p.name()), Some(p));
            assert_eq!(Panel::from_pdf(p.pdf()), Some(p));
        }
        for s in Strength::ALL {
            assert_eq!(Strength::from_name(s.name()), Some(s));
        }
    }
}
