//! Reading a page's drawing piece by piece.

/// A piece of a page's drawing.
#[derive(Debug, PartialEq)]
pub(super) enum Piece {
    Number(f32),
    Name(Vec<u8>),
    Text(Vec<u8>),
    /// `[` and `]`.
    Open,
    Close,
    Operator,
    Other,
}

pub(super) struct Reader<'a> {
    data: &'a [u8],
    /// The byte after the last piece.
    pub at: usize,
}

fn blank(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn regular(b: u8) -> bool {
    !blank(b) && !b"()<>[]{}/%".contains(&b)
}

impl Reader<'_> {
    pub fn new(data: &[u8]) -> Reader<'_> {
        Reader { data, at: 0 }
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.data.get(self.at + ahead).copied()
    }

    fn word(&mut self) -> &[u8] {
        let from = self.at;
        while self.peek(0).is_some_and(regular) {
            self.at += 1;
        }
        &self.data[from..self.at]
    }

    /// The next piece and where it begins; `None` at the end.
    pub fn next(&mut self) -> Option<(usize, Piece)> {
        loop {
            match self.peek(0)? {
                b if blank(b) => self.at += 1,
                b'%' => {
                    while self.peek(0).is_some_and(|b| b != b'\n' && b != b'\r') {
                        self.at += 1;
                    }
                }
                _ => break,
            }
        }
        let from = self.at;
        let first = self.peek(0)?;
        let piece = match first {
            b'(' => Piece::Text(self.round()),
            b'<' if self.peek(1) == Some(b'<') => {
                self.at += 2;
                Piece::Other
            }
            b'<' => Piece::Text(self.hex()),
            b'>' => {
                self.at += if self.peek(1) == Some(b'>') { 2 } else { 1 };
                Piece::Other
            }
            b'[' => {
                self.at += 1;
                Piece::Open
            }
            b']' => {
                self.at += 1;
                Piece::Close
            }
            b'/' => {
                self.at += 1;
                Piece::Name(name(self.word()))
            }
            b if regular(b) => {
                let word = std::str::from_utf8(self.word()).unwrap_or("");
                match word.parse::<f32>() {
                    Ok(n) if !word.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                        Piece::Number(n)
                    }
                    _ => Piece::Operator,
                }
            }
            _ => {
                self.at += 1;
                Piece::Other
            }
        };
        Some((from, piece))
    }

    /// A string in round brackets.
    fn round(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut deep = 0;
        while let Some(b) = self.peek(0) {
            self.at += 1;
            match b {
                b'(' => {
                    deep += 1;
                    if deep > 1 {
                        out.push(b);
                    }
                }
                b')' => {
                    deep -= 1;
                    if deep == 0 {
                        break;
                    }
                    out.push(b);
                }
                b'\\' => self.escaped(&mut out),
                // Any line end in a string is one line feed.
                b'\r' => {
                    if self.peek(0) == Some(b'\n') {
                        self.at += 1;
                    }
                    out.push(b'\n');
                }
                b => out.push(b),
            }
        }
        out
    }

    fn escaped(&mut self, out: &mut Vec<u8>) {
        let Some(b) = self.peek(0) else { return };
        self.at += 1;
        match b {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'0'..=b'7' => {
                let mut code = u32::from(b - b'0');
                for _ in 0..2 {
                    let Some(d @ b'0'..=b'7') = self.peek(0) else {
                        break;
                    };
                    code = code * 8 + u32::from(d - b'0');
                    self.at += 1;
                }
                out.push(code as u8);
            }
            b'\r' => {
                if self.peek(0) == Some(b'\n') {
                    self.at += 1;
                }
            }
            b'\n' => {}
            b => out.push(b),
        }
    }

    /// A string in hexadecimal.
    fn hex(&mut self) -> Vec<u8> {
        self.at += 1;
        let mut digits = Vec::new();
        while let Some(b) = self.peek(0) {
            self.at += 1;
            if b == b'>' {
                break;
            }
            if let Some(d) = char::from(b).to_digit(16) {
                digits.push(d as u8);
            }
        }
        if digits.len() % 2 == 1 {
            digits.push(0);
        }
        digits.chunks(2).map(|d| d[0] * 16 + d[1]).collect()
    }

    /// Past a picture written among the drawing, after its `ID`.
    pub fn past_picture(&mut self) -> Option<()> {
        self.at += 1;
        loop {
            let rest = self.data.get(self.at..)?;
            let i = rest.windows(2).position(|w| w == b"EI")?;
            let (before, after) = (rest.get(i.wrapping_sub(1)), rest.get(i + 2));
            self.at += i + 2;
            // Only an EI on its own, with readable drawing after it, ends it.
            let alone = before.is_none_or(|b| blank(*b)) && after.is_none_or(|b| blank(*b));
            let plain = (rest[i + 2..].iter().take(12))
                .all(|b| blank(*b) && *b != 0 || (32..127).contains(b));
            if alone && plain {
                return Some(());
            }
        }
    }
}

/// A name with its `#xx` signs read.
fn name(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let code = (raw[i] == b'#')
            .then(|| raw.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(raw[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    out
}
