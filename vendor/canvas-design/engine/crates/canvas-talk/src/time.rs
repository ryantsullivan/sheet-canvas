//! Times as the files have them: RFC 3339, in UTC.

/// Milliseconds since 1970 in RFC 3339, in UTC.
pub fn time_of(millis: u64) -> String {
    let secs = millis / 1000;
    let (y, m, d) = date_of((secs / 86_400) as i64);
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3600, rem % 3600 / 60, rem % 60);
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{:03}Z", millis % 1000)
}

/// Read an RFC 3339 time, with any precision and offset, as milliseconds since 1970.
pub fn millis(time: &str) -> Option<u64> {
    let number = |from: usize, to: usize| -> Option<i64> {
        let digits = time.get(from..to)?;
        digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse().ok())?
    };
    let (y, m, d) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let seconds = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
    let rest = time.get(19..)?;
    let end = rest.find(['Z', 'z', '+', '-'])?;
    let (fraction, offset) = rest.split_at(end);
    let fraction = fraction.trim_start_matches('.');
    let fraction = fraction.get(..fraction.len().min(3))?;
    let fraction: i64 = format!("{fraction:0<3}").parse().ok()?;
    let offset = match offset.split_at(1) {
        ("+" | "-", at) => {
            let (hours, minutes) = at.split_once(':')?;
            let at = hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60;
            if offset.starts_with('-') { -at } else { at }
        }
        _ => 0,
    };
    let days = day_of(y, m, d);
    u64::try_from((days * 86_400 + seconds - offset) * 1000 + fraction).ok()
}

// Calendar days as numbers (Howard Hinnant's algorithms).

fn day_of(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    y.div_euclid(400) * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn date_of(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, doy - (153 * mp + 2) / 5 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_as_they_are_written() {
        for at in [0, 951_782_400_123, 1_798_000_000_999] {
            assert_eq!(millis(&time_of(at)), Some(at));
        }
        assert_eq!(time_of(951_782_400_123), "2000-02-29T00:00:00.123Z");
        assert_eq!(millis("2000-02-29T02:00:00+02:00"), Some(951_782_400_000));
        assert_eq!(millis("2000-02-28T23:30:00.5-00:30"), Some(951_782_400_500));
        assert_eq!(millis("2000-02-29T00:00:00.123456Z"), Some(951_782_400_123));
        for wrong in ["", "yesterday", "2000-02-29", "2000-02-29T00:00:00", "2000-02-29T00:00:00+é"]
        {
            assert_eq!(millis(wrong), None, "{wrong}");
        }
    }
}
