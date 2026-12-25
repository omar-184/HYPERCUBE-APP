//! FILTERXML: picks values out of XML with an XPath 1.0 expression.
//!
//! As in Excel, the expression has to name nodes; one that gives a number,
//! a text or a yes or no is `#VALUE!`, and so is one that finds nothing.
//! Prefixes are those the XML itself declares. Nothing outside the text is
//! read: a document type, and with it any outside entity, is refused.

use std::cmp::Ordering;
use std::collections::HashSet;

use gridcraft_core::{CellError, Value};
use roxmltree::{Document, Node};

use crate::util::{R, array_val, text};
use crate::{Arg, Ctx};

/// How deep an expression may nest.
const MAX_DEPTH: usize = 60;
/// How many operators it may have. Each is worked out one call deeper.
const MAX_OPERATORS: usize = 400;
/// How many nodes one expression may look at.
const MAX_WORK: usize = 15_000_000;

pub(crate) fn filterxml(a: &[Arg], _c: &mut dyn Ctx) -> R<Value> {
    let (xml, path) = (text(a, 0)?, text(a, 1)?);
    let found = select(&xml, &path).ok_or(CellError::Value)?;
    let mut values: Vec<Value> = found.into_iter().map(to_value).collect();
    match values.len() {
        0 => Err(CellError::Value),
        1 => Ok(values.remove(0)),
        n => array_val(n, 1, values),
    }
}

/// A number where the whole text is one, as Excel does; so "007" becomes 7.
fn to_value(s: String) -> Value {
    let t = s.trim();
    let plain = t.bytes().any(|b| b.is_ascii_digit())
        && t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'));
    match t.parse::<f64>() {
        Ok(n) if plain && n.is_finite() => Value::Number(n),
        _ => Value::Text(s.into()),
    }
}

/// The texts of the nodes an expression names, in the order of the XML.
fn select(xml: &str, path: &str) -> Option<Vec<String>> {
    let doc = Document::parse(xml.trim()).ok()?;
    let mut p = Parser { s: path.chars().collect(), at: 0, depth: 0, operators: 0 };
    let expr = p.expr()?;
    p.space();
    if p.at != p.s.len() {
        return None;
    }
    let mut run = Run { doc: &doc, work: 0 };
    let here = Here { node: Item::Node(doc.root()), at: 1, of: 1 };
    match run.eval(&expr, here)? {
        Got::Nodes(n) => Some(n.into_iter().map(string_of).collect()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// The expression

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Union,
}

#[derive(Debug)]
enum Expr {
    Two(Op, Box<Expr>, Box<Expr>),
    Minus(Box<Expr>),
    Num(f64),
    Text(String),
    Call(String, Vec<Expr>),
    /// An expression with conditions after it: `(//a)[1]`.
    Kept(Box<Expr>, Vec<Expr>),
    /// Steps from where we are, from the top, or from an expression.
    Path(From, Vec<Step>),
}

#[derive(Debug)]
enum From {
    Here,
    Top,
    Expr(Box<Expr>),
}

#[derive(Debug)]
struct Step {
    axis: Axis,
    test: Test,
    keep: Vec<Expr>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Axis {
    Child,
    Descendant,
    DescendantOrSelf,
    Parent,
    Ancestor,
    AncestorOrSelf,
    Following,
    FollowingSibling,
    Preceding,
    PrecedingSibling,
    Attribute,
    Itself,
}

impl Axis {
    fn named(name: &str) -> Option<Axis> {
        Some(match name {
            "child" => Axis::Child,
            "descendant" => Axis::Descendant,
            "descendant-or-self" => Axis::DescendantOrSelf,
            "parent" => Axis::Parent,
            "ancestor" => Axis::Ancestor,
            "ancestor-or-self" => Axis::AncestorOrSelf,
            "following" => Axis::Following,
            "following-sibling" => Axis::FollowingSibling,
            "preceding" => Axis::Preceding,
            "preceding-sibling" => Axis::PrecedingSibling,
            "attribute" => Axis::Attribute,
            "self" => Axis::Itself,
            _ => return None,
        })
    }
}

#[derive(Debug)]
enum Test {
    /// Any element, or any attribute on the attribute axis.
    Any,
    /// Every name of one prefix: `x:*`.
    Prefix(String),
    Name(Option<String>, String),
    Node,
    Text,
    Comment,
    Instruction(Option<String>),
}

struct Parser {
    s: Vec<char>,
    at: usize,
    depth: usize,
    operators: usize,
}

fn starts_name(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn in_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '\u{b7}') || unicode_mark(c)
}

/// Marks over letters, which names may hold after their first letter: the
/// short vowels of Arabic among them.
fn unicode_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}')
}

/// Operators from the loosest to the tightest. Where one begins another,
/// the longer stands first.
const LEVELS: [&[(&str, Op)]; 7] = [
    &[("or", Op::Or)],
    &[("and", Op::And)],
    &[("=", Op::Eq), ("!=", Op::Ne)],
    &[("<=", Op::Le), ("<", Op::Lt), (">=", Op::Ge), (">", Op::Gt)],
    &[("+", Op::Add), ("-", Op::Sub)],
    &[("*", Op::Mul), ("div", Op::Div), ("mod", Op::Mod)],
    &[("|", Op::Union)],
];

impl Parser {
    fn space(&mut self) {
        while self.s.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    fn sees(&self, what: &str) -> bool {
        what.chars().enumerate().all(|(i, c)| self.s.get(self.at + i) == Some(&c))
    }

    /// Reads `what` if it is next.
    fn take(&mut self, what: &str) -> bool {
        self.space();
        let is = self.sees(what);
        if is {
            self.at += what.chars().count();
        }
        is
    }

    fn need(&mut self, what: &str) -> Option<()> {
        self.take(what).then_some(())
    }

    /// Reads an operator. One written in letters must end there: `order`
    /// does not hold an `or`.
    fn operator(&mut self, level: usize) -> Option<Op> {
        self.space();
        let (word, op) = LEVELS.get(level)?.iter().find(|(w, _)| self.sees(w))?;
        let end = self.at + word.len();
        if word.starts_with(starts_name) && self.s.get(end).is_some_and(|c| in_name(*c)) {
            return None;
        }
        self.at = end;
        Some(*op)
    }

    fn expr(&mut self) -> Option<Expr> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let e = self.level(0);
        self.depth -= 1;
        e
    }

    fn level(&mut self, level: usize) -> Option<Expr> {
        // A minus binds tighter than * and looser than |.
        if level + 1 == LEVELS.len() {
            let mut minus = false;
            while self.take("-") {
                minus = !minus;
            }
            let e = self.chain(level)?;
            return Some(if minus { Expr::Minus(Box::new(e)) } else { e });
        }
        self.chain(level)
    }

    fn chain(&mut self, level: usize) -> Option<Expr> {
        let next = |p: &mut Parser| if level + 1 == LEVELS.len() { p.path() } else { p.level(level + 1) };
        let mut left = next(self)?;
        while let Some(op) = self.operator(level) {
            self.operators += 1;
            if self.operators > MAX_OPERATORS {
                return None;
            }
            let right = next(self)?;
            left = Expr::Two(op, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn name(&mut self) -> Option<String> {
        let from = self.at;
        if !self.s.get(from).is_some_and(|c| starts_name(*c)) {
            return None;
        }
        while self.s.get(self.at).is_some_and(|c| in_name(*c)) {
            self.at += 1;
        }
        self.s.get(from..self.at).map(|c| c.iter().collect())
    }

    /// Whether a call of a function is next, and not a kind of node.
    fn sees_call(&mut self) -> bool {
        let from = self.at;
        let name = self.name();
        self.space();
        let call = self.sees("(");
        self.at = from;
        call && name.is_some_and(|n| !matches!(n.as_str(), "node" | "text" | "comment" | "processing-instruction"))
    }

    fn path(&mut self) -> Option<Expr> {
        self.space();
        let c = *self.s.get(self.at)?;
        let own = matches!(c, '(' | '"' | '\'')
            || c.is_ascii_digit()
            || (c == '.' && self.s.get(self.at + 1).is_some_and(char::is_ascii_digit))
            || self.sees_call();
        if own {
            let mut e = self.primary()?;
            let keep = self.conditions()?;
            if !keep.is_empty() {
                e = Expr::Kept(Box::new(e), keep);
            }
            if !self.take("/") {
                return Some(e);
            }
            let steps = self.steps()?;
            return Some(Expr::Path(From::Expr(Box::new(e)), steps));
        }
        if !self.take("/") {
            return Some(Expr::Path(From::Here, self.steps()?));
        }
        self.space();
        // "/" alone is the whole document.
        let more = self.s.get(self.at).is_some_and(|c| starts_name(*c) || matches!(c, '/' | '.' | '@' | '*'));
        Some(Expr::Path(From::Top, if more { self.steps()? } else { vec![] }))
    }

    /// The steps after a first "/", or from the start of a path.
    fn steps(&mut self) -> Option<Vec<Step>> {
        let every = || Step { axis: Axis::DescendantOrSelf, test: Test::Node, keep: vec![] };
        let mut steps = vec![];
        if self.take("/") {
            steps.push(every());
        }
        loop {
            steps.push(self.step()?);
            if !self.take("/") {
                return Some(steps);
            }
            if self.take("/") {
                steps.push(every());
            }
        }
    }

    fn step(&mut self) -> Option<Step> {
        if self.take("..") {
            return Some(Step { axis: Axis::Parent, test: Test::Node, keep: vec![] });
        }
        if self.take(".") {
            return Some(Step { axis: Axis::Itself, test: Test::Node, keep: vec![] });
        }
        let mut axis = Axis::Child;
        if self.take("@") {
            axis = Axis::Attribute;
        } else {
            let from = self.at;
            if let Some(name) = self.name()
                && self.take("::")
            {
                axis = Axis::named(&name)?;
            } else {
                self.at = from;
            }
        }
        self.space();
        let test = self.test()?;
        Some(Step { axis, test, keep: self.conditions()? })
    }

    fn test(&mut self) -> Option<Test> {
        if self.take("*") {
            return Some(Test::Any);
        }
        let name = self.name()?;
        if self.sees(":") && !self.sees("::") {
            self.at += 1;
            if self.sees("*") {
                self.at += 1;
                return Some(Test::Prefix(name));
            }
            return Some(Test::Name(Some(name), self.name()?));
        }
        if !matches!(name.as_str(), "node" | "text" | "comment" | "processing-instruction") || !self.take("(") {
            return Some(Test::Name(None, name));
        }
        let test = match name.as_str() {
            "node" => Test::Node,
            "text" => Test::Text,
            "comment" => Test::Comment,
            _ => {
                self.space();
                Test::Instruction(self.quoted())
            }
        };
        self.need(")")?;
        Some(test)
    }

    fn conditions(&mut self) -> Option<Vec<Expr>> {
        let mut all = vec![];
        while self.take("[") {
            all.push(self.expr()?);
            self.need("]")?;
        }
        Some(all)
    }

    fn quoted(&mut self) -> Option<String> {
        let q = *self.s.get(self.at).filter(|c| matches!(c, '"' | '\''))?;
        let from = self.at + 1;
        let long = self.s.get(from..)?.iter().position(|c| *c == q)?;
        self.at = from + long + 1;
        self.s.get(from..from + long).map(|c| c.iter().collect())
    }

    fn primary(&mut self) -> Option<Expr> {
        if self.take("(") {
            let e = self.expr()?;
            self.need(")")?;
            return Some(e);
        }
        if let Some(t) = self.quoted() {
            return Some(Expr::Text(t));
        }
        let from = self.at;
        while self.s.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
            self.at += 1;
        }
        if self.at > from {
            let t: String = self.s.get(from..self.at)?.iter().collect();
            return t.parse().ok().map(Expr::Num);
        }
        let name = self.name()?;
        self.need("(")?;
        let mut args = vec![];
        if !self.take(")") {
            loop {
                args.push(self.expr()?);
                if self.take(")") {
                    break;
                }
                self.need(",")?;
            }
        }
        Some(Expr::Call(name, args))
    }
}

// ---------------------------------------------------------------------------------------------
// Working it out

/// A node, or an attribute, which the XML reader does not count as a node.
#[derive(Clone, Copy)]
enum Item<'a> {
    Node(Node<'a, 'a>),
    Attr(Node<'a, 'a>, usize),
}

impl<'a> Item<'a> {
    /// Its place in the XML: an element, its attributes, what is in it.
    fn place(self) -> (usize, usize) {
        match self {
            Item::Node(n) => (n.id().get_usize(), 0),
            Item::Attr(n, i) => (n.id().get_usize(), i + 1),
        }
    }

    /// The namespace and the name.
    fn name(self) -> (Option<&'a str>, &'a str) {
        match self {
            Item::Node(n) if n.is_element() => (n.tag_name().namespace(), n.tag_name().name()),
            Item::Node(n) => (None, n.pi().map_or("", |p| p.target)),
            Item::Attr(n, i) => n.attributes().nth(i).map_or((None, ""), |a| (a.namespace(), a.name())),
        }
    }
}

/// Words in it; empty lines between tags are layout, which Excel leaves out.
fn has_words(n: Node) -> bool {
    n.is_text() && n.text().is_some_and(|t| !t.trim().is_empty())
}

fn string_of(i: Item) -> String {
    match i {
        Item::Attr(n, i) => n.attributes().nth(i).map(|a| a.value().to_string()).unwrap_or_default(),
        Item::Node(n) if n.is_element() || n.is_root() => {
            n.descendants().filter(|d| has_words(*d)).filter_map(|d| d.text()).collect()
        }
        Item::Node(n) => match n.pi() {
            Some(p) => p.value.unwrap_or_default().to_string(),
            None => n.text().unwrap_or_default().to_string(),
        },
    }
}

fn number_of(s: &str) -> f64 {
    let t = s.trim();
    let digits = t.strip_prefix('-').unwrap_or(t);
    if digits.bytes().any(|b| b.is_ascii_digit()) && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        t.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

fn spelled(n: f64) -> String {
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if n == 0.0 { "0".into() } else { n.to_string() }
}

enum Got<'a> {
    Nodes(Vec<Item<'a>>),
    Num(f64),
    Text(String),
    Bool(bool),
}

impl Got<'_> {
    fn text(self) -> String {
        match self {
            Got::Nodes(n) => n.first().map(|n| string_of(*n)).unwrap_or_default(),
            Got::Num(n) => spelled(n),
            Got::Text(t) => t,
            Got::Bool(b) => b.to_string(),
        }
    }

    fn num(self) -> f64 {
        match self {
            Got::Num(n) => n,
            Got::Bool(b) => f64::from(b),
            other => number_of(&other.text()),
        }
    }

    fn yes(&self) -> bool {
        match self {
            Got::Nodes(n) => !n.is_empty(),
            Got::Num(n) => *n != 0.0 && !n.is_nan(),
            Got::Text(t) => !t.is_empty(),
            Got::Bool(b) => *b,
        }
    }
}

/// Where an expression is worked out: the node, and its place among those
/// the step found.
#[derive(Clone, Copy)]
struct Here<'a> {
    node: Item<'a>,
    at: usize,
    of: usize,
}

struct Run<'a> {
    doc: &'a Document<'a>,
    work: usize,
}

impl<'a> Run<'a> {
    fn spend(&mut self, n: usize) -> Option<()> {
        self.work += n;
        (self.work <= MAX_WORK).then_some(())
    }

    fn eval(&mut self, e: &Expr, here: Here<'a>) -> Option<Got<'a>> {
        self.spend(1)?;
        Some(match e {
            Expr::Num(n) => Got::Num(*n),
            Expr::Text(t) => Got::Text(t.clone()),
            Expr::Minus(e) => Got::Num(-self.eval(e, here)?.num()),
            Expr::Two(op, a, b) => self.two(*op, a, b, here)?,
            Expr::Call(name, args) => self.call(name, args, here)?,
            Expr::Kept(e, keep) => {
                let Got::Nodes(n) = self.eval(e, here)? else { return None };
                Got::Nodes(self.kept(n, keep)?)
            }
            Expr::Path(from, steps) => {
                let mut nodes = match from {
                    From::Here => vec![here.node],
                    From::Top => vec![Item::Node(self.doc.root())],
                    From::Expr(e) => match self.eval(e, here)? {
                        Got::Nodes(n) => n,
                        _ => return None,
                    },
                };
                for s in steps {
                    nodes = self.walk(nodes, s)?;
                }
                Got::Nodes(nodes)
            }
        })
    }

    fn walk(&mut self, from: Vec<Item<'a>>, step: &Step) -> Option<Vec<Item<'a>>> {
        let mut seen = HashSet::new();
        let mut all = vec![];
        for n in from {
            let found = self.along(n, step)?;
            for f in self.kept(found, &step.keep)? {
                if seen.insert(f.place()) {
                    all.push(f);
                }
            }
        }
        all.sort_by_key(|n| n.place());
        Some(all)
    }

    /// What a step reaches from one node, the nearest first.
    fn along(&mut self, item: Item<'a>, step: &Step) -> Option<Vec<Item<'a>>> {
        let axis = step.axis;
        let nodes: Vec<Node<'a, 'a>> = match (item, axis) {
            (Item::Node(n), Axis::Attribute) => {
                let all = (0..n.attributes().len()).map(|i| Item::Attr(n, i));
                return self.passing(all.collect(), step);
            }
            (Item::Attr(..), Axis::Itself | Axis::DescendantOrSelf) => return self.passing(vec![item], step),
            (Item::Attr(..), Axis::Attribute | Axis::Child | Axis::Descendant) => vec![],
            (Item::Attr(..), Axis::FollowingSibling | Axis::PrecedingSibling) => vec![],
            (Item::Attr(n, _), Axis::Parent) => vec![n],
            (Item::Attr(n, _), Axis::Ancestor) => n.ancestors().collect(),
            (Item::Attr(n, _), Axis::AncestorOrSelf) => {
                let all = std::iter::once(item).chain(n.ancestors().map(Item::Node));
                return self.passing(all.collect(), step);
            }
            (Item::Attr(n, _), Axis::Following) => n.descendants().skip(1).chain(after(n)).collect(),
            (Item::Node(n), Axis::Following) => after(n).collect(),
            (Item::Node(n) | Item::Attr(n, _), Axis::Preceding) => {
                let above: HashSet<_> = n.ancestors().map(|a| a.id()).collect();
                let before = self.doc.descendants().take_while(|d| d.id() != n.id());
                let mut all: Vec<_> = before.filter(|d| !above.contains(&d.id())).collect();
                all.reverse();
                all
            }
            (Item::Node(n), Axis::Child) => n.children().collect(),
            (Item::Node(n), Axis::Descendant) => n.descendants().skip(1).collect(),
            (Item::Node(n), Axis::DescendantOrSelf) => n.descendants().collect(),
            (Item::Node(n), Axis::Parent) => n.parent().into_iter().collect(),
            (Item::Node(n), Axis::Ancestor) => n.ancestors().skip(1).collect(),
            (Item::Node(n), Axis::AncestorOrSelf) => n.ancestors().collect(),
            (Item::Node(n), Axis::FollowingSibling) => n.next_siblings().skip(1).collect(),
            (Item::Node(n), Axis::PrecedingSibling) => n.prev_siblings().skip(1).collect(),
            (Item::Node(n), Axis::Itself) => vec![n],
        };
        self.passing(nodes.into_iter().map(Item::Node).collect(), step)
    }

    fn passing(&mut self, mut all: Vec<Item<'a>>, step: &Step) -> Option<Vec<Item<'a>>> {
        self.spend(all.len() + 1)?;
        // A prefix the XML does not declare is a mistake, not a miss.
        let space = match &step.test {
            Test::Prefix(p) | Test::Name(Some(p), _) => Some(self.space_of(p)?),
            _ => None,
        };
        let attrs = step.axis == Axis::Attribute;
        all.retain(|i| {
            let named = match i {
                Item::Attr(..) => attrs,
                Item::Node(n) => n.is_element(),
            };
            match (&step.test, i) {
                (Test::Any, _) => named,
                (Test::Prefix(_), _) => named && i.name().0 == space,
                (Test::Name(_, name), _) => named && i.name() == (space, name.as_str()),
                (Test::Node, Item::Node(n)) => !n.is_text() || has_words(*n),
                (Test::Node, Item::Attr(..)) => true,
                (_, Item::Attr(..)) => false,
                (Test::Text, Item::Node(n)) => has_words(*n),
                (Test::Comment, Item::Node(n)) => n.is_comment(),
                (Test::Instruction(want), Item::Node(n)) => {
                    n.pi().is_some_and(|p| want.as_ref().is_none_or(|w| w == p.target))
                }
            }
        });
        Some(all)
    }

    /// What a prefix stands for, where the XML first declares it.
    fn space_of(&mut self, prefix: &str) -> Option<&'a str> {
        if prefix == "xml" {
            return Some("http://www.w3.org/XML/1998/namespace");
        }
        for n in self.doc.descendants().filter(Node::is_element) {
            self.spend(1)?;
            if let Some(uri) = n.lookup_namespace_uri(Some(prefix)) {
                return Some(uri);
            }
        }
        None
    }

    fn kept(&mut self, mut nodes: Vec<Item<'a>>, keep: &[Expr]) -> Option<Vec<Item<'a>>> {
        for e in keep {
            let of = nodes.len();
            let mut left = vec![];
            for (i, node) in nodes.into_iter().enumerate() {
                let yes = match self.eval(e, Here { node, at: i + 1, of })? {
                    Got::Num(n) => n == (i + 1) as f64,
                    other => other.yes(),
                };
                if yes {
                    left.push(node);
                }
            }
            nodes = left;
        }
        Some(nodes)
    }

    fn two(&mut self, op: Op, a: &Expr, b: &Expr, here: Here<'a>) -> Option<Got<'a>> {
        let left = self.eval(a, here)?;
        match op {
            Op::Or if left.yes() => return Some(Got::Bool(true)),
            Op::And if !left.yes() => return Some(Got::Bool(false)),
            _ => {}
        }
        let right = self.eval(b, here)?;
        Some(match op {
            Op::Or | Op::And => Got::Bool(right.yes()),
            Op::Add => Got::Num(left.num() + right.num()),
            Op::Sub => Got::Num(left.num() - right.num()),
            Op::Mul => Got::Num(left.num() * right.num()),
            Op::Div => Got::Num(left.num() / right.num()),
            Op::Mod => Got::Num(left.num() % right.num()),
            Op::Union => {
                let (Got::Nodes(mut n), Got::Nodes(more)) = (left, right) else { return None };
                n.extend(more);
                n.sort_by_key(|n| n.place());
                n.dedup_by_key(|n| n.place());
                Got::Nodes(n)
            }
            _ => Got::Bool(self.compare(op, left, right)?),
        })
    }

    /// Compares; of several nodes it is enough that one fits.
    fn compare(&mut self, op: Op, a: Got<'a>, b: Got<'a>) -> Option<bool> {
        let equal = matches!(op, Op::Eq | Op::Ne);
        Some(match (a, b) {
            (Got::Nodes(a), Got::Nodes(b)) => {
                self.spend(a.len().saturating_mul(b.len()))?;
                let b: Vec<String> = b.into_iter().map(string_of).collect();
                a.into_iter().map(string_of).any(|x| {
                    b.iter().any(|y| if equal { (x == *y) == (op == Op::Eq) } else { holds(op, number_of(&x), number_of(y)) })
                })
            }
            (a @ Got::Nodes(_), Got::Bool(b)) => holds(op, f64::from(a.yes()), f64::from(b)),
            (Got::Bool(a), b @ Got::Nodes(_)) => holds(op, f64::from(a), f64::from(b.yes())),
            (Got::Nodes(a), Got::Text(t)) if equal => a.into_iter().any(|x| (string_of(x) == t) == (op == Op::Eq)),
            (Got::Text(t), Got::Nodes(b)) if equal => b.into_iter().any(|x| (string_of(x) == t) == (op == Op::Eq)),
            (Got::Nodes(a), b) => {
                let b = b.num();
                a.into_iter().any(|x| holds(op, number_of(&string_of(x)), b))
            }
            (a, Got::Nodes(b)) => {
                let a = a.num();
                b.into_iter().any(|x| holds(op, a, number_of(&string_of(x))))
            }
            (a, b) if equal && (matches!(a, Got::Bool(_)) || matches!(b, Got::Bool(_))) => {
                (a.yes() == b.yes()) == (op == Op::Eq)
            }
            (Got::Text(a), Got::Text(b)) if equal => (a == b) == (op == Op::Eq),
            (a, b) => holds(op, a.num(), b.num()),
        })
    }

    fn call(&mut self, name: &str, args: &[Expr], here: Here<'a>) -> Option<Got<'a>> {
        let mut given = vec![];
        for a in args {
            given.push(self.eval(a, here)?);
        }
        let count = given.len();
        let mut given = given.into_iter();
        // These take the node itself where nothing is given.
        let own = matches!(name, "string" | "number" | "string-length" | "normalize-space" | "name" | "local-name" | "namespace-uri");
        let first = given.next().or_else(|| own.then(|| Got::Nodes(vec![here.node])));
        Some(match (name, count) {
            ("position", 0) => Got::Num(here.at as f64),
            ("last", 0) => Got::Num(here.of as f64),
            ("true", 0) => Got::Bool(true),
            ("false", 0) => Got::Bool(false),
            ("count", 1) => match first? {
                Got::Nodes(n) => Got::Num(n.len() as f64),
                _ => return None,
            },
            ("sum", 1) => match first? {
                Got::Nodes(n) => Got::Num(n.into_iter().map(|n| number_of(&string_of(n))).sum()),
                _ => return None,
            },
            ("name" | "local-name" | "namespace-uri", 0 | 1) => {
                let Got::Nodes(n) = first? else { return None };
                let Some(n) = n.first() else { return Some(Got::Text(String::new())) };
                let (space, local) = n.name();
                let prefix = || match n {
                    Item::Node(e) | Item::Attr(e, _) => space.and_then(|s| e.lookup_prefix(s)).filter(|p| !p.is_empty()),
                };
                Got::Text(match name {
                    "local-name" => local.to_string(),
                    "namespace-uri" => space.unwrap_or_default().to_string(),
                    _ => prefix().map_or(local.to_string(), |p| format!("{p}:{local}")),
                })
            }
            ("string", 0 | 1) => Got::Text(first?.text()),
            ("number", 0 | 1) => Got::Num(first?.num()),
            ("boolean", 1) => Got::Bool(first?.yes()),
            ("not", 1) => Got::Bool(!first?.yes()),
            ("floor", 1) => Got::Num(first?.num().floor()),
            ("ceiling", 1) => Got::Num(first?.num().ceil()),
            ("round", 1) => Got::Num((first?.num() + 0.5).floor()),
            ("string-length", 0 | 1) => Got::Num(first?.text().chars().count() as f64),
            ("normalize-space", 0 | 1) => {
                Got::Text(first?.text().split_whitespace().collect::<Vec<_>>().join(" "))
            }
            ("concat", 2..) => {
                let mut t = first?.text();
                given.for_each(|g| t.push_str(&g.text()));
                Got::Text(t)
            }
            ("starts-with", 2) => Got::Bool(first?.text().starts_with(&given.next()?.text())),
            ("contains", 2) => Got::Bool(first?.text().contains(&given.next()?.text())),
            ("substring-before", 2) => {
                let t = first?.text();
                Got::Text(t.split_once(&given.next()?.text()).map_or(String::new(), |(a, _)| a.into()))
            }
            ("substring-after", 2) => {
                let t = first?.text();
                Got::Text(t.split_once(&given.next()?.text()).map_or(String::new(), |(_, b)| b.into()))
            }
            ("substring", 2 | 3) => {
                let t = first?.text();
                let round = |n: f64| (n + 0.5).floor();
                let from = round(given.next()?.num());
                let to = given.next().map_or(f64::INFINITY, |n| from + round(n.num()));
                let inside = |i: usize| (i + 1) as f64 >= from && ((i + 1) as f64) < to;
                Got::Text(t.chars().enumerate().filter(|(i, _)| inside(*i)).map(|(_, c)| c).collect())
            }
            ("translate", 3) => {
                let t = first?.text();
                let from: Vec<char> = given.next()?.text().chars().collect();
                let to: Vec<char> = given.next()?.text().chars().collect();
                Got::Text(
                    t.chars()
                        .filter_map(|c| match from.iter().position(|f| *f == c) {
                            Some(i) => to.get(i).copied(),
                            None => Some(c),
                        })
                        .collect(),
                )
            }
            _ => return None,
        })
    }
}

/// Everything that begins after a node ends.
fn after<'a>(n: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    n.ancestors().flat_map(|a| a.next_siblings().skip(1)).flat_map(|s| s.descendants())
}

fn holds(op: Op, a: f64, b: f64) -> bool {
    match (op, a.partial_cmp(&b)) {
        (Op::Ne, o) => o != Some(Ordering::Equal),
        (Op::Eq, o) => o == Some(Ordering::Equal),
        (Op::Lt | Op::Le, Some(Ordering::Less)) | (Op::Gt | Op::Ge, Some(Ordering::Greater)) => true,
        (Op::Le | Op::Ge, Some(Ordering::Equal)) => true,
        _ => false,
    }
}
