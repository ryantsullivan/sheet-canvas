//! Reading the texts of a data file as numbers, dates and booleans.
//!
//! A text either reads as the whole value or not at all: nothing is cut off or guessed.

use sheet_model::files::{DataType, DateOrder};
use sheet_model::{Date, ErrorCode};

use crate::Datum;

/// How the texts of one column are read.
#[derive(Clone, Debug)]
pub struct Reading {
    pub kind: DataType,
    pub order: Option<DateOrder>,
    /// The decimal mark: a point or a comma.
    pub decimal: char,
}

impl Reading {
    /// The value a text stands for. One that does not fit the type is an error, never a blank.
    pub fn read<'a>(&self, text: &'a str, empty: &[String]) -> Datum<'a> {
        if is_empty(text, empty) {
            return Datum::Blank;
        }
        let bad = Datum::Error(ErrorCode::Value);
        match self.kind {
            DataType::Text => Datum::Text(text),
            DataType::Number => number(text, self.decimal).map_or(bad, |n| Datum::Number(n.value)),
            DataType::Boolean => boolean(text).map_or(bad, Datum::Bool),
            DataType::Date => date(text, self.order).map_or(bad, |d| Datum::Number(d.serial())),
        }
    }
}

pub fn is_empty(text: &str, empty: &[String]) -> bool {
    let text = text.trim();
    text.is_empty() || empty.iter().any(|e| e.trim().eq_ignore_ascii_case(text))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Number {
    pub value: f64,
    pub percent: bool,
    /// The sign of the currency, such as `$`.
    pub currency: Option<char>,
}

/// Reads `1200`, `-1,200.50`, `$1,200`, `(35)`, `12%` or `1.2e9`. With a comma as the decimal mark,
/// a point or a space stands between thousands.
pub fn number(text: &str, decimal: char) -> Option<Number> {
    let mut rest = text.trim();
    // Most numbers are plain, and this is the way to read them fast.
    let plain = |b: u8| b.is_ascii_digit() || matches!(b, b'-' | b'.');
    if decimal == '.' && rest.bytes().all(plain) && rest.bytes().any(|b| b.is_ascii_digit()) {
        let value = rest.parse().ok()?;
        return Some(Number { value, percent: false, currency: None });
    }
    let mut negative = false;
    if let Some(inner) = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        negative = true;
        rest = inner.trim();
    }
    let sign = |rest: &mut &str, negative: &mut bool| {
        if let Some(r) = rest.strip_prefix('-').or_else(|| rest.strip_prefix('\u{2212}')) {
            // Two signs are not a number.
            if *negative {
                return None;
            }
            *negative = true;
            *rest = r.trim_start();
        } else if let Some(r) = rest.strip_prefix('+') {
            *rest = r;
        }
        Some(())
    };
    sign(&mut rest, &mut negative)?;
    let percent = rest.strip_suffix('%');
    let is_percent = percent.is_some();
    rest = percent.unwrap_or(rest).trim_end();
    let symbols = ['$', '€', '£', '¥'];
    let money = rest.strip_prefix(symbols).or_else(|| rest.strip_suffix(symbols));
    let currency = money.and_then(|_| rest.chars().find(|c| symbols.contains(c)));
    if let Some(money) = money {
        rest = money.trim();
        sign(&mut rest, &mut negative)?;
    }
    let (mantissa, exponent) = match rest.find(['e', 'E']) {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    let (whole, fraction) = match mantissa.split_once(decimal) {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if fraction.is_some_and(|f| !digits(f)) {
        return None;
    }
    let whole = ungrouped(whole, decimal)?;
    if whole.is_empty() && fraction.unwrap_or_default().is_empty() {
        return None;
    }
    if let Some(power) = exponent.get(1..) {
        let power = power.strip_prefix(['+', '-']).unwrap_or(power);
        if power.is_empty() || !digits(power) {
            return None;
        }
    }
    let text = format!("{whole}.{}{exponent}", fraction.unwrap_or_default());
    let mut value: f64 = text.parse().ok().filter(|n: &f64| n.is_finite())?;
    if is_percent {
        value /= 100.0;
    }
    Some(Number { value: if negative { -value } else { value }, percent: is_percent, currency })
}

/// The digits of a whole number without the marks between thousands, which have to be in place.
fn ungrouped(whole: &str, decimal: char) -> Option<String> {
    let mark = whole.chars().find(|c| !c.is_ascii_digit());
    let Some(mark) = mark else { return Some(whole.to_string()) };
    let allowed = match decimal {
        ',' => matches!(mark, '.' | ' ' | '\u{a0}' | '\u{202f}' | '\''),
        _ => matches!(mark, ',' | ' ' | '\u{a0}' | '\u{202f}' | '\''),
    };
    let mut groups = whole.split(mark);
    let first = groups.next()?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let mut out = first.to_string();
    // Nobody writes a quantity as 0,125 to mean 125.
    let fits =
        allowed && (1..=3).contains(&first.len()) && digits(first) && !first.starts_with('0');
    for group in groups {
        if group.len() != 3 || !digits(group) {
            return None;
        }
        out.push_str(group);
    }
    fits.then_some(out)
}

pub fn boolean(text: &str) -> Option<bool> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("true") {
        return Some(true);
    }
    text.eq_ignore_ascii_case("false").then_some(false)
}

/// How the day, month and year of a date are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// Only one way to read it: `2027-01-31`, `31 Jan 2027`.
    Plainly,
    /// `03/04/2027`, which depends on what comes first.
    Numbers,
}

/// Reads a date, with a time or without one. A time zone is taken into account: the time is then UTC.
pub fn date(text: &str, order: Option<DateOrder>) -> Option<Date> {
    let (date, time) = split(text.trim());
    let (day, _) = day(date, order)?;
    let Some(time) = time else { return Some(day) };
    let (seconds, offset) = clock(time)?;
    if offset == 0 {
        return day.at(seconds);
    }
    let moved = i64::from(seconds) - i64::from(offset);
    let days = moved.div_euclid(86_400) as f64;
    Date::from_serial(day.serial() + days)?.at(moved.rem_euclid(86_400) as u32)
}

/// How the day in a text that reads as a date is written.
pub fn written(text: &str) -> Option<Written> {
    let date = split(text.trim()).0;
    let read = |order| day(date, Some(order)).map(|(_, written)| written);
    read(DateOrder::Dmy).or_else(|| read(DateOrder::Mdy))
}

/// Splits the date from its time, which starts after a `T` or a space and has a colon.
fn split(text: &str) -> (&str, Option<&str>) {
    let Some(colon) = text.find(':') else { return (text, None) };
    let Some(at) = text[..colon].rfind([' ', 'T', 't']) else { return (text, None) };
    (text[..at].trim_end_matches([' ', ',']), Some(&text[at + 1..]))
}

fn day(text: &str, order: Option<DateOrder>) -> Option<(Date, Written)> {
    let mut parts = [""; 3];
    let mut found = 0;
    for part in text.split([' ', '-', '/', '.', ',']).filter(|part| !part.is_empty()) {
        *parts.get_mut(found)? = part;
        found += 1;
    }
    if found != 3 {
        return None;
    }
    let number = |s: &str| -> Option<u32> {
        (s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
    };
    let year = |s: &str| match (s.len(), number(s)?) {
        (4, y) => Some(y),
        // As Excel reads them.
        (2, y) => Some(if y < 30 { 2000 + y } else { 1900 + y }),
        _ => None,
    };
    let short = |s: &str| number(s).filter(|_| s.len() <= 2);
    let [a, b, c] = parts;
    let plain = |y, m, d| Some((Date::from_ymd(y, m, d)?, Written::Plainly));
    if let Some(m) = month(b) {
        return plain(year(c)?, m, short(a)?);
    }
    if let Some(m) = month(a) {
        return plain(year(c)?, m, short(b)?);
    }
    if a.len() == 4 {
        return plain(number(a)?, short(b)?, short(c)?);
    }
    let (d, m) = match order? {
        DateOrder::Dmy => (a, b),
        DateOrder::Mdy => (b, a),
    };
    Some((Date::from_ymd(year(c)?, short(m)?, short(d)?)?, Written::Numbers))
}

fn month(text: &str) -> Option<u32> {
    const NAMES: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let lower = text.to_ascii_lowercase();
    let at = NAMES.iter().position(|name| *name == lower || name[..3] == lower)?;
    Some(at as u32 + 1)
}

/// Seconds after midnight, and how far the clock is ahead of UTC in seconds. Parts of a second are
/// left out, since a cell shows none.
fn clock(text: &str) -> Option<(u32, i32)> {
    let mut rest = text.trim();
    let mut offset = 0;
    if let Some(utc) = rest.strip_suffix(['Z', 'z']) {
        rest = utc;
    } else if let Some(utc) = rest.strip_suffix(" UTC") {
        rest = utc;
    } else if let Some(at) = rest.rfind(['+', '-']) {
        let digits: String = rest[at + 1..].chars().filter(|c| *c != ':').collect();
        let ok = matches!(digits.len(), 2 | 4) && digits.bytes().all(|b| b.is_ascii_digit());
        let n: i32 = ok.then(|| digits.parse().ok())??;
        let (hours, minutes) = if digits.len() == 2 { (n, 0) } else { (n / 100, n % 100) };
        if hours > 14 || minutes > 59 {
            return None;
        }
        offset = (hours * 3600 + minutes * 60) * if rest[at..].starts_with('-') { -1 } else { 1 };
        rest = rest[..at].trim_end();
    }
    let upper = rest.to_ascii_uppercase();
    let half = ["AM", "PM"].into_iter().find(|half| upper.ends_with(half));
    if half.is_some() {
        rest = rest[..rest.len() - 2].trim_end();
    }
    let mut parts = rest.split(':');
    let mut next = |most: u32| -> Option<Option<u32>> {
        let Some(part) = parts.next() else { return Some(None) };
        let ok = (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
        let n = ok.then(|| part.parse().ok())??;
        (n < most).then_some(Some(n))
    };
    let (mut hour, minute) = (next(24)??, next(60)??);
    let seconds = parts.next().unwrap_or("0");
    if parts.next().is_some() {
        return None;
    }
    let (seconds, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if seconds.is_empty() || seconds.len() > 2 || !digits(seconds) || !digits(fraction) {
        return None;
    }
    let second: u32 = seconds.parse().ok().filter(|s| *s < 60)?;
    if let Some(half) = half {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + if half == "PM" { 12 } else { 0 };
    }
    Some((hour * 3600 + minute * 60 + second, offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_people_and_systems_write_them() {
        for (text, value) in [
            ("1200", 1200.0),
            (" -1,200.50 ", -1200.5),
            ("$1,200", 1200.0),
            ("-$5", -5.0),
            ("$-5", -5.0),
            ("(35)", -35.0),
            ("12.5%", 0.125),
            ("1.2e9", 1.2e9),
            ("1.2E-3", 0.0012),
            (".5", 0.5),
            ("1 234 567", 1_234_567.0),
            ("0012", 12.0),
        ] {
            assert_eq!(number(text, '.').map(|n| n.value), Some(value), "{text}");
        }
        for bad in [
            "",
            "-",
            ".",
            "1,20",
            "12,34,567",
            "1.2.3",
            "1e",
            "abc",
            "1200x",
            "--5",
            "(-5)",
            "NaN",
            "inf",
            "1,234.5,6",
            "1e999",
            "5-3",
            "$",
            "%",
        ] {
            assert_eq!(number(bad, '.'), None, "{bad}");
        }
        assert_eq!(number("1.234,56", ',').unwrap().value, 1234.56);
        assert_eq!(number("0,5", ',').unwrap().value, 0.5);
        assert_eq!(number("1,234.56", ','), None);
    }

    #[test]
    fn dates_read_one_way_or_not_at_all() {
        use DateOrder::{Dmy, Mdy};
        let read = |text: &str, order| date(text, order).map(|d| d.to_string());
        for (text, order, value) in [
            ("2027-01-31", None, "2027-01-31"),
            ("2027/1/5", None, "2027-01-05"),
            ("2027-01-31 09:30", None, "2027-01-31T09:30:00"),
            ("2027-01-31T09:30:15.250Z", None, "2027-01-31T09:30:15"),
            ("2027-01-31T23:30:00-05:00", None, "2027-02-01T04:30:00"),
            ("2027-01-31 01:00:00+0530", None, "2027-01-30T19:30:00"),
            ("31 Jan 2027", None, "2027-01-31"),
            ("31-Jan-27", None, "2027-01-31"),
            ("January 31, 2027", None, "2027-01-31"),
            ("03/04/2027", Some(Dmy), "2027-04-03"),
            ("03/04/2027", Some(Mdy), "2027-03-04"),
            ("3.4.27 5:07 PM", Some(Dmy), "2027-04-03T17:07:00"),
            ("1/2/2027 12:00 am", Some(Mdy), "2027-01-02T00:00:00"),
        ] {
            assert_eq!(read(text, order).as_deref(), Some(value), "{text}");
        }
        for bad in [
            "03/04/2027",
            "2027-02-30",
            "2027",
            "12:30",
            "Jan 2027",
            "31 Foo 2027",
            "2027-01-31 25:00",
            "20270131",
            "1 2 3 4",
            "",
        ] {
            assert_eq!(read(bad, None), None, "{bad}");
        }
        assert_eq!(read("31/01/2027", Some(Mdy)), None);
    }

    #[test]
    fn a_value_that_does_not_fit_is_an_error_and_never_a_blank() {
        let reading = Reading { kind: DataType::Number, order: None, decimal: '.' };
        let empty = ["n/a".to_string()];
        assert_eq!(reading.read("12", &empty), Datum::Number(12.0));
        assert_eq!(reading.read(" ", &empty), Datum::Blank);
        assert_eq!(reading.read("N/A", &empty), Datum::Blank);
        assert_eq!(reading.read("unknown", &empty), Datum::Error(ErrorCode::Value));
    }
}
