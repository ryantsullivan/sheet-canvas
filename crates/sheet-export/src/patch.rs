//! Finishes the package rust_xlsxwriter writes, in fourteen places its interface does not reach.
//!
//! - It guesses the type of a calculated value from its text, so the text `2027` would become a
//!   number, `nan` a number no reader accepts, and an empty text a zero. We mark every text result
//!   with a private character, which settles the guess, and take the mark out here.
//! - It has no cell for a typed error value, so we write a formula with a marked result and take the
//!   formula out here.
//! - It does not mark the formulas of a table's columns and totals as arrays, so we do.
//! - It makes a fixed array formula a spilling one when it calls a newer function.
//! - It reads quotes and functions inside column names, and `_xlfn.` inside text, as if they were part
//!   of the formula, and a chart's title such as `Plan!A1` as a reference. We hide those characters from it and put them back here.
//! - It takes a theme only from a file on disk, so we put the kit's colours and font into Office's.
//! - A chart's title has one font, so we give the smaller lines under it their own.
//! - It keeps a copy of a chart's data only for typed values, and leaves formula cells empty. Many
//!   viewers draw that copy, so we write it from the calculated values.
//! - It links a label to one cell in a way that only Excel reads, so we give the labels a range.
//! - It asks for the x values of every scatter chart, where Excel numbers the points of one without
//!   any. We point those at the last cell of a sheet and take them out here.
//! - It has no scenarios, no PivotTables and no threaded comments, so we add them.
//! - Excel lays the columns of a second axis over those of the first, so we make them narrower.

use std::io::{Cursor, Read, Write};

use rust_xlsxwriter as xl;
use sheet_model::{CellRange, CellValue};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::arrays::{Ranges, needs_mark};
use crate::book::{Book, ChartLook, Filter, Sheet, Table};
use crate::formula::{closing, is_word, quoted};
use crate::pivots::Parts;
use crate::threads;
use crate::xlsx::{ExportError, excel, number};
use sheet_model::functions::is_function;
use sheet_model::numfmt::NumberFormat;

/// Private-use characters. They are only ever read right after `<v>`, where the writer put them, so
/// text that holds one itself is safe.
pub const TEXT_MARK: char = '\u{E000}';
pub const ERROR_MARK: char = '\u{E001}';

/// Stands after the name of a function that is not Excel's own, so the writer does not find a newer
/// function at its end, as in `NET_DAYS(…)`.
const NOT_EXCELS: char = '\u{FDD6}';

/// Starts a smaller line in a chart's title.
const NEW_LINE: char = '\u{FDD7}';

/// Signs that mean something in a formula but not in a column name, a text or a title, and the private
/// characters that stand in for them while the writer reads the formula. Unicode sets these aside for a program's
/// own use, so no text a person types holds them.
const HIDDEN: [(char, char); 6] = [
    ('\'', '\u{FDD0}'),
    ('"', '\u{FDD1}'),
    ('(', '\u{FDD2}'),
    ('.', '\u{FDD3}'),
    ('!', '\u{FDD4}'),
    ('=', '\u{FDD5}'),
];

fn hidden(part: &str) -> impl Iterator<Item = char> {
    part.chars().map(|c| HIDDEN.iter().find(|(sign, _)| *sign == c).map_or(c, |(_, h)| *h))
}

/// A title for a chart. The writer would read `Plan!A1` or `=(x)` as a reference.
pub fn title(text: &str) -> String {
    hidden(text).collect()
}

/// A chart's title with smaller lines under it, for [`split_title`] to take apart.
pub fn titles(first: Option<&str>, under: &[Option<&str>]) -> Option<String> {
    let mut out = title(first.unwrap_or_default());
    for line in under.iter().flatten() {
        out.push(NEW_LINE);
        out.extend(hidden(line));
    }
    (!out.is_empty()).then_some(out)
}

/// Gives the points a line sets apart a dot. The writer below us only colours a marker, and the line
/// has none.
fn dots(xml: String) -> String {
    const MARKER: &str = "\"/><c:marker><c:spPr>";
    if !xml.contains("<c:dPt>") {
        return xml;
    }
    let xml =
        xml.replace(MARKER, "\"/><c:marker><c:symbol val=\"circle\"/><c:size val=\"7\"/><c:spPr>");
    // A point has a line of its own, the one that leads to it. It is given the look of the series,
    // because Excel would pick one for a point that says nothing.
    let mut out = String::new();
    for (i, series) in xml.split("<c:ser>").enumerate() {
        if i > 0 {
            out.push_str("<c:ser>");
        }
        let points = series.find("<c:dPt>").unwrap_or(series.len());
        let (head, points) = series.split_at(points);
        let look = head.find("<c:spPr>").and_then(|from| {
            let to = head[from..].find("</c:spPr>")? + from + "</c:spPr>".len();
            Some(&head[from..to])
        });
        out.push_str(head);
        match look {
            Some(look) => {
                out.push_str(
                    &points.replace("</c:marker></c:dPt>", &format!("</c:marker>{look}</c:dPt>")),
                );
            }
            None => out.push_str(points),
        }
    }
    out
}

/// Takes out x values that are only there because the writer below us asks for them.
fn numbered(xml: String) -> String {
    const NONE: &str = "!$XFD$1048576</c:f>";
    if !xml.contains(NONE) {
        return xml;
    }
    let mut parts = xml.split("<c:xVal>");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        match part.split_once("</c:xVal>") {
            Some((x, after)) if x.contains(NONE) => out.push_str(after),
            _ => {
                out.push_str("<c:xVal>");
                out.push_str(part);
            }
        }
    }
    out
}

/// Makes the columns on the second axis narrower than those on the first, which they lie in front of
/// and could hide. The writer below us has one width for both.
fn narrow(xml: String) -> String {
    const GROUP: &str = "<c:barChart>";
    let groups: Vec<&str> = xml.split(GROUP).collect();
    let [before, first, second] = groups[..] else { return xml };
    // Lines of the same chart come after its columns.
    let count = |group: &str| {
        let group = group.split("</c:barChart>").next().unwrap_or_default();
        group.matches("<c:ser>").count().max(1) as f64
    };
    // A gap is a share of one column, in percent. The writer leaves out Excel's own, 150.
    let gap = first
        .split_once("<c:gapWidth val=\"")
        .and_then(|(_, after)| after.split_once('"')?.0.parse::<f64>().ok())
        .unwrap_or(150.0);
    let (gap, behind) = widths(gap, count(first), count(second));
    [before, &with_gap(first, gap), &with_gap(second, behind)].join(GROUP)
}

/// The gaps of the columns on the first axis and of those in front of them, which take half their
/// width together. Excel has no gap over 500, so with many in front the ones behind grow instead.
fn widths(gap: f64, behind: f64, front: f64) -> (f64, f64) {
    let wanted = (2.0 * (behind + gap / 100.0) / behind - 1.0) * front * 100.0;
    if wanted <= 500.0 {
        return (gap, wanted.round());
    }
    let share = (2.0 * front / (front + 5.0)).min(1.0);
    (((behind / share - behind) * 100.0).round().min(gap), 500.0)
}

fn with_gap(group: &str, gap: f64) -> String {
    let tag = format!("<c:gapWidth val=\"{gap}\"/>");
    if let Some((before, after)) = group.split_once("<c:gapWidth") {
        let after = after.split_once("/>").map_or("", |(_, after)| after);
        return format!("{before}{tag}{after}");
    }
    let next = group.find("<c:overlap").or_else(|| group.find("<c:axId")).unwrap_or(group.len());
    format!("{}{tag}{}", &group[..next], &group[next..])
}

/// Gives each line of a chart's title a paragraph, with those after the first in the text's font.
fn split_title(xml: String, look: &ChartLook) -> String {
    let Some(mark) = xml.find(NEW_LINE) else { return xml };
    let (Some(start), Some(end)) = (xml[..mark].rfind("<a:p>"), xml[mark..].find("</a:p>")) else {
        return xml;
    };
    let end = mark + end + "</a:p>".len();
    let whole = &xml[start..end];
    let Some(text) = whole.find("<a:t>").map(|at| at + "<a:t>".len()) else { return xml };
    let (before, text) = whole.split_at(text);
    let mut lines = text.trim_end_matches("</a:t></a:r></a:p>").split(NEW_LINE);
    let color = look
        .text
        .map(|color| format!("<a:solidFill><a:srgbClr val=\"{color:06X}\"/></a:solidFill>"));
    let font =
        look.font.as_ref().map(|font| format!("<a:latin typeface=\"{}\"/>", attribute(font)));
    let small = format!(
        "sz=\"{}\" b=\"0\">{}{}",
        (look.size * 100.0).round(),
        color.unwrap_or_default(),
        font.unwrap_or_default()
    );
    let mut out = xml[..start].to_string();
    if let Some(first) = lines.next().filter(|first| !first.is_empty()) {
        out.push_str(&format!("{before}{first}</a:t></a:r></a:p>"));
    }
    for line in lines {
        out.push_str(&format!(
            "<a:p><a:pPr><a:defRPr {small}</a:defRPr></a:pPr><a:r><a:rPr lang=\"en-US\" {small}</a:rPr>\
             <a:t>{line}</a:t></a:r></a:p>"
        ));
    }
    out + &xml[end..]
}

/// Office's theme with the book's own colours and font.
fn dress_theme(mut xml: String, book: &Book) -> String {
    if let Some(theme) = &book.theme
        && let (Some(start), Some(end)) = (xml.find("<a:clrScheme"), xml.find("</a:clrScheme>"))
    {
        const PLACES: [&str; 12] = [
            "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5",
            "accent6", "hlink", "folHlink",
        ];
        let name = attribute(&theme.name);
        let mut colors = format!("<a:clrScheme name=\"{name}\">");
        for (place, color) in PLACES.iter().zip(theme.colors) {
            colors.push_str(&format!("<a:{place}><a:srgbClr val=\"{color:06X}\"/></a:{place}>"));
        }
        xml.replace_range(start..end, &colors);
        xml = xml.replacen("name=\"Office Theme\"", &format!("name=\"{name}\""), 1);
    }
    if let Some((font, _)) = &book.font {
        for part in ["<a:majorFont><a:latin typeface=\"", "<a:minorFont><a:latin typeface=\""] {
            if let Some(start) = xml.find(part).map(|at| at + part.len())
                && let Some(length) = xml[start..].find('"')
            {
                xml.replace_range(start..start + length, &attribute(font));
            }
        }
    }
    xml
}

pub fn attribute(text: &str) -> String {
    // A reader turns a bare line break or tab in an attribute into a space.
    let text = escape(text).replace('"', "&quot;").replace('\n', "&#10;");
    text.replace('\r', "&#13;").replace('\t', "&#9;")
}

/// Hides the signs inside column names and texts from the writer below us.
pub fn hide(stored: &str) -> String {
    let mut out = String::with_capacity(stored.len());
    let mut rest = stored;
    while let Some(c) = rest.chars().next() {
        let end = match c {
            '"' | '\'' => quoted(rest),
            '[' => closing(rest).unwrap_or(rest.len()),
            c if is_word(c) => rest.find(|c| !is_word(c)).unwrap_or(rest.len()),
            c => c.len_utf8(),
        };
        let (part, after) = rest.split_at(end);
        match c {
            '[' => out.extend(hidden(part)),
            '"' => out.push_str(&part.replace("_xlfn.", "_xlfn\u{FDD3}")),
            _ => out.push_str(part),
        }
        if is_word(c) && after.starts_with('(') && !is_function(part) {
            out.push(NOT_EXCELS);
        }
        rest = after;
    }
    out
}

fn show(mut xml: String) -> String {
    if xml.contains(NOT_EXCELS) {
        xml = xml.replace(NOT_EXCELS, "");
    }
    for (sign, hidden) in HIDDEN {
        if xml.contains(hidden) {
            xml = xml.replace(hidden, &sign.to_string());
        }
    }
    xml
}

pub fn finish(package: &[u8], book: &Book, ranges: &Ranges) -> Result<Vec<u8>, ExportError> {
    let mut parts = ZipArchive::new(Cursor::new(package))?;
    let mut added = Parts::of(book, |name| {
        let mut xml = String::new();
        parts.by_name(name)?.read_to_string(&mut xml)?;
        Ok(xml)
    })?;
    threads::add(book, &mut added);
    let mut out = ZipWriter::new(Cursor::new(Vec::with_capacity(package.len())));
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for i in 0..parts.len() {
        let mut part = parts.by_index(i)?;
        let name = part.name()?.into_owned();
        let sheet = name.starts_with("xl/worksheets/sheet");
        let chart = name.starts_with("xl/charts/chart");
        let table = name.starts_with("xl/tables/table");
        let theme = name.starts_with("xl/theme/");
        let notes = name.starts_with("xl/comments");
        let extended = added.touches(&name);
        if !sheet && !chart && !table && !theme && !notes && !extended {
            out.raw_copy_file(part)?;
            continue;
        }
        let mut xml = String::new();
        part.read_to_string(&mut xml)?;
        let xml = show(xml);
        let xml = match () {
            () if sheet => add_scenarios(fix_arrays(settle(xml), &name, book), &name, book),
            () if table => add_filters(mark_arrays(&xml, ranges), book),
            () if notes => threads::tie(xml),
            () if extended => added.extend(&name, xml),
            () if theme => dress_theme(xml, book),
            () => {
                let xml = cell_labels(dots(fill_caches(&numbered(xml), book)));
                split_title(narrow(xml), &book.chart_look)
            }
        };
        out.start_file(name, options)?;
        out.write_all(xml.as_bytes())?;
    }
    for (name, xml) in added.finish() {
        out.start_file(name, options)?;
        out.write_all(xml.as_bytes())?;
    }
    Ok(out.finish()?.into_inner())
}

/// Takes the marks out of a sheet part.
fn settle(mut xml: String) -> String {
    if xml.contains(ERROR_MARK) {
        for error in ["#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A"] {
            let marked = format!(" t=\"str\"><f>{error}</f><v>{ERROR_MARK}{error}</v>");
            xml = xml.replace(&marked, &format!(" t=\"e\"><v>{error}</v>"));
        }
    }
    xml.replace(&format!("<v>{TEXT_MARK}"), "<v>")
}

fn sheet_of<'a>(part: &str, book: &'a Book) -> Option<&'a Sheet> {
    let number = part.trim_start_matches("xl/worksheets/sheet").trim_end_matches(".xml");
    book.sheets.get(number.parse::<usize>().ok()?.checked_sub(1)?)
}

/// Puts a sheet's scenarios right after its cells, where the file format wants them.
fn add_scenarios(mut xml: String, part: &str, book: &Book) -> String {
    let Some(sheet) = sheet_of(part, book).filter(|sheet| !sheet.scenarios.is_empty()) else {
        return xml;
    };
    let ends = ["</sheetData>", "<sheetData/>"];
    let Some(at) = ends.iter().find_map(|end| Some(xml.find(end)? + end.len())) else {
        return xml;
    };
    let mut out = String::from("<scenarios>");
    for one in &sheet.scenarios {
        let count = one.inputs.len();
        let name = attribute(&one.name);
        out.push_str(&format!("<scenario name=\"{name}\" locked=\"1\" count=\"{count}\""));
        if let Some(note) = &one.note {
            out.push_str(&format!(" comment=\"{}\"", attribute(note)));
        }
        out.push('>');
        for (at, value) in &one.inputs {
            let value = match value {
                CellValue::Number(n) => number(*n),
                CellValue::Bool(yes) => if *yes { "TRUE" } else { "FALSE" }.into(),
                CellValue::Text(text) => attribute(text),
                CellValue::Blank | CellValue::Error { .. } => String::new(),
            };
            out.push_str(&format!("<inputCells r=\"{at}\" val=\"{value}\"/>"));
        }
        out.push_str("</scenario>");
    }
    out.push_str("</scenarios>");
    xml.insert_str(at, &out);
    xml
}

/// A fixed array formula keeps its range. The writer turns one that calls a newer function into a
/// spilling one, so its mark comes off here.
fn fix_arrays(mut xml: String, part: &str, book: &Book) -> String {
    let Some(sheet) = sheet_of(part, book) else { return xml };
    for (at, cell) in &sheet.cells {
        if cell.array.is_none_or(|array| array.dynamic) {
            continue;
        }
        let Some(start) = xml.find(&format!("<c r=\"{at}\"")) else { continue };
        let end = xml[start..].find('>').map_or(xml.len(), |i| start + i);
        let tag = xml[start..end].replace(" cm=\"1\"", "");
        xml.replace_range(start..end, &tag);
    }
    xml
}

/// Marks the column and totals formulas of a table that work on whole arrays.
fn mark_arrays(xml: &str, ranges: &Ranges) -> String {
    let mut xml = xml.to_string();
    for tag in ["calculatedColumnFormula", "totalsRowFormula"] {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let mut parts = xml.split(&open);
        let mut out = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let formula = part.split(&close).next().unwrap_or_default();
            if needs_mark(&unescape(formula), ranges) {
                out.push_str(&format!("<{tag} array=\"1\">"));
            } else {
                out.push_str(&open);
            }
            out.push_str(part);
        }
        xml = out;
    }
    xml
}

/// Puts what the menus of a table's headers have chosen into its part. The writer has no place for it.
fn add_filters(xml: String, book: &Book) -> String {
    let mut tables = book.sheets.iter().flat_map(|sheet| &sheet.tables);
    let own = |table: &&Table| xml.contains(&format!(" displayName=\"{}\"", escape(&table.name)));
    let Some(table) = tables.find(own).filter(|table| !table.filters.is_empty()) else {
        return xml;
    };
    let mut inside = String::new();
    for (col, filter) in &table.filters {
        inside.push_str(&format!("<filterColumn colId=\"{col}\">"));
        match filter {
            Filter::Values { texts, days, blank } => {
                inside.push_str(if *blank { "<filters blank=\"1\">" } else { "<filters>" });
                for text in texts {
                    inside.push_str(&format!("<filter val=\"{}\"/>", escape(text)));
                }
                for (year, month, day) in days {
                    inside.push_str(&format!(
                        "<dateGroupItem year=\"{year}\" month=\"{month}\" day=\"{day}\" \
                         dateTimeGrouping=\"day\"/>"
                    ));
                }
                inside.push_str("</filters>");
            }
            Filter::Compare { both, with } => {
                inside.push_str(if *both {
                    "<customFilters and=\"1\">"
                } else {
                    "<customFilters>"
                });
                for (operator, value) in with {
                    let value = escape(value);
                    let one = format!("<customFilter operator=\"{operator}\" val=\"{value}\"/>");
                    inside.push_str(&one);
                }
                inside.push_str("</customFilters>");
            }
        }
        inside.push_str("</filterColumn>");
    }
    let Some((before, after)) = xml.split_once("<autoFilter ").and_then(|(before, rest)| {
        let (range, after) = rest.split_once("/>")?;
        Some((format!("{before}<autoFilter {range}>"), after))
    }) else {
        return xml;
    };
    format!("{before}{inside}</autoFilter>{after}")
}

/// Adds the prefixes that newer functions carry in the file, such as `_xlfn.XLOOKUP`. The writer
/// does this for cells but not for names, so it writes the formulas into cells of their own.
pub fn prefixed(formulas: &[String]) -> Result<Vec<String>, ExportError> {
    let mut scratch = xl::Workbook::new();
    let sheet = scratch.add_worksheet();
    for (row, formula) in (0..).zip(formulas) {
        sheet.write_formula(row, 0, excel(formula))?;
    }
    let mut parts = ZipArchive::new(Cursor::new(scratch.save_to_buffer()?))?;
    let mut xml = String::new();
    parts.by_name("xl/worksheets/sheet1.xml")?.read_to_string(&mut xml)?;
    let xml = show(xml);
    let held = xml.split("</f>").filter_map(|before| {
        let (_, cell) = before.rsplit_once("<f")?;
        let (_, formula) = cell.split_once('>')?;
        // The writer escapes text that looks like one of its own escapes, and will do so again.
        Some(unescape(formula).replace("_x005F_x", "_x"))
    });
    Ok(held.collect())
}

/// Labels that say what cells do. The writer below us links each to its cell, which programs other than
/// Excel pass over to show the value instead. Excel's newer way, a range of labels, is one that they know,
/// and the text beside it is what the cell says.
fn cell_labels(xml: String) -> String {
    const LINKED: &str = "<c:layout/><c:tx><c:strRef><c:f>";
    if !xml.contains(LINKED) {
        return xml;
    }
    let mut out = String::with_capacity(xml.len() * 2);
    let mut unlisted = String::new();
    for (i, series) in xml.split("</c:ser>").enumerate() {
        if i > 0 {
            out.push_str("</c:ser>");
        }
        let mut texts: Vec<(&str, &str)> = Vec::new();
        for (at, label) in series.split("<c:dLbl>").enumerate() {
            if at > 0 {
                out.push_str("<c:dLbl>");
            }
            let linked = label.split_once(LINKED).and_then(|(head, rest)| {
                let (cell, rest) = rest.split_once("</c:f>")?;
                let (cache, rest) = rest.split_once("</c:strRef></c:tx>")?;
                let (own, after) = rest.split_once("<c:showVal val=\"1\"/></c:dLbl>")?;
                let text = cache.split_once("<c:v>").and_then(|(_, own)| own.split_once("</c:v>"));
                Some((head, cell, text.map_or("", |(text, _)| text), own, after))
            });
            let Some((head, cell, text, own, after)) = linked else {
                out.push_str(label);
                continue;
            };
            let font = |tag: &str| {
                let (from, to) = (format!("<{tag}"), format!("</{tag}>"));
                own.split_once(&from).and_then(|(_, own)| own.split_once(&to)).map(|(own, _)| own)
            };
            let font = font("a:defRPr").unwrap_or(">");
            out.push_str(&format!(
                "{head}<c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:fld \
                 id=\"{{5C1A7E00-0000-4000-8000-{:012X}}}\" type=\"CELLRANGE\"><a:rPr \
                 lang=\"en-US\"{font}</a:rPr><a:pPr/><a:t>{text}</a:t></a:fld>\
                 <a:endParaRPr lang=\"en-US\"/></a:p></c:rich></c:tx>{own}<c:showLegendKey \
                 val=\"0\"/><c:showVal val=\"0\"/><c:showCatName val=\"0\"/><c:showSerName \
                 val=\"0\"/><c:showPercent val=\"0\"/><c:showBubbleSize val=\"0\"/><c:extLst><c:ext \
                 uri=\"{{CE6537A1-D6FC-4f65-9D91-7224C49458BB}}\" \
                 xmlns:c15=\"{C15}\"><c15:showDataLabelsRange \
                 val=\"1\"/></c:ext></c:extLst></c:dLbl>{after}",
                texts.len() + 1
            ));
            texts.push((cell, text));
        }
        if let (Some((first, _)), Some((last, _))) = (texts.first(), texts.last()) {
            let to = last.rsplit_once('!').map_or(*last, |(_, cell)| cell);
            let points: String = (0..)
                .zip(&texts)
                .map(|(n, (_, text))| format!("<c:pt idx=\"{n}\"><c:v>{text}</c:v></c:pt>"))
                .collect();
            out.push_str(&format!(
                "<c:extLst><c:ext uri=\"{{02D57815-91ED-43cb-92C2-25804820EDAC}}\" \
                 xmlns:c15=\"{C15}\"><c15:datalabelsRange><c15:f>{first}:{to}</c15:f>\
                 <c15:dlblRangeCache><c:ptCount val=\"{}\"/>{points}</c15:dlblRangeCache>\
                 </c15:datalabelsRange></c:ext></c:extLst>",
                texts.len()
            ));
            unlisted.push_str(&format!(
                "<c:legendEntry><c:idx val=\"{i}\"/><c:delete val=\"1\"/></c:legendEntry>"
            ));
        }
    }
    // The writer below us takes only series of the first kind out of a legend, and labels have no colour.
    let Some(legend) = out.find("<c:legend>") else { return out };
    let Some(end) = out[legend..].find("</c:legend>") else { return out };
    let own = &out[legend..legend + end];
    let after = |tag: &str| own.rfind(tag).map(|at| at + tag.len());
    let pos = || own.find("<c:legendPos").and_then(|at| Some(at + own[at..].find("/>")? + 2));
    if let Some(at) = after("</c:legendEntry>").or_else(pos) {
        out.insert_str(legend + at, &unlisted);
    }
    out
}

const C15: &str = "http://schemas.microsoft.com/office/drawing/2012/chart";

/// Rewrites every reference in a chart part with the data its cells hold.
fn fill_caches(xml: &str, book: &Book) -> String {
    let mut out = String::with_capacity(xml.len() * 2);
    let mut rest = xml;
    // The element a reference sits in decides whether text is allowed.
    while let Some(start) = ["<c:numRef>", "<c:strRef>"].iter().filter_map(|t| rest.find(t)).min() {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        let close = if from.starts_with("<c:numRef>") { "</c:numRef>" } else { "</c:strRef>" };
        let Some(end) = from.find(close).map(|i| i + close.len()) else {
            rest = from;
            break;
        };
        let is_name = before.ends_with("<c:tx>");
        let labels = ["<c:cat>", "<c:xVal>"].iter().any(|t| before.ends_with(t));
        let written = from[..end]
            .split_once("<c:f>")
            .and_then(|(_, f)| f.split_once("</c:f>"))
            .and_then(|(f, _)| reference(f, is_name, labels, book));
        out.push_str(written.as_deref().unwrap_or(&from[..end]));
        rest = &from[end..];
    }
    out.push_str(rest);
    out
}

/// One reference element with its data. Text needs a `strRef`; a `numRef` holds only numbers.
fn reference(f: &str, text: bool, labels: bool, book: &Book) -> Option<String> {
    let (sheet, area) =
        unescape(f).rsplit_once('!').map(|(s, a)| (s.to_string(), a.to_string()))?;
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(inner) => inner.replace("''", "'"),
        None => sheet,
    };
    let sheet = book.sheets.iter().find(|s| s.name == sheet)?;
    let range: CellRange = area.replace('$', "").parse().ok()?;
    let cells: Vec<_> = range.cells().map(|at| sheet.cells.get(&at)).collect();
    let is_text = |value: &CellValue| matches!(value, CellValue::Text(_));
    let text = text || (labels && cells.iter().flatten().any(|cell| is_text(&cell.value)));

    let mut points = String::new();
    for (i, cell) in cells.iter().enumerate() {
        let value = match cell.map(|cell| &cell.value) {
            // As the cell shows it, which a label or a name repeats.
            Some(value @ CellValue::Number(_)) if text && !labels => {
                let code = cell.and_then(|cell| cell.style.number_format.as_deref());
                let format = NumberFormat::parse(code.unwrap_or("General"));
                match format {
                    Ok(format) => escape(&format.show(value).text),
                    Err(_) => continue,
                }
            }
            Some(CellValue::Number(n)) if n.is_finite() => number(*n),
            Some(CellValue::Text(t)) if text => escape(t),
            Some(CellValue::Bool(b)) if text => b.to_string().to_uppercase(),
            // Excel draws text and logical values as zero where it wants a number.
            Some(CellValue::Text(_) | CellValue::Bool(_)) => "0".into(),
            _ => continue,
        };
        points.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{value}</c:v></c:pt>"));
    }
    let count = format!("<c:ptCount val=\"{}\"/>", cells.len());
    if text {
        return Some(format!(
            "<c:strRef><c:f>{f}</c:f><c:strCache>{count}{points}</c:strCache></c:strRef>"
        ));
    }
    let format = cells.iter().flatten().find_map(|c| c.style.number_format.as_deref());
    let format = escape(format.unwrap_or("General"));
    Some(format!(
        "<c:numRef><c:f>{f}</c:f><c:numCache><c:formatCode>{format}</c:formatCode>{count}{points}\
         </c:numCache></c:numRef>"
    ))
}

/// Text as XML holds it. Characters XML 1.0 cannot hold are left out.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_in_front_never_hide_those_behind() {
        for gap in [0.0, 60.0, 150.0, 500.0] {
            for (behind, front) in [(1.0, 1.0), (1.0, 4.0), (3.0, 1.0), (1.0, 9.0), (4.0, 12.0)] {
                let (one, two) = widths(gap, behind, front);
                let share = |count: f64, gap: f64| count / (count + gap / 100.0);
                assert!((0.0..=500.0).contains(&one) && (0.0..=500.0).contains(&two));
                assert!(share(front, two) < 0.8 * share(behind, one), "{gap} {behind} {front}");
            }
        }
    }
}
