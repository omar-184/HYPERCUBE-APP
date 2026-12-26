//! The countries of the world, and the states of some, for map charts. Made by
//! `tools/make-world.py`, which tells how the file is laid out, from Natural Earth's maps.

use std::collections::HashMap;
use std::sync::OnceLock;

static FILE: &[u8] = include_bytes!("../data/world.bin");

/// A country, or a state or province of one.
#[derive(Debug, Default)]
pub struct Place {
    pub state: bool,
    /// The two letters of its country.
    pub country: String,
    /// What it is called: first the English and the Arabic name to show.
    pub names: Vec<String>,
    /// Its outlines: degrees east and north.
    pub rings: Vec<Vec<[f32; 2]>>,
}

impl Place {
    /// Its name in letters like those of `like`.
    pub fn name(&self, arabic: bool) -> &str {
        let at = usize::from(arabic);
        self.names.get(at).or(self.names.first()).map_or("", String::as_str)
    }
}

struct World {
    /// Countries first, the large ones before those that lie in them.
    places: Vec<Place>,
    /// Which places a plain name may stand for.
    by_name: HashMap<String, Vec<usize>>,
}

fn world() -> &'static World {
    static WORLD: OnceLock<World> = OnceLock::new();
    WORLD.get_or_init(|| {
        let places = read(FILE).unwrap_or_default();
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, p) in places.iter().enumerate() {
            for name in &p.names {
                let at = by_name.entry(plain(name)).or_default();
                if at.last() != Some(&i) {
                    at.push(i);
                }
            }
        }
        by_name.remove("");
        World { places, by_name }
    })
}

/// All there are: countries first, and a place that lies in another after it.
pub fn places() -> &'static [Place] {
    &world().places
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }
    fn short(&mut self) -> Option<usize> {
        Some(usize::from(u16::from_le_bytes([self.byte()?, self.byte()?])))
    }
    fn text(&mut self, len: usize) -> Option<String> {
        let (text, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(String::from_utf8_lossy(text).into_owned())
    }
    fn step(&mut self) -> Option<i32> {
        let mut n = 0u32;
        for shift in (0..28).step_by(7) {
            let b = self.byte()?;
            n |= u32::from(b & 127) << shift;
            if b < 128 {
                break;
            }
        }
        let half = (n >> 1) as i32;
        Some(if n & 1 == 0 { half } else { -half - 1 })
    }
}

fn read(file: &[u8]) -> Option<Vec<Place>> {
    let mut r = Reader(file);
    let count = r.short()?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let state = r.byte()? == 1;
        let country = r.text(2)?;
        let len = r.short()?;
        let names = r.text(len)?.lines().map(str::to_string).collect();
        let rings = r.short()?;
        let mut place = Place { state, country, names, rings: Vec::with_capacity(rings) };
        for _ in 0..rings {
            let points = r.short()?;
            let (mut x, mut y) = (0i32, 0i32);
            let mut ring = Vec::with_capacity(points);
            for _ in 0..points {
                x += r.step()?;
                y += r.step()?;
                ring.push([x as f32 / 100.0, y as f32 / 100.0]);
            }
            place.rings.push(ring);
        }
        out.push(place);
    }
    Some(out)
}

/// A name as it is looked up: small letters without marks over them, one shape for Arabic letters
/// people write in several, single spaces and no other signs.
fn plain(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ì'..='ï' | 'ī' | 'ı' => 'i',
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ç' | 'ć' | 'č' => 'c',
            'ñ' | 'ń' | 'ň' => 'n',
            'ş' | 'š' | 'ś' | 'ș' => 's',
            'ţ' | 'ț' | 'ť' => 't',
            'ý' | 'ÿ' => 'y',
            'ž' | 'ź' | 'ż' => 'z',
            'ğ' => 'g',
            'ł' => 'l',
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            // Marks over and under letters, the stroke that draws a word out, dots and apostrophes.
            '\u{300}'..='\u{36f}' | '\u{64b}'..='\u{65f}' | '\u{640}' | '.' | '\'' | '’' | '‘' | '`' => continue,
            '&' => {
                out.push_str(" and ");
                continue;
            }
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        out.push(c);
    }
    let words: Vec<&str> = out.split_whitespace().filter(|w| *w != "the").collect();
    words.join(" ")
}

/// The places names stand for, as numbers in [`places`]. A name can stand for several (Georgia):
/// the kind most of the names are of is taken, and the country most of the states are in. `within`
/// names the country a place is in, where the data says.
pub fn find(names: &[&str], within: &[&str]) -> Vec<Option<usize>> {
    let w = world();
    let look = |name: &str| w.by_name.get(&plain(name)).map_or(&[][..], Vec::as_slice);
    let country = |i: usize| w.places.get(i).map_or("", |p| p.country.as_str());
    let is_state = |i: usize| w.places.get(i).is_some_and(|p| p.state);
    let mut could: Vec<Vec<usize>> = names.iter().map(|n| look(n).to_vec()).collect();
    for (own, outer) in could.iter_mut().zip(within) {
        let outer = look(outer).iter().copied().find(|i| !is_state(*i));
        if let Some(outer) = outer {
            own.retain(|i| is_state(*i) && country(*i) == country(outer));
        }
    }
    let count = |states: bool| could.iter().filter(|c| c.iter().any(|i| is_state(*i) == states)).count();
    let states = count(true) > count(false);
    let mut in_country: HashMap<&str, usize> = HashMap::new();
    for own in &could {
        let mut seen: Vec<&str> = own.iter().filter(|i| is_state(**i)).map(|i| country(*i)).collect();
        seen.dedup();
        for c in seen {
            *in_country.entry(c).or_default() += 1;
        }
    }
    let rank = |i: usize| (is_state(i) == states, in_country.get(country(i)).copied().unwrap_or(0));
    could.iter().map(|own| own.iter().copied().rev().max_by_key(|i| rank(*i))).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn named(names: &[&str]) -> Vec<String> {
        let found = find(names, &[]).into_iter();
        found.map(|i| i.map_or("-".into(), |i| format!("{}{}", places()[i].name(false), if places()[i].state { "*" } else { "" }))).collect()
    }

    #[test]
    fn the_file_is_read_whole() {
        let mut r = Reader(FILE);
        assert_eq!(r.short(), Some(places().len()));
        assert!(places().len() > 500);
        for p in places() {
            assert!(!p.rings.is_empty(), "{:?}", p.names);
            assert!(p.rings.iter().flatten().all(|[x, y]| x.abs() <= 180.0 && y.abs() <= 90.0), "{:?}", p.names);
        }
        // Every country has an English and an Arabic name.
        for p in places().iter().filter(|p| !p.state && p.country != "--") {
            assert!(!p.name(false).is_empty() && !p.name(true).is_ascii(), "{:?}", p.names);
        }
    }

    #[test]
    fn names_are_found_as_people_write_them() {
        assert_eq!(named(&["USA", "u.k.", "الإمارات", "الامارات", "سوريا", "The Gambia"]), [
            "United States",
            "United Kingdom",
            "United Arab Emirates",
            "United Arab Emirates",
            "Syria",
            "The Gambia"
        ]);
        assert_eq!(named(&["Côte d'Ivoire", "FR", "DEU", "Atlantis", "", "Türkiye"]), ["Côte d'Ivoire", "France", "Germany", "-", "-", "Turkey"]);
    }

    #[test]
    fn a_name_of_two_places_goes_with_the_others() {
        assert_eq!(named(&["Georgia", "Armenia"]), ["Georgia", "Armenia"]);
        assert_eq!(named(&["Georgia", "Texas", "Ohio"]), ["Georgia*", "Texas*", "Ohio*"]);
        assert_eq!(named(&["CA", "TX", "WA", "DE"]), ["California*", "Texas*", "Washington*", "Delaware*"]);
        let found = find(&["Georgia"], &["USA"])[0].unwrap();
        assert!(places()[found].state);
    }
}
