//! Excel's number formats: from a value and a code such as `$#,##0;($#,##0)` to the text a cell
//! shows. The grid, Claude's tools and pictures all use it, so a value reads the same everywhere.
//!
//! Rounding works on 15 significant digits, half away from zero, as Excel's does.

use crate::date::calendar;
use crate::style::Rgb;
use crate::{CellValue, ErrorCode};

/// What a cell shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    /// The colour the format asks for, such as `[Red]`.
    pub color: Option<Rgb>,
}

/// A number format, read once and used for many cells.
#[derive(Clone, Debug, PartialEq)]
pub struct NumberFormat {
    sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq)]
struct Section {
    color: Option<Rgb>,
    condition: Option<(Compare, f64)>,
    parts: Vec<Part>,
    kind: Kind,
}

/// What a number format puts on each number: `$1,200k` has a `$` before, a `k` after and shows
/// thousands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unit {
    pub before: String,
    pub after: String,
    /// How many places the point moves for the number shown: 2 for a percentage, -3 for thousands.
    pub places: i32,
    pub decimals: usize,
    /// Whether zero shows as something of its own, such as a dash.
    pub own_zero: bool,
}

impl Section {
    /// What this section puts on a number, and whether it marks the number as below zero.
    fn unit(&self) -> Option<(Unit, bool)> {
        if self.condition.is_some() {
            return None;
        }
        if self.kind == Kind::General {
            return (self.parts == [Part::General]).then(<(Unit, bool)>::default);
        }
        if self.kind != Kind::Number {
            return None;
        }
        let digit = |part: &Part| matches!(part, Part::Digit(_));
        let first = self.parts.iter().position(digit)?;
        let last = self.parts.iter().rposition(digit)?;
        // A comma after the last digit on either side of the point divides by a thousand.
        let point = self.parts.iter().position(|part| *part == Part::Point);
        let point = point.unwrap_or(self.parts.len());
        let whole = self.parts[..point].iter().rposition(digit).unwrap_or(point);
        let mut out = Unit::default();
        for (at, part) in self.parts.iter().enumerate() {
            match part {
                // Text among the digits, as in a phone number.
                Part::Literal(_) if first < at && at < last => return None,
                Part::Literal(text) if at < first => out.before.push_str(text),
                Part::Literal(text) => out.after.push_str(text),
                Part::Percent if at > last => {
                    out.after.push('%');
                    out.places += 2;
                }
                Part::Comma if at > last || at > whole && at < point => out.places -= 3,
                Part::Digit(_) | Part::Comma | Part::Point => {}
                _ => return None,
            }
        }
        // Digits in the text, as in `0",000"`, are part of the number.
        if [&out.before, &out.after].iter().any(|text| text.contains(char::is_numeric)) {
            return None;
        }
        out.decimals = self.parts[point..].iter().filter(|part| digit(part)).count();
        let signed = [&out.before, &out.after].iter().any(|text| text.contains(['(', ')', '-']));
        // The marks of a number below zero, and the room beside others that keeps them in line.
        let marks = |c: char| matches!(c, '(' | ')' | '-') || c.is_whitespace();
        out.before = out.before.trim_matches(marks).to_string();
        out.after = out.after.trim_matches(marks).to_string();
        Some((out, signed))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    General,
    Number,
    Date,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Compare {
    Less,
    LessEqual,
    Equal,
    NotEqual,
    GreaterEqual,
    Greater,
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Literal(String),
    /// `0`, `#` or `?`.
    Digit(char),
    Point,
    Comma,
    Percent,
    /// `E+` or `E-`; true when a plus is shown.
    Exponent(bool),
    Slash,
    /// The fixed denominator of a fraction, such as the 16 of `?/16`.
    Denominator(u64),
    /// The number as `General` writes it.
    General,
    /// The text of a cell, `@`.
    Text,
    Date(DatePart),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DatePart {
    Year(usize),
    /// A run of `m`, until what stands beside it tells months from minutes.
    Month(usize),
    Day(usize),
    Hour(usize),
    Minute(usize),
    Second(usize),
    /// Digits of a second after its point.
    Fraction(usize),
    /// `AM/PM`, or `A/P` when short.
    HalfDay {
        short: bool,
    },
    /// Hours, minutes or seconds counted past their usual end: `[h]`.
    Elapsed(char, usize),
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// From day number 0 on, as Excel names them.
const WEEKDAYS: [&str; 7] =
    ["Saturday", "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday"];

/// The first eight colours of Excel's palette, by name.
const COLORS: [(&str, Rgb); 8] = [
    ("black", Rgb(0, 0, 0)),
    ("white", Rgb(255, 255, 255)),
    ("red", Rgb(255, 0, 0)),
    ("green", Rgb(0, 255, 0)),
    ("blue", Rgb(0, 0, 255)),
    ("yellow", Rgb(255, 255, 0)),
    ("magenta", Rgb(255, 0, 255)),
    ("cyan", Rgb(0, 255, 255)),
];

/// The last day a date can show, 9999-12-31.
const LAST_DAY: f64 = 2_958_465.0;

impl NumberFormat {
    /// Reads a format code. The error is a sentence for the person who wrote it.
    pub fn parse(code: &str) -> Result<Self, String> {
        // Excel reads no code at all as this one.
        let code = if code.is_empty() { "General" } else { code };
        let texts = split_sections(code)?;
        if texts.len() > 4 {
            return Err(format!("`{code}` has more than four parts between semicolons"));
        }
        let sections = texts
            .iter()
            .map(|text| section(text))
            .collect::<Result<_, _>>()
            .map_err(|why| format!("`{code}` is not a number format: {why}"))?;
        Ok(Self { sections })
    }

    /// Whether numbers show as dates or times.
    pub fn is_date(&self) -> bool {
        self.sections.first().is_some_and(|s| s.kind == Kind::Date)
    }

    /// Whether numbers show as days, months or years, and not only as a time or a duration.
    pub fn is_day(&self) -> bool {
        let is_day = |part: &Part| {
            matches!(part, Part::Date(DatePart::Year(_) | DatePart::Month(_) | DatePart::Day(_)))
        };
        self.sections.first().is_some_and(|s| s.parts.iter().any(is_day))
    }

    /// Whether numbers show as a time of day or a duration, and no day with it.
    pub fn is_time(&self) -> bool {
        self.is_date() && !self.is_day()
    }

    /// Whether times show with AM and PM.
    pub fn is_half_day(&self) -> bool {
        self.sections.first().is_some_and(|s| {
            s.parts.iter().any(|part| matches!(part, Part::Date(DatePart::HalfDay { .. })))
        })
    }

    /// Whether times show with their seconds.
    pub fn has_seconds(&self) -> bool {
        self.sections.first().is_some_and(|s| {
            let is_second = |part: &Part| {
                matches!(part, Part::Date(DatePart::Second(_) | DatePart::Elapsed('s', _)))
            };
            s.parts.iter().any(is_second)
        })
    }

    /// Whether dates show with their year.
    pub fn has_year(&self) -> bool {
        let is_year = |part: &Part| matches!(part, Part::Date(DatePart::Year(_)));
        self.sections.first().is_some_and(|s| s.parts.iter().any(is_year))
    }

    /// What a plain number format puts on each number, or none for a format that says more than that,
    /// such as a fraction, a condition or another unit for numbers below zero.
    pub fn unit(&self) -> Option<Unit> {
        let (mut own, signed) = self.sections.first()?.unit()?;
        // One that hides the sign of a number, or gives one to a number that has none.
        let below = self.sections.get(1).map(Section::unit);
        let honest = below.is_none_or(|below| below == Some((own.clone(), true)));
        let zero = self.sections.get(2).map(Section::unit);
        own.own_zero = zero.is_some_and(|zero| zero != Some((own.clone(), false)));
        (honest && !signed).then_some(own)
    }

    /// Whether whatever is typed stays text: the format `@`.
    pub fn is_text(&self) -> bool {
        self.sections.first().is_some_and(|s| s.kind == Kind::Text)
    }

    /// The words and signs that numbers show with, such as `$`, `CA$`, `CHF` or `km`.
    pub fn unit_words(&self) -> Option<String> {
        let parts = self.sections.first()?.parts.iter();
        let words = parts.filter_map(|part| match part {
            Part::Literal(text) => Some(text.as_str()),
            _ => None,
        });
        let is_sign = |c: &char| !c.is_whitespace() && !"()+-−–.,:/'\"".contains(*c);
        let unit: String = words.flat_map(str::chars).filter(is_sign).collect();
        (!unit.is_empty()).then_some(unit)
    }

    /// How many places after the point numbers show.
    pub fn places(&self) -> usize {
        let parts = self.sections.first().map(|s| s.parts.as_slice()).unwrap_or_default();
        let after = parts.iter().skip_while(|part| **part != Part::Point);
        after.filter(|part| matches!(part, Part::Digit(_))).count()
    }

    /// Whether it is `General` and nothing else.
    pub fn is_general(&self) -> bool {
        matches!(&self.sections[..], [Section { parts, .. }] if parts[..] == [Part::General])
    }

    /// Whether numbers show as percentages, so a typed `12` means 12%.
    pub fn is_percent(&self) -> bool {
        self.sections.first().is_some_and(|s| s.parts.contains(&Part::Percent))
    }

    pub fn show(&self, value: &CellValue) -> Shown {
        let plain = |text: String| Shown { text, color: None };
        match value {
            CellValue::Blank => Shown::default(),
            CellValue::Bool(true) => plain("TRUE".into()),
            CellValue::Bool(false) => plain("FALSE".into()),
            CellValue::Error { error } => plain(error.to_string()),
            CellValue::Text(text) => self.text(text),
            CellValue::Number(n) if !n.is_finite() => plain(ErrorCode::Num.to_string()),
            CellValue::Number(n) => self.number(*n),
        }
    }

    fn text(&self, text: &str) -> Shown {
        let section = match &self.sections[..] {
            [_, _, _, section] => Some(section),
            sections => sections.iter().rev().find(|s| s.kind == Kind::Text),
        };
        let Some(section) = section else { return Shown { text: text.into(), color: None } };
        let mut out = String::new();
        for part in &section.parts {
            match part {
                Part::Text | Part::General => out.push_str(text),
                Part::Literal(literal) => out.push_str(literal),
                _ => {}
            }
        }
        Shown { text: out, color: section.color }
    }

    fn number(&self, n: f64) -> Shown {
        let Some((section, signed)) = self.section_for(n) else {
            // No part takes this number, which Excel shows as a full cell of these.
            return Shown { text: "#####".into(), color: None };
        };
        let text = match section.kind {
            Kind::Text => {
                let show = |part: &Part| match part {
                    Part::Text => general(n),
                    Part::Literal(text) => text.clone(),
                    _ => String::new(),
                };
                section.parts.iter().map(show).collect()
            }
            Kind::Date => {
                return Shown { text: date(section, n), color: section.color };
            }
            Kind::General | Kind::Number => {
                let text = number(section, n.abs());
                if signed && n < 0.0 { format!("-{text}") } else { text }
            }
        };
        Shown { text, color: section.color }
    }

    /// The part of the format for a number, and whether a minus sign has to be added.
    fn section_for(&self, n: f64) -> Option<(&Section, bool)> {
        let numbers = &self.sections[..self.sections.len().min(3)];
        // A last part with `@` is for text, wherever it stands.
        let numbers = match numbers {
            [rest @ .., last] if !rest.is_empty() && last.kind == Kind::Text => rest,
            all => all,
        };
        if numbers.iter().all(|s| s.condition.is_none()) {
            return Some(match numbers {
                [all] => (all, true),
                [_, negative, ..] if n < 0.0 => (negative, false),
                [_, _, zero] if n == 0.0 => (zero, false),
                [positive, ..] => (positive, true),
                [] => return None,
            });
        }
        let holds = |s: &Section| s.condition.is_some_and(|(compare, to)| compare.holds(n, to));
        if let Some(section) = numbers.iter().find(|s| holds(s)) {
            // A part that only ever takes negative numbers says so itself.
            let negative = match section.condition {
                Some((Compare::Less, to)) => to <= 0.0,
                Some((Compare::LessEqual, to)) => to < 0.0,
                _ => false,
            };
            return Some((section, !negative));
        }
        // The parts without a condition share what is left as they do in a format without any.
        let zero_and_up = |s: &Section| matches!(s.condition, Some((Compare::Greater | Compare::GreaterEqual, to)) if to <= 0.0);
        let only_negative = numbers.iter().any(zero_and_up);
        let mut free = numbers.iter().enumerate().filter(|(_, s)| s.condition.is_none()).peekable();
        while let Some((i, section)) = free.next() {
            let last = free.peek().is_none();
            if last || i == 0 && n > 0.0 || i == 1 && n < 0.0 {
                let negative = only_negative || i == 1 && numbers.len() == 3;
                return Some((section, !negative));
            }
        }
        None
    }
}

impl Compare {
    fn holds(self, a: f64, b: f64) -> bool {
        match self {
            Self::Less => a < b,
            Self::LessEqual => a <= b,
            Self::Equal => a == b,
            Self::NotEqual => a != b,
            Self::GreaterEqual => a >= b,
            Self::Greater => a > b,
        }
    }
}

/// Splits a code at the semicolons outside quotes and brackets.
fn split_sections(code: &str) -> Result<Vec<String>, String> {
    let mut out = vec![String::new()];
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        let last = out.last_mut().expect("there is always one part");
        match c {
            ';' => {
                out.push(String::new());
                continue;
            }
            '"' | '[' => {
                let close = if c == '"' { '"' } else { ']' };
                last.push(c);
                loop {
                    let Some(inner) = chars.next() else {
                        return Err(format!("`{code}` is missing a closing `{close}`"));
                    };
                    last.push(inner);
                    if inner == close {
                        break;
                    }
                }
                continue;
            }
            // These take the next character as it is.
            '\\' | '_' | '*' => {
                last.push(c);
                match chars.next() {
                    Some(next) => last.push(next),
                    None => return Err(format!("`{code}` ends in the middle of `{c}`")),
                }
                continue;
            }
            _ => last.push(c),
        }
    }
    Ok(out)
}

fn literal(parts: &mut Vec<Part>, text: &str) {
    match parts.last_mut() {
        Some(Part::Literal(last)) => last.push_str(text),
        _ => parts.push(Part::Literal(text.to_string())),
    }
}

fn section(text: &str) -> Result<Section, String> {
    let mut out = Section { color: None, condition: None, parts: Vec::new(), kind: Kind::Number };
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mut len = c.len_utf8();
        // How often the letter repeats, for dates.
        let run = rest.chars().take_while(|x| x.eq_ignore_ascii_case(&c)).count();
        let starts =
            |word: &str| rest.get(..word.len()).is_some_and(|s| s.eq_ignore_ascii_case(word));
        let parts = &mut out.parts;
        match c {
            '"' => {
                let end = rest[1..].find('"').map_or(rest.len(), |i| i + 1);
                literal(parts, &rest[1..end]);
                len = (end + 1).min(rest.len());
            }
            '\\' | '_' | '*' => {
                let next = rest[1..].chars().next().unwrap_or(' ');
                match c {
                    '\\' => literal(parts, &next.to_string()),
                    // Room as wide as the next character.
                    '_' => literal(parts, " "),
                    // Repeats the next character to fill the cell, which text alone cannot show.
                    _ => {}
                }
                len = 1 + next.len_utf8();
            }
            '[' => {
                let end = rest.find(']').ok_or("a bracket is not closed")?;
                bracket(&mut out, &rest[1..end])?;
                len = end + 1;
            }
            _ if starts("general") => {
                parts.push(Part::General);
                len = "general".len();
            }
            _ if starts("am/pm") => {
                parts.push(Part::Date(DatePart::HalfDay { short: false }));
                len = 5;
            }
            _ if starts("a/p") => {
                parts.push(Part::Date(DatePart::HalfDay { short: true }));
                len = 3;
            }
            '0' if matches!(parts.last(), Some(Part::Point)) && after_seconds(parts) => {
                parts.pop();
                parts.push(Part::Date(DatePart::Fraction(run.min(3))));
                len = run;
            }
            '0' | '#' | '?' => parts.push(Part::Digit(c)),
            '1'..='9' if parts.last() == Some(&Part::Slash) => {
                len = rest.chars().take_while(char::is_ascii_digit).count();
                let below = rest[..len].parse().ok().filter(|n| *n <= 1_000_000_000);
                parts.push(Part::Denominator(below.ok_or("the denominator is too long")?));
            }
            '.' => parts.push(Part::Point),
            ',' => parts.push(Part::Comma),
            '%' => parts.push(Part::Percent),
            '/' => parts.push(Part::Slash),
            '@' => parts.push(Part::Text),
            'E' | 'e' if rest[1..].starts_with(['+', '-']) => {
                parts.push(Part::Exponent(rest[1..].starts_with('+')));
                len = 2;
            }
            'y' | 'Y' | 'e' => {
                parts.push(Part::Date(DatePart::Year(if run > 2 || c == 'e' { 4 } else { 2 })));
                len = run;
            }
            'm' | 'M' => {
                parts.push(Part::Date(DatePart::Month(run.min(5))));
                len = run;
            }
            'd' | 'D' => {
                parts.push(Part::Date(DatePart::Day(run.min(4))));
                len = run;
            }
            'h' | 'H' => {
                parts.push(Part::Date(DatePart::Hour(run.min(2))));
                len = run;
            }
            's' | 'S' => {
                parts.push(Part::Date(DatePart::Second(run.min(2))));
                len = run;
            }
            c if c.is_ascii_alphabetic() => {
                return Err(format!("`{c}` has no meaning here; put text in quotes"));
            }
            c => literal(parts, &c.to_string()),
        }
        rest = &rest[len..];
    }
    let has = |test: fn(&Part) -> bool| out.parts.iter().any(test);
    out.kind = if has(|p| matches!(p, Part::Date(_))) {
        Kind::Date
    } else if has(|p| *p == Part::Text) {
        Kind::Text
    } else if has(|p| *p == Part::General) {
        Kind::General
    } else {
        Kind::Number
    };
    if out.kind == Kind::Date {
        settle_minutes(&mut out.parts);
    }
    Ok(out)
}

/// Whether the point just read follows seconds.
fn after_seconds(parts: &[Part]) -> bool {
    matches!(parts, [.., Part::Date(DatePart::Second(_) | DatePart::Elapsed('s', _)), Part::Point])
}

fn bracket(out: &mut Section, inside: &str) -> Result<(), String> {
    let lower = inside.to_ascii_lowercase();
    if let Some((_, color)) = COLORS.iter().find(|(name, _)| *name == lower) {
        out.color = Some(*color);
        return Ok(());
    }
    if let Some(n) = lower.strip_prefix("color") {
        let n: usize = n.trim().parse().map_err(|_| format!("`[{inside}]` is not a color"))?;
        if !(1..=56).contains(&n) {
            return Err("colors go from [Color1] to [Color56]".into());
        }
        // Only the first eight have a value that every version of Excel agrees on.
        out.color = COLORS.get(n - 1).map(|(_, color)| *color);
        return Ok(());
    }
    if let Some(currency) = inside.strip_prefix('$') {
        let symbol = currency.split('-').next().unwrap_or_default();
        if !symbol.is_empty() {
            literal(&mut out.parts, symbol);
        }
        return Ok(());
    }
    if let Some(unit @ ('h' | 'm' | 's')) = lower.chars().next()
        && lower.chars().all(|c| c == unit)
    {
        out.parts.push(Part::Date(DatePart::Elapsed(unit, lower.len())));
        return Ok(());
    }
    let compare = [
        ("<=", Compare::LessEqual),
        (">=", Compare::GreaterEqual),
        ("<>", Compare::NotEqual),
        ("<", Compare::Less),
        (">", Compare::Greater),
        ("=", Compare::Equal),
    ];
    for (sign, compare) in compare {
        if let Some(number) = inside.strip_prefix(sign) {
            let number =
                number.trim().parse().map_err(|_| format!("`[{inside}]` needs a number"))?;
            out.condition = Some((compare, number));
            return Ok(());
        }
    }
    Err(format!("`[{inside}]` is not a color, a condition or a currency"))
}

/// `m` is minutes right after hours or right before seconds, and months anywhere else.
fn settle_minutes(parts: &mut [Part]) {
    let dates: Vec<usize> =
        (0..parts.len()).filter(|&i| matches!(parts[i], Part::Date(_))).collect();
    for (at, &i) in dates.iter().enumerate() {
        let Part::Date(DatePart::Month(len @ 1..=2)) = parts[i] else { continue };
        let beside = |j: Option<&usize>| match j.map(|&j| &parts[j]) {
            Some(Part::Date(part)) => Some(*part),
            _ => None,
        };
        let before = at.checked_sub(1).and_then(|at| beside(dates.get(at)));
        let after = beside(dates.get(at + 1));
        if matches!(before, Some(DatePart::Hour(_) | DatePart::Elapsed('h', _)))
            || matches!(after, Some(DatePart::Second(_) | DatePart::Elapsed('s', _)))
        {
            parts[i] = Part::Date(DatePart::Minute(len));
        }
    }
}

/// A number's digits: up to 15 of them, and the power of ten of the first. Empty for zero.
#[derive(Clone)]
struct Decimal {
    digits: Vec<u8>,
    exponent: i32,
}

impl Decimal {
    fn new(n: f64) -> Self {
        if n == 0.0 {
            return Self { digits: Vec::new(), exponent: 0 };
        }
        let text = format!("{:.14e}", n.abs());
        let (mantissa, exponent) = text.split_once('e').expect("this format has an exponent");
        let mut digits: Vec<u8> =
            mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
        while digits.last() == Some(&0) {
            digits.pop();
        }
        Self { digits, exponent: exponent.parse().expect("an exponent is a number") }
    }

    /// Rounds to this many places after the point, half away from zero.
    fn round(&mut self, places: i32) {
        let keep = self.exponent + 1 + places;
        if keep < 0 {
            self.digits.clear();
        }
        let keep = keep.max(0) as usize;
        if keep >= self.digits.len() {
            return;
        }
        let up = self.digits[keep] >= 5;
        self.digits.truncate(keep);
        if up {
            let mut at = keep;
            loop {
                if at == 0 {
                    self.digits.insert(0, 1);
                    self.exponent += 1;
                    break;
                }
                at -= 1;
                if self.digits[at] < 9 {
                    self.digits[at] += 1;
                    break;
                }
                self.digits[at] = 0;
            }
        }
        while self.digits.last() == Some(&0) {
            self.digits.pop();
        }
    }

    /// The digit worth ten to this power.
    fn digit(&self, power: i32) -> char {
        let digit = usize::try_from(self.exponent - power).ok().and_then(|i| self.digits.get(i));
        char::from(b'0' + digit.copied().unwrap_or(0))
    }

    /// The digits before the point, without zeros in front: empty below one.
    fn whole(&self) -> String {
        if self.digits.is_empty() {
            return String::new();
        }
        (0..=self.exponent).rev().map(|power| self.digit(power)).collect()
    }

    /// This many digits after the point.
    fn fraction(&self, places: usize) -> String {
        (1..=places as i32).map(|place| self.digit(-place)).collect()
    }
}

/// `General`: as many digits as fit in 11 characters, then powers of ten.
pub fn general(n: f64) -> String {
    let decimal = Decimal::new(n);
    if decimal.digits.is_empty() {
        return "0".into();
    }
    // The places that fit, counting the point and a zero before it.
    let places = if decimal.exponent >= 0 { 9 - decimal.exponent } else { 9 };
    let exact = decimal.digits.len() as i32 - 1 - decimal.exponent <= 9;
    let plain = (-4..=10).contains(&decimal.exponent) || decimal.exponent < -4 && exact;
    let text = if plain { in_places(&decimal, places.max(0)) } else { None };
    let text = text.unwrap_or_else(|| in_powers(&decimal, 5));
    if n < 0.0 { format!("-{text}") } else { text }
}

/// The shorter ways to write a `General` number, from the longest to the shortest: with fewer decimals,
/// and then in powers of ten. Each is rounded from the number itself, and keeps at least one of its
/// digits, so a small number never becomes 0.
pub fn general_shorter(n: f64) -> Vec<String> {
    let decimal = Decimal::new(n);
    let sign = if n < 0.0 { "-" } else { "" };
    let mut shorter: Vec<String> = Vec::new();
    let mut least = general(n).len();
    let plain = (0..9).rev().map(|places| in_places(&decimal, places));
    let powers = (0..5).rev().map(|places| Some(in_powers(&decimal, places)));
    for text in plain.chain(powers).flatten() {
        let text = format!("{sign}{text}");
        if text.len() < least {
            least = text.len();
            shorter.push(text);
        }
    }
    shorter
}

/// With at most this many places after the point. None when that has over 11 digits before it, or
/// leaves nothing of the number.
fn in_places(decimal: &Decimal, places: i32) -> Option<String> {
    let mut decimal = decimal.clone();
    decimal.round(places);
    if decimal.digits.is_empty() || decimal.exponent > 10 {
        return None;
    }
    let whole = decimal.whole();
    let fraction = decimal.fraction(places as usize);
    let fraction = fraction.trim_end_matches('0');
    let whole = if whole.is_empty() { "0" } else { &whole };
    let point = if fraction.is_empty() { "" } else { "." };
    Some(format!("{whole}{point}{fraction}"))
}

/// In powers of ten, with at most this many places after the point.
fn in_powers(decimal: &Decimal, places: i32) -> String {
    let mut decimal = decimal.clone();
    decimal.round(places - decimal.exponent);
    let digits: String = decimal.digits.iter().map(|d| char::from(b'0' + d)).collect();
    let (first, rest) = digits.split_at(digits.len().min(1));
    let point = if rest.is_empty() { "" } else { "." };
    let power = if decimal.exponent < 0 { '-' } else { '+' };
    format!("{first}{point}{rest}E{power}{:02}", decimal.exponent.abs())
}

/// Shows a number that is zero or more.
fn number(section: &Section, n: f64) -> String {
    let parts = &section.parts;
    if section.kind == Kind::General {
        let n = n * 100f64.powi(percents(parts));
        let show = |part: &Part| match part {
            Part::General => general(n),
            Part::Literal(text) => text.clone(),
            Part::Percent => "%".into(),
            _ => String::new(),
        };
        return parts.iter().map(show).collect();
    }
    let is_digit = |p: &Part| matches!(p, Part::Digit(_));
    if let Some(slash) = parts.iter().position(|p| *p == Part::Slash)
        && parts[..slash].iter().any(is_digit)
    {
        return fraction(parts, slash, n);
    }
    let mut value = Decimal::new(n);
    value.exponent += 2 * percents(parts);

    let exponent = parts.iter().position(|p| matches!(p, Part::Exponent(_)));
    let mantissa = &parts[..exponent.unwrap_or(parts.len())];
    let point = mantissa.iter().position(|p| *p == Part::Point).unwrap_or(mantissa.len());
    let (whole, after) = mantissa.split_at(point);
    let places = after.iter().filter(|p| is_digit(p)).count();

    // Commas between digits group thousands; commas after the last digit divide by them.
    let last = whole.iter().rposition(is_digit);
    let first = whole.iter().position(is_digit);
    let commas = |range: &[Part]| range.iter().filter(|p| **p == Part::Comma).count();
    let grouped = is_grouped(whole);
    if exponent.is_none() {
        let mut scale = last.map_or(0, |last| commas(&whole[last..]));
        if let Some(last) = after.iter().rposition(is_digit) {
            scale += commas(&after[last..]);
        }
        value.exponent -= 3 * scale as i32;
    }

    let mut power = 0;
    if exponent.is_some() && !value.digits.is_empty() {
        let width = whole.iter().filter(|p| is_digit(p)).count().max(1) as i32;
        power = value.exponent.div_euclid(width) * width;
        value.exponent -= power;
        value.round(places as i32);
        // Rounding can carry into one digit too many.
        if value.exponent >= width {
            power += width;
            value.exponent -= width;
        }
    } else {
        value.round(places as i32);
    }

    let mut out = whole_part(whole, &value.whole(), grouped);
    // A format without a place for digits before its point, such as `.00`, still shows them.
    if first.is_none() && places > 0 {
        out.push_str(&value.whole());
    }
    let digits = value.fraction(places);
    let mut used = 0;
    // Where the digits that matter end: after that, `#` shows nothing.
    let end = digits.trim_end_matches('0').len();
    for part in after {
        match part {
            Part::Point => out.push('.'),
            Part::Digit(kind) => {
                let digit = &digits[used..=used];
                used += 1;
                match kind {
                    '#' if used > end => {}
                    '?' if used > end => out.push(' '),
                    _ => out.push_str(digit),
                }
            }
            Part::Literal(text) => out.push_str(text),
            Part::Percent => out.push('%'),
            _ => {}
        }
    }
    if let Some(at) = exponent {
        out.push('E');
        if power < 0 {
            out.push('-');
        } else if parts[at] == Part::Exponent(true) {
            out.push('+');
        }
        out.push_str(&whole_part(&parts[at + 1..], &power.abs().to_string(), false));
    }
    out
}

fn percents(parts: &[Part]) -> i32 {
    parts.iter().filter(|p| **p == Part::Percent).count() as i32
}

/// Whether a comma between the digits groups them by thousands.
fn is_grouped(whole: &[Part]) -> bool {
    let digits = |p: &Part| matches!(p, Part::Digit(_));
    let ends = whole.iter().position(digits).zip(whole.iter().rposition(digits));
    ends.is_some_and(|(a, b)| whole[a..b].contains(&Part::Comma))
}

/// The text and percent signs among some parts.
fn words(parts: &[Part]) -> String {
    let word = |part: &Part| match part {
        Part::Literal(text) => text.clone(),
        Part::Percent => "%".into(),
        _ => String::new(),
    };
    parts.iter().map(word).collect()
}

/// Digits laid over their placeholders from the right; the first placeholder takes all that remain.
fn whole_part(parts: &[Part], digits: &str, grouped: bool) -> String {
    let digits = digits.trim_start_matches('0');
    let mut left: Vec<char> = digits.chars().collect();
    let first = parts.iter().position(|p| matches!(p, Part::Digit(_)));
    // Built backwards.
    let mut out: Vec<char> = Vec::new();
    let mut shown = 0;
    let mut put = |out: &mut Vec<char>, c: char| {
        if grouped && shown > 0 && shown % 3 == 0 {
            out.push(if c == ' ' { ' ' } else { ',' });
        }
        shown += 1;
        out.push(c);
    };
    for (i, part) in parts.iter().enumerate().rev() {
        match part {
            Part::Digit(kind) => {
                match (left.pop(), kind) {
                    (Some(digit), _) => put(&mut out, digit),
                    (None, '0') => put(&mut out, '0'),
                    (None, '?') => put(&mut out, ' '),
                    _ => {}
                }
                if Some(i) == first {
                    while let Some(digit) = left.pop() {
                        put(&mut out, digit);
                    }
                }
            }
            Part::Literal(text) => out.extend(text.chars().rev()),
            Part::Percent => out.push('%'),
            _ => {}
        }
    }
    out.iter().rev().collect()
}

/// `# ?/?` and its kin.
fn fraction(parts: &[Part], slash: usize, n: f64) -> String {
    let is_digit = |p: &Part| matches!(p, Part::Digit(_));
    // The numerator is the last run of placeholders before the slash; anything before is the whole.
    let end = parts[..slash].iter().rposition(is_digit).map_or(0, |i| i + 1);
    let start = parts[..end].iter().rposition(|p| !is_digit(p)).map_or(0, |i| i + 1);
    let below = &parts[slash + 1..];
    // Room around the slash, as in `? / ?`.
    let gap = below.iter().take_while(|p| matches!(p, Part::Literal(_))).count();
    let (gap, below) = below.split_at(gap);
    let fixed = match below.first() {
        Some(Part::Denominator(bottom)) => Some(*bottom),
        _ => None,
    };
    let width = below.iter().take_while(|p| is_digit(p)).count();
    let (before, after) = (words(&parts[end..slash]), words(gap));
    let rest = words(&below[width..]);
    let n = n * 100f64.powi(percents(parts));
    let has_whole = parts[..start].iter().any(is_digit);

    let (mut whole, part) = if has_whole { (n.trunc(), n.fract()) } else { (0.0, n) };
    let (mut top, bottom) = match fixed {
        Some(bottom) => ((part * bottom as f64).round() as u64, bottom),
        None => closest(part, 10u64.pow(width.clamp(1, 7) as u32) - 1),
    };
    if has_whole && top == bottom {
        (whole, top) = (whole + 1.0, 0);
    }
    let whole_text = Decimal::new(whole).whole();
    let mut out = String::new();
    if has_whole {
        let parts = &parts[..start];
        // A whole of nothing is left out when there is a fraction to show.
        let zero = whole_text.is_empty() && top == 0;
        out = whole_part(parts, &whole_text, is_grouped(parts));
        if zero && !out.contains('0') {
            out = format!("0{out}");
        }
    } else {
        out.push_str(&words(&parts[..start]));
    }
    let numerator = &parts[start..end];
    let blank = has_whole && top == 0;
    let bottom_text = bottom.to_string();
    if blank {
        let around = before.chars().count() + after.chars().count();
        let size =
            numerator.len() + 1 + around + if fixed.is_some() { bottom_text.len() } else { width };
        out.push_str(&" ".repeat(size));
    } else {
        out.push_str(&whole_part(numerator, &top.to_string(), false));
        if top == 0 {
            out.push('0');
        }
        out.push_str(&format!("{before}/{after}{bottom_text}"));
        // `?` keeps the slashes of a column in line.
        out.push_str(&" ".repeat(width.saturating_sub(bottom_text.len())));
    }
    out + &rest
}

/// The fraction closest to a number with a denominator up to `most`.
fn closest(n: f64, most: u64) -> (u64, u64) {
    let (mut a, mut b) = ((0u64, 1u64), (1u64, 0u64));
    let mut x = n;
    let mut best = (n.round() as u64, 1);
    for _ in 0..40 {
        let whole = x.floor();
        if whole > 1e15 {
            break;
        }
        let whole = whole as u64;
        let next = (whole * b.0 + a.0, whole * b.1 + a.1);
        if next.1 > most {
            // The largest step that still fits may be closer than the last fraction.
            let step = (most - a.1) / b.1.max(1);
            let between = (step * b.0 + a.0, step * b.1 + a.1);
            let off = |f: (u64, u64)| (f.0 as f64 / f.1 as f64 - n).abs();
            if between.1 > 0 && off(between) < off(best) {
                best = between;
            }
            break;
        }
        best = next;
        (a, b) = (b, next);
        let rest = x.fract();
        if rest < 1e-10 {
            break;
        }
        x = 1.0 / rest;
    }
    best
}

fn date(section: &Section, n: f64) -> String {
    let parts = &section.parts;
    let has = |test: fn(DatePart) -> bool| {
        parts.iter().any(|p| matches!(p, Part::Date(part) if test(*part)))
    };
    let places = parts
        .iter()
        .filter_map(|p| match p {
            Part::Date(DatePart::Fraction(places)) => Some(*places as u32),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    // Time counts in the smallest unit shown.
    let unit = 10u64.pow(places);
    let per_day = 86_400 * unit;
    let ticks = (n * per_day as f64).round();
    if !(0.0..LAST_DAY + 1.0).contains(&n) {
        return "#####".into();
    }
    let ticks = ticks as u64;
    let (days, time) = ((ticks / per_day) as u32, ticks % per_day);
    let seconds = time / unit;
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let (year, month, day) = match days {
        // Excel counts a day before January 1900, and one in February that never was.
        0 => (1900, 1, 0),
        60 => (1900, 2, 29),
        1..60 => calendar(days + 1),
        _ => calendar(days),
    };
    let half_day = has(|p| matches!(p, DatePart::HalfDay { .. }));
    let month_name = MONTHS[month as usize - 1];
    let weekday = WEEKDAYS[days as usize % 7];
    let padded = |n: u64, width: usize| format!("{n:0width$}");
    let mut out = String::new();
    for part in parts {
        let text = match part {
            Part::Literal(text) => text.clone(),
            Part::Point => ".".into(),
            Part::Comma => ",".into(),
            Part::Slash => "/".into(),
            Part::Percent => "%".into(),
            Part::Denominator(n) => n.to_string(),
            Part::Date(part) => match *part {
                DatePart::Year(2) => padded(u64::from(year % 100), 2),
                DatePart::Year(_) => padded(u64::from(year), 4),
                DatePart::Month(3) => month_name[..3].into(),
                DatePart::Month(4) => month_name.into(),
                DatePart::Month(5) => month_name[..1].into(),
                DatePart::Month(width) => padded(u64::from(month), width),
                DatePart::Day(3) => weekday[..3].into(),
                DatePart::Day(4) => weekday.into(),
                DatePart::Day(width) => padded(u64::from(day), width),
                DatePart::Hour(width) if half_day => padded((hour + 11) % 12 + 1, width),
                DatePart::Hour(width) => padded(hour, width),
                DatePart::Minute(width) => padded(minute, width),
                DatePart::Second(width) => padded(second, width),
                DatePart::Fraction(width) => {
                    let shown = time % unit / 10u64.pow(places - width as u32);
                    format!(".{}", padded(shown, width))
                }
                DatePart::HalfDay { short } => match (hour < 12, short) {
                    (true, false) => "AM",
                    (false, false) => "PM",
                    (true, true) => "A",
                    (false, true) => "P",
                }
                .into(),
                DatePart::Elapsed(unit_name, width) => {
                    let seconds = ticks / unit;
                    let count = match unit_name {
                        'h' => seconds / 3600,
                        'm' => seconds / 60,
                        _ => seconds,
                    };
                    padded(count, width)
                }
            },
            _ => String::new(),
        };
        out.push_str(&text);
    }
    out
}

/// A number format's code to compare with others, however it writes its text: `"$"0`, `\$0` and `$0` show
/// the same, and so do `YYYY` and `yyyy`.
pub fn plain_code(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut chars = code.chars();
    let mut quoted = false;
    let text = |out: &mut String, c: char| out.extend(['\\', c]);
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => text(&mut out, c),
            '\\' => _ = chars.next().map(|c| text(&mut out, c)),
            // The next character is only a width, or fills the cell.
            '_' | '*' => {
                out.push(c);
                out.extend(chars.next());
            }
            // A colour, a condition or a currency.
            '[' => {
                out.push(c);
                for c in chars.by_ref() {
                    out.push(c.to_ascii_lowercase());
                    if c == ']' {
                        break;
                    }
                }
            }
            // These show without quotes.
            '$' | '-' | '+' | '(' | ')' | ' ' | '!' | '^' | '&' | '\'' | '~' | '{' | '}' | '<'
            | '>' | '=' => {
                text(&mut out, c);
            }
            c => out.push(c.to_ascii_lowercase()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(code: &str, value: impl Into<CellValue>) -> String {
        NumberFormat::parse(code).unwrap().show(&value.into()).text
    }

    impl From<f64> for CellValue {
        fn from(n: f64) -> Self {
            CellValue::Number(n)
        }
    }

    impl From<&str> for CellValue {
        fn from(text: &str) -> Self {
            CellValue::Text(text.into())
        }
    }

    #[test]
    fn a_time_is_not_a_day() {
        let is_day = |code: &str| NumberFormat::parse(code).unwrap().is_day();
        assert!(is_day("yyyy-mm-dd") && is_day("mmm yyyy") && is_day("d/m/yy h:mm"));
        assert!(!is_day("[h]:mm") && !is_day("h:mm:ss") && !is_day("mm:ss") && !is_day("0.0%"));
    }

    #[test]
    fn general_gets_shorter_where_there_is_less_room() {
        assert_eq!(
            general_shorter(2.0 / 3.0 * 1000.0),
            ["666.666667", "666.66667", "666.6667", "666.667", "666.67", "666.7", "667"]
        );
        // From the number, not from what was rounded before.
        assert_eq!(general_shorter(0.45 - 1e-12).last().unwrap(), "0.4");
        assert_eq!(
            general_shorter(-1234567890.0),
            ["-1.235E+09", "-1.23E+09", "-1.2E+09", "-1E+09"]
        );
        assert_eq!(general_shorter(1234567.0), ["1E+06"]);
        assert_eq!(general_shorter(123456789012.0)[..2], ["1.2346E+11", "1.235E+11"]);
        // Never nothing, nor one digit less of a number that has no room for the rest.
        assert_eq!(general_shorter(0.0123), ["0.012", "0.01"]);
        assert!(general_shorter(12345.0).is_empty());
        assert!(general_shorter(0.0).is_empty());
    }

    #[test]
    fn general_fits_eleven_characters() {
        for (n, text) in [
            (0.0, "0"),
            (400.0, "400"),
            (-2.5, "-2.5"),
            (0.1 + 0.2, "0.3"),
            (1_234.567_890_123, "1234.56789"),
            (1.0 / 3.0, "0.333333333"),
            (12_345_678_901.0, "12345678901"),
            (12_345_678_901.7, "12345678902"),
            (123_456_789_012.0, "1.23457E+11"),
            (0.000_123_456_789, "0.000123457"),
            (0.000_01, "0.00001"),
            (0.000_012_345_678_9, "1.23457E-05"),
            (99_999_999_999.9, "1E+11"),
            (1e100, "1E+100"),
        ] {
            assert_eq!(general(n), text, "{n}");
        }
    }

    #[test]
    fn the_built_in_formats_show_as_in_excel() {
        for (code, n, text) in [
            ("#,##0", 3_465_000.0, "3,465,000"),
            ("#,##0", 999.5, "1,000"),
            ("#,##0", 0.0, "0"),
            ("#,##0.0", -1234.56, "-1,234.6"),
            ("#,##0.00", 1.005, "1.01"),
            ("0%", 0.285, "29%"),
            ("0.0%", 0.07, "7.0%"),
            ("0.0\"x\"", 3.25, "3.3x"),
            ("$#,##0", -480_000.0, "-$480,000"),
            ("$#,##0;($#,##0)", -480_000.0, "($480,000)"),
            ("yyyy-mm-dd", 46_388.0, "2027-01-01"),
            ("mmm yyyy", 46_388.0, "Jan 2027"),
            ("0", 2027.0, "2027"),
            ("yyyy-mm-dd hh:mm", 46_388.395_833_333_336, "2027-01-01 09:30"),
            ("@", 12.5, "12.5"),
        ] {
            assert_eq!(show(code, n), text, "{code} {n}");
        }
    }

    #[test]
    fn placeholders_scale_pad_and_drop() {
        for (code, n, text) in [
            ("0.0,,\"M\"", 12_345_678.0, "12.3M"),
            ("#,##0,", 1_234_567.0, "1,235"),
            ("0.##", 5.0, "5."),
            ("0.0#", 5.25, "5.25"),
            ("#.##", 0.25, ".25"),
            (".00", 12.5, "12.50"),
            ("00000", 42.0, "00042"),
            ("0,000", 5.0, "0,005"),
            ("000-00-0000", 123_456_789.0, "123-45-6789"),
            ("0.00E+00", 12_345.0, "1.23E+04"),
            ("0.00E+00", 0.000_999_9, "1.00E-03"),
            ("##0.0E+0", 12_345.0, "12.3E+3"),
            ("# ?/?", 1.5, "1 1/2"),
            ("# ??/??", 0.333_333_333, "  1/3 "),
            ("# ?/8", 2.375, "2 3/8"),
            ("0.00_);(0.00)", 5.0, "5.00 "),
            ("[$€-407] #,##0.00", 9.5, "€ 9.50"),
            ("\"Q\"0", 3.0, "Q3"),
            ("0.0 \\b\\p\\s", 12.25, "12.3 bps"),
        ] {
            assert_eq!(show(code, n), text, "{code} {n}");
        }
    }

    #[test]
    fn parts_are_chosen_by_sign_and_condition() {
        let code = "#,##0;[Red](#,##0);\"-\";\"note: \"@";
        assert_eq!(show(code, 5.0), "5");
        assert_eq!(show(code, 0.0), "-");
        assert_eq!(show(code, "late"), "note: late");
        let loss = NumberFormat::parse(code).unwrap().show(&(-5.0).into());
        assert_eq!((loss.text.as_str(), loss.color), ("(5)", Some(Rgb(255, 0, 0))));

        let code = "[>=1000000]0.0,,\"M\";[>=1000]0.0,\"K\";0";
        assert_eq!(show(code, 2_500_000.0), "2.5M");
        assert_eq!(show(code, 2500.0), "2.5K");
        assert_eq!(show(code, 25.0), "25");
        assert_eq!(show(code, -25.0), "-25");
        assert_eq!(show("0;;", -1.0), "");
        assert_eq!(show("0.0;@", 2.0), "2.0");
    }

    #[test]
    fn a_format_says_what_it_puts_on_a_number() {
        let unit = |code: &str| NumberFormat::parse(code).unwrap().unit();
        let is = |before: &str, after: &str, places, decimals| {
            Some(Unit {
                before: before.into(),
                after: after.into(),
                places,
                decimals,
                own_zero: false,
            })
        };
        assert_eq!(unit("General"), is("", "", 0, 0));
        assert_eq!(unit("#,##0.00"), is("", "", 0, 2));
        assert_eq!(unit("$#,##0;($#,##0)"), is("$", "", 0, 0));
        let accounting = "_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)";
        assert_eq!(unit(accounting), is("$", "", 0, 2).map(|unit| Unit { own_zero: true, ..unit }));
        assert_eq!(unit("0;-0;0"), is("", "", 0, 0));
        assert_eq!(unit("#,##0,.0\"k\""), is("", "k", -3, 1));
        assert_eq!(unit("#,##0,.0,"), is("", "", -6, 1));
        assert_eq!(unit("[$€-407]#,##0.0,\"k\""), is("€", "k", -3, 1));
        assert_eq!(unit("#,##0 \"km\""), is("", "km", 0, 0));
        assert_eq!(unit("0.0%"), is("", "%", 2, 1));
        for code in [
            "yyyy",
            "@",
            "# ?/?",
            "0.0E+0",
            "[>9]0;0.0",
            "0;\"loss \"0",
            "000-000",
            "#,##0\",000\"",
            "0;0",
            "-0",
            "(0)",
        ] {
            assert_eq!(unit(code), None, "{code}");
        }
    }

    #[test]
    fn dates_and_times_read_as_in_excel() {
        let at = 46_388.75 + 5.25 / 86_400.0;
        for (code, n, text) in [
            ("d mmmm yy", 46_388.0, "1 January 27"),
            ("dddd, mmm d", 46_388.0, "Friday, Jan 1"),
            ("mmmmm", 46_388.0, "J"),
            ("h:mm AM/PM", 46_388.75, "6:00 PM"),
            ("h:mm a/p", 46_388.0, "12:00 A"),
            ("hh:mm:ss", at, "18:00:05"),
            ("mm:ss.00", at, "00:05.25"),
            ("m/d/yyyy h:mm", 46_388.75, "1/1/2027 18:00"),
            ("[h]:mm", 1.5, "36:00"),
            ("[mm]:ss", 0.5, "720:00"),
            ("yyyy-mm-dd", 0.0, "1900-01-00"),
            ("yyyy-mm-dd", 59.0, "1900-02-28"),
            ("yyyy-mm-dd", 60.0, "1900-02-29"),
            ("yyyy-mm-dd", 61.0, "1900-03-01"),
            ("yyyy-mm-dd", -1.0, "#####"),
            ("yyyy-mm-dd hh:mm:ss", 46_387.999_999_9, "2027-01-01 00:00:00"),
        ] {
            assert_eq!(show(code, n), text, "{code} {n}");
        }
    }

    #[test]
    fn conditions_on_later_parts_leave_the_rest_to_the_others() {
        for (code, n, text) in [
            ("#,##0;[Red][<0]-#,##0", 5.0, "5"),
            ("#,##0;[Red][<0]-#,##0", -5.0, "-5"),
            ("#,##0;[Red][<0]-#,##0", 0.0, "0"),
            ("0.0;[<0](0.0);\"-\"", 5.0, "5.0"),
            ("0.0;[<0](0.0);\"-\"", 0.0, "-"),
            ("0.0;[<0](0.0);\"-\"", -5.0, "(5.0)"),
            ("0;[>100]0.0", 200.0, "200.0"),
            ("[>=0]0;(0)", -5.0, "(5)"),
            ("[>=0]0;-0", -5.0, "-5"),
            ("[>=10]0;0.0", -5.0, "-5.0"),
        ] {
            assert_eq!(show(code, n), text, "{code} {n}");
        }
    }

    #[test]
    fn fractions_keep_their_denominator_and_the_text_around_them() {
        for (code, n, text) in [
            ("# ?/10", 2.3, "2 3/10"),
            ("# ??/100", 2.25, "2 25/100"),
            ("# ?/16\" in\"", 2.3125, "2 5/16 in"),
            ("# ?/? \"in\"", 2.5, "2 1/2 in"),
            ("# ?/? \"in\"", 2.0, "2     in"),
            ("\"$\"?/?", 0.5, "$1/2"),
            ("(# ?/?)", 2.5, "(2 1/2)"),
            ("# ? / ?", 2.5, "2 1 / 2"),
            ("#,##0 ?/?", 1234.5, "1,234 1/2"),
            ("# ?/?%", 0.025, "2 1/2%"),
        ] {
            assert_eq!(show(code, n), text, "{code} {n}");
        }
    }

    #[test]
    fn general_text_and_empty_formats_hide_nothing() {
        let general = NumberFormat::parse("0;-0;0;General").unwrap();
        assert_eq!(general.show(&CellValue::Text("hi".into())).text, "hi");
        for (code, n, text) in [
            ("\"x: \"@", 12.0, "x: 12"),
            ("", 5.0, "5"),
            ("", -5.0, "-5"),
            ("General%", 0.5, "50%"),
        ] {
            assert_eq!(show(code, n), text, "{code} {n}");
        }
    }

    #[test]
    fn values_that_are_not_numbers_ignore_the_format() {
        assert_eq!(show("0.00", "Rides"), "Rides");
        assert_eq!(show("0.00", CellValue::Bool(true)), "TRUE");
        assert_eq!(show("0.00", CellValue::error(ErrorCode::Div0)), "#DIV/0!");
        assert_eq!(show("0.00", CellValue::Blank), "");
        assert_eq!(show("0", f64::INFINITY), "#NUM!");
    }

    #[test]
    fn codes_that_make_no_sense_say_why() {
        for (code, why) in [
            ("0;0;0;0;0", "more than four"),
            ("0 \"items", "closing"),
            ("[Teal]0", "Teal"),
            ("0 items", "quotes"),
            ("0\\", "ends in the middle"),
        ] {
            let message = NumberFormat::parse(code).unwrap_err();
            assert!(message.contains(why), "{code}: {message}");
        }
        for (_, code) in crate::BUILTIN_FORMATS {
            assert!(NumberFormat::parse(code).is_ok(), "{code}");
        }
        let date = NumberFormat::parse("d mmm").unwrap();
        assert!(date.is_date() && !date.is_percent());
        assert!(NumberFormat::parse("0.0%").unwrap().is_percent());
    }

    #[test]
    fn codes_are_the_same_only_when_they_show_the_same() {
        for (a, b) in [
            ("\\$#,##0;\"($\"#,##0\\)", "$#,##0;($#,##0)"),
            ("yyyy\\-mm\\-dd", "YYYY-MM-DD"),
            ("0.0\"M\" YYYY\\D", "0.0\\M yyyy\"D\""),
        ] {
            assert_eq!(plain_code(a), plain_code(b), "{a}");
        }
        for (a, b) in [("0.0\"M\"", "0.0\"m\""), ("0%", "0\"%\""), ("_)0", "\\_)0"), ("0", "0 ")] {
            assert_ne!(plain_code(a), plain_code(b), "{a}");
        }
    }
}
