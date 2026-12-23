//! Fonts for documents that this computer does not have.
//!
//! Google Fonts and Noto, 2067 families, 67 of them with Arabic letters.
//! Their list, with the size and SHA-256 of each file at one commit, is part
//! of this program (`data/fonts.tsv.gz`, made by `tools/make-fonts-list.py`
//! from the Craft project's index). This module makes no connection: it says
//! where a font's files are published, and adds a font from a file. Any font
//! file can be added; one of the listed is known by its checksum.
//!
//! Added fonts are kept in one folder and used by Word at once, and by
//! PowerPoint too. Excel's cells are drawn by the app, which takes them from
//! [`added_files`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock, PoisonError};

use deckcraft_fonts::FontDb as SlideFonts;
use wordcraft_fonts::{FontDb, MAX_FONT_FILE_BYTES, UserFont};

use crate::languages::checksum;
use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

/// A font that can be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Font {
    /// The family's name: `Cairo`.
    pub name: &'static str,
    /// Its licence: `OFL`, `APACHE2` or `UFL`. All allow free use.
    pub licence: &'static str,
    /// Whether it has Arabic letters.
    pub arabic: bool,
    /// Its files: regular, bold, italic, bold italic, or fewer that hold
    /// all of these.
    pub files: Vec<File>,
}

/// One file of a font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    path: &'static str,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, in small letters.
    pub sha256: &'static str,
}

impl File {
    /// Where it is published.
    pub fn url(&self) -> String {
        let mut url = String::from("https://raw.githubusercontent.com/");
        for b in self.path.bytes() {
            match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                    url.push(char::from(b));
                }
                _ => url += &format!("%{b:02X}"),
            }
        }
        url
    }

    /// Its name.
    pub fn name(&self) -> &'static str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }
}

/// Every font there is, A to Z.
pub fn all() -> &'static [Font] {
    static ALL: OnceLock<Vec<Font>> = OnceLock::new();
    ALL.get_or_init(|| {
        static TEXT: OnceLock<String> = OnceLock::new();
        let text = TEXT.get_or_init(|| {
            let mut text = String::new();
            let packed = &include_bytes!("../data/fonts.tsv.gz")[..];
            // Part of the program, and read by a test: it cannot fail here.
            flate2::read::GzDecoder::new(packed)
                .read_to_string(&mut text)
                .ok();
            text
        });
        text.lines().filter_map(line).collect()
    })
}

fn line(line: &'static str) -> Option<Font> {
    let fields: Vec<&str> = line.split('\t').collect();
    let (&[name, licence, scripts], files) = fields.split_first_chunk::<3>()?;
    let files = files
        .chunks_exact(3)
        .map(|f| {
            Some(File {
                path: f[0],
                size: f[1].parse().ok()?,
                sha256: f[2],
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Font {
        name,
        licence,
        arabic: scripts == "Arab",
        files,
    })
}

/// The fonts with these words in their names; `Arabic` or `عربي` finds the
/// ones with Arabic letters. A font's whole name finds that one alone.
pub fn search(words: &str) -> Vec<&'static Font> {
    let words = words.trim().to_lowercase();
    if let Some(one) = all().iter().find(|f| f.name.to_lowercase() == words) {
        return vec![one];
    }
    let words: Vec<&str> = words.split_whitespace().collect();
    all()
        .iter()
        .filter(|f| {
            let name = f.name.to_lowercase();
            words.iter().all(|w| {
                let script = matches!(*w, "arabic" | "عربي" | "عربية" | "العربية");
                name.contains(w) || (script && f.arabic)
            })
        })
        .collect()
}

static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Keeps added fonts in this folder, and uses the ones already there.
pub fn use_folder(dir: &Path) {
    *FOLDER.lock().unwrap_or_else(PoisonError::into_inner) = Some(dir.to_path_buf());
}

/// Reads the added fonts, the first time they are needed.
pub(crate) fn load() {
    static ONCE: Once = Once::new();
    let folder = FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(dir) = folder.as_deref() {
        ONCE.call_once(|| {
            FontDb::global().load_user_fonts(dir);
        });
    }
}

/// Gives the added fonts to PowerPoint's engine.
pub(crate) fn load_for_slides() {
    load();
    for font in FontDb::global().user_fonts() {
        give_slides(&font);
    }
}

fn give_slides(font: &UserFont) {
    if let Some(data) = font.path.as_ref().and_then(|p| std::fs::read(p).ok()) {
        SlideFonts::global().add_font(data);
    }
}

/// The names of the added fonts.
pub fn added() -> Vec<String> {
    load();
    let mut names: Vec<String> = FontDb::global()
        .user_fonts()
        .iter()
        .flat_map(UserFont::families)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The files of the added fonts.
pub fn added_files() -> Vec<PathBuf> {
    load();
    let all = FontDb::global().user_fonts();
    all.iter().filter_map(|f| f.path.clone()).collect()
}

/// A font that was added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// Its name; several where one file holds several families.
    pub name: String,
    /// Whether the file is one of the published ones. A font from
    /// elsewhere is used too.
    pub published: bool,
}

/// Adds a font from its file, for all documents.
pub fn add(file: &Path) -> Result<Added> {
    let folder = FOLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some();
    if !folder {
        return Err(OfficeError("there is no folder for fonts".into()));
    }
    load();
    let mut data = Vec::new();
    std::fs::File::open(file)
        .map_err(fail)?
        .take(MAX_FONT_FILE_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(fail)?;
    let sum = checksum(&data);
    let published = all().iter().flat_map(|f| &f.files).any(|f| f.sha256 == sum);
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let done = FontDb::global().install_font(&name, &data).map_err(fail)?;
    if let Some(why) = done.warning {
        return Err(OfficeError(why));
    }
    give_slides(&done.font);
    Ok(Added {
        name: done.font.families().join(", "),
        published,
    })
}

/// Takes an added font off. PowerPoint keeps it until the app closes.
pub fn remove(name: &str) -> Result<()> {
    load();
    FontDb::global()
        .remove_user_font(name)
        .map(|_| ())
        .map_err(fail)
}

fn fail(e: impl std::fmt::Display) -> OfficeError {
    OfficeError(e.to_string())
}

/// Downloads a font: the app's own tool, since this module makes no
/// connection.
pub const GET: &str = "fonts.get";
const FILE: &str = "fonts.file";
const REMOVE: &str = "fonts.remove";

/// Whether a tool is one of this module's, not an engine's.
pub fn is_tool(id: &str) -> bool {
    id.starts_with("fonts.")
}

/// The tools for the panel.
pub(crate) fn tools() -> Vec<Tool> {
    [
        (GET, "Download a Font", "font", "Font", Kind::Text, "Cairo"),
        (FILE, "Font from a File", "file", "File", Kind::File, ""),
        (REMOVE, "Remove a Font", "font", "Font", Kind::Text, ""),
    ]
    .into_iter()
    .map(|(id, label, key, asked, kind, hint)| Tool {
        id,
        label,
        tab: "Home".into(),
        group: "Fonts".into(),
        asks: vec![Ask {
            key: key.into(),
            label: asked.into(),
            kind,
            hint: hint.into(),
            needed: true,
        }],
    })
    .collect()
}

/// The fonts that can be taken off, for the tool that asks which.
pub(crate) fn choices(id: &str) -> Vec<String> {
    if id == REMOVE { added() } else { Vec::new() }
}

/// Why a tool cannot be used now.
pub(crate) fn tool_off(id: &str) -> Option<String> {
    (id == REMOVE && added().is_empty()).then(|| "no font was added".into())
}

/// Uses one of the tools that need no connection.
pub(crate) fn use_tool(id: &str, given: &[(String, String)]) -> Result<String> {
    let value = given
        .iter()
        .map(|(_, v)| v.as_str())
        .find(|v| !v.is_empty())
        .ok_or_else(|| OfficeError(format!("{id}: say which")))?;
    match id {
        FILE => {
            let font = add(Path::new(value))?;
            let checked = if font.published {
                "This is the file that was published"
            } else {
                "This font is not in the app's list, so its file was not compared with a published one"
            };
            Ok(format!("Added: {}\n{checked}", font.name))
        }
        REMOVE => {
            remove(value)?;
            Ok(format!("Removed: {value}"))
        }
        _ => Err(OfficeError(format!("{id}: used in the app only"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_whole() {
        assert_eq!(all().len(), 2067);
        assert_eq!(all().iter().filter(|f| f.arabic).count(), 67);
        for f in all() {
            assert!((1..=4).contains(&f.files.len()), "{}", f.name);
            assert!(["OFL", "APACHE2", "UFL"].contains(&f.licence));
            for file in &f.files {
                assert!(file.sha256.len() == 64 && file.size > 0);
                assert!(file.size <= MAX_FONT_FILE_BYTES as u64);
                let url = file.url();
                assert!(
                    url.starts_with("https://raw.githubusercontent.com/google/fonts/")
                        || url.starts_with("https://raw.githubusercontent.com/notofonts/"),
                    "{url}"
                );
                assert!(!url.contains(['[', ' ', ',']), "{url}");
            }
        }
    }

    #[test]
    fn fonts_are_found_by_name_and_by_script() {
        let names = |words| search(words).iter().map(|f| f.name).collect::<Vec<_>>();
        assert_eq!(names(" cairo "), ["Cairo"]);
        assert_eq!(names("cairo p"), ["Cairo Play"]);
        assert_eq!(names("arabic").len(), 67);
        assert_eq!(names("عربي"), names("Arabic"));
        assert!(names("no such font").is_empty());
        assert_eq!(search("Cairo")[0].files[0].name(), "Cairo[slnt,wght].ttf");
        assert!(
            search("Cairo")[0].files[0]
                .url()
                .ends_with("/ofl/cairo/Cairo%5Bslnt%2Cwght%5D.ttf")
        );
    }

    /// The signs font the app carries, under a name of its own.
    fn made(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let mut data = hc_pdf::signs_font().to_vec();
        for (from, to) in [("Hypercube", "Trialfont"), ("hypercube", "trialfont")] {
            let wide = |s: &str| s.bytes().flat_map(|b| [0, b]).collect::<Vec<u8>>();
            for (from, to) in [
                (from.as_bytes().to_vec(), to.as_bytes().to_vec()),
                (wide(from), wide(to)),
            ] {
                while let Some(at) = data.windows(from.len()).position(|w| w == from) {
                    data[at..at + to.len()].copy_from_slice(&to);
                }
            }
        }
        let file = dir.join("trial.ttf");
        std::fs::write(&file, data).unwrap();
        file
    }

    #[test]
    fn a_font_from_a_file_is_used_and_comes_off() {
        let dir = std::env::temp_dir().join(format!("hc-fonts-{}", std::process::id()));
        let file = made(&dir);
        let kept = dir.join("kept");
        use_folder(&kept);
        assert_eq!(tool_off(REMOVE).as_deref(), Some("no font was added"));

        let blank = crate::new::blank(crate::new::Kind::Word, false).unwrap();
        let mut word = crate::word::Word::open("a.docx", &blank).unwrap();
        let given = [("file".to_string(), file.display().to_string())];
        let told = word.use_tool(FILE, &given).unwrap();
        assert!(told.starts_with("Added: Trialfont"), "{told}");
        assert!(told.contains("not in the app's list"), "{told}");
        let name = added().remove(0);
        assert!(crate::word::font_names().contains(&name));
        assert!(SlideFonts::global().has_family(&name));
        assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 1);
        assert_eq!(word.choices(REMOVE, "font"), std::slice::from_ref(&name));
        // The same one again is refused, and so is what is no font.
        assert!(add(&file).is_err());
        std::fs::write(dir.join("text.ttf"), "text").unwrap();
        assert!(add(&dir.join("text.ttf")).is_err());

        word.use_tool(REMOVE, &[("font".into(), name.clone())])
            .unwrap();
        assert!(added().is_empty() && !crate::word::font_names().contains(&name));
        assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
