//! Links that cells hold: a web address, a mail address, or `#` and a place in the workbook.

use crate::cells::{CellLine, Content};
use crate::formula::enclosed_len;
use crate::{CellStyle, Color};

/// How a cell that leads somewhere looks, over its role and under its own formatting. `LINK` in
/// `grid/src/theme.ts` says the same.
pub fn look() -> CellStyle {
    CellStyle { underline: Some(true), color: Some(Color::token("accent")), ..CellStyle::default() }
}

/// What opens in a browser. A link to a file or to a program is never opened.
const OPENS: [&str; 3] = ["https://", "http://", "mailto:"];

/// How a formula that shows a link starts. Only an address that stands in it as text is known here.
const CALL: &str = "=HYPERLINK(";

/// The longest address that Excel takes.
pub const LONGEST: usize = 2079;

/// Whether an address can be followed: on the web, to a mailbox, or in the workbook.
pub fn is_link(to: &str) -> bool {
    let lower = to.get(..8.min(to.len())).unwrap_or_default().to_ascii_lowercase();
    let rest = |start: &str| to.len() > start.len();
    to.len() <= LONGEST
        && !to.contains(|c: char| c.is_whitespace() || c.is_control())
        && (to.starts_with('#') && to.len() > 1
            || OPENS.iter().any(|start| lower.starts_with(start) && rest(start)))
}

/// The address that a person means by what they type for a link: `tea.example` is on the web,
/// `mail@tea.example` is a mailbox and `Plan!B4` a place in the workbook. None when it is no address.
pub fn typed(text: &str) -> Option<String> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let whole = if text.starts_with('#') || OPENS.iter().any(|start| lower.starts_with(start)) {
        text.to_string()
    } else if is_mailbox(text) {
        format!("mailto:{text}")
    } else if text.contains('!') || text.parse::<crate::CellRange>().is_ok() {
        format!("#{text}")
    } else if is_host(text.split(['/', '?', '#']).next().unwrap_or_default()) {
        format!("https://{text}")
    } else {
        return None;
    };
    let whole = kept(&whole);
    is_link(&whole).then_some(whole)
}

/// An address as a cell's line holds it, where a space would end it.
pub fn kept(address: &str) -> String {
    let address = address.trim();
    let lower = address.to_ascii_lowercase();
    let scheme = OPENS.iter().find(|start| lower.starts_with(**start)).copied().unwrap_or("");
    let mut out = scheme.to_string();
    for c in address[scheme.len()..].chars() {
        match c {
            ' ' => out.push_str("%20"),
            c if c.is_whitespace() || c.is_control() => {
                let mut bytes = [0; 4];
                let bytes = c.encode_utf8(&mut bytes).bytes();
                bytes.for_each(|byte| out.push_str(&format!("%{byte:02X}")));
            }
            c => out.push(c),
        }
    }
    out
}

/// The address that a text is, when it is nothing else. `tea.example` alone stays a text, since a
/// name such as `plan.final` looks the same.
pub fn in_text(text: &str) -> Option<String> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let is_web = ["https://", "http://", "www."].iter().any(|start| lower.starts_with(start));
    if text.contains(char::is_whitespace) || !is_web && !is_mailbox(text) {
        return None;
    }
    let host = lower.trim_start_matches("https://").trim_start_matches("http://");
    if is_web && !host.starts_with(|c: char| c.is_alphanumeric() || c == '[') {
        return None;
    }
    typed(text)
}

/// Where a cell leads: its own link, the address it holds as text, or the one its `HYPERLINK` names.
pub fn of(line: &CellLine) -> Option<String> {
    if let Some(own) = &line.link {
        return is_link(own).then(|| own.clone());
    }
    match &line.content {
        Content::Text(text) => in_text(text),
        Content::Formula(formula) => {
            let start = formula.get(..CALL.len())?;
            let to = formula[CALL.len()..].trim_start();
            if !start.eq_ignore_ascii_case(CALL) || !to.starts_with('"') {
                return None;
            }
            typed(&to[1..enclosed_len(to)? - 1].replace("\"\"", "\""))
        }
        _ => None,
    }
}

fn is_mailbox(text: &str) -> bool {
    let Some((name, host)) = text.split_once('@') else { return false };
    let plain = |c: char| c.is_alphanumeric() || "._%+-'".contains(c);
    !name.is_empty() && name.chars().all(plain) && is_host(host)
}

/// Whether it reads as a site: names with dots between them, the last one of letters.
fn is_host(text: &str) -> bool {
    let (host, port) = text.split_once(':').unwrap_or((text, "80"));
    let mut names = host.split('.');
    let last = names.next_back().unwrap_or_default();
    let is_name = |name: &str| {
        !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    };
    let mut others = names.peekable();
    port.parse::<u16>().is_ok()
        && others.peek().is_some()
        && others.all(is_name)
        && last.chars().count() >= 2
        && last.chars().all(char::is_alphabetic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_person_types_becomes_an_address() {
        for (text, to) in [
            ("tea.example", "https://tea.example"),
            (" https://tea.example/a b ", "https://tea.example/a%20b"),
            ("tea.example/menu?x=1#top", "https://tea.example/menu?x=1#top"),
            ("mail@tea.example", "mailto:mail@tea.example"),
            ("Plan!B4", "#Plan!B4"),
            ("'My plan'!B4:C5", "#'My%20plan'!B4:C5"),
            ("B4", "#B4"),
            ("HTTP://Tea.example", "http://Tea.example"),
        ] {
            assert_eq!(typed(text).as_deref(), Some(to), "{text}");
        }
        let none = ["", "tea", "javascript:alert(1)", "file:///etc/hosts", "https://", "#", "1.5"];
        for text in none.into_iter().chain(["data:text/html,x", "C:\\plan.xlsx", "a b.example"]) {
            assert_eq!(typed(text), None, "{text}");
        }
        assert!(!is_link(&format!("https://{}", "a".repeat(LONGEST))));
    }

    #[test]
    fn a_text_or_a_formula_is_a_link_when_it_says_so() {
        let text = |text: &str| of(&CellLine::new(Content::Text(text.into())));
        assert_eq!(text("www.tea.example").as_deref(), Some("https://www.tea.example"));
        assert_eq!(text("mail@tea.example").as_deref(), Some("mailto:mail@tea.example"));
        assert_eq!(text("https://tea.example/a").as_deref(), Some("https://tea.example/a"));
        for plain in ["plan.final", "see https://tea.example", "https://", "@tea.example", "B4"] {
            assert_eq!(text(plain), None, "{plain}");
        }
        let formula = |text: &str| of(&CellLine::new(Content::Formula(text.into())));
        let shown = formula("=hyperlink( \"https://tea.example/a,b\", \"Menu\")");
        assert_eq!(shown.as_deref(), Some("https://tea.example/a,b"));
        assert_eq!(formula("=HYPERLINK(A1)"), None);
        assert_eq!(formula("=HYPERLINK(\"javascript:x\")"), None);
        assert_eq!(formula("=SUM(A1)"), None);
        assert_eq!(formula("=é"), None);
        let own = |link: &str| {
            of(&CellLine { link: Some(link.into()), ..CellLine::new(Content::Number(1.0)) })
        };
        assert_eq!(own("#Plan!B4").as_deref(), Some("#Plan!B4"));
        assert_eq!(own("javascript:x"), None);
    }
}
