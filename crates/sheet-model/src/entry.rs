//! What a person types in a cell, and how a cell reads when they go to change it.
//!
//! `1,200`, `12%`, `$5` and `31 Jan 2027` become numbers and dates, as in Excel. What is shown for a
//! cell always reads back as the same content.

use crate::cells::Content;
use crate::numfmt::NumberFormat;
use crate::{CellValue, Date, ErrorCode};

/// What typed text stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub content: Content,
    /// The number format the text suggests, as an Excel code, for a cell that has none.
    pub format: Option<String>,
}

/// What reading a date needs to know about the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locale {
    /// The year of a date typed without one.
    pub year: u32,
    /// Whether `3/4` is the third of April and not the fourth of March.
    pub day_first: bool,
    /// Whether 3,5 is three and a half. Cells show 3.5 all the same, so what reads in that way counts first.
    pub decimal_comma: bool,
}

const MONTHS: [&str; 12] = [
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

/// The seconds of a day.
const DAY: u32 = 86_400;

/// Reads what was typed in a cell that has this number format.
pub fn read(text: &str, format: Option<&NumberFormat>, locale: Locale) -> Entry {
    let plain = |content| Entry { content, format: None };
    if text.is_empty() {
        return plain(Content::Blank);
    }
    if let Some(text) = text.strip_prefix('\'') {
        return plain(Content::Text(text.into()));
    }
    if format.is_some_and(NumberFormat::is_text) {
        return plain(Content::Text(text.into()));
    }
    let bare = text.trim();
    if bare.len() > 1 && bare.starts_with('=') {
        return plain(Content::Formula(bare.to_string()));
    }
    let upper = bare.to_ascii_uppercase();
    match upper.as_str() {
        "TRUE" => return plain(Content::Bool(true)),
        "FALSE" => return plain(Content::Bool(false)),
        _ => {}
    }
    if let Some(error) = ErrorCode::parse(&upper) {
        return plain(Content::Error(error));
    }
    // Of an amount, `1.100 €` is over a thousand, as nobody has a tenth of a cent.
    let whole = || {
        let signs: Vec<char> = CURRENCIES.iter().filter_map(|own| own.0.chars().next()).collect();
        let plain = bare.replace(&signs[..], "");
        let plain = plain.trim().trim_start_matches(['-', '+']).trim_start();
        let thousands = thousands(plain).filter(|_| locale.decimal_comma)?;
        number(&bare.replace(plain, &thousands)).filter(|(_, format)| format.is_some())
    };
    let swapped = || {
        let turn = |c| match c {
            ',' => '.',
            '.' => ',',
            c => c,
        };
        let text: String = bare.chars().map(turn).collect();
        number(&text).filter(|_| locale.decimal_comma)
    };
    if let Some((mut n, code)) = whole().or_else(|| number(bare)).or_else(swapped) {
        // In a cell of percentages 12 means 12%, and 0.12 does as well.
        let percent = format.is_some_and(NumberFormat::is_percent);
        if percent && n.abs() >= 1.0 && !bare.contains('%') {
            n = format!("{n}e-2").parse().unwrap_or(n / 100.0);
        }
        return Entry { content: Content::Number(n), format: code.map(str::to_string) };
    }
    if let Some((date, format)) = date(bare, locale) {
        return Entry { content: Content::Date(date), format };
    }
    if let Some((seconds, with_seconds)) = time(bare).or_else(|| duration(bare)) {
        let half = upper.ends_with('M');
        let format = match (seconds < DAY, half, with_seconds) {
            (false, _, false) => "[h]:mm",
            (false, _, true) => "[h]:mm:ss",
            (true, true, false) => "h:mm AM/PM",
            (true, true, true) => "h:mm:ss AM/PM",
            (true, false, false) => "h:mm",
            (true, false, true) => "h:mm:ss",
        };
        return Entry {
            content: Content::Number(f64::from(seconds) / f64::from(DAY)),
            format: Some(format.to_string()),
        };
    }
    plain(Content::Text(text.into()))
}

/// A cell as a person would type it.
pub fn show(content: &Content, format: Option<&NumberFormat>) -> String {
    match content {
        Content::Blank => String::new(),
        Content::Formula(formula) => formula.clone(),
        Content::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Content::Error(error) => error.as_str().into(),
        Content::Date(date) => date.to_string(),
        Content::Number(n) => {
            if format.is_some_and(NumberFormat::is_percent) {
                // Moving the point in the text keeps every digit.
                let by_hundred: f64 = format!("{n}e2").parse().unwrap_or(n * 100.0);
                return format!("{}%", digits(by_hundred));
            }
            if let Some(time) = format.and_then(|format| clock(*n, format)) {
                return time;
            }
            let day = format.is_some_and(NumberFormat::is_date).then(|| Date::from_serial(*n));
            match day.flatten().filter(|day| day.serial() == *n) {
                Some(day) => day.to_string(),
                None => digits(*n),
            }
        }
        Content::Text(text) => {
            let as_typed = format.is_some_and(NumberFormat::is_text) && !text.is_empty();
            let reads_back = || {
                // Any year and order tell whether it would be taken for a date.
                let entry = read(
                    text,
                    format,
                    Locale { year: 2024, day_first: false, decimal_comma: false },
                );
                let other = read(
                    text,
                    format,
                    Locale { year: 2024, day_first: true, decimal_comma: false },
                );
                let comma = Locale { year: 2024, day_first: true, decimal_comma: true };
                let third = read(text, format, comma);
                [entry, other, third]
                    .iter()
                    .all(|read| matches!(&read.content, Content::Text(read) if **read == **text))
            };
            if !text.starts_with('\'') && (as_typed || reads_back()) {
                text.to_string()
            } else {
                format!("'{text}")
            }
        }
    }
}

/// A time of day or a duration as it is typed, in a cell that shows no more than that. None for one with
/// parts of a second, which would not read back the same.
fn clock(n: f64, format: &NumberFormat) -> Option<String> {
    if !format.is_time() || !(0.0..MOST_HOURS / 24.0).contains(&n) {
        return None;
    }
    let seconds = (n * f64::from(DAY)).round() as u32;
    if f64::from(seconds) / f64::from(DAY) != n {
        return None;
    }
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let half = format.is_half_day() && h < 24;
    let hour = if half { (h + 11) % 12 + 1 } else { h };
    let rest = if s > 0 || format.has_seconds() { format!(":{s:02}") } else { String::new() };
    let end = match (half, h < 12) {
        (false, _) => "",
        (true, true) => " AM",
        (true, false) => " PM",
    };
    Some(format!("{hour}:{m:02}{rest}{end}"))
}

/// The day or the time that a cell holds, as a number. None for a cell that holds neither.
fn moment(content: &Content, format: Option<&NumberFormat>) -> Option<f64> {
    match content {
        Content::Date(date) => Some(date.serial()),
        Content::Number(n) if format.is_some_and(NumberFormat::is_date) => Some(*n),
        _ => None,
    }
}

/// Whether a cell holds a day or a time, as it shows in this format.
pub fn is_moment(content: &Content, format: Option<&NumberFormat>) -> bool {
    moment(content, format).is_some()
}

/// A day or a time as it shows, where typing just that would give the same one. A month alone would not,
/// and neither would a day before its month where the person writes the month first.
pub fn moment_shown(content: &Content, format: &NumberFormat, locale: Locale) -> Option<String> {
    let serial = moment(content, Some(format))?;
    let text = format.show(&CellValue::Number(serial)).text;
    let read = read(&text, Some(format), locale).content;
    (moment(&read, Some(format)) == Some(serial)).then_some(text)
}

/// What a cell with a day or a time holds once a person types this, as [`show`] gives it, which keeps the
/// cell's format. None unless the cell then shows just what was typed, so that nothing else changes: not the
/// year that a text leaves out, and not a day into a number. A day may also be typed as the files have it.
/// `was` is what the cell holds: where only `30` shows of a year, it stays in the same century.
pub fn moment_typed(
    text: &str,
    was: &Content,
    format: &NumberFormat,
    locale: Locale,
) -> Option<String> {
    let content = read(text, Some(format), locale).content;
    let shown = format.show(&CellValue::Number(moment(&content, Some(format))?)).text;
    let input = show(&content, Some(format));
    let is_day = matches!(content, Content::Date(_));
    let year = |content| Some(Date::from_serial(moment(content, Some(format))?)?.ymd().0);
    let is_same_century = || match (year(was), year(&content)) {
        (Some(was), Some(now)) => was / 100 == now / 100 || shown.contains(&now.to_string()),
        _ => true,
    };
    let shows = plain(&shown) == plain(text) && is_same_century();
    (shows || is_day && format.is_day() && input == text).then_some(input)
}

/// A text in small letters, without the zeros that its numbers start with: `05` is `5`.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut in_number = false;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        let follows = chars.peek().is_some_and(char::is_ascii_digit);
        if c == '0' && !in_number && follows {
            continue;
        }
        in_number = c.is_ascii_digit();
        out.extend(c.to_lowercase());
    }
    out
}

/// A number with every digit it needs to read back the same.
fn digits(n: f64) -> String {
    if n != 0.0 && !(1e-6..1e15).contains(&n.abs()) { format!("{n:E}") } else { n.to_string() }
}

/// `1.234.567` without its points, which stand between thousands where decimals have a comma. None for
/// anything else.
pub fn thousands(text: &str) -> Option<String> {
    let text = text.trim();
    let mut groups = text.strip_prefix(['-', '+']).unwrap_or(text).split('.');
    let is_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let first = groups.next()?;
    let mut rest = groups.peekable();
    let fits = (1..=3).contains(&first.len())
        && !first.starts_with('0')
        && is_digits(first)
        && rest.peek().is_some()
        && rest.all(|part| part.len() == 3 && is_digits(part));
    fits.then(|| text.replace('.', ""))
}

/// The signs of money that can be typed, and how an amount shows without cents and with them.
const CURRENCIES: [(&str, &str, &str); 3] = [
    ("$", "$#,##0", "$#,##0.00"),
    ("€", "[$€] #,##0", "[$€] #,##0.00"),
    ("£", "[$£]#,##0", "[$£]#,##0.00"),
];

/// The sign of money that a typed amount has, by the format that it suggests.
pub fn sign_of(entry: &Entry) -> Option<&'static str> {
    let code = entry.format.as_deref()?;
    CURRENCIES.iter().find(|own| own.1 == code || own.2 == code).map(|own| own.0)
}

/// `1200`, `-1,200.50`, `(300)`, `$5`, `12%` or `1.2e9`, with the format it is typed in.
fn number(text: &str) -> Option<(f64, Option<&'static str>)> {
    let mut rest = text;
    let mut negative = false;
    let bracketed = rest.strip_prefix('(').and_then(|rest| rest.strip_suffix(')'));
    if let Some(inner) = bracketed {
        (rest, negative) = (inner.trim(), true);
    }
    let mut signed = negative;
    let mut money = None;
    loop {
        let sign = CURRENCIES.iter().find(|own| money.is_none() && rest.starts_with(own.0));
        if let Some(own) = sign {
            (rest, money) = (rest[own.0.len()..].trim_start(), Some(own));
        } else if let Some(after) = rest.strip_prefix(['-', '+']).filter(|_| !signed) {
            negative = rest.starts_with('-');
            (rest, signed) = (after.trim_start(), true);
        } else {
            break;
        }
    }
    // As it is written in most of Europe: `20 €`.
    if let Some(before) = rest.strip_suffix('€').filter(|_| money.is_none()) {
        (rest, money) = (before.trim_end(), Some(&CURRENCIES[1]));
    }
    let percent = rest.strip_suffix('%');
    if let Some(before) = percent {
        rest = before.trim_end();
    }
    if percent.is_some() && money.is_some() {
        return None;
    }
    let (mantissa, power) = match rest.find(['e', 'E']) {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or_default();
    let grouped = whole.contains(',');
    let fits = all_digits(first)
        && fraction.is_none_or(all_digits)
        && (!whole.is_empty() || fraction.is_some_and(|f| !f.is_empty()))
        && (!grouped || (1..=3).contains(&first.len()))
        && groups.all(|group| group.len() == 3 && all_digits(group));
    let power = match power {
        None => 0i32,
        Some(power) => {
            let digits = power.strip_prefix(['-', '+']).unwrap_or(power);
            if digits.is_empty() || !all_digits(digits) {
                return None;
            }
            power.parse().ok()?
        }
    };
    if !fits {
        return None;
    }
    let sign = if negative { "-" } else { "" };
    let power = if percent.is_some() { power - 2 } else { power };
    let plain = format!("{sign}{}.{}e{power}", whole.replace(',', ""), fraction.unwrap_or("0"));
    let n: f64 = plain.parse().ok().filter(|n: &f64| n.is_finite())?;
    let decimals = fraction.is_some_and(|f| !f.is_empty());
    let format = if percent.is_some() {
        match fraction.map_or(0, str::len) {
            0 => Some("0%"),
            1 => Some("0.0%"),
            _ => Some("0.00%"),
        }
    } else if let Some((_, whole, cents)) = money {
        Some(if decimals { *cents } else { *whole })
    } else if rest.contains(['e', 'E']) {
        Some("0.00E+00")
    } else if grouped {
        Some(if decimals { "#,##0.00" } else { "#,##0" })
    } else {
        None
    };
    Some((if n == 0.0 { 0.0 } else { n }, format))
}

/// A date in the ways people write one, with a time after it or not, and the format that it is typed in.
/// The way the files write a date has none, as it is what a cell without a format shows.
fn date(text: &str, locale: Locale) -> Option<(Date, Option<String>)> {
    if let Ok(date) = text.parse() {
        return Some((date, None));
    }
    // A time after the date: `2027-01-31 9:30`.
    let after = text.char_indices().filter(|(_, c)| *c == ' ' || *c == 'T');
    for (at, _) in after {
        if let (Some((day, format)), Some((seconds, with_seconds))) =
            (day(text[..at].trim_end_matches(','), locale), time(&text[at + 1..]))
        {
            let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
            let half = text.trim_end().to_ascii_uppercase().ends_with('M');
            let format = format.map(|day| {
                let clock = if with_seconds { "h:mm:ss" } else { "h:mm" };
                format!("{day} {clock}{}", if half { " AM/PM" } else { "" })
            });
            return Some((format!("{day}T{h:02}:{m:02}:{s:02}").parse().ok()?, format));
        }
    }
    let (day, format) = day(text, locale)?;
    Some((day.parse().ok()?, format))
}

/// A day as the files write it, and the format that it is typed in.
fn day(text: &str, locale: Locale) -> Option<(String, Option<String>)> {
    let separators = [' ', '-', '/', '.', ','];
    let parts: Vec<&str> = text.split(separators).filter(|part| !part.is_empty()).collect();
    // Two marks in a row are not a date, apart from a comma and a space.
    if text.starts_with(separators) || text.ends_with(separators) || parts.len() > 3 {
        return None;
    }
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let number =
        |part: &str| (digits(part) && part.len() <= 4).then(|| part.parse().ok()).flatten();
    let month = |part: &str| -> Option<u32> {
        let part = part.to_ascii_lowercase();
        let whole = |name: &str| name == part || part.len() == 3 && name.starts_with(&part);
        let at =
            MONTHS.iter().position(|name| whole(name) || part == "sept" && *name == "september");
        at.map(|at| at as u32 + 1)
    };
    let year = |part: &str| -> Option<u32> {
        let n: u32 = number(part)?;
        match part.len() {
            // As in Excel: 29 is 2029 and 30 is 1930.
            2 => Some(if n < 30 { 2000 + n } else { 1900 + n }),
            4 => Some(n),
            _ => None,
        }
    };
    let short = |part: &str| number(part).filter(|_| part.len() <= 2);
    let write = |y: u32, m: u32, d: u32, format: Option<String>| {
        Some((format!("{y:04}-{m:02}-{d:02}"), format))
    };
    if let Some(name) = parts.iter().find(|part| month(part).is_some()) {
        let m = month(name)?;
        let mmm = if name.len() > 3 && !name.eq_ignore_ascii_case("sept") { "mmmm" } else { "mmm" };
        return match parts[..] {
            [first, y] if month(first).is_some() && y.len() == 4 => {
                write(year(y)?, m, 1, Some(format!("{mmm} yyyy")))
            }
            [first, d] if month(first).is_some() => {
                write(locale.year, m, short(d)?, Some(format!("{mmm} d")))
            }
            [d, last] if month(last).is_some() => {
                write(locale.year, m, short(d)?, Some(format!("d {mmm}")))
            }
            [first, d, y] if month(first).is_some() => {
                write(year(y)?, m, short(d)?, Some(format!("{mmm} d, yyyy")))
            }
            [d, middle, y] if month(middle).is_some() => {
                let between = if text.contains('-') { '-' } else { ' ' };
                let format = format!("d{between}{mmm}{between}yyyy");
                write(year(y)?, m, short(d)?, Some(format))
            }
            _ => None,
        };
    }
    // Numbers alone are a date only with slashes, or with hyphens and a year.
    let one = |mark: char| text.matches(mark).count() + 1 == parts.len() && !text.contains(' ');
    if let [d, m, y] = parts[..]
        && one('.')
        && locale.day_first
        && y.len() == 4
    {
        return write(year(y)?, short(m)?, short(d)?, Some("d.m.yyyy".into()));
    }
    if !(one('/') || one('-') && parts.len() == 3) {
        return None;
    }
    let mark = if one('/') { '/' } else { '-' };
    let (order, shown) = if locale.day_first { ([1, 0], ['d', 'm']) } else { ([0, 1], ['m', 'd']) };
    let shown = format!("{}{mark}{}", shown[0], shown[1]);
    match parts[..] {
        [y, m, d] if y.len() == 4 => write(year(y)?, short(m)?, short(d)?, None),
        [a, b, y] => {
            let day = [short(a)?, short(b)?];
            write(year(y)?, day[order[0]], day[order[1]], Some(format!("{shown}{mark}yyyy")))
        }
        [a, b] => {
            let day = [short(a)?, short(b)?];
            write(locale.year, day[order[0]], day[order[1]], Some(shown))
        }
        _ => None,
    }
}

/// Seconds after midnight for `9:30`, `14:05:10` or `9:30 PM`, and whether seconds were typed.
fn time(text: &str) -> Option<(u32, bool)> {
    let upper = text.trim().to_ascii_uppercase();
    let (clock, half) = match (upper.strip_suffix("AM"), upper.strip_suffix("PM")) {
        (Some(clock), _) => (clock.trim_end(), Some(0)),
        (_, Some(clock)) => (clock.trim_end(), Some(12)),
        _ => (upper.as_str(), None),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    if !(2..=3).contains(&parts.len()) || parts[1..].iter().any(|part| part.len() != 2) {
        return None;
    }
    let read = |part: &str| -> Option<u32> {
        let digits = (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok()).flatten()
    };
    let (mut h, m) = (read(parts[0])?, read(parts[1])?);
    let s = parts.get(2).map_or(Some(0), |s| read(s))?;
    if let Some(add) = half {
        if !(1..=12).contains(&h) {
            return None;
        }
        h = h % 12 + add;
    }
    (h < 24 && m < 60 && s < 60).then_some((h * 3600 + m * 60 + s, parts.len() == 3))
}

/// The hours of the longest duration that is read, as in Excel.
const MOST_HOURS: f64 = 10_000.0;

/// Seconds for a duration of a day or more, such as `26:30`, and whether seconds were typed.
fn duration(text: &str) -> Option<(u32, bool)> {
    let parts: Vec<&str> = text.split(':').collect();
    let read = |part: &str, most: usize| -> Option<u32> {
        let digits = (2..=most).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok()).flatten()
    };
    let (h, m, s) = match parts[..] {
        [h, m] => (read(h, 4)?, read(m, 2)?, 0),
        [h, m, s] => (read(h, 4)?, read(m, 2)?, read(s, 2)?),
        _ => return None,
    };
    (h >= 24 && m < 60 && s < 60).then_some((h * 3600 + m * 60 + s, parts.len() == 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Locale = Locale { year: 2026, day_first: false, decimal_comma: false };

    fn typed(text: &str) -> (Content, Option<String>) {
        let entry = read(text, None, HERE);
        (entry.content, entry.format)
    }

    #[test]
    fn numbers_are_read_as_people_type_them() {
        for (text, n, format) in [
            ("1200", 1200.0, None),
            (" 1,200 ", 1200.0, Some("#,##0")),
            ("-1,234,567.5", -1_234_567.5, Some("#,##0.00")),
            ("(300)", -300.0, None),
            ("($1,200.50)", -1200.5, Some("$#,##0.00")),
            ("$5", 5.0, Some("$#,##0")),
            ("€20", 20.0, Some("[$€] #,##0")),
            ("-€1,200.50", -1200.5, Some("[$€] #,##0.00")),
            ("20 €", 20.0, Some("[$€] #,##0")),
            ("£20.5", 20.5, Some("[$£]#,##0.00")),
            ("-$5", -5.0, Some("$#,##0")),
            ("$-5", -5.0, Some("$#,##0")),
            ("12%", 0.12, Some("0%")),
            ("12.3%", 0.123, Some("0.0%")),
            ("-0.25 %", -0.0025, Some("0.00%")),
            (".5", 0.5, None),
            ("5.", 5.0, None),
            ("1.2e9", 1.2e9, Some("0.00E+00")),
        ] {
            assert_eq!(typed(text), (Content::Number(n), format.map(str::to_string)), "{text}");
        }
        for text in [
            "1,20", "1,2345", ",5", "12 units", "--5", "1e", "$", "%", ".", "()", "(-5)", "1.2.3",
            "$5%", "1e999", "+",
        ] {
            assert_eq!(typed(text).0, Content::Text(text.into()), "{text}");
        }
    }

    #[test]
    fn dates_and_times_are_read_as_people_type_them() {
        for (text, date, format) in [
            ("2027-01-31", "2027-01-31", None),
            ("2027-1-5", "2027-01-05", None),
            ("1/31/2027", "2027-01-31", Some("m/d/yyyy")),
            ("1/31/27", "2027-01-31", Some("m/d/yyyy")),
            ("1-31-2027", "2027-01-31", Some("m-d-yyyy")),
            ("3/4", "2026-03-04", Some("m/d")),
            ("31 Jan 2027", "2027-01-31", Some("d mmm yyyy")),
            ("31-Jan-27", "2027-01-31", Some("d-mmm-yyyy")),
            ("Jan 31, 2027", "2027-01-31", Some("mmm d, yyyy")),
            ("january 5", "2026-01-05", Some("mmmm d")),
            ("5 Sept", "2026-09-05", Some("d mmm")),
            ("2027-01-31 9:30", "2027-01-31T09:30:00", None),
            ("1/31/2027 9:30 PM", "2027-01-31T21:30:00", Some("m/d/yyyy h:mm AM/PM")),
            ("1/31/2027 14:05:10", "2027-01-31T14:05:10", Some("m/d/yyyy h:mm:ss")),
            ("2027-01-31T09:30:00", "2027-01-31T09:30:00", None),
        ] {
            let date = Content::Date(date.parse().unwrap());
            assert_eq!(typed(text), (date, format.map(str::to_string)), "{text}");
            if let Some(format) = format {
                assert!(NumberFormat::parse(format).unwrap().is_date(), "{format}");
            }
        }
        let there = Locale { day_first: true, ..HERE };
        let date = Content::Date("2026-04-03".parse().unwrap());
        let there = read("3/4", None, there);
        assert_eq!((there.content, there.format.as_deref()), (date, Some("d/m")));
        let month = Content::Date("2027-03-01".parse().unwrap());
        assert_eq!(typed("Mar 2027"), (month, Some("mmm yyyy".into())));
        assert_eq!(typed("9:30"), (Content::Number(9.5 / 24.0), Some("h:mm".into())));
        assert_eq!(typed("12:00 AM"), (Content::Number(0.0), Some("h:mm AM/PM".into())));
        assert_eq!(typed("26:30"), (Content::Number(26.5 / 24.0), Some("[h]:mm".into())));
        for text in [
            "2/30/2027",
            "13/13/2027",
            "1-2",
            "555-1234",
            "1.2.2027",
            "Mar",
            "May I",
            "Q1 2027",
            "FY 2027",
            "10:75",
            "24:00 PM",
            "26:3",
            "10000:00",
            "2027/",
            "1//2",
            "2027-01-31 noon",
        ] {
            assert_eq!(typed(text).0, Content::Text(text.into()), "{text}");
        }
    }

    #[test]
    fn everything_else_keeps_what_was_typed() {
        assert_eq!(typed("").0, Content::Blank);
        assert_eq!(typed(" =A1+1").0, Content::Formula("=A1+1".into()));
        assert_eq!(typed("=").0, Content::Text("=".into()));
        assert_eq!(typed("true").0, Content::Bool(true));
        assert_eq!(typed("#n/a").0, Content::Error(ErrorCode::parse("#N/A").unwrap()));
        assert_eq!(typed("'007").0, Content::Text("007".into()));
        assert_eq!(typed(" two  words ").0, Content::Text(" two  words ".into()));
        let text = NumberFormat::parse("@").unwrap();
        assert_eq!(read("007", Some(&text), HERE).content, Content::Text("007".into()));
        let percent = NumberFormat::parse("0.0%").unwrap();
        for (typed, n) in [("12", 0.12), ("0.12", 0.12), ("12%", 0.12), ("0.5%", 0.005)] {
            assert_eq!(read(typed, Some(&percent), HERE).content, Content::Number(n), "{typed}");
        }
    }

    #[test]
    fn what_is_shown_reads_back_the_same() {
        let formats = [None, Some("0.0%"), Some("@"), Some("yyyy-mm-dd"), Some("#,##0")];
        let formats = formats.map(|code| code.map(|code| NumberFormat::parse(code).unwrap()));
        let mut contents: Vec<Content> = [
            0.0,
            1200.0,
            -0.1,
            0.07,
            0.29,
            1.0 / 3.0,
            1e21,
            1.5e-9,
            123456789.123,
            46053.0,
            5.7e-5,
        ]
        .map(Content::Number)
        .into();
        contents.extend(
            ["Bikes", "007", "12%", "=A1", "'quoted", "", "TRUE", "3/4", "13/4/2027", " x "]
                .map(|text| Content::Text(text.into())),
        );
        contents.push(Content::Bool(true));
        contents.push(Content::Error(ErrorCode::parse("#DIV/0!").unwrap()));
        contents.push(Content::Formula("=B4*2".into()));
        contents.push(Content::Date("2027-01-31T09:30:00".parse().unwrap()));
        for format in &formats {
            let text = format.as_ref().is_some_and(NumberFormat::is_text);
            for content in contents.iter().filter(|c| !text || matches!(c, Content::Text(_))) {
                let shown = show(content, format.as_ref());
                let back = read(&shown, format.as_ref(), HERE).content;
                let same = match (&back, content) {
                    (Content::Date(date), Content::Number(n)) => date.serial() == *n,
                    _ => back == *content,
                };
                assert!(same, "{content:?} shows as {shown} and reads as {back:?}");
            }
        }
        assert_eq!(show(&Content::Number(0.123), formats[1].as_ref()), "12.3%");
    }

    #[test]
    fn a_time_reads_as_it_is_typed() {
        for (n, code, text) in [
            (9.25 / 24.0, "h:mm", "9:15"),
            (14.5 / 24.0, "h:mm AM/PM", "2:30 PM"),
            (0.0, "h:mm AM/PM", "12:00 AM"),
            (33_315.0 / 86_400.0, "h:mm", "9:15:15"),
            (9.25 / 24.0, "h:mm:ss", "9:15:00"),
            (26.5 / 24.0, "[h]:mm", "26:30"),
            (330.0 / 86_400.0, "[mm]:ss", "0:05:30"),
            // A part of a second would not read back the same.
            (0.1234, "h:mm", "0.1234"),
            (-0.5, "[h]:mm", "-0.5"),
            (1.5, "0.00", "1.5"),
        ] {
            let format = NumberFormat::parse(code).unwrap();
            assert_eq!(show(&Content::Number(n), Some(&format)), text, "{code}");
            assert_eq!(read(text, Some(&format), HERE).content, Content::Number(n), "{text}");
        }
    }

    #[test]
    fn a_decimal_comma_is_read_where_the_person_writes_one() {
        let there = Locale { day_first: true, decimal_comma: true, ..HERE };
        let n = |text: &str| match read(text, None, there).content {
            Content::Number(n) => Some(n),
            _ => None,
        };
        assert_eq!(n("3,5"), Some(3.5));
        assert_eq!(n("1.234,50"), Some(1234.5));
        assert_eq!(n("-12,5%"), Some(-0.125));
        assert_eq!(n("€3,50"), Some(3.5));
        assert_eq!(n("3,50 €"), Some(3.5));
        // An amount has no tenths of a cent. A plain number may be what a cell shows.
        assert_eq!(
            (n("1.100 €"), n("€12.500"), n("-€1.100")),
            (Some(1100.0), Some(12500.0), Some(-1100.0))
        );
        assert_eq!((n("€1.10"), n("€0.500"), n("1.125")), (Some(1.1), Some(0.5), Some(1.125)));
        assert_eq!(thousands("-1.234.567").as_deref(), Some("-1234567"));
        for other in ["1.25", "0.125", "1234.567", "1.234.5", "12", "a.123"] {
            assert_eq!(thousands(other), None, "{other}");
        }
        // As a cell shows it.
        assert_eq!((n("1,234.5"), n("3.5"), n("1,234")), (Some(1234.5), Some(3.5), Some(1234.0)));
        assert!(matches!(read("3,5", None, HERE).content, Content::Text(_)));
        let day = read("31.12.2026", None, there);
        assert_eq!(show(&day.content, None), "2026-12-31");
        assert_eq!(day.format.as_deref(), Some("d.m.yyyy"));
    }

    #[test]
    fn a_day_or_a_time_is_as_it_shows_where_that_says_which_it_is() {
        let march = Content::Date("2026-03-14".parse().unwrap());
        let old = Content::Date("2020-03-14".parse().unwrap());
        let morning = Content::Number(9.25 / 24.0);
        let day_first = Locale { day_first: true, ..HERE };
        for (content, code, locale, text) in [
            (&march, "yyyy-mm-dd", HERE, Some("2026-03-14")),
            (&march, "m/d/yyyy", HERE, Some("3/14/2026")),
            (&march, "mmm d", HERE, Some("Mar 14")),
            (&march, "mmm yyyy", HERE, None),
            (&march, "dddd", HERE, None),
            (&march, "m/d/yyyy", day_first, None),
            // Another year than the one that is meant without one.
            (&old, "mmm d", HERE, None),
            (&morning, "h:mm", HERE, Some("9:15")),
            (&morning, "h:mm AM/PM", HERE, Some("9:15 AM")),
            (&Content::Number(1.5), "[h]:mm", HERE, Some("36:00")),
        ] {
            let format = NumberFormat::parse(code).unwrap();
            assert!(is_moment(content, Some(&format)));
            assert_eq!(moment_shown(content, &format, locale).as_deref(), text, "{code}");
        }
        assert!(!is_moment(&morning, None) && !is_moment(&Content::Text("9:15".into()), None));
    }

    #[test]
    fn typing_over_a_day_or_a_time_gives_one_that_shows_as_typed_or_nothing() {
        for (code, text, input) in [
            ("m/d/yyyy", "4/14/2026", Some("2026-04-14")),
            ("m/d/yyyy", "04/05/2026", Some("2026-04-05")),
            ("mmm yyyy", "2026-02-01", Some("2026-02-01")),
            ("mmm d", "mar 15", Some("2026-03-15")),
            ("m/d/yyyy", "3/14/1930", Some("1930-03-14")),
            ("m/d/yy", "3/14/28", Some("2028-03-14")),
            // Read as 1930.
            ("m/d/yy", "3/14/30", None),
            ("m/d/yyyy", "3142026", None),
            ("m/d/yyyy", "99/14/2026", None),
            ("m/d/yyyy", "9:15", None),
            ("m/d/yyyy", "march", None),
            // The year, the day and the time would be others than before.
            ("m/d/yyyy", "3/14", None),
            ("d mmm yyyy", "Mar 2026", None),
            ("m/d/yyyy h:mm", "1/5/2026", None),
            // Read as the 1st of February.
            ("dd/mm/yyyy", "02/01/2026", None),
            // A day of March, which shows as the month of this year.
            ("mmm-yy", "Mar-27", None),
            ("h:mm", "945", None),
            ("h:mm", "9/15", None),
            ("h:mm", "9:15:30", None),
            ("h:mm AM/PM", "9:15", None),
            ("mm:ss", "05:30", None),
        ] {
            let format = NumberFormat::parse(code).unwrap();
            let was = Content::Date("2029-03-14".parse().unwrap());
            assert_eq!(
                moment_typed(text, &was, &format, HERE).as_deref(),
                input,
                "{text} in {code}"
            );
        }
        for (code, text, n) in [("h:mm", "9:45", 9.75), ("h:mm AM/PM", "9:45 pm", 21.75)] {
            let format = NumberFormat::parse(code).unwrap();
            let typed = moment_typed(text, &Content::Number(0.5), &format, HERE).unwrap();
            assert_eq!(read(&typed, Some(&format), HERE).content, Content::Number(n / 24.0));
        }
    }
}
