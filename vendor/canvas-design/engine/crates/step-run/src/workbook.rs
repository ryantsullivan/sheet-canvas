//! How a workbook looks when it opens. DuckDB writes the cells, with columns too narrow for a date and formats that read
//! as another date where the month comes first. Here the sheet gets widths, and its cells the formats of Excel.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::bufread::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};

use crate::results::{Kind, kind};
use crate::store::Column;

/// How a column shows.
pub(crate) struct Look {
    /// In digits.
    width: u64,
    /// How many decimals each number has.
    decimals: usize,
}

/// A text that is longer runs on, or is cut off by the next cell.
const WIDEST: u64 = 60;

impl Look {
    /// `longest` is the length of its longest value as text. With `as_text` its values are written as text.
    pub fn of(column: &Column, longest: u64, as_text: bool) -> Look {
        let mut decimals = 0;
        let values = match (column.kind.as_str(), kind(&column.kind)) {
            _ if as_text => longest,
            ("TIME", _) => 8,
            // Excel's own formats follow the person's computer, so these are for the longest of them.
            (_, Kind::Date) => 10,
            (_, Kind::DateTime) => 19,
            // Excel rounds one that does not fit.
            (_, Kind::Number) => longest.min(12),
            (of, Kind::Decimal) => {
                let scale = of.trim_end_matches(')').rsplit(',').next();
                decimals = scale.and_then(|scale| scale.trim().parse().ok()).unwrap_or_default();
                longest
            }
            _ => longest,
        };
        let named = column.name.chars().count() as u64;
        Look { width: values.max(named).clamp(7, WIDEST) + 2, decimals }
    }
}

const SHEET: &str = "xl/worksheets/sheet1.xml";
const STYLES: &str = "xl/styles.xml";
/// The formats that DuckDB's cells name: general, date, moment, time of day, moment with parts of a second, yes or no.
/// These are Excel's own, which follow the person's computer.
const FORMATS: [u32; 6] = [0, 14, 22, 21, 22, 0];

/// The formats, with one more for each number of decimals in `scales`.
fn styles(scales: &[usize]) -> String {
    let own = |n: usize| 164 + n;
    let formats: String = scales
        .iter()
        .enumerate()
        .map(|(n, scale)| {
            format!(r#"<numFmt numFmtId="{}" formatCode="0.{}"/>"#, own(n), "0".repeat(*scale))
        })
        .collect();
    let formats = match scales.len() {
        0 => String::new(),
        count => format!(r#"<numFmts count="{count}">{formats}</numFmts>"#),
    };
    let ids = FORMATS.iter().map(|id| *id as usize).chain((0..scales.len()).map(own));
    let cells: String = ids
        .map(|id| {
            let apply = if id == 0 { "" } else { r#" applyNumberFormat="1""# };
            format!(r#"<xf numFmtId="{id}" fontId="0" fillId="0" borderId="0" xfId="0"{apply}/>"#)
        })
        .collect();
    let count = FORMATS.len() + scales.len();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{formats}<fonts count="1"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="{count}">{cells}</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>
"#
    )
}

fn odd() -> io::Error {
    io::Error::other("The workbook does not look as expected.")
}

/// The number of a column from the name of a cell, such as 27 for `AB12`.
fn place(cell: &[u8]) -> Option<usize> {
    let letters = cell.iter().take_while(|c| c.is_ascii_uppercase());
    letters.fold(0, |n, c| n * 26 + usize::from(c - b'A') + 1).checked_sub(1)
}

/// Copy a sheet with widths, and with the format in `cells` for the numbers of each column.
fn sheet(
    mut from: impl BufRead,
    to: &mut impl Write,
    looks: &[Look],
    cells: &[Option<usize>],
) -> io::Result<()> {
    let mut started = false;
    let mut part = Vec::new();
    // Each part ends with a tag, since a value never has `<` in it.
    while from.read_until(b'>', &mut part)? > 0 {
        let tag = part.iter().rposition(|c| *c == b'<').unwrap_or(part.len());
        if !started && &part[tag..] == b"<sheetData>" {
            started = true;
            to.write_all(&part[..tag])?;
            if !looks.is_empty() {
                to.write_all(b"<cols>")?;
                for (n, Look { width, .. }) in looks.iter().enumerate() {
                    let n = n + 1;
                    write!(to, r#"<col min="{n}" max="{n}" width="{width}" customWidth="1"/>"#)?;
                }
                to.write_all(b"</cols>")?;
            }
            to.write_all(b"<sheetData>")?;
        } else {
            // A number has nothing but its place. A text says that it is one.
            let cell = part[tag..].strip_prefix(b"<c r=\"").and_then(|c| c.strip_suffix(b"\">"));
            let cell = cell.filter(|cell| !cell.contains(&b'"'));
            let format = cell.and_then(place).and_then(|n| *cells.get(n)?);
            match format {
                Some(format) => {
                    to.write_all(&part[..part.len() - 1])?;
                    write!(to, r#" s="{format}">"#)?;
                }
                None => to.write_all(&part)?,
            }
        }
        part.clear();
    }
    if started { Ok(()) } else { Err(odd()) }
}

/// Something in a zip.
struct Entry {
    name: Vec<u8>,
    /// Its line in the list at the end.
    line: Vec<u8>,
    starts: u32,
}

/// Counts and sums up what goes through it.
struct Counted<W> {
    to: W,
    sum: Crc,
    long: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let long = self.to.write(bytes)?;
        self.sum.update(&bytes[..long]);
        self.long += long as u64;
        Ok(long)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

fn two(of: &[u8], at: usize) -> io::Result<u16> {
    let bytes = of.get(at..at + 2).ok_or_else(odd)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn four(of: &[u8], at: usize) -> io::Result<u32> {
    Ok(u32::from(two(of, at)?) | u32::from(two(of, at + 2)?) << 16)
}

fn small(long: u64) -> io::Result<u32> {
    let why = "The workbook would be too large. Save it as .csv.";
    u32::try_from(long).map_err(|_| io::Error::other(why))
}

/// The list at the end of a zip, which says where everything in it is.
fn entries(file: &mut File) -> io::Result<Vec<Entry>> {
    let size = file.metadata()?.len();
    let mut end = [0; 22];
    file.seek(SeekFrom::Start(size.checked_sub(22).ok_or_else(odd)?))?;
    file.read_exact(&mut end)?;
    if !end.starts_with(b"PK\x05\x06") {
        return Err(odd());
    }
    if four(&end, 16)? == u32::MAX {
        small(u64::MAX)?;
    }
    let mut list = vec![0; four(&end, 12)? as usize];
    file.seek(SeekFrom::Start(four(&end, 16)?.into()))?;
    file.read_exact(&mut list)?;
    let (mut entries, mut at) = (Vec::new(), 0);
    while at < list.len() {
        let named = usize::from(two(&list, at + 28)?);
        let to =
            at + 46 + named + usize::from(two(&list, at + 30)?) + usize::from(two(&list, at + 32)?);
        let line = list.get(at..to).filter(|line| line.starts_with(b"PK\x01\x02"));
        let line = line.ok_or_else(odd)?.to_vec();
        if [20, 24, 42].into_iter().any(|at| four(&line, at).ok() == Some(u32::MAX)) {
            small(u64::MAX)?;
        }
        entries.push(Entry { name: line[46..46 + named].to_vec(), starts: four(&line, 42)?, line });
        at = to;
    }
    Ok(entries)
}

/// Give the workbook that DuckDB wrote at `path` its formats and widths. One that looks different is an error, since
/// DuckDB's version is fixed.
pub(crate) fn dress(path: &Path, looks: &[Look]) -> io::Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(".dressed");
    let beside = Path::new(&beside);
    let done = copy(path, beside, looks).and_then(|()| fs::rename(beside, path));
    if done.is_err() {
        let _ = fs::remove_file(beside);
    }
    done
}

fn copy(from: &Path, to: &Path, looks: &[Look]) -> io::Result<()> {
    let mut scales: Vec<usize> = looks.iter().map(|l| l.decimals).filter(|d| *d > 0).collect();
    scales.sort_unstable();
    scales.dedup();
    let format = |look: &Look| Some(FORMATS.len() + scales.binary_search(&look.decimals).ok()?);
    let cells: Vec<Option<usize>> = looks.iter().map(format).collect();

    let mut file = File::open(from)?;
    let entries = entries(&mut file)?;
    if [SHEET, STYLES].iter().any(|n| !entries.iter().any(|e| e.name == n.as_bytes())) {
        return Err(odd());
    }
    let mut out = BufWriter::new(File::create(to)?);
    let mut list = Vec::new();
    for entry in &entries {
        let mut head = [0; 30];
        file.seek(SeekFrom::Start(entry.starts.into()))?;
        file.read_exact(&mut head)?;
        let skip = i64::from(two(&head, 26)?) + i64::from(two(&head, 28)?);
        file.seek(SeekFrom::Current(skip))?;
        let packed = (&file).take(four(&entry.line, 20)?.into());

        let starts = out.stream_position()?;
        let mut line = entry.line.clone();
        // The sums and sizes are known only at the end, and go in front of it then.
        let head = |line: &[u8]| {
            let mut head = b"PK\x03\x04".to_vec();
            head.extend(&line[6..30]);
            head.extend([0, 0]);
            head.extend(&entry.name);
            head
        };
        let flags = two(&line, 8)? & !8;
        line[8..10].copy_from_slice(&flags.to_le_bytes());
        out.write_all(&head(&line))?;
        let begins = out.stream_position()?;
        let is_sheet = entry.name == SHEET.as_bytes();
        if is_sheet || entry.name == STYLES.as_bytes() {
            let (sum, long) = {
                let packer = DeflateEncoder::new(&mut out, Compression::fast());
                let mut whole = Counted { to: packer, sum: Crc::new(), long: 0 };
                if is_sheet {
                    let text = BufReader::with_capacity(
                        1 << 16,
                        DeflateDecoder::new(BufReader::new(packed)),
                    );
                    let mut buffer = BufWriter::with_capacity(1 << 16, &mut whole);
                    sheet(text, &mut buffer, looks, &cells)?;
                    buffer.flush()?;
                } else {
                    whole.write_all(styles(&scales).as_bytes())?;
                }
                whole.to.finish()?;
                (whole.sum.sum(), whole.long)
            };
            let packed = small(out.stream_position()? - begins)?;
            line[10..12].copy_from_slice(&8u16.to_le_bytes());
            for (at, value) in [(16, sum), (20, packed), (24, small(long)?)] {
                line[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            let ends = out.stream_position()?;
            out.seek(SeekFrom::Start(starts))?;
            out.write_all(&head(&line))?;
            out.seek(SeekFrom::Start(ends))?;
        } else {
            io::copy(&mut { packed }, &mut out)?;
        }
        line[42..46].copy_from_slice(&small(starts)?.to_le_bytes());
        list.extend(line);
    }
    let at = small(out.stream_position()?)?;
    out.write_all(&list)?;
    let count = (entries.len() as u16).to_le_bytes();
    let mut end = b"PK\x05\x06\0\0\0\0".to_vec();
    end.extend([count, count].concat());
    end.extend([small(list.len() as u64)?.to_le_bytes(), at.to_le_bytes()].concat());
    end.extend([0, 0]);
    out.write_all(&end)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_columns_of_a_sheet() {
        assert_eq!(
            ["A1", "Z9", "AA10", "AB12"].map(|c| place(c.as_bytes())),
            [0, 25, 26, 27].map(Some)
        );
        assert_eq!(place(b"12"), None);
    }

    #[test]
    fn a_column_is_as_wide_as_its_values_or_its_name() {
        let look = |name: &str, kind: &str, longest| {
            let column = Column { name: name.into(), kind: kind.into() };
            let look = Look::of(&column, longest, false);
            (look.width, look.decimals)
        };
        assert_eq!(look("day", "DATE", 10), (12, 0));
        assert_eq!(look("amount", "DECIMAL(18,2)", 10), (12, 2));
        assert_eq!(look("a long name for this", "INTEGER", 3), (22, 0));
        assert_eq!(look("note", "VARCHAR", 900), (62, 0));
    }
}
