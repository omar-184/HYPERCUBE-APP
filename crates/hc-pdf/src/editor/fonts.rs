//! The fonts changed text is written with.
//!
//! Each letter takes the first of these that has it: the font the page
//! already uses for this text, a font of the same name on this computer
//! (put into the file with only the letters used), one of the fonts every
//! PDF reader has, and the fonts the app carries for Arabic and signs.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use fontdb::{Database, Source, Weight};
use rustybuzz::ttf_parser::{self, Permissions, Tag};
use rustybuzz::{Direction, Face, Feature, UnicodeBuffer};

use crate::{PdfError, Result};

/// A font file, and which of the fonts in it.
#[derive(Clone)]
pub(crate) struct File {
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    index: u32,
    /// Its family, to tell the reader.
    pub family: String,
}

impl File {
    pub fn face(&self) -> Option<Face<'_>> {
        Face::from_slice((*self.data).as_ref(), self.index)
    }

    /// A font the app carries.
    pub fn carried(data: &'static [u8], family: &str) -> File {
        File {
            data: Arc::new(data),
            index: 0,
            family: family.into(),
        }
    }
}

fn database() -> &'static Database {
    static FONTS: OnceLock<Database> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = Database::new();
        if cfg!(target_os = "android") {
            db.load_fonts_dir("/system/fonts");
        } else {
            db.load_system_fonts();
        }
        db
    })
}

/// The font families on this computer, in the order of the alphabet.
pub fn families() -> Vec<String> {
    let mut out: Vec<String> = (database().faces())
        .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
        .filter(|n| !n.starts_with('.'))
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out.dedup();
    out
}

/// A font's name for comparing: "ABCDEF+TimesNewRomanPS-BoldMT" and
/// "Times New Roman" are one family.
pub(crate) fn plain_name(name: &str) -> String {
    let name = without_mark(name);
    let base = name.split([',', '-']).next().unwrap_or(name);
    let mut plain: String = base
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    for end in ["mt", "ps", "regular", "italic", "oblique", "bold"] {
        while let Some(cut) = plain.strip_suffix(end)
            && cut.len() > 2
        {
            plain = cut.to_string();
        }
    }
    plain
}

/// A font name without the mark of a part of a font ("ABCDEF+").
pub(crate) fn without_mark(name: &str) -> &str {
    match name.split_once('+') {
        Some((mark, rest)) if mark.len() == 6 && mark.bytes().all(|b| b.is_ascii_uppercase()) => {
            rest
        }
        _ => name,
    }
}

/// Whether the file only has some letters of the font.
pub(crate) fn is_part(name: &str) -> bool {
    without_mark(name).len() != name.len()
}

/// A family as people write it: "TimesNewRomanPSMT" is "Times New Roman"
/// when this computer knows it.
pub(crate) fn family_name(name: &str) -> String {
    static KNOWN: OnceLock<HashMap<String, String>> = OnceLock::new();
    let known = KNOWN.get_or_init(|| {
        let mut out: HashMap<String, String> = [
            ("timesnewroman", "Times New Roman"),
            ("times", "Times"),
            ("helvetica", "Helvetica"),
            ("couriernew", "Courier New"),
            ("arial", "Arial"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .into();
        for name in families() {
            out.entry(plain_name(&name)).or_insert(name);
        }
        out
    });
    let plain = plain_name(name);
    known.get(&plain).cloned().unwrap_or_else(|| {
        let name = without_mark(name);
        let base = name.split([',', '-']).next().unwrap_or(name);
        if base.is_empty() {
            "?".into()
        } else {
            base.into()
        }
    })
}

/// Finds a font on this computer that may be put into files.
pub(crate) fn on_this_computer(family: &str, bold: bool, italic: bool) -> Option<File> {
    type Key = (String, bool, bool);
    static FOUND: OnceLock<std::sync::Mutex<HashMap<Key, Option<File>>>> = OnceLock::new();
    let wanted = plain_name(family);
    let key = (wanted.clone(), bold, italic);
    let mut found = (FOUND.get_or_init(Default::default).lock())
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (found.entry(key))
        .or_insert_with(|| {
            // The fonts every reader has are not on every computer under
            // their names, and in a file they have Latin letters only.
            let twin = match wanted.as_str() {
                "helvetica" => Some("arial"),
                "times" => Some("timesnewroman"),
                "courier" => Some("couriernew"),
                _ => None,
            };
            look_for(&wanted, bold, italic).or_else(|| look_for(twin?, bold, italic))
        })
        .clone()
}

fn look_for(wanted: &str, bold: bool, italic: bool) -> Option<File> {
    let db = database();
    let mut faces: Vec<_> = (db.faces())
        .filter(|f| f.families.iter().any(|(n, _)| plain_name(n) == wanted))
        .filter(|f| (f.weight >= Weight::SEMIBOLD) == bold)
        .filter(|f| (f.style != fontdb::Style::Normal) == italic)
        .collect();
    let ideal = if bold { 700 } else { 400 };
    faces.sort_by_key(|f| {
        (
            f.weight.0.abs_diff(ideal),
            f.stretch != fontdb::Stretch::Normal,
        )
    });
    faces.into_iter().find_map(|f| {
        let data = match &f.source {
            Source::Binary(data) => data.clone(),
            Source::File(path) => Arc::new(std::fs::read(path).ok()?),
            #[allow(unreachable_patterns)]
            _ => return None,
        };
        let file = File {
            data,
            index: f.index,
            family: f.families.first()?.0.clone(),
        };
        may_embed(&file.face()?).then_some(file)
    })
}

/// Whether a font has the kind of letters the PDF engine can put into a
/// file, and its maker allows that.
fn may_embed(face: &Face) -> bool {
    let has = |tag: &[u8; 4]| face.raw_face().table(Tag::from_bytes(tag)).is_some();
    has(b"glyf")
        && face.is_subsetting_allowed()
        && !matches!(face.permissions(), Some(Permissions::Restricted))
}

/// A shape to draw: the glyph, the letters it stands for (none for a mark
/// drawn apart), where it stands and how far the pen moves, in sizes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Glyph {
    pub id: u16,
    pub letters: String,
    /// The first of its letters, counted in the text.
    pub first: usize,
    pub at: f32,
    pub advance: f32,
}

/// Shapes `text` with a font, from the left as seen.
pub(crate) fn shape(face: &Face, text: &str, rtl: bool) -> Vec<Glyph> {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_direction(if rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();
    // Left to right, each letter stays a shape of its own, so that a word
    // can be found and changed again.
    let single = [
        Feature::new(Tag::from_bytes(b"liga"), 0, ..),
        Feature::new(Tag::from_bytes(b"clig"), 0, ..),
        Feature::new(Tag::from_bytes(b"dlig"), 0, ..),
    ];
    let out = rustybuzz::shape(face, if rtl { &[] } else { &single }, buffer);
    let (infos, places) = (out.glyph_infos(), out.glyph_positions());
    let mut starts: Vec<usize> = infos.iter().map(|i| i.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    // The widest shape of a group carries its letters.
    let mut body: BTreeMap<u32, (usize, i32)> = BTreeMap::new();
    for (i, (info, place)) in infos.iter().zip(places).enumerate() {
        let widest = body.entry(info.cluster).or_insert((i, place.x_advance));
        if place.x_advance > widest.1 {
            *widest = (i, place.x_advance);
        }
    }
    let scale = 1.0 / face.units_per_em() as f32;
    let mut pen = 0.0;
    (infos.iter().zip(places).enumerate())
        .map(|(i, (info, place))| {
            let from = info.cluster as usize;
            let to = starts.iter().copied().find(|&s| s > from);
            let letters = if body[&info.cluster].0 == i {
                text[from..to.unwrap_or(text.len())].to_string()
            } else {
                String::new()
            };
            let at = pen + place.x_offset as f32 * scale;
            pen += place.x_advance as f32 * scale;
            Glyph {
                id: info.glyph_id as u16,
                letters,
                first: text[..from].chars().count(),
                at,
                advance: place.x_advance as f32 * scale,
            }
        })
        .collect()
}

/// A font file being put into a PDF: a code for each shape and the letters
/// it stands for.
#[derive(Default)]
pub(crate) struct Codes {
    codes: BTreeMap<(u16, String), u16>,
    order: Vec<(u16, String)>,
}

impl Codes {
    /// The code of a shape. Codes count from 1; 0 is the empty box.
    pub fn code(&mut self, glyph: &Glyph) -> u32 {
        let key = (glyph.id, glyph.letters.clone());
        let order = &mut self.order;
        let code = *self.codes.entry(key).or_insert_with_key(|key| {
            order.push(key.clone());
            u16::try_from(order.len()).unwrap_or(0)
        });
        u32::from(code)
    }

    /// The font with only the shapes used, its map from codes to letters,
    /// and its map from codes to shapes.
    pub fn finish(&self, file: &File) -> Result<(Vec<u8>, String, Vec<u8>)> {
        let mut kept = subsetter::GlyphRemapper::new();
        let mut shapes = vec![0, 0];
        for (glyph, _) in &self.order {
            shapes.extend(kept.remap(*glyph).to_be_bytes());
        }
        let font = subsetter::subset((*file.data).as_ref(), file.index, &kept).map_err(|e| {
            PdfError::Invalid(format!("the font {} cannot be used: {e}", file.family))
        })?;
        let letters = self.to_unicode();
        Ok((marked(font, letters.as_bytes()), letters, shapes))
    }

    fn to_unicode(&self) -> String {
        let mut out = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        for (n, chunk) in self.order.chunks(100).enumerate() {
            out.push_str(&format!("{} beginbfchar\n", chunk.len()));
            for (i, (_, letters)) in chunk.iter().enumerate() {
                // A mark drawn apart stands for nothing.
                let one = crate::joined::one_code(letters).map(String::from);
                let letters = match letters.as_str() {
                    "" => "\u{200b}",
                    l => one.as_deref().unwrap_or(l),
                };
                let letters: String = (letters.encode_utf16())
                    .map(|u| format!("{u:04X}"))
                    .collect();
                out.push_str(&format!("<{:04X}> <{letters}>\n", n * 100 + i + 1));
            }
            out.push_str("endbfchar\n");
        }
        out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        out
    }
}

/// The font under a name of its own, such as "ABCDEF+Carlito", as the PDF
/// standard asks for a font with only some letters. PDFium takes two fonts
/// of one name on a page for one font, and draws one with the other's codes.
fn marked(font: Vec<u8>, letters: &[u8]) -> Vec<u8> {
    renamed(&font, letters).unwrap_or(font)
}

fn renamed(font: &[u8], letters: &[u8]) -> Option<Vec<u8>> {
    let raw = ttf_parser::RawFace::parse(font, 0).ok()?;
    let face = ttf_parser::Face::parse(font, 0).ok()?;
    let named = |id: u16| {
        (face.names().into_iter())
            .filter(|n| n.name_id == id)
            .find_map(|n| n.to_string())
    };
    let family = named(1).unwrap_or_else(|| "Font".into());
    let style = named(2).unwrap_or_else(|| "Regular".into());
    let own = named(6).unwrap_or_else(|| format!("{}-{style}", family.replace(' ', "")));
    // The same letters of the same font always get the same mark.
    let mut sum = 0xcbf2_9ce4_8422_2325_u64;
    for b in font.iter().chain(letters) {
        sum = (sum ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    let mark: String = (0..6)
        .map(|_| {
            let c = b'A' + (sum % 26) as u8;
            sum /= 26;
            char::from(c)
        })
        .collect();

    let texts = [(1_u16, family), (2, style), (6, format!("{mark}+{own}"))];
    let (mut records, mut held) = (Vec::new(), Vec::new());
    for (id, text) in &texts {
        let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        // For Windows, in Unicode, in English.
        let at = held.len() as u16;
        for v in [3, 1, 0x409, *id, text.len() as u16, at] {
            records.extend(v.to_be_bytes());
        }
        held.extend(text);
    }
    let count = texts.len() as u16;
    let mut names: Vec<u8> = [0, count, 6 + 12 * count]
        .iter()
        .flat_map(|v: &u16| v.to_be_bytes())
        .collect();
    names.extend(records);
    names.extend(held);

    let name = Tag::from_bytes(b"name");
    let mut tables: Vec<(Tag, &[u8])> = (raw.table_records.into_iter())
        .filter(|r| r.tag != name)
        .map(|r| raw.table(r.tag).map(|t| (r.tag, t)))
        .collect::<Option<_>>()?;
    tables.push((name, &names));
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let steps = n.ilog2() as u16;
    let near = 16 << steps;
    let mut out = font.get(..4)?.to_vec();
    for v in [n, near, steps, n * 16 - near] {
        out.extend(v.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag.to_bytes());
        for v in [total(data), at as u32, data.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        at += data.len().next_multiple_of(4);
    }
    let mut head = None;
    for (tag, data) in &tables {
        if &tag.to_bytes() == b"head" {
            head = Some(out.len() + 8);
        }
        out.extend(*data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    // The sum over the whole file, which stands in its head.
    if let Some(at) = head {
        out.get_mut(at..at + 4)?.fill(0);
        let sum = 0xb1b0_afba_u32.wrapping_sub(total(&out));
        out[at..at + 4].copy_from_slice(&sum.to_be_bytes());
    }
    Some(out)
}

/// The sum of a font table, as its standard counts it.
fn total(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum: u32, c| {
        let mut four = [0; 4];
        four[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(four))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_family_under_many_names() {
        for name in [
            "ABCDEF+TimesNewRomanPS-BoldMT",
            "TimesNewRomanPSMT",
            "Times New Roman",
            "TimesNewRoman,Bold",
        ] {
            assert_eq!(plain_name(name), "timesnewroman", "{name}");
            assert_eq!(family_name(name), "Times New Roman");
        }
        assert_eq!(plain_name("BAAAAA+Carlito-Regular"), "carlito");
        assert_eq!(plain_name("Arial-BoldItalicMT"), "arial");
        assert!(is_part("BAAAAA+Carlito") && !is_part("Carlito") && !is_part("C+Carlito"));
    }

    #[test]
    fn only_the_letters_used_go_into_the_file() {
        let file = File::carried(crate::arabic_font(), "Noto Sans Arabic");
        let face = file.face().unwrap();
        let shapes = shape(&face, "سلام", true);
        assert_eq!(shapes.len(), 3);
        // Seen from the left, the last letter comes first.
        assert_eq!(shapes[0].letters, "م");
        assert_eq!((shapes[1].letters.as_str(), shapes[1].first), ("لا", 1));
        let mut codes = Codes::default();
        let used: Vec<u32> = shapes.iter().map(|g| codes.code(g)).collect();
        assert_eq!(used, [1, 2, 3]);
        assert_eq!(codes.code(&shapes[0]), 1);
        let (font, names, map) = codes.finish(&file).unwrap();
        assert!(font.len() * 4 < crate::arabic_font().len());
        assert!(names.contains("<0001> <0645>"));
        assert_eq!(map, [0, 0, 0, 1, 0, 2, 0, 3]);
        // Its name is its own, and the file is still sound.
        assert_eq!(total(&font), 0xb1b0_afba);
        let face = ttf_parser::Face::parse(&font, 0).unwrap();
        let own = (face.names().into_iter())
            .find(|n| n.name_id == 6)
            .and_then(|n| n.to_string())
            .unwrap();
        assert!(
            is_part(&own) && plain_name(&own) == "notosansarabic",
            "{own}"
        );
    }
}
