//! Telling what the columns of a text file hold, from every row and not a sample. What is not certain
//! stays text and becomes a doubt for a person to settle.

use sheet_model::files::{DataType, DateOrder};
use sheet_model::{Date, ErrorCode};

use crate::text::{self, Written};

/// The examples kept of values that do not fit.
const EXAMPLES: usize = 3;

/// What a column seems to hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub kind: DataType,
    pub order: Option<DateOrder>,
    /// The number format the texts suggest: a percentage or an amount of money.
    pub format: Option<&'static str>,
    pub values: u64,
    pub blanks: u64,
    /// A few of its values, as the file writes them.
    pub examples: Vec<String>,
    /// What a person should settle, as a sentence. The column is text until then.
    pub doubt: Option<String>,
}

/// Looks at the values of one column, one after the other.
#[derive(Clone, Debug, Default)]
pub struct Inference {
    decimal: Option<char>,
    values: u64,
    blanks: u64,
    numbers: u64,
    booleans: u64,
    plain_dates: u64,
    day_first: u64,
    month_first: u64,
    /// Dates that read both ways, and as another day.
    either: Option<String>,
    /// Digits that are a code and not a quantity: a leading zero, or more than a number can hold.
    code: Option<String>,
    percents: u64,
    currency: Option<char>,
    /// Two amounts of money in different currencies.
    currencies: Option<(char, char)>,
    /// A number such as `1,250`, whose comma can stand between thousands or before a fraction, and
    /// whether another number shows which.
    comma: Option<String>,
    comma_settled: bool,
    /// Texts that are numbers only when the comma is a decimal mark, and the first of them.
    with_comma: u64,
    fraction: Option<String>,
    /// Whether a number such as `12.50` shows that the point stands before a fraction, and the first
    /// such as `1.234`, which does not.
    points: bool,
    lone_point: Option<String>,
    /// Whether another column of the file has decimal commas.
    comma_elsewhere: bool,
    not_numbers: Vec<(u64, String)>,
    not_dates: Vec<(u64, String)>,
    examples: Vec<String>,
}

impl Inference {
    /// `decimal` is the decimal mark, when someone has said which it is.
    pub fn new(decimal: Option<char>) -> Self {
        Self { decimal, ..Self::default() }
    }

    /// Lets the columns of one file settle for each other how its numbers are written. One such as
    /// `12.50` answers for all of them, unless another such as `12,5` says the opposite.
    pub fn settle_marks(columns: &mut [Self]) {
        let numeric = |c: &&Self| c.values > 0 && c.numbers + c.with_comma == c.values;
        let points = columns.iter().filter(numeric).any(|c| c.comma_settled || c.points);
        let commas = columns.iter().filter(numeric).any(|c| c.with_comma > 0);
        for column in columns {
            column.comma_settled |= points && !commas;
            column.comma_elsewhere = commas;
        }
    }

    pub fn see(&mut self, text: &str, empty: &[String]) {
        if text::is_empty(text, empty) {
            self.blanks += 1;
            return;
        }
        self.values += 1;
        let row = self.values + self.blanks;
        if self.examples.len() < EXAMPLES && !self.examples.iter().any(|e| e == text) {
            self.examples.push(cut(text));
        }
        match text::number(text, self.decimal.unwrap_or('.')) {
            Some(number) => {
                self.numbers += 1;
                self.percents += u64::from(number.percent);
                if let Some(sign) = number.currency {
                    let first = *self.currency.get_or_insert(sign);
                    if first != sign {
                        self.currencies.get_or_insert((first, sign));
                    }
                }
                if let Some((whole, fraction)) = text.split_once('.') {
                    let digits = |s: &str| s.bytes().filter(u8::is_ascii_digit).count();
                    let lone = digits(fraction) == 3
                        && (1..=3).contains(&digits(whole))
                        && !whole.contains(',')
                        && !whole
                            .trim_start_matches(|c: char| !c.is_ascii_digit())
                            .starts_with('0');
                    match lone {
                        true => drop(self.lone_point.get_or_insert_with(|| cut(text))),
                        false => self.points = true,
                    }
                }
                match text.matches(',').count() {
                    0 => {}
                    1 if !text.contains('.') => {
                        self.comma.get_or_insert_with(|| cut(text));
                    }
                    _ => self.comma_settled = true,
                }
                if self.code.is_none() && is_code(text) {
                    self.code = Some(cut(text));
                }
            }
            None => {
                note(&mut self.not_numbers, row, text);
                if self.decimal.is_none() && text::number(text, ',').is_some() {
                    self.with_comma += 1;
                    self.fraction.get_or_insert_with(|| cut(text));
                }
            }
        }
        // A plain number is never a date, and once a column holds something else neither is worth
        // looking for.
        if text.trim().bytes().all(|b| b.is_ascii_digit() || b == b'-')
            && !text.trim().contains('-')
        {
            note(&mut self.not_dates, row, text);
            return;
        }
        self.booleans += u64::from(text::boolean(text).is_some());
        match text::written(text) {
            None => note(&mut self.not_dates, row, text),
            Some(Written::Plainly) if text::date(text, None).is_some() => self.plain_dates += 1,
            Some(Written::Plainly) => note(&mut self.not_dates, row, text),
            Some(Written::Numbers) => {
                let day_first = text::date(text, Some(DateOrder::Dmy));
                let month_first = text::date(text, Some(DateOrder::Mdy));
                self.day_first += u64::from(day_first.is_some());
                self.month_first += u64::from(month_first.is_some());
                if day_first.is_none() && month_first.is_none() {
                    note(&mut self.not_dates, row, text);
                } else if day_first != month_first
                    && day_first.is_some()
                    && month_first.is_some()
                    && self.either.is_none()
                {
                    self.either = Some(cut(text));
                }
            }
        }
    }

    pub fn finish(self) -> Column {
        let (day, month) = (self.plain_dates + self.day_first, self.plain_dates + self.month_first);
        let all = |n: u64| n == self.values && n > 0;
        let mut out = Column {
            kind: DataType::Text,
            order: None,
            format: None,
            values: self.values,
            blanks: self.blanks,
            examples: self.examples,
            doubt: None,
        };
        let unsettled =
            self.comma.filter(|_| self.decimal.is_none() && !self.comma_settled && !self.points);
        if all(self.numbers) && self.code.is_none() {
            out.doubt = if self.percents > 0 && self.currency.is_some() {
                Some("it mixes percentages and amounts of money".into())
            } else if let Some((one, other)) = self.currencies {
                Some(format!("it mixes amounts in {one} and in {other}"))
            } else if self.percents > 0 && self.percents < self.values {
                Some("some of its numbers have a percent sign and others do not".into())
            } else if let Some(example) = self
                .lone_point
                .filter(|_| self.decimal.is_none() && self.comma_elsewhere && !self.points)
            {
                Some(format!(
                    "the point in numbers such as `{example}` can stand between thousands, as other \
                     numbers in the file have a decimal comma; set `decimal` to a comma, or choose number \
                     if it stands before a fraction"
                ))
            } else {
                unsettled.map(|example| {
                    format!(
                        "the comma in numbers such as `{example}` can stand between thousands or before a \
                         fraction; choose number if it stands between thousands, or set `decimal` to a comma"
                    )
                })
            };
            if out.doubt.is_none() {
                out.kind = DataType::Number;
                out.format = match self.currency {
                    _ if self.percents > 0 => Some("percent1"),
                    Some('$') => Some("currency2"),
                    _ => None,
                };
            }
        } else if self.with_comma > 0 && !self.points && all(self.numbers + self.with_comma) {
            out.doubt = Some(format!(
                "its numbers seem to have a decimal comma, such as `{}`; set `decimal` to a comma",
                self.fraction.unwrap_or_default()
            ));
        } else if all(self.numbers) {
            let code = self.code.unwrap_or_default();
            out.doubt = Some(format!(
                "it holds digits that look like codes, such as `{code}`, so they are kept as text; \
                 choose number if they are quantities"
            ));
        } else if all(self.booleans) {
            out.kind = DataType::Boolean;
        } else if all(day) && all(month) {
            if let Some(example) = self.either {
                out.doubt = Some(format!(
                    "its dates can be read day first or month first, such as `{example}`; choose date \
                     with the order dmy or mdy"
                ));
            } else {
                out.kind = DataType::Date;
                out.order = (self.day_first > 0).then_some(DateOrder::Dmy);
            }
        } else if all(day) || all(month) {
            out.kind = DataType::Date;
            out.order = Some(if all(day) { DateOrder::Dmy } else { DateOrder::Mdy });
        } else {
            // A few odd values among many numbers or dates are worth a question.
            let mostly = |n: u64| n * 10 >= self.values * 8 && n > 0;
            let (what, odd) = if mostly(self.numbers) {
                ("numbers", &self.not_numbers)
            } else if mostly(day.max(month)) {
                ("dates", &self.not_dates)
            } else {
                return out;
            };
            let odd: Vec<String> =
                odd.iter().map(|(row, text)| format!("`{text}` in row {row}")).collect();
            out.doubt = Some(format!(
                "most of it is {what}, but not {}; list the texts that mean nothing in `empty`, or keep \
                 it as text",
                odd.join(", ")
            ));
        }
        out
    }
}

/// Looks at the values of a column in a file that has types of its own, such as an Excel sheet.
#[derive(Clone, Debug, Default)]
pub struct Typed {
    texts: Inference,
    numbers: u64,
    dates: u64,
    booleans: u64,
    blanks: u64,
    /// Whole numbers past what a number holds exactly.
    long: Option<String>,
    examples: Vec<String>,
}

/// A value with the type its file gives it.
#[derive(Clone, Copy, Debug)]
pub enum Kept<'a> {
    Blank,
    Number(f64),
    Date(f64),
    Bool(bool),
    Text(&'a str),
    Error(ErrorCode),
}

impl Typed {
    pub fn see(&mut self, value: Kept, empty: &[String]) {
        let example = match value {
            Kept::Blank | Kept::Error(_) => {
                // An error stays one, whatever type the column gets.
                self.blanks += u64::from(matches!(value, Kept::Blank));
                return;
            }
            Kept::Text(text) => return self.texts.see(text, empty),
            Kept::Number(n) => {
                self.numbers += 1;
                if n.fract() == 0.0 && n.abs() >= 1e15 && self.long.is_none() {
                    self.long = Some(n.to_string());
                }
                (self.examples.len() < EXAMPLES).then(|| n.to_string())
            }
            Kept::Date(n) => {
                self.dates += 1;
                let date = || Date::from_serial(n).map(|d| d.to_string());
                (self.examples.len() < EXAMPLES).then(date).flatten()
            }
            Kept::Bool(b) => {
                self.booleans += 1;
                (self.examples.len() < EXAMPLES).then(|| b.to_string())
            }
        };
        self.examples.extend(example.filter(|e| !self.examples.contains(e)));
    }

    pub fn finish(self) -> Column {
        let typed = [
            (self.numbers, DataType::Number, "numbers"),
            (self.dates, DataType::Date, "dates"),
            (self.booleans, DataType::Boolean, "true and false"),
        ];
        let mut out = self.texts.finish();
        let texts = out.values;
        out.blanks += self.blanks;
        out.values += self.numbers + self.dates + self.booleans;
        let mut kinds = typed.iter().filter(|(n, ..)| *n > 0);
        let first = kinds.next();
        match (first, kinds.next(), texts) {
            (None, ..) => {
                // The file says these are texts, so a number among them is a question.
                if out.kind == DataType::Number {
                    out.kind = DataType::Text;
                    out.format = None;
                    out.doubt = Some(
                        "its numbers are stored as text; choose number to calculate with them"
                            .into(),
                    );
                }
                return out;
            }
            (Some((_, kind, _)), None, 0) => {
                (out.kind, out.order, out.format, out.doubt) = (*kind, None, None, None);
            }
            _ => {
                let mut what: Vec<&str> =
                    typed.iter().filter(|(n, ..)| *n > 0).map(|(_, _, what)| *what).collect();
                if texts > 0 {
                    what.push("text");
                }
                let odd = out.examples.first().map(|e| format!(", such as `{e}`"));
                (out.kind, out.order, out.format) = (DataType::Text, None, None);
                out.doubt = Some(format!(
                    "it mixes {}{}; list the texts that mean nothing in `empty`, or keep it as text",
                    what.join(" and "),
                    odd.unwrap_or_default()
                ));
            }
        }
        if let Some(long) = self.long.filter(|_| out.kind == DataType::Number) {
            out.kind = DataType::Text;
            out.doubt = Some(too_long(&long));
        }
        out.examples.splice(0..0, self.examples);
        out.examples.truncate(EXAMPLES);
        out
    }
}

/// The doubt about whole numbers past what a number holds exactly.
pub fn too_long(example: &str) -> String {
    format!(
        "it holds numbers too long to be kept exactly, such as `{example}`, so they are kept as text; \
         choose number if they are quantities"
    )
}

/// Digits that would lose something as a number, and phone numbers.
fn is_code(text: &str) -> bool {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('+') {
        let digits = rest.bytes().filter(u8::is_ascii_digit).count();
        return digits > 6 && !rest.contains(['.', ',', '%']);
    }
    let text = text.strip_prefix('-').unwrap_or(text);
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    digits && (text.len() > 15 || text.len() > 1 && text.starts_with('0'))
}

fn note(list: &mut Vec<(u64, String)>, row: u64, text: &str) {
    if list.len() < EXAMPLES && !list.iter().any(|(_, seen)| seen == text) {
        list.push((row, cut(text)));
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(60) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn infer(values: &[&str]) -> Column {
        let mut column = Inference::new(None);
        for value in values {
            column.see(value, &[]);
        }
        column.finish()
    }

    #[test]
    fn columns_that_are_certain_get_their_type() {
        for (values, kind, order) in [
            (&["1", "2.5", ""][..], DataType::Number, None),
            (&["true", "FALSE"], DataType::Boolean, None),
            (&["2027-01-31", "2027-02-01"], DataType::Date, None),
            (&["31/01/2027", "03/04/2027"], DataType::Date, Some(DateOrder::Dmy)),
            (&["01/31/2027", "03/04/2027"], DataType::Date, Some(DateOrder::Mdy)),
            (&["North", "South", "7"], DataType::Text, None),
            (&["", ""], DataType::Text, None),
        ] {
            let column = infer(values);
            assert_eq!(
                (column.kind, column.order, &column.doubt),
                (kind, order, &None),
                "{values:?}"
            );
        }
        assert_eq!(infer(&["5%", "12.5%"]).format, Some("percent1"));
        assert_eq!(infer(&["$5", "$1,200.00"]).format, Some("currency2"));
        assert_eq!(infer(&["", "x", ""]).blanks, 2);
    }

    #[test]
    fn numbers_that_read_two_ways_are_a_question() {
        let doubt = |values: &[&str], says: &str| {
            let column = infer(values);
            assert_eq!(column.kind, DataType::Text, "{values:?}");
            let doubt = column.doubt.unwrap_or_default();
            assert!(doubt.contains(says), "{values:?}: {doubt}");
        };
        doubt(&["1,250", "980"], "`1,250` can stand between thousands");
        doubt(&["0,125", "1,250"], "decimal comma, such as `0,125`");
        doubt(&["12,5", "7"], "decimal comma, such as `12,5`");
        doubt(&["$5", "€7"], "amounts in $ and in €");
        doubt(&["5%", "12"], "some of its numbers have a percent sign");
        doubt(&["+441632960123", "+441632960124"], "codes, such as `+441632960123`");
        doubt(&["-1234567890123456789"], "codes");
        for certain in [&["1,250.5", "980"][..], &["1,250", "1,250,000"], &["+5", "-12"]] {
            assert_eq!(infer(certain).kind, DataType::Number, "{certain:?}");
        }
        assert_eq!(infer(&["€7", "€9"]).format, None);
        let file = |columns: [&[&str]; 2]| {
            let mut seen = columns.map(|values| {
                let mut column = Inference::new(None);
                values.iter().for_each(|v| column.see(v, &[]));
                column
            });
            Inference::settle_marks(&mut seen);
            seen.map(|column| column.finish().doubt.is_some())
        };
        assert_eq!(file([&["1,250"], &["1.5"]]), [false, false]);
        assert_eq!(file([&["1,250"], &["1.234"]]), [true, false]);
        assert_eq!(file([&["1.234", "2.500"], &["1,5"]]), [true, true]);
        assert_eq!(file([&["1,250"], &["1,5"]]), [true, true]);
        // Words with a number among them say nothing about the file.
        assert_eq!(file([&["1.234"], &["1,5", "north"]]), [false, false]);
    }

    #[test]
    fn a_file_with_types_keeps_them() {
        let infer = |values: &[Kept]| {
            let mut column = Typed::default();
            values.iter().for_each(|value| column.see(*value, &["n/a".into()]));
            column.finish()
        };
        use Kept::*;
        assert_eq!(infer(&[Number(1.0), Blank, Number(2.0)]).kind, DataType::Number);
        assert_eq!(infer(&[Number(1.0), Text("N/A")]).kind, DataType::Number);
        assert_eq!(infer(&[Date(46_388.0)]).examples, ["2027-01-01"]);
        assert_eq!(infer(&[Text("2027-01-01")]).kind, DataType::Date);
        for (values, why) in [
            (&[Text("1"), Text("2")][..], "stored as text"),
            (&[Number(1.0), Text("many")], "mixes numbers and text, such as `many`"),
            (&[Number(1.0), Date(46_388.0)], "mixes numbers and dates"),
            (&[Number(1e17)], "too long"),
        ] {
            let column = infer(values);
            assert_eq!(column.kind, DataType::Text, "{values:?}");
            assert!(column.doubt.as_ref().unwrap().contains(why), "{:?}", column.doubt);
        }
    }

    #[test]
    fn what_is_not_certain_stays_text_with_a_question() {
        for (values, why) in [
            (&["03/04/2027", "05/06/2027"][..], "day first or month first"),
            (&["00123", "04567"], "codes"),
            (&["1", "2", "3", "4", "5", "6", "7", "8", "n/a"], "`n/a` in row 9"),
            (&["1234567890123456789"], "codes"),
        ] {
            let column = infer(values);
            assert_eq!(column.kind, DataType::Text, "{values:?}");
            assert!(column.doubt.as_ref().unwrap().contains(why), "{:?}", column.doubt);
        }
        // Dates that contradict each other fit neither order.
        assert_eq!(infer(&["31/01/2027", "01/31/2027"]).kind, DataType::Text);
    }
}
