//! Dates as cells hold them: a calendar date, with a time of day or without one, and never a time
//! zone. Excel counts them in days (the 1900 system), and so do calculations.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A date from 1900-03-01, the first day whose number is right in Excel, to 9999-12-31.
/// In JSON it is its text, such as `"2027-01-31"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Date {
    /// Days, as Excel counts them.
    days: u32,
    /// Seconds after midnight, or none for a date without a time.
    seconds: Option<u32>,
}

const FIRST_DAY: u32 = 61;
const LAST_DAY: u32 = 2_958_465;
const DAY_SECONDS: f64 = 86_400.0;

impl Date {
    /// The number a calculation uses for this date.
    pub fn serial(self) -> f64 {
        f64::from(self.days) + f64::from(self.seconds.unwrap_or(0)) / DAY_SECONDS
    }

    /// The date a number stands for, to the nearest second. It has a time only when the number has
    /// a fraction.
    pub fn from_serial(serial: f64) -> Option<Self> {
        if !(f64::from(FIRST_DAY)..f64::from(LAST_DAY + 1)).contains(&serial) {
            return None;
        }
        let days = serial.floor();
        let seconds = ((serial - days) * DAY_SECONDS).round() as u32;
        let (days, seconds) = match seconds {
            86_400 => (days as u32 + 1, 0),
            s => (days as u32, s),
        };
        (days <= LAST_DAY)
            .then_some(Self { days, seconds: (serial.fract() != 0.0).then_some(seconds) })
    }

    pub fn has_time(self) -> bool {
        self.seconds.is_some()
    }

    /// The day this year, month and day name, or none when the calendar does not have it.
    pub fn from_ymd(year: u32, month: u32, day: u32) -> Option<Self> {
        if !(1900..=9999).contains(&year) || !(1..=12).contains(&month) || day == 0 {
            return None;
        }
        let days = day_number(year, month, day);
        // A day the month does not have, such as 30 February, comes back as another date.
        let real = (FIRST_DAY..=LAST_DAY).contains(&days) && calendar(days) == (year, month, day);
        real.then_some(Self { days, seconds: None })
    }

    /// The same day at a time, in seconds after midnight.
    pub fn at(self, seconds: u32) -> Option<Self> {
        (seconds < 86_400).then_some(Self { seconds: Some(seconds), ..self })
    }

    /// The year, month and day.
    pub fn ymd(self) -> (u32, u32, u32) {
        calendar(self.days)
    }
}

/// Days from 1899-12-30, which is day 0 for every date from March 1900 on.
fn day_number(year: u32, month: u32, day: u32) -> u32 {
    // Count years from March, so the leap day comes last.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day;
    days - 693_900
}

pub(crate) fn calendar(days: u32) -> (u32, u32, u32) {
    let z = days + 693_899;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + u32::from(month <= 2), month, day)
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (y, m, d) = calendar(self.days);
        write!(f, "{y:04}-{m:02}-{d:02}")?;
        if let Some(s) = self.seconds {
            write!(f, "T{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is not a date from 1900-03-01 on, such as `2027-01-31` or `2027-01-31T09:30:00`")]
pub struct DateError(String);

impl FromStr for Date {
    type Err = DateError;

    fn from_str(s: &str) -> Result<Self, DateError> {
        let read = || {
            let (date, time) = match s.split_once('T') {
                Some((date, time)) => (date, Some(time)),
                None => (s, None),
            };
            let [year, month, day] = numbers(date, '-', [4, 2, 2])?;
            let day = Self::from_ymd(year, month, day)?;
            let seconds = match time {
                None => None,
                Some(time) => {
                    let [h, m, s] = numbers(time, ':', [2, 2, 2])?;
                    (h < 24 && m < 60 && s < 60).then_some(())?;
                    Some(h * 3600 + m * 60 + s)
                }
            };
            Some(Self { seconds, ..day })
        };
        read().ok_or_else(|| DateError(s.to_string()))
    }
}

impl From<Date> for String {
    fn from(date: Date) -> Self {
        date.to_string()
    }
}

impl TryFrom<String> for Date {
    type Error = DateError;
    fn try_from(text: String) -> Result<Self, DateError> {
        text.parse()
    }
}

/// Three numbers of set lengths, such as `2027-01-31`.
fn numbers(text: &str, separator: char, lengths: [usize; 3]) -> Option<[u32; 3]> {
    let mut out = [0; 3];
    let mut parts = text.split(separator);
    for (n, length) in out.iter_mut().zip(lengths) {
        let part = parts.next()?;
        if part.len() != length || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *n = part.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_have_excels_numbers() {
        for (text, serial) in [
            ("1900-03-01", 61.0),
            ("2000-02-29", 36_585.0),
            ("2027-01-01", 46_388.0),
            ("9999-12-31", 2_958_465.0),
            ("2027-01-01T18:00:00", 46_388.75),
            ("2027-01-01T00:00:00", 46_388.0),
        ] {
            let date: Date = text.parse().unwrap();
            assert_eq!(date.serial(), serial, "{text}");
            assert_eq!(date.to_string(), text);
        }
    }

    #[test]
    fn every_day_round_trips() {
        for days in FIRST_DAY..=LAST_DAY {
            let (y, m, d) = calendar(days);
            assert_eq!(day_number(y, m, d), days);
        }
    }

    #[test]
    fn numbers_become_dates() {
        let text = |n| Date::from_serial(n).map(|d| d.to_string());
        assert_eq!(text(46_388.0).unwrap(), "2027-01-01");
        assert_eq!(text(46_388.75).unwrap(), "2027-01-01T18:00:00");
        assert_eq!(text(46_388.999_999_9).unwrap(), "2027-01-02T00:00:00");
        assert_eq!(text(60.0), None);
        assert_eq!(text(f64::NAN), None);
    }

    #[test]
    fn other_text_is_not_a_date() {
        for bad in [
            "2027-02-29",
            "2027-13-01",
            "2027-1-1",
            "1900-02-28",
            "2027-01-01T24:00:00",
            "2027-01-01T09:30",
            "2027-01-01Z",
            "2027-01-01-01",
            "0000-01-01",
            "2027-00-10",
        ] {
            assert!(bad.parse::<Date>().is_err(), "{bad}");
        }
    }
}
