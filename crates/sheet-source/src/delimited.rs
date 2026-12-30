//! CSV and TSV files. UTF-8, UTF-16 with its mark, and what is neither is taken for Windows-1252.

use std::borrow::Cow;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use csv::{ByteRecord, ReaderBuilder};
use encoding_rs_io::DecodeReaderBytes;
use sheet_data::{Datum, Inference, Reads};
use sheet_model::files::{SourceFile, SourceFormat};

use crate::{Found, Row, Unread, Wanted, places};

type Csv = csv::Reader<Lines<BufReader<Box<dyn Read>>>>;

fn bad(path: &str, error: impl std::fmt::Display) -> Unread {
    Unread::new(format!("{path} cannot be read: {error}"))
}

/// The text of a file below the rows to skip.
fn text(file: &Path, source: &SourceFile) -> Result<BufReader<Box<dyn Read>>, Unread> {
    let raw = File::open(file).map_err(|e| Unread::gone(format!("{} ({e})", source.path)))?;
    let mut raw = BufReader::with_capacity(1 << 17, raw);
    let start = raw.fill_buf().map_err(|e| bad(&source.path, e))?;
    let marked = start.starts_with(b"\xef\xbb\xbf");
    let wide = start.starts_with(b"\xff\xfe") || start.starts_with(b"\xfe\xff");
    if marked {
        raw.consume(3);
    }
    let bytes: Box<dyn Read> = match wide {
        true => Box::new(DecodeReaderBytes::new(raw)),
        false => Box::new(raw),
    };
    let mut out = BufReader::with_capacity(1 << 17, bytes);
    let mut line = Vec::new();
    for _ in 0..source.skip.unwrap_or(0) {
        line.clear();
        out.read_until(b'\n', &mut line).map_err(|e| bad(&source.path, e))?;
    }
    Ok(out)
}

fn delimiter(source: &SourceFile) -> char {
    source.delimiter.unwrap_or(if source.format == SourceFormat::Tsv { '\t' } else { ',' })
}

/// The longest value in quotes. Past it, the closing quote is missing.
const MOST_QUOTED: usize = 1 << 24;

/// Hands on a file line by line and keeps track of its quotes, which the `csv` crate does not report on:
/// it takes everything after a quote that is never closed as one value.
struct Lines<R> {
    from: R,
    delimiter: u8,
    /// Whether a line with nothing on it is a row, as in a file with one column.
    blank_rows: bool,
    /// Blank rows that count only when another row follows.
    waiting: usize,
    started: bool,
    at: u64,
    /// The line where the quote that is open began, and the bytes since.
    open: Option<(u64, usize)>,
    out: Vec<u8>,
    given: usize,
    failed: Option<std::io::Error>,
}

impl<R: BufRead> Lines<R> {
    /// Puts the next line into `out`. Nothing there means that the file has ended.
    fn next(&mut self) -> std::io::Result<()> {
        self.out.clear();
        self.given = 0;
        let mut line = std::mem::take(&mut self.out);
        while self.from.read_until(b'\n', &mut line)? > 0 {
            self.at += 1;
            let blank = self.open.is_none() && matches!(&line[..], b"\n" | b"\r\n" | b"\r");
            if blank && self.blank_rows && self.started {
                self.waiting += 1;
                line.clear();
                continue;
            }
            self.started |= !blank;
            if self.open.is_some() || line.contains(&b'"') {
                self.quotes(&line);
            }
            if self.open.is_some_and(|(_, held)| held > MOST_QUOTED) {
                return Err(self.unclosed());
            }
            if self.waiting > 0 {
                let mut rows = b"\"\"\n".repeat(std::mem::take(&mut self.waiting));
                rows.append(&mut line);
                line = rows;
            }
            self.out = line;
            return Ok(());
        }
        if self.open.is_some() { Err(self.unclosed()) } else { Ok(()) }
    }

    fn quotes(&mut self, line: &[u8]) {
        let mut start = self.open.is_none();
        let mut i = 0;
        while i < line.len() {
            let b = line[i];
            if self.open.is_some() {
                if b == b'"' && line.get(i + 1) == Some(&b'"') {
                    i += 1;
                } else if b == b'"' {
                    self.open = None;
                }
            } else if b == b'"' && start {
                self.open = Some((self.at, 0));
            }
            start = self.open.is_none() && (b == self.delimiter || b == b'\r');
            i += 1;
        }
        if let Some((_, held)) = &mut self.open {
            *held += line.len();
        }
    }

    fn unclosed(&self) -> std::io::Error {
        let line = self.open.map_or(0, |(line, _)| line);
        std::io::Error::other(format!("the quote that opens in line {line} is never closed"))
    }
}

impl<R: BufRead> Read for Lines<R> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        // As many lines as fit, since the reader asks for a block at a time.
        let mut done = 0;
        while done < into.len() {
            if self.given == self.out.len() {
                // What came before a problem is handed on first, so the header can still be read.
                match self.failed.take().map_or_else(|| self.next(), Err) {
                    Err(e) if done > 0 => {
                        self.failed = Some(e);
                        break;
                    }
                    result => result?,
                }
                if self.out.is_empty() {
                    break;
                }
            }
            let some = (self.out.len() - self.given).min(into.len() - done);
            into[done..done + some].copy_from_slice(&self.out[self.given..self.given + some]);
            self.given += some;
            done += some;
        }
        Ok(done)
    }
}

/// Opens a file and reads its header.
fn begin(file: &Path, source: &SourceFile) -> Result<(Csv, Vec<String>), Unread> {
    let mut csv = open(file, source, false)?;
    let mut names = header(&mut csv, &source.path)?;
    if names.len() == 1 {
        csv = open(file, source, true)?;
        names = header(&mut csv, &source.path)?;
    }
    Ok((csv, names))
}

fn open(file: &Path, source: &SourceFile, blank_rows: bool) -> Result<Csv, Unread> {
    let delimiter = u8::try_from(delimiter(source)).ok().filter(u8::is_ascii);
    let delimiter = delimiter.ok_or_else(|| {
        Unread::new(
            "the delimiter has to be a plain character, such as a comma, a semicolon or a tab",
        )
    })?;
    let text = Lines {
        from: text(file, source)?,
        delimiter,
        blank_rows,
        waiting: 0,
        started: false,
        at: u64::from(source.skip.unwrap_or(0)),
        open: None,
        out: Vec::new(),
        given: 0,
        failed: None,
    };
    Ok(ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text))
}

/// The delimiter that a file which does not say seems to use: the one that gives its first rows as many
/// values as its header, and then the one that gives the most.
fn sniff(file: &Path, source: &SourceFile) -> Result<char, Unread> {
    let usual = delimiter(source);
    let mut best = (usual, (false, 1, false));
    for mark in [',', ';', '\t', '|'] {
        let mut csv = open(file, &SourceFile { delimiter: Some(mark), ..source.clone() }, false)?;
        let mut record = ByteRecord::new();
        let mut next = || csv.read_byte_record(&mut record).map(|more| more.then(|| record.len()));
        // Read by the wrong delimiter, a good file can seem broken.
        let Ok(Some(wide)) = next() else { continue };
        let mut even = true;
        for _ in 0..20 {
            match next() {
                Ok(Some(found)) => even &= found == wide,
                Ok(None) => break,
                Err(_) => {
                    even = false;
                    break;
                }
            }
        }
        let score = (even, wide, mark == usual);
        if wide > 1 && score > best.1 {
            best = (mark, score);
        }
    }
    Ok(best.0)
}

fn field(bytes: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0,
    }
}

fn header(csv: &mut Csv, path: &str) -> Result<Vec<String>, Unread> {
    let mut record = ByteRecord::new();
    if !csv.read_byte_record(&mut record).map_err(|e| bad(path, e))? {
        return Err(Unread::new(format!("{path} is empty")));
    }
    Ok(record.iter().map(|name| field(name).trim().to_string()).collect())
}

/// Reads the rows below the header. A row with a value too many or too few would put its values
/// under the wrong header, so it is not read past.
fn rows(
    csv: &mut Csv,
    source: &SourceFile,
    wide: usize,
    mut row: impl FnMut(u64, &ByteRecord) -> bool,
) -> Result<u64, Unread> {
    let mut record = ByteRecord::new();
    let mut count = 0;
    while csv.read_byte_record(&mut record).map_err(|e| bad(&source.path, e))? {
        count += 1;
        let extra = record.len() > wide && record.iter().skip(wide).any(|f| !f.is_empty());
        if record.len() < wide || extra {
            let line =
                record.position().map_or(0, |p| p.line()) + u64::from(source.skip.unwrap_or(0));
            return Err(Unread::new(format!(
                "line {line} of {} has {} values and the header has {wide}; put the file right, or set \
                 `skip` to the lines above the header",
                source.path,
                record.len()
            )));
        }
        if !row(count, &record) {
            break;
        }
    }
    Ok(count)
}

pub fn discover(file: &Path, source: &SourceFile, empty: &[String]) -> Result<Found, Unread> {
    let mut source = source.clone();
    if source.delimiter.is_none() {
        let found = sniff(file, &source)?;
        source.delimiter = (found != delimiter(&source)).then_some(found);
    }
    let (mut csv, headers) = begin(file, &source)?;
    let mut columns = vec![Inference::new(source.decimal); headers.len()];
    let mut foreign = false;
    let count = rows(&mut csv, &source, headers.len(), |_, record| {
        for (column, value) in columns.iter_mut().zip(record) {
            let text = field(value);
            foreign |= matches!(text, Cow::Owned(_));
            column.see(&text, empty);
        }
        true
    })?;
    Inference::settle_marks(&mut columns);
    let columns = headers.into_iter().zip(columns.into_iter().map(Inference::finish)).collect();
    let mut notes = Vec::new();
    if foreign {
        notes.push(
            "The file is not UTF-8, so it was read as Windows-1252. Check its accents.".into(),
        );
    }
    Ok(Found { source, columns, rows: count, notes })
}

pub fn scan(file: &Path, from: &Reads, columns: &mut [Wanted], row: Row) -> Result<(), Unread> {
    let (mut csv, headers) = begin(file, &from.source)?;
    let wide = headers.len();
    let places = places(&from.source.path, headers, columns)?;
    rows(&mut csv, &from.source, wide, |at, record| {
        let texts: Vec<Cow<str>> = places.iter().map(|place| field(&record[*place])).collect();
        let values = columns.iter_mut().zip(&texts);
        let values: Vec<Datum> = values.map(|(c, text)| c.text(at, text, &from.empty)).collect();
        row(&values)
    })?;
    Ok(())
}
