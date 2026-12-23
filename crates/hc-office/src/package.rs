//! Office files are zip packages of XML parts (Open Packaging
//! Conventions). This reads every part, lets a format change some of them,
//! and writes the package back with every other part exactly as it was.

use std::io::{Cursor, Read, Write};

use crate::{OfficeError, Result};

/// The parts of a package, in their original order.
#[derive(Debug, Clone, Default)]
pub struct Package {
    parts: Vec<(String, Vec<u8>)>,
}

/// One relationship of a part: its id, type, target and whether the
/// target is outside the package (a web address).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rel {
    /// The id parts use to name it, like `rId3`.
    pub id: String,
    /// The relationship type (a URL); its last segment says what it is.
    pub kind: String,
    /// Where it points, relative to the part's folder.
    pub target: String,
    /// The target is outside the package.
    pub external: bool,
}

const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// The most a file may unpack to, and the most one text part may: a small
/// file made to fill the memory stops here. Real ones stay far below.
const MOST: u64 = if cfg!(target_os = "android") {
    600 << 20
} else {
    2 << 30
};
const MOST_TEXT: u64 = MOST / 6;
/// Refuses a zip package that unpacks to an absurd size. Other files, and
/// damaged ones, are left to who reads them.
pub fn check_size(bytes: &[u8]) -> Result<()> {
    check(bytes, MOST, MOST_TEXT)
}

fn check(bytes: &[u8], most: u64, most_text: u64) -> Result<()> {
    if !bytes.starts_with(b"PK") {
        return Ok(());
    }
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return Ok(());
    };
    let too_big = || {
        Err(OfficeError(
            "This file unpacks to far more than any real document. It was not opened.".into(),
        ))
    };
    let mut total = 0u64;
    for i in 0..zip.len() {
        let Ok(part) = zip.by_index(i) else { continue };
        let text = part
            .name()
            .is_ok_and(|n| n.ends_with(".xml") || n.ends_with(".rels"));
        let room = most
            .saturating_sub(total)
            .min(if text { most_text } else { most });
        // Reading stops with an error where a part is larger than the file
        // says it is, so what it says is enough.
        let size = part.size();
        if size > room {
            return too_big();
        }
        total += size;
    }
    Ok(())
}

impl Package {
    /// Reads a package from the bytes of a file.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        check_size(bytes)?;
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| OfficeError(format!("not an office file: {e}")))?;
        let mut parts = Vec::new();
        for i in 0..zip.len() {
            let mut f = zip
                .by_index(i)
                .map_err(|e| OfficeError(format!("damaged file: {e}")))?;
            if f.is_dir() {
                continue;
            }
            let name = f
                .name()
                .map_err(|e| OfficeError(format!("damaged file: {e}")))?
                .to_string();
            let mut data = Vec::new();
            f.read_to_end(&mut data)
                .map_err(|e| OfficeError(format!("damaged part {name}: {e}")))?;
            parts.push((name, data));
        }
        Ok(Self { parts })
    }

    /// The bytes of a part.
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.parts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.as_slice())
    }

    /// A part as text.
    pub fn text(&self, name: &str) -> Option<String> {
        self.get(name)
            .map(|d| String::from_utf8_lossy(d).into_owned())
    }

    /// Replaces a part, or adds it at the end.
    pub fn set(&mut self, name: &str, data: Vec<u8>) {
        match self.parts.iter_mut().find(|(n, _)| n == name) {
            Some((_, d)) => *d = data,
            None => self.parts.push((name.to_string(), data)),
        }
    }

    /// Removes a part.
    pub fn remove(&mut self, name: &str) {
        self.parts.retain(|(n, _)| n != name);
    }

    /// The names of all parts.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|(n, _)| n.as_str())
    }

    /// Writes the package: content types first, then every part.
    pub fn write(&self) -> Result<Vec<u8>> {
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let first = "[Content_Types].xml";
        let ordered = self
            .parts
            .iter()
            .filter(|(n, _)| n == first)
            .chain(self.parts.iter().filter(|(n, _)| n != first));
        for (name, data) in ordered {
            out.start_file(name.as_str(), options)
                .map_err(|e| OfficeError(e.to_string()))?;
            out.write_all(data)
                .map_err(|e| OfficeError(e.to_string()))?;
        }
        let cursor = out.finish().map_err(|e| OfficeError(e.to_string()))?;
        Ok(cursor.into_inner())
    }

    /// The relationships part of `part`, like `word/_rels/document.xml.rels`.
    pub fn rels_name(part: &str) -> String {
        match part.rsplit_once('/') {
            Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
            None => format!("_rels/{part}.rels"),
        }
    }

    /// The relationships of a part.
    pub fn rels(&self, part: &str) -> Vec<Rel> {
        let Some(xml) = self.text(&Self::rels_name(part)) else {
            return Vec::new();
        };
        let Ok(doc) = roxmltree::Document::parse(&xml) else {
            return Vec::new();
        };
        doc.root_element()
            .children()
            .filter(|n| n.has_tag_name((REL_NS, "Relationship")))
            .map(|n| Rel {
                id: n.attribute("Id").unwrap_or_default().to_string(),
                kind: n.attribute("Type").unwrap_or_default().to_string(),
                target: n.attribute("Target").unwrap_or_default().to_string(),
                external: n.attribute("TargetMode") == Some("External"),
            })
            .collect()
    }

    /// Adds a relationship from `part` and returns its new id.
    pub fn add_rel(&mut self, part: &str, kind: &str, target: &str, external: bool) -> String {
        let name = Self::rels_name(part);
        let xml = self.text(&name).unwrap_or_else(|| {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <Relationships xmlns=\"{REL_NS}\"></Relationships>"
            )
        });
        let used: Vec<String> = self.rels(part).into_iter().map(|r| r.id).collect();
        let id = (1..)
            .map(|n| format!("rIdHc{n}"))
            .find(|id| !used.contains(id))
            .unwrap_or_default();
        let mode = if external {
            " TargetMode=\"External\""
        } else {
            ""
        };
        let rel = format!(
            "<Relationship Id=\"{id}\" Type=\"{}\" Target=\"{}\"{mode}/>",
            escape(kind),
            escape(target)
        );
        let xml = match xml.rfind("</Relationships>") {
            Some(at) => format!("{}{rel}{}", &xml[..at], &xml[at..]),
            None => xml.replace("/>", &format!(">{rel}</Relationships>")),
        };
        self.set(&name, xml.into_bytes());
        id
    }

    /// Removes a relationship of `part` by its id.
    pub fn remove_rel(&mut self, part: &str, id: &str) {
        let name = Self::rels_name(part);
        let Some(xml) = self.text(&name) else { return };
        let needle = format!("Id=\"{id}\"");
        let Some(at) = xml.find(&needle) else { return };
        let Some(start) = xml[..at].rfind('<') else {
            return;
        };
        let Some(len) = xml[start..].find("/>") else {
            return;
        };
        let xml = format!("{}{}", &xml[..start], &xml[start + len + 2..]);
        self.set(&name, xml.into_bytes());
    }

    /// Removes the content type entry of a removed part.
    pub fn remove_override(&mut self, part: &str) {
        let name = "[Content_Types].xml";
        let Some(xml) = self.text(name) else { return };
        let attr = format!("PartName=\"/{part}\"");
        let Some(at) = xml.find(&attr) else { return };
        let Some(start) = xml[..at].rfind('<') else {
            return;
        };
        let Some(len) = xml[start..].find("/>") else {
            return;
        };
        let xml = format!("{}{}", &xml[..start], &xml[start + len + 2..]);
        self.set(name, xml.into_bytes());
    }

    /// Makes sure files ending in `ext` have a content type.
    pub fn ensure_default_type(&mut self, ext: &str, content_type: &str) {
        let name = "[Content_Types].xml";
        let Some(xml) = self.text(name) else { return };
        let ext_attr = format!("Extension=\"{ext}\"");
        if xml.to_lowercase().contains(&ext_attr.to_lowercase()) {
            return;
        }
        let entry = format!("<Default {ext_attr} ContentType=\"{content_type}\"/>");
        if let Some(at) = xml.rfind("</Types>") {
            let xml = format!("{}{entry}{}", &xml[..at], &xml[at..]);
            self.set(name, xml.into_bytes());
        }
    }

    /// Makes sure a part has its own content type.
    pub fn ensure_override(&mut self, part: &str, content_type: &str) {
        let name = "[Content_Types].xml";
        let Some(xml) = self.text(name) else { return };
        let attr = format!("PartName=\"/{part}\"");
        if xml.contains(&attr) {
            return;
        }
        let entry = format!("<Override {attr} ContentType=\"{content_type}\"/>");
        if let Some(at) = xml.rfind("</Types>") {
            let xml = format!("{}{entry}{}", &xml[..at], &xml[at..]);
            self.set(name, xml.into_bytes());
        }
    }
}

/// Resolves a relationship target against the folder of `part`.
pub fn resolve(part: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut dirs: Vec<&str> = part.split('/').collect();
    dirs.pop();
    for piece in target.split('/') {
        match piece {
            ".." => {
                dirs.pop();
            }
            "." | "" => {}
            p => dirs.push(p),
        }
    }
    dirs.join("/")
}

/// Escapes text for XML.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_round_trip_and_rels_are_added() {
        let mut p = Package::default();
        p.set(
            "[Content_Types].xml",
            b"<Types xmlns=\"x\"><Default Extension=\"xml\" ContentType=\"a\"/></Types>".to_vec(),
        );
        p.set("word/document.xml", "<doc>نص</doc>".as_bytes().to_vec());
        let id = p.add_rel("word/document.xml", "t/image", "media/a.png", false);
        p.ensure_default_type("png", "image/png");
        p.ensure_default_type("PNG", "image/png");
        let back = Package::read(&p.write().unwrap()).unwrap();
        assert_eq!(back.text("word/document.xml").unwrap(), "<doc>نص</doc>");
        let rels = back.rels("word/document.xml");
        assert_eq!(rels.len(), 1);
        assert_eq!(
            (rels[0].id.as_str(), rels[0].target.as_str()),
            (id.as_str(), "media/a.png")
        );
        let types = back.text("[Content_Types].xml").unwrap();
        assert_eq!(types.matches("png").count(), 2, "{types}");
        assert_eq!(
            resolve("word/document.xml", "media/a.png"),
            "word/media/a.png"
        );
        assert_eq!(
            resolve("ppt/slides/slide1.xml", "../media/i.png"),
            "ppt/media/i.png"
        );
        assert_eq!(escape("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
    }

    #[test]
    fn a_small_file_that_unpacks_to_gigabytes_is_refused() {
        let mut p = Package::default();
        p.set("word/document.xml", vec![b' '; 4 << 20]);
        p.set("word/media/a.bin", vec![0; 4 << 20]);
        let file = p.write().unwrap();
        assert!(file.len() < 1 << 20);
        assert!(check(&file, 16 << 20, 8 << 20).is_ok());
        assert!(check(&file, 6 << 20, 6 << 20).is_err());
        assert!(check(&file, 16 << 20, 2 << 20).is_err());
        // One that lies about it: the sizes are in the list at its end.
        let mut liar = file.clone();
        let real = (4u32 << 20).to_le_bytes();
        for at in 0..liar.len() - 4 {
            if liar[at..at + 4] == real {
                liar[at..at + 4].copy_from_slice(&100u32.to_le_bytes());
            }
        }
        assert!(Package::read(&liar).is_err());
        assert!(check(b"no zip", 1, 1).is_ok());
    }
}
