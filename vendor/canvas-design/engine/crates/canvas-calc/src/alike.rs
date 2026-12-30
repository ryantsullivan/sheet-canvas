//! Formulas that are alike, as those of a column that was filled down are: each reads the cells that are
//! just as far from it. IronCalc gives them one stored formula, so only the first has to be read.

use std::fmt::Write;
use std::sync::Arc;

use ironcalc_base::expressions::parser::Node;

use crate::refs::{Names, called, children, name_key, range_of};
use crate::types::*;

/// What came of the first of some formulas that are alike.
#[derive(Clone)]
pub(crate) struct Alike {
    pub node: Arc<Node>,
    /// Whether another formula runs in its place.
    pub replaced: bool,
    /// The formula stored in the model and whether it can give an array, when that is the same for all.
    pub stored: Option<(i32, bool)>,
}

/// A formula with each cell that it names written as how far it is, which is the same text for all that
/// are alike. None where the text does not show that they are.
pub(crate) fn shape(text: &str, at: Cell) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.iter().any(|byte| matches!(byte, b'[' | 0..=31)) || has(text, &["LET", "LAMBDA"]) {
        return None;
    }
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || b"$_.?\\".contains(&byte);
    let mut shape = String::with_capacity(text.len() + 16);
    // Which parts of the cell before a colon are locked.
    let mut from: Option<(bool, bool)> = None;
    let mut next = 0;
    while next < bytes.len() {
        let start = next;
        let byte = bytes[start];
        if byte == b'"' || byte == b'\'' {
            // A quote within the quotes is written twice, which reads as two texts side by side.
            next += 2 + bytes[start + 1..].iter().position(|other| *other == byte)?;
            shape += &text[start..next];
            continue;
        }
        if !byte.is_ascii() {
            // Some of these are spaces, which can stand right before a cell.
            return None;
        }
        if !is_word(byte) {
            let then = bytes[start + 1..].iter().find(|byte| **byte != b' ');
            if byte == b':' && (from.is_none() || !then.is_some_and(|byte| is_word(*byte))) {
                return None;
            }
            next += 1;
            shape.push(char::from(byte));
            continue;
        }
        next +=
            bytes[start..].iter().position(|byte| !is_word(*byte)).unwrap_or(bytes.len() - start);
        let word = &text[start..next];
        let before = bytes[..start].iter().rfind(|byte| **byte != b' ').copied().unwrap_or(0);
        let after = bytes[next..].iter().find(|byte| **byte != b' ').copied().unwrap_or(0);
        let cell = cell(word).filter(|_| after != b'(' && after != b'!');
        let Some((col, col_locked, row, row_locked)) = cell else {
            if before == b':' || after == b':' {
                return None;
            }
            shape += word;
            continue;
        };
        let locked = (col_locked, row_locked);
        if before == b':' && from != Some(locked) {
            // The range can be of another size in each of them.
            return None;
        }
        from = (after == b':').then_some(locked);
        let far = |place: u32, locked: bool, here: u32| match locked {
            true => i64::from(place),
            false => i64::from(place) - i64::from(here),
        };
        let mark = [["\u{1}", "\u{2}"], ["\u{3}", "\u{4}"]];
        shape += mark[usize::from(col_locked)][usize::from(row_locked)];
        let (col, row) = (far(col, col_locked, at.col), far(row, row_locked, at.row));
        write!(shape, "{col},{row}\u{5}").ok()?;
    }
    Some(shape)
}

/// Whether one of some words in capitals is anywhere in a text.
fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| {
        text.as_bytes().windows(word.len()).any(|part| part.eq_ignore_ascii_case(word.as_bytes()))
    })
}

/// The column and the row that a word such as `$B12` names, each with whether it is locked.
fn cell(word: &str) -> Option<(u32, bool, u32, bool)> {
    let (col_locked, word) = match word.strip_prefix('$') {
        Some(rest) => (true, rest),
        None => (false, word),
    };
    let letters = word.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(1..=3).contains(&letters) {
        return None;
    }
    let (letters, word) = word.split_at(letters);
    let (row_locked, digits) = match word.strip_prefix('$') {
        Some(rest) => (true, rest),
        None => (false, word),
    };
    if digits.len() > 7 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let col = letters
        .bytes()
        .fold(0, |col, letter| col * 26 + u32::from(letter.to_ascii_uppercase() - b'A') + 1);
    let row: u32 = digits.parse().ok()?;
    let is_there = (1..=LAST_ROW).contains(&row) && col <= LAST_COLUMN;
    is_there.then_some((col, col_locked, row, row_locked))
}

/// Whether what runs for a formula, given as written and as it runs, is the same for all that are alike.
/// It is not where that depends on the rows that are hidden, or a name stands for other cells in each.
pub(crate) fn runs_alike(written: &Node, run: &Node, sheet: u32, names: &Names) -> bool {
    let fixed = |node: &Node| match node {
        Node::NumberKind(_) | Node::StringKind(_) | Node::BooleanKind(_) => true,
        Node::ReferenceKind { absolute_row, absolute_column, .. } => {
            *absolute_row && *absolute_column
        }
        node @ Node::RangeKind { .. } => {
            let corner = |row, col| range_of(node, Cell::new(sheet, row, col));
            corner(1, 1).is_some() && corner(1, 1) == corner(2, 2)
        }
        _ => false,
    };
    let mut left = vec![(written, true), (run, false)];
    while let Some((node, is_written)) = left.pop() {
        let alike = match node {
            Node::DefinedNameKind((name, scope, _)) if is_written => {
                let def = names.get(&name_key(*scope, name));
                def.and_then(|def| def.run.as_ref().ok()).is_some_and(fixed)
            }
            Node::NamedFunctionKind { .. } | Node::NamedVariableKind { .. } => !is_written,
            // One with only an end locked is not in the text, so it was made for this cell.
            Node::RangeKind {
                absolute_row1,
                absolute_row2,
                absolute_column1,
                absolute_column2,
                ..
            } => (absolute_row1, absolute_column1) == (absolute_row2, absolute_column2),
            node => !called(node).is_some_and(|name| name == "Subtotal" || name == "Aggregate"),
        };
        if !alike {
            return false;
        }
        left.extend(children(node).into_iter().map(|child| (child, is_written)));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alike(a: (&str, u32, u32), b: (&str, u32, u32)) -> bool {
        let shape = |(text, row, col)| shape(text, Cell::new(0, row, col));
        shape(a).is_some() && shape(a) == shape(b)
    }

    #[test]
    fn filled_formulas_are_alike() {
        assert!(alike(("=D2*E2", 2, 7), ("=D3*E3", 3, 7)));
        assert!(alike(("=ROUND(H2*TaxRate,2)", 2, 9), ("=ROUND(H90*TaxRate,2)", 90, 9)));
        assert!(alike(("=SUM(A2:C2)+$B$1", 2, 4), ("=SUM(A5:C5)+$B$1", 5, 4)));
        assert!(alike(("='Q1 A1'!A1&\"A1\"", 1, 2), ("='Q1 A1'!A2&\"A1\"", 2, 2)));
        assert!(alike(("=SUM(A$2:A$9)", 1, 2), ("=SUM(B$2:B$9)", 7, 3)));
        assert!(alike(("=LOG10(A1)", 1, 2), ("=LOG10(A2)", 2, 2)));
    }

    #[test]
    fn others_are_not() {
        assert!(!alike(("=D2*E2", 2, 7), ("=D3*E2", 3, 7)));
        assert!(!alike(("=D2", 2, 7), ("=$D3", 3, 7)));
        assert!(!alike(("=\"A1\"", 1, 2), ("=\"A2\"", 2, 2)));
        assert!(!alike(("='A1'!B1", 1, 2), ("='A2'!B2", 2, 2)));
        assert!(!alike(("=LOG10(A1)", 1, 2), ("=LOG11(A2)", 2, 2)));
        // Of other sizes, whole rows and columns, and what is not certain to be a cell.
        for text in [
            "=\u{a0}A1",
            "=SUM(A$1:A5)",
            "=SUM(A$1 : A5)",
            "=SUM(A$1:(A5))",
            "=SUM(5:5)",
            "=SUM(A:A)",
            "=LET(x1,2,x1)",
            "=T[[#This Row],[A1]]",
        ] {
            assert_eq!(shape(text, Cell::new(0, 5, 5)), None, "{text}");
        }
    }
}
