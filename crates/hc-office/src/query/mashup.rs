//! The part of a workbook its queries are kept in, as Excel keeps them
//! ([MS-QDEFF]): a package inside a package, in `customXml`, with the text
//! of the queries, and what Excel knows about each.

use std::io::{Cursor, Read, Write};

use roxmltree::Document;

use crate::package::escape;

/// The name space of the part's root.
pub(crate) const SPACE: &str = "http://schemas.microsoft.com/DataMashup";

const SECTION: &str = "Formulas/Section1.m";
const PACKAGE: &str = "Config/Package.xml";

const TYPES: &str = "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"text/xml\" /><Default Extension=\"m\" ContentType=\"application/x-ms-m\" /></Types>";
const PERMISSIONS: &str = "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\"?><PermissionList xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><CanEvaluateFuturePackages>false</CanEvaluateFuturePackages><FirewallEnabled>true</FirewallEnabled></PermissionList>";
const NO_ITEMS: &str = "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\"?><LocalPackageMetadataFile xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><Items><Item><ItemLocation><ItemType>AllFormulas</ItemType><ItemPath /></ItemLocation><StableEntries /></Item></Items></LocalPackageMetadataFile>";

/// The most the text of the queries may unpack to.
const MOST: u64 = 16 << 20;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mashup {
    /// The package with the queries: its parts, in order.
    parts: Vec<(String, Vec<u8>)>,
    permissions: Vec<u8>,
    /// What Excel knows about the queries.
    pub about: String,
    /// The rest of that, kept as it is.
    content: Vec<u8>,
}

fn number(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let four = bytes.get(*at..*at + 4)?;
    *at += 4;
    Some(u32::from_le_bytes(four.try_into().ok()?) as usize)
}

/// A stretch of bytes with its length before it.
fn stretch<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let long = number(bytes, at)?;
    let found = bytes.get(*at..at.checked_add(long)?)?;
    *at += long;
    Some(found)
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

fn unzip(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut left = MOST;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let part = zip.by_index(i).ok()?;
        let name = part.name().ok()?.to_string();
        let mut data = Vec::new();
        part.take(left + 1).read_to_end(&mut data).ok()?;
        left = left.checked_sub(data.len() as u64)?;
        out.push((name, data));
    }
    Some(out)
}

fn zipped(parts: &[(String, Vec<u8>)]) -> std::io::Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in parts {
        zip.start_file(name.as_str(), how)?;
        zip.write_all(data)?;
    }
    Ok(zip.finish()?.into_inner())
}

impl Mashup {
    /// One without queries. `language` is how its numbers and dates are
    /// written.
    pub fn new(language: &str) -> Self {
        let package = format!(
            "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\"?><Package xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><Version>2.99.202.0</Version><MinVersion>2.21.0.0</MinVersion><Culture>{language}</Culture></Package>"
        );
        Self {
            parts: vec![
                (PACKAGE.into(), package.into_bytes()),
                ("[Content_Types].xml".into(), TYPES.into()),
                (SECTION.into(), b"section Section1;".to_vec()),
            ],
            permissions: PERMISSIONS.into(),
            about: NO_ITEMS.into(),
            // An empty package.
            content: zipped(&[]).unwrap_or_default(),
        }
    }

    /// Reads the part of the workbook. None when it is something else.
    pub fn read(part: &[u8]) -> Option<Self> {
        let xml = hc_core::text::decode(part);
        if !xml.contains(SPACE) {
            return None;
        }
        // The text says UTF-16 of itself, which it no longer is.
        let from = xml.find("?>").map_or(0, |i| i + 2);
        let doc = Document::parse(xml[from..].trim_start()).ok()?;
        let root = doc.root_element();
        if root.tag_name().name() != "DataMashup" {
            return None;
        }
        let packed: String = root.text()?.split_whitespace().collect();
        let bytes = gridcraft_engine::io::base64_decode(&packed)?;
        let mut at = 0;
        if number(&bytes, &mut at)? != 0 {
            return None;
        }
        let parts = unzip(stretch(&bytes, &mut at)?)?;
        parts.iter().find(|(n, _)| n == SECTION)?;
        let permissions = stretch(&bytes, &mut at)?.to_vec();
        let about = stretch(&bytes, &mut at)?;
        let mut at = 0;
        if number(about, &mut at)? != 0 {
            return None;
        }
        let xml = String::from_utf8(stretch(about, &mut at)?.to_vec()).ok()?;
        let content = stretch(about, &mut at).unwrap_or_default().to_vec();
        Some(Self {
            parts,
            permissions,
            about: xml,
            content,
        })
    }

    /// The part of the workbook.
    pub fn write(&self) -> std::io::Result<Vec<u8>> {
        let mut about = 0u32.to_le_bytes().to_vec();
        put(&mut about, self.about.as_bytes());
        put(&mut about, &self.content);
        let mut out = 0u32.to_le_bytes().to_vec();
        put(&mut out, &zipped(&self.parts)?);
        put(&mut out, &self.permissions);
        put(&mut out, &about);
        // Excel signs these with a key of the person's Windows account. A
        // single zero says that nobody did: Excel then takes the usual
        // permissions.
        put(&mut out, &[0]);
        let xml = format!(
            "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-16\"?><DataMashup xmlns=\"{SPACE}\">{}</DataMashup>",
            crate::word::base64(&out)
        );
        Ok(xml.encode_utf16().flat_map(u16::to_le_bytes).collect())
    }

    /// The queries as text.
    pub fn section(&self) -> String {
        let found = self.parts.iter().find(|(n, _)| n == SECTION);
        let text = found
            .map(|(_, d)| String::from_utf8_lossy(d))
            .unwrap_or_default();
        text.trim_start_matches('\u{FEFF}').to_string()
    }

    pub fn set_section(&mut self, text: &str) {
        if let Some((_, d)) = self.parts.iter_mut().find(|(n, _)| n == SECTION) {
            *d = text.as_bytes().to_vec();
        }
    }

    /// How numbers and dates are written where the queries were made.
    pub fn language(&self) -> String {
        let found = self.parts.iter().find(|(n, _)| n == PACKAGE);
        let text = found
            .map(|(_, d)| String::from_utf8_lossy(d))
            .unwrap_or_default();
        let from = text.find("<Culture>").map(|i| &text[i + 9..]);
        from.and_then(|t| t.split('<').next())
            .unwrap_or_default()
            .to_string()
    }

    /// Sets what is said about a query: its steps, and `entries` in place of
    /// those of the same name. `None` takes one out.
    pub fn tell(&mut self, query: &str, steps: &[String], entries: &[(&str, Option<String>)]) {
        let mut said: Vec<(String, String)> = Vec::new();
        if let Some(doc) = self.items() {
            let all = doc.descendants().filter(|n| n.has_tag_name("Item"));
            for item in all.filter(|i| path_of(*i) == Some(&written_path(&[query]))) {
                for e in item.descendants().filter(|n| n.has_tag_name("Entry")) {
                    if let (Some(k), Some(v)) = (e.attribute("Type"), e.attribute("Value")) {
                        said.push((k.into(), v.into()));
                    }
                }
            }
        }
        for (name, value) in entries {
            let at = said.iter().position(|(k, _)| k == name);
            match (at, value) {
                (Some(i), Some(v)) => said[i].1 = v.clone(),
                (Some(i), None) => {
                    said.remove(i);
                }
                (None, Some(v)) => said.push((name.to_string(), v.clone())),
                (None, None) => {}
            }
        }
        self.forget(query);
        let said: String = (said.iter())
            .map(|(k, v)| format!("<Entry Type=\"{}\" Value=\"{}\" />", escape(k), escape(v)))
            .collect();
        let item = |path: String, entries: &str| {
            let path = escape(&path);
            let entries = if entries.is_empty() {
                "<StableEntries />".to_string()
            } else {
                format!("<StableEntries>{entries}</StableEntries>")
            };
            format!(
                "<Item><ItemLocation><ItemType>Formula</ItemType><ItemPath>{path}</ItemPath></ItemLocation>{entries}</Item>"
            )
        };
        let mut new = item(written_path(&[query]), &said);
        for step in steps {
            new.push_str(&item(written_path(&[query, step]), ""));
        }
        if let Some(end) = self.about.rfind("</Items>") {
            self.about.insert_str(end, &new);
        }
    }

    /// Takes out what is said about a query and its steps.
    pub fn forget(&mut self, query: &str) {
        let of = written_path(&[query]);
        let inside = format!("{of}/");
        let gone: Vec<_> = self.items().map_or_else(Vec::new, |doc| {
            let all = doc.descendants().filter(|n| n.has_tag_name("Item"));
            all.filter(|i| path_of(*i).is_some_and(|p| p == of || p.starts_with(&inside)))
                .map(|i| i.range())
                .collect()
        });
        for r in gone.into_iter().rev() {
            // The reader does not count the mark the text starts with.
            let more = self.about.len() - self.about.trim_start_matches('\u{FEFF}').len();
            self.about.replace_range(r.start + more..r.end + more, "");
        }
    }

    /// Gives a query another name.
    pub fn rename(&mut self, query: &str, name: &str) {
        let place = |n: &str| format!("<ItemPath>{}", escape(&written_path(&[n])));
        let (from, to) = (place(query), place(name));
        for end in ["/", "</ItemPath>"] {
            let of = |p: &str| format!("{p}{end}");
            self.about = self.about.replace(&of(&from), &of(&to));
        }
    }

    fn items(&self) -> Option<Document<'_>> {
        Document::parse(self.about.trim_start_matches('\u{FEFF}')).ok()
    }
}

fn path_of<'a>(item: roxmltree::Node<'a, '_>) -> Option<&'a str> {
    let place = item.descendants().find(|n| n.has_tag_name("ItemPath"))?;
    place.text()
}

/// Where a query or a step of it is: `Section1/Sales%20data/Source`.
fn written_path(names: &[&str]) -> String {
    let mut out = String::from("Section1");
    for name in names {
        out.push('/');
        for b in name.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}
