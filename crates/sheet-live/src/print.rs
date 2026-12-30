//! A sheet on paper: which cells go on which page, and a picture of each page.

use std::collections::BTreeMap;

use serde::Serialize;
use sheet_chart::text;
use sheet_kit::Theme;
use sheet_model::address::col_number;
use sheet_model::files::Print;
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};

use crate::draw::{self, Options, Sizes};
use crate::merges;
use crate::session::Session;
use crate::target::Target;

/// The room on a page for the cells, in CSS pixels: what Letter and A4 both have inside margins of half
/// an inch, without the line at the foot.
const LONG: f64 = 960.0;
const SHORT: f64 = 690.0;
const FOOT: f64 = 24.0;
/// How small a wide sheet becomes before it takes several pages side by side.
const SMALLEST: f64 = 0.5;
/// The most rows that are printed at once, since a browser has to hold all of the pages.
pub const MOST_ROWS: u32 = 10_000;

#[derive(Debug, Default, Serialize)]
pub struct Pages {
    /// SVG, as large as they are on paper.
    pub pages: Vec<String>,
    /// Whether the pages are wider than high.
    pub wide: bool,
    /// How many rows are left out, as there are too many.
    pub left: u32,
}

type Line = (u32, u32);

/// The pages of a sheet, or of one range of it. Without a range they hold the sheet's print areas, or all
/// of it when it has none.
pub fn pages(session: &Session, sheet: &str, range: Option<CellRange>) -> Pages {
    let settings = session.files().parts.get(&format!("sheets/{sheet}.json"));
    let own = settings.and_then(|own| own.get("print")).cloned();
    let own: Option<Print> = own.and_then(|own| serde_json::from_value(own).ok());
    let Some(used) = all(session, sheet) else { return Pages::default() };
    // Whole columns and rows end where the sheet does. Blank cells that somebody chose are
    // printed beside others, but not by themselves.
    let cut = |mut area: CellRange| {
        if !area.overlaps(&used) {
            return None;
        }
        if area.end.row == MAX_ROWS {
            area.end.row = used.end.row;
        }
        if area.end.col == MAX_COLS {
            area.end.col = used.end.col;
        }
        Some(area)
    };
    let areas: Vec<CellRange> = match (range, &own) {
        (Some(range), _) => vec![range],
        (None, Some(own)) if !own.areas.is_empty() => own.areas.clone(),
        _ => vec![used],
    };
    let areas: Vec<CellRange> = areas.into_iter().filter_map(cut).collect();
    let frozen = |key: &str| {
        let count = settings?.get("freeze")?.get(key)?.as_u64()?;
        (count > 0).then_some((1, u32::try_from(count).ok()?))
    };
    let lines = |text: Option<&String>, read: &dyn Fn(&str) -> Option<u32>| {
        let (a, b) = text?.split_once(':')?;
        Some((read(a)?, read(b)?)).filter(|(a, b)| *a >= 1 && a <= b)
    };
    let rows = own.as_ref().and_then(|own| lines(own.rows.as_ref(), &|row| row.parse().ok()));
    let cols = own.as_ref().and_then(|own| lines(own.columns.as_ref(), &col_number));
    let repeat = [rows.or_else(|| frozen("rows")), cols.or_else(|| frozen("cols"))];

    let sizes = Sizes::of(session, sheet);
    let mut out = Pages::default();
    let mut room = MOST_ROWS;
    let mut parts = Vec::new();
    for mut area in areas {
        out.left += area.rows().saturating_sub(room);
        if room == 0 {
            continue;
        }
        area.end.row = area.end.row.min(area.start.row + room - 1);
        room -= area.rows();
        let options = Options {
            theme: Theme::Light,
            most_width: f64::INFINITY,
            most_height: f64::INFINITY,
            measure: &|words, bold, size| text::width(words, size, bold),
        };
        let at = Target { sheet: sheet.to_string(), range: area };
        parts.push((area, draw::needs(session, &at, &options)));
    }
    let width = |col: u32, needs: &BTreeMap<u32, f64>| match sizes.column(col) {
        own if own <= 0.0 => 0.0,
        own => own.max(needs.get(&col).copied().unwrap_or(0.0)),
    };
    let across = |(area, needs): &(CellRange, BTreeMap<u32, f64>)| {
        (area.start.col..=area.end.col).map(|col| width(col, needs)).sum::<f64>()
    };
    let widest = parts.iter().map(across).fold(0.0, f64::max);
    out.wide = widest > SHORT;
    let (wide, high) = if out.wide { (LONG, SHORT - FOOT) } else { (SHORT, LONG - FOOT) };
    for (area, needs) in &parts {
        // One pixel for the border at the end.
        let scale = ((wide - 1.0) / across(&(*area, needs.clone()))).clamp(SMALLEST, 1.0);
        let blocks = blocks(session, sheet, *area);
        let rows = Along {
            from: area.start.row,
            to: area.end.row,
            room: (high - 1.0) / scale,
            size: &|row| sizes.row(row),
            whole: blocks.iter().map(|own| (own.start.row, own.end.row)).collect(),
            repeat: repeat[0],
        };
        let cols = Along {
            from: area.start.col,
            to: area.end.col,
            room: (wide - 1.0) / scale,
            size: &|col| width(col, needs),
            whole: blocks.iter().map(|own| (own.start.col, own.end.col)).collect(),
            repeat: repeat[1],
        };
        let down = rows.split();
        // All of the rows first, then the columns further to the right, as Excel does.
        for (left, own_cols) in cols.split() {
            for (top, own_rows) in &down {
                out.pages.push(page(
                    session,
                    sheet,
                    needs,
                    scale,
                    [*top, left],
                    [*own_rows, own_cols],
                    out.pages.len(),
                ));
            }
        }
    }
    out
}

/// The cells in use and the charts over them. Nothing when the sheet is empty.
fn all(session: &Session, sheet: &str) -> Option<CellRange> {
    let charts = draw::placed(session, sheet).into_iter();
    let charts = charts.map(|(_, place)| draw::under(session, &place));
    let ranges = session.used(sheet).into_iter().chain(charts);
    let end = ranges
        .map(|own| own.end)
        .reduce(|a, b| CellPos::new(a.row.max(b.row), a.col.max(b.col)))?;
    Some(CellRange::new(CellPos::new(1, 1), end))
}

/// What should not be cut by the end of a page.
fn blocks(session: &Session, sheet: &str, area: CellRange) -> Vec<CellRange> {
    let settings = session.files().parts.get(&format!("sheets/{sheet}.json"));
    let charts = draw::placed(session, sheet).into_iter();
    let charts = charts.map(|(_, place)| draw::under(session, &place));
    charts.chain(merges::listed(settings)).filter(|own| own.overlaps(&area)).collect()
}

/// The rows of an area, or its columns, on their way to pages.
struct Along<'a> {
    from: u32,
    to: u32,
    room: f64,
    size: &'a dyn Fn(u32) -> f64,
    whole: Vec<Line>,
    /// What every page begins with.
    repeat: Option<Line>,
}

impl Along<'_> {
    /// The lines of each page, with those that come back before them.
    fn split(&self) -> Vec<(Option<Line>, Line)> {
        let sum = |(a, b): Line| (a..=b).map(self.size).sum::<f64>();
        // A head that takes most of a page would leave no room for anything else.
        let head = self.repeat.filter(|own| own.1 < self.to && sum(*own) <= self.room / 2.0);
        let mut out = Vec::new();
        let mut from = self.from;
        while from <= self.to {
            let head = head.filter(|own| own.1 < from);
            let mut room = self.room - head.map_or(0.0, sum);
            let mut next = from;
            while next <= self.to && (next == from || (self.size)(next) <= room) {
                room -= (self.size)(next);
                next += 1;
            }
            if next <= self.to {
                next = self.before(from, next);
            }
            // Hidden lines at the end would make a page with nothing on it.
            if (from..next).any(|at| (self.size)(at) > 0.0) {
                out.push((head, (from, next - 1)));
            }
            from = next;
        }
        out
    }

    /// Where the next page begins so that it cuts nothing, when something can be kept whole.
    fn before(&self, from: u32, next: u32) -> u32 {
        let mut at = next;
        while let Some(own) = self.whole.iter().find(|own| own.0 < at && at <= own.1) {
            // It begins with this page, so it is too large for one, or lies beside something that is.
            if own.0 <= from {
                return next;
            }
            at = own.0;
        }
        at
    }
}

fn page(
    session: &Session,
    sheet: &str,
    needs: &BTreeMap<u32, f64>,
    scale: f64,
    heads: [Option<Line>; 2],
    [rows, cols]: [Line; 2],
    number: usize,
) -> String {
    let options = Options {
        theme: Theme::Light,
        most_width: f64::INFINITY,
        most_height: f64::INFINITY,
        measure: &|words, bold, size| text::width(words, size, bold),
    };
    let mut body = String::new();
    let (mut y, mut width) = (0.0, 0.0);
    for (i, rows) in heads[0].into_iter().chain([rows]).enumerate() {
        let (mut x, mut high) = (0.0, 0.0);
        for (j, cols) in heads[1].into_iter().chain([cols]).enumerate() {
            let range = CellRange::new(
                CellPos::new(rows.0.clamp(1, MAX_ROWS), cols.0.clamp(1, MAX_COLS)),
                CellPos::new(rows.1.clamp(1, MAX_ROWS), cols.1.clamp(1, MAX_COLS)),
            );
            let at = Target { sheet: sheet.to_string(), range };
            let picture = draw::page(session, &at, &options, needs);
            // All pages are in one document, where what cuts a text is found by its name.
            let own = format!("p{number}-{i}{j}-c");
            let svg = picture.svg.replace(" id=\"c", &format!(" id=\"{own}"));
            let svg = svg.replace("=\"url(#c", &format!("=\"url(#{own}"));
            body.push_str(&svg.replacen("<svg", &format!("<svg x=\"{x}\" y=\"{y}\""), 1));
            // The last pixel of each is the border that the next one begins with.
            x += picture.width - 1.0;
            high = picture.height - 1.0;
        }
        width = x + 1.0;
        y += high;
    }
    let height = y + 1.0;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.1}\" height=\"{:.1}\" \
         viewBox=\"0 0 {width} {height}\">{body}</svg>",
        width * scale,
        height * scale
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{files, open};
    use serde_json::{Value, json};

    fn printed(cells: &str, settings: Value, range: Option<&str>) -> Pages {
        let mut files = files(
            &[("plan", &format!("# sheet: Plan\n{cells}"))],
            json!({"sheets": [{"id": "plan"}]}),
        );
        files.parts.insert("sheets/plan.json".into(), settings);
        let (_doc, session) = open(&files);
        pages(&session, "plan", range.map(|range| range.parse().unwrap()))
    }

    fn list(rows: u32) -> String {
        (1..=rows).map(|row| format!("A{row} \"Row {row}\"\n")).collect()
    }

    #[test]
    fn a_long_sheet_takes_several_pages_with_its_frozen_rows_on_each() {
        let out = printed(&list(100), json!({"version": 1, "freeze": {"rows": 1}}), None);
        assert_eq!((out.pages.len(), out.wide, out.left), (3, false, 0));
        for page in &out.pages {
            assert!(page.contains(">Row 1</text>"), "{page}");
        }
        assert!(out.pages[2].contains(">Row 100</text>"));
        let all = out.pages.concat();
        let once = (2..=100).all(|row| all.matches(&format!(">Row {row}</text>")).count() == 1);
        assert!(once);
    }

    #[test]
    fn a_wide_sheet_gets_smaller_and_then_goes_on_beside() {
        let wide = |cols: &str| {
            printed(&format!("A1 \"First\"\n{cols}1 \"Last\"\n"), json!({"version": 1}), None)
        };
        let one = wide("N");
        assert_eq!((one.pages.len(), one.wide), (1, true));
        assert!(one.pages[0].contains("width=\"959."), "{}", &one.pages[0][..120]);
        let two = wide("Z");
        assert_eq!(two.pages.len(), 2);
        assert!(two.pages[1].contains(">Last</text>") && !two.pages[1].contains(">First</text>"));
    }

    #[test]
    fn only_the_print_areas_are_printed_and_their_rows_come_back() {
        let print = json!({"areas": ["A1:A3", "A50:A51"], "rows": "2:2"});
        let out = printed(&list(60), json!({"version": 1, "print": print.clone()}), None);
        assert_eq!(out.pages.len(), 2);
        assert!(!out.pages[0].contains(">Row 4</text>"));
        assert!(out.pages[1].contains(">Row 2</text>") && out.pages[1].contains(">Row 51</text>"));
        // What somebody selected goes before them.
        let own = printed(&list(60), json!({"version": 1, "print": print}), Some("A7:A8"));
        assert_eq!(own.pages.len(), 1);
        assert!(own.pages[0].contains(">Row 8</text>") && !own.pages[0].contains(">Row 9</text>"));
    }

    #[test]
    fn blank_cells_that_were_chosen_are_printed() {
        let print = |area: &str| json!({"version": 1, "print": {"areas": [area]}});
        let form = printed(&list(3), print("A1:B100"), None);
        assert_eq!(form.pages.len(), 3);
        assert_eq!(printed(&list(3), print("A:B"), None).pages.len(), 1);
    }

    #[test]
    fn merged_cells_stay_on_one_page_and_an_empty_sheet_has_none() {
        let merged = json!({"version": 1, "merges": ["A38:A41"]});
        let out = printed(&list(60), merged, None);
        assert!(!out.pages[0].contains(">Row 38</text>"));
        assert!(out.pages[1].contains(">Row 38</text>"));
        assert!(printed("", json!({"version": 1}), None).pages.is_empty());
    }

    #[test]
    fn whole_columns_end_with_the_sheet() {
        let own = printed(&list(5), json!({"version": 1}), Some("A1:A1048576"));
        assert_eq!((own.pages.len(), own.left), (1, 0));
        assert!(printed(&list(5), json!({"version": 1}), Some("H1:H9")).pages.is_empty());
    }

    #[test]
    fn a_title_over_two_pages_keeps_its_words() {
        let merged = json!({"version": 1, "merges": ["A1:Z1"]});
        let cells = "A1 \"A title that is much wider than one column\"\nZ2 \"Last\"\n";
        let out = printed(cells, merged, None);
        assert_eq!(out.pages.len(), 2);
        assert!(!out.pages[0].contains("clip-path"), "{}", out.pages[0]);
        assert!(out.pages[0].contains("A title that is") && !out.pages[1].contains("A title"));
    }

    #[test]
    fn too_many_rows_are_counted() {
        let out = printed("A1 1\nA10007 2\n", json!({"version": 1}), None);
        assert_eq!(out.left, 7);
    }
}
