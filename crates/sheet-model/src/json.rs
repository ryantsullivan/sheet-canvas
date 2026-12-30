//! Writing JSON for people and for git: two-space indents, and one line for an object that fits and
//! for a list of plain values that fits.

use std::collections::HashSet;
use std::fmt;

use serde::de::{DeserializeOwned, Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

const WIDTH: usize = 100;

/// The text of a file that holds a value. When `previous`, the file as it is now, already says the
/// same, it is kept as it was typed.
pub fn write_json(value: &Value, previous: Option<&str>) -> String {
    let same = |text: &&str| {
        let text = text.trim_start_matches('\u{feff}');
        serde_json::from_str::<Value>(text).is_ok_and(|old| old == *value)
    };
    match previous.filter(same) {
        Some(text) => text.to_string(),
        None => layout(value, previous),
    }
}

/// The text of a file that holds a file type, or an error when JSON cannot hold it.
pub(crate) fn file_text(
    value: &impl Serialize,
    previous: Option<&str>,
) -> serde_json::Result<String> {
    Ok(layout(&serde_json::to_value(value)?, previous))
}

/// The text, with its final newline, and with the line ends and byte order mark that the file has
/// now.
fn layout(value: &Value, previous: Option<&str>) -> String {
    let mut out = String::new();
    write(value, 0, 0, true, &mut out);
    out.push('\n');
    let previous = previous.unwrap_or_default();
    if previous.contains("\r\n") {
        out = out.replace('\n', "\r\n");
    }
    if previous.starts_with('\u{feff}') {
        out.insert(0, '\u{feff}');
    }
    out
}

/// Reads a file's text into a type. A field that is there twice is an error: only one of them could
/// be kept.
pub fn read_json<T: DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str::<OneOfEach>(text)?;
    serde_json::from_str(text)
}

/// Any JSON value in which no object has a field twice.
struct OneOfEach;

impl<'de> Deserialize<'de> for OneOfEach {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for OneOfEach {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Self, A::Error> {
        while items.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self, A::Error> {
        let mut seen = HashSet::new();
        while let Some(key) = fields.next_key::<String>()? {
            if seen.contains(&key) {
                return Err(A::Error::custom(format!("the field `{key}` is there twice")));
            }
            seen.insert(key);
            fields.next_value::<Self>()?;
        }
        Ok(self)
    }
}

/// Writes one value. `used` is how much of the line is taken before it.
fn write(value: &Value, depth: usize, used: usize, open: bool, out: &mut String) {
    let items: Vec<(String, &Value)> = match value {
        Value::Array(items) => items.iter().map(|item| (String::new(), item)).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(key, item)| (format!("{}: ", Value::from(key.as_str())), item))
            .collect(),
        plain => return out.push_str(&plain_text(plain)),
    };
    let (start, end) = if value.is_array() { ('[', ']') } else { ('{', '}') };
    if items.is_empty() {
        out.extend([start, end]);
        return;
    }
    // One more for the comma after it.
    if !open
        && let Some(line) = one_line(value)
        && used + line.chars().count() < WIDTH
    {
        out.push_str(&line);
        return;
    }
    out.push(start);
    for (i, (key, item)) in items.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        let indent = 2 * (depth + 1);
        out.extend(std::iter::repeat_n(' ', indent));
        out.push_str(key);
        write(item, depth + 1, indent + key.chars().count(), false, out);
    }
    out.push('\n');
    out.extend(std::iter::repeat_n(' ', 2 * depth));
    out.push(end);
}

/// A value without line breaks, or none when it holds several objects, or a list of several
/// lists, which read better with a line for each.
fn one_line(value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => {
            let nested = items.iter().any(|v| v.is_array() || v.is_object());
            if nested && items.len() > 1 {
                return None;
            }
            let parts: Option<Vec<String>> = items.iter().map(one_line).collect();
            Some(format!("[{}]", parts?.join(", ")))
        }
        Value::Object(fields) if fields.is_empty() => Some("{}".into()),
        Value::Object(fields) if fields.values().filter(|v| v.is_object()).count() > 1 => None,
        Value::Object(fields) => {
            let parts: Option<Vec<String>> = fields
                .iter()
                .map(|(key, item)| {
                    Some(format!("{}: {}", Value::from(key.as_str()), one_line(item)?))
                })
                .collect();
            Some(format!("{{ {} }}", parts?.join(", ")))
        }
        plain => Some(plain_text(plain)),
    }
}

/// A plain value. A whole number has no `.0`, however it was held.
fn plain_text(value: &Value) -> String {
    match value.as_f64() {
        Some(n) if value.is_f64() && n.fract() == 0.0 && n.abs() < 1e15 => (n as i64).to_string(),
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_fits_stays_on_one_line() {
        let value = json!({
            "version": 1, "size": 180.0, "rate": 0.5, "none": [], "rows": [["Year", 2027, null], []],
            "place": { "cell": "F1", "at": { "x": 1 } }, "long": ["x".repeat(60), "y".repeat(40)],
        });
        let expected = format!(
            r#"{{
  "version": 1,
  "size": 180,
  "rate": 0.5,
  "none": [],
  "rows": [
    ["Year", 2027, null],
    []
  ],
  "place": {{ "cell": "F1", "at": {{ "x": 1 }} }},
  "long": [
    "{}",
    "{}"
  ]
}}
"#,
            "x".repeat(60),
            "y".repeat(40)
        );
        assert_eq!(write_json(&value, None), expected);
        let typed = value.to_string();
        assert_eq!(write_json(&value, Some(&typed)), typed);
        assert_eq!(write_json(&value, Some("{}")), expected);
        let windows = write_json(&value, Some("\u{feff}{}\r\n"));
        assert_eq!(windows, format!("\u{feff}{}", expected.replace('\n', "\r\n")));
    }
}
