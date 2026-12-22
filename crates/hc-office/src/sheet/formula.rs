//! Formulas: read the text Excel stores (`SUM(A1:A3)*2`, without the `=`),
//! work out the value, and move the cell references in it when rows or
//! columns are added, removed or sorted.
//!
//! The common functions are here (see [`FUNCTIONS`]). A formula that uses
//! anything else is not worked out: the cell keeps the value saved with the
//! file, so nothing is ever replaced by a wrong number.

use std::cmp::Ordering;

use super::Value;

/// The functions worked out here, by name.
pub const FUNCTIONS: &[&str] = &[
    "ABS",
    "AND",
    "AVERAGE",
    "AVERAGEIF",
    "AVERAGEIFS",
    "CEILING",
    "CHOOSE",
    "CONCAT",
    "CONCATENATE",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "DATE",
    "DAY",
    "EXP",
    "FALSE",
    "FIND",
    "FLOOR",
    "HLOOKUP",
    "IF",
    "IFERROR",
    "IFNA",
    "IFS",
    "INDEX",
    "INT",
    "ISBLANK",
    "ISERROR",
    "ISNA",
    "ISNUMBER",
    "ISTEXT",
    "LEFT",
    "LEN",
    "LN",
    "LOG",
    "LOG10",
    "LOWER",
    "MATCH",
    "MAX",
    "MAXIFS",
    "MEDIAN",
    "MID",
    "MIN",
    "MINIFS",
    "MOD",
    "MONTH",
    "NOT",
    "NOW",
    "OR",
    "PI",
    "POWER",
    "PRODUCT",
    "PROPER",
    "REPT",
    "RIGHT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "SEARCH",
    "SIGN",
    "SQRT",
    "STDEV",
    "STDEV.S",
    "SUBSTITUTE",
    "SUM",
    "SUMIF",
    "SUMIFS",
    "SUMPRODUCT",
    "TEXT",
    "TEXTJOIN",
    "TODAY",
    "TRIM",
    "TRUE",
    "UPPER",
    "VALUE",
    "VLOOKUP",
    "XLOOKUP",
    "YEAR",
];

/// Largest row and column Excel allows (0-based).
pub const MAX_ROW: u32 = 1_048_575;
/// Largest column (XFD), 0-based.
pub const MAX_COL: u32 = 16_383;

/// One end of a reference: a row or column number and whether it is fixed
/// with `$`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    /// 0-based row or column.
    pub at: u32,
    /// Written with `$`: stays when the formula is copied.
    pub fixed: bool,
}

/// What a reference points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// One cell: row, column.
    Cell(Edge, Edge),
    /// A block: top-left row and column, bottom-right row and column.
    Area(Edge, Edge, Edge, Edge),
    /// Whole columns, like `A:C`.
    Cols(Edge, Edge),
    /// Whole rows, like `2:5`.
    Rows(Edge, Edge),
    /// A reference to cells that were removed (`#REF!`).
    Gone,
}

/// A reference, maybe to another sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The sheet named before `!`, if any.
    pub sheet: Option<String>,
    /// The cells.
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Bool(bool),
    Err(String),
    Func(String),
    Name(String),
    Ref(Reference),
    Op(&'static str),
    Open,
    Close,
    Comma,
    Semi,
    BraceOpen,
    BraceClose,
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    start: usize,
    end: usize,
}

/// Column letters for a 0-based column: 0 is A, 26 is AA.
pub fn col_name(col: u32) -> String {
    let mut n = col as u64 + 1;
    let mut out = Vec::new();
    while n > 0 {
        let r = ((n - 1) % 26) as u8;
        out.push(b'A' + r);
        n = (n - 1) / 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// The address of a cell, like `B3`.
pub fn cell_name(row: u32, col: u32) -> String {
    format!("{}{}", col_name(col), row + 1)
}

/// Reads an address like `B3` or `$B$3` into (row, column).
pub fn parse_cell(text: &str) -> Option<(u32, u32)> {
    let b = text.as_bytes();
    let (pos, end) = cell_at(b, 0)?;
    (end == b.len()).then_some((pos.0.at, pos.1.at))
}

/// Reads `A1:C4` (or one cell) into top, left, bottom, right.
pub fn parse_area(text: &str) -> Option<(u32, u32, u32, u32)> {
    let text = text.trim();
    match text.split_once(':') {
        Some((a, b)) => {
            let (r0, c0) = parse_cell(a)?;
            let (r1, c1) = parse_cell(b)?;
            Some((r0.min(r1), c0.min(c1), r0.max(r1), c0.max(c1)))
        }
        None => parse_cell(text).map(|(r, c)| (r, c, r, c)),
    }
}

fn letters_at(b: &[u8], mut i: usize) -> Option<(Edge, usize)> {
    let fixed = b.get(i) == Some(&b'$');
    if fixed {
        i += 1;
    }
    let start = i;
    let mut n: u64 = 0;
    while i < b.len() && b[i].is_ascii_alphabetic() && i - start < 3 {
        n = n * 26 + (b[i].to_ascii_uppercase() - b'A' + 1) as u64;
        i += 1;
    }
    if i == start || n == 0 || n - 1 > MAX_COL as u64 {
        return None;
    }
    Some((
        Edge {
            at: (n - 1) as u32,
            fixed,
        },
        i,
    ))
}

fn digits_at(b: &[u8], mut i: usize) -> Option<(Edge, usize)> {
    let fixed = b.get(i) == Some(&b'$');
    if fixed {
        i += 1;
    }
    let start = i;
    let mut n: u64 = 0;
    while i < b.len() && b[i].is_ascii_digit() && i - start < 8 {
        n = n * 10 + (b[i] - b'0') as u64;
        i += 1;
    }
    if i == start || n == 0 || n - 1 > MAX_ROW as u64 {
        return None;
    }
    Some((
        Edge {
            at: (n - 1) as u32,
            fixed,
        },
        i,
    ))
}

fn cell_at(b: &[u8], i: usize) -> Option<((Edge, Edge), usize)> {
    let (col, i) = letters_at(b, i)?;
    let (row, i) = digits_at(b, i)?;
    Some(((row, col), i))
}

fn word_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'\\' || c >= 0x80
}

/// Reads a reference starting at `i` (no sheet name), or None.
fn target_at(b: &[u8], i: usize) -> Option<(Target, usize)> {
    let ends = |j: usize| j >= b.len() || !(word_char(b[j]) || b[j] == b'(' || b[j] == b'$');
    if let Some(((r0, c0), j)) = cell_at(b, i) {
        if b.get(j) == Some(&b':')
            && let Some(((r1, c1), k)) = cell_at(b, j + 1)
            && ends(k)
        {
            return Some((Target::Area(r0, c0, r1, c1), k));
        }
        if ends(j) {
            return Some((Target::Cell(r0, c0), j));
        }
    }
    if let Some((c0, j)) = letters_at(b, i)
        && b.get(j) == Some(&b':')
        && let Some((c1, k)) = letters_at(b, j + 1)
        && ends(k)
    {
        return Some((Target::Cols(c0, c1), k));
    }
    if let Some((r0, j)) = digits_at(b, i)
        && b.get(j) == Some(&b':')
        && let Some((r1, k)) = digits_at(b, j + 1)
        && ends(k)
    {
        return Some((Target::Rows(r0, r1), k));
    }
    if b[i..].starts_with(b"#REF!") {
        return Some((Target::Gone, i + 5));
    }
    None
}

const ERRORS: &[&str] = &[
    "#NULL!",
    "#DIV/0!",
    "#VALUE!",
    "#REF!",
    "#NAME?",
    "#NUM!",
    "#N/A",
    "#GETTING_DATA",
    "#SPILL!",
    "#CALC!",
];

fn lex(text: &str) -> Option<Vec<Token>> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let start = i;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let tok = match c {
            b'"' => {
                let mut s = Vec::new();
                i += 1;
                loop {
                    match b.get(i) {
                        None => return None,
                        Some(b'"') if b.get(i + 1) == Some(&b'"') => {
                            s.push(b'"');
                            i += 2;
                        }
                        Some(b'"') => {
                            i += 1;
                            break;
                        }
                        Some(&x) => {
                            s.push(x);
                            i += 1;
                        }
                    }
                }
                Tok::Str(String::from_utf8(s).ok()?)
            }
            b'(' => {
                i += 1;
                Tok::Open
            }
            b')' => {
                i += 1;
                Tok::Close
            }
            b',' => {
                i += 1;
                Tok::Comma
            }
            b';' => {
                i += 1;
                Tok::Semi
            }
            b'{' => {
                i += 1;
                Tok::BraceOpen
            }
            b'}' => {
                i += 1;
                Tok::BraceClose
            }
            b'+' | b'-' | b'*' | b'/' | b'^' | b'&' | b'%' | b'=' => {
                i += 1;
                Tok::Op(match c {
                    b'+' => "+",
                    b'-' => "-",
                    b'*' => "*",
                    b'/' => "/",
                    b'^' => "^",
                    b'&' => "&",
                    b'%' => "%",
                    _ => "=",
                })
            }
            b'<' | b'>' => {
                let two = b.get(i + 1).copied();
                let op = match (c, two) {
                    (b'<', Some(b'>')) => "<>",
                    (b'<', Some(b'=')) => "<=",
                    (b'>', Some(b'=')) => ">=",
                    (b'<', _) => "<",
                    _ => ">",
                };
                i += op.len();
                Tok::Op(op)
            }
            b'#' => {
                if let Some((t, j)) = target_at(b, i) {
                    i = j;
                    Tok::Ref(Reference {
                        sheet: None,
                        target: t,
                    })
                } else {
                    let e = ERRORS.iter().find(|e| b[i..].starts_with(e.as_bytes()))?;
                    i += e.len();
                    Tok::Err(e.to_string())
                }
            }
            b'\'' => {
                // A quoted sheet name: 'My sheet'!A1
                let mut s = Vec::new();
                i += 1;
                loop {
                    match b.get(i) {
                        None => return None,
                        Some(b'\'') if b.get(i + 1) == Some(&b'\'') => {
                            s.push(b'\'');
                            i += 2;
                        }
                        Some(b'\'') => {
                            i += 1;
                            break;
                        }
                        Some(&x) => {
                            s.push(x);
                            i += 1;
                        }
                    }
                }
                if b.get(i) != Some(&b'!') {
                    return None;
                }
                let (t, j) = target_at(b, i + 1)?;
                i = j;
                Tok::Ref(Reference {
                    sheet: Some(String::from_utf8(s).ok()?),
                    target: t,
                })
            }
            _ => {
                // A sheet name followed by `!`, a reference, a number, a
                // function or a name.
                let mut j = i;
                while j < b.len() && word_char(b[j]) {
                    j += 1;
                }
                if b.get(j) == Some(&b'!') && j > i {
                    let sheet = std::str::from_utf8(&b[i..j]).ok()?.to_string();
                    let (t, k) = target_at(b, j + 1)?;
                    i = k;
                    Tok::Ref(Reference {
                        sheet: Some(sheet),
                        target: t,
                    })
                } else if let Some((t, k)) = target_at(b, i) {
                    i = k;
                    Tok::Ref(Reference {
                        sheet: None,
                        target: t,
                    })
                } else if c.is_ascii_digit() || c == b'.' {
                    let mut k = i;
                    while k < b.len() && (b[k].is_ascii_digit() || b[k] == b'.') {
                        k += 1;
                    }
                    if k < b.len() && (b[k] == b'e' || b[k] == b'E') {
                        let mut m = k + 1;
                        if m < b.len() && (b[m] == b'+' || b[m] == b'-') {
                            m += 1;
                        }
                        if m < b.len() && b[m].is_ascii_digit() {
                            k = m;
                            while k < b.len() && b[k].is_ascii_digit() {
                                k += 1;
                            }
                        }
                    }
                    let n: f64 = std::str::from_utf8(&b[i..k]).ok()?.parse().ok()?;
                    i = k;
                    Tok::Num(n)
                } else if j > i {
                    let word = std::str::from_utf8(&b[i..j]).ok()?.to_string();
                    i = j;
                    let mut k = j;
                    while k < b.len() && b[k] == b' ' {
                        k += 1;
                    }
                    if b.get(k) == Some(&b'(') {
                        Tok::Func(word.to_uppercase())
                    } else if word.eq_ignore_ascii_case("TRUE") {
                        Tok::Bool(true)
                    } else if word.eq_ignore_ascii_case("FALSE") {
                        Tok::Bool(false)
                    } else {
                        Tok::Name(word)
                    }
                } else {
                    return None;
                }
            }
        };
        out.push(Token { tok, start, end: i });
    }
    Some(out)
}

/// A formula read into a tree.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A number.
    Num(f64),
    /// Text in quotes.
    Str(String),
    /// TRUE or FALSE.
    Bool(bool),
    /// An error written in the formula, like `#N/A`.
    Err(String),
    /// A missing argument, as in `IF(A1,,2)`.
    Blank,
    /// Cells.
    Ref(Reference),
    /// A defined name.
    Name(String),
    /// `-x` or `+x`.
    Neg(Box<Expr>),
    /// `x%`.
    Percent(Box<Expr>),
    /// `a op b`.
    Bin(&'static str, Box<Expr>, Box<Expr>),
    /// A function and its arguments.
    Call(String, Vec<Expr>),
    /// `{1,2;3,4}`: rows of values.
    Array(Vec<Vec<Expr>>),
}

struct Parser {
    toks: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at).map(|t| &t.tok)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.at).map(|t| t.tok.clone());
        self.at += 1;
        t
    }

    fn op(&self, ops: &[&str]) -> Option<&'static str> {
        match self.peek() {
            Some(Tok::Op(o)) if ops.contains(o) => Some(o),
            _ => None,
        }
    }

    fn compare(&mut self) -> Option<Expr> {
        let mut left = self.concat()?;
        while let Some(o) = self.op(&["=", "<>", "<", ">", "<=", ">="]) {
            self.at += 1;
            let right = self.concat()?;
            left = Expr::Bin(o, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn concat(&mut self) -> Option<Expr> {
        let mut left = self.add()?;
        while self.op(&["&"]).is_some() {
            self.at += 1;
            let right = self.add()?;
            left = Expr::Bin("&", Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn add(&mut self) -> Option<Expr> {
        let mut left = self.mul()?;
        while let Some(o) = self.op(&["+", "-"]) {
            self.at += 1;
            let right = self.mul()?;
            left = Expr::Bin(o, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn mul(&mut self) -> Option<Expr> {
        let mut left = self.pow()?;
        while let Some(o) = self.op(&["*", "/"]) {
            self.at += 1;
            let right = self.pow()?;
            left = Expr::Bin(o, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn pow(&mut self) -> Option<Expr> {
        let mut left = self.unary()?;
        while self.op(&["^"]).is_some() {
            self.at += 1;
            let right = self.unary()?;
            left = Expr::Bin("^", Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<Expr> {
        match self.op(&["-", "+"]) {
            Some("-") => {
                self.at += 1;
                Some(Expr::Neg(Box::new(self.unary()?)))
            }
            Some(_) => {
                self.at += 1;
                self.unary()
            }
            None => self.postfix(),
        }
    }

    fn postfix(&mut self) -> Option<Expr> {
        let mut e = self.primary()?;
        while self.op(&["%"]).is_some() {
            self.at += 1;
            e = Expr::Percent(Box::new(e));
        }
        Some(e)
    }

    fn primary(&mut self) -> Option<Expr> {
        Some(match self.next()? {
            Tok::Num(n) => Expr::Num(n),
            Tok::Str(s) => Expr::Str(s),
            Tok::Bool(b) => Expr::Bool(b),
            Tok::Err(e) => Expr::Err(e),
            Tok::Ref(r) => Expr::Ref(r),
            Tok::Name(n) => Expr::Name(n),
            Tok::Open => {
                let e = self.compare()?;
                (self.next()? == Tok::Close).then_some(e)?
            }
            Tok::Func(name) => {
                if self.next()? != Tok::Open {
                    return None;
                }
                let mut args = Vec::new();
                if self.peek() == Some(&Tok::Close) {
                    self.at += 1;
                } else {
                    loop {
                        if matches!(self.peek(), Some(Tok::Comma) | Some(Tok::Close)) {
                            args.push(Expr::Blank);
                        } else {
                            args.push(self.compare()?);
                        }
                        match self.next()? {
                            Tok::Comma => continue,
                            Tok::Close => break,
                            _ => return None,
                        }
                    }
                }
                let name = name.strip_prefix("_XLFN.").unwrap_or(&name);
                let name = name.strip_prefix("_XLWS.").unwrap_or(name).to_string();
                Expr::Call(name, args)
            }
            Tok::BraceOpen => {
                let mut rows = vec![Vec::new()];
                loop {
                    let e = self.unary()?;
                    rows.last_mut()?.push(e);
                    match self.next()? {
                        Tok::Comma => {}
                        Tok::Semi => rows.push(Vec::new()),
                        Tok::BraceClose => break,
                        _ => return None,
                    }
                }
                Expr::Array(rows)
            }
            _ => return None,
        })
    }
}

/// Reads a formula (without `=`). None when it is not one this reads.
pub fn parse(text: &str) -> Option<Expr> {
    let toks = lex(text)?;
    let mut p = Parser { toks, at: 0 };
    let e = p.compare()?;
    (p.at == p.toks.len()).then_some(e)
}

// ---------------------------------------------------------------------
// Moving references.

/// What happened to a sheet's rows or columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    /// `count` rows were added before row `at` (0-based).
    InsertRows {
        /// The first row or column.
        at: u32,
        /// How many.
        count: u32,
    },
    /// Rows `at..at+count` were removed.
    DeleteRows {
        /// The first row or column.
        at: u32,
        /// How many.
        count: u32,
    },
    /// `count` columns were added before column `at`.
    InsertCols {
        /// The first row or column.
        at: u32,
        /// How many.
        count: u32,
    },
    /// Columns `at..at+count` were removed.
    DeleteCols {
        /// The first row or column.
        at: u32,
        /// How many.
        count: u32,
    },
}

fn edge_text(e: Edge, col: bool) -> String {
    let d = if e.fixed { "$" } else { "" };
    if col {
        format!("{d}{}", col_name(e.at))
    } else {
        format!("{d}{}", e.at + 1)
    }
}

/// Writes a reference back as text.
pub fn target_text(t: &Target) -> String {
    match *t {
        Target::Cell(r, c) => format!("{}{}", edge_text(c, true), edge_text(r, false)),
        Target::Area(r0, c0, r1, c1) => format!(
            "{}{}:{}{}",
            edge_text(c0, true),
            edge_text(r0, false),
            edge_text(c1, true),
            edge_text(r1, false)
        ),
        Target::Cols(a, b) => format!("{}:{}", edge_text(a, true), edge_text(b, true)),
        Target::Rows(a, b) => format!("{}:{}", edge_text(a, false), edge_text(b, false)),
        Target::Gone => "#REF!".to_string(),
    }
}

/// Quotes a sheet name for a formula when it needs quotes.
pub fn sheet_prefix(name: &str) -> String {
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c >= 0x80)
        && !name.as_bytes()[0].is_ascii_digit()
        && target_at(name.as_bytes(), 0).is_none_or(|(_, end)| end != name.len());
    if plain {
        format!("{name}!")
    } else {
        format!("'{}'!", name.replace('\'', "''"))
    }
}

/// Moves one edge for an insertion or removal along its axis. None when
/// the edge was removed.
fn move_edge(at_edge: u32, at: u32, count: u32, insert: bool) -> Option<u32> {
    if insert {
        Some(if at_edge >= at {
            at_edge + count
        } else {
            at_edge
        })
    } else if at_edge >= at + count {
        Some(at_edge - count)
    } else if at_edge >= at {
        None
    } else {
        Some(at_edge)
    }
}

/// Moves a span `lo..=hi` for an insertion or removal. None when all of it
/// was removed.
fn move_span(lo: u32, hi: u32, at: u32, count: u32, insert: bool) -> Option<(u32, u32)> {
    if insert {
        let lo = if lo >= at { lo + count } else { lo };
        let hi = if hi >= at { hi + count } else { hi };
        Some((lo, hi))
    } else {
        let end = at + count;
        if lo >= at && hi < end {
            return None;
        }
        let lo2 = if lo >= end {
            lo - count
        } else if lo >= at {
            at
        } else {
            lo
        };
        let hi2 = if hi >= end {
            hi - count
        } else if hi >= at {
            at.saturating_sub(1).max(lo2)
        } else {
            hi
        };
        Some((lo2, hi2))
    }
}

/// Applies a shift to one reference.
pub fn shift_target(t: Target, shift: Shift) -> Target {
    let (rows, at, count, insert) = match shift {
        Shift::InsertRows { at, count } => (true, at, count, true),
        Shift::DeleteRows { at, count } => (true, at, count, false),
        Shift::InsertCols { at, count } => (false, at, count, true),
        Shift::DeleteCols { at, count } => (false, at, count, false),
    };
    let one = |e: Edge| move_edge(e.at, at, count, insert).map(|a| Edge { at: a, ..e });
    let two = |a: Edge, b: Edge| {
        move_span(a.at, b.at, at, count, insert)
            .map(|(x, y)| (Edge { at: x, ..a }, Edge { at: y, ..b }))
    };
    match t {
        Target::Cell(r, c) => {
            let moved = if rows {
                one(r).map(|r| Target::Cell(r, c))
            } else {
                one(c).map(|c| Target::Cell(r, c))
            };
            moved.unwrap_or(Target::Gone)
        }
        Target::Area(r0, c0, r1, c1) => {
            let moved = if rows {
                two(r0, r1).map(|(a, b)| Target::Area(a, c0, b, c1))
            } else {
                two(c0, c1).map(|(a, b)| Target::Area(r0, a, r1, b))
            };
            moved.unwrap_or(Target::Gone)
        }
        Target::Rows(a, b) if rows => two(a, b)
            .map(|(a, b)| Target::Rows(a, b))
            .unwrap_or(Target::Gone),
        Target::Cols(a, b) if !rows => two(a, b)
            .map(|(a, b)| Target::Cols(a, b))
            .unwrap_or(Target::Gone),
        other => other,
    }
}

/// Rewrites the references of a formula with `f`, which gets each
/// reference and the sheet it points at (the formula's own sheet when it
/// names none). Text the function does not change is kept as written.
fn rewrite(
    formula: &str,
    home: &str,
    mut f: impl FnMut(&Reference, &str) -> Option<String>,
) -> String {
    let Some(toks) = lex(formula) else {
        return formula.to_string();
    };
    let mut out = String::with_capacity(formula.len());
    let mut last = 0;
    for t in &toks {
        if let Tok::Ref(r) = &t.tok {
            let sheet = r.sheet.as_deref().unwrap_or(home);
            if let Some(new) = f(r, sheet) {
                out.push_str(&formula[last..t.start]);
                out.push_str(&new);
                last = t.end;
            }
        }
    }
    out.push_str(&formula[last..]);
    out
}

fn ref_text(r: &Reference, target: &Target) -> String {
    match &r.sheet {
        Some(s) => format!("{}{}", sheet_prefix(s), target_text(target)),
        None => target_text(target),
    }
}

/// Moves the references in a formula on sheet `home` that point at sheet
/// `changed`, after rows or columns there were added or removed.
pub fn shift_formula(formula: &str, home: &str, changed: &str, shift: Shift) -> String {
    rewrite(formula, home, |r, sheet| {
        if !sheet.eq_ignore_ascii_case(changed) {
            return None;
        }
        let t = shift_target(r.target, shift);
        (t != r.target).then(|| ref_text(r, &t))
    })
}

/// Moves the relative parts of the references in a formula by `rows` and
/// `cols`, as when a formula is copied or its row is sorted elsewhere.
pub fn move_formula(formula: &str, rows: i64, cols: i64) -> String {
    let mv = |e: Edge, d: i64, max: u32| -> Option<Edge> {
        if e.fixed {
            return Some(e);
        }
        let n = e.at as i64 + d;
        (0..=max as i64).contains(&n).then_some(Edge {
            at: n as u32,
            fixed: false,
        })
    };
    rewrite(formula, "", |r, _| {
        let t = match r.target {
            Target::Cell(a, b) => match (mv(a, rows, MAX_ROW), mv(b, cols, MAX_COL)) {
                (Some(a), Some(b)) => Target::Cell(a, b),
                _ => Target::Gone,
            },
            Target::Area(a, b, c, d) => match (
                mv(a, rows, MAX_ROW),
                mv(b, cols, MAX_COL),
                mv(c, rows, MAX_ROW),
                mv(d, cols, MAX_COL),
            ) {
                (Some(a), Some(b), Some(c), Some(d)) => Target::Area(a, b, c, d),
                _ => Target::Gone,
            },
            Target::Rows(a, b) => match (mv(a, rows, MAX_ROW), mv(b, rows, MAX_ROW)) {
                (Some(a), Some(b)) => Target::Rows(a, b),
                _ => Target::Gone,
            },
            Target::Cols(a, b) => match (mv(a, cols, MAX_COL), mv(b, cols, MAX_COL)) {
                (Some(a), Some(b)) => Target::Cols(a, b),
                _ => Target::Gone,
            },
            Target::Gone => Target::Gone,
        };
        (t != r.target).then(|| ref_text(r, &t))
    })
}

/// Where cells were moved from and to (cut and paste).
#[derive(Debug, Clone, Copy)]
pub struct Moved<'a> {
    /// The sheet the cells left.
    pub from: &'a str,
    /// The sheet they went to.
    pub to: &'a str,
    /// The block they filled: top row, left column, bottom row, right column.
    pub area: (u32, u32, u32, u32),
    /// How many rows down they went.
    pub rows: i64,
    /// How many columns further they went.
    pub cols: i64,
}

/// Points the references in a formula on sheet `home` at cells that were
/// moved: a reference that lies wholly inside the moved block follows it.
pub fn follow_moved(formula: &str, home: &str, moved: Moved) -> String {
    let (top, left, bottom, right) = moved.area;
    let go = |e: Edge, d: i64| Edge {
        at: (e.at as i64 + d).max(0) as u32,
        ..e
    };
    let inside =
        |r: Edge, c: Edge| (top..=bottom).contains(&r.at) && (left..=right).contains(&c.at);
    rewrite(formula, home, |r, sheet| {
        if !sheet.eq_ignore_ascii_case(moved.from) {
            return None;
        }
        let t = match r.target {
            Target::Cell(a, b) if inside(a, b) => {
                Target::Cell(go(a, moved.rows), go(b, moved.cols))
            }
            Target::Area(a, b, c, d) if inside(a, b) && inside(c, d) => Target::Area(
                go(a, moved.rows),
                go(b, moved.cols),
                go(c, moved.rows),
                go(d, moved.cols),
            ),
            _ => return None,
        };
        if moved.from.eq_ignore_ascii_case(moved.to) {
            Some(ref_text(r, &t))
        } else {
            Some(format!("{}{}", sheet_prefix(moved.to), target_text(&t)))
        }
    })
}

/// Names sheet `home` in every reference that names none, for a formula
/// that is moved to another sheet but must keep reading the same cells.
pub fn name_home(formula: &str, home: &str) -> String {
    rewrite(formula, home, |r, _| {
        r.sheet
            .is_none()
            .then(|| format!("{}{}", sheet_prefix(home), target_text(&r.target)))
    })
}

/// Renames a sheet in a formula (or marks references to it as removed when
/// `to` is None).
pub fn rename_in_formula(formula: &str, from: &str, to: Option<&str>) -> String {
    rewrite(formula, "", |r, _| {
        let s = r.sheet.as_deref()?;
        if !s.eq_ignore_ascii_case(from) {
            return None;
        }
        Some(match to {
            Some(to) => format!("{}{}", sheet_prefix(to), target_text(&r.target)),
            None => "#REF!".to_string(),
        })
    })
}

/// Shifts the references in a list like `A1:B2 D4` (the `sqref` of Excel's
/// conditional formats and the `ref` of merged cells). Parts that were
/// removed are dropped; None when nothing is left.
pub fn shift_list(list: &str, shift: Shift) -> Option<String> {
    let parts: Vec<String> = list
        .split_whitespace()
        .filter_map(|p| {
            let (t, end) = target_at(p.as_bytes(), 0)?;
            if end != p.len() {
                return Some(p.to_string());
            }
            match shift_target(t, shift) {
                Target::Gone => None,
                t => Some(target_text(&t)),
            }
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

// ---------------------------------------------------------------------
// Working out values.

/// The formula uses something not worked out here; keep the saved value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsupported;

/// A value or a block of values.
#[derive(Debug, Clone, PartialEq)]
pub enum V {
    /// One value.
    One(Value),
    /// Rows × columns of values, row by row.
    Block(usize, usize, Vec<Value>),
}

impl V {
    fn first(self) -> Value {
        match self {
            V::One(v) => v,
            V::Block(_, _, d) => d.into_iter().next().unwrap_or(Value::Empty),
        }
    }

    fn values(self) -> Vec<Value> {
        match self {
            V::One(v) => vec![v],
            V::Block(_, _, d) => d,
        }
    }

    fn shape(&self) -> (usize, usize) {
        match self {
            V::One(_) => (1, 1),
            V::Block(r, c, _) => (*r, *c),
        }
    }
}

/// What a formula can see of its workbook.
pub trait Context {
    /// The value of a cell (working out its formula first if needed).
    fn cell(&self, sheet: usize, row: u32, col: u32) -> Result<Value, Unsupported>;
    /// A sheet's number by name.
    fn sheet(&self, name: &str) -> Option<usize>;
    /// How many rows and columns a sheet uses.
    fn used(&self, sheet: usize) -> (u32, u32);
    /// The formula of a defined name, seen from `sheet`.
    fn name(&self, name: &str, sheet: usize) -> Option<String>;
    /// Today as a serial day number (with the time as a fraction).
    fn now(&self) -> f64;
}

fn err(code: &str) -> Value {
    Value::Error(code.to_string())
}

type R = Result<V, Unsupported>;

/// Works out a formula on sheet `home`.
pub fn evaluate(expr: &Expr, home: usize, ctx: &dyn Context) -> Result<Value, Unsupported> {
    Ok(eval(expr, home, ctx, 0)?.first())
}

fn reference(r: &Reference, home: usize, ctx: &dyn Context) -> R {
    let sheet = match &r.sheet {
        Some(name) => match ctx.sheet(name) {
            Some(s) => s,
            None => return Ok(V::One(err("#REF!"))),
        },
        None => home,
    };
    let (used_rows, used_cols) = ctx.used(sheet);
    let (r0, c0, r1, c1) = match r.target {
        Target::Cell(row, col) => return Ok(V::One(ctx.cell(sheet, row.at, col.at)?)),
        Target::Area(a, b, c, d) => (
            a.at.min(c.at),
            b.at.min(d.at),
            a.at.max(c.at),
            b.at.max(d.at),
        ),
        Target::Cols(a, b) => (
            0,
            a.at.min(b.at),
            used_rows.saturating_sub(1),
            a.at.max(b.at),
        ),
        Target::Rows(a, b) => (
            a.at.min(b.at),
            0,
            a.at.max(b.at),
            used_cols.saturating_sub(1),
        ),
        Target::Gone => return Ok(V::One(err("#REF!"))),
    };
    // Cells past the used part are empty; do not walk a million rows.
    let r1c = r1.min(used_rows.saturating_sub(1).max(r0));
    let c1c = c1.min(used_cols.saturating_sub(1).max(c0));
    let rows = (r1 - r0 + 1) as usize;
    let cols = (c1 - c0 + 1) as usize;
    if rows.saturating_mul(cols) > 4_000_000 {
        // A whole-sheet block: only the used part matters.
        let rows = (r1c - r0 + 1) as usize;
        let cols = (c1c - c0 + 1) as usize;
        let mut data = Vec::with_capacity(rows * cols);
        for row in r0..=r1c {
            for col in c0..=c1c {
                data.push(ctx.cell(sheet, row, col)?);
            }
        }
        return Ok(V::Block(rows, cols, data));
    }
    let mut data = Vec::with_capacity(rows * cols);
    for row in r0..=r1 {
        for col in c0..=c1 {
            if row > r1c || col > c1c {
                data.push(Value::Empty);
            } else {
                data.push(ctx.cell(sheet, row, col)?);
            }
        }
    }
    Ok(V::Block(rows, cols, data))
}

fn eval(e: &Expr, home: usize, ctx: &dyn Context, depth: u32) -> R {
    if depth > 200 {
        return Err(Unsupported);
    }
    Ok(match e {
        Expr::Num(n) => V::One(Value::Number(*n)),
        Expr::Str(s) => V::One(Value::Text(s.clone())),
        Expr::Bool(b) => V::One(Value::Bool(*b)),
        Expr::Err(e) => V::One(Value::Error(e.clone())),
        Expr::Blank => V::One(Value::Empty),
        Expr::Ref(r) => reference(r, home, ctx)?,
        Expr::Name(n) => {
            let Some(text) = ctx.name(n, home) else {
                return Ok(V::One(err("#NAME?")));
            };
            let Some(expr) = parse(text.trim_start_matches('=')) else {
                return Err(Unsupported);
            };
            eval(&expr, home, ctx, depth + 1)?
        }
        Expr::Neg(x) => map1(eval(x, home, ctx, depth + 1)?, |v| {
            num(&v).map_or_else(|e| e, |n| Value::Number(-n))
        }),
        Expr::Percent(x) => map1(eval(x, home, ctx, depth + 1)?, |v| {
            num(&v).map_or_else(|e| e, |n| Value::Number(n / 100.0))
        }),
        Expr::Bin(op, a, b) => {
            let a = eval(a, home, ctx, depth + 1)?;
            let b = eval(b, home, ctx, depth + 1)?;
            map2(a, b, |x, y| binary(op, x, y))
        }
        Expr::Array(rows) => {
            let cols = rows.first().map_or(0, Vec::len);
            let mut data = Vec::new();
            for row in rows {
                if row.len() != cols {
                    return Ok(V::One(err("#VALUE!")));
                }
                for x in row {
                    data.push(eval(x, home, ctx, depth + 1)?.first());
                }
            }
            V::Block(rows.len(), cols, data)
        }
        Expr::Call(name, args) => call(name, args, home, ctx, depth + 1)?,
    })
}

fn map1(v: V, f: impl Fn(Value) -> Value) -> V {
    match v {
        V::One(x) => V::One(f(x)),
        V::Block(r, c, d) => V::Block(r, c, d.into_iter().map(f).collect()),
    }
}

fn map2(a: V, b: V, f: impl Fn(&Value, &Value) -> Value) -> V {
    match (a, b) {
        (V::One(x), V::One(y)) => V::One(f(&x, &y)),
        (V::Block(r, c, d), V::One(y)) => V::Block(r, c, d.iter().map(|x| f(x, &y)).collect()),
        (V::One(x), V::Block(r, c, d)) => V::Block(r, c, d.iter().map(|y| f(&x, y)).collect()),
        (V::Block(r1, c1, d1), V::Block(r2, c2, d2)) => {
            let (r, c) = (r1.max(r2), c1.max(c2));
            let at = |d: &[Value], rr: usize, cc: usize, i: usize, j: usize| -> Value {
                let i = if rr == 1 { 0 } else { i };
                let j = if cc == 1 { 0 } else { j };
                if i < rr && j < cc {
                    d[i * cc + j].clone()
                } else {
                    err("#N/A")
                }
            };
            let mut data = Vec::with_capacity(r * c);
            for i in 0..r {
                for j in 0..c {
                    data.push(f(&at(&d1, r1, c1, i, j), &at(&d2, r2, c2, i, j)));
                }
            }
            V::Block(r, c, data)
        }
    }
}

/// A value as a number, the way arithmetic sees it.
fn num(v: &Value) -> Result<f64, Value> {
    match v {
        Value::Number(n) => Ok(*n),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Empty => Ok(0.0),
        Value::Text(t) => {
            let t = t.trim();
            if let Some(p) = t.strip_suffix('%') {
                return p
                    .trim()
                    .parse::<f64>()
                    .map(|n| n / 100.0)
                    .map_err(|_| err("#VALUE!"));
            }
            t.replace(',', "").parse().map_err(|_| err("#VALUE!"))
        }
        Value::Error(_) => Err(v.clone()),
    }
}

/// A value as text, the way `&` sees it.
fn text(v: &Value) -> Result<String, Value> {
    match v {
        Value::Number(n) => Ok(super::format::general(*n)),
        Value::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.to_string()),
        Value::Empty => Ok(String::new()),
        Value::Text(t) => Ok(t.clone()),
        Value::Error(_) => Err(v.clone()),
    }
}

fn truth(v: &Value) -> Result<bool, Value> {
    match v {
        Value::Bool(b) => Ok(*b),
        Value::Number(n) => Ok(*n != 0.0),
        Value::Empty => Ok(false),
        Value::Text(t) if t.eq_ignore_ascii_case("TRUE") => Ok(true),
        Value::Text(t) if t.eq_ignore_ascii_case("FALSE") => Ok(false),
        Value::Text(_) => Err(err("#VALUE!")),
        Value::Error(_) => Err(v.clone()),
    }
}

/// Orders two values the way Excel compares them: numbers before text
/// before TRUE/FALSE; text ignores case.
pub fn compare(a: &Value, b: &Value) -> Ordering {
    fn rank(v: &Value) -> u8 {
        match v {
            Value::Number(_) | Value::Empty => 0,
            Value::Text(_) => 1,
            Value::Bool(_) => 2,
            Value::Error(_) => 3,
        }
    }
    match (a, b) {
        (Value::Empty, Value::Text(t)) => "".cmp(t.to_lowercase().as_str()),
        (Value::Text(t), Value::Empty) => t.to_lowercase().as_str().cmp(""),
        (Value::Empty, Value::Bool(x)) => false.cmp(x),
        (Value::Bool(x), Value::Empty) => x.cmp(&false),
        _ => match rank(a).cmp(&rank(b)) {
            Ordering::Equal => match (a, b) {
                (Value::Text(x), Value::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
                (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
                _ => {
                    let x = num(a).unwrap_or(0.0);
                    let y = num(b).unwrap_or(0.0);
                    x.partial_cmp(&y).unwrap_or(Ordering::Equal)
                }
            },
            o => o,
        },
    }
}

fn binary(op: &str, a: &Value, b: &Value) -> Value {
    if let Value::Error(_) = a {
        return a.clone();
    }
    if let Value::Error(_) = b {
        return b.clone();
    }
    match op {
        "&" => match (text(a), text(b)) {
            (Ok(x), Ok(y)) => Value::Text(x + &y),
            (Err(e), _) | (_, Err(e)) => e,
        },
        "=" | "<>" | "<" | ">" | "<=" | ">=" => {
            let o = compare(a, b);
            Value::Bool(match op {
                "=" => o == Ordering::Equal,
                "<>" => o != Ordering::Equal,
                "<" => o == Ordering::Less,
                ">" => o == Ordering::Greater,
                "<=" => o != Ordering::Greater,
                _ => o != Ordering::Less,
            })
        }
        _ => {
            let (x, y) = match (num(a), num(b)) {
                (Ok(x), Ok(y)) => (x, y),
                (Err(e), _) | (_, Err(e)) => return e,
            };
            let n = match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" if y == 0.0 => return err("#DIV/0!"),
                "/" => x / y,
                _ => x.powf(y),
            };
            if n.is_finite() {
                Value::Number(n)
            } else {
                err("#NUM!")
            }
        }
    }
}

/// The numbers of the arguments of SUM and friends: numbers in cells count,
/// text and TRUE/FALSE in cells are skipped, typed values are converted.
fn numbers(args: &[V], out: &mut Vec<f64>) -> Result<(), Value> {
    for a in args {
        match a {
            V::One(v) => match v {
                Value::Empty => {}
                v => out.push(num(v)?),
            },
            V::Block(_, _, d) => {
                for v in d {
                    match v {
                        Value::Number(n) => out.push(*n),
                        Value::Error(_) => return Err(v.clone()),
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(())
}

/// A test like `">5"` or `"app*"` from COUNTIF and friends.
struct Criterion {
    op: &'static str,
    value: Value,
}

impl Criterion {
    fn new(v: &Value) -> Self {
        let Value::Text(t) = v else {
            return Self {
                op: "=",
                value: v.clone(),
            };
        };
        let (op, rest) = ["<=", ">=", "<>", "<", ">", "="]
            .iter()
            .find_map(|op| t.strip_prefix(op).map(|r| (*op, r)))
            .unwrap_or(("=", t.as_str()));
        let value = if let Ok(n) = rest.trim().parse::<f64>() {
            Value::Number(n)
        } else if rest.eq_ignore_ascii_case("TRUE") {
            Value::Bool(true)
        } else if rest.eq_ignore_ascii_case("FALSE") {
            Value::Bool(false)
        } else {
            Value::Text(rest.to_string())
        };
        Self { op, value }
    }

    fn test(&self, v: &Value) -> bool {
        match (&self.value, v) {
            (Value::Text(p), _) if p.is_empty() => {
                let empty =
                    matches!(v, Value::Empty) || matches!(v, Value::Text(t) if t.is_empty());
                if self.op == "<>" { !empty } else { empty }
            }
            (Value::Text(p), Value::Text(t)) if matches!(self.op, "=" | "<>") => {
                let m = wildcard(p, t);
                if self.op == "=" { m } else { !m }
            }
            (Value::Text(_), _) if self.op == "<>" => true,
            (Value::Number(_), Value::Number(_))
            | (Value::Text(_), Value::Text(_))
            | (Value::Bool(_), Value::Bool(_)) => {
                let o = compare(v, &self.value);
                match self.op {
                    "=" => o == Ordering::Equal,
                    "<>" => o != Ordering::Equal,
                    "<" => o == Ordering::Less,
                    ">" => o == Ordering::Greater,
                    "<=" => o != Ordering::Greater,
                    _ => o != Ordering::Less,
                }
            }
            (Value::Number(n), Value::Text(t)) if self.op == "=" => {
                t.trim().parse::<f64>().is_ok_and(|x| x == *n)
            }
            _ => self.op == "<>",
        }
    }
}

/// Matches text against a pattern with `*` and `?` (and `~` to escape),
/// ignoring case.
fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    fn go(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => (0..=t.len()).any(|i| go(&p[1..], &t[i..])),
            Some('?') => !t.is_empty() && go(&p[1..], &t[1..]),
            Some('~') if p.len() > 1 => t.first() == Some(&p[1]) && go(&p[2..], &t[1..]),
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    go(&p, &t)
}

fn round_to(n: f64, digits: f64, how: fn(f64) -> f64) -> f64 {
    let d = digits.trunc() as i32;
    let f = 10f64.powi(d.abs());
    let r = if d >= 0 {
        how(n * f) / f
    } else {
        how(n / f) * f
    };
    // Clean up binary noise like 2.675 -> 2.67499999.
    let s = format!("{r:.12}");
    s.parse().unwrap_or(r)
}

fn away(x: f64) -> f64 {
    let x = (x * 1e9).round() / 1e9;
    if x >= 0.0 { x.round() } else { -(-x).round() }
}

/// Days from 1970-01-01 to a date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year, month and day of days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The serial number Excel uses for a date (1900 system).
pub fn date_serial(y: i64, m: i64, d: i64) -> f64 {
    // Months past 12 roll into the next year, as in Excel.
    let y = y + (m - 1).div_euclid(12);
    let m = (m - 1).rem_euclid(12) + 1;
    let days = days_from_civil(y, m, 1) + d - 1;
    let serial = days + 25_569;
    // Excel counts a 29 February 1900 that never was.
    if serial < 61 {
        serial as f64 - 1.0
    } else {
        serial as f64
    }
}

/// The year, month and day of a serial date (1900 system).
pub fn serial_date(serial: f64) -> (i64, i64, i64) {
    let s = serial.floor() as i64;
    if s == 60 {
        return (1900, 2, 29);
    }
    let s = if s < 60 { s + 1 } else { s };
    civil_from_days(s - 25_569)
}

fn args_of(
    args: &[Expr],
    home: usize,
    ctx: &dyn Context,
    depth: u32,
) -> Result<Vec<V>, Unsupported> {
    args.iter().map(|a| eval(a, home, ctx, depth)).collect()
}

fn one(v: Value) -> R {
    Ok(V::One(v))
}

macro_rules! tri {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return Ok(V::One(e)),
        }
    };
}

fn lookup_pos(want: &Value, list: &[Value], mode: i32) -> Option<usize> {
    match mode {
        0 => list.iter().position(|v| match (want, v) {
            (Value::Text(p), Value::Text(t)) => wildcard(p, t),
            _ => {
                compare(v, want) == Ordering::Equal
                    && std::mem::discriminant(v) == std::mem::discriminant(want)
            }
        }),
        1 => {
            let mut best = None;
            for (i, v) in list.iter().enumerate() {
                if matches!(v, Value::Empty) {
                    continue;
                }
                if std::mem::discriminant(v) != std::mem::discriminant(want) {
                    continue;
                }
                if compare(v, want) != Ordering::Greater {
                    best = Some(i);
                } else {
                    break;
                }
            }
            best
        }
        _ => {
            let mut best = None;
            for (i, v) in list.iter().enumerate() {
                if std::mem::discriminant(v) != std::mem::discriminant(want) {
                    continue;
                }
                if compare(v, want) != Ordering::Less {
                    best = Some(i);
                } else {
                    break;
                }
            }
            best
        }
    }
}

fn if_family(name: &str, args: &[Expr], home: usize, ctx: &dyn Context, depth: u32) -> R {
    // SUMIF(range, test, [sum_range]) and the *IFS forms.
    let a = args_of(args, home, ctx, depth)?;
    let (target, pairs): (Option<&V>, Vec<(&V, &V)>) = match name {
        "SUMIF" | "AVERAGEIF" | "COUNTIF" => {
            if a.len() < 2 {
                return one(err("#VALUE!"));
            }
            let sum = if name == "COUNTIF" {
                None
            } else {
                Some(a.get(2).unwrap_or(&a[0]))
            };
            (sum, vec![(&a[0], &a[1])])
        }
        "COUNTIFS" => {
            if a.len() < 2 || a.len() % 2 != 0 {
                return one(err("#VALUE!"));
            }
            (None, a.chunks(2).map(|p| (&p[0], &p[1])).collect())
        }
        _ => {
            if a.len() < 3 || a.len() % 2 != 1 {
                return one(err("#VALUE!"));
            }
            (
                Some(&a[0]),
                a[1..].chunks(2).map(|p| (&p[0], &p[1])).collect(),
            )
        }
    };
    let shape = pairs[0].0.shape();
    let len = shape.0 * shape.1;
    let mut ok = vec![true; len];
    for (range, test) in &pairs {
        if range.shape() != shape {
            return one(err("#VALUE!"));
        }
        let c = Criterion::new(&(*test).clone().first());
        let vals = (*range).clone().values();
        for (i, v) in vals.iter().enumerate() {
            if !c.test(v) {
                ok[i] = false;
            }
        }
    }
    let picked: Vec<f64> = match target {
        None => return one(Value::Number(ok.iter().filter(|x| **x).count() as f64)),
        Some(t) => {
            let vals = t.clone().values();
            let cols = t.shape().1;
            let mut out = Vec::new();
            for (i, keep) in ok.iter().enumerate() {
                if !keep {
                    continue;
                }
                // A sum range of another size starts at its top-left cell.
                let (r, c) = (i / shape.1, i % shape.1);
                if let Some(Value::Number(n)) = vals.get(r * cols + c) {
                    out.push(*n);
                }
            }
            out
        }
    };
    one(match name {
        "SUMIF" | "SUMIFS" => Value::Number(picked.iter().sum()),
        "AVERAGEIF" | "AVERAGEIFS" if picked.is_empty() => err("#DIV/0!"),
        "AVERAGEIF" | "AVERAGEIFS" => {
            Value::Number(picked.iter().sum::<f64>() / picked.len() as f64)
        }
        "MAXIFS" => Value::Number(
            picked
                .iter()
                .copied()
                .fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))))
                .unwrap_or(0.0),
        ),
        _ => Value::Number(
            picked
                .iter()
                .copied()
                .fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.min(x))))
                .unwrap_or(0.0),
        ),
    })
}

fn call(name: &str, args: &[Expr], home: usize, ctx: &dyn Context, depth: u32) -> R {
    let arg = |i: usize| -> Result<Value, Unsupported> {
        match args.get(i) {
            Some(e) => Ok(eval(e, home, ctx, depth)?.first()),
            None => Ok(Value::Empty),
        }
    };
    let count = args.len();
    let need = |lo: usize, hi: usize| count >= lo && count <= hi;
    match name {
        "IF" => {
            if !need(1, 3) {
                return one(err("#VALUE!"));
            }
            let c = tri!(truth(&arg(0)?));
            if c {
                eval(args.get(1).unwrap_or(&Expr::Bool(true)), home, ctx, depth)
            } else if count > 2 {
                eval(&args[2], home, ctx, depth)
            } else {
                one(Value::Bool(false))
            }
        }
        "IFS" => {
            for pair in args.chunks(2) {
                if pair.len() < 2 {
                    return one(err("#VALUE!"));
                }
                if tri!(truth(&eval(&pair[0], home, ctx, depth)?.first())) {
                    return eval(&pair[1], home, ctx, depth);
                }
            }
            one(err("#N/A"))
        }
        "IFERROR" | "IFNA" => {
            if !need(2, 2) {
                return one(err("#VALUE!"));
            }
            let v = eval(&args[0], home, ctx, depth)?;
            let first = v.clone().first();
            let caught = match &first {
                Value::Error(e) => name == "IFERROR" || e == "#N/A",
                _ => false,
            };
            if caught {
                eval(&args[1], home, ctx, depth)
            } else {
                Ok(v)
            }
        }
        "CHOOSE" => {
            let i = tri!(num(&arg(0)?)) as usize;
            if i == 0 || i >= count {
                return one(err("#VALUE!"));
            }
            eval(&args[i], home, ctx, depth)
        }
        "AND" | "OR" => {
            let a = args_of(args, home, ctx, depth)?;
            let mut seen = Vec::new();
            for v in a {
                for x in v.values() {
                    match x {
                        Value::Empty | Value::Text(_) => {}
                        x => seen.push(tri!(truth(&x))),
                    }
                }
            }
            if seen.is_empty() {
                return one(err("#VALUE!"));
            }
            one(Value::Bool(if name == "AND" {
                seen.iter().all(|x| *x)
            } else {
                seen.iter().any(|x| *x)
            }))
        }
        "NOT" => one(Value::Bool(!tri!(truth(&arg(0)?)))),
        "TRUE" => one(Value::Bool(true)),
        "FALSE" => one(Value::Bool(false)),
        "SUM" | "PRODUCT" | "AVERAGE" | "MIN" | "MAX" | "MEDIAN" | "STDEV" | "STDEV.S" => {
            let a = args_of(args, home, ctx, depth)?;
            let mut n = Vec::new();
            tri!(numbers(&a, &mut n));
            one(match name {
                "SUM" => Value::Number(n.iter().sum()),
                "PRODUCT" if n.is_empty() => Value::Number(0.0),
                "PRODUCT" => Value::Number(n.iter().product()),
                "AVERAGE" if n.is_empty() => err("#DIV/0!"),
                "AVERAGE" => Value::Number(n.iter().sum::<f64>() / n.len() as f64),
                "MIN" => Value::Number(
                    n.iter()
                        .copied()
                        .fold(f64::INFINITY, f64::min)
                        .min(if n.is_empty() { 0.0 } else { f64::INFINITY }),
                ),
                "MAX" => Value::Number(
                    n.iter()
                        .copied()
                        .fold(f64::NEG_INFINITY, f64::max)
                        .max(if n.is_empty() { 0.0 } else { f64::NEG_INFINITY }),
                ),
                "MEDIAN" if n.is_empty() => err("#NUM!"),
                "MEDIAN" => {
                    n.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
                    let m = n.len() / 2;
                    Value::Number(if n.len() % 2 == 1 {
                        n[m]
                    } else {
                        (n[m - 1] + n[m]) / 2.0
                    })
                }
                _ if n.len() < 2 => err("#DIV/0!"),
                _ => {
                    let mean = n.iter().sum::<f64>() / n.len() as f64;
                    let var =
                        n.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n.len() - 1) as f64;
                    Value::Number(var.sqrt())
                }
            })
        }
        "COUNT" | "COUNTA" | "COUNTBLANK" => {
            let a = args_of(args, home, ctx, depth)?;
            let mut c = 0;
            for v in &a {
                let block = matches!(v, V::Block(..));
                for x in v.clone().values() {
                    let hit = match name {
                        "COUNT" => {
                            matches!(x, Value::Number(_))
                                || (!block && num(&x).is_ok() && !matches!(x, Value::Empty))
                        }
                        "COUNTA" => !matches!(x, Value::Empty),
                        _ => {
                            matches!(x, Value::Empty)
                                || matches!(&x, Value::Text(t) if t.is_empty())
                        }
                    };
                    if hit {
                        c += 1;
                    }
                }
            }
            one(Value::Number(c as f64))
        }
        "SUMIF" | "SUMIFS" | "COUNTIF" | "COUNTIFS" | "AVERAGEIF" | "AVERAGEIFS" | "MAXIFS"
        | "MINIFS" => if_family(name, args, home, ctx, depth),
        "SUMPRODUCT" => {
            let a = args_of(args, home, ctx, depth)?;
            let Some(first) = a.first() else {
                return one(err("#VALUE!"));
            };
            let shape = first.shape();
            if a.iter().any(|v| v.shape() != shape) {
                return one(err("#VALUE!"));
            }
            let lists: Vec<Vec<Value>> = a.into_iter().map(V::values).collect();
            let mut total = 0.0;
            for i in 0..shape.0 * shape.1 {
                let mut p = 1.0;
                for l in &lists {
                    match &l[i] {
                        Value::Number(n) => p *= n,
                        Value::Error(_) => return one(l[i].clone()),
                        _ => p = 0.0,
                    }
                }
                total += p;
            }
            one(Value::Number(total))
        }
        "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
            let n = tri!(num(&arg(0)?));
            let d = tri!(num(&arg(1)?));
            let how: fn(f64) -> f64 = match name {
                "ROUND" => away,
                "ROUNDUP" => |x: f64| {
                    let x = (x * 1e9).round() / 1e9;
                    if x >= 0.0 { x.ceil() } else { x.floor() }
                },
                _ => |x: f64| {
                    let x = (x * 1e9).round() / 1e9;
                    x.trunc()
                },
            };
            one(Value::Number(round_to(n, d, how)))
        }
        "INT" => one(Value::Number(tri!(num(&arg(0)?)).floor())),
        "ABS" => one(Value::Number(tri!(num(&arg(0)?)).abs())),
        "SIGN" => {
            let n = tri!(num(&arg(0)?));
            one(Value::Number(if n > 0.0 {
                1.0
            } else if n < 0.0 {
                -1.0
            } else {
                0.0
            }))
        }
        "SQRT" => {
            let n = tri!(num(&arg(0)?));
            one(if n < 0.0 {
                err("#NUM!")
            } else {
                Value::Number(n.sqrt())
            })
        }
        "EXP" => one(Value::Number(tri!(num(&arg(0)?)).exp())),
        "LN" | "LOG10" | "LOG" => {
            let n = tri!(num(&arg(0)?));
            if n <= 0.0 {
                return one(err("#NUM!"));
            }
            one(Value::Number(match name {
                "LN" => n.ln(),
                "LOG10" => n.log10(),
                _ => {
                    let base = if count > 1 { tri!(num(&arg(1)?)) } else { 10.0 };
                    n.ln() / base.ln()
                }
            }))
        }
        "PI" => one(Value::Number(std::f64::consts::PI)),
        "POWER" => one(binary("^", &arg(0)?, &arg(1)?)),
        "MOD" => {
            let n = tri!(num(&arg(0)?));
            let d = tri!(num(&arg(1)?));
            one(if d == 0.0 {
                err("#DIV/0!")
            } else {
                Value::Number(n - d * (n / d).floor())
            })
        }
        "CEILING" | "FLOOR" => {
            let n = tri!(num(&arg(0)?));
            let s = if count > 1 { tri!(num(&arg(1)?)) } else { 1.0 };
            if s == 0.0 {
                return one(Value::Number(0.0));
            }
            let q = (n / s * 1e9).round() / 1e9;
            one(Value::Number(if name == "CEILING" {
                q.ceil() * s
            } else {
                q.floor() * s
            }))
        }
        "CONCAT" | "CONCATENATE" => {
            let a = args_of(args, home, ctx, depth)?;
            let mut s = String::new();
            for v in a {
                for x in v.values() {
                    s.push_str(&tri!(text(&x)));
                }
            }
            one(Value::Text(s))
        }
        "TEXTJOIN" => {
            let a = args_of(args, home, ctx, depth)?;
            if a.len() < 3 {
                return one(err("#VALUE!"));
            }
            let sep = tri!(text(&a[0].clone().first()));
            let skip = tri!(truth(&a[1].clone().first()));
            let mut parts = Vec::new();
            for v in a.into_iter().skip(2) {
                for x in v.values() {
                    let t = tri!(text(&x));
                    if !(skip && t.is_empty()) {
                        parts.push(t);
                    }
                }
            }
            one(Value::Text(parts.join(&sep)))
        }
        "LEN" => one(Value::Number(tri!(text(&arg(0)?)).chars().count() as f64)),
        "UPPER" => one(Value::Text(tri!(text(&arg(0)?)).to_uppercase())),
        "LOWER" => one(Value::Text(tri!(text(&arg(0)?)).to_lowercase())),
        "TRIM" => one(Value::Text(
            tri!(text(&arg(0)?))
                .split(' ')
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        )),
        "PROPER" => {
            let t = tri!(text(&arg(0)?));
            let mut out = String::new();
            let mut start = true;
            for c in t.chars() {
                if start {
                    out.extend(c.to_uppercase());
                } else {
                    out.extend(c.to_lowercase());
                }
                start = !c.is_alphabetic();
            }
            one(Value::Text(out))
        }
        "LEFT" | "RIGHT" => {
            let t: Vec<char> = tri!(text(&arg(0)?)).chars().collect();
            let n = if count > 1 { tri!(num(&arg(1)?)) } else { 1.0 };
            if n < 0.0 {
                return one(err("#VALUE!"));
            }
            let n = (n as usize).min(t.len());
            let s: String = if name == "LEFT" {
                t[..n].iter().collect()
            } else {
                t[t.len() - n..].iter().collect()
            };
            one(Value::Text(s))
        }
        "MID" => {
            let t: Vec<char> = tri!(text(&arg(0)?)).chars().collect();
            let start = tri!(num(&arg(1)?));
            let n = tri!(num(&arg(2)?));
            if start < 1.0 || n < 0.0 {
                return one(err("#VALUE!"));
            }
            let s = (start as usize - 1).min(t.len());
            let e = (s + n as usize).min(t.len());
            one(Value::Text(t[s..e].iter().collect()))
        }
        "REPT" => {
            let t = tri!(text(&arg(0)?));
            let n = tri!(num(&arg(1)?));
            if !(0.0..=32767.0).contains(&n) {
                return one(err("#VALUE!"));
            }
            one(Value::Text(t.repeat(n as usize)))
        }
        "SUBSTITUTE" => {
            let t = tri!(text(&arg(0)?));
            let old = tri!(text(&arg(1)?));
            let new = tri!(text(&arg(2)?));
            if old.is_empty() {
                return one(Value::Text(t));
            }
            if count > 3 {
                let k = tri!(num(&arg(3)?)) as usize;
                let mut out = String::new();
                let mut rest = t.as_str();
                let mut seen = 0;
                while let Some(at) = rest.find(&old) {
                    seen += 1;
                    out.push_str(&rest[..at]);
                    out.push_str(if seen == k { &new } else { &old });
                    rest = &rest[at + old.len()..];
                }
                out.push_str(rest);
                return one(Value::Text(out));
            }
            one(Value::Text(t.replace(&old, &new)))
        }
        "FIND" | "SEARCH" => {
            let what = tri!(text(&arg(0)?));
            let within = tri!(text(&arg(1)?));
            let from = if count > 2 {
                tri!(num(&arg(2)?)) as usize
            } else {
                1
            };
            let chars: Vec<char> = within.chars().collect();
            if from == 0 || from > chars.len() + 1 {
                return one(err("#VALUE!"));
            }
            let w: Vec<char> = what.chars().collect();
            for i in from - 1..=chars.len().saturating_sub(w.len()) {
                let hay: String = chars[i..(i + w.len()).min(chars.len())].iter().collect();
                let hit = if name == "FIND" {
                    hay == what
                } else {
                    wildcard(&what, &hay) || hay.to_lowercase() == what.to_lowercase()
                };
                if hit {
                    return one(Value::Number((i + 1) as f64));
                }
            }
            one(err("#VALUE!"))
        }
        "VALUE" => {
            let v = arg(0)?;
            one(match &v {
                Value::Number(_) => v,
                _ => num(&v).map_or_else(|e| e, Value::Number),
            })
        }
        "TEXT" => {
            let v = arg(0)?;
            let code = tri!(text(&arg(1)?));
            if let Value::Error(_) = v {
                return one(v);
            }
            one(Value::Text(super::format::display(&v, &code, false)))
        }
        "ISBLANK" => one(Value::Bool(matches!(arg(0)?, Value::Empty))),
        "ISNUMBER" => one(Value::Bool(matches!(arg(0)?, Value::Number(_)))),
        "ISTEXT" => one(Value::Bool(matches!(arg(0)?, Value::Text(_)))),
        "ISERROR" => one(Value::Bool(matches!(arg(0)?, Value::Error(_)))),
        "ISNA" => one(Value::Bool(
            matches!(arg(0)?, Value::Error(e) if e == "#N/A"),
        )),
        "TODAY" => one(Value::Number(ctx.now().floor())),
        "NOW" => one(Value::Number(ctx.now())),
        "DATE" => {
            let y = tri!(num(&arg(0)?)) as i64;
            let m = tri!(num(&arg(1)?)) as i64;
            let d = tri!(num(&arg(2)?)) as i64;
            let y = if y < 1900 { y + 1900 } else { y };
            one(Value::Number(date_serial(y, m, d)))
        }
        "YEAR" | "MONTH" | "DAY" => {
            let n = tri!(num(&arg(0)?));
            if n < 0.0 {
                return one(err("#NUM!"));
            }
            let (y, m, d) = serial_date(n);
            one(Value::Number(match name {
                "YEAR" => y,
                "MONTH" => m,
                _ => d,
            } as f64))
        }
        "VLOOKUP" | "HLOOKUP" => {
            if !need(3, 4) {
                return one(err("#VALUE!"));
            }
            let want = arg(0)?;
            let table = eval(&args[1], home, ctx, depth)?;
            let idx = tri!(num(&arg(2)?)) as usize;
            let approx = if count > 3 {
                tri!(truth(&arg(3)?))
            } else {
                true
            };
            let (rows, cols) = table.shape();
            let data = table.values();
            let vertical = name == "VLOOKUP";
            let (lines, width) = if vertical { (rows, cols) } else { (cols, rows) };
            if idx < 1 || idx > width {
                return one(err(if idx < 1 { "#VALUE!" } else { "#REF!" }));
            }
            let key = |i: usize, j: usize| -> Value {
                if vertical {
                    data[i * cols + j].clone()
                } else {
                    data[j * cols + i].clone()
                }
            };
            let keys: Vec<Value> = (0..lines).map(|i| key(i, 0)).collect();
            match lookup_pos(&want, &keys, if approx { 1 } else { 0 }) {
                Some(i) => one(key(i, idx - 1)),
                None => one(err("#N/A")),
            }
        }
        "MATCH" => {
            let want = arg(0)?;
            let list = eval(args.get(1).unwrap_or(&Expr::Blank), home, ctx, depth)?.values();
            let mode = if count > 2 {
                tri!(num(&arg(2)?)) as i32
            } else {
                1
            };
            match lookup_pos(&want, &list, mode.signum()) {
                Some(i) => one(Value::Number((i + 1) as f64)),
                None => one(err("#N/A")),
            }
        }
        "XLOOKUP" => {
            if !need(3, 6) {
                return one(err("#VALUE!"));
            }
            let want = arg(0)?;
            let keys = eval(&args[1], home, ctx, depth)?.values();
            let back = eval(&args[2], home, ctx, depth)?;
            let mode = if count > 4 {
                tri!(num(&arg(4)?)) as i32
            } else {
                0
            };
            if mode != 0 && mode != 2 {
                return Err(Unsupported);
            }
            match lookup_pos(&want, &keys, 0) {
                Some(i) => {
                    let (r, c) = back.shape();
                    let d = back.values();
                    if r == 1 || c == 1 {
                        one(d.get(i).cloned().unwrap_or(err("#N/A")))
                    } else {
                        Ok(V::Block(1, c, d[i * c..(i + 1) * c].to_vec()))
                    }
                }
                None if count > 3 => eval(&args[3], home, ctx, depth),
                None => one(err("#N/A")),
            }
        }
        "INDEX" => {
            let table = eval(args.first().unwrap_or(&Expr::Blank), home, ctx, depth)?;
            let (rows, cols) = table.shape();
            let mut r = tri!(num(&arg(1)?)) as usize;
            let mut c = if count > 2 {
                tri!(num(&arg(2)?)) as usize
            } else {
                0
            };
            if rows == 1 && count == 2 {
                c = r;
                r = 1;
            }
            if c == 0 && cols == 1 {
                c = 1;
            }
            let data = table.values();
            if r > rows || c > cols {
                return one(err("#REF!"));
            }
            match (r, c) {
                (0, 0) => Ok(V::Block(rows, cols, data)),
                (0, c) => Ok(V::Block(
                    rows,
                    1,
                    (0..rows).map(|i| data[i * cols + c - 1].clone()).collect(),
                )),
                (r, 0) => Ok(V::Block(1, cols, data[(r - 1) * cols..r * cols].to_vec())),
                (r, c) => one(data[(r - 1) * cols + c - 1].clone()),
            }
        }
        _ => Err(Unsupported),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_cells() {
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(25), "Z");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(16_383), "XFD");
        assert_eq!(parse_cell("B3"), Some((2, 1)));
        assert_eq!(parse_cell("$AA$10"), Some((9, 26)));
        assert_eq!(parse_cell("B"), None);
        assert_eq!(parse_area("C4:A1"), Some((0, 0, 3, 2)));
    }

    #[test]
    fn references_move_with_rows_and_columns() {
        let ins = Shift::InsertRows { at: 2, count: 1 };
        assert_eq!(
            shift_formula("SUM(A1:A5)+B3", "S", "S", ins),
            "SUM(A1:A6)+B4"
        );
        assert_eq!(shift_formula("A1+$B$2", "S", "S", ins), "A1+$B$2");
        let del = Shift::DeleteRows { at: 1, count: 1 };
        assert_eq!(shift_formula("A2+A3", "S", "S", del), "#REF!+A2");
        assert_eq!(shift_formula("SUM(A1:A3)", "S", "S", del), "SUM(A1:A2)");
        // Another sheet's references stay; this sheet's named ones move.
        assert_eq!(shift_formula("Data!A3+A3", "S", "Data", ins), "Data!A4+A3");
        assert_eq!(
            shift_formula(
                "'My data'!B2",
                "S",
                "my data",
                Shift::InsertCols { at: 0, count: 2 }
            ),
            "'My data'!D2"
        );
        assert_eq!(move_formula("A1*$B1+C$1", 2, 1), "B3*$B3+D$1");
        assert_eq!(
            rename_in_formula("Old!A1+1", "old", Some("New sheet")),
            "'New sheet'!A1+1"
        );
        assert_eq!(shift_list("A1:B4 D5", del).as_deref(), Some("A1:B3 D4"));
        // Text in quotes and function names are not references.
        assert_eq!(
            shift_formula("LOG10(A3)&\"A3\"", "S", "S", ins),
            "LOG10(A4)&\"A3\""
        );
    }

    #[test]
    fn dates_count_like_excel() {
        assert_eq!(date_serial(1900, 1, 1), 1.0);
        assert_eq!(date_serial(1900, 3, 1), 61.0);
        assert_eq!(date_serial(2026, 12, 17), 46_373.0);
        assert_eq!(serial_date(46_373.0), (2026, 12, 17));
        assert_eq!(serial_date(60.0), (1900, 2, 29));
        assert_eq!(serial_date(1.0), (1900, 1, 1));
    }

    #[test]
    fn wildcards_and_tests() {
        assert!(wildcard("ap*", "Apple"));
        assert!(wildcard("?at", "cat"));
        assert!(!wildcard("?at", "at"));
        assert!(Criterion::new(&Value::Text(">5".into())).test(&Value::Number(6.0)));
        assert!(!Criterion::new(&Value::Text(">5".into())).test(&Value::Text("9".into())));
        assert!(Criterion::new(&Value::Text("<>".into())).test(&Value::Number(1.0)));
        assert!(Criterion::new(&Value::Text("".into())).test(&Value::Empty));
    }
}
