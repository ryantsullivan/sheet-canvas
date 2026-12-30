//! Reading a formula into a tree that keeps where in the text each part stands. Formulas are Excel's,
//! in English with comma separators, as the workbook files hold them.

use std::ops::Range;

use sheet_model::address::{MAX_COLS, MAX_ROWS, col_number};
use sheet_model::formula::enclosed_len;
use sheet_model::{CellPos, CellRange, ErrorCode};

use crate::graph::variable;

/// Excel's limit on the length of a formula.
const LONGEST: usize = 8192;
/// How deep brackets and signs may nest. Excel allows 64 levels of functions.
const DEEPEST_NESTING: usize = 128;
/// How many steps may follow from one another, as in `A1+A2+…`. The calculation engine refuses more
/// as well.
const DEEPEST: u16 = 256;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ParseError {
    /// Where in the formula, in bytes.
    pub at: usize,
    pub message: String,
}

/// One part of a formula.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: Kind,
    /// Its place in the formula's text, brackets around it left out.
    pub span: Range<usize>,
    depth: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Number(f64),
    Text(String),
    Bool(bool),
    Error(ErrorCode),
    /// An argument left out, as in `IF(A1,,2)`.
    Missing,
    Area(Area),
    /// A defined name, a table's name or a variable of `LET`.
    Name {
        sheets: Option<Sheets>,
        name: String,
    },
    Table(TableRef),
    /// `{1,2;3,4}`, row by row.
    Array(Vec<Vec<Expr>>),
    Negative(Box<Expr>),
    Positive(Box<Expr>),
    /// `@A1:A9`: the one value on this row or column.
    Single(Box<Expr>),
    Percent(Box<Expr>),
    /// `A1#`: everything the formula in A1 fills.
    Spill(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    /// A function by its name in capitals.
    Call {
        name: String,
        args: Vec<Expr>,
    },
    /// A `LAMBDA` called where it is written.
    Apply {
        function: Box<Expr>,
        args: Vec<Expr>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Range,
    Intersection,
    Union,
    Power,
    Times,
    Divide,
    Plus,
    Minus,
    Join,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Op {
    pub fn text(self) -> &'static str {
        match self {
            Self::Range => ":",
            Self::Intersection => " ",
            Self::Union => ",",
            Self::Power => "^",
            Self::Times => "*",
            Self::Divide => "/",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Join => "&",
            Self::Equal => "=",
            Self::NotEqual => "<>",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
        }
    }

    pub fn is_arithmetic(self) -> bool {
        matches!(self, Self::Power | Self::Times | Self::Divide | Self::Plus | Self::Minus)
    }

    pub fn is_comparison(self) -> bool {
        self.strength() == COMPARISON
    }

    /// How tightly it holds what is beside it.
    fn strength(self) -> u8 {
        match self {
            Self::Range => RANGE,
            Self::Intersection => INTERSECTION,
            Self::Union => 0,
            Self::Power => 5,
            Self::Times | Self::Divide => 4,
            Self::Plus | Self::Minus => 3,
            Self::Join => 2,
            _ => COMPARISON,
        }
    }
}

const COMPARISON: u8 = 1;
const PERCENT: u8 = 6;
/// A sign holds its number before a power does: `-2^2` is 4, as in Excel.
const SIGN: u8 = 7;
const INTERSECTION: u8 = 8;
const RANGE: u8 = 9;

/// The sheet before a `!`, or the first and last of several, as in `Q1:Q4!B2`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sheets {
    pub first: String,
    pub last: Option<String>,
    /// In another workbook, whose file is part of `first`.
    pub external: bool,
}

/// A row or a column of a reference, and whether `$` holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub held: bool,
    pub n: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corner {
    pub row: Part,
    pub col: Part,
}

/// A cell, a range, or whole rows or columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    pub sheets: Option<Sheets>,
    pub start: Corner,
    pub end: Corner,
}

impl Area {
    pub fn is_cell(&self) -> bool {
        self.start == self.end
    }

    /// Whether `$` holds every part of it.
    pub fn is_held(&self) -> bool {
        [self.start, self.end].iter().all(|c| c.row.held && c.col.held)
    }

    /// The cells it stands for in its own formula.
    pub fn range(&self) -> CellRange {
        self.seen_from(CellPos::new(1, 1))
    }

    /// The cells it stands for in a name used in this cell. A name is written as if in A1, and what
    /// `$` does not hold moves along, from the last row or column on to the first, as in Excel.
    pub fn seen_from(&self, at: CellPos) -> CellRange {
        let part = |part: Part, at: u32, last: u32| match part.held {
            true => part.n,
            false => (part.n - 1 + at - 1) % last + 1,
        };
        let corner =
            |c: Corner| CellPos::new(part(c.row, at.row, MAX_ROWS), part(c.col, at.col, MAX_COLS));
        CellRange::new(corner(self.start), corner(self.end))
    }
}

/// `Stations[Bikes]`, `[@Bikes]` or `Stations[[#Totals],[Bikes]:[Rides]]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableRef {
    /// None inside the table itself.
    pub table: Option<String>,
    /// None of them means the data.
    pub rows: Vec<TableRows>,
    /// The first and last column, or none for all.
    pub columns: Option<(String, String)>,
}

impl TableRef {
    /// The data of a table named without brackets.
    pub fn whole(name: &str) -> Self {
        Self { table: Some(name.to_string()), ..Self::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableRows {
    All,
    Data,
    Headers,
    Totals,
    This,
}

impl Expr {
    /// The parts directly inside this one, in order.
    pub fn children(&self) -> Vec<&Expr> {
        match &self.kind {
            Kind::Negative(e)
            | Kind::Positive(e)
            | Kind::Single(e)
            | Kind::Percent(e)
            | Kind::Spill(e) => vec![e],
            Kind::Binary(_, a, b) => vec![a, b],
            Kind::Call { args, .. } => args.iter().collect(),
            Kind::Apply { function, args } => {
                std::iter::once(function.as_ref()).chain(args).collect()
            }
            Kind::Array(rows) => rows.iter().flatten().collect(),
            _ => Vec::new(),
        }
    }

    /// Visits this part and every part inside it, outer ones first.
    pub fn each<'a>(&'a self, visit: &mut impl FnMut(&'a Expr)) {
        visit(self);
        for child in self.children() {
            child.each(visit);
        }
    }

    /// Visits every part as [`each`](Self::each) does, without the variables of a `LET` or a
    /// `LAMBDA`: where they are made, and where they are used as a value or called.
    pub fn each_free<'a>(&'a self, visit: &mut impl FnMut(&'a Expr)) {
        self.free(&[], visit);
    }

    fn free<'a>(&'a self, bound: &[String], visit: &mut impl FnMut(&'a Expr)) {
        let is_bound = |name: &str| bound.contains(&name.to_lowercase());
        let is_variable = match &self.kind {
            Kind::Name { sheets: None, name } | Kind::Call { name, .. } => is_bound(name),
            _ => false,
        };
        if !is_variable {
            visit(self);
        }
        let mut bound = bound.to_vec();
        let Kind::Call { name, args } = &self.kind else {
            self.children().into_iter().for_each(|child| child.free(&bound, visit));
            return;
        };
        match (name.as_str(), args.as_slice()) {
            ("LAMBDA", [parameters @ .., body]) => {
                bound.extend(parameters.iter().filter_map(variable).map(|v| v.to_lowercase()));
                body.free(&bound, visit);
            }
            ("LET", [pairs @ .., result]) => {
                for pair in pairs.chunks(2) {
                    if let [name, value] = pair {
                        value.free(&bound, visit);
                        bound.extend(variable(name).map(|v| v.to_lowercase()));
                    }
                }
                result.free(&bound, visit);
            }
            _ => args.iter().for_each(|arg| arg.free(&bound, visit)),
        }
    }

    /// The formula as it reads from its own cell, so cells filled from one another give the same text
    /// however their references are written out.
    pub fn pattern(&self, at: CellPos) -> String {
        let mut out = String::new();
        self.print(Some(at), &mut out);
        out
    }

    /// The formula with every reference and number left open: what it does, whatever it does it to.
    pub fn shape(&self) -> String {
        let mut out = String::new();
        self.print(None, &mut out);
        out
    }

    fn print(&self, at: Option<CellPos>, out: &mut String) {
        if at.is_none()
            && matches!(
                self.kind,
                Kind::Number(_) | Kind::Area(_) | Kind::Name { .. } | Kind::Table(_)
            )
        {
            out.push('?');
            return;
        }
        let list = |args: &[Expr], out: &mut String| {
            out.push('(');
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                arg.print(at, out);
            }
            out.push(')');
        };
        let sheets = |sheets: &Option<Sheets>, out: &mut String| {
            if let Some(Sheets { first, last, .. }) = sheets {
                out.push_str(&format!("{:?}", (first.to_lowercase(), last)));
            }
        };
        match &self.kind {
            Kind::Number(n) => out.push_str(&n.to_string()),
            Kind::Text(text) => out.push_str(&format!("{text:?}")),
            Kind::Bool(b) => out.push_str(if *b { "TRUE" } else { "FALSE" }),
            Kind::Error(error) => out.push_str(error.as_str()),
            Kind::Missing => {}
            Kind::Area(area) => {
                sheets(&area.sheets, out);
                let at = at.unwrap_or(CellPos::new(1, 1));
                let mut part = |letter: char, part: Part, from: u32| {
                    out.push(letter);
                    match part.held {
                        true => out.push_str(&part.n.to_string()),
                        false => {
                            out.push_str(&format!("[{}]", i64::from(part.n) - i64::from(from)))
                        }
                    }
                };
                let ends = if area.is_cell() { 1 } else { 2 };
                for corner in [area.start, area.end].into_iter().take(ends) {
                    part('R', corner.row, at.row);
                    part('C', corner.col, at.col);
                }
            }
            Kind::Name { sheets: on, name } => {
                sheets(on, out);
                out.push_str(&name.to_lowercase());
            }
            Kind::Table(table) => out.push_str(&format!("{table:?}").to_lowercase()),
            Kind::Array(rows) => {
                out.push('{');
                rows.iter().for_each(|row| list(row, out));
                out.push('}');
            }
            Kind::Negative(e)
            | Kind::Positive(e)
            | Kind::Single(e)
            | Kind::Percent(e)
            | Kind::Spill(e) => {
                out.push_str(match self.kind {
                    Kind::Negative(_) => "neg(",
                    Kind::Positive(_) => "pos(",
                    Kind::Single(_) => "@(",
                    Kind::Percent(_) => "%(",
                    _ => "#(",
                });
                e.print(at, out);
                out.push(')');
            }
            Kind::Binary(op, a, b) => {
                out.push('(');
                a.print(at, out);
                out.push_str(op.text());
                b.print(at, out);
                out.push(')');
            }
            Kind::Call { name, args } => {
                out.push_str(name);
                list(args, out);
            }
            Kind::Apply { function, args } => {
                function.print(at, out);
                list(args, out);
            }
        }
    }
}

/// Reads a formula, with or without its `=`. Places in the result count from the start of `formula`.
pub fn parse(formula: &str) -> Result<Expr, ParseError> {
    let mut parser = Parser { text: formula, pos: 0, nesting: 0 };
    if formula.chars().count() > LONGEST {
        return Err(parser.error("The formula is longer than 8,192 characters."));
    }
    parser.space();
    parser.eat("=");
    parser.space();
    if parser.rest().is_empty() {
        return Err(parser.error("The formula is empty."));
    }
    let expr = parser.expr(0)?;
    parser.space();
    match parser.rest().chars().next() {
        None => Ok(*expr),
        Some(')') => Err(parser.error("The formula closes a bracket it did not open.")),
        Some(c) => {
            Err(parser.error(format!("There is a `{c}` where the formula cannot have one.")))
        }
    }
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    nesting: usize,
}

/// Boxed, so a deep formula takes little of the stack.
type Parsed = Result<Box<Expr>, ParseError>;

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError { at: self.pos, message: message.into() }
    }

    /// Steps over spaces and line breaks, and says whether there were any.
    fn space(&mut self) -> bool {
        let rest = self.rest();
        self.pos += rest.len() - rest.trim_start().len();
        self.rest().len() < rest.len()
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.rest().starts_with(text);
        if found {
            self.pos += text.len();
        }
        found
    }

    /// Runs a try, and goes back to where it began when it finds nothing.
    fn attempt<T>(&mut self, find: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let from = self.pos;
        let found = find(self);
        if found.is_none() {
            self.pos = from;
        }
        found
    }

    fn word(&mut self) -> &'a str {
        let rest = self.rest();
        let len = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
        let mut word = &rest[..len];
        // The dot of a trimmed range, `A1.:.E10`, belongs to its colon.
        if word.ends_with('.') && rest[len..].starts_with(':') {
            word = &word[..len - 1];
        }
        self.pos += word.len();
        word
    }

    fn node(&self, kind: Kind, start: usize) -> Parsed {
        let mut expr = Box::new(Expr { kind, span: start..self.pos, depth: 0 });
        let inside = expr.children().iter().map(|e| e.depth).max().unwrap_or(0);
        expr.depth = inside + 1;
        if expr.depth > DEEPEST {
            return Err(
                self.error("The formula has too many steps in a row. Split it over several cells.")
            );
        }
        Ok(expr)
    }

    /// Reads what stands inside a bracket or after a sign.
    fn nested<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, ParseError>,
    ) -> Result<T, ParseError> {
        self.nesting += 1;
        if self.nesting > DEEPEST_NESTING {
            return Err(self.error("The formula nests too deep."));
        }
        let found = read(self)?;
        self.nesting -= 1;
        Ok(found)
    }

    fn expr(&mut self, least: u8) -> Parsed {
        let start = self.pos;
        let mut left = self.operand()?;
        loop {
            let end = self.pos;
            let spaced = self.space();
            let next = self.rest().chars().next();
            if next == Some('%') && least <= PERCENT {
                self.pos += 1;
                left = self.node(Kind::Percent(left), start)?;
                continue;
            }
            if next == Some('#') && least <= RANGE {
                self.pos += 1;
                left = self.node(Kind::Spill(left), start)?;
                continue;
            }
            let called = matches!(left.kind, Kind::Call { .. } | Kind::Apply { .. });
            if next == Some('(') && !spaced && called {
                let args = self.nested(Self::args)?;
                left = self.node(Kind::Apply { function: left, args }, start)?;
                continue;
            }
            let op = self.operator().or_else(|| {
                let operand = next.is_some_and(|c| is_word(c) || matches!(c, '\'' | '(' | '['));
                (spaced && operand).then_some(Op::Intersection)
            });
            let Some(op) = op.filter(|op| op.strength() >= least) else {
                self.pos = end;
                break;
            };
            self.space();
            let right = self.expr(op.strength() + 1)?;
            left = self.node(combine(op, left, right), start)?;
        }
        Ok(left)
    }

    /// The operator that stands here, stepped over.
    fn operator(&mut self) -> Option<Op> {
        for text in [".:.", ".:", ":.", ":"] {
            if self.eat(text) {
                return Some(Op::Range);
            }
        }
        // The longer ones first.
        [
            Op::NotEqual,
            Op::LessOrEqual,
            Op::GreaterOrEqual,
            Op::Less,
            Op::Greater,
            Op::Equal,
            Op::Power,
            Op::Times,
            Op::Divide,
            Op::Plus,
            Op::Minus,
            Op::Join,
        ]
        .into_iter()
        .find(|op| self.eat(op.text()))
    }

    fn operand(&mut self) -> Parsed {
        let start = self.pos;
        let Some(first) = self.rest().chars().next() else {
            return Err(self.error("The formula ends where a value should follow."));
        };
        match first {
            '-' | '+' | '@' => {
                self.pos += 1;
                self.space();
                let of = self.nested(|p| p.expr(SIGN))?;
                let kind = match first {
                    '-' => Kind::Negative(of),
                    '+' => Kind::Positive(of),
                    _ => Kind::Single(of),
                };
                self.node(kind, start)
            }
            '(' => self.nested(Self::group),
            '{' => self.nested(Self::array),
            c if is_word(c) => self.word_first(),
            c => self.plain(c),
        }
    }

    /// An operand that holds no other.
    fn plain(&mut self, first: char) -> Parsed {
        let start = self.pos;
        match first {
            '"' => {
                let text = self.quoted('"')?;
                self.node(Kind::Text(text), start)
            }
            '#' => {
                let error = ErrorCode::ALL.into_iter().find(|e| self.eat(e.as_str()));
                match error {
                    Some(error) => {
                        // Excel leaves the cell behind when its sheet is deleted: `#REF!A1:B2`.
                        if error == ErrorCode::Ref && self.attempt(|p| p.area(None)).is_some() {
                            self.attempt(|p| p.eat(":").then(|| p.area(None))?);
                        }
                        self.node(Kind::Error(error), start)
                    }
                    None => Err(self.error("There is a `#` where the formula cannot have one.")),
                }
            }
            '\'' | '[' => match self.sheets()? {
                Some(sheets) => self.on_sheet(sheets, start),
                None if first == '[' => self.table(None, start),
                None => Err(self.error("A sheet's name must be followed by `!`.")),
            },
            c => Err(self.error(format!("There is a `{c}` where the formula cannot have one."))),
        }
    }

    fn word_first(&mut self) -> Parsed {
        let start = self.pos;
        if let Some(found) = self.word_alone()? {
            return Ok(found);
        }
        let name = self.word().to_ascii_uppercase();
        self.space();
        let args = self.nested(Self::args)?;
        self.node(Kind::Call { name, args }, start)
    }

    /// A reference, a number, a table, `TRUE` or `FALSE`, or a name. None for a function.
    fn word_alone(&mut self) -> Result<Option<Box<Expr>>, ParseError> {
        let start = self.pos;
        if let Some(sheets) = self.sheets()? {
            return self.on_sheet(sheets, start).map(Some);
        }
        if let Some(area) = self.attempt(|p| p.area(None)) {
            return self.node(Kind::Area(area), start).map(Some);
        }
        if self.rest().starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return self.number().map(Some);
        }
        let word = self.word();
        if word.contains('$') {
            self.pos = start;
            return Err(self.error(format!("`{word}` is not a cell.")));
        }
        if self.rest().trim_start().starts_with('(') {
            self.pos = start;
            return Ok(None);
        }
        if self.rest().starts_with('[') {
            return self.table(Some(word.to_string()), start).map(Some);
        }
        let kind = match word.to_ascii_uppercase().as_str() {
            "TRUE" => Kind::Bool(true),
            "FALSE" => Kind::Bool(false),
            _ => Kind::Name { sheets: None, name: word.to_string() },
        };
        self.node(kind, start).map(Some)
    }

    fn number(&mut self) -> Parsed {
        let start = self.pos;
        let rest = self.rest().as_bytes();
        let digits = |from: usize| rest[from..].iter().take_while(|b| b.is_ascii_digit()).count();
        let mut len = digits(0);
        if rest.get(len) == Some(&b'.') {
            len += 1 + digits(len + 1);
        }
        if matches!(rest.get(len), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(rest.get(len + 1), Some(b'+' | b'-')));
            let power = digits(len + 1 + sign);
            if power > 0 {
                len += 1 + sign + power;
            }
        }
        let number: Option<f64> = self.rest()[..len].parse().ok().filter(|n: &f64| n.is_finite());
        let Some(number) = number.filter(|_| !self.rest()[len..].starts_with(is_word)) else {
            let word = self.attempt(|p| Some(p.word())).unwrap_or_default();
            self.pos = start;
            return Err(self.error(format!("`{word}` is not a number or a name.")));
        };
        self.pos += len;
        self.node(Kind::Number(number), start)
    }

    fn group(&mut self) -> Parsed {
        self.pos += 1;
        self.space();
        let start = self.pos;
        let mut inside = self.expr(0)?;
        self.space();
        while self.eat(",") {
            self.space();
            let next = self.expr(0)?;
            inside = self.node(Kind::Binary(Op::Union, inside, next), start)?;
            self.space();
        }
        self.close()?;
        Ok(inside)
    }

    fn close(&mut self) -> Result<(), ParseError> {
        match self.eat(")") {
            true => Ok(()),
            false if self.rest().is_empty() => Err(self.error("A closing bracket is missing.")),
            false => {
                let c = self.rest().chars().next().unwrap_or_default();
                Err(self.error(format!("There is a `{c}` where the formula cannot have one.")))
            }
        }
    }

    /// The arguments of a function, from its opening bracket to its closing one.
    fn args(&mut self) -> Result<Vec<Expr>, ParseError> {
        self.pos += 1;
        self.space();
        let mut args = Vec::new();
        if self.eat(")") {
            return Ok(args);
        }
        loop {
            self.space();
            args.push(match self.rest().starts_with([',', ')']) {
                true => *self.node(Kind::Missing, self.pos)?,
                false => *self.expr(0)?,
            });
            self.space();
            if !self.eat(",") {
                self.close()?;
                return Ok(args);
            }
        }
    }

    fn array(&mut self) -> Parsed {
        let start = self.pos;
        self.pos += 1;
        let mut rows = vec![Vec::new()];
        loop {
            self.space();
            let item = *self.expr(SIGN)?;
            rows.last_mut().expect("there is always a row").push(item);
            self.space();
            if self.eat(";") {
                rows.push(Vec::new());
            } else if self.eat("}") {
                return self.node(Kind::Array(rows), start);
            } else if !self.eat(",") {
                return Err(self.error("A list in `{ }` can only hold plain values."));
            }
        }
    }

    /// The text of a quoted part, stepped over. A doubled quote inside stands for one.
    fn quoted(&mut self, quote: char) -> Result<String, ParseError> {
        let len = enclosed_len(self.rest()).unwrap_or(0);
        let doubled = format!("{quote}{quote}");
        let inside = self.rest()[..len].strip_prefix(quote).and_then(|t| t.strip_suffix(quote));
        match inside.filter(|text| !text.replace(&doubled, "").contains(quote)) {
            Some(text) => {
                self.pos += len;
                Ok(text.replace(&doubled, &quote.to_string()))
            }
            None => Err(self.error(format!("A closing {quote} is missing."))),
        }
    }

    /// The sheet that stands here with its `!`, if one does.
    fn sheets(&mut self) -> Result<Option<Sheets>, ParseError> {
        let one = |first: &str| Sheets {
            first: first.to_string(),
            last: None,
            external: first.contains('['),
        };
        if self.rest().starts_with('\'') {
            let from = self.pos;
            let name = self.quoted('\'')?;
            if !self.eat("!") {
                self.pos = from;
                return Ok(None);
            }
            // No sheet's own name holds a colon.
            return Ok(Some(match name.split_once(':') {
                Some((first, last)) if !name.contains('[') => {
                    Sheets { last: Some(last.to_string()), ..one(first) }
                }
                _ => one(&name),
            }));
        }
        Ok(self.attempt(|p| {
            let from = p.pos;
            if p.rest().starts_with('[') {
                p.pos += enclosed_len(p.rest())?;
                // A name of the other workbook: `[Budget.xlsx]!Rate`.
                if p.eat("!") {
                    return Some(one(&p.text[from..p.pos - 1]));
                }
            }
            if p.word().is_empty() {
                return None;
            }
            let first = one(&p.text[from..p.pos]);
            if p.eat("!") {
                return Some(first);
            }
            p.space();
            if !p.eat(":") {
                return None;
            }
            p.space();
            let last = p.word();
            (!last.is_empty() && p.eat("!"))
                .then(|| Sheets { last: Some(last.to_string()), ..first })
        }))
    }

    /// What follows a sheet's `!`.
    fn on_sheet(&mut self, sheets: Sheets, start: usize) -> Parsed {
        if self.eat(ErrorCode::Ref.as_str()) {
            return self.node(Kind::Error(ErrorCode::Ref), start);
        }
        if let Some(area) = self.attempt(|p| p.area(Some(&sheets))) {
            return self.node(Kind::Area(area), start);
        }
        let name = self.word().to_string();
        if name.is_empty() || name.contains('$') {
            return Err(self.error("A cell or a name must follow the sheet's name."));
        }
        self.node(Kind::Name { sheets: Some(sheets), name }, start)
    }

    /// The cell, whole columns or whole rows that stand here. A range of cells is put together from
    /// its two ends by the `:` between them. `on` is the sheet before it.
    fn area(&mut self, on: Option<&Sheets>) -> Option<Area> {
        let sheets = on.cloned();
        let word = self.word();
        let next = self.rest();
        if next.starts_with(['(', '['])
            || word.eq_ignore_ascii_case("LOG10") && next.trim_start().starts_with('(')
        {
            return None;
        }
        if let Some(at) = cell(word) {
            return Some(Area { sheets, start: at, end: at });
        }
        let whole = |n| Part { held: true, n };
        let mut second = |read: fn(&str) -> Option<Part>| {
            self.space();
            (self.operator() == Some(Op::Range)).then_some(())?;
            self.space();
            // The sheet can be named again: `Costs!A:Costs!B`.
            if on.is_some() && self.sheets().ok()?.is_some_and(|again| Some(&again) != on) {
                return None;
            }
            let found = read(self.word());
            found.filter(|_| !self.rest().starts_with(['(', '!']))
        };
        let (start, end) = if let Some(first) = col(word) {
            let last = second(col)?;
            (Corner { row: whole(1), col: first }, Corner { row: whole(MAX_ROWS), col: last })
        } else {
            let first = row(word)?;
            let last = second(row)?;
            (Corner { row: first, col: whole(1) }, Corner { row: last, col: whole(MAX_COLS) })
        };
        Some(Area { sheets, start, end })
    }

    /// The bracketed part of a reference to a table.
    fn table(&mut self, table: Option<String>, start: usize) -> Parsed {
        let len = enclosed_len(self.rest()).unwrap_or(0);
        let text = &self.rest()[..len];
        let read = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')).and_then(table_part);
        let Some((rows, columns)) = read else {
            return Err(self.error(format!("`{text}` is not a part of a table.")));
        };
        self.pos += len;
        self.node(Kind::Table(TableRef { table, rows, columns }), start)
    }
}

/// Two operands with an operator between them. Two cells with a `:` are a range.
fn combine(op: Op, left: Box<Expr>, right: Box<Expr>) -> Kind {
    match (op, &left.kind, &right.kind) {
        (Op::Range, Kind::Area(a), Kind::Area(b)) if joins(a, b) => {
            Kind::Area(Area { end: b.start, ..a.clone() })
        }
        _ => Kind::Binary(op, left, right),
    }
}

/// Whether two references are the ends of one range.
fn joins(a: &Area, b: &Area) -> bool {
    a.is_cell() && b.is_cell() && (b.sheets.is_none() || a.sheets == b.sheets)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?' | '$')
}

fn col(text: &str) -> Option<Part> {
    let letters = text.strip_prefix('$').unwrap_or(text);
    let n = col_number(&letters.to_ascii_uppercase())?;
    Some(Part { held: letters.len() < text.len(), n })
}

fn row(text: &str) -> Option<Part> {
    let digits = text.strip_prefix('$').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = digits.parse().ok().filter(|n| (1..=MAX_ROWS).contains(n))?;
    Some(Part { held: digits.len() < text.len(), n })
}

fn cell(word: &str) -> Option<Corner> {
    let digit = word.find(|c: char| c.is_ascii_digit())?;
    let split = if word[..digit].ends_with('$') { digit - 1 } else { digit };
    Some(Corner { col: col(&word[..split])?, row: row(&word[split..])? })
}

type TablePart = (Vec<TableRows>, Option<(String, String)>);

/// What stands inside the brackets after a table's name.
fn table_part(text: &str) -> Option<TablePart> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('@') {
        let columns = match rest.trim() {
            "" => None,
            rest if rest.starts_with('[') => Some(table_columns(rest)?),
            rest => Some((unescape(rest), unescape(rest))),
        };
        return Some((vec![TableRows::This], columns));
    }
    if text.is_empty() {
        return Some((Vec::new(), None));
    }
    if !text.starts_with('[') {
        return Some(match table_rows(text) {
            Some(rows) => (vec![rows], None),
            None => (Vec::new(), Some((unescape(text), unescape(text)))),
        });
    }
    let mut rows = Vec::new();
    let mut rest = text;
    while let Some(item) = rest.get(..enclosed_len(rest).filter(|_| rest.starts_with('['))?) {
        let Some(found) = item.strip_prefix('[')?.strip_suffix(']').and_then(table_rows) else {
            return Some((rows, Some(table_columns(rest)?)));
        };
        rows.push(found);
        rest = rest[item.len()..].trim_start();
        match rest.strip_prefix(',') {
            Some(more) => rest = more.trim_start(),
            None => break,
        }
    }
    rest.is_empty().then_some((rows, None))
}

fn table_rows(text: &str) -> Option<TableRows> {
    [
        ("#All", TableRows::All),
        ("#Data", TableRows::Data),
        ("#Headers", TableRows::Headers),
        ("#Totals", TableRows::Totals),
        ("#This Row", TableRows::This),
    ]
    .into_iter()
    .find(|(name, _)| text.trim().eq_ignore_ascii_case(name))
    .map(|(_, rows)| rows)
}

/// `[Bikes]` or `[Bikes]:[Rides]`.
fn table_columns(text: &str) -> Option<(String, String)> {
    let one = |text: &str| Some(unescape(text.trim().strip_prefix('[')?.strip_suffix(']')?));
    let (first, rest) = text.split_at_checked(enclosed_len(text)?)?;
    let first = one(first)?;
    match rest.trim_start().strip_prefix(':') {
        Some(last) => Some((first, one(last)?)),
        None => rest.trim().is_empty().then(|| (first.clone(), first)),
    }
}

/// A column's name without the `'` before its special characters.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\'' { chars.next() } else { Some(c) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(formula: &str) -> String {
        parse(formula).unwrap_or_else(|e| panic!("{formula}: {e}")).pattern(CellPos::new(1, 1))
    }

    #[test]
    fn operators_bind_as_in_excel() {
        for (formula, same) in [
            ("=1+2*3^4", "=1+(2*(3^4))"),
            ("=-2^2", "=(-2)^2"),
            ("=2^-1", "=2^(-1)"),
            ("=2^3^2", "=(2^3)^2"),
            ("=10-2-3", "=(10-2)-3"),
            ("=1&2+3=\"15\"", "=(1&(2+3))=\"15\""),
            ("=50%*2", "=(50%)*2"),
            ("=-5%", "=(-5)%"),
            ("=-A1:B2", "=-(A1:B2)"),
            ("=1<=2", "=(1)<=(2)"),
            ("= sum( a1 : b2 )", "=SUM(A1:B2)"),
            ("=LOG10 (5)", "=LOG10(5)"),
            ("=A1\n+B1", "=A1+B1"),
        ] {
            assert_eq!(pattern(formula), pattern(same), "{formula}");
        }
        assert_ne!(pattern("=(1-2)-3"), pattern("=1-(2-3)"));
    }

    #[test]
    fn references_of_every_kind() {
        let area = |formula: &str| match parse(formula).unwrap().kind {
            Kind::Area(area) => {
                let sheets = area.sheets.clone().map(|s| (s.first, s.last));
                (sheets, area.range().to_string())
            }
            other => panic!("{formula}: {other:?}"),
        };
        let on = |first: &str| Some((first.to_string(), None));
        assert_eq!(area("=$B$4"), (None, "B4".into()));
        assert_eq!(area("=C5:B2"), (None, "B2:C5".into()));
        assert_eq!(area("=A1.:.E10"), (None, "A1:E10".into()));
        assert_eq!(area("=B:$D"), (None, "B1:D1048576".into()));
        assert_eq!(area("=$2:3"), (None, "A2:XFD3".into()));
        assert_eq!(area("=Inputs!B7"), (on("Inputs"), "B7".into()));
        assert_eq!(area("='It''s 1'!B7:B9"), (on("It's 1"), "B7:B9".into()));
        assert_eq!(area("=Inputs!A1:Inputs!B5"), (on("Inputs"), "A1:B5".into()));
        assert_eq!(area("=Q1!Q1"), (on("Q1"), "Q1".into()));
        assert_eq!(area("=Extra!A:Extra!B"), (on("Extra"), "A1:B1048576".into()));
        let several = Some(("Q1".to_string(), Some("Q4".to_string())));
        assert_eq!(area("=Q1:Q4!B2"), (several.clone(), "B2".into()));
        assert_eq!(area("='Q1:Q4'!B2:B3"), (several, "B2:B3".into()));

        for formula in ["=[Budget.xlsx]Plan!$A$1", "=[Budget.xlsx]Plan:Extra!B2"] {
            let Kind::Area(other) = parse(formula).unwrap().kind else { panic!("{formula}") };
            assert!(other.sheets.unwrap().external, "{formula}");
        }
        let Kind::Name { sheets, .. } = parse("=[1]!Rate").unwrap().kind else { panic!() };
        assert!(sheets.unwrap().external);
        for formula in ["=#REF!A1", "=#REF!$A$1:$B$2", "=#REF!", "=Plan!#REF!"] {
            assert_eq!(parse(formula).unwrap().kind, Kind::Error(ErrorCode::Ref), "{formula}");
        }
        assert!(matches!(parse("=A1:INDEX(B:B,3)").unwrap().kind, Kind::Binary(Op::Range, ..)));
        assert!(matches!(parse("=A1:B2 B1:B9").unwrap().kind, Kind::Binary(Op::Intersection, ..)));
        assert!(matches!(parse("=(A1,B2)").unwrap().kind, Kind::Binary(Op::Union, ..)));
        assert!(matches!(parse("=A1#").unwrap().kind, Kind::Spill(_)));
        assert!(matches!(parse("=Plan!Rate").unwrap().kind, Kind::Name { .. }));
    }

    #[test]
    fn parts_of_tables() {
        use TableRows::*;
        for (formula, table, rows, columns) in [
            ("=T[Bikes]", Some("T"), vec![], Some(("Bikes", "Bikes"))),
            ("=T[]", Some("T"), vec![], None),
            ("=[@Bikes]", None, vec![This], Some(("Bikes", "Bikes"))),
            ("=T[@[Rides per day]:[Cost]]", Some("T"), vec![This], Some(("Rides per day", "Cost"))),
            ("=T[#Totals]", Some("T"), vec![Totals], None),
            (
                "=T[[#Headers],[#Data],[A '[B']]]",
                Some("T"),
                vec![Headers, Data],
                Some(("A [B]", "A [B]")),
            ),
            ("=T[[A]:[B]]", Some("T"), vec![], Some(("A", "B"))),
            ("=T[[#All]]", Some("T"), vec![All], None),
        ] {
            let Kind::Table(found) = parse(formula).unwrap().kind else { panic!("{formula}") };
            let columns = columns.map(|(a, b)| (a.to_string(), b.to_string()));
            let expected = TableRef { table: table.map(str::to_string), rows, columns };
            assert_eq!(found, expected, "{formula}");
        }
    }

    #[test]
    fn values_and_calls() {
        let Kind::Call { name, args } = parse("=if(A1>1.5E3,,\"a \"\"b\"\"\")").unwrap().kind
        else {
            panic!()
        };
        assert_eq!((name.as_str(), args.len()), ("IF", 3));
        assert_eq!(args[1].kind, Kind::Missing);
        assert_eq!(args[2].kind, Kind::Text("a \"b\"".into()));
        assert_eq!(parse("=#N/A").unwrap().kind, Kind::Error(ErrorCode::NotAvailable));
        assert_eq!(parse("=true").unwrap().kind, Kind::Bool(true));
        let Kind::Array(rows) = parse("={1,-2;TRUE,\"x\"}").unwrap().kind else { panic!() };
        assert_eq!((rows.len(), rows[0].len()), (2, 2));
        assert!(matches!(parse("=LAMBDA(x,x+1)(2)").unwrap().kind, Kind::Apply { .. }));
        assert!(matches!(parse("=PI()").unwrap().kind, Kind::Call { .. }));
    }

    #[test]
    fn spans_give_back_the_text() {
        let formula = "=B3 * (RevenuePerRide + 'Unit costs'!$C$2)";
        let expr = parse(formula).unwrap();
        let Kind::Binary(_, left, right) = &expr.kind else { panic!() };
        assert_eq!(&formula[left.span.clone()], "B3");
        let Kind::Binary(_, name, cost) = &right.kind else { panic!() };
        assert_eq!(&formula[name.span.clone()], "RevenuePerRide");
        assert_eq!(&formula[cost.span.clone()], "'Unit costs'!$C$2");
        for (formula, part) in [("=1/((A1+B1)*2)", "(A1+B1)*2"), ("=1/(A1+B1)%", "(A1+B1)%")] {
            let Kind::Binary(_, _, right) = parse(formula).unwrap().kind else { panic!() };
            assert_eq!(&formula[right.span], part);
        }
    }

    #[test]
    fn what_cannot_be_read_says_why() {
        for (formula, why) in [
            ("=", "empty"),
            ("=SUM(A1", "closing bracket is missing"),
            ("=A1)", "did not open"),
            ("=1+", "ends where"),
            ("=\"abc\"\"", "closing \""),
            ("='Plan'B2", "followed by `!`"),
            ("=1abc", "`1abc` is not a number"),
            ("=A1,B1", "a `,` where"),
            ("=$foo", "`$foo` is not a cell"),
            ("={A1:B2", "plain values"),
        ] {
            let error = parse(formula).expect_err(formula);
            assert!(error.message.contains(why), "{formula}: {error}");
        }
        let deep = format!("={}1{}", "(".repeat(500), ")".repeat(500));
        assert!(parse(&deep).unwrap_err().message.contains("nests"));
        assert!(parse(&format!("={}1", "-".repeat(5000))).unwrap_err().message.contains("nests"));
        assert!(parse(&format!("=1{}", "+1".repeat(400))).unwrap_err().message.contains("steps"));
        assert!(parse(&format!("=1{}", "+1".repeat(5000))).unwrap_err().message.contains("longer"));
    }

    #[test]
    fn formulas_nest_as_deep_as_in_excel() {
        let nested = format!("={}1{}", "2&(1+IF(A1,".repeat(63), "))".repeat(63));
        assert!(parse(&nested).is_ok());
    }

    #[test]
    fn a_filled_formula_keeps_its_pattern() {
        let at = |formula: &str, a1: &str| parse(formula).unwrap().pattern(a1.parse().unwrap());
        assert_eq!(at("=B3*$A$1", "B4"), at("=c3 * $A$1", "C4"));
        assert_ne!(at("=B3*$A$1", "B4"), at("=B3*$A$1", "C4"));
        let shape = |formula: &str| parse(formula).unwrap().shape();
        assert_eq!(shape("=B3*Rate"), shape("=C3*2.4"));
        assert_ne!(shape("=B3*Rate"), shape("=B3+Rate"));
    }

    #[test]
    fn free_names_leave_out_variables() {
        let free = |formula: &str| {
            let mut out = Vec::new();
            parse(formula).unwrap().each_free(&mut |part| {
                if let Kind::Name { name, .. } = &part.kind {
                    out.push(name.clone());
                }
            });
            out
        };
        assert_eq!(free("=LET(tax,Rate,TAX*2)+Tax"), ["Rate", "Tax"]);
        assert_eq!(free("=LET(a,b,b,a,b)"), ["b"]);
        assert_eq!(free("=LAMBDA(x,[y],x+y+z)(x)"), ["z", "x"]);
    }
}
