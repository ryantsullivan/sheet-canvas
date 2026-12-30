//! Reading and writing `sheets/<id>.cells`, the file that holds a sheet's cells, one per line. The
//! format is described in `docs/FORMAT.md`.
//!
//! Nothing in a file is ever lost: what cannot be read is reported and kept where it was.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use crate::calc::CellInput;
use crate::formula::{enclosed_len, shift};
use crate::ids::Ids;
use crate::style::Role;
use crate::{
    CellPos, CellRange, CellValue, Date, ErrorCode, MAX_COLS, MAX_ROWS, SharedMap, Sought, Words,
};

/// The most cells the fill runs of one sheet can cover together.
pub const MAX_FILL: u64 = 2_000_000;

/// What a cell holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// Nothing: a cell that only has a style, or a gap in a fill run.
    Blank,
    /// Always finite.
    Number(f64),
    /// A text, some of its words perhaps with a look of their own.
    Text(Words),
    Bool(bool),
    Date(Date),
    Error(ErrorCode),
    /// A formula, with its `=`.
    Formula(String),
}

impl Content {
    /// What the calculation engine is given for this cell.
    pub fn input(&self) -> CellInput {
        match self {
            Self::Blank => CellValue::Blank.into(),
            Self::Number(n) => CellValue::number(*n).into(),
            Self::Text(text) => CellValue::Text(text.to_string()).into(),
            Self::Bool(b) => CellValue::Bool(*b).into(),
            Self::Date(date) => CellValue::Number(date.serial()).into(),
            Self::Error(error) => (*error).into(),
            Self::Formula(formula) => CellInput::formula(formula),
        }
    }
}

/// One cell, or one fill run, as its line gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct CellLine {
    pub content: Content,
    pub role: Option<Role>,
    /// A number format's name.
    pub format: Option<String>,
    /// The name of direct formatting in `styles.json`.
    pub style: Option<String>,
    /// How far the cell is filled, itself included.
    pub link: Option<String>,
    pub fill: Option<Fill>,
    /// Attributes this version does not know, kept as written.
    pub other: Vec<String>,
}

/// The size of a fill run. It starts at its cell, wherever that moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
    pub rows: u32,
    pub cols: u32,
}

impl Fill {
    /// The cells of a run that starts at `from`, as far as the sheet goes.
    pub fn range(self, from: CellPos) -> CellRange {
        let end = |at: u32, count: u32, most| at.saturating_add(count.max(1) - 1).min(most);
        let (row, col) = (end(from.row, self.rows, MAX_ROWS), end(from.col, self.cols, MAX_COLS));
        CellRange::new(from, CellPos::new(row, col))
    }

    fn cells(self, from: CellPos) -> u64 {
        let range = self.range(from);
        u64::from(range.rows()) * u64::from(range.cols())
    }
}

impl CellLine {
    pub fn new(content: Content) -> Self {
        Self {
            content,
            role: None,
            format: None,
            style: None,
            link: None,
            fill: None,
            other: Vec::new(),
        }
    }

    /// Whether it is a check that fails when it holds this value. The label beside a check often has
    /// its role as well, and is not one.
    pub fn fails(&self, value: &CellValue) -> bool {
        let is_check = match self.content {
            Content::Text(_) => false,
            // A formula in another cell can fill this one.
            Content::Blank => *value != CellValue::Blank,
            _ => true,
        };
        is_check && self.role == Some(Role::Check) && *value != CellValue::Bool(true)
    }

    /// The cell's line as its file has it, without the line end.
    pub fn text(&self, pos: CellPos) -> String {
        cell_text(pos, self)
    }
}

/// Fill runs are few and looked for often.
impl Sought for CellLine {
    fn is_sought(&self) -> bool {
        self.fill.is_some()
    }
}

/// The cells of a sheet by their place.
pub type Cells = SharedMap<CellPos, CellLine>;

/// A line that is not a cell: a note, a blank line, or one that could not be read.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// The cell whose line it is above, or none at the end of the file.
    pub before: Option<CellPos>,
    pub text: String,
}

impl Note {
    /// Makes a line that could not be read a plain note, since its cell has been dealt with.
    pub fn set_aside(&mut self) {
        self.text = format!("{DUPLICATE}{}", self.text.trim_start());
    }

    /// The cell this line was meant for, when it is a cell's line that could not be read. The sheet
    /// reaches as far as `end`. Beyond it, a line such as `TOP10 customers` is just a sentence.
    fn broken_cell(&self, end: (u32, u32)) -> Option<CellPos> {
        let text = self.text.trim_start();
        let (address, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let address = address.replace('$', "");
        let pos: CellPos = address.to_ascii_uppercase().parse().ok()?;
        let mut words = rest.split_whitespace().take_while(|word| !word.starts_with('@'));
        let sentence = match (words.next(), words.next()) {
            (Some(word), more) if word.starts_with(char::is_alphabetic) => {
                more.is_some() || address.starts_with(|c: char| c.is_ascii_lowercase())
            }
            _ => false,
        };
        (!sentence || pos.row <= end.0 && pos.col <= end.1).then_some(pos)
    }
}

/// Something in the file that a person should look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The line, counted from 1.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// A sheet's cells, as its file holds them.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetCells {
    /// The name formulas use. Empty when the file does not give one.
    pub name: String,
    pub rows: Ids,
    pub cols: Ids,
    pub cells: Cells,
    pub notes: Vec<Note>,
}

/// A file as read, with the lines it came from.
struct Read<'a> {
    sheet: SheetCells,
    problems: Vec<Problem>,
    /// The header lines for the name, the rows and the columns, where they read without problems.
    header: [Option<&'a str>; 3],
    /// The ids as those lines give them, before the cells beyond them got theirs.
    listed: (Ids, Ids),
    lines: BTreeMap<CellPos, (usize, &'a str)>,
}

const BYTE_ORDER_MARK: char = '\u{feff}';

/// What a second line for a cell becomes, so it can never take the first one's place.
const DUPLICATE: &str = "# duplicate: ";

/// What a header line with mistakes becomes when a list that reads takes its place.
const REPLACED: &str = "# replaced: ";

const NAME: usize = 0;
const ROWS: usize = 1;
const COLS: usize = 2;

impl SheetCells {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            rows: Ids::rows(),
            cols: Ids::cols(),
            cells: Cells::new(),
            notes: Vec::new(),
        }
    }

    /// Reads a file. It always gives a sheet, with whatever could be read.
    pub fn read(text: &str) -> (Self, Vec<Problem>) {
        let read = read(text);
        (read.sheet, read.problems)
    }

    /// The file's text. Lines of `previous`, the file as it is now, that still say the same are
    /// kept as they were typed.
    pub fn write(&self, previous: Option<&str>) -> String {
        let text = previous.unwrap_or_default();
        let previous = read(text);
        // A file checked out with Windows line ends, or with a byte order mark, keeps them.
        let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let mut sheet = self.clone();
        sheet.set_aside(|broken| self.cells.contains_key(&broken));
        sheet.give_ids();

        let mut out = String::new();
        if text.starts_with(BYTE_ORDER_MARK) {
            out.push(BYTE_ORDER_MARK);
        }
        let mut line = |text: &str| {
            out.push_str(text);
            out.push_str(end);
        };
        let mut header = |key, same: bool, new: String| match previous.header[key] {
            Some(old) if same => line(old),
            _ => line(&new),
        };
        let old = &previous.sheet;
        header(NAME, old.name == sheet.name, format!("# sheet: {}", name_text(&sheet.name)));
        header(ROWS, previous.listed.0 == sheet.rows, format!("# rows: {}", sheet.rows));
        header(COLS, previous.listed.1 == sheet.cols, format!("# cols: {}", sheet.cols));

        // Notes go above their cell, or where it was when it is gone.
        let mut notes: Vec<&Note> = sheet.notes.iter().collect();
        notes.sort_by_key(|note| (note.before.is_none(), note.before));
        let mut notes = notes.into_iter().peekable();
        for (pos, cell) in &sheet.cells {
            while let Some(note) = notes.next_if(|n| n.before.is_some_and(|b| b <= *pos)) {
                line(&note.text);
            }
            match previous.lines.get(pos) {
                Some((_, text)) if old.cells.get(pos) == Some(cell) => line(text),
                _ => line(&cell_text(*pos, cell)),
            }
        }
        for note in notes {
            line(&note.text);
        }
        out
    }

    /// Puts a cell on the sheet, or takes it off. A line for it that could not be read is set aside
    /// as a note, since the cell has now been dealt with.
    pub fn set(&mut self, pos: CellPos, cell: Option<CellLine>) {
        self.set_aside(|broken| broken == pos);
        match cell {
            Some(cell) => self.cells.insert(pos, cell),
            None => self.cells.remove(&pos),
        };
    }

    /// Turns lines that could not be read into plain notes, for the cells that have been dealt with.
    pub fn set_aside(&mut self, dealt_with: impl Fn(CellPos) -> bool) {
        for note in &mut self.notes {
            if note.broken_cell((MAX_ROWS, MAX_COLS)).is_some_and(&dealt_with) {
                note.set_aside();
            }
        }
    }

    /// The cells whose lines could not be read, each with the place of its line in the notes.
    pub fn broken(&self) -> Vec<(CellPos, usize)> {
        if self.notes.is_empty() {
            return Vec::new();
        }
        let end = self.end();
        let notes = self.notes.iter().enumerate();
        notes.filter_map(|(at, note)| Some((note.broken_cell(end)?, at))).collect()
    }

    /// The lines of all fill runs.
    pub fn runs(&self) -> impl Iterator<Item = (&CellPos, &CellLine)> {
        self.cells.sought(..)
    }

    /// The cells that all fill runs cover together. An edit should keep it within [`MAX_FILL`].
    pub fn filled(&self) -> u64 {
        self.runs().filter_map(|(pos, line)| Some(line.fill?.cells(*pos))).sum()
    }

    /// The runs that are not used because they go past [`MAX_FILL`], counted from the top of the
    /// sheet. No cell in one has a value, so a formula that reads any of them is an error too.
    pub fn unused_runs(&self) -> BTreeMap<CellPos, CellRange> {
        let mut filled = 0;
        let mut out = BTreeMap::new();
        for (pos, line) in self.runs() {
            let Some(fill) = line.fill else { continue };
            let cells = fill.cells(*pos);
            if filled + cells > MAX_FILL {
                out.insert(*pos, fill.range(*pos));
            } else {
                filled += cells;
            }
        }
        out
    }

    /// Every cell with its own content, fill runs spread out. A cell whose line could not be read
    /// holds an error, so a run around it never fills in a guess. A run past [`MAX_FILL`] is not
    /// spread out. It holds an error where it starts, and [`Self::unused_runs`] gives the rest.
    pub fn expand(&self) -> Cells {
        let mut out = Cells::new();
        let unused = self.unused_runs();
        let error = || CellLine::new(Content::Error(ErrorCode::Unreadable));
        for (start, line) in self.runs() {
            if let Some(range) = unused.get(start) {
                // An earlier run underneath does not show through. A later one still wins.
                out.update(range.start..=range.end, |pos, _| range.contains(*pos).then(error));
                continue;
            }
            let Some(fill) = line.fill else { continue };
            for pos in fill.range(*start).cells() {
                let mut cell = CellLine { fill: None, ..line.clone() };
                if let Content::Formula(formula) = &line.content {
                    let rows = i64::from(pos.row - start.row);
                    let cols = i64::from(pos.col - start.col);
                    cell.content = Content::Formula(shift(formula, rows, cols));
                }
                out.insert(pos, cell);
            }
        }
        let end = self.end();
        let broken = self.notes.iter().filter_map(|note| note.broken_cell(end));
        out.extend(broken.map(|pos| (pos, error())));
        // A cell's own line wins over any run.
        for (pos, line) in &self.cells {
            out.insert(*pos, CellLine { fill: None, ..line.clone() });
        }
        out.extend(unused.into_keys().map(|pos| (pos, error())));
        out
    }

    /// The last row and column that the cells reach.
    fn end(&self) -> (u32, u32) {
        let unused = self.unused_runs();
        let ends = self.cells.iter().map(|(pos, line)| match line.fill {
            Some(fill) if !unused.contains_key(pos) => fill.range(*pos).end,
            _ => *pos,
        });
        ends.fold((0, 0), |(row, col), end| (row.max(end.row), col.max(end.col)))
    }

    /// Makes the lists of ids as long and wide as the cells reach.
    fn give_ids(&mut self) {
        let end = self.end();
        let broken = self.notes.iter().filter_map(|note| note.broken_cell(end));
        let (rows, cols) = broken.fold(end, |(row, col), pos| (row.max(pos.row), col.max(pos.col)));
        self.rows.extend_to(rows);
        self.cols.extend_to(cols);
    }
}

/// Whether Excel allows a sheet to have this name.
pub fn is_sheet_name(name: &str) -> bool {
    (1..=31).contains(&name.encode_utf16().count())
        && !name.contains([':', '\\', '/', '?', '*', '[', ']'])
        && !name.contains(char::is_control)
        && !name.starts_with('\'')
        && !name.ends_with('\'')
}

fn read(text: &str) -> Read<'_> {
    let mut sheet = SheetCells::new("");
    let mut problems = Vec::new();
    let mut header = [None; 3];
    let mut given = [false; 3];
    let mut lines: BTreeMap<CellPos, (usize, &str)> = BTreeMap::new();
    // Lines waiting for the cell they are above.
    let mut above: Vec<Cow<str>> = Vec::new();

    for (number, line) in (1..).zip(text.trim_start_matches(BYTE_ORDER_MARK).lines()) {
        let mut report = |message| problems.push(Problem { line: number, message });
        if line.trim().is_empty() {
            above.push(line.into());
            continue;
        }
        if let Some(note) = line.strip_prefix('#') {
            let known = header_line(note).filter(|(key, value)| {
                let list = match *key {
                    NAME => true,
                    ROWS => Ids::is_list('r', value),
                    _ => Ids::is_list('c', value),
                };
                if !list {
                    report("this is not a list of ids, so it was kept as a note".into());
                }
                list
            });
            let Some((key, value)) = known.filter(|(key, _)| !given[*key]) else {
                if known.is_some() {
                    report("this header line is there twice, and the first one counts".into());
                }
                if line.starts_with(DUPLICATE) {
                    report("this second line for a cell was set aside; use it or delete it".into());
                }
                above.push(line.into());
                continue;
            };
            given[key] = true;
            if !lines.is_empty() {
                report("this header line belongs above the cells".into());
            }
            let (ids, notes) = match key {
                NAME => {
                    header[NAME] = Some(line);
                    sheet.name = name_value(value);
                    if !is_sheet_name(&sheet.name) {
                        report(format!("Excel does not allow a sheet named `{}`", sheet.name));
                    }
                    continue;
                }
                ROWS => Ids::parse('r', value, MAX_ROWS),
                _ => Ids::parse('c', value, MAX_COLS),
            };
            // A list with problems is written anew, as it was understood and what it said becomes a note.
            header[key] = notes.is_empty().then_some(line);
            if !notes.is_empty() {
                above.push(format!("{REPLACED}{}", note.trim()).into());
            }
            notes.into_iter().for_each(report);
            *(if key == ROWS { &mut sheet.rows } else { &mut sheet.cols }) = ids;
            continue;
        }
        match cell_line(line) {
            Ok((pos, ..)) if lines.contains_key(&pos) => {
                report(format!("{pos} is already on line {}", lines[&pos].0));
                above.push(format!("{DUPLICATE}{line}").into());
            }
            Ok((pos, cell, notes)) => {
                notes.into_iter().for_each(&mut report);
                let texts = above.drain(..);
                sheet.notes.extend(texts.map(|t| Note { before: Some(pos), text: t.into() }));
                sheet.cells.insert(pos, cell);
                lines.insert(pos, (number, line));
            }
            Err(message) => {
                report(message);
                above.push(line.into());
            }
        }
    }
    sheet.notes.extend(above.into_iter().map(|t| Note { before: None, text: t.into() }));
    if !given[NAME] && !text.is_empty() {
        problems.push(Problem { line: 1, message: "the `# sheet: <name>` line is missing".into() });
    }
    for (first, second) in overlapping_runs(&sheet.cells) {
        let line = lines[&second].0;
        let message = format!("the fill run at {second} overlaps the one at {first}");
        problems.push(Problem { line, message });
    }
    for pos in sheet.unused_runs().into_keys() {
        let message = format!(
            "the fill run at {pos} is not used, since a sheet's runs cover at most {MAX_FILL} cells"
        );
        problems.push(Problem { line: lines[&pos].0, message });
    }
    problems.sort_by_key(|p| p.line);
    let listed = (sheet.rows.clone(), sheet.cols.clone());
    sheet.give_ids();
    Read { sheet, problems, header, listed, lines }
}

/// The key and value of a header line, given what follows its `#`.
fn header_line(text: &str) -> Option<(usize, &str)> {
    let (key, value) = text.split_once(':')?;
    let key = ["sheet", "rows", "cols"].iter().position(|k| *k == key.trim())?;
    Some((key, value.trim()))
}

/// A sheet's name is written as it is, or as a JSON string when that would not read back.
fn name_text(name: &str) -> String {
    if name.trim() == name && !name.starts_with('"') && !name.contains(char::is_control) {
        return name.to_string();
    }
    json_text(name)
}

fn name_value(text: &str) -> String {
    let quoted = text.starts_with('"').then(|| serde_json::from_str(text).ok()).flatten();
    quoted.unwrap_or_else(|| text.to_string())
}

fn json_text(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// Pairs of fill runs that share cells, the later one second.
fn overlapping_runs(cells: &Cells) -> Vec<(CellPos, CellPos)> {
    let mut found = Vec::new();
    // Runs that reach the current row. Cells come in order of rows, so a run that ended above is
    // never needed again.
    let mut open: Vec<CellRange> = Vec::new();
    for (pos, line) in cells.sought(..) {
        let Some(range) = line.fill.map(|fill| fill.range(*pos)) else { continue };
        open.retain(|r| r.end.row >= pos.row);
        if let Some(other) = open.iter().find(|r| r.overlaps(&range)) {
            found.push((other.start, *pos));
        }
        open.push(range);
    }
    found
}

/// Reads one cell line. The messages are about attributes that have no effect.
fn cell_line(line: &str) -> Result<(CellPos, CellLine, Vec<String>), String> {
    let (address, rest) = line.split_once([' ', '\t']).unwrap_or((line, ""));
    let pos: CellPos = address.parse().map_err(|e| format!("{e}"))?;
    let rest = rest.trim();
    let (content, attributes) = if rest.starts_with('=') {
        let (formula, attributes) = split_formula(rest);
        (formula_content(formula.to_string())?, attributes)
    } else {
        let quoted = ["\"", "f\"", "md\""].iter().any(|start| rest.starts_with(start));
        let length = match quoted {
            true => json_string_len(rest).ok_or("the text has no closing quote")?,
            false => rest.find([' ', '\t']).unwrap_or(rest.len()),
        };
        let (content, after) = rest.split_at(length);
        let attributes = words(after)
            .filter(|_| after.is_empty() || after.starts_with([' ', '\t']))
            .ok_or_else(|| format!("`{}` is not an attribute, such as `@input`", after.trim()))?;
        (plain_content(content)?, attributes)
    };

    let mut cell = CellLine::new(content);
    let mut notes = Vec::new();
    for word in attributes {
        if let Err(message) = attribute(&mut cell, pos, word) {
            notes.push(message);
        }
    }
    Ok((pos, cell, notes))
}

/// Takes in one attribute. One this version does not know is kept in `other`. One that it knows but
/// cannot use stays in the file only until the cell changes, so it never takes effect by surprise.
fn attribute(cell: &mut CellLine, pos: CellPos, word: &str) -> Result<(), String> {
    fn once<T>(slot: &mut Option<T>, value: T, word: &str) -> Result<(), String> {
        if slot.is_some() {
            return Err(format!("`{word}` is one attribute too many of its kind"));
        }
        *slot = Some(value);
        Ok(())
    }
    if let Some(name) = word.strip_prefix('@') {
        let Ok(role) = name.parse() else {
            cell.other.push(word.to_string());
            return Err(format!("there is no role `{word}`"));
        };
        return once(&mut cell.role, role, word);
    }
    match word.split_once(':') {
        Some(("fmt", name)) => once(&mut cell.format, name.to_string(), word),
        Some(("style", name)) => once(&mut cell.style, name.to_string(), word),
        Some(("link", to)) => once(&mut cell.link, to.to_string(), word),
        Some(("fill", range)) => {
            let range: CellRange = range.parse().map_err(|e| format!("{e}"))?;
            if range.start != pos {
                return Err(format!("`{word}` must start at {pos}"));
            }
            once(&mut cell.fill, Fill { rows: range.rows(), cols: range.cols() }, word)
        }
        _ => {
            cell.other.push(word.to_string());
            Err(format!("`{word}` is not a known attribute"))
        }
    }
}

/// The attributes in a text, when it holds nothing else.
fn words(text: &str) -> Option<Vec<&str>> {
    let lower = |c: char| c.is_ascii_lowercase();
    let is_name = |s: &str| {
        s.starts_with(lower) && s.chars().all(|c| lower(c) || c.is_ascii_digit() || c == '-')
    };
    let is_attribute = |word: &&str| match word.strip_prefix('@') {
        Some(name) => is_name(name),
        None => word.split_once(':').is_some_and(|(key, v)| is_name(key) && !v.is_empty()),
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    words.iter().all(is_attribute).then_some(words)
}

/// Splits a formula from its attributes: at the first two spaces outside text, quoted names and
/// brackets, when everything after them reads as attributes.
fn split_formula(text: &str) -> (&str, Vec<&str>) {
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if rest.starts_with("  ")
            && let Some(attributes) = words(rest)
        {
            return (&text[..at], attributes);
        }
        at += match c {
            ' ' => rest.len() - rest.trim_start_matches(' ').len(),
            _ => enclosed_len(rest).unwrap_or(c.len_utf8()),
        };
    }
    (text, Vec::new())
}

/// The length of a JSON string at the start of a text, with what stands before it.
fn json_string_len(text: &str) -> Option<usize> {
    let open = text.find('"')?;
    let mut escaped = false;
    for (i, b) in text.bytes().enumerate().skip(open + 1) {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return Some(i + 1),
            _ => {}
        }
    }
    None
}

fn formula_content(formula: String) -> Result<Content, String> {
    match formula.strip_prefix('=') {
        Some(rest) if !rest.trim().is_empty() => Ok(Content::Formula(formula)),
        _ => Err("a formula is `=` and what to calculate".into()),
    }
}

/// Reads anything but a plain formula.
fn plain_content(text: &str) -> Result<Content, String> {
    let string = |json: &str| {
        serde_json::from_str::<String>(json).map_err(|e| format!("`{json}` is not valid text: {e}"))
    };
    match text {
        "" => return Err("the cell has no content; write `blank` for none".into()),
        "blank" => return Ok(Content::Blank),
        "TRUE" => return Ok(Content::Bool(true)),
        "FALSE" => return Ok(Content::Bool(false)),
        _ => {}
    }
    if text.starts_with('"') {
        return Ok(Content::Text(string(text)?.into()));
    }
    if text.starts_with("md\"") {
        return Words::from_markdown(&string(&text[2..])?).map(Content::Text);
    }
    if text.starts_with("f\"") {
        return formula_content(string(&text[1..])?);
    }
    if let Some(error) = ErrorCode::parse(text) {
        return Ok(Content::Error(error));
    }
    if let Some(number) = number(text) {
        return Ok(Content::Number(number));
    }
    if text.starts_with(|c: char| c.is_ascii_digit()) && text.contains('-') {
        return text.parse().map(Content::Date).map_err(|e: crate::date::DateError| e.to_string());
    }
    Err(format!("`{text}` is not a value; text goes in quotes and a formula starts with `=`"))
}

/// A number such as `-2.5` or `1.2e9`. Rust alone would also read `inf`, `.5` and `+1`.
fn number(text: &str) -> Option<f64> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e.strip_prefix(['+', '-']).unwrap_or(e))),
        None => (unsigned, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (mantissa, None),
    };
    let valid = digits(whole) && fraction.is_none_or(digits) && exponent.is_none_or(digits);
    // Adding zero turns -0 into 0.
    text.parse::<f64>().ok().filter(|n| valid && n.is_finite()).map(|n| n + 0.0)
}

fn cell_text(pos: CellPos, cell: &CellLine) -> String {
    let content = match &cell.content {
        Content::Blank => "blank".to_string(),
        Content::Number(n) => number_text(*n),
        Content::Text(text) if text.is_marked() => format!("md{}", json_text(&text.markdown())),
        Content::Text(text) => json_text(text),
        Content::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Content::Date(date) => date.to_string(),
        Content::Error(error) => error.to_string(),
        Content::Formula(formula) => formula.clone(),
    };
    let mut attributes = Vec::new();
    attributes.extend(cell.role.map(|role| format!("@{role}")));
    attributes.extend(cell.format.iter().map(|name| format!("fmt:{name}")));
    attributes.extend(cell.style.iter().map(|name| format!("style:{name}")));
    attributes.extend(cell.link.iter().map(|to| format!("link:{to}")));
    attributes.extend(cell.fill.map(|fill| format!("fill:{}", fill.range(pos))));
    attributes.extend(cell.other.iter().cloned());

    let line = |content: &str| {
        let gap = if attributes.is_empty() { "" } else { "  " };
        format!("{:<4} {content}{gap}{}", pos.to_string(), attributes.join(" "))
    };
    let plain = line(&content);
    if let Content::Formula(formula) = &cell.content {
        // Escape a formula that this line would not give back.
        let risky = formula.contains(['"', '\'', '[']) || formula.contains("  ");
        let lossy = formula.contains(char::is_control)
            || formula.trim() != formula
            || risky && !cell_line(&plain).is_ok_and(|(_, read, _)| read == *cell);
        if lossy {
            return line(&format!("f{}", json_text(formula)));
        }
    }
    plain
}

/// The shortest text that reads back as the same number.
fn number_text(n: f64) -> String {
    let plain = n.to_string();
    if plain.len() > 21 { format!("{n:e}") } else { plain }
}
