//! Links on the pages of a PDF: reading those of any program, adding,
//! changing and removing them.
//!
//! [`Links`] keeps a file open while its links are worked on. Places are in
//! points on the page as it is seen, from its top left corner.

use lopdf::{Dictionary, Object, ObjectId, StringFormat, dictionary};

use crate::editor::drawing::{Matrix, around, at, back};
use crate::editor::things::{page_id, seen_page};
use crate::structure::{fail, load, text_string, write};
use crate::{PdfError, Result};

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A page of this file, counted from 1.
    Page(usize),
    /// A web or mail address.
    Web(String),
    /// Something else that other programs make, such as another file. It is
    /// kept as it is.
    Other,
}

/// A link of a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// Page, from 1.
    pub page: usize,
    /// Its place among all that is attached to the page; it names the link
    /// until something is removed.
    pub at: usize,
    /// The box around it: left, top, right, bottom.
    pub bounds: [f32; 4],
    /// Where it goes.
    pub target: Target,
}

/// An address as it is written into a file: a mail address gets `mailto:`,
/// one without a beginning `https://`. Only addresses of the web and of mail
/// are taken; anything else could start a program.
pub fn address(text: &str) -> Result<String> {
    let text = text.trim();
    let bad = || PdfError::Invalid(format!("`{text}` is not a web or mail address"));
    if text.is_empty() || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad());
    }
    let small = text.to_lowercase();
    for start in ["http://", "https://", "mailto:"] {
        if let Some(rest) = small.strip_prefix(start) {
            return if rest.is_empty() {
                Err(bad())
            } else {
                Ok(text.into())
            };
        }
    }
    // A colon before any slash names another kind of address, unless what
    // follows is the number of a port.
    let start = text.split(['/', '?', '#']).next().unwrap_or_default();
    if let Some((_, port)) = start.split_once(':')
        && (port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(bad());
    }
    if let Some((name, host)) = text.split_once('@')
        && !name.is_empty()
        && host.contains('.')
        && !text.contains('/')
    {
        return Ok(format!("mailto:{text}"));
    }
    if !start.contains('.') || start.starts_with('.') || start.ends_with('.') {
        return Err(bad());
    }
    Ok(format!("https://{text}"))
}

/// An address with what is not plain ASCII written in its long way, as PDF
/// asks for.
fn ascii(address: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for b in address.bytes() {
        if b.is_ascii() {
            out.push(b);
        } else {
            out.extend(format!("%{b:02X}").bytes());
        }
    }
    out
}

fn gone() -> PdfError {
    PdfError::Invalid("this link is no longer there".into())
}

/// A file whose links are read and changed.
#[derive(Clone)]
pub struct Links {
    doc: lopdf::Document,
    pages: Vec<ObjectId>,
}

impl Links {
    /// Reads a file.
    pub fn open(bytes: &[u8]) -> Result<Links> {
        let doc = load(bytes)?;
        let pages = doc.get_pages().into_values().collect();
        Ok(Links { doc, pages })
    }

    /// The file with the changes.
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        write(&mut self.doc)
    }

    /// Number of pages.
    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    /// Width and height of a page as it is seen.
    pub fn page_size(&self, page: usize) -> Result<(f32, f32)> {
        let (_, (w, h)) = seen_page(&self.doc, page_id(&self.doc, page)?)?;
        Ok((w as f32, h as f32))
    }

    fn follow<'a>(&'a self, o: &'a Object) -> &'a Object {
        self.doc.dereference(o).map_or(&Object::Null, |(_, o)| o)
    }

    fn entry<'a>(&'a self, dict: &'a Dictionary, key: &[u8]) -> &'a Object {
        dict.get(key).map_or(&Object::Null, |o| self.follow(o))
    }

    fn attached(&self, page: ObjectId) -> Vec<Object> {
        let page = self.doc.get_dictionary(page).ok();
        let list = page.and_then(|p| self.entry(p, b"Annots").as_array().ok());
        list.cloned().unwrap_or_default()
    }

    fn attach(&mut self, page: ObjectId, list: Vec<Object>) -> Result<()> {
        let page = self.doc.get_dictionary_mut(page).map_err(fail)?;
        let old = page.get(b"Annots").ok();
        if let Some(id) = old.and_then(|o| o.as_reference().ok()) {
            self.doc.objects.insert(id, Object::Array(list));
        } else {
            page.set("Annots", Object::Array(list));
        }
        Ok(())
    }

    /// The page a destination names, from 1.
    fn page_of(&self, to: &Object, deep: usize) -> Option<usize> {
        if deep > 8 {
            return None;
        }
        match self.follow(to) {
            Object::Array(a) => match a.first()? {
                Object::Reference(id) => self.pages.iter().position(|p| p == id).map(|n| n + 1),
                Object::Integer(n) => {
                    let n = usize::try_from(*n).ok()?;
                    (n < self.pages.len()).then_some(n + 1)
                }
                _ => None,
            },
            Object::Dictionary(d) => self.page_of(d.get(b"D").ok()?, deep + 1),
            Object::Name(name) => self.page_of(self.named(name)?, deep + 1),
            Object::String(name, _) => self.page_of(self.named(name)?, deep + 1),
            _ => None,
        }
    }

    /// The place the file knows by a name.
    fn named(&self, name: &[u8]) -> Option<&Object> {
        let root = self.doc.catalog().ok()?;
        if let Ok(old) = self.entry(root, b"Dests").as_dict()
            && let Ok(o) = old.get(name)
        {
            return Some(o);
        }
        let names = self.entry(root, b"Names").as_dict().ok()?;
        let mut todo = vec![self.entry(names, b"Dests").as_dict().ok()?];
        let mut steps = 0;
        while let Some(node) = todo.pop() {
            steps += 1;
            if steps > 10_000 {
                return None;
            }
            if let Ok(list) = self.entry(node, b"Names").as_array() {
                for pair in list.chunks_exact(2) {
                    if self.follow(&pair[0]).as_str().is_ok_and(|n| n == name) {
                        return Some(&pair[1]);
                    }
                }
            }
            let kids = self.entry(node, b"Kids").as_array();
            let kids = kids.map(Vec::as_slice).unwrap_or_default();
            todo.extend(kids.iter().filter_map(|k| self.follow(k).as_dict().ok()));
        }
        None
    }

    fn target(&self, link: &Dictionary) -> Target {
        let page = |o: &Object| self.page_of(o, 0).map_or(Target::Other, Target::Page);
        if let Ok(to) = link.get(b"Dest") {
            return page(to);
        }
        let Ok(act) = self.entry(link, b"A").as_dict() else {
            return Target::Other;
        };
        match self.entry(act, b"S").as_name() {
            Ok(b"GoTo") => act.get(b"D").map_or(Target::Other, page),
            Ok(b"URI") => match self.entry(act, b"URI") {
                Object::String(s, _) => Target::Web(text_string(s)),
                _ => Target::Other,
            },
            _ => Target::Other,
        }
    }

    /// The links of a page, from the lowest to the one on top.
    pub fn list(&self, page: usize) -> Result<Vec<Link>> {
        let id = page_id(&self.doc, page)?;
        let (to_page, _) = seen_page(&self.doc, id)?;
        let seen = back(&to_page).ok_or_else(gone)?;
        let mut out = Vec::new();
        for (n, o) in self.attached(id).iter().enumerate() {
            let Ok(dict) = self.follow(o).as_dict() else {
                continue;
            };
            if !matches!(self.entry(dict, b"Subtype").as_name(), Ok(b"Link")) {
                continue;
            }
            let rect = self.entry(dict, b"Rect").as_array();
            let rect: Vec<f64> = (rect.map(Vec::as_slice).unwrap_or_default().iter())
                .filter_map(|o| self.follow(o).as_float().ok())
                .map(f64::from)
                .collect();
            let [a, b, c, d] = rect[..] else { continue };
            let Some(b) = around(&[at(&seen, [a, b]), at(&seen, [c, d])]) else {
                continue;
            };
            out.push(Link {
                page,
                at: n,
                bounds: b.map(|v| v as f32),
                target: self.target(dict),
            });
        }
        Ok(out)
    }

    /// The links of all pages.
    pub fn all(&self) -> Result<Vec<Link>> {
        let pages = self.pages();
        let mut out = Vec::new();
        for page in 1..=pages {
            crate::step(page - 1, pages)?;
            out.extend(self.list(page)?);
        }
        Ok(out)
    }

    /// Says in a link where it goes.
    fn point(&self, link: &mut Dictionary, target: &Target) -> Result<()> {
        let act = match target {
            Target::Web(to) => dictionary! {
                "S" => "URI",
                "URI" => Object::String(ascii(&address(to)?), StringFormat::Literal),
            },
            Target::Page(page) => {
                let id = page_id(&self.doc, *page)?;
                // The top left corner as it is seen; the size stays.
                let (to_page, _) = seen_page(&self.doc, id)?;
                let [x, y] = at(&to_page, [0.0, 0.0]);
                let to = vec![
                    Object::Reference(id),
                    "XYZ".into(),
                    Object::Real(x as f32),
                    Object::Real(y as f32),
                    Object::Null,
                ];
                dictionary! { "S" => "GoTo", "D" => to }
            }
            Target::Other => {
                return Err(PdfError::Invalid(
                    "give a web address or a page of this file".into(),
                ));
            }
        };
        link.remove(b"Dest");
        // What the page of a web site was called there.
        link.remove(b"PA");
        link.set("A", act);
        Ok(())
    }

    fn rect(&self, id: ObjectId, bounds: [f32; 4]) -> Result<Vec<Object>> {
        let (to_page, (w, h)): (Matrix, _) = seen_page(&self.doc, id)?;
        let [l, t, r, b] = bounds.map(f64::from);
        let (l, r) = (l.min(r).max(0.0), l.max(r).min(w));
        let (t, b) = (t.min(b).max(0.0), t.max(b).min(h));
        // Not a number makes these false as well.
        if !(r - l >= 1.0 && b - t >= 1.0) {
            return Err(PdfError::Invalid("the area is off the page".into()));
        }
        let rect = around(&[at(&to_page, [l, t]), at(&to_page, [r, b])]).ok_or_else(gone)?;
        Ok(rect.iter().map(|v| Object::Real(*v as f32)).collect())
    }

    /// Puts a link on a page, over the others. Gives its place.
    pub fn add(&mut self, page: usize, bounds: [f32; 4], target: &Target) -> Result<usize> {
        let id = page_id(&self.doc, page)?;
        let mut link = dictionary! {
            "Type" => "Annot", "Subtype" => "Link", "F" => 4,
            "Rect" => self.rect(id, bounds)?,
            "Border" => vec![0.into(), 0.into(), 0.into()],
            "H" => "I", "P" => id,
        };
        self.point(&mut link, target)?;
        let link = self.doc.add_object(link);
        let mut all = self.attached(id);
        all.push(link.into());
        let place = all.len() - 1;
        self.attach(id, all)?;
        Ok(place)
    }

    /// Changes one link.
    fn with(
        &mut self,
        page: usize,
        n: usize,
        make: impl FnOnce(&Links, ObjectId, &mut Dictionary) -> Result<()>,
    ) -> Result<()> {
        if !self.list(page)?.iter().any(|l| l.at == n) {
            return Err(gone());
        }
        let id = page_id(&self.doc, page)?;
        let mut all = self.attached(id);
        let old = all.get_mut(n).ok_or_else(gone)?;
        let mut dict = self.follow(old).as_dict().map_err(fail)?.clone();
        make(self, id, &mut dict)?;
        if let Ok(own) = old.as_reference() {
            self.doc.objects.insert(own, dict.into());
            return Ok(());
        }
        *old = dict.into();
        self.attach(id, all)
    }

    /// Makes a link go elsewhere.
    pub fn aim(&mut self, page: usize, n: usize, target: &Target) -> Result<()> {
        self.with(page, n, |s, _, link| s.point(link, target))
    }

    /// Gives a link another place on its page.
    pub fn place(&mut self, page: usize, n: usize, bounds: [f32; 4]) -> Result<()> {
        self.with(page, n, |s, id, link| {
            link.set("Rect", s.rect(id, bounds)?);
            // The stretches of words it lay on, and how it was drawn there.
            link.remove(b"QuadPoints");
            link.remove(b"AP");
            Ok(())
        })
    }

    /// Removes links of a page; what they lie on stays.
    pub fn remove(&mut self, page: usize, links: &[usize]) -> Result<()> {
        let there = self.list(page)?;
        if !links.iter().all(|n| there.iter().any(|l| l.at == *n)) {
            return Err(gone());
        }
        let id = page_id(&self.doc, page)?;
        let mut n = 0;
        let mut all = self.attached(id);
        all.retain(|o| {
            let goes = links.contains(&n);
            n += 1;
            if goes && let Ok(id) = o.as_reference() {
                self.doc.objects.remove(&id);
            }
            !goes
        });
        self.attach(id, all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, PageSize};

    fn file(turn: i64) -> Vec<u8> {
        let size = PageSize {
            width: 400.0,
            height: 600.0,
        };
        let made = Document::blank(&[size; 3]).unwrap().to_bytes().unwrap();
        let mut doc = load(&made).unwrap();
        for (_, id) in doc.get_pages() {
            doc.get_dictionary_mut(id).unwrap().set("Rotate", turn);
        }
        write(&mut doc).unwrap()
    }

    #[test]
    fn links_are_added_seen_changed_and_removed() {
        for turn in [0, 90, 180, 270] {
            let mut f = Links::open(&file(turn)).unwrap();
            let web = Target::Web("example.org/a page?q=ع".replace(' ', "-"));
            let box_ = [50.0, 60.0, 150.0, 80.0];
            assert_eq!(f.add(1, box_, &web).unwrap(), 0);
            assert_eq!(
                f.add(1, [50.0, 100.0, 90.0, 120.0], &Target::Page(3))
                    .unwrap(),
                1
            );
            let bytes = f.to_bytes().unwrap();

            // The reader finds both where they were put.
            let doc = Document::from_bytes(bytes.clone()).unwrap();
            let seen = doc.links(1).unwrap();
            assert_eq!(seen.len(), 2, "turned {turn}");
            assert_eq!(
                seen[0].target,
                crate::look::Target::Web("https://example.org/a-page?q=%D8%B9".into())
            );
            assert_eq!(seen[1].target, crate::look::Target::Page(3));
            let (w, h) = f.page_size(1).unwrap();
            let a = seen[0].area;
            for (is, wanted) in [(a[0] * w, 50.0), (a[1] * h, 60.0), (a[2] * w, 150.0)] {
                assert!((is - wanted).abs() < 0.6, "turned {turn}: {a:?}");
            }

            let mut f = Links::open(&bytes).unwrap();
            let all = f.all().unwrap();
            assert_eq!(all[1].target, Target::Page(3));
            assert!((all[0].bounds[1] - 60.0).abs() < 0.1);
            f.aim(1, 0, &Target::Page(2)).unwrap();
            f.place(1, 0, [10.0, 20.0, 60.0, 40.0]).unwrap();
            f.remove(1, &[1]).unwrap();
            let left = Links::open(&f.to_bytes().unwrap()).unwrap().all().unwrap();
            assert_eq!(left.len(), 1);
            assert_eq!(left[0].target, Target::Page(2));
            assert!((left[0].bounds[3] - 40.0).abs() < 0.1);
            assert!(f.aim(1, 5, &Target::Page(2)).is_err());
            assert!(f.add(1, box_, &Target::Page(9)).is_err());
            assert!(f.add(1, [500.0, 10.0, 900.0, 20.0], &web).is_err() || turn % 180 != 0);
        }
    }

    #[test]
    fn a_name_of_a_place_is_followed() {
        let mut doc = load(&file(0)).unwrap();
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let leaf = doc.add_object(dictionary! {
            "Names" => vec![Object::string_literal("end"),
                dictionary! { "D" => vec![pages[2].into(), "Fit".into()] }.into()],
        });
        let tree = dictionary! { "Dests" => dictionary! { "Kids" => vec![leaf.into()] } };
        doc.catalog_mut().unwrap().set("Names", tree);
        let link = |to: Object| {
            Object::from(dictionary! {
                "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 50.into(), 50.into()],
                "Dest" => to,
            })
        };
        let list = vec![
            link(Object::string_literal("end")),
            link(Object::string_literal("nowhere")),
        ];
        doc.get_dictionary_mut(pages[0])
            .unwrap()
            .set("Annots", list);
        let all = Links::open(&write(&mut doc).unwrap())
            .unwrap()
            .all()
            .unwrap();
        assert_eq!(all[0].target, Target::Page(3));
        assert_eq!(all[1].target, Target::Other);
    }

    #[test]
    fn addresses_are_completed_and_programs_refused() {
        for (typed, whole) in [
            ("example.org", "https://example.org"),
            (" http://a.b/c ", "http://a.b/c"),
            ("example.org:8080/x", "https://example.org:8080/x"),
            ("sam@example.org", "mailto:sam@example.org"),
            ("mailto:sam@example.org", "mailto:sam@example.org"),
        ] {
            assert_eq!(address(typed).unwrap(), whole);
        }
        for bad in [
            "",
            "hello",
            "two words.org",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "C:\\a.exe",
            "https://",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }
}
