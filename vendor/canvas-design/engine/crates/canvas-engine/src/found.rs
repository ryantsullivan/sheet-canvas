//! What is written inside the files of the project, found by its words.
//!
//! A canvas gives the text of a file as [`Passage`]s ([`Files::passages`](crate::Files::passages)), and the engine of that canvas
//! keeps them and looks through them. The hub asks every canvas at once and puts the answers together.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::files::Place;
use crate::home::file_stamp;
use crate::{Engine, doc_key};

/// How long one search reads files that it has not read yet. The next one goes on from there.
const BRIEF: Duration = Duration::from_millis(400);
/// The most text of one file that is looked through, and that is kept of all files, in bytes.
const FILE: usize = 400_000;
const ALL: usize = 100_000_000;
/// The most files in an answer of one canvas, and places in a file.
pub(crate) const FILES: usize = 50;
const PLACES: usize = 20;
/// How many letters around the words are shown, and how many of them before the first.
const SHOWN: usize = 150;
const BEFORE: usize = 40;
/// Words that say nothing about what is looked for, as `matching` in the page has them.
const FILLER: [&str; 10] = ["a", "an", "as", "for", "in", "my", "of", "on", "the", "to"];

/// Some text of a file with the place it is at. What people think of as one place is one passage, since
/// all words of a search have to be in one: a slide, the text under a heading, a row of a sheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Passage {
    pub place: Place,
    /// Its text, with a line break or a tab between what is not one sentence.
    pub text: String,
}

/// A file that the hub wants looked through, as its last look had it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Asked {
    pub path: String,
    pub stamp: u64,
    /// Words of the title count in every place of the file.
    pub title: String,
}

/// What one canvas found.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Finds {
    pub files: Vec<FoundIn>,
    /// How many more files have the words.
    pub more: usize,
    /// Some files were not read yet, so asking again soon finds more.
    pub unfinished: bool,
    /// How many files are not looked through to their end, as there is more text than is kept.
    pub left_out: usize,
    /// Whether this canvas says what is in its files.
    pub looks: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FoundIn {
    pub path: String,
    /// Whether the words are next to each other in one of its places, as they were typed.
    pub exact: bool,
    pub places: Vec<FoundAt>,
    /// How many more places of the file have the words.
    pub more: usize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FoundAt {
    pub place: Place,
    /// The text around the words. Every second part, from the second on, is one of the words.
    pub parts: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// Words

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '%'
}

/// An apostrophe is left out: "claudes" is typed for "Claude’s". So is an accent that is a sign of its own.
fn is_left_out(c: char) -> bool {
    matches!(c, '\'' | '’' | '\u{0300}'..='\u{036F}')
}

/// Whether the sign at `at` is the comma of a number like 1,150.
fn in_number(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    let digit = |n: usize| bytes.get(n).is_some_and(u8::is_ascii_digit);
    bytes[at] == b',' && at > 0 && digit(at - 1) && (1..4).all(|n| digit(at + n)) && !digit(at + 4)
}

/// The Latin, Greek and Cyrillic letters with an accent, and others that people type as these on their keyboard.
const AS_TYPED: [(&str, &str); 57] = [
    ("a", "àáâãäåāăąǎǟǡǻȁȃȧḁạảấầẩẫậắằẳẵặ"),
    ("ae", "æǣǽ"),
    ("b", "ḃḅḇ"),
    ("c", "çćĉċčḉ"),
    ("d", "ďđḋḍḏḑḓ"),
    ("e", "èéêëēĕėęěȅȇȩḕḗḙḛḝẹẻẽếềểễệ"),
    ("f", "ḟ"),
    ("g", "ĝğġģǧǵḡ"),
    ("h", "ĥȟḣḥḧḩḫẖ"),
    ("i", "ìíîïĩīĭįıǐȉȋḭḯỉị"),
    ("j", "ĵǰ"),
    ("k", "ķǩḱḳḵ"),
    ("l", "ĺļľłḷḹḻḽ"),
    ("m", "ḿṁṃ"),
    ("n", "ñńņňǹṅṇṉṋ"),
    ("o", "òóôõöøōŏőơǒǫǭǿȍȏȫȭȯȱṍṏṑṓọỏốồổỗộớờởỡợ"),
    ("oe", "œ"),
    ("p", "ṕṗ"),
    ("r", "ŕŗřȑȓṙṛṝṟ"),
    ("s", "śŝşšșṡṣṥṧṩ"),
    ("ss", "ß"),
    ("t", "ţťțṫṭṯṱẗ"),
    ("u", "ùúûüũūŭůűųưǔǖǘǚǜȕȗṳṵṷṹṻụủứừửữự"),
    ("v", "ṽṿ"),
    ("w", "ŵẁẃẅẇẉẘ"),
    ("x", "ẋẍ"),
    ("y", "ýÿŷȳẏẙỳỵỷỹ"),
    ("z", "źżžẑẓẕ"),
    ("ſ", "ẛ"),
    ("ʒ", "ǯ"),
    ("ʹ", "ʹ"),
    ("α", "άἀἁἂἃἄἅἆἇὰάᾀᾁᾂᾃᾄᾅᾆᾇᾰᾱᾲᾳᾴᾶᾷ"),
    ("ε", "έἐἑἒἓἔἕὲέ"),
    ("η", "ήἠἡἢἣἤἥἦἧὴήᾐᾑᾒᾓᾔᾕᾖᾗῂῃῄῆῇ"),
    ("ι", "ΐίϊἰἱἲἳἴἵἶἷὶίιῐῑῒΐῖῗ"),
    ("ο", "όὀὁὂὃὄὅὸό"),
    ("ρ", "ῤῥ"),
    ("σ", "ς"),
    ("υ", "ΰϋύὐὑὒὓὔὕὖὗὺύῠῡῢΰῦῧ"),
    ("ω", "ώὠὡὢὣὤὥὦὧὼώᾠᾡᾢᾣᾤᾥᾦᾧῲῳῴῶῷ"),
    ("ϒ", "ϓϔ"),
    ("а", "ӑӓ"),
    ("г", "ѓ"),
    ("е", "ѐёӗ"),
    ("ж", "ӂӝ"),
    ("з", "ӟ"),
    ("и", "йѝӣӥ"),
    ("к", "ќ"),
    ("о", "ӧ"),
    ("у", "ўӯӱӳ"),
    ("ч", "ӵ"),
    ("ы", "ӹ"),
    ("э", "ӭ"),
    ("і", "ї"),
    ("ѵ", "ѷ"),
    ("ә", "ӛ"),
    ("ө", "ӫ"),
];

/// A letter in lower case as it is typed without an accent, or `None` where it has none.
fn plain(c: char) -> Option<&'static str> {
    if !matches!(c, '\u{00DF}'..='\u{024F}' | '\u{0370}'..='\u{052F}' | '\u{1E00}'..='\u{1FFF}') {
        return None;
    }
    AS_TYPED.iter().find(|(_, all)| all.contains(c)).map(|(typed, _)| *typed)
}

/// Languages that put no space between words, where a word can begin anywhere.
fn runs_on(c: char) -> bool {
    matches!(c, '\u{0E00}'..='\u{0EFF}' | '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
}

/// The text as it is compared: in lower case and without accents, with one space between words and one
/// before the first. A word also ends where a language without spaces begins or ends, as in 新しいPDF.
/// `matching` in the page compares in the same way.
fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 1);
    let mut within = None;
    for (at, c) in text.char_indices() {
        if is_left_out(c) || in_number(text, at) {
            continue;
        }
        if !in_word(c) {
            within = None;
            continue;
        }
        if within != Some(runs_on(c)) {
            out.push(' ');
            within = Some(runs_on(c));
        }
        for c in c.to_lowercase().filter(|c| !is_left_out(*c)) {
            match plain(c) {
                Some(typed) => out.push_str(typed),
                None => out.push(c),
            }
        }
    }
    out
}

/// What was typed, as the words to look for.
pub(crate) struct Words {
    /// Each with the space before it, unless it can be in the middle of others.
    each: Vec<String>,
    whole: String,
}

impl Words {
    /// `None` for what is too short to look for.
    pub(crate) fn of(typed: &str) -> Option<Self> {
        let typed: String = typed.chars().take(200).collect();
        let whole = folded(&typed);
        let mut all: Vec<&str> = whole.split_whitespace().collect();
        if all.iter().any(|word| !FILLER.contains(word)) {
            all.retain(|word| !FILLER.contains(word));
        }
        let letters: usize = all.iter().map(|word| word.chars().count()).sum();
        let runs = |word: &str| word.chars().any(runs_on);
        if letters < 2 && !all.iter().any(|word| runs(word)) {
            return None;
        }
        let each = all.iter().map(|w| if runs(w) { w.to_string() } else { format!(" {w}") });
        let mut each: Vec<String> = each.collect();
        each.sort();
        each.dedup();
        Some(Self { each, whole })
    }

    /// Whether every word is in this text or in the title of its file, and at least one in the text. True
    /// when they are there side by side, as they were typed. All of them are [`folded`].
    fn fit(&self, text: &str, title: &str) -> Option<bool> {
        let here = |word: &&String| text.contains(word.as_str());
        let there = |word: &&String| title.contains(word.as_str());
        let some = self.each.iter().any(|word| here(&word));
        (some && self.each.iter().all(|word| here(&word) || there(&word)))
            .then(|| text.contains(&self.whole))
    }

    /// Where a word that was typed is in `text`, as bytes from and to, each with which word it is.
    fn places(&self, text: &str) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(start) = text[from..].find(in_word).map(|at| from + at) {
            let rest = &text[start..];
            let runs = rest.starts_with(runs_on);
            let ends = |(n, c): &(usize, char)| {
                let on = is_left_out(*c) || in_number(text, start + n);
                !on && (!in_word(*c) || runs_on(*c) != runs)
            };
            let end = rest.char_indices().find(ends).map_or(text.len(), |(n, _)| start + n);
            let word = folded(&text[start..end]);
            for (n, typed) in self.each.iter().enumerate() {
                if typed.starts_with(' ') {
                    if word.starts_with(typed.as_str()) {
                        out.push((start, end, n));
                        break;
                    }
                } else if let Some(at) = text[start..end].find(typed.as_str()) {
                    out.push((start + at, start + at + typed.len(), n));
                    break;
                }
            }
            from = end;
        }
        out
    }

    /// The part of `text` with the most of the words, as [`FoundAt::parts`].
    fn parts(&self, text: &str) -> Vec<String> {
        let places = self.places(text);
        let reach = (SHOWN - BEFORE) * 2;
        let fits = |first: usize| {
            let near = places[first..].iter().take_while(|p| p.1 <= places[first].0 + reach);
            near.map(|p| p.2).collect::<std::collections::HashSet<_>>().len()
        };
        // The first of those that have as many.
        let best = (0..places.len()).max_by_key(|n| (fits(*n), std::cmp::Reverse(*n)));
        let at = best.map_or(0, |n| places[n].0);
        let before = text[..at].char_indices().rev().take(BEFORE).last().map_or(at, |(n, _)| n);
        // From the start of a line or, where that is far, of a word.
        let line = text[before..at].rfind(['\n', '\t']).map(|n| before + n + 1);
        let word = || text[before..at].find(char::is_whitespace).map(|n| before + n);
        let start = match before {
            _ if line.is_some() => line.unwrap(),
            0 => 0,
            _ => word().unwrap_or(at),
        };
        let shown = text[start..].char_indices().nth(SHOWN).map_or(text.len(), |(n, _)| start + n);
        let end = match shown {
            all if all == text.len() => all,
            cut => text[start..cut].rfind(char::is_whitespace).map_or(cut, |n| start + n),
        };
        let end = places.iter().find(|p| p.0 == at).map_or(end, |p| end.max(p.1));
        let mut parts = vec![];
        let mut from = start;
        for (a, b, _) in places.iter().filter(|p| p.0 >= start && p.1 <= end) {
            parts.push(on_one_line(&text[from..*a]));
            parts.push(text[*a..*b].to_string());
            from = *b;
        }
        parts.push(on_one_line(&text[from..end]));
        if line.is_none() && start > 0 {
            parts[0] = format!("…{}", parts[0].trim_start());
        } else {
            parts[0] = parts[0].trim_start_matches([' ', '·']).to_string();
        }
        let last = parts.last_mut().unwrap();
        *last = last.trim_end_matches([' ', '·']).to_string();
        if !text[end..].trim().is_empty() {
            last.push('…');
        }
        parts
    }
}

/// With a dot where a line or a cell ends, and one space for several.
fn on_one_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = "";
    for c in text.chars() {
        match c {
            '\n' | '\t' => gap = " · ",
            c if c.is_whitespace() => gap = if gap.is_empty() { " " } else { gap },
            c => {
                out.push_str(gap);
                out.push(c);
                gap = "";
            }
        }
    }
    out + gap
}

// ---------------------------------------------------------------------------------------------
// The text that is kept

/// The text of the files of this engine's canvases, as each was when it was last looked through.
#[derive(Default)]
pub(crate) struct Texts {
    kept: HashMap<String, Read>,
    size: usize,
}

/// What was read of a file.
struct Read {
    /// The stamp of the file then, and those of the other files that its text comes from.
    stamp: u64,
    with: Vec<(PathBuf, u64)>,
    text: Option<Text>,
}

/// The text of one file.
#[derive(Default)]
struct Text {
    passages: Vec<Kept>,
    /// Its end is left out, as it is too long.
    cut: bool,
}

struct Kept {
    passage: Passage,
    folded: String,
}

fn size_of(text: &Option<Text>) -> usize {
    let of = |one: &Kept| one.passage.text.len() + one.folded.len();
    text.iter().flat_map(|text| &text.passages).map(of).sum()
}

/// The passages up to the most text that is looked through, without those that say nothing.
fn keep(passages: Vec<Passage>) -> Text {
    let mut left = FILE;
    let cut = passages.iter().map(|one| one.text.len()).sum::<usize>() > FILE;
    let kept = passages.into_iter().map_while(|mut passage| {
        if left == 0 {
            return None;
        }
        if passage.text.len() > left {
            let end = (0..=left).rev().find(|n| passage.text.is_char_boundary(*n));
            passage.text.truncate(end.unwrap_or_default());
        }
        left -= passage.text.len();
        Some(Kept { folded: folded(&passage.text), passage })
    });
    Text { passages: kept.filter(|one| !one.folded.is_empty()).collect(), cut }
}

impl Texts {
    /// Read the files that are new or changed, as many as fit in a moment. Answers how many are not read yet
    /// and how many never will be, or not to their end, as there is too much text.
    fn read(&mut self, engine: &Arc<Engine>, kind: &str, asked: &[Asked]) -> (usize, usize) {
        let there: HashMap<String, u64> =
            asked.iter().map(|file| (doc_key(kind, &file.path), file.stamp)).collect();
        let of_kind = format!("{kind}:");
        // What a file said before it changed is not found any more, also where there is no room to read it again.
        self.kept.retain(|key, read| {
            !key.starts_with(&of_kind)
                || there.get(key).is_some_and(|now| *now == read.stamp)
                    && read.with.iter().all(|(file, stamp)| file_stamp(file) == *stamp)
        });
        self.size = self.kept.values().map(|read| size_of(&read.text)).sum();
        let cut = |kept: &HashMap<String, Read>| {
            let texts = there.keys().filter_map(|key| kept.get(key)?.text.as_ref());
            texts.filter(|text| text.cut).count()
        };
        let new = asked.iter().filter(|file| !self.kept.contains_key(&doc_key(kind, &file.path)));
        let stamps: HashMap<&str, u64> = new.clone().map(|f| (f.path.as_str(), f.stamp)).collect();
        if stamps.is_empty() {
            return (0, cut(&self.kept));
        }
        if self.size >= ALL {
            return (0, stamps.len() + cut(&self.kept));
        }
        let paths: Vec<String> = new.map(|file| file.path.clone()).collect();
        let read = crate::home::in_a_moment(engine, kind, &paths, BRIEF, |files, path| {
            // Their stamps come first, so that one that changes meanwhile is read again.
            let with = files.reads(engine, path).into_iter().map(|file| {
                let file = engine.config.root.join(file);
                let stamp = file_stamp(&file);
                (file, stamp)
            });
            (with.collect::<Vec<_>>(), files.passages(engine, path).map(keep))
        });
        let left = paths.len() - read.len();
        for (path, read) in read {
            // One that could not be read has nothing to find, until it changes.
            let read = read.ok().flatten();
            let (with, text) = read.unwrap_or_else(|| (Vec::new(), Some(Text::default())));
            self.size += size_of(&text);
            let read = Read { stamp: stamps[path.as_str()], with, text };
            self.kept.insert(doc_key(kind, &path), read);
        }
        let cut = cut(&self.kept);
        if self.size >= ALL { (0, left + cut) } else { (left, cut) }
    }

    fn find(&mut self, engine: &Arc<Engine>, kind: &str, words: &Words, asked: &[Asked]) -> Finds {
        let (left, left_out) = self.read(engine, kind, asked);
        let mut looks = left + left_out > 0;
        let mut found = Vec::new();
        for file in asked {
            let read = self.kept.get(&doc_key(kind, &file.path));
            let Some(Read { text: Some(text), .. }) = read else { continue };
            looks = true;
            let title = folded(&file.title);
            // What has every word in its own name is what was meant, rather than what mentions them.
            let named = |one: &Kept| words.fit(&folded(&one.passage.place.words), "").is_some();
            let mut at: Vec<(bool, &Kept)> = text
                .passages
                .iter()
                .filter_map(|one| Some((words.fit(&one.folded, &title)?, one)))
                .collect();
            if at.is_empty() {
                continue;
            }
            // Then those with the words side by side come first, and otherwise all stay in their order.
            at.sort_by_cached_key(|(exact, one)| (!named(one), !exact));
            // The place that comes first can have the words apart.
            let exact = at.iter().any(|(exact, _)| *exact);
            found.push((file, exact, at));
        }
        found.sort_by_key(|(_, exact, _)| !exact);
        let more = found.len().saturating_sub(FILES);
        let files = found.into_iter().take(FILES).map(|(file, exact, at)| FoundIn {
            path: file.path.clone(),
            exact,
            more: at.len().saturating_sub(PLACES),
            places: at
                .into_iter()
                .take(PLACES)
                .map(|(_, one)| FoundAt {
                    place: one.passage.place.clone(),
                    parts: words.parts(&one.passage.text),
                })
                .collect(),
        });
        Finds { files: files.collect(), more, unfinished: left > 0, left_out, looks }
    }
}

/// Look through these files of a canvas of this engine.
pub(crate) async fn find(
    engine: &Arc<Engine>,
    kind: &str,
    typed: &str,
    asked: Vec<Asked>,
) -> Finds {
    let Some(words) = Words::of(typed) else { return Finds::default() };
    // One search at a time, as the next one is over sooner for what this one reads.
    let mut texts = engine.texts.clone().lock_owned().await;
    let (engine, kind) = (engine.clone(), kind.to_string());
    let work = move || texts.find(&engine, &kind, &words, &asked);
    tokio::task::spawn_blocking(work).await.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(typed: &str, text: &str, title: &str) -> Option<bool> {
        Words::of(typed).unwrap().fit(&folded(text), &folded(title))
    }

    #[test]
    fn every_word_begins_a_word_there_or_of_the_title() {
        assert_eq!(fit("claims tea", "The claims team", ""), Some(true));
        assert_eq!(fit("team claims", "The claims team", ""), Some(false));
        assert_eq!(fit("laims", "The claims team", ""), None);
        assert_eq!(fit("plan team", "The claims team", "Plan"), Some(false));
        // Words of the title alone are found by the title.
        assert_eq!(fit("plan", "The claims team", "Plan"), None);
        assert_eq!(fit("claudes", "What Claude’s doing", ""), Some(true));
        assert_eq!(fit("the claims", "Claims", ""), Some(false));
        assert_eq!(fit("12.5%", "Up 12.5% since May", ""), Some(true));
        assert_eq!(fit("2020", "2019,2020", ""), Some(true));
        assert_eq!(fit("計画", "来年の計画です", ""), Some(false));
        assert_eq!(fit("pdf", "新しいPDFを作成", ""), Some(true));
        assert_eq!(fit("PDFを", "新しいPDFを作成", ""), Some(true));
    }

    /// The page has the same pairs in its tests of `matching`.
    #[test]
    fn what_is_typed_in_another_way_is_the_same_word() {
        let pairs = include_str!("../../../../test/fixtures/same-words.json");
        for (one, other) in serde_json::from_str::<Vec<(String, String)>>(pairs).unwrap() {
            assert_eq!(folded(&one), folded(&other), "{one} and {other}");
            assert!(fit(&one, &other, "").is_some() && fit(&other, &one, "").is_some());
        }
    }

    #[test]
    fn a_file_with_too_much_text_is_read_up_to_there_and_says_so() {
        let of = |text: String| Passage { text, ..Passage::default() };
        let long = keep(vec![of("é".repeat(FILE / 2 - 1)), of("ab cd".into()), of("ef".into())]);
        let last = long.passages.last().map(|one| one.passage.text.as_str());
        assert_eq!((long.passages.len(), last, long.cut), (2, Some("ab"), true));
        assert!(!keep(vec![of("ab".into())]).cut);
    }

    #[test]
    fn what_is_too_short_is_not_looked_for() {
        assert!(Words::of("").is_none() && Words::of(" a ").is_none() && Words::of("…").is_none());
        assert!(
            Words::of("q3").is_some() && Words::of("計").is_some() && Words::of("the").is_some()
        );
    }

    fn parts(typed: &str, text: &str) -> Vec<String> {
        Words::of(typed).unwrap().parts(text)
    }

    #[test]
    fn the_text_around_the_words_is_shown() {
        assert_eq!(parts("claim", "Faster claims\nfor all"), ["Faster ", "claims", " · for all"]);
        assert_eq!(parts("claudes", "Claude’s plan"), ["", "Claude’s", " plan"]);
        assert_eq!(parts("計画", "来年の計画です"), ["来年の", "計画", "です"]);
        assert_eq!(parts("pdf", "新しいPDFを作成"), ["新しい", "PDF", "を作成"]);
        assert_eq!(parts("nothing", "The start of it"), ["The start of it"]);
        assert_eq!(parts("1150", "In all 1,150, or so"), ["In all ", "1,150", ", or so"]);
        assert_eq!(parts("zoe", "By Zoe\u{308}."), ["By ", "Zoe\u{308}", "."]);
        assert_eq!(parts("cost", "Rent\tCost\t12"), ["", "Cost", " · 12"]);
        let long = format!("{}the unit costs of {}", "word ".repeat(40), "é ".repeat(300));
        let shown = parts("costs", &long);
        assert!(shown[0].starts_with("…word") && shown[0].ends_with("the unit "), "{shown:?}");
        assert!(shown[1] == "costs" && shown[2].ends_with("é…"), "{shown:?}");
        assert!(shown.concat().chars().count() <= SHOWN + 2);
    }

    #[test]
    fn the_part_with_the_most_words_is_shown() {
        let text = format!("Costs first. {}Then the unit costs.", "Something else. ".repeat(30));
        assert_eq!(parts("unit costs", &text)[1..], ["unit", " ", "costs", "."]);
        // One word without an end is cut nowhere in the middle of a letter.
        let one = "é".repeat(1000);
        assert_eq!(parts(&one, &one).len(), 3);
    }
}
