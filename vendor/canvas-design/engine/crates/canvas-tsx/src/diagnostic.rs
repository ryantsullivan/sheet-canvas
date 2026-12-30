//! Problems in a source file, in a form that reads well to Claude and that a page can place.

use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Error,
    Warning,
}

/// One problem. Lines and columns start at 1, and columns count UTF-16 units, as editors do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    /// The line it happened on, with the place marked underneath.
    pub excerpt: String,
}

impl Diagnostic {
    pub(crate) fn new(
        severity: Severity,
        file: &str,
        text: &str,
        range: Range<usize>,
        message: impl Into<String>,
    ) -> Self {
        let start = floor_boundary(text, range.start);
        let end = floor_boundary(text, range.end).max(start);
        let (line, column) = position(text, start);
        let (end_line, end_column) = position(text, end);
        Self {
            severity,
            message: message.into(),
            file: file.to_string(),
            line,
            column,
            end_line,
            end_column,
            excerpt: excerpt(text, start, end, line),
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { file, line, column, message, excerpt, .. } = self;
        write!(f, "{file}:{line}:{column}: {message}\n{excerpt}")
    }
}

/// Why a file could not be compiled: at least one error, in the order they appear.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Diagnostics(pub Vec<Diagnostic>);

impl fmt::Display for Diagnostics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, diagnostic) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("\n\n")?;
            }
            diagnostic.fmt(f)?;
        }
        Ok(())
    }
}

impl std::error::Error for Diagnostics {}

fn floor_boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The line and column of a byte offset, from 1.
pub(crate) fn position(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..at];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    (before.matches('\n').count() + 1, before[line_start..].encode_utf16().count() + 1)
}

/// Lines longer than this are cut around the problem, so a pasted picture does not fill the answer.
const EXCERPT_CHARS: usize = 120;

fn excerpt(text: &str, start: usize, end: usize, line: usize) -> String {
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let before: Vec<char> = text[line_start..start].chars().collect();
    let skipped = before.len().saturating_sub(EXCERPT_CHARS / 2);
    let shown: String = before[skipped..]
        .iter()
        .copied()
        .chain(text[start..line_end].chars())
        .take(EXCERPT_CHARS)
        .collect();
    let shown = shown.trim_end();
    // Tabs stay tabs in the padding, so the mark lines up however wide they are drawn.
    let pad: String =
        before[skipped..].iter().map(|c| if *c == '\t' { '\t' } else { ' ' }).collect();
    let room = shown.chars().count().saturating_sub(pad.chars().count()).max(1);
    let width = text[start..end.min(line_end).max(start)].chars().count().clamp(1, room);
    let number = line.to_string();
    let gutter = " ".repeat(number.len());
    format!("{number} | {shown}\n{gutter} | {pad}{}", "^".repeat(width))
}
