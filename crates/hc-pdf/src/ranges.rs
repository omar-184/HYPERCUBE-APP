//! Page lists written by people ("1-3, 5, 8-"), and the page orders used by
//! the sort tools. Pages count from 1 everywhere here.

/// Reads a page list such as `"1-3, 5, 8-"` for a document of `count` pages.
///
/// - `a-b` is a range (a backwards range like `5-3` gives 5, 4, 3);
/// - `a-` runs to the last page, `-b` from the first;
/// - `last` (or `end`) is the last page, so `last-1` reverses the file;
/// - commas, semicolons or Arabic commas separate parts; spaces are ignored;
/// - Arabic-Indic digits are read as Western digits.
///
/// Pages keep the order written, and may repeat.
pub fn parse(text: &str, count: usize) -> Result<Vec<usize>, String> {
    let text: String = text.chars().map(western_digit).collect();
    let mut pages = Vec::new();
    for part in text.split([',', ';', '،']) {
        let part: String = part.chars().filter(|c| !c.is_whitespace()).collect();
        if part.is_empty() {
            continue;
        }
        let (from, to) = match part.split_once('-') {
            Some((a, b)) => (
                if a.is_empty() { 1 } else { number(a, count)? },
                if b.is_empty() {
                    count
                } else {
                    number(b, count)?
                },
            ),
            None => {
                let n = number(&part, count)?;
                (n, n)
            }
        };
        if from <= to {
            pages.extend(from..=to);
        } else {
            pages.extend((to..=from).rev());
        }
    }
    if pages.is_empty() {
        return Err("no pages given".into());
    }
    Ok(pages)
}

fn western_digit(c: char) -> char {
    match c {
        '\u{660}'..='\u{669}' => char::from(b'0' + (c as u32 - 0x660) as u8),
        '\u{6f0}'..='\u{6f9}' => char::from(b'0' + (c as u32 - 0x6f0) as u8),
        _ => c,
    }
}

fn number(text: &str, count: usize) -> Result<usize, String> {
    let n = match text.to_lowercase().as_str() {
        "last" | "end" => count,
        t => t
            .parse::<usize>()
            .map_err(|_| format!("\"{text}\" is not a page number"))?,
    };
    if n == 0 || n > count {
        return Err(format!(
            "page {n} does not exist (the document has {count})"
        ));
    }
    Ok(n)
}

/// Every page that is not in `pages`, in order.
pub fn complement(pages: &[usize], count: usize) -> Vec<usize> {
    (1..=count).filter(|p| !pages.contains(p)).collect()
}

/// Pages grouped `every` at a time: 1-2, 3-4, ... for `every = 2`.
pub fn chunks(count: usize, every: usize) -> Vec<Vec<usize>> {
    let every = every.max(1);
    (1..=count)
        .collect::<Vec<_>>()
        .chunks(every)
        .map(<[usize]>::to_vec)
        .collect()
}

/// Ways to reorder a whole document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// Last page first.
    Reverse,
    /// Odd pages, then even pages.
    OddThenEven,
    /// A stack scanned on one side, then the other side scanned backwards:
    /// pages 1..n/2 are fronts, n..n/2+1 are backs. Gives 1, n, 2, n-1, ...
    Interleave,
}

impl Sort {
    /// Reads `reverse`, `odd-even` or `interleave`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "reverse" => Some(Sort::Reverse),
            "odd-even" => Some(Sort::OddThenEven),
            "interleave" => Some(Sort::Interleave),
            _ => None,
        }
    }

    /// The new page order for a document of `count` pages.
    pub fn order(self, count: usize) -> Vec<usize> {
        match self {
            Sort::Reverse => (1..=count).rev().collect(),
            Sort::OddThenEven => (1..=count)
                .step_by(2)
                .chain((2..=count).step_by(2))
                .collect(),
            Sort::Interleave => {
                let fronts = count.div_ceil(2);
                let mut out = Vec::with_capacity(count);
                for i in 0..fronts {
                    out.push(i + 1);
                    let back = count - i;
                    if back > fronts {
                        out.push(back);
                    }
                }
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ranges_singles_and_open_ends() {
        assert_eq!(parse("1-3, 5, 8-", 9).unwrap(), vec![1, 2, 3, 5, 8, 9]);
        assert_eq!(parse("-2", 5).unwrap(), vec![1, 2]);
        assert_eq!(parse("last-3", 5).unwrap(), vec![5, 4, 3]);
        assert_eq!(parse("2;4", 5).unwrap(), vec![2, 4]);
    }

    #[test]
    fn reads_arabic_digits_and_commas() {
        assert_eq!(parse("١-٣، ٥", 9).unwrap(), vec![1, 2, 3, 5]);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse("0", 3).is_err());
        assert!(parse("4", 3).is_err());
        assert!(parse("a-b", 3).is_err());
        assert!(parse(" , ", 3).is_err());
    }

    #[test]
    fn complement_and_chunks() {
        assert_eq!(complement(&[2, 4], 5), vec![1, 3, 5]);
        assert_eq!(chunks(5, 2), vec![vec![1, 2], vec![3, 4], vec![5]]);
    }

    #[test]
    fn sort_orders() {
        assert_eq!(Sort::Reverse.order(3), vec![3, 2, 1]);
        assert_eq!(Sort::OddThenEven.order(5), vec![1, 3, 5, 2, 4]);
        assert_eq!(Sort::Interleave.order(6), vec![1, 6, 2, 5, 3, 4]);
        assert_eq!(Sort::Interleave.order(5), vec![1, 5, 2, 4, 3]);
    }
}
