//! Lines in which a script such as Arabic or Hindi stands beside another. There a letter can become several
//! pictures and several letters one, and `usvg` gives up on filling in what a font lacks as soon as the two
//! fonts count differently. So such a line begins with the font of that script, and every part of it that the
//! first font of the scene lacks names the font that has it.

use std::{borrow::Cow, rc::Rc};

/// Says nothing and takes no room.
pub(crate) const LEAD: char = '\u{2060}';

/// Whether a letter is of a script that is not written with one picture for each letter.
fn is_joined(letter: char) -> bool {
    matches!(letter,
        '\u{600}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{a8e0}'..='\u{a8ff}' | '\u{aa60}'..='\u{aa7f}'
        | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// The drawing with fonts named in such lines. `font` names the one for a letter, by the `font-family` that
/// holds there, unless that has it. `same` says whether a font it named is also the one for another letter.
/// `lost` hears of the letters of a second script of this kind in one line, which `usvg` cannot draw beside
/// the first.
pub(crate) fn named<'a>(
    svg: &'a str,
    font: impl Fn(&str, char) -> Option<String>,
    same: impl Fn(&str, &str, char) -> bool,
    lost: impl Fn(char),
) -> Cow<'a, str> {
    if !svg.contains(is_joined) {
        return svg.into();
    }
    let mut out = String::with_capacity(svg.len() + 512);
    let mut families = Families::default();
    let mut rest = svg;
    while let Some(from) = rest.find("<text") {
        let end = rest[from..].find("</text>").map_or(rest.len(), |end| from + end);
        out.push_str(&rest[..from]);
        pieces(&rest[..from]).for_each(|piece| families.pass(piece));
        for line in lines(&rest[from..end]) {
            write(line, &mut families, &font, &same, &lost, &mut out);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out.into()
}

/// The `font-family` of every element that is open.
#[derive(Default)]
struct Families(Vec<Rc<str>>);

impl Families {
    fn pass(&mut self, tag: &str) {
        if tag.starts_with("</") {
            self.0.pop();
        } else if is_element(tag) && !tag.ends_with("/>") {
            self.0.push(family(tag).map_or_else(|| self.now(), Into::into));
        }
    }

    fn now(&self) -> Rc<str> {
        self.0.last().cloned().unwrap_or_default()
    }
}

/// Not words, a comment or an instruction.
fn is_element(tag: &str) -> bool {
    tag.strip_prefix('<').is_some_and(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// The families that a tag names, in its style or else in its attribute.
fn family(tag: &str) -> Option<String> {
    let value = |name: &str| {
        let rest = &tag[tag.find(&format!(" {name}="))? + name.len() + 2..];
        let quote = rest.chars().next()?;
        let value = rest[1..].split(quote).next()?;
        Some(value.replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'"))
    };
    let styled = value("style").and_then(|style| {
        let mut all = style.split(';').filter_map(|one| one.split_once(':'));
        all.find(|(name, _)| name.trim() == "font-family").map(|(_, value)| value.to_string())
    });
    styled.or_else(|| value("font-family"))
}

/// A text cut where a place is named, since what follows is laid out by itself.
fn lines(text: &str) -> Vec<&str> {
    let mut cuts = vec![0];
    for (at, _) in text.match_indices("<tspan") {
        let tag = &text[at..at + text[at..].find('>').unwrap_or_default()];
        if tag.contains(" x=") || tag.contains(" y=") {
            cuts.push(at);
        }
    }
    cuts.push(text.len());
    cuts.windows(2).map(|cut| &text[cut[0]..cut[1]]).collect()
}

fn write(
    line: &str,
    families: &mut Families,
    font: impl Fn(&str, char) -> Option<String>,
    same: impl Fn(&str, &str, char) -> bool,
    lost: impl Fn(char),
    out: &mut String,
) {
    let all: Vec<(&str, Rc<str>)> = pieces(line)
        .map(|piece| {
            families.pass(piece);
            (piece, families.now())
        })
        .collect();
    let words = || all.iter().filter(|(piece, _)| !piece.starts_with('<'));
    if !words().any(|(piece, _)| piece.contains(is_joined)) {
        return out.push_str(line);
    }
    // Without one, the font that the line begins in has that script itself.
    let mut leads = words().find_map(|(piece, family)| {
        piece.chars().filter(|&letter| is_joined(letter)).find_map(|letter| font(family, letter))
    });
    let lead = leads.clone();
    for (piece, family) in &all {
        if piece.starts_with('<') || piece.trim().is_empty() {
            out.push_str(piece);
            continue;
        }
        let mut words = *piece;
        if let Some(leads) = leads.take() {
            // White space at the start of a line is not shown, and it would be after the lead.
            words = piece.trim_start();
            out.push_str(&piece[..piece.len() - words.len()]);
            out.push_str(&format!(
                "<tspan font-family=\"{leads}\" letter-spacing=\"0\">{LEAD}</tspan>"
            ));
        }
        let mut open: Option<String> = None;
        for letter in words.chars() {
            if open.as_ref().is_some_and(|open| !same(family, open, letter)) {
                out.push_str("</tspan>");
                open = None;
            }
            if open.is_none() {
                open = font(family, letter);
                let leads = |lead: &String| same(family, lead, letter);
                if open.is_some() && is_joined(letter) && !lead.as_ref().is_some_and(leads) {
                    lost(letter);
                    open = None;
                }
                if let Some(open) = &open {
                    out.push_str(&format!("<tspan font-family=\"{open}\">"));
                }
            }
            out.push(letter);
        }
        if open.is_some() {
            out.push_str("</tspan>");
        }
    }
}

/// The tags, and the words between them.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('>').flat_map(|piece| {
        let tag = piece.find('<').unwrap_or(piece.len());
        [&piece[..tag], &piece[tag..]].into_iter().filter(|piece| !piece.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mixed_line_names_its_fonts() {
        let font = |_: &str, letter: char| {
            (letter > '\u{250}').then(|| if is_joined(letter) { "a" } else { "b" }.into())
        };
        let same = |_: &str, open: &str, letter: char| {
            font("", letter).is_some_and(|font: String| font == open)
        };
        let lead = format!("<tspan font-family=\"a\" letter-spacing=\"0\">{LEAD}</tspan>");
        let svg = r#"<g/><text x="1">Go مر 今<tspan x="1">Next</tspan></text><text>今</text>"#;
        assert_eq!(
            named(svg, font, same, |_| ()),
            format!(
                r#"<g/><text x="1">{lead}Go <tspan font-family="a">مر</tspan> <tspan font-family="b">今</tspan><tspan x="1">Next</tspan></text><text>今</text>"#
            )
        );
        assert!(matches!(named("<text>今日 Go</text>", font, same, |_| ()), Cow::Borrowed(_)));
    }
    #[test]
    fn the_space_at_the_start_of_a_line_stays_there() {
        let font = |_: &str, letter: char| is_joined(letter).then(|| "a".to_string());
        let same = |_: &str, _: &str, letter: char| is_joined(letter);
        let out = named("<text>\n  Go مر</text>", font, same, |_| ());
        assert!(out.starts_with("<text>\n  <tspan font-family=\"a\""), "{out}");
    }

    #[test]
    fn a_letter_goes_by_the_families_that_hold_where_it_is() {
        let heard = std::cell::RefCell::new(String::new());
        let font = |family: &str, letter: char| {
            if !letter.is_whitespace() {
                heard.borrow_mut().push_str(&format!("{letter}:{family} "));
            }
            None
        };
        let svg = "<svg font-family=\"A\"><!-- no --><g style=\"fill: red; font-family: &quot;B b&quot;, C\"><path/>\
            <text>م<tspan font-family='D'>n</tspan>o</text></g><text>ي</text></svg>";
        assert_eq!(named(svg, font, |_, _, _| false, |_| ()), svg);
        let heard = heard.into_inner();
        for one in ["م: \"B b\", C ", "n:D ", "o: \"B b\", C ", "ي:A "] {
            assert!(heard.contains(one), "{one} in {heard}");
        }
    }
}
