//! Dictionaries for more languages, Arabic among them.
//!
//! The Craft project publishes 75 language packs: a spelling dictionary, the
//! places where words may be broken at a line's end, or both, with their
//! licences. Their list, with the size and SHA-256 of each file, is part of
//! this program (`data/language-packs.json`, release `language-packs-2`), so
//! a pack is only ever used when it is exactly the one listed. This module
//! checks, unpacks and removes them; it reads them from a file or from
//! whatever the caller fetched, and makes no connection of its own.
//!
//! Each pack is a folder `<language>/` in the packs' folder. Word files use
//! them at once.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

/// One language pack that can be had.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pack {
    /// The language: `ar`, `pt-br`.
    pub locale: String,
    /// Its own name: `العربية`.
    pub name: String,
    /// Where the file is published.
    pub url: String,
    /// The file's SHA-256, in small letters.
    pub sha256: String,
    /// The file's size in bytes.
    pub size: u64,
    /// The licence of what is in it.
    pub licence: String,
    /// Whether it checks spelling.
    pub spelling: bool,
    /// Whether it says where words may be broken.
    pub hyphenation: bool,
}

/// Every pack there is.
pub fn all() -> &'static [Pack] {
    #[derive(Deserialize)]
    struct List {
        packs: Vec<Pack>,
    }
    static ALL: OnceLock<Vec<Pack>> = OnceLock::new();
    ALL.get_or_init(|| {
        serde_json::from_str::<List>(include_str!("../data/language-packs.json"))
            .map(|list| list.packs)
            .unwrap_or_default()
    })
}

/// English names of the languages, whose own names stand in the list.
const ENGLISH: &[(&str, &str)] = &[
    ("Afrikaans", "af"),
    ("Arabic", "ar"),
    ("Belarusian", "be"),
    ("Bulgarian", "bg"),
    ("Bosnian", "bs"),
    ("Catalan", "ca"),
    ("Valencian", "ca-valencia"),
    ("Czech", "cs"),
    ("Welsh", "cy"),
    ("Danish", "da"),
    ("German", "de"),
    ("Greek", "el"),
    ("Spanish", "es"),
    ("Estonian", "et"),
    ("Persian", "fa"),
    ("Farsi", "fa"),
    ("French", "fr"),
    ("Irish", "ga"),
    ("Galician", "gl"),
    ("Hebrew", "he"),
    ("Hindi", "hi"),
    ("Croatian", "hr"),
    ("Hungarian", "hu"),
    ("Armenian", "hy"),
    ("Indonesian", "id"),
    ("Icelandic", "is"),
    ("Italian", "it"),
    ("Georgian", "ka"),
    ("Korean", "ko"),
    ("Lithuanian", "lt"),
    ("Latvian", "lv"),
    ("Macedonian", "mk"),
    ("Norwegian", "nb"),
    ("Dutch", "nl"),
    ("Polish", "pl"),
    ("Portuguese", "pt-pt"),
    ("Brazilian Portuguese", "pt-br"),
    ("Romanian", "ro"),
    ("Russian", "ru"),
    ("Slovak", "sk"),
    ("Slovenian", "sl"),
    ("Albanian", "sq"),
    ("Serbian", "sr"),
    ("Swedish", "sv"),
    ("Swahili", "sw"),
    ("Tamil", "ta"),
    ("Turkish", "tr"),
    ("Vietnamese", "vi"),
];

/// The pack of a language, by its code or its own name.
pub fn find(language: &str) -> Result<&'static Pack> {
    let wanted = language.trim().to_lowercase().replace('_', "-");
    // As in a list: `العربية (ar)`.
    let wanted = wanted
        .rsplit_once('(')
        .and_then(|(_, code)| code.strip_suffix(')'))
        .unwrap_or(&wanted);
    let wanted = ENGLISH
        .iter()
        .find(|(name, _)| name.to_lowercase() == wanted)
        .map_or(wanted, |(_, code)| code);
    all()
        .iter()
        .find(|p| p.locale == wanted || p.name.to_lowercase() == wanted)
        .ok_or_else(|| OfficeError(format!("no dictionary for \"{language}\"")))
}

/// Uses the packs in this folder from now on.
///
/// The words added with "Add to Dictionary" are kept there too, one a line.
pub fn use_folder(dir: &Path) {
    craft_proof::packs::set_packs_dir(Some(dir.to_path_buf()));
    craft_proof::load_user_dictionary(&dir.join(OWN_WORDS));
}

/// The file of the person's own words.
const OWN_WORDS: &str = "own-words.txt";

/// Writes down the person's own words, where there is a folder for them.
pub(crate) fn keep_own_words() -> Result<()> {
    let Ok(dir) = folder() else { return Ok(()) };
    craft_proof::save_user_dictionary(&dir.join(OWN_WORDS), &[])
        .map_err(|e| OfficeError(format!("the word could not be kept: {e}")))
}

/// The language of a word in this letter's script, when the letter alone
/// tells: the run's own language if it is written so, else the usual one.
pub(crate) fn by_script(c: char, own: &str) -> Option<&'static str> {
    let own = own.split(['-', '_']).next().unwrap_or_default();
    match c {
        '\u{0600}'..='\u{06FF}'
        | '\u{0750}'..='\u{077F}'
        | '\u{FB50}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFC}' => {
            (!["ar", "fa", "ur", "ckb", "ps", "sd", "ug", "ks"].contains(&own)).then_some("ar")
        }
        '\u{0590}'..='\u{05FF}' => (!["he", "yi"].contains(&own)).then_some("he"),
        _ => None,
    }
}

/// The folder told to [`use_folder`].
fn folder() -> Result<PathBuf> {
    craft_proof::packs::packs_dir()
        .ok_or_else(|| OfficeError("there is no folder for dictionaries".into()))
}

/// The switch that allows downloads: the app's own tool.
pub const SWITCH: &str = "languages.switch";
/// Downloads a dictionary: the app's own tool too, since this module makes
/// no connection.
pub const GET: &str = "languages.get";
const FILE: &str = "languages.file";
const REMOVE: &str = "languages.remove";

/// Whether a tool is one of this module's, not an engine's.
pub fn is_tool(id: &str) -> bool {
    id.starts_with("languages.")
}

/// The tools for the panel.
pub(crate) fn tools() -> Vec<Tool> {
    let ask = |key: &str, label: &str, kind| {
        vec![Ask {
            key: key.into(),
            label: label.into(),
            kind,
            hint: String::new(),
            needed: true,
        }]
    };
    [
        (
            SWITCH,
            "Dictionary and Font Downloads On or Off",
            Vec::new(),
        ),
        (
            GET,
            "Download a Dictionary",
            ask(
                "language",
                "Language",
                Kind::Choice(all().iter().map(shown).collect()),
            ),
        ),
        (
            FILE,
            "Dictionary from a File",
            ask("file", "File", Kind::File),
        ),
        (
            REMOVE,
            "Remove a Dictionary",
            ask("language", "Language", Kind::Text),
        ),
    ]
    .into_iter()
    .map(|(id, label, asks)| Tool {
        id,
        label,
        tab: "Review".into(),
        group: "Dictionaries".into(),
        asks,
    })
    .collect()
}

/// A pack in a list: `العربية (ar)`.
pub fn shown(pack: &Pack) -> String {
    format!("{} ({})", pack.name, pack.locale)
}

/// The packs that can be taken off, for [`Tool`]s that ask which.
pub(crate) fn choices(id: &str) -> Vec<String> {
    match (id, folder()) {
        (REMOVE, Ok(dir)) => installed(&dir).into_iter().map(shown).collect(),
        _ => Vec::new(),
    }
}

/// Why a tool cannot be used now.
pub(crate) fn tool_off(id: &str) -> Option<String> {
    (id == REMOVE && choices(id).is_empty()).then(|| "no dictionary was added".into())
}

/// Uses one of the tools that need no connection.
pub(crate) fn use_tool(id: &str, given: &[(String, String)]) -> Result<String> {
    let value = |key: &str| {
        given
            .iter()
            .find(|(k, v)| k == key && !v.is_empty())
            .map(|(_, v)| v.as_str())
            .ok_or_else(|| OfficeError(format!("{id}: give {key}")))
    };
    match id {
        FILE => {
            let pack = install_file(&folder()?, Path::new(value("file")?))?;
            Ok(format!("Added: {}", shown(pack)))
        }
        REMOVE => {
            let pack = find(value("language")?)?;
            remove(&folder()?, pack)?;
            Ok(format!("Removed: {}", shown(pack)))
        }
        _ => Err(OfficeError(format!("{id}: used in the app only"))),
    }
}

/// The installed pack for text marked with this language: `ar-EG` finds
/// `ar`.
fn for_text(packs: &[&'static Pack], tag: &str) -> Option<&'static Pack> {
    let tag = tag.to_lowercase().replace('_', "-");
    let mut tag = tag.as_str();
    loop {
        if let Some(pack) = packs.iter().find(|p| p.spelling && p.locale == tag) {
            return Some(pack);
        }
        tag = tag.rsplit_once('-')?.0;
    }
}

/// The words of a language's dictionary that start so; none when it was not
/// added.
pub(crate) fn stems(language: &str, start: &str) -> Vec<String> {
    let Ok(dir) = folder().map(|d| d.join(language)) else {
        return Vec::new();
    };
    craft_proof::hunspell::load(&dir.join("spelling.aff"), &dir.join("spelling.dic"))
        .map(|d| d.stems_with_prefix(start).map(String::from).collect())
        .unwrap_or_default()
}

/// Gives PowerPoint's own spelling check the dictionaries for these
/// languages. One taken off later stays in use until the app closes.
pub(crate) fn for_slides(tags: impl IntoIterator<Item = String>) {
    let Ok(dir) = folder() else { return };
    let packs = installed(&dir);
    for tag in tags {
        let Some(pack) = for_text(&packs, &tag) else {
            continue;
        };
        let read = |name: &str| std::fs::read(dir.join(&pack.locale).join(name));
        if let (Ok(aff), Ok(dic)) = (read("spelling.aff"), read("spelling.dic")) {
            let words = deckcraft_engine::spell::Dictionary::parse(&aff, &dic);
            deckcraft_engine::spell::install(&tag, words);
        }
    }
}

/// The packs in a folder, by their codes.
pub fn installed(dir: &Path) -> Vec<&'static Pack> {
    all()
        .iter()
        .filter(|p| dir.join(&p.locale).join(ABOUT).is_file())
        .collect()
}

/// Takes a pack off.
pub fn remove(dir: &Path, pack: &Pack) -> Result<()> {
    std::fs::remove_dir_all(dir.join(&pack.locale)).map_err(fail)?;
    craft_proof::packs::reload();
    Ok(())
}

/// Puts in the pack that a file holds; which one it is, is known by its
/// checksum.
pub fn install_file(dir: &Path, file: &Path) -> Result<&'static Pack> {
    let most = all().iter().map(|p| p.size).max().unwrap_or(0);
    let mut data = Vec::new();
    std::fs::File::open(file)
        .map_err(fail)?
        .take(most + 1)
        .read_to_end(&mut data)
        .map_err(fail)?;
    let sum = checksum(&data);
    let pack = all()
        .iter()
        .find(|p| p.sha256 == sum)
        .ok_or_else(|| OfficeError("this file is not one of the known dictionaries".into()))?;
    put(dir, pack, &data)?;
    Ok(pack)
}

/// Puts in a pack read from `from`: a download. `progress` hears how many
/// bytes are in and says whether to go on.
pub fn install(
    dir: &Path,
    pack: &Pack,
    mut from: impl Read,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<()> {
    let mut data = Vec::new();
    let mut piece = vec![0; 1 << 16];
    loop {
        if !progress(data.len() as u64) {
            return Err(OfficeError("the download was stopped".into()));
        }
        match from.read(&mut piece) {
            Ok(0) => break,
            Ok(n) => data.extend_from_slice(&piece[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(fail(e)),
        }
        if data.len() as u64 > pack.size {
            return Err(not_listed());
        }
    }
    if (data.len() as u64) < pack.size {
        return Err(OfficeError("the connection was cut".into()));
    }
    if checksum(&data) != pack.sha256 {
        return Err(not_listed());
    }
    put(dir, pack, &data)
}

fn not_listed() -> OfficeError {
    OfficeError("the file is not the one that was published; it was not used".into())
}

fn fail(e: impl std::fmt::Display) -> OfficeError {
    OfficeError(e.to_string())
}

pub(crate) fn checksum(data: &[u8]) -> String {
    let sum = Sha256::digest(data);
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// The file that says what a pack is.
const ABOUT: &str = "pack.toml";
/// The files a pack may have, besides its licences.
const FILES: [&str; 5] = [
    ABOUT,
    "spelling.aff",
    "spelling.dic",
    "hyphenation.pat",
    "hyphenation.nonstandard",
];
const LICENCES: &str = "LICENCES";
/// The most a pack unpacks to.
const MOST: u64 = 256 << 20;

/// Unpacks beside the packs, then moves the whole folder in place.
fn put(dir: &Path, pack: &Pack, data: &[u8]) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(fail)?;
    let new = dir.join(format!(".{}-{}", pack.locale, std::process::id()));
    std::fs::remove_dir_all(&new).ok();
    let there = dir.join(&pack.locale);
    let done = unpack(data, &new).and_then(|()| {
        if there.exists() {
            std::fs::remove_dir_all(&there).map_err(fail)?;
        }
        std::fs::rename(&new, &there).map_err(fail)
    });
    if done.is_err() {
        std::fs::remove_dir_all(&new).ok();
    }
    craft_proof::packs::reload();
    done
}

/// Unpacks a `.tar.zst` with nothing but a pack's own files in it.
fn unpack(data: &[u8], to: &Path) -> Result<()> {
    let plain = ruzstd::decoding::StreamingDecoder::new(data).map_err(fail)?;
    let mut tar = tar::Archive::new(plain.take(MOST));
    std::fs::create_dir_all(to.join(LICENCES)).map_err(fail)?;
    for entry in tar.entries().map_err(fail)? {
        let mut entry = entry.map_err(fail)?;
        let path = entry.path().map_err(fail)?.into_owned();
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let place = kind
            .is_file()
            .then(|| place(&path))
            .flatten()
            .ok_or_else(|| OfficeError(format!("{}: not a dictionary's file", path.display())))?;
        let mut out = std::fs::File::create_new(to.join(place)).map_err(fail)?;
        std::io::copy(&mut entry, &mut out).map_err(fail)?;
    }
    if !to.join(ABOUT).is_file() {
        return Err(OfficeError("the dictionary is not whole".into()));
    }
    Ok(())
}

/// Where a file of a pack goes; none for a file a pack does not have.
fn place(path: &Path) -> Option<PathBuf> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => parts.push(name.to_str()?),
            _ => return None,
        }
    }
    let plain = |name: &str| {
        !name.starts_with('.')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_+".contains(c))
    };
    match parts[..] {
        [name] if FILES.contains(&name) => Some(name.into()),
        [LICENCES, name] if plain(name) => Some(Path::new(LICENCES).join(name)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack with these files, as published, and its entry in the list.
    fn made(files: &[(&str, &str)]) -> (Pack, Vec<u8>) {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, text) in files {
            let mut head = tar::Header::new_ustar();
            head.set_size(text.len() as u64);
            head.set_mode(0o644);
            head.as_ustar_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
            head.set_cksum();
            tar.append(&head, text.as_bytes()).unwrap();
        }
        let plain = tar.into_inner().unwrap();
        let data = ruzstd::encoding::compress_to_vec(
            &plain[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let pack = Pack {
            sha256: checksum(&data),
            size: data.len() as u64,
            ..find("ar").unwrap().clone()
        };
        (pack, data)
    }

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("hc-languages-{name}-{}", std::process::id()))
    }

    const GOOD: [(&str, &str); 4] = [
        ("pack.toml", "locale = \"ar\"\nlicence = \"MPL-1.1\"\n"),
        ("spelling.aff", "SET UTF-8\n"),
        ("spelling.dic", "1\nكتاب\n"),
        ("LICENCES/MPL-1.1.txt", "text"),
    ];

    #[test]
    fn the_list_is_whole() {
        assert_eq!(all().len(), 75);
        assert_eq!(find("العربية").unwrap().locale, "ar");
        assert_eq!(find("pt_BR").unwrap().locale, "pt-br");
        assert!(find("xx").is_err());
        for p in all() {
            assert_eq!(find(&shown(p)).unwrap(), p);
        }
        let ar: Vec<_> = ["ar", "de"].map(|l| find(l).unwrap()).into();
        assert_eq!(for_text(&ar, "ar-EG").unwrap().locale, "ar");
        assert!(for_text(&ar, "en-US").is_none());
        for p in all() {
            assert!(
                p.url
                    .starts_with("https://github.com/storytold/craft-i18n/releases/download/")
            );
            assert!(p.sha256.len() == 64 && p.size > 0 && (p.spelling || p.hyphenation));
        }
    }

    #[test]
    fn a_pack_goes_in_and_comes_off() {
        let dir = folder("in");
        let (pack, data) = made(&GOOD);
        let mut heard = 0;
        install(&dir, &pack, &data[..], &mut |n| {
            heard = n;
            true
        })
        .unwrap();
        assert_eq!(heard, pack.size);
        assert_eq!(installed(&dir).len(), 1);
        assert!(dir.join("ar/LICENCES/MPL-1.1.txt").is_file());
        // Again, over the old one.
        install(&dir, &pack, &data[..], &mut |_| true).unwrap();
        remove(&dir, &pack).unwrap();
        assert!(installed(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_published_file_is_used() {
        let dir = folder("wrong");
        let (pack, data) = made(&GOOD);
        let mut other = data.clone();
        *other.last_mut().unwrap() ^= 1;
        let longer = [&data[..], &[0]].concat();
        for wrong in [&other[..], &data[..data.len() - 1], &longer] {
            assert!(install(&dir, &pack, wrong, &mut |_| true).is_err());
        }
        assert!(install(&dir, &pack, &data[..], &mut |_| false).is_err());
        for name in ["../out.txt", "run.exe", "LICENCES/../x", "/pack.toml"] {
            let (pack, data) = made(&[GOOD[0], (name, "x")]);
            assert!(
                install(&dir, &pack, &data[..], &mut |_| true).is_err(),
                "{name}"
            );
        }
        assert!(installed(&dir).is_empty());
        let file = dir.join("any.bin");
        std::fs::write(&file, b"any").unwrap();
        assert!(install_file(&dir, &file).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn word_and_powerpoint_check_arabic_with_it() {
        use crate::new::{Kind, blank};
        let dir = folder("use");
        let (pack, data) = made(&[GOOD[0], GOOD[1], ("spelling.dic", "2\nكتاب\nالمريض\n")]);
        install(&dir, &pack, &data[..], &mut |_| true).unwrap();
        use_folder(&dir);

        let file = blank(Kind::Word, true).unwrap();
        let mut word = crate::word::Word::open("a.docx", &file).unwrap();
        word.edit(&crate::word::Edit::Type("المريض كتااب helllo here ".into()))
            .unwrap();
        assert!(word.doubts(0).is_empty(), "off until switched on");
        word.use_tool("review.proofing", &[]).unwrap();
        assert_eq!(word.doubts(0).len(), 2);
        let next = |w: &mut crate::word::Word| {
            let told = w.use_tool("review.spelling", &[]).unwrap();
            (w.selected_text(), told)
        };
        let (first, told) = next(&mut word);
        assert_eq!(first, "كتااب");
        assert!(told.contains("\nكتاب"), "{told}");
        word.use_tool("review.ignoreAll", &[]).unwrap();
        assert_eq!(next(&mut word).0, "helllo");
        assert_eq!(word.doubts(0).len(), 1);

        for_slides(["ar-EG".to_string(), "fr-FR".to_string()]);
        let known = deckcraft_engine::spell::dictionary("ar-EG").unwrap();
        assert!(known.check("كتاب") && !known.check("كتااب"));

        assert_eq!(stems("ar", "المر"), ["المريض"]);
        assert!(stems("de", "a").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
