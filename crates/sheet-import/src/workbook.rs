//! Puts a workbook together from the parts of the file.

use std::collections::{BTreeMap, HashMap};

use sheet_kit::SheetKit;
use sheet_model::book::Book;
use sheet_model::cells::{CellLine, Content, Note, is_sheet_name};
use sheet_model::files::{Anchor, DefinedName, Place, Table, V1};
use sheet_model::link;
use sheet_model::reference::{SheetRange, is_name, quoted};
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};

use crate::cells::{self, File, Left};
use crate::formula::{At, Names, is_outside, typed, unmarked};
use crate::layout::{self, Lines};
use crate::looks::{Colors, Looks};
use crate::package::{Link, Package};
use crate::pivots::Found;
use crate::scenarios::Scenarios;
use crate::xml::{Node, unescaped};
use crate::{Import, Unreadable, chart, filters, remarks, rules, runs, sparks, waterfall};

/// Excel's own size for a column, in digits with the space beside them, and for a row, in points.
const COLUMN: f64 = 9.140625;
const ROW: f64 = 15.0;

/// The most cells that one link can cover. One on a whole column says nothing about its cells.
const MOST_LINKED: u64 = 10_000;

/// The name of the property that an export puts its mark in. The exporter writes it.
const MARK: &str = "SheetCanvasExport";

/// What is said of PivotTables until they become pivots.
pub(crate) const VALUES: &str = "PivotTables came as the values they showed. Add pivots here to have \
                                 them follow their data again.";

/// How the note on filters that did not come along begins.
pub(crate) const FILTERS: &str = "Left out the filters on";

/// Drawings measure in these. There are 9,525 to a pixel.
const EMU: f64 = 9525.0;

/// The size of a chart that the file gives none, or one that cannot be.
const USUAL: (f64, f64) = (480.0, 288.0);

/// A sheet of the file that has cells.
struct Page {
    name: String,
    id: String,
    part: String,
    links: Vec<Link>,
}

/// Reads a file into a workbook called `name`, looking like `kit`. `now` is the time, in UTC, for notes
/// that have none of their own.
pub fn read(bytes: &[u8], name: &str, kit: &SheetKit, now: &str) -> Result<Import, Unreadable> {
    let mut package = Package::open(bytes)?;
    let root = main_part(&mut package)?;
    let workbook = package.tree(&root)?.ok_or(Unreadable::NotExcel)?;
    let links = package.links(&root);
    let part = |kind: &str| links.iter().find(|link| link.kind == kind).map(|l| l.target.clone());

    let mut book = Book::new(name);
    let mut notes = Vec::new();
    let from_1904 = workbook.child("workbookPr").is_some_and(|own| own.is_on("date1904"));

    // The sheets first, since names and rules count them by their place, chart sheets included.
    let mut pages: Vec<Option<Page>> = Vec::new();
    let mut other_sheets = Vec::new();
    let mut numbers = BTreeMap::new();
    for entry in workbook.child("sheets").into_iter().flat_map(|sheets| sheets.all("sheet")) {
        let title = entry.attr("name").map(unescaped).unwrap_or_default();
        let link = links.iter().find(|link| Some(link.id.as_str()) == entry.link());
        let Some(link) = link.filter(|link| link.kind == "worksheet") else {
            other_sheets.push(title);
            pages.push(None);
            continue;
        };
        if !is_sheet_name(&title) {
            return Err(Unreadable::Broken(format!("`{title}` cannot be the name of a sheet")));
        }
        let id = new_id(&title, "sheet", |id| book.sheets.contains_key(id));
        book.add_sheet(&id, &title);
        numbers.extend(entry.whole("sheetId").map(|number| (id.clone(), number)));
        let is_hidden = matches!(entry.attr("state"), Some("hidden" | "veryHidden"));
        if let Some(own) = book.workbook.sheets.last_mut() {
            own.hidden = is_hidden;
        }
        let (part, links) = (link.target.clone(), package.links(&link.target));
        pages.push(Some(Page { name: title, id, part, links }));
    }
    if book.sheets.is_empty() {
        return Err(Unreadable::Broken("it has no sheet with cells".into()));
    }

    let theme = part("theme").and_then(|part| package.spare(&part));
    let styles = part("styles").and_then(|part| package.spare(&part));
    let colors = Colors::new(theme.as_ref(), styles.as_ref(), kit);
    let mut looks = Looks::new(styles.as_ref(), colors, kit);
    let texts = match part("sharedStrings") {
        Some(part) => package.tree(&part)?,
        None => None,
    };
    let texts = texts.iter().flat_map(|texts| texts.all("si"));
    let texts: Vec<_> = texts.map(|own| cells::text(own, looks.colors())).collect();
    let people: HashMap<_, _> = {
        let parts = links.iter().filter(|link| link.kind == "person");
        parts.filter_map(|l| package.spare(&l.target)).flat_map(|p| remarks::people(&p)).collect()
    };
    let books = other_books(&mut package, &workbook, &links);

    let mut lost = Lost {
        font: looks.family.clone().map(|own| (own, kit.font.family.clone())),
        ..Lost::default()
    };
    // Then what formulas can name, before the first formula.
    let mut names = Names::default();
    let defined =
        || workbook.child("definedNames").into_iter().flat_map(|own| own.all("definedName"));
    let mut listed: Vec<String> = Vec::new();
    for page in pages.iter().flatten() {
        for link in page.links.iter().filter(|link| link.kind == "table") {
            let node = package.spare(&link.target);
            listed.extend(node.and_then(|node| table_name(&node)));
        }
    }
    listed.extend(
        defined().filter(|own| !is_inner(own)).filter_map(|own| own.attr("name")).map(unescaped),
    );
    // Those that stay as they are come first, so that no new name takes theirs.
    listed.sort_by_key(|name| !is_name(name));
    listed.dedup();
    let mut renamed = Vec::new();
    for name in &listed {
        let new = names.plain(name).filter(|new| new != name);
        renamed.extend(new.map(|new| format!("{name} is now {new}")));
    }
    renamed.dedup();
    if !renamed.is_empty() {
        notes.push(format!("Names can only have plain letters here: {}.", some(&renamed)));
    }
    let mut tables: Vec<Vec<(CellRange, String)>> = Vec::new();
    let (mut filtered, mut filters_said) = (Vec::new(), BTreeMap::new());
    for page in &pages {
        let mut own = Vec::new();
        if let Some(page) = page {
            for link in page.links.iter().filter(|link| link.kind == "table") {
                let Some(node) = package.spare(&link.target) else { continue };
                let style = node.child("tableStyleInfo").and_then(|own| own.attr("name"));
                // The one that Excel gives by itself was nobody's choice.
                lost.table_styles +=
                    usize::from(style.is_some_and(|own| own != "TableStyleMedium2"));
                let filter = node.child("autoFilter");
                let filter = filter.filter(|own| own.child("filterColumn").is_some());
                match table(&node, &page.name, &mut names) {
                    Ok((range, table)) => {
                        names.add_table(&table.name);
                        own.push((range, table.name.clone()));
                        let id = new_id(&table.name, "table", |id| book.tables.contains_key(id));
                        if let Some(node) = filter.cloned() {
                            filters_said.insert(table.name.to_lowercase(), filters::said(&node));
                            let (table, sheet) = (id.clone(), page.id.clone());
                            filtered.push(filters::Listed { table, sheet, node });
                        }
                        book.tables.insert(id, table);
                    }
                    Err(why) => {
                        lost.filtered.extend(filter.map(|_| page.name.clone()));
                        notes.push(why);
                    }
                }
            }
        }
        tables.push(own);
    }
    let mut lost_names = Vec::new();
    for node in defined() {
        let sheet = node.whole("localSheetId").map(|at| at as usize);
        let id = match sheet.map(|at| pages.get(at).and_then(Option::as_ref)) {
            Some(None) => continue,
            Some(Some(page)) => Some(page.id.clone()),
            None => None,
        };
        let (Some(name), stored) = (node.attr("name").map(unescaped), node.text.trim()) else {
            continue;
        };
        if is_inner(node) || stored.is_empty() {
            continue;
        }
        let is_lost = is_outside(stored) || stored.contains("#REF!");
        let Some(name) = names.plain(&name).filter(|_| !is_lost) else {
            lost_names.push(name);
            continue;
        };
        let formula = typed(stored, At { sheet, table: None, array: true }, &names);
        names.add(&name, sheet, &formula);
        // A range that `$` does not hold moves with the cell that uses the name, so it stays a formula.
        let is_held = formula[1..].parse::<SheetRange>().is_ok_and(|at| at.held() == formula);
        book.workbook.names.push(DefinedName {
            name,
            refers_to: if is_held { formula[1..].to_string() } else { formula },
            sheet: id,
            note: node.attr("comment").map(unescaped).filter(|text| !text.is_empty()),
            other: Default::default(),
        });
    }

    let file = File { texts: &texts, names: &names, books: &books, from_1904 };
    let digit = layout::digit(styles.as_ref());
    let (mut saved, mut arrays, mut pivots) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    let mut scenarios = Scenarios::default();
    let (mut found, mut listed_pivots) = (Vec::new(), Vec::new());
    let mut cell_notes = BTreeMap::new();
    let mut count = 0;
    let mut sizes = Vec::new();
    for (at, page) in pages.iter().enumerate() {
        let Some(page) = page else { continue };
        let xml = package.text(&page.part)?;
        let xml = xml.ok_or_else(|| Unreadable::Broken(format!("{} is missing", page.part)))?;
        let mut read = cells::read(&xml, at, &file, &tables[at], &mut looks, &mut count)?;
        drop(xml);
        lost.cells(&page.name, &read.left);
        lost.parts(&page.name, &read.parts, read.is_row_dressed, &looks);
        let part = |name: &str| read.parts.iter().find(|part| part.name == name);
        let usual = part("sheetFormatPr");
        let width = usual.and_then(|own| own.number("defaultColWidth")).unwrap_or(COLUMN);
        let width = (width * digit).round();
        // Files say Excel's own width as well, which differs a little by font and computer.
        let is_own = !(50.0..=100.0).contains(&width);
        let mut columns = layout::columns(part("cols"), digit, (!is_own).then_some(width));
        let height = usual.and_then(|own| own.number("defaultRowHeight")).unwrap_or(ROW) / 0.75;
        if is_own {
            let last = read.cells.keys().map(|at| at.col).max().unwrap_or(0);
            layout::give(&mut columns, width, last);
        }
        if usual.is_some_and(|own| own.is_on("customHeight")) {
            let last = read.cells.keys().next_back().map_or(0, |at| at.row);
            layout::give(&mut read.rows, height, last);
        }
        let mut settings = layout::settings(&read.parts, &columns, &read.rows);
        let own = |name: &str| {
            let is_this = |node: &&Node| {
                node.whole("localSheetId") == Some(at as u32)
                    && node.attr("name").is_some_and(|own| own.eq_ignore_ascii_case(name))
            };
            defined().find(is_this).map(|node| node.text.clone())
        };
        settings.print = layout::print(
            own("_xlnm.Print_Area").as_deref(),
            own("_xlnm.Print_Titles").as_deref(),
            settings.freeze.as_ref(),
        );
        let has_days = |range: &CellRange| {
            let mut cells = read.cells.range(range.start..=range.end);
            cells.any(|(at, own)| range.contains(*at) && matches!(own.content, Content::Date(_)))
        };
        let mut rules =
            rules::read(&read.parts, at, &names, &mut looks, from_1904, &has_days, &read.boxes);
        lost.rules(&page.name, &rules);
        let sparks = sparks::Reader { sheet: at, name: &page.name, names: &names, looks: &looks };
        lost.sparks(&page.name, sparks.read(&read.parts, &mut read.cells));
        sparks.bars(&read.parts, &mut read.cells, &mut rules.conditional);
        for link in part("hyperlinks").into_iter().flat_map(|links| links.all("hyperlink")) {
            let to = page.links.iter().find(|own| Some(own.id.as_str()) == link.link());
            let to = to.map(|own| own.target.clone());
            let inside = link.attr("location").map(unescaped).filter(|place| !place.is_empty());
            let inside = inside.map(|place| match to {
                Some(_) => place,
                None => cells_of(&place, &names, &book.workbook.names),
            });
            let to = match (to, inside) {
                (Some(to), Some(place)) => Some(format!("{to}#{place}")),
                (to, place) => to.or(place),
            };
            let from = link.attr("ref").and_then(|range| range.parse::<CellRange>().ok());
            if let (Some(to), Some(from)) = (to, from) {
                let is_outside = link.link().is_some();
                let kept = link::kept(&if is_outside { to.clone() } else { format!("#{to}") });
                if link::is_link(&kept)
                    && u64::from(from.rows()) * u64::from(from.cols()) <= MOST_LINKED
                {
                    for at in from.cells() {
                        let blank = || CellLine::new(Content::Blank);
                        let line = read.cells.entry(at).or_insert_with(blank);
                        let words = match &line.content {
                            Content::Text(words) => looks.link_words(words, &kept),
                            _ => None,
                        };
                        // Text that is the address leads there by itself.
                        if let Some(words) = words {
                            line.content = Content::Text(words);
                        } else if link::of(line).as_ref() != Some(&kept) {
                            line.link = Some(kept.clone());
                        }
                    }
                    continue;
                }
                let text = format!("# Link: {}", to.replace(['\n', '\r'], " "));
                read.notes.push(Note { before: Some(from.start), text });
                lost.links += 1;
            }
        }

        if let Some(own) = part("scenarios") {
            scenarios.read(&page.id, own, &read, from_1904);
        }
        // The steps of waterfalls are read one by one.
        if !waterfall::is_steps(read.cells.get(&CellPos::new(1, 1))) {
            runs::fill(&mut read.cells, &read.alone);
        }
        let sheet = book.sheets.get_mut(&page.id).expect("it was added above");
        sheet.cells.cells = read.cells.into_iter().collect();
        sheet.cells.notes = read.notes;
        sheet.settings = settings;
        sheet.settings.validation = rules.validation;
        sheet.settings.conditional = rules.conditional;
        saved.insert(page.id.clone(), read.saved);
        arrays.insert(page.id.clone(), read.arrays);
        let mut places = Vec::new();
        for link in page.links.iter().filter(|link| link.kind == "pivotTable") {
            let Some(node) = package.spare(&link.target) else {
                found.push(Found::unread(&page.id, &format!("one on {}", page.name)));
                continue;
            };
            let name = unescaped(node.attr("name").unwrap_or_default());
            let range = node.child("location").and_then(|own| own.attr("ref"));
            let Some(range) = range.and_then(|own| own.parse::<CellRange>().ok()) else {
                found.push(Found::unread(&page.id, &name));
                continue;
            };
            listed_pivots.push((page.id.clone(), name.clone(), range, node, link.target.clone()));
            places.push((name, range));
        }
        pivots.insert(page.id.clone(), places);

        let (threads, on_cells) =
            remarks::read(&mut package, &page.part, &people, now, looks.colors());
        cell_notes.insert(page.id.clone(), on_cells);
        for (at, mut thread) in threads {
            let ids = (format!("r{}", at.row), format!("c{}", at.col));
            thread.anchors.push(Anchor {
                sheet: page.id.clone(),
                from: ids.clone(),
                to: ids,
                a1: CellRange::cell(at),
                formula: None,
                other: Default::default(),
            });
            let id =
                new_id(&format!("t-{}-{at}", page.id), "t", |id| book.comments.contains_key(id));
            book.comments.insert(id, thread);
        }
        sizes.push((page, columns, read.rows, width, height));
    }
    let inner = |node: &Node| Some((node.attr("name")?.to_string(), node.text.trim().to_string()));
    let kept: HashMap<_, _> = defined().filter(|own| is_inner(own)).filter_map(inner).collect();
    // A chart can read cells of a sheet that comes after its own.
    for (page, columns, rows, width, height) in &sizes {
        let grid = Grid { page, columns, rows, width: *width, height: *height };
        for link in page.links.iter().filter(|link| link.kind == "drawing") {
            let named = (&names, &kept);
            draw(&mut package, &link.target, &grid, named, &mut looks, &mut book, &mut lost);
        }
    }
    if let Some(id) = waterfall::tidy(&mut book) {
        saved.remove(&id);
        arrays.remove(&id);
        pivots.remove(&id);
        cell_notes.remove(&id);
        numbers.remove(&id);
    }
    let (mark, saved_by) = properties(&mut package);
    // After the rest, since the workbook can do without them when the file is very large.
    let mut caches = HashMap::new();
    for (sheet, name, range, node, part) in listed_pivots {
        let links = package.links(&part);
        let cache = links.iter().find(|link| link.kind == "pivotCacheDefinition");
        if let Some(cache) = cache.filter(|cache| !caches.contains_key(&cache.target)) {
            caches.insert(cache.target.clone(), package.spare(&cache.target));
        }
        let cache = cache.and_then(|cache| caches[&cache.target].as_ref());
        let renamed = |name: &str| names.renamed(name).map(str::to_string);
        found.push(Found::read(&sheet, &name, range, (&node, cache), renamed));
    }
    if looks.by_color > 0 {
        notes.push(format!(
            "{} in blue became inputs, or links when green and from another sheet, so they follow the kit.",
            counted(looks.by_color, "number", "numbers")
        ));
    }
    book.styles = std::mem::take(&mut looks.styles);
    if !lost_names.is_empty() {
        notes.push(format!(
            "Left out names that point to cells that are gone or to other files: {}.",
            some(&lost_names)
        ));
    }
    if !other_sheets.is_empty() {
        notes.push(format!("Left out sheets that hold no cells: {}.", some(&other_sheets)));
    }
    if from_1904 {
        notes.push(
            "The file counts days from 1904. Its dates were moved to the usual count from 1900, so a \
             formula or a rule with a day number typed into it needs a look."
                .into(),
        );
    }
    let calc = workbook.child("calcPr");
    if calc.is_some_and(|calc| calc.is_on("iterate")) {
        notes.push("The file lets formulas go in a circle. Such formulas show #CIRC! here.".into());
    }
    if calc.is_some_and(|calc| calc.flag("fullPrecision") == Some(false)) {
        notes.push(
            "The file calculates with numbers as they are shown. Here they keep all their digits, so \
             results can differ a little."
                .into(),
        );
    }
    for sheet in filters::put(&mut book, kit, &saved, filtered, from_1904) {
        if !lost.filtered.contains(&sheet) {
            lost.filtered.push(sheet);
        }
    }
    lost.tell(&package, &books, &mut notes);
    let listed = std::mem::take(&mut scenarios.listed);
    let of_base = scenarios.put(&mut book, &mut notes);
    Ok(Import {
        book,
        notes,
        saved,
        arrays,
        pivots,
        tables: found,
        feeds: Vec::new(),
        cell_notes,
        filters: filters_said,
        scenarios: listed,
        of_base,
        numbers,
        mark,
        saved_by,
    })
}

/// The property that an export of ours has, and who saved the file last.
fn properties(package: &mut Package) -> (Option<String>, Option<String>) {
    let links = package.links("");
    let mut part = |kind: &str| {
        let link = links.iter().find(|link| link.kind == kind)?;
        package.spare(&link.target)
    };
    let text = |node: &Node| Some(node.text.trim().to_string()).filter(|text| !text.is_empty());
    let mark = part("custom-properties").and_then(|own| {
        let mark = own.all("property").find(|own| own.attr("name") == Some(MARK))?;
        text(mark.children.first()?)
    });
    let by = part("core-properties").and_then(|own| text(own.child("lastModifiedBy")?));
    (mark, by)
}

/// The part that is the workbook, wherever a program has put it.
fn main_part(package: &mut Package) -> Result<String, Unreadable> {
    let links = package.links("");
    let main = links.into_iter().find(|link| link.kind == "officeDocument").map(|l| l.target);
    let main = main.unwrap_or_else(|| "xl/workbook.xml".into());
    match package.names.iter().any(|name| name.eq_ignore_ascii_case(&main)) {
        true => Ok(main),
        false => Err(Unreadable::NotExcel),
    }
}

/// The names of the workbooks that formulas read, by the numbers that stand for them.
fn other_books(package: &mut Package, workbook: &Node, links: &[Link]) -> Vec<String> {
    let listed = workbook.child("externalReferences");
    let listed = listed.into_iter().flat_map(|list| list.all("externalReference"));
    let mut name = |node: &Node| {
        let part = links.iter().find(|link| Some(link.id.as_str()) == node.link())?;
        let path = package.links(&part.target).into_iter().find(|link| link.outside)?.target;
        let file = path.rsplit(['/', '\\']).next()?.replace("%20", " ");
        (!file.is_empty()).then_some(file)
    };
    listed.map(|node| name(node).unwrap_or_else(|| "another workbook".into())).collect()
}

fn table_name(node: &Node) -> Option<String> {
    node.attr("displayName").or_else(|| node.attr("name")).map(unescaped)
}

/// Whether a defined name is Excel's own, such as what to print, or one of a macro.
fn is_inner(node: &Node) -> bool {
    node.attr("name").is_some_and(|name| name.starts_with("_xl"))
        || node.is_on("function")
        || node.is_on("vbProcedure")
}

/// A table, or why it cannot be one.
fn table(node: &Node, sheet: &str, names: &mut Names) -> Result<(CellRange, Table), String> {
    let name = table_name(node).unwrap_or_default();
    let name = names.plain(&name).unwrap_or(name);
    let range = node.attr("ref").and_then(|range| range.parse::<CellRange>().ok());
    let range = range.ok_or_else(|| format!("Left out the table {name}, which has no cells."))?;
    if node.whole("headerRowCount") == Some(0) {
        return Err(format!(
            "{}!{range} was the table {name} without a header row. Its cells are here, but not as a \
             table.",
            quoted(sheet)
        ));
    }
    let columns = node.child("tableColumns").into_iter().flat_map(|own| own.all("tableColumn"));
    let columns = columns.map(|own| unescaped(own.attr("name").unwrap_or_default()));
    let banded = node.child("tableStyleInfo").and_then(|own| own.flag("showRowStripes"));
    let table = Table {
        version: V1,
        name,
        range: SheetRange { sheet: sheet.into(), range }.to_string(),
        columns: columns.collect(),
        totals: node.whole("totalsRowCount").unwrap_or(0) > 0,
        banded: banded.filter(|banded| !banded),
        filters: Vec::new(),
        other: Default::default(),
    };
    Ok((range, table))
}

/// The sheet under a drawing, with the sizes of its columns and rows in the file, in pixels.
struct Grid<'a> {
    page: &'a Page,
    columns: &'a Lines,
    rows: &'a Lines,
    width: f64,
    height: f64,
}

impl Grid<'_> {
    fn between(lines: &Lines, usual: f64, from: (u32, f64), to: (u32, f64)) -> f64 {
        let size = |at: u32| match lines.get(&at) {
            Some(line) if line.hidden => 0.0,
            Some(line) => line.size.unwrap_or(usual),
            None => usual,
        };
        (from.0..to.0).map(size).sum::<f64>() + to.1 - from.1
    }

    /// Where a drawing begins, and its size.
    fn place(&self, anchor: &Node) -> (CellPos, f64, f64) {
        let corner = |name: &str| {
            let own = anchor.child(name)?;
            let n = |name: &str| own.child(name)?.text.trim().parse::<f64>().ok();
            let line = |name: &str| {
                let last = f64::from(if name == "col" { MAX_COLS } else { MAX_ROWS });
                n(name).filter(|n| (0.0..last).contains(n)).map(|n| n as u32 + 1)
            };
            let off = |name: &str| n(name).unwrap_or(0.0) / EMU;
            let (col, row) = (line("col")?, line("row")?);
            Some(((col, off("colOff")), (row, off("rowOff"))))
        };
        let from = corner("from");
        let start = from.map_or(CellPos::new(1, 1), |((col, _), (row, _))| CellPos::new(row, col));
        let size = match (from, corner("to"), anchor.child("ext")) {
            (Some((col, row)), Some((last_col, last_row)), _) if last_row.0 <= row.0 + 10_000 => (
                Self::between(self.columns, self.width, col, last_col),
                Self::between(self.rows, self.height, row, last_row),
            ),
            (_, _, ext) => {
                let side = |name: &str| ext.and_then(|ext| ext.number(name)).map(|n| n / EMU);
                (side("cx").unwrap_or(USUAL.0), side("cy").unwrap_or(USUAL.1))
            }
        };
        let sized = |size: f64| size.round().clamp(120.0, 4000.0);
        (start, sized(size.0), sized(size.1))
    }
}

fn draw(
    package: &mut Package,
    part: &str,
    grid: &Grid,
    (names, kept): (&Names, &HashMap<String, String>),
    looks: &mut Looks,
    book: &mut Book,
    lost: &mut Lost,
) {
    let Some(drawing) = package.spare(part) else { return };
    let page = grid.page;
    let links = package.links(part);
    for anchor in &drawing.children {
        let mut frames = Vec::new();
        let mut others = 0;
        anchor.each(&mut |node| match node.name.as_str() {
            "graphicFrame" => frames.push(node),
            "pic" | "sp" | "cxnSp" => others += 1,
            _ => {}
        });
        if frames.is_empty() {
            lost.drawn += usize::from(others > 0);
            continue;
        }
        for frame in frames {
            let about = frame.find("cNvPr");
            let named = about.and_then(|own| own.attr("name")).unwrap_or("Chart").to_string();
            let label = format!("{named} on {}", page.name);
            let link = frame.find("chart").and_then(Node::link);
            let target = links.iter().find(|own| Some(own.id.as_str()) == link);
            // Newer kinds, such as a waterfall, have a part of another sort.
            let is_newer = target.is_some_and(|own| own.kind == "chartEx");
            let Some(target) = target.filter(|own| is_newer || own.kind == "chart") else {
                lost.charts.push(format!("{label}, a kind there is none of here"));
                continue;
            };
            let Some(space) = package.spare(&target.target) else {
                lost.charts.push(format!("{label}, one that cannot be read"));
                continue;
            };
            let defined = &book.workbook.names;
            let id = |name: &str| {
                let mut sheets = book.workbook.sheets.iter();
                let own = sheets.find(|own| book.sheet_name(&own.id).eq_ignore_ascii_case(name));
                own.map(|own| own.id.as_str())
            };
            let range = |text: &str| -> Option<String> {
                // Newer charts read names that Excel keeps to itself.
                let text = &unmarked(kept.get(text).map_or(text, String::as_str));
                if is_outside(text) {
                    return None;
                }
                if let Ok(at) = text.parse::<SheetRange>() {
                    return id(&at.sheet).map(|_| at.to_string());
                }
                // A name, which the file writes after the workbook or the sheet that it belongs to.
                let (from, name) = text.rsplit_once('!').unwrap_or(("", text));
                let from = from.trim_matches('\'').replace("''", "'");
                let name = names.renamed(name).unwrap_or(name);
                let named = |sheet: Option<&str>| {
                    let is_it = |own: &&DefinedName| {
                        own.name.eq_ignore_ascii_case(name) && own.sheet.as_deref() == sheet
                    };
                    defined.iter().find(is_it)
                };
                let own = id(&from).and_then(|id| named(Some(id))).or_else(|| named(None))?;
                own.refers_to.parse::<SheetRange>().ok().map(|at| at.to_string())
            };
            let read = match is_newer {
                true => waterfall::newer(&space, &looks.kit().charts, looks, &range),
                false => {
                    let own = waterfall::own(&space, book, &range);
                    chart::read(&space, &looks.kit().charts, looks, &range, own)
                }
            };
            let mut read = match read {
                Ok(read) => read,
                Err(why) => {
                    lost.charts.push(format!("{label}, {why}"));
                    continue;
                }
            };
            let (cell, width, height) = grid.place(anchor);
            let sheet = page.id.clone();
            let other = Default::default();
            read.chart.place = Some(Place { sheet, cell, width, height, other });
            let alt = about.and_then(|own| own.attr("descr")).map(unescaped);
            read.chart.alt = alt.filter(|alt| !alt.trim().is_empty());
            let name = read.chart.title.clone().unwrap_or(named);
            if !read.lost.is_empty() {
                lost.changed.push(format!("{name} without {}", read.lost.join(" and ")));
            }
            let id = new_id(&name, "chart", |id| book.charts.contains_key(id));
            book.charts.insert(id, read.chart);
        }
    }
}

/// What did not come along, over all sheets.
#[derive(Default)]
struct Lost {
    outside: Vec<String>,
    unsaved: Vec<String>,
    fixed: Vec<String>,
    data_tables: usize,
    mixed: usize,
    turned: usize,
    fonts: usize,
    /// The font of most cells, and the kit's.
    font: Option<(String, String)>,
    tabs: usize,
    table_styles: usize,
    drawn: usize,
    links: usize,
    protected: Vec<String>,
    filtered: Vec<String>,
    sparks: sparks::Left,
    lines: Vec<String>,
    validation: Vec<String>,
    conditional: Vec<String>,
    stops: Vec<String>,
    charts: Vec<String>,
    changed: Vec<String>,
}

impl Lost {
    fn cells(&mut self, sheet: &str, left: &Left) {
        let sheet = quoted(sheet);
        self.outside.extend(left.outside.iter().map(|at| format!("{sheet}!{at}")));
        self.unsaved.extend(left.unsaved.iter().map(|at| format!("{sheet}!{at}")));
        self.fixed.extend(left.fixed.iter().map(|at| format!("{sheet}!{at}")));
        self.data_tables += left.data_tables;
        self.mixed += left.mixed;
        self.turned += left.turned;
        self.fonts += left.fonts;
        self.drawn += left.pictures;
    }

    fn parts(&mut self, sheet: &str, parts: &[Node], is_row_dressed: bool, looks: &Looks) {
        let part = |name: &str| parts.iter().find(|part| part.name == name);
        let has = |name: &str| part(name).is_some();
        let is_listed = self.filtered.iter().any(|own| own == sheet);
        let mut add = |list: fn(&mut Self) -> &mut Vec<String>, is: bool| {
            if is {
                list(self).push(sheet.to_string());
            }
        };
        let is_on = |own: &Node| own.is_on("sheet");
        add(|lost| &mut lost.protected, part("sheetProtection").is_some_and(is_on));
        add(|lost| &mut lost.filtered, has("autoFilter") && !is_listed);
        // A look for whole columns reaches cells that the file does not list.
        let is_dressed = |own: &Node| own.whole("style").is_some_and(|style| looks.is_seen(style));
        let dressed = part("cols").is_some_and(|cols| cols.all("col").any(is_dressed));
        add(|lost| &mut lost.lines, dressed || is_row_dressed);
        self.tabs +=
            usize::from(part("sheetPr").is_some_and(|own| own.child("tabColor").is_some()));
    }

    fn sparks(&mut self, sheet: &str, left: sparks::Left) {
        let sheet = quoted(sheet);
        let place = |at: &String| format!("{sheet}!{at}");
        self.sparks.sparks.extend(left.sparks.iter().map(place));
        self.sparks.behind.extend(left.behind.iter().map(place));
        self.sparks.dated.extend(left.dated.iter().map(place));
        self.sparks.apart.extend(left.apart.iter().map(place));
    }

    fn rules(&mut self, sheet: &str, rules: &rules::Rules) {
        let sheet = quoted(sheet);
        let place = |at: &String| format!("{sheet}!{at}");
        self.validation.extend(rules.left_validation.iter().map(place));
        self.conditional.extend(rules.left_conditional.iter().map(place));
        self.stops.extend(rules.stops.iter().map(place));
    }

    fn tell(self, package: &Package, books: &[String], notes: &mut Vec<String>) {
        let has = |text: &str| package.names.iter().any(|name| name.to_lowercase().contains(text));
        let mut tell = |is: bool, text: String| notes.extend(is.then_some(text));
        let any = |list: &[String]| !list.is_empty();
        tell(
            any(&self.outside),
            format!(
                "{} read other files ({}) and keep the value Excel saved. Their formulas are in notes \
                 above them in the sheet's file: {}.",
                counted(self.outside.len(), "cell", "cells"),
                some(books),
                some(&self.outside)
            ),
        );
        tell(
            any(&self.unsaved),
            format!(
                "The file has no value for {} that read other files ({}), so they are empty. Their \
                 formulas are in notes above them in the sheet's file: {}.",
                counted(self.unsaved.len(), "cell", "cells"),
                some(books),
                some(&self.unsaved)
            ),
        );
        tell(has("vbaproject"), "Left out the macros.".into());
        tell(has("xl/pivottables/"), VALUES.into());
        tell(has("xl/slicers/") || has("xl/timelines/"), "Left out the slicers.".into());
        tell(
            has("xl/querytables/") || has("xl/connections.xml") || has("xl/model/"),
            "Data connections and queries are not here, only the values they last gave.".into(),
        );
        tell(
            self.data_tables > 0,
            format!(
                "{} from What-If Analysis came as values. A sensitivity here can take their place.",
                counted(self.data_tables, "data table", "data tables")
            ),
        );
        tell(
            any(&self.fixed),
            format!(
                "Array formulas that were entered in a fixed range now fill as many cells as they \
                 give: {}.",
                some(&self.fixed)
            ),
        );
        tell(any(&self.charts), format!("Left out charts: {}.", some(&self.charts)));
        tell(any(&self.changed), format!("Some charts changed: {}.", some(&self.changed)));
        tell(
            any(&self.conditional),
            format!(
                "Left out conditional formats there are none of here: {}.",
                some(&self.conditional)
            ),
        );
        tell(
            any(&self.stops),
            format!(
                "In Excel a conditional format could keep later ones from its cells. Here they all \
                 apply, so check how these look: {}.",
                some(&self.stops)
            ),
        );
        tell(
            any(&self.validation),
            format!("Left out validation that could not be read: {}.", some(&self.validation)),
        );
        tell(
            self.drawn > 0,
            format!("Left out {}.", counted(self.drawn, "picture or shape", "pictures and shapes")),
        );
        tell(
            any(&self.sparks.sparks),
            format!("Left out sparklines that draw no cells: {}.", some(&self.sparks.sparks)),
        );
        tell(
            any(&self.sparks.behind),
            format!(
                "A sparkline here is all of its cell, so those behind a value are left out: {}.",
                some(&self.sparks.behind)
            ),
        );
        tell(
            any(&self.sparks.dated),
            format!(
                "The points of some sparklines were as far apart as their dates, and are evenly apart \
                 here: from {} on.",
                some(&self.sparks.dated)
            ),
        );
        tell(
            any(&self.sparks.apart),
            format!(
                "Some sparklines shared a scale over rows or columns with others between them. Each has a \
                 scale of its own here, so their heights cannot be compared: from {} on.",
                some(&self.sparks.apart)
            ),
        );
        tell(
            has("xl/ctrlprops/") || has("xl/activex/") || has("xl/embeddings/"),
            "Left out buttons, controls and embedded files.".into(),
        );
        tell(
            any(&self.filtered),
            format!("{FILTERS} {}. Rows they hid stay hidden.", some(&self.filtered)),
        );
        tell(
            any(&self.protected),
            format!(
                "The protection of {} is off, since anyone can edit the files.",
                some(&self.protected)
            ),
        );
        tell(
            self.links > 0,
            format!(
                "{} to a file or a program cannot be followed. The addresses are in notes above the cells in the sheet's file.",
                counted(self.links, "link", "links")
            ),
        );
        tell(
            self.mixed > 0,
            format!(
                "The words of {} have one size and one font now.",
                counted(self.mixed, "cell", "cells")
            ),
        );
        tell(
            self.turned > 0,
            format!("The text of {} is no longer turned.", counted(self.turned, "cell", "cells")),
        );
        tell(
            self.font.as_ref().is_some_and(|(own, kit)| own != kit),
            self.font.map_or_else(String::new, |(own, kit)| {
                format!("Cells now use the workbook's font here, {kit}, instead of {own}.")
            }),
        );
        tell(
            self.table_styles > 0,
            format!(
                "The colors of {} are now those of this workbook.",
                counted(self.table_styles, "table", "tables")
            ),
        );
        tell(
            self.tabs > 0,
            format!("Left out the color of {}.", counted(self.tabs, "sheet tab", "sheet tabs")),
        );
        tell(
            self.fonts > 0,
            format!(
                "The font of {} is now the one of this workbook.",
                counted(self.fonts, "cell", "cells")
            ),
        );
        tell(
            any(&self.lines),
            format!(
                "Fills and borders of whole rows and columns on {} are only on cells that the file lists.",
                some(&self.lines)
            ),
        );
    }
}

/// `1 cell` or `12 cells`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The place that a link inside the workbook goes to, where Excel can give the name of some cells.
fn cells_of(place: &str, names: &Names, defined: &[DefinedName]) -> String {
    let name = names.renamed(place).unwrap_or(place);
    let is_it = |own: &&DefinedName| own.name.eq_ignore_ascii_case(name);
    let at = defined.iter().find(is_it).and_then(|own| own.refers_to.parse::<SheetRange>().ok());
    at.map_or_else(|| place.to_string(), |at| at.to_string())
}

/// The first few of a list, and how many more there are.
pub fn some(list: &[String]) -> String {
    const SHOWN: usize = 8;
    let shown = list[..list.len().min(SHOWN)].join(", ");
    match list.len().saturating_sub(SHOWN) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// An id made from a name, or from `other` when nothing of the name can be in one.
pub(crate) fn new_id(name: &str, other: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut id = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    id.truncate(48);
    let id = id.trim_end_matches('-');
    let id = if id.is_empty() { other } else { id };
    let numbered = (2..).map(|n| format!("{id}-{n}"));
    let mut all = std::iter::once(id.to_string()).chain(numbered);
    all.find(|id| !taken(id) && !sheet_model::book::kept_by_windows(id)).expect("ids never run out")
}
