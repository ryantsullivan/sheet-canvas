//! What has to be known about a query before it is sent to DuckDB.

/// Why a text cannot be sent as one query. DuckDB's shell reads line by line, so a second statement or a quote
/// that never ends would not stay inside the statement around it.
pub fn whole(sql: &str) -> Result<(), &'static str> {
    let bytes = sql.as_bytes();
    let (mut at, mut words) = (0, false);
    while at < bytes.len() {
        let rest = &sql[at..];
        let first = bytes[at];
        let len = if rest.starts_with("--") {
            rest.find(['\n', '\r']).unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            comment(rest).ok_or("A comment in this query never ends.")?
        } else if first == b'\'' || first == b'"' {
            let escapes = first == b'\'' && at > 0 && is_e(bytes, at - 1);
            words = true;
            quoted(rest, escapes).ok_or("A quote in this query never ends.")?
        } else if first == b'$' && (at == 0 || !in_word(bytes[at - 1])) {
            words = true;
            match fence(rest) {
                Some(fence) => {
                    let after = &rest[fence.len()..];
                    let end = after.find(fence).ok_or("A quote in this query never ends.")?;
                    2 * fence.len() + end
                }
                None => 1,
            }
        } else if first == b';' {
            return Err("A step is one query, and this text holds a semicolon.");
        } else if first == 0 {
            return Err("This query holds a character that cannot be sent.");
        } else {
            words |= !first.is_ascii_whitespace();
            rest.chars().next().map_or(1, char::len_utf8)
        };
        at += len;
    }
    if words { Ok(()) } else { Err("This step has no query yet.") }
}

fn in_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || !b.is_ascii()
}

/// Whether the byte at `at` is the `E` of a string with escapes, and not the end of a word.
fn is_e(bytes: &[u8], at: usize) -> bool {
    matches!(bytes[at], b'e' | b'E') && (at == 0 || !in_word(bytes[at - 1]))
}

fn quoted(rest: &str, escapes: bool) -> Option<usize> {
    let bytes = rest.as_bytes();
    let (end, mut at) = (bytes[0], 1);
    while at < bytes.len() {
        if escapes && bytes[at] == b'\\' {
            at += 2;
        } else if bytes[at] != end {
            at += 1;
        } else if bytes.get(at + 1) == Some(&end) {
            at += 2;
        } else {
            return Some(at + 1);
        }
    }
    None
}

/// Comments in comments count.
fn comment(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let (mut depth, mut at) = (0, 0);
    while at < bytes.len() {
        if bytes[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if bytes[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return Some(at);
            }
        } else {
            at += 1;
        }
    }
    None
}

/// The `$tag$` that `rest` starts with.
fn fence(rest: &str) -> Option<&str> {
    let end = rest[1..].find('$')? + 1;
    let tag = &rest[1..end];
    let named = tag.bytes().all(in_word) && !tag.starts_with(|c: char| c.is_ascii_digit());
    named.then(|| &rest[..=end])
}

/// A name in SQL.
pub fn name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A text in SQL, on one line whatever it holds.
pub fn text(text: &str) -> String {
    let mut out = String::from("E'");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("''"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::whole;

    #[test]
    fn takes_one_query() {
        for sql in [
            "select ';' as \";\" -- ;",
            "select 'it''s;'",
            r"select E'a\';'",
            "select $$;$$, $a$ ; $$ $a$",
            "/* ; /* ; */ */ select $1",
            "select a$b, 'é' from ü",
            "select case'\\' when 'a' then 1 end",
        ] {
            assert_eq!(whole(sql), Ok(()), "{sql}");
        }
    }

    #[test]
    fn refuses_what_would_not_stay_inside() {
        for sql in [
            "select 1;\n.shell ls",
            "select 1; select 2",
            "select 'a",
            "select \"a",
            "select /* a",
            "select $$a",
            r"select E'a\'",
            r"select 'a\'; select 2",
            "",
            " -- only a comment",
        ] {
            assert!(whole(sql).is_err(), "{sql}");
        }
    }
}
