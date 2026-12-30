//! The hidden ids of a sheet's rows and columns, which comments and suggestions hold on to while
//! addresses change. Written as runs: `r1..r4 r10 r5..r9 next=r12`.

use std::collections::HashSet;
use std::fmt;

/// The highest number an id can have.
const MAX_NUMBER: u64 = 999_999_999_999;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Id {
    /// `r12`. Neighbouring numbers are written as a run.
    Number(u64),
    /// `rk3x9`: made up by a writer that could not see the others.
    Word(Box<str>),
}

/// The ids of one sheet's rows, or of its columns, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ids {
    prefix: char,
    ids: Vec<Id>,
    /// The next number to give out. Never one that was used before.
    next: u64,
    /// The next `x<n>` to give out once the numbers are used up.
    next_word: u64,
}

impl Ids {
    fn new(prefix: char) -> Self {
        Self { prefix, ids: Vec::new(), next: 1, next_word: 0 }
    }

    /// The ids of a new sheet's rows, `r1` on.
    pub fn rows() -> Self {
        Self::new('r')
    }

    /// The ids of a new sheet's columns, `c1` on.
    pub fn cols() -> Self {
        Self::new('c')
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The id of a one-based row or column.
    pub fn get(&self, at: u32) -> Option<String> {
        let id = self.ids.get(at.checked_sub(1)? as usize)?;
        Some(self.text(id))
    }

    /// The one-based row or column that has an id now.
    pub fn position(&self, id: &str) -> Option<u32> {
        let id = self.parse_id(id)?;
        self.ids.iter().position(|i| *i == id).map(|i| i as u32 + 1)
    }

    /// The same, also for a place past the end of the list.
    pub fn place(&self, id: &str) -> Option<u32> {
        self.position(id).or_else(|| match self.parse_id(id)? {
            Id::Number(number) => {
                let past = number.checked_sub(self.next)?;
                u32::try_from(self.ids.len() as u64 + past + 1).ok()
            }
            Id::Word(_) => None,
        })
    }

    /// The ids in order.
    pub fn iter(&self) -> impl Iterator<Item = String> + '_ {
        self.ids.iter().map(|id| self.text(id))
    }

    /// The number the next new row or column gets. A place past the end of the list has the id it
    /// would get if the list were made that long, so two writers agree on it without telling each
    /// other.
    pub fn next(&self) -> u64 {
        self.next
    }

    /// The same ids in the shortest list: without those at the end that places past it have anyway.
    pub fn trimmed(&self) -> Self {
        let mut out = self.clone();
        while let Some(Id::Number(last)) = out.ids.last()
            && last + 1 == out.next
        {
            out.next -= 1;
            out.ids.pop();
        }
        out
    }

    /// Give ids to new rows or columns at the end, until there are `len`.
    pub fn extend_to(&mut self, len: u32) {
        while self.ids.len() < len as usize {
            let id = self.fresh();
            self.ids.push(id);
        }
    }

    /// Puts new ids before a one-based row or column, given without their prefix, such as `k3x9`.
    pub fn insert(&mut self, at: u32, new: impl IntoIterator<Item = String>) {
        self.extend_to(at - 1);
        let new = new.into_iter().map(|word| Id::Word(word.into()));
        self.ids.splice(at as usize - 1..at as usize - 1, new);
    }

    /// Takes rows or columns out, both ends included. Their ids are never given out again.
    pub fn remove(&mut self, from: u32, to: u32) {
        self.extend_to(to);
        self.ids.drain(from as usize - 1..to as usize);
    }

    fn fresh(&mut self) -> Id {
        if self.next <= MAX_NUMBER {
            self.next += 1;
            return Id::Number(self.next - 1);
        }
        // Out of numbers, which takes a file that starts near the end.
        self.next_word += 1;
        Id::Word(format!("x{}", self.next_word - 1).into())
    }

    /// Whether a text is a list, even one with mistakes, and not a note such as `cost per month`,
    /// where `cost` alone would pass for the id of a column. In a list with mistakes, at least half
    /// of the words start like `c1` or are ids with a number in them,
    /// and one starts like `c1`.
    pub(crate) fn is_list(prefix: char, text: &str) -> bool {
        let ids = Self::new(prefix);
        let (mut words, mut read, mut close, mut plain) = (0, 0, 0, false);
        for word in text.split_whitespace() {
            let id = word.strip_prefix("next=").unwrap_or(word).split("..").next().unwrap_or(word);
            let mut start = id.chars().map(|c| c.to_ascii_lowercase());
            words += 1;
            let reads = ids.parse_id(id).is_some();
            let numbered =
                start.next() == Some(prefix) && start.next().is_some_and(|c| c.is_ascii_digit());
            plain |= numbered;
            read += usize::from(reads);
            close += usize::from(numbered || reads && id.contains(|c: char| c.is_ascii_digit()));
        }
        read == words || plain && close * 2 >= words
    }

    /// Reads the header's list, for a sheet with at most `most` of these. An id that cannot be used
    /// is reported and gets a new one in its place, so the ids after it stay where they are.
    pub fn parse(prefix: char, text: &str, most: u32) -> (Self, Vec<String>) {
        let mut out = Self::new(prefix);
        let mut problems = Vec::new();
        // Places that need a new id, which must be above every number in the list.
        let mut ids: Vec<Option<Id>> = Vec::new();
        let mut seen = HashSet::new();
        for word in text.split_whitespace() {
            if let Some(next) = word.strip_prefix("next=") {
                match out.number(next) {
                    Some(next) => out.next = out.next.max(next),
                    None => problems.push(out.not_an_id(next)),
                }
                continue;
            }
            let run = match word.split_once("..") {
                None => out.parse_id(word).map(|id| (id, 0)),
                Some((from, to)) => out
                    .number(from)
                    .zip(out.number(to))
                    .filter(|(from, to)| from <= to && to - from < u64::from(most))
                    .map(|(from, to)| (Id::Number(from), to - from)),
            };
            match &run {
                Some((Id::Number(from), more)) => out.next = out.next.max(from + more + 1),
                Some((Id::Word(word), _)) => {
                    let n = word.strip_prefix('x').and_then(|n| n.parse::<u64>().ok());
                    out.next_word = out.next_word.max(n.map_or(0, |n| n + 1));
                }
                None => {}
            }
            // Past the limit, a list is read only for the numbers that were used.
            if ids.len() > most as usize {
                continue;
            }
            let Some((first, more)) = run else {
                problems.push(out.not_an_id(word));
                ids.push(None);
                continue;
            };
            for i in 0..=more {
                let id = match &first {
                    Id::Number(from) => Id::Number(from + i),
                    Id::Word(_) => first.clone(),
                };
                if seen.insert(id.clone()) {
                    ids.push(Some(id));
                } else {
                    problems.push(format!("`{}` is there twice", out.text(&id)));
                    ids.push(None);
                }
            }
        }
        if ids.len() > most as usize {
            ids.truncate(most as usize);
            problems.push(format!("a sheet has at most {most} of these"));
        }
        for id in ids {
            let id = id.unwrap_or_else(|| out.fresh());
            out.ids.push(id);
        }
        (out, problems)
    }

    fn highest(&self) -> u64 {
        let numbers = self.ids.iter().filter_map(|id| match id {
            Id::Number(n) => Some(*n),
            Id::Word(_) => None,
        });
        numbers.max().unwrap_or(0)
    }

    fn text(&self, id: &Id) -> String {
        match id {
            Id::Number(n) => format!("{}{n}", self.prefix),
            Id::Word(word) => format!("{}{word}", self.prefix),
        }
    }

    fn not_an_id(&self, text: &str) -> String {
        let p = self.prefix;
        format!("`{text}` is not an id or a run of ids, such as `{p}4` or `{p}1..{p}9`")
    }

    fn number(&self, text: &str) -> Option<u64> {
        match self.parse_id(text)? {
            Id::Number(n) => Some(n),
            Id::Word(_) => None,
        }
    }

    fn parse_id(&self, text: &str) -> Option<Id> {
        let rest = text.strip_prefix(self.prefix)?;
        let plain = rest.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase());
        if !plain || !(1..=12).contains(&rest.len()) {
            return None;
        }
        // `r01` is an id too, but not the number 1.
        let number = !rest.starts_with('0') && rest.bytes().all(|b| b.is_ascii_digit());
        Some(match rest.parse() {
            Ok(n) if number => Id::Number(n),
            _ => Id::Word(rest.into()),
        })
    }
}

/// The first and the last that are left of some rows or columns, by the ids of both ends, `place`, which
/// finds the row or column of an id, and how many
/// there were. Where an end is gone, ids that counted on from one end to the other tell which others
/// were between them; without that, the end that is left stands for all.
pub fn left(
    place: impl Fn(&str) -> Option<u32>,
    from: &str,
    to: &str,
    count: u32,
) -> Option<(u32, u32)> {
    let (first, last) = (place(from), place(to));
    if let (Some(first), Some(last)) = (first, last) {
        return Some((first.min(last), first.max(last)));
    }
    let number = |id: &str| id.get(1..)?.parse::<u64>().ok();
    if let (Some(low), Some(high)) = (number(from), number(to))
        && high.checked_sub(low) == Some(u64::from(count) - 1)
    {
        // Rows and columns stay in their order, so the first and the last found are the ends.
        let prefix = &from[..1];
        let numbered = |number: u64| place(&format!("{prefix}{number}"));
        if let Some(first) = (low..=high).find_map(numbered) {
            return Some((first, (low..=high).rev().find_map(numbered).unwrap_or(first)));
        }
    }
    first.or(last).map(|only| (only, only))
}

impl fmt::Display for Ids {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut words = Vec::new();
        let mut i = 0;
        while i < self.ids.len() {
            let start = i;
            while let (Id::Number(a), Some(Id::Number(b))) = (&self.ids[i], self.ids.get(i + 1))
                && a + 1 == *b
            {
                i += 1;
            }
            let first = self.text(&self.ids[start]);
            words.push(match i - start {
                0 => first,
                _ => format!("{first}..{}", self.text(&self.ids[i])),
            });
            i += 1;
        }
        if self.next != self.highest() + 1 && self.next <= MAX_NUMBER {
            words.push(format!("next={}{}", self.prefix, self.next));
        }
        f.write_str(&words.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Ids {
        let (ids, problems) = Ids::parse('r', text, 100);
        assert_eq!(problems, [""; 0], "{text}");
        ids
    }

    #[test]
    fn lists_round_trip() {
        for text in ["", "r1", "r1..r9", "r1..r4 r10 r5..r9", "r1 rk3x9 r2..r3", "r1..r8 next=r10"]
        {
            assert_eq!(read(text).to_string(), text);
        }
        assert_eq!(read("r1 r2 r3 next=r4").to_string(), "r1..r3");
    }

    #[test]
    fn new_rows_never_take_a_number_that_was_used() {
        let mut ids = read("r1..r8 next=r10");
        ids.extend_to(10);
        assert_eq!(ids.to_string(), "r1..r8 r10..r11");
        assert_eq!(ids.get(9).unwrap(), "r10");
        assert_eq!(ids.position("r11"), Some(10));
        assert_eq!((ids.get(0), ids.get(11), ids.position("r9")), (None, None, None));
    }

    #[test]
    fn rows_are_put_in_and_taken_out() {
        let mut ids = read("");
        ids.insert(5, ["k1".into(), "k2".into()]);
        assert_eq!(ids.to_string(), "r1..r4 rk1 rk2");
        ids.extend_to(8);
        assert_eq!(ids.to_string(), "r1..r4 rk1 rk2 r5..r6");
        ids.remove(6, 9);
        assert_eq!(ids.to_string(), "r1..r4 rk1 next=r8");
    }

    #[test]
    fn a_trimmed_list_grows_back_the_same() {
        for (text, short) in [
            ("r1..r9", ""),
            ("r1..r4 rk3x9 r5..r9", "r1..r4 rk3x9"),
            ("r1..r8 next=r10", "r1..r8 next=r10"),
            ("r2 r1", "r2 r1"),
        ] {
            let ids = read(text);
            let mut trimmed = ids.trimmed();
            assert_eq!(trimmed.to_string(), short);
            assert_eq!(read(short), trimmed);
            trimmed.extend_to(ids.len() as u32);
            assert_eq!(trimmed, ids);
        }
        let ids = read("r3 r1");
        assert_eq!((ids.iter().collect::<Vec<_>>().join(" "), ids.next()), ("r3 r1".into(), 4));
    }

    #[test]
    fn a_list_out_of_numbers_still_reads_back() {
        let mut ids = read("r1 next=r999999999999");
        ids.extend_to(4);
        assert_eq!(ids.to_string(), "r1 r999999999999 rx0 rx1");
        assert_eq!(read(&ids.to_string()), ids);
        // And quickly, however many there are.
        ids.extend_to(1_000_000);
        assert_eq!(ids.get(1_000_000).unwrap(), "rx999997");
    }

    #[test]
    fn a_note_is_not_a_list() {
        for note in ["one per month", "cost per month", "c1 is the first month", "co2 emissions"] {
            assert!(!Ids::is_list('c', note), "{note}");
        }
        for list in [
            "",
            "cost",
            "? c1..c4",
            "c1 C2 c3 next=c9",
            "c1, c10, c2",
            "C1 C2",
            "c1 ck3x9 ca2b1 ck9z1 C5",
        ] {
            assert!(Ids::is_list('c', list), "{list}");
        }
    }

    #[test]
    fn a_bad_id_is_replaced_and_the_rest_keep_their_place() {
        for (text, repaired, why) in [
            ("r1..r4 r10 r5..r9 r10", "r1..r4 r10 r5..r9 r11", "`r10` is there twice"),
            ("r1..r3 r2 r9", "r1..r3 r10 r9", "twice"),
            ("r1 c1 r2", "r1 r3 r2", "`c1` is not"),
            ("r1 r1x23456789012 r3", "r1 r4 r3", "not an id"),
            ("R1", "r1", "not an id"),
            ("rk1..rk3", "r1", "not an id"),
            ("r9..r2 r4", "r5 r4", "not an id"),
            ("r1..r999999999", "r1", "not an id"),
            ("r1 r1234567890123", "r1..r2", "not an id"),
            ("r1 next=4", "r1", "`4` is not"),
        ] {
            let (ids, problems) = Ids::parse('r', text, 100);
            assert_eq!(ids.to_string(), repaired, "{text}");
            assert!(problems.len() == 1 && problems[0].contains(why), "{text}: {problems:?}");
        }
        let (ids, problems) = Ids::parse('r', "r1..r60 r61..r120 r1..r90 r200..r299", 100);
        assert_eq!((ids.to_string().as_str(), problems.len()), ("r1..r100 next=r300", 1));
    }
}
