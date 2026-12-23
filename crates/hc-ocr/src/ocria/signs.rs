//! A second look at right-to-left lines (added for this app, not part of
//! OCRia).
//!
//! The Arabic reader has no letters for signs such as ≥, µ, ± and ½, and
//! leaves them out without a word: half a tablet becomes a tablet. Here a
//! line is cut into words by its ink; what holds no Arabic is read by the
//! Latin reader, which knows those signs, and ink that neither can read is
//! told as [`UNREAD`].

use super::OcriaError;
use super::img::{Img, otsu};
use super::rec::{Read, Recognizer};

/// Stands for a sign that was seen and could not be read.
pub const UNREAD: &str = "[?]";

/// A Latin reading below this is not believed.
const LATIN_CONF: f32 = 0.6;
/// ... nor a lone digit where the Arabic reader saw nothing: an arrow reads
/// as "1" at 0.77.
const DIGIT_CONF: f32 = 0.9;

/// One word of a line by its ink.
struct Word {
    from: usize,
    to: usize,
    /// Whether the ink has the size of a sign, not of a speck or a rule.
    sign: bool,
    /// The sign it is by its shape alone.
    drawn: Option<Drawn>,
}

/// Signs known by their shape. The readers take them for letters or digits
/// ("ظ 10" for "≥ 10", "4 128" for "↓ 128"), on one processor and not on
/// another, and either would be a wrong dose or result.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drawn {
    AtLeast,
    AtMost,
    /// An arrow up or down.
    Arrow,
}

/// The sign that the ink of a word draws. `dark` tells the ink, column first.
fn drawn(wide: usize, high: usize, dark: impl Fn(usize, usize) -> bool) -> Option<Drawn> {
    // First and last ink of each row.
    let ends: Vec<Option<(usize, usize)>> = (0..high)
        .map(|y| {
            let first = (0..wide).find(|&x| dark(x, y))?;
            Some((first, (0..wide).rfind(|&x| dark(x, y))?))
        })
        .collect();
    let top = ends.iter().position(Option::is_some)?;
    let bottom = ends.iter().rposition(Option::is_some)?;
    if wide < 6 || bottom - top < 7 {
        return None;
    }
    let ends = &ends[top..=bottom];
    match ends.iter().position(Option::is_none) {
        Some(gap) => comparison(wide, gap, ends, |x, y| dark(x, top + y)),
        None => {
            let rows: Vec<(usize, usize)> = ends.iter().copied().flatten().collect();
            let turned: Vec<(usize, usize)> = rows.iter().copied().rev().collect();
            (points_up(wide, &rows) || points_up(wide, &turned)).then_some(Drawn::Arrow)
        }
    }
}

/// ≥ or ≤: an open angle above the row `gap`, and one flat bar under it.
fn comparison(
    wide: usize,
    gap: usize,
    ends: &[Option<(usize, usize)>],
    dark: impl Fn(usize, usize) -> bool,
) -> Option<Drawn> {
    let bar = gap + ends[gap..].iter().position(Option::is_some)?;
    let part = |share: f32, of: usize| share * of as f32;
    let flat = (ends[bar..].iter())
        .all(|e| e.is_some_and(|(from, to)| (to - from + 1) as f32 >= part(0.8, wide)))
        && (bar..ends.len())
            .all(|y| (0..wide).filter(|&x| dark(x, y)).count() as f32 >= part(0.8, wide));
    if !flat
        || (ends.len() - bar) as f32 > part(0.25, ends.len())
        || (gap as f32) < part(0.4, ends.len())
    {
        return None;
    }
    // How much of the angle's height a quarter of its columns spans, and
    // whether its middle is empty there.
    let side = |columns: std::ops::Range<usize>| {
        let (mut span, mut open) = (0, 0);
        let count = columns.len().max(1);
        for x in columns {
            let first = (0..gap).find(|&y| dark(x, y));
            let last = (0..gap).rfind(|&y| dark(x, y));
            if let (Some(first), Some(last)) = (first, last) {
                span += last - first + 1;
            }
            open += usize::from(!dark(x, gap / 2));
        }
        (
            span as f32 / (count * gap) as f32,
            open as f32 / count as f32,
        )
    };
    let quarter = (wide / 4).max(2);
    let left = side(0..quarter);
    let right = side(wide - quarter..wide);
    let opens = |s: (f32, f32)| s.0 >= 0.75 && s.1 >= 0.75;
    let closes = |s: (f32, f32)| (0.1..=0.65).contains(&s.0) && s.1 <= 0.5;
    if opens(left) && closes(right) {
        Some(Drawn::AtLeast)
    } else if closes(left) && opens(right) {
        Some(Drawn::AtMost)
    } else {
        None
    }
}

/// Whether the rows, from the top, draw an arrow: a tip that grows wide on
/// both sides alike, then a thin line. A cross grows at once, a 1 and a 4 on
/// one side only.
fn points_up(wide: usize, rows: &[(usize, usize)]) -> bool {
    let share = |(from, to): (usize, usize)| (to - from + 1) as f32 / wide as f32;
    let high = rows.len();
    let widest = (0..high)
        .max_by(|&a, &b| share(rows[a]).total_cmp(&share(rows[b])).then(b.cmp(&a)))
        .unwrap_or(0);
    let stem = &rows[(widest + high / 8 + 1).min(high)..];
    if widest < 3
        || widest * 2 > high
        || share(rows[0]) > 0.5
        || stem.len() * 3 < high
        || stem.iter().any(|&r| share(r) > 0.4)
    {
        return false;
    }
    let axis = stem.iter().map(|&(a, b)| (a + b) as f32 / 2.0).sum::<f32>() / stem.len() as f32;
    let slack = wide as f32 * 0.1 + 1.0;
    let even = rows[..=widest]
        .iter()
        .all(|&(a, b)| ((a + b) as f32 / 2.0 - axis).abs() <= slack);
    let grows = rows[..=widest].windows(2).all(|w| {
        let step = share(w[1]) - share(w[0]);
        (-0.1..=0.45).contains(&step)
    });
    even && grows
}

/// The words of a line picture, from the left: columns split where a gap is
/// wider than the gaps inside a word.
fn ink_words(line: &Img) -> Vec<Word> {
    let g = line.to_gray();
    let cut = otsu(g.data.iter().copied());
    let dark = |x: usize, y: usize| g.data[y * g.w + x] <= cut;
    let space = (g.h as f32 * 0.17).max(2.0) as usize;
    let mut out: Vec<Word> = Vec::new();
    for x in (0..g.w).filter(|&x| (0..g.h).any(|y| dark(x, y))) {
        match out.last_mut() {
            Some(last) if x - last.to <= space => last.to = x + 1,
            _ => out.push(Word {
                from: x,
                to: x + 1,
                sign: false,
                drawn: None,
            }),
        }
    }
    for w in &mut out {
        let rows: Vec<usize> = (0..g.h)
            .filter(|&y| (w.from..w.to).any(|x| dark(x, y)))
            .collect();
        let tall = rows.last().unwrap_or(&0) - rows.first().unwrap_or(&0) + 1;
        let (h, wide) = (g.h as f32, (w.to - w.from) as f32);
        w.sign = w.from > 1
            && w.to + 1 < g.w
            && (0.3..0.85).contains(&(tall as f32 / h))
            && (0.2..1.2).contains(&(wide / h));
        w.drawn = drawn(w.to - w.from, g.h, |x, y| dark(w.from + x, y));
    }
    out
}

fn is_arabic(c: char) -> bool {
    crate::layout::is_rtl_char(c)
}

/// Whether a Latin reading is one that can stand in an Arabic line: a
/// number, a unit, a sign or a code, not letters guessed from Arabic ink.
fn stands(text: &str, conf: f32, own_empty: bool) -> bool {
    let lone_digits = text.chars().all(|c| c.is_ascii_digit());
    !text.is_empty()
        && !text.chars().any(|c| c.is_whitespace() || is_arabic(c))
        && conf
            >= match text {
                "-" | "–" | "≥" | "≤" | "×" | "±" => 0.45,
                _ if own_empty && lone_digits => DIGIT_CONF,
                _ => LATIN_CONF,
            }
}

/// The signs the Arabic reader has no letters for.
const SIGNS: &str = "≥≤±½¼¾×µμ°²³⁹→";

fn has_sign(text: &str) -> bool {
    text.chars().any(|c| SIGNS.contains(c)) || matches!(text, "1/2" | "1/4" | "3/4")
}

/// A lone letter that an arrow or a bracket is taken for.
fn arrow_like(text: &str) -> bool {
    matches!(
        text,
        "†" | "‡" | "V" | "J" | "T" | "I" | "l" | "|" | "1" | "Y"
    )
}

/// A word cut from the page, as it stands there, in the order it is read
/// in an Arabic line: 01-12-2026 is the date 2026-12-01, L/10⁹ the unit
/// 10⁹/L, and a full stop on the left ends the word.
fn in_reading_order(text: &str) -> String {
    let digits = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit() || c == '.');
    let parts: Vec<&str> = text.split('-').collect();
    if parts.len() > 1 && parts.iter().all(|p| digits(p)) {
        return parts.into_iter().rev().collect::<Vec<_>>().join("-");
    }
    if let Some((unit, number)) = text.split_once('/')
        && !unit.is_empty()
        && unit.chars().all(char::is_alphabetic)
        && number.starts_with(|c: char| c.is_ascii_digit())
    {
        return format!("{number}/{unit}");
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(end @ ('.' | ',' | ':' | '،' | '؛')), Some(next)) if next.is_alphabetic() => {
            format!("{}{end}", &text[end.len_utf8()..])
        }
        _ => text.to_string(),
    }
}

/// `text` as the first reading had it, when that is the same word less a
/// letter that was read from its edge ("LGPU" for "GPU").
fn as_first_read(text: &str, first: &[&str]) -> String {
    let edge = |f: &&&str| {
        let rest = (text.strip_suffix(**f)).or_else(|| text.strip_prefix(**f));
        // Capitals only: "mmol" is not "mol".
        let capitals = f.len() > 1 && f.chars().all(|c| c.is_ascii_uppercase());
        capitals && rest.is_some_and(|r| r.chars().count() == 1 && !has_sign(r))
    };
    first.iter().find(edge).map_or(text, |f| f).to_string()
}

/// What a word of the line is read as.
enum Chosen {
    Arabic(String),
    Latin(String),
    Unread,
}

/// Reads `line`, which the Arabic reader read as `read`, word by word. None
/// when the first reading left nothing out.
fn second_look(
    line: &Img,
    read: &Read,
    arabic: &Recognizer,
    latin: &Recognizer,
) -> Result<Option<Read>, OcriaError> {
    let first: Vec<&str> = read.0.split_whitespace().collect();
    let words = ink_words(line);
    if words.is_empty() || words.len() > 60 {
        return Ok(None);
    }
    let cut = |from: usize, to: usize| {
        let pad = line.h / 10;
        line.crop_rect(from.saturating_sub(pad), 0, (to + pad).min(line.w), line.h)
    };
    let crops: Vec<Img> = words.iter().map(|w| cut(w.from, w.to)).collect();
    let refs: Vec<&Img> = crops.iter().collect();
    let own = arabic.read(&refs)?;
    let other = latin.read(&refs)?;
    let holds_arabic = |i: usize| {
        if words[i].drawn.is_some() {
            return false;
        }
        let (text, conf) = (own[i].0.trim(), own[i].1);
        // One stray Arabic letter for a clear sign: "ک" for "≤".
        let a_sign = text.chars().count() == 1 && has_sign(&other[i].0) && other[i].1 > conf;
        conf >= 0.5 && !a_sign && text.chars().any(is_arabic_text)
    };
    let mut chosen: Vec<Option<Chosen>> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if holds_arabic(i) {
            chosen.push(Some(Chosen::Arabic(in_reading_order(own[i].0.trim()))));
            i += 1;
            continue;
        }
        // Words side by side without Arabic are read as one piece too: a
        // unit is read better beside its number.
        let mut end = i + 1;
        while end < words.len() && !holds_arabic(end) {
            end += 1;
        }
        let whole = &latin.read(&[&cut(words[i].from, words[end - 1].to)])?[0];
        let parts: Vec<&str> = whole.0.split_whitespace().collect();
        let together = parts.len() == end - i;
        for k in i..end {
            if let Some(sign) = words[k].drawn {
                chosen.push(Some(match sign {
                    Drawn::AtLeast => Chosen::Latin("≥".to_string()),
                    Drawn::AtMost => Chosen::Latin("≤".to_string()),
                    Drawn::Arrow => Chosen::Unread,
                }));
                continue;
            }
            let empty = own[k].0.trim().is_empty();
            let alone = other[k].0.trim();
            let part = if together { parts[k - i] } else { "" };
            // "μ" and "g", each lost by one of the readings.
            if matches!(part, "μ" | "µ") && matches!(alone, "g" | "L" | "l") {
                chosen.push(Some(Chosen::Latin(format!("{part}{alone}"))));
                continue;
            }
            // The longer of two good readings: µ is easily lost from µg.
            let best = [(alone, other[k].1), (part, whole.1)]
                .into_iter()
                .filter(|(t, c)| stands(t, *c, empty))
                .max_by_key(|(t, _)| t.chars().count());
            chosen.push(match best {
                Some((t, _)) if empty && arrow_like(t) && words[k].sign => Some(Chosen::Unread),
                Some((t, _)) => Some(Chosen::Latin(as_first_read(&in_reading_order(t), &first))),
                None if !empty && own[k].1 >= LATIN_CONF => {
                    Some(Chosen::Arabic(own[k].0.trim().to_string()))
                }
                None if words[k].sign => Some(Chosen::Unread),
                None => None,
            });
        }
        i = end;
    }
    let left_out = chosen.iter().flatten().any(|c| match c {
        Chosen::Latin(t) => {
            !first.contains(&t.as_str()) && (has_sign(t) || t.chars().any(|c| c.is_ascii_digit()))
        }
        Chosen::Unread => true,
        Chosen::Arabic(_) => false,
    });
    let latin_words = |f: &dyn Fn(&str) -> bool| {
        (chosen.iter().flatten())
            .filter(|c| matches!(c, Chosen::Latin(t) if f(t)))
            .count()
    };
    let letters = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count() > 2;
    let arabic_words = (chosen.iter().flatten())
        .filter(|c| matches!(c, Chosen::Arabic(_)))
        .count();
    if !left_out
        && read.2.is_empty()
        && chosen.iter().flatten().count() == first.len()
        && first.len() == words.len()
        && latin_words(&letters) == 0
    {
        // Nothing to add but where each word stands, from the right.
        let wide = line.w.max(1) as f32;
        let spans = (words.iter().rev())
            .map(|w| (w.from as f32 / wide, w.to as f32 / wide))
            .collect();
        return Ok(Some((read.0.clone(), read.1, spans)));
    }
    if !left_out || arabic_words == 0 || latin_words(&letters) > arabic_words {
        return Ok(None);
    }
    // Nothing that was read may go missing.
    let latin_letters = |t: &str| {
        t.chars()
            .filter(|c| c.is_ascii_alphabetic() || matches!(c, 'µ' | 'μ'))
            .count()
    };
    let kept: usize = (chosen.iter().flatten())
        .map(|c| match c {
            Chosen::Latin(t) | Chosen::Arabic(t) => latin_letters(t),
            Chosen::Unread => 0,
        })
        .sum();
    // The Arabic words as the whole line gave them, when they pair up: a
    // word is read better among its neighbours.
    // ("ک" and "19ر" are what is left of a sign and a unit.)
    let a_word = |t: &&&str| {
        t.chars().filter(|&c| is_arabic_text(c)).count() > 1
            && !t.chars().any(|c| c.is_ascii_digit())
    };
    let known: Vec<&&str> = first.iter().filter(a_word).collect();
    if kept < latin_letters(&read.0) || arabic_words + 1 < known.len() {
        return Ok(None);
    }
    let paired = known.len() == arabic_words;
    let mut known = known.into_iter();
    // From the right, with Latin words side by side from the left.
    let mut order: Vec<(usize, Chosen)> = (chosen.into_iter().enumerate())
        .filter_map(|(i, c)| Some((i, c?)))
        .rev()
        .collect();
    let is_word = |c: &Chosen| matches!(c, Chosen::Latin(t) if t.chars().all(char::is_alphabetic));
    let mut at = 0;
    while at < order.len() {
        let run = order[at..].iter().take_while(|(_, c)| is_word(c)).count();
        order[at..at + run].reverse();
        at += run.max(1);
    }
    let mut text: Vec<String> = Vec::new();
    let mut spans = Vec::new();
    let wide = line.w.max(1) as f32;
    for (i, c) in order {
        let said = match c {
            Chosen::Arabic(t) if paired => known.next().map_or(t, |k| k.to_string()),
            Chosen::Arabic(t) | Chosen::Latin(t) => t,
            Chosen::Unread => UNREAD.to_string(),
        };
        // A word with a space in it still has one box for each part.
        for part in said.split_whitespace() {
            text.push(part.to_string());
            spans.push((words[i].from as f32 / wide, words[i].to as f32 / wide));
        }
    }
    Ok(Some((text.join(" "), read.1, spans)))
}

/// An Arabic letter or digit.
fn is_arabic_text(c: char) -> bool {
    is_arabic(c) && c.is_alphanumeric()
}

/// Gives every Arabic line of a page its second look.
pub(super) fn look_again(
    crops: &[Img],
    reads: &mut [Read],
    arabic: &Recognizer,
    latin: &Recognizer,
) -> Result<(), OcriaError> {
    for (crop, read) in crops.iter().zip(reads) {
        if read.0.chars().any(is_arabic_text)
            && let Some(better) = second_look(crop, read, arabic, latin)?
        {
            *read = better;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picture's lines, as `drawn` sees their words from the left.
    fn seen(picture: &image::GrayImage) -> Vec<Vec<Option<Drawn>>> {
        let (w, h) = (picture.width() as usize, picture.height() as usize);
        let high = h / 6;
        (0..6)
            .map(|i| {
                let from = i * high;
                let mut line = Img::new(w, high, 1);
                (line.data).copy_from_slice(&picture.as_raw()[from * w..(from + high) * w]);
                ink_words(&line).iter().map(|w| w.drawn).collect()
            })
            .collect()
    }

    #[test]
    fn signs_are_known_by_their_shape_and_nothing_else_is() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/pages/arabic-signs.png"
        );
        let picture = image::open(file).unwrap().to_luma8();
        let (w, h) = picture.dimensions();
        for percent in [80, 100, 130, 200] {
            let size = |n: u32| n * percent / 100;
            let filter = image::imageops::FilterType::Triangle;
            let picture = image::imageops::resize(&picture, size(w), size(h), filter);
            let signs: Vec<Vec<Drawn>> = (seen(&picture).into_iter())
                .map(|line| line.into_iter().flatten().collect())
                .collect();
            assert_eq!(
                signs[0],
                [Drawn::AtLeast, Drawn::AtMost],
                "at {percent} percent"
            );
            assert_eq!(signs[1], [Drawn::Arrow; 2], "at {percent} percent");
            assert!(signs[2..].iter().all(Vec::is_empty), "{signs:?}");
        }
    }

    #[test]
    fn letters_and_digits_like_arrows_are_none() {
        let word = |rows: &[&str]| {
            let rows: Vec<Vec<char>> = rows.iter().map(|r| r.chars().collect()).collect();
            drawn(rows[0].len(), rows.len(), |x, y| rows[y][x] == '#')
        };
        let arrow = [
            "...##...", "..####..", ".######.", "########", "...##...", "...##...", "...##...",
            "...##...", "...##...", "...##...",
        ];
        assert_eq!(word(&arrow), Some(Drawn::Arrow));
        let cross = [
            "...##...", "...##...", "...##...", "########", "########", "...##...", "...##...",
            "...##...", "...##...", "...##...",
        ];
        let four = [
            ".....##.", "....###.", "...####.", "..##.##.", ".##..##.", "##...##.", "########",
            ".....##.", ".....##.", ".....##.",
        ];
        let one = [
            "...##...", "..###...", ".####...", "...##...", "...##...", "...##...", "...##...",
            "...##...", "...##...", "########",
        ];
        let tee = [
            "########", "########", "...##...", "...##...", "...##...", "...##...", "...##...",
            "...##...", "...##...", "...##...",
        ];
        for not in [cross, four, one, tee] {
            assert_eq!(word(&not), None, "{not:?}");
        }
    }

    #[test]
    fn words_from_the_page_are_put_in_reading_order() {
        for (seen, read) in [
            ("01-12-2026", "2026-12-01"),
            ("17.0-13.0", "13.0-17.0"),
            ("L/10⁹", "10⁹/L"),
            (".GPU", "GPU."),
            ("120/80", "120/80"),
            ("HC-0042", "HC-0042"),
            ("AB-17/x", "AB-17/x"),
            (".5", ".5"),
        ] {
            assert_eq!(in_reading_order(seen), read);
        }
    }

    #[test]
    fn a_letter_from_the_edge_is_dropped_and_a_sign_is_not() {
        assert_eq!(as_first_read("LGPU", &["دون", "GPU"]), "GPU");
        assert_eq!(as_first_read("μmol", &["mol"]), "μmol");
        assert_eq!(as_first_read("mmol", &["mol"]), "mmol");
    }
}
