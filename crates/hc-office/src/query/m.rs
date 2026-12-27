//! Reads the M language, as far as queries made with buttons use it.

use std::ops::Range;

/// A word of the language, and where it stands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    /// A name or a word of the language: `Table.Sort`, `let`.
    Word(String),
    /// A name in quotes: `#"Changed Type"`.
    Quoted(String),
    Text(String),
    Number(f64),
    Sign(&'static str),
}

type Told<T> = Result<T, String>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Token {
    pub tok: Tok,
    pub at: Range<usize>,
}

const SIGNS: [&str; 26] = [
    "...", "=>", "<=", ">=", "<>", "..", "??", "(", ")", "[", "]", "{", "}", ",", ";", "=", "<",
    ">", "&", "+", "-", "*", "/", "?", "@", "!",
];

/// Text in quotes from `from`, which is just after the first one; and where
/// it ends.
fn quoted(src: &str, from: usize) -> Told<(String, usize)> {
    let mut out = String::new();
    let mut at = from;
    loop {
        let rest = &src[at..];
        let c = rest.chars().next().ok_or("a quote is not closed")?;
        if let Some(after) = rest.strip_prefix("\"\"") {
            out.push('"');
            at = src.len() - after.len();
        } else if c == '"' {
            return Ok((out, at + 1));
        } else if let Some((signs, after)) = rest.strip_prefix("#(").and_then(|r| r.split_once(')'))
        {
            for sign in signs.split(',') {
                out.push(match sign.trim() {
                    "lf" => '\n',
                    "cr" => '\r',
                    "tab" => '\t',
                    "#" => '#',
                    code => u32::from_str_radix(code, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .ok_or("a sign in a text cannot be read")?,
                });
            }
            at = src.len() - after.len();
        } else {
            out.push(c);
            at += c.len_utf8();
        }
    }
}

/// The words of a text in the language.
pub(crate) fn tokens(src: &str) -> Told<Vec<Token>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = src[at..].chars().next() {
        let rest = &src[at..];
        let start = at;
        if c.is_whitespace() || c == '\u{FEFF}' {
            at += c.len_utf8();
            continue;
        }
        if rest.starts_with("//") {
            at += rest.find(['\r', '\n']).unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("/*") {
            at += rest.find("*/").ok_or("a comment is not closed")? + 2;
            continue;
        }
        let tok = if c == '"' {
            let (text, end) = quoted(src, at + 1)?;
            at = end;
            Tok::Text(text)
        } else if rest.starts_with("#\"") {
            let (text, end) = quoted(src, at + 2)?;
            at = end;
            Tok::Quoted(text)
        } else if c.is_ascii_digit() {
            let number = |c: char| c.is_ascii_alphanumeric() || c == '.';
            let mut end = rest.find(|c| !number(c)).unwrap_or(rest.len());
            // 1e-5, but not `1..5`.
            if rest[..end].ends_with(['e', 'E']) && !rest.starts_with("0x") {
                let more = rest[end..].strip_prefix(['-', '+']).unwrap_or("");
                let digits = more.find(|c: char| !c.is_ascii_digit());
                end = rest.len() - more.len() + digits.unwrap_or(more.len());
            }
            if let Some(dots) = rest[..end].find("..") {
                end = dots;
            }
            let text = &rest[..end];
            at += end;
            let n = match text.strip_prefix("0x").or(text.strip_prefix("0X")) {
                Some(hex) => u64::from_str_radix(hex, 16).ok().map(|n| n as f64),
                None => text.parse().ok(),
            };
            Tok::Number(n.ok_or("a number cannot be read")?)
        } else if c.is_alphabetic() || c == '_' || c == '#' {
            let part = |(i, c): (usize, char)| {
                let dot = c == '.' && rest[i + 1..].starts_with(char::is_alphabetic);
                (!(c.is_alphanumeric() || c == '_' || dot || is_mark(c) || i == 0)).then_some(i)
            };
            let end = rest.char_indices().find_map(part).unwrap_or(rest.len());
            at += end;
            Tok::Word(rest[..end].to_string())
        } else {
            let sign = SIGNS.iter().find(|s| rest.starts_with(**s));
            let sign = sign.ok_or_else(|| format!("\"{c}\" is not expected"))?;
            at += sign.len();
            Tok::Sign(sign)
        };
        out.push(Token { tok, at: start..at });
    }
    Ok(out)
}

/// Marks over and under letters are part of a name.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6ED)
}

fn is(t: Option<&Token>, sign: &str) -> bool {
    matches!(t, Some(Token { tok: Tok::Sign(s), .. }) if *s == sign)
}

fn word(t: Option<&Token>, wanted: &str) -> bool {
    matches!(t, Some(Token { tok: Tok::Word(w), .. }) if w == wanted)
}

fn name(t: Option<&Token>) -> Option<String> {
    match &t?.tok {
        Tok::Word(w) | Tok::Quoted(w) => Some(w.clone()),
        _ => None,
    }
}

/// How much deeper in brackets or `let` the words after this one are.
fn depth(t: &Token) -> i32 {
    match &t.tok {
        Tok::Sign("(" | "[" | "{") => 1,
        Tok::Sign(")" | "]" | "}") => -1,
        Tok::Word(w) if w == "let" => 1,
        Tok::Word(w) if w == "in" => -1,
        _ => 0,
    }
}

/// A named part of a text in the language.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Named {
    pub name: String,
    /// All of it, from its first word to the last of what it is.
    pub all: Range<usize>,
    /// Where its name stands.
    pub name_at: Range<usize>,
    /// What it is.
    pub body: Range<usize>,
}

/// The queries of a section: `shared Name = …;`.
pub(crate) fn section(src: &str) -> Told<Vec<Named>> {
    let all = tokens(src)?;
    let mut out = Vec::new();
    let mut i = 0;
    if word(all.first(), "section") {
        i = all
            .iter()
            .position(|t| t.tok == Tok::Sign(";"))
            .unwrap_or(0)
            + 1;
    }
    while i < all.len() {
        let start = i;
        // What is said about the query stands before it, in brackets.
        let mut deep = 0;
        while i < all.len() && !(deep == 0 && is(all.get(i), "=")) {
            deep += depth(&all[i]);
            i += 1;
        }
        let Some(name) = i.checked_sub(1).and_then(|n| name(all.get(n))) else {
            return Err("a query has no name".into());
        };
        let name_at = all[i - 1].at.clone();
        i += 1;
        let from = i;
        while i < all.len() && !(deep == 0 && is(all.get(i), ";")) {
            deep += depth(&all[i]);
            i += 1;
        }
        if i == from {
            return Err("a query is empty".into());
        }
        let end = all[i - 1].at.end;
        out.push(Named {
            name,
            all: all[start].at.start..end,
            name_at,
            body: all[from].at.start..end,
        });
        i += 1;
    }
    Ok(out)
}

/// A query in steps: `let A = …, B = … in B`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Steps {
    pub steps: Vec<Named>,
    /// The name of the step that is the result, and where it stands.
    pub result: (String, Range<usize>),
}

/// The steps of a query. None when it is written in another way.
pub(crate) fn steps(src: &str) -> Told<Option<Steps>> {
    let all = tokens(src)?;
    if !word(all.first(), "let") {
        return Ok(None);
    }
    let mut out = Vec::new();
    let mut i = 1;
    loop {
        let start = i;
        let Some(name) = name(all.get(i)).filter(|_| is(all.get(i + 1), "=")) else {
            return Ok(None);
        };
        i += 2;
        let from = i;
        let mut deep = 0;
        while let Some(t) = all.get(i) {
            if deep == 0 && (is(Some(t), ",") || word(Some(t), "in")) {
                break;
            }
            deep += depth(t);
            i += 1;
        }
        if i == from || i >= all.len() {
            return Err("the steps end too early".into());
        }
        let end = all[i - 1].at.end;
        out.push(Named {
            name,
            all: all[start].at.start..end,
            name_at: all[start].at.clone(),
            body: all[from].at.start..end,
        });
        i += 1;
        if word(all.get(i - 1), "in") {
            break;
        }
    }
    match (&all[i..], name_of_result(&all[i..])) {
        ([one], Some(result)) => Ok(Some(Steps {
            steps: out,
            result: (result, one.at.clone()),
        })),
        _ => Ok(None),
    }
}

fn name_of_result(rest: &[Token]) -> Option<String> {
    name(rest.first())
}

/// A name as it is written: in quotes when it is not a plain word.
pub(crate) fn written_name(name: &str) -> String {
    const WORDS: [&str; 16] = [
        "and",
        "as",
        "each",
        "else",
        "error",
        "false",
        "if",
        "in",
        "is",
        "let",
        "meta",
        "not",
        "or",
        "otherwise",
        "then",
        "true",
    ];
    const MORE: [&str; 4] = ["null", "section", "shared", "try"];
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !WORDS.contains(&name)
        && !MORE.contains(&name)
        && name != "type";
    if plain {
        name.to_string()
    } else {
        format!("#{}", written_text(name))
    }
}

/// A text as it is written, in quotes.
pub(crate) fn written_text(text: &str) -> String {
    let mut out = String::from("\"");
    for (i, c) in text.char_indices() {
        match c {
            '"' => out.push_str("\"\""),
            '\n' => out.push_str("#(lf)"),
            '\r' => out.push_str("#(cr)"),
            '\t' => out.push_str("#(tab)"),
            '#' if text[i..].starts_with("#(") => out.push_str("#(#)"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    /// A step, a function or a word such as `Order.Ascending`.
    Name(String),
    List(Vec<Expr>),
    Record(Vec<(String, Expr)>),
    Call(Box<Expr>, Vec<Expr>),
    /// `each …`: done for every row.
    Each(Box<Expr>),
    /// `[Name]` of the row at hand, or of what is before it.
    Field(Option<Box<Expr>>, String),
    /// `x{0}` and `x{[Item="Sheet1"]}`.
    Item(Box<Expr>, Box<Expr>),
    /// `type text`.
    Type(String),
    Two(&'static str, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Minus(Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
}

struct Reader {
    all: Vec<Token>,
    at: usize,
    deep: u32,
}

/// Reads one expression.
pub(crate) fn expression(src: &str) -> Told<Expr> {
    let mut r = Reader {
        all: tokens(src)?,
        at: 0,
        deep: 0,
    };
    let e = r.whole()?;
    match r.all.get(r.at) {
        None => Ok(e),
        Some(t) => Err(r.unexpected(t)),
    }
}

impl Reader {
    fn unexpected(&self, t: &Token) -> String {
        match &t.tok {
            Tok::Word(w) | Tok::Quoted(w) => format!("\"{w}\" is not known here"),
            Tok::Text(t) => format!("the text \"{t}\" is not expected"),
            Tok::Number(n) => format!("the number {n} is not expected"),
            Tok::Sign(s) => format!("\"{s}\" is not known here"),
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.all.get(self.at)
    }

    fn takes(&mut self, sign: &str) -> bool {
        let yes = is(self.peek(), sign);
        self.at += usize::from(yes);
        yes
    }

    fn takes_word(&mut self, wanted: &str) -> bool {
        let yes = word(self.peek(), wanted);
        self.at += usize::from(yes);
        yes
    }

    fn needs(&mut self, sign: &str) -> Told<()> {
        if self.takes(sign) {
            Ok(())
        } else {
            Err(self
                .peek()
                .map_or(format!("\"{sign}\" is missing"), |t| self.unexpected(t)))
        }
    }

    fn whole(&mut self) -> Told<Expr> {
        self.deep += 1;
        if self.deep > 60 {
            return Err("it is too deep".into());
        }
        let done = self.either();
        self.deep -= 1;
        done
    }

    fn either(&mut self) -> Told<Expr> {
        if self.takes_word("each") {
            return Ok(Expr::Each(Box::new(self.whole()?)));
        }
        if self.takes_word("if") {
            let when = self.whole()?;
            if !self.takes_word("then") {
                return Err("\"then\" is missing".into());
            }
            let yes = self.whole()?;
            if !self.takes_word("else") {
                return Err("\"else\" is missing".into());
            }
            let no = self.whole()?;
            return Ok(Expr::If(Box::new(when), Box::new(yes), Box::new(no)));
        }
        self.level(0)
    }

    /// Two sides and a sign between them, the loosest signs first.
    fn level(&mut self, level: usize) -> Told<Expr> {
        const LEVELS: [&[&str]; 6] = [
            &["or"],
            &["and"],
            &["=", "<>"],
            &["<", "<=", ">", ">="],
            &["+", "-", "&"],
            &["*", "/"],
        ];
        let Some(signs) = LEVELS.get(level) else {
            return self.one();
        };
        let mut left = self.level(level + 1)?;
        loop {
            let found = signs
                .iter()
                .find(|s| is(self.peek(), s) || word(self.peek(), s));
            let Some(sign) = found else {
                return Ok(left);
            };
            self.at += 1;
            let right = self.level(level + 1)?;
            left = Expr::Two(sign, Box::new(left), Box::new(right));
        }
    }

    fn one(&mut self) -> Told<Expr> {
        // `not not not …` and `- - - …` go deeper too.
        self.deep += 1;
        if self.deep > 60 {
            return Err("it is too deep".into());
        }
        let done = if self.takes_word("not") {
            self.one().map(|e| Expr::Not(Box::new(e)))
        } else if self.takes("-") {
            self.one().map(|e| match e {
                Expr::Number(n) => Expr::Number(-n),
                e => Expr::Minus(Box::new(e)),
            })
        } else if self.takes_word("type") {
            self.kind()
        } else {
            self.first().and_then(|e| self.after(e))
        };
        self.deep -= 1;
        done
    }

    fn kind(&mut self) -> Told<Expr> {
        self.takes_word("nullable");
        match name(self.peek()) {
            Some(kind) if kind != "table" && kind != "function" => {
                self.at += 1;
                Ok(Expr::Type(kind))
            }
            Some(kind) => Err(format!("\"type {kind}\" is not known here")),
            None => Err("a type is missing".into()),
        }
    }

    fn first(&mut self) -> Told<Expr> {
        let Some(t) = self.peek().cloned() else {
            return Err("it ends too early".into());
        };
        self.at += 1;
        Ok(match t.tok {
            Tok::Number(n) => Expr::Number(n),
            Tok::Text(t) => Expr::Text(t),
            Tok::Quoted(n) => Expr::Name(n),
            Tok::Word(w) => match w.as_str() {
                "null" => Expr::Null,
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                "let" | "try" | "error" | "in" | "then" | "else" | "otherwise" | "meta" | "is"
                | "as" => return Err(format!("\"{w}\" is not known here")),
                _ => Expr::Name(w),
            },
            Tok::Sign("(") => {
                let e = self.whole()?;
                self.needs(")")?;
                e
            }
            Tok::Sign("{") => Expr::List(self.many("}")?),
            Tok::Sign("[") => self.bracket(None)?,
            Tok::Sign(_) => return Err(self.unexpected(&t)),
        })
    }

    fn many(&mut self, end: &str) -> Told<Vec<Expr>> {
        let mut out = Vec::new();
        if self.takes(end) {
            return Ok(out);
        }
        loop {
            out.push(self.whole()?);
            if self.takes(end) {
                return Ok(out);
            }
            self.needs(",")?;
        }
    }

    /// After `[`: the name of a field, which may be of several words, or a
    /// record.
    fn bracket(&mut self, of: Option<Box<Expr>>) -> Told<Expr> {
        if of.is_none() && self.takes("]") {
            return Ok(Expr::Record(Vec::new()));
        }
        let field = self.field()?;
        if self.takes("]") {
            return Ok(Expr::Field(of, field));
        }
        if of.is_some() {
            self.needs("]")?;
        }
        let mut out = Vec::new();
        let mut field = field;
        loop {
            self.needs("=")?;
            out.push((field, self.whole()?));
            if self.takes("]") {
                return Ok(Expr::Record(out));
            }
            self.needs(",")?;
            field = self.field()?;
        }
    }

    /// `Sales Amount` needs no quotes between brackets.
    fn field(&mut self) -> Told<String> {
        let mut out = String::new();
        while let Some(t) = self.peek() {
            let part = match &t.tok {
                Tok::Quoted(n) if out.is_empty() => {
                    let n = n.clone();
                    self.at += 1;
                    return Ok(n);
                }
                Tok::Word(w) => w.clone(),
                Tok::Number(n) => n.to_string(),
                _ => break,
            };
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&part);
            self.at += 1;
        }
        if out.is_empty() {
            return Err("a name is missing".into());
        }
        Ok(out)
    }

    fn after(&mut self, mut e: Expr) -> Told<Expr> {
        loop {
            e = if self.takes("(") {
                Expr::Call(Box::new(e), self.many(")")?)
            } else if self.takes("[") {
                self.bracket(Some(Box::new(e)))?
            } else if self.takes("{") {
                let i = self.whole()?;
                self.needs("}")?;
                Expr::Item(Box::new(e), Box::new(i))
            } else {
                return Ok(e);
            };
        }
    }
}
