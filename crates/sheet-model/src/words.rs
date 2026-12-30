//! The text of a cell, and how some of its words look: bold, italic, underlined, struck through, in a
//! color or leading somewhere.
//!
//! In files and for Claude such a text is Markdown: `**bold**`, `*italic*`, `~~struck~~`,
//! `<u>underlined</u>`, `[words](https://tea.example)` and `[words]{danger}` for a color, which is a
//! kit token or `#rrggbb`. A `\` before a sign takes it as it is.

use std::fmt;
use std::ops::Deref;

use serde::{Deserialize, Serialize};

use crate::{CellStyle, Color, link};

/// How some words of a cell look, on top of how the cell does.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mark {
    #[serde(skip_serializing_if = "is_off")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_off")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_off")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_off")]
    pub strike: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Where the words lead, as [`link::is_link`] has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

fn is_off(on: &bool) -> bool {
    !on
}

impl Mark {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// Every look that a word can have, as formatting for the whole cell.
    pub fn all() -> CellStyle {
        let on = Some(true);
        let color = Some(Color::token("text"));
        CellStyle { bold: on, italic: on, underline: on, strike: on, color, ..CellStyle::default() }
    }

    /// The formatting to lay over the cell's own.
    pub fn style(&self) -> CellStyle {
        let on = |on: bool| on.then_some(true);
        let own = CellStyle {
            bold: on(self.bold),
            italic: on(self.italic),
            underline: on(self.underline),
            strike: on(self.strike),
            color: self.color.clone(),
            ..CellStyle::default()
        };
        if self.link.is_some() { link::look().with(&own) } else { own }
    }

    /// Takes off what a format for the whole cell says itself, on or off.
    fn yield_to(&mut self, whole: &CellStyle) {
        self.bold &= whole.bold.is_none();
        self.italic &= whole.italic.is_none();
        self.underline &= whole.underline.is_none();
        self.strike &= whole.strike.is_none();
        self.color = self.color.take().filter(|_| whole.color.is_none());
    }
}

/// Words next to each other that look alike.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub text: String,
    #[serde(flatten)]
    pub mark: Mark,
}

/// Where in the text a run ends, in bytes, and how it looks.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    end: usize,
    mark: Mark,
}

/// The text of a cell. It reads as a `str`, and most hold nothing more.
#[derive(Clone, Default, PartialEq)]
pub struct Words {
    text: String,
    /// The runs, one after the other up to the end of the text. None when none of them has a look.
    parts: Option<Box<[Part]>>,
}

const PLAIN: Mark =
    Mark { bold: false, italic: false, underline: false, strike: false, color: None, link: None };

impl Words {
    /// The text of these runs, with their looks.
    pub fn from_runs(runs: impl IntoIterator<Item = Run>) -> Self {
        let mut text = String::new();
        let mut parts: Vec<Part> = Vec::new();
        for run in runs.into_iter().filter(|run| !run.text.is_empty()) {
            text.push_str(&run.text);
            match parts.last_mut().filter(|last| last.mark == run.mark) {
                Some(last) => last.end = text.len(),
                None => parts.push(Part { end: text.len(), mark: run.mark }),
            }
        }
        let is_plain = parts.iter().all(|part| part.mark.is_plain());
        Self { text, parts: (!is_plain).then(|| parts.into()) }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether some of the words have a look of their own.
    pub fn is_marked(&self) -> bool {
        self.parts.is_some()
    }

    /// The text piece by piece, each with its look. A plain text is one piece.
    pub fn runs(&self) -> impl Iterator<Item = (&str, &Mark)> {
        let parts = self.parts.as_deref().unwrap_or_default();
        let plain = (parts.is_empty() && !self.text.is_empty()).then_some((&*self.text, &PLAIN));
        let mut start = 0;
        let marked = parts.iter().map(move |part| {
            let text = &self.text[start..part.end];
            start = part.end;
            (text, &part.mark)
        });
        plain.into_iter().chain(marked)
    }

    /// The runs on their own, as [`Self::from_runs`] takes them.
    pub fn to_runs(&self) -> Vec<Run> {
        self.runs().map(|(text, mark)| Run { text: text.into(), mark: mark.clone() }).collect()
    }

    /// The addresses that words of it lead to, each once.
    pub fn links(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for to in self.runs().filter_map(|(_, mark)| mark.link.as_deref()) {
            if !out.contains(&to) {
                out.push(to);
            }
        }
        out
    }

    /// Takes the looks off the words that a format for the whole cell decides from now on.
    pub fn yield_to(&mut self, whole: &CellStyle) {
        self.change(|mark| mark.yield_to(whole));
    }

    /// Takes off where words lead, as the whole cell leads somewhere now, or nowhere.
    pub fn unlink(&mut self) {
        self.change(|mark| mark.link = None);
    }

    fn change(&mut self, change: impl Fn(&mut Mark)) {
        if self.is_marked() {
            let mut runs = self.to_runs();
            runs.iter_mut().for_each(|run| change(&mut run.mark));
            *self = Self::from_runs(runs);
        }
    }

    /// The text as Markdown, which [`Self::from_markdown`] reads back as the same.
    pub fn markdown(&self) -> String {
        let runs: Vec<(&str, &Mark)> = self.runs().collect();
        let mut out = String::new();
        let mut before = &PLAIN;
        // The marks that come and go inside brackets close before them and open after them.
        let side = |mark: &Mark| (mark.link.clone(), mark.color.clone());
        let flags = |m: &Mark| [m.bold, m.italic, m.strike, m.underline];
        const OPEN: [&str; 4] = ["**", "*", "~~", "<u>"];
        const CLOSE: [&str; 4] = ["**", "*", "~~", "</u>"];
        for (at, (text, mark)) in runs.iter().enumerate() {
            let next = runs.get(at + 1).map_or(&PLAIN, |(_, mark)| *mark);
            let turned = side(before) != side(mark);
            let was = flags(before);
            let now = flags(mark);
            for i in (0..4).rev().filter(|i| was[*i] && !now[*i]) {
                out.push_str(CLOSE[i]);
            }
            if turned {
                close_brackets(&mut out, before);
                if mark.link.is_some() || mark.color.is_some() {
                    out.push('[');
                }
            }
            let opens = (0..4).filter(|i| now[*i] && !was[*i]);
            let opened: Vec<usize> = opens.collect();
            opened.iter().for_each(|i| out.push_str(OPEN[*i]));
            let closes = (0..4).any(|i| now[i] && !flags(next)[i]);
            escape(&mut out, text, (!opened.is_empty(), closes), at > 0);
            before = mark;
        }
        for i in (0..4).rev().filter(|i| flags(before)[*i]) {
            out.push_str(CLOSE[i]);
        }
        close_brackets(&mut out, before);
        out
    }

    /// Reads Markdown. Signs without a partner are text, as `*` in `5 * 3` is. The error says what is
    /// wrong with an address or a color.
    pub fn from_markdown(text: &str) -> Result<Self, String> {
        Reader::new(text).read()
    }
}

fn close_brackets(out: &mut String, mark: &Mark) {
    if mark.link.is_none() && mark.color.is_none() {
        return;
    }
    out.push(']');
    if let Some(to) = &mark.link {
        // The address ends at the first bracket that closes more than it opened.
        let mut open = 0;
        let is_even = to.chars().all(|c| {
            open += i32::from(c == '(') - i32::from(c == ')');
            open >= 0
        }) && open == 0;
        if is_even && !to.starts_with('<') {
            out.push_str(&format!("({to})"));
        } else {
            out.push_str(&format!("(<{}>)", to.replace('>', "%3E")));
        }
    }
    if let Some(color) = &mark.color {
        out.push_str(&format!("{{{color}}}"));
    }
}

/// Writes text so that none of it reads as a sign. A space beside a sign that opens or closes is held
/// by a `\`, as the sign would be text there. After a bracket, `{` would read as a color.
fn escape(out: &mut String, text: &str, (opens, closes): (bool, bool), follows: bool) {
    let last = text.chars().count() - 1;
    for (at, c) in text.chars().enumerate() {
        let holds = c.is_whitespace() && (at == 0 && opens || at == last && closes);
        let is_sign = matches!(c, '\\' | '*' | '~' | '[' | ']')
            || c == '<' && ["<u>", "</u>"].iter().any(|tag| starts(&text[byte(text, at)..], tag))
            || c == '{' && at == 0 && follows;
        if holds || is_sign {
            out.push('\\');
        }
        out.push(c);
    }
}

fn byte(text: &str, at: usize) -> usize {
    text.char_indices().nth(at).map_or(text.len(), |(byte, _)| byte)
}

fn starts(text: &str, tag: &str) -> bool {
    text.get(..tag.len()).is_some_and(|start| start.eq_ignore_ascii_case(tag))
}

/// The kinds of signs that come in pairs.
const BOLD: usize = 0;
const ITALIC: usize = 1;
const STRIKE: usize = 2;
const UNDERLINE: usize = 3;

/// A piece of Markdown as it is read. Signs become text again when they turn out to have no partner.
enum Token {
    /// Text, and whether its first and last characters are spaces that a sign cannot stand beside.
    Text(String, bool, bool),
    /// A sign, what it is as text, and whether it opens (`true`) or closes once it has a partner.
    Sign(usize, &'static str, Option<bool>),
    /// A bracket, with what its words get when it has a partner that says so.
    Open(Option<(Option<String>, Option<Color>)>),
    /// Whether it closes such words.
    Close(bool),
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    tokens: Vec<Token>,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0, tokens: Vec::new() }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn push(&mut self, c: char, is_space: bool) {
        match self.tokens.last_mut() {
            Some(Token::Text(text, _, ends)) => {
                text.push(c);
                *ends = is_space;
            }
            _ => self.tokens.push(Token::Text(c.into(), is_space, is_space)),
        }
    }

    fn read(mut self) -> Result<Words, String> {
        let mut brackets: Vec<usize> = Vec::new();
        while let Some(c) = self.rest().chars().next() {
            let rest = self.rest();
            let count = |sign| rest.chars().take_while(|c| *c == sign).count();
            match c {
                '\\' => {
                    let next = rest[1..].chars().next();
                    let held = next.filter(|c| c.is_ascii_punctuation() || c.is_whitespace());
                    self.push(held.unwrap_or('\\'), false);
                    self.at += 1 + held.map_or(0, char::len_utf8);
                }
                '*' => {
                    let stars = count('*');
                    match stars {
                        1 => self.tokens.push(Token::Sign(ITALIC, "*", None)),
                        2 => self.tokens.push(Token::Sign(BOLD, "**", None)),
                        3 => {
                            self.tokens.push(Token::Sign(BOLD, "**", None));
                            self.tokens.push(Token::Sign(ITALIC, "*", None));
                        }
                        _ => (0..stars).for_each(|_| self.push('*', false)),
                    }
                    self.at += stars;
                }
                '~' if count('~') == 2 => {
                    self.tokens.push(Token::Sign(STRIKE, "~~", None));
                    self.at += 2;
                }
                '<' if starts(rest, "<u>") => {
                    self.tokens.push(Token::Sign(UNDERLINE, "<u>", None));
                    self.at += 3;
                }
                '<' if starts(rest, "</u>") => {
                    self.tokens.push(Token::Sign(UNDERLINE, "</u>", None));
                    self.at += 4;
                }
                '[' => {
                    brackets.push(self.tokens.len());
                    self.tokens.push(Token::Open(None));
                    self.at += 1;
                }
                ']' => {
                    self.at += 1;
                    let gives = match brackets.pop() {
                        Some(open) => Some((open, self.after_bracket()?)),
                        None => None,
                    };
                    // Brackets that say nothing are text.
                    let gives = gives.filter(|(_, (to, color))| to.is_some() || color.is_some());
                    self.tokens.push(Token::Close(gives.is_some()));
                    if let Some((open, gives)) = gives {
                        self.tokens[open] = Token::Open(Some(gives));
                    }
                }
                c => {
                    self.push(c, c.is_whitespace());
                    self.at += c.len_utf8();
                }
            }
        }
        for kind in [BOLD, ITALIC, STRIKE, UNDERLINE] {
            self.pair(kind);
        }
        Ok(self.words())
    }

    /// The address and the color that stand after a `]`.
    fn after_bracket(&mut self) -> Result<(Option<String>, Option<Color>), String> {
        let mut found = (None, None);
        if self.rest().starts_with('(')
            && let Some((to, length)) = address(self.rest())
        {
            let whole = link::typed(to).ok_or_else(|| {
                format!(
                    "`{to}` is not an address that words can lead to. Give a web address, a mail \
                     address or cells such as `Plan!B4`, or write `\\[` for a bracket that is text"
                )
            })?;
            found.0 = Some(whole);
            self.at += length;
        }
        if let Some(inside) = self.rest().strip_prefix('{')
            && let Some((name, _)) = inside.split_once('}')
        {
            let color = Color::try_from(name.to_string())
                .map_err(|wrong| format!("{wrong}, or write `\\[` for a bracket that is text"))?;
            found.1 = Some(color);
            self.at += name.len() + 2;
        }
        Ok(found)
    }

    /// Finds the signs of a kind that belong together.
    fn pair(&mut self, kind: usize) {
        let mut open: Option<usize> = None;
        for at in 0..self.tokens.len() {
            let Token::Sign(own, sign, _) = self.tokens[at] else { continue };
            if own != kind {
                continue;
            }
            let (opens, closes) = match sign {
                "<u>" => (true, false),
                "</u>" => (false, true),
                _ => (!self.is_bare(at, true), !self.is_bare(at, false)),
            };
            if let Some(from) = open.filter(|_| closes) {
                self.tokens[from] = Token::Sign(kind, self.sign(from), Some(true));
                self.tokens[at] = Token::Sign(kind, sign, Some(false));
                open = None;
            } else if open.is_none() && opens {
                open = Some(at);
            }
        }
    }

    fn sign(&self, at: usize) -> &'static str {
        match self.tokens[at] {
            Token::Sign(_, sign, _) => sign,
            _ => "",
        }
    }

    /// Whether a space or the end of the text is beside a sign, past the other signs there.
    fn is_bare(&self, at: usize, after: bool) -> bool {
        let is_text = |token: &&Token| matches!(token, Token::Text(..));
        let next = match after {
            true => self.tokens[at + 1..].iter().find(is_text),
            false => self.tokens[..at].iter().rev().find(is_text),
        };
        match next {
            Some(Token::Text(_, starts, ends)) => *if after { starts } else { ends },
            _ => true,
        }
    }

    fn words(self) -> Words {
        let mut runs: Vec<Run> = Vec::new();
        let mut on = [false; 4];
        let mut brackets: Vec<(Option<String>, Option<Color>)> = Vec::new();
        for token in self.tokens {
            let text = match token {
                Token::Sign(kind, _, Some(opens)) => {
                    on[kind] = opens;
                    continue;
                }
                Token::Open(Some(gives)) => {
                    brackets.push(gives);
                    continue;
                }
                Token::Close(true) => {
                    brackets.pop();
                    continue;
                }
                Token::Sign(_, sign, None) => sign.to_string(),
                Token::Open(None) => "[".to_string(),
                Token::Close(false) => "]".to_string(),
                Token::Text(text, ..) => text,
            };
            // The innermost brackets decide.
            let mark = Mark {
                bold: on[BOLD],
                italic: on[ITALIC],
                strike: on[STRIKE],
                underline: on[UNDERLINE],
                link: brackets.iter().rev().find_map(|gives| gives.0.clone()),
                color: brackets.iter().rev().find_map(|gives| gives.1.clone()),
            };
            runs.push(Run { text, mark });
        }
        Words::from_runs(runs)
    }
}

/// The address in brackets that a text starts with, and how long it is with them.
fn address(text: &str) -> Option<(&str, usize)> {
    if let Some(inside) = text.strip_prefix("(<") {
        let end = inside.find(">)")?;
        return Some((&inside[..end], end + 4));
    }
    let mut open = 0;
    for (at, c) in text.char_indices() {
        open += i32::from(c == '(') - i32::from(c == ')');
        if open == 0 {
            return Some((&text[1..at], at + 1));
        }
    }
    None
}

impl Deref for Words {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl PartialEq<str> for Words {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<String> for Words {
    fn eq(&self, other: &String) -> bool {
        self.text == *other
    }
}

impl From<String> for Words {
    fn from(text: String) -> Self {
        Self { text, parts: None }
    }
}

impl From<&str> for Words {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl From<Words> for String {
    fn from(words: Words) -> String {
        words.text
    }
}

impl fmt::Display for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl fmt::Debug for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.is_marked() {
            true => write!(f, "md{:?}", self.markdown()),
            false => fmt::Debug::fmt(&self.text, f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(markdown: &str) -> Words {
        Words::from_markdown(markdown).unwrap()
    }

    /// The runs in short: the text, then a letter for each look, then where it leads and its color.
    fn shape(words: &Words) -> Vec<String> {
        let runs = words.runs().map(|(text, mark)| {
            let mut out = format!("{text}|");
            let flags =
                [(mark.bold, 'b'), (mark.italic, 'i'), (mark.strike, 's'), (mark.underline, 'u')];
            out.extend(flags.iter().filter(|(on, _)| *on).map(|(_, letter)| *letter));
            mark.link.iter().for_each(|to| out.push_str(&format!("({to})")));
            mark.color.iter().for_each(|color| out.push_str(&format!("{{{color}}}")));
            out
        });
        runs.collect()
    }

    #[test]
    fn markdown_says_how_words_look() {
        for (markdown, runs) in [
            ("**Blocked** on *legal*", &["Blocked|b", " on |", "legal|i"][..]),
            ("~~old~~ <u>new</u>", &["old|s", " |", "new|u"]),
            ("***both***", &["both|bi"]),
            ("*a **b***", &["a |i", "b|bi"]),
            ("**a***b*", &["a|b", "b|i"]),
            (
                "see [the menu](tea.example/a_(b)).",
                &["see |", "the menu|(https://tea.example/a_(b))", ".|"],
            ),
            ("[late]{danger} [x]{#C00000}", &["late|{danger}", " |", "x|{#c00000}"]),
            (
                "[**Plan** b](Plan!B4){danger}!",
                &["Plan|b(#Plan!B4){danger}", " b|(#Plan!B4){danger}", "!|"],
            ),
            ("**[Plan](#Plan!B4)**", &["Plan|b(#Plan!B4)"]),
            (
                "[a [b](b.example) c]{danger}",
                &["a |{danger}", "b|(https://b.example){danger}", " c|{danger}"],
            ),
        ] {
            let words = read(markdown);
            assert_eq!(shape(&words), runs, "{markdown}");
            assert_eq!(read(&words.markdown()), words, "{markdown}");
        }
    }

    #[test]
    fn signs_without_a_partner_are_text() {
        for text in [
            "5 * 3 * 2",
            "**",
            "a ** b",
            "*",
            "[1]",
            "[1",
            "1]",
            "~5 days",
            "a~~b",
            "<u>",
            "</u>",
            "x **y",
            "****",
            "[a] (b)",
            "a\\b",
            "** a **",
            "f(x)",
            "{a}",
            "a_b_c",
        ] {
            assert_eq!(read(text), Words::from(text), "{text}");
        }
        assert_eq!(read(r"\*a\* \[b\](c) \\ \~~x~~"), Words::from(r"*a* [b](c) \ ~~x~~"));
    }

    #[test]
    fn a_wrong_address_or_color_is_an_error() {
        for text in ["[a](javascript:alert(1))", "[a](see below)", "[a]()", "[a]{Red}", "[a]{}"] {
            assert!(Words::from_markdown(text).is_err(), "{text}");
        }
    }

    #[test]
    fn every_text_reads_back_as_it_was() {
        // Every pair and triple of looks over texts that are hard to tell from signs.
        let texts = [
            "a",
            " ",
            "*",
            "** b",
            "~",
            "[x](y.example)",
            "{danger}",
            "\\",
            "<u>",
            "\n",
            "é ",
            "(",
            "]",
        ];
        let marks: Vec<Mark> = (0..64)
            .map(|n| Mark {
                bold: n & 1 != 0,
                italic: n & 2 != 0,
                strike: n & 4 != 0,
                underline: n & 8 != 0,
                color: (n & 16 != 0).then(|| Color::token("danger")),
                link: (n & 32 != 0).then(|| "https://tea.example/)(<a".to_string()),
            })
            .collect();
        let run = |text: &str, mark: &Mark| Run { text: text.into(), mark: mark.clone() };
        for (i, first) in marks.iter().enumerate() {
            for (j, second) in marks.iter().enumerate() {
                for (k, text) in texts.iter().enumerate() {
                    let other = texts[(i + j + k) % texts.len()];
                    let words = Words::from_runs([
                        run(text, first),
                        run(other, second),
                        run(texts[(i * 5 + k) % texts.len()], &marks[(i * 7 + j * 3 + k) % 64]),
                    ]);
                    let markdown = words.markdown();
                    let back = Words::from_markdown(&markdown).unwrap();
                    assert_eq!(shape(&back), shape(&words), "{markdown}");
                }
            }
        }
    }

    #[test]
    fn a_format_for_the_whole_cell_wins() {
        let mut words = read("**a** *b* [c](c.example){danger}");
        words.yield_to(&CellStyle {
            bold: Some(false),
            color: Some(Color::token("text")),
            ..CellStyle::default()
        });
        assert_eq!(words.markdown(), "a *b* [c](https://c.example)");
        words.unlink();
        assert_eq!(words.markdown(), "a *b* c");
        words.yield_to(&CellStyle { italic: Some(true), ..CellStyle::default() });
        assert!(!words.is_marked());
    }
}
