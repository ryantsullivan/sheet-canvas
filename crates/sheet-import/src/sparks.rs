//! Sparklines, which Excel keeps beside the cells, as the formulas that draw them here.

use std::collections::BTreeMap;

use sheet_model::cells::{CellLine, Content};
use sheet_model::files::{Conditional, ConditionalRule, Item};
use sheet_model::reference::SheetRange;
use sheet_model::spark::{Empty, Spark, SparkKind};
use sheet_model::{CellPos, CellRange, Color, Role};

use crate::formula::{At, Names, is_outside, typed};
use crate::looks::Looks;
use crate::xml::Node;

/// Excel's own width of a line in points, and what a line has here, in pixels.
const WEIGHT: f64 = 0.75;
const WIDTH: f64 = 1.5;

/// The most cells of a rule that become bars.
const MOST: u64 = 10_000;

/// What did not come along, by where it was.
#[derive(Debug, Default)]
pub struct Left {
    /// Sparklines that nothing here can draw.
    pub sparks: Vec<String>,
    /// Those that lie behind a value, which stays.
    pub behind: Vec<String>,
    /// Those whose points are as far apart as their days.
    pub dated: Vec<String>,
    /// Those that shared a scale over cells that make no single range.
    pub apart: Vec<String>,
}

type Cells = BTreeMap<CellPos, CellLine>;

pub struct Reader<'a> {
    pub sheet: usize,
    pub name: &'a str,
    pub names: &'a Names,
    pub looks: &'a Looks<'a>,
}

impl Reader<'_> {
    /// Puts the sparklines of a sheet in its cells.
    pub fn read(&self, parts: &[Node], cells: &mut Cells) -> Left {
        let mut left = Left::default();
        for list in parts.iter().filter(|part| part.name == "extLst") {
            list.each(&mut |node| {
                if node.name == "sparklineGroup" {
                    self.group(node, cells, &mut left);
                }
            });
        }
        left
    }

    fn group(&self, group: &Node, cells: &mut Cells, left: &mut Left) {
        let mut found: Vec<(CellPos, String)> = Vec::new();
        for one in group.child("sparklines").into_iter().flat_map(|all| all.all("sparkline")) {
            let text = |name: &str| one.child(name).map(|own| own.text.trim()).unwrap_or_default();
            let Ok(at) = text("sqref").parse::<CellPos>() else { continue };
            // An empty one draws cells that are gone.
            match text("f") {
                "" => left.sparks.push(at.to_string()),
                data if is_outside(data) => left.sparks.push(at.to_string()),
                data => found.push((at, self.cells(data))),
            }
        }
        let ranges: Option<Vec<SheetRange>> =
            found.iter().map(|(_, data)| self.placed(data)).collect();
        let whole = ranges.as_deref().and_then(|all| self.whole(all));
        let is_shared = ["minAxisType", "maxAxisType"].map(|end| group.attr(end) == Some("group"));
        if found.len() > 1
            && whole.is_none()
            && is_shared.contains(&true)
            && group.attr("type") != Some("stacked")
        {
            left.apart.push(found[0].0.to_string());
        }
        let look = self.look(group, whole);
        if group.is_on("dateAxis") {
            left.dated.extend(found.first().map(|(at, _)| at.to_string()));
        }
        for (at, data) in found {
            let formula = Spark { data, ..look.clone() }.formula();
            if !Spark::is(&formula) {
                left.sparks.push(at.to_string());
                continue;
            }
            let line = cells.entry(at).or_insert_with(|| CellLine::new(Content::Blank));
            // An export has an empty text where formulas read the cell.
            let is_free = match &line.content {
                Content::Blank => true,
                Content::Formula(text) => text == "=\"\"",
                _ => false,
            };
            if !is_free {
                left.behind.push(at.to_string());
                continue;
            }
            line.role = line.role.filter(|role| *role != Role::Calc);
            line.content = Content::Formula(formula);
        }
    }

    /// Cells as a formula on the sheet names them.
    fn cells(&self, stored: &str) -> String {
        let at = At { sheet: Some(self.sheet), table: None, array: true };
        let text = typed(stored, at, self.names)[1..].to_string();
        match text.parse::<SheetRange>() {
            Ok(place) if place.sheet == self.name => place.range.to_string(),
            _ => text,
        }
    }

    fn placed(&self, text: &str) -> Option<SheetRange> {
        let own = text.parse::<CellRange>().ok();
        let own = own.map(|range| SheetRange { sheet: self.name.to_string(), range });
        own.or_else(|| text.parse().ok())
    }

    /// The one range that a group draws, as each of its formulas names it.
    fn whole(&self, all: &[SheetRange]) -> Option<String> {
        let (first, rest) = all.split_first()?;
        let mut whole = first.range;
        for one in rest {
            if one.sheet != first.sheet {
                return None;
            }
            let (a, b) = (whole, one.range);
            whole = CellRange::new(
                CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
                CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
            );
        }
        // Cells between them that none draws would have a say in the scale.
        let size = |range: CellRange| u64::from(range.rows()) * u64::from(range.cols());
        if all.iter().map(|one| size(one.range)).sum::<u64>() < size(whole) {
            return None;
        }
        let fixed = |at: CellPos| format!("${}${}", sheet_model::address::col_name(at.col), at.row);
        let range = format!("{}:{}", fixed(whole.start), fixed(whole.end));
        Some(match first.sheet == self.name {
            true => range,
            false => format!("{}!{range}", sheet_model::reference::quoted(&first.sheet)),
        })
    }

    /// Everything but the cells.
    fn look(&self, group: &Node, whole: Option<String>) -> Spark {
        let kind = match group.attr("type") {
            Some("column") => SparkKind::Column,
            Some("stacked") => SparkKind::WinLoss,
            _ => SparkKind::Line,
        };
        let color = |name: &str| group.child(name).and_then(|own| self.looks.colors().color(own));
        let marked = |mark: &str, name: &str| {
            let is_on = group.is_on(mark);
            is_on.then(|| color(name).unwrap_or_else(|| Color::token("danger")))
        };
        let end = |kind: &str, value: &str| {
            let is = |name: &str| group.attr(kind) == Some(name);
            (is("group"), group.number(value).filter(|_| is("custom")))
        };
        let (low, high) = (end("minAxisType", "manualMin"), end("maxAxisType", "manualMax"));
        let is_scaled = kind != SparkKind::WinLoss;
        let (min, max) = if is_scaled { (low.1, high.1) } else { (None, None) };
        // Columns stand on zero here without being told.
        let is_usual = |n: &f64| kind == SparkKind::Column && *n == 0.0;
        let (min, max) = (min.filter(|n| !is_usual(n)), max.filter(|n| !is_usual(n)));
        let width = group.number("lineWeight").unwrap_or(WEIGHT) / 0.75;
        let width = ((width * 100.0).round() / 100.0).clamp(0.25, 6.0);
        Spark {
            kind,
            color: self.own(color("colorSeries")),
            negative: marked("negative", "colorNegative")
                // Losses have this colour without being told.
                .filter(|color| kind != SparkKind::WinLoss || *color != self.same("danger")),
            high: marked("high", "colorHigh"),
            low: marked("low", "colorLow"),
            first: marked("first", "colorFirst"),
            last: marked("last", "colorLast"),
            markers: marked("markers", "colorMarkers").filter(|_| kind == SparkKind::Line),
            width: Some(width).filter(|width| kind == SparkKind::Line && *width != WIDTH),
            // Ends the wrong way round say nothing.
            min: min.filter(|min| max.is_none_or(|max| *min < max)),
            max: max.filter(|max| min.is_none_or(|min| min < *max)),
            scale: whole.filter(|_| is_scaled && (low.0 || high.0)),
            empty: match group.attr("displayEmptyCellsAs") {
                Some("gap") => Empty::Gap,
                Some("span") => Empty::Join,
                _ => Empty::Zero,
            },
            axis: group.is_on("displayXAxis"),
            right_to_left: group.is_on("rightToLeft"),
            data: String::new(),
        }
    }

    /// A colour, when it is not the one that small charts have anyway.
    fn own(&self, color: Option<Color>) -> Option<Color> {
        let looks = self.looks;
        let usual = looks.kit().charts.palette.first();
        let usual = usual.map(|usual| looks.colors().same(usual, looks.kit()));
        color.filter(|color| Some(color) != usual.as_ref())
    }

    fn same(&self, token: &str) -> Color {
        self.looks.colors().same(&Color::token(token), self.looks.kit())
    }

    /// Data bars without a number that begin at zero and have a fixed end are bars of their own here,
    /// when formulas give the numbers. Takes them out of the rules.
    pub fn bars(&self, parts: &[Node], cells: &mut Cells, rules: &mut Vec<Item<Conditional>>) {
        for part in parts.iter().filter(|part| part.name == "conditionalFormatting") {
            let Some(range) = part.attr("sqref").and_then(|r| r.parse::<CellRange>().ok()) else {
                continue;
            };
            let mut all = part.all("cfRule");
            let (Some(rule), None) = (all.next(), all.next()) else { continue };
            let Some(bar) = rule.child("dataBar").and_then(|bar| self.bar(bar)) else { continue };
            if u64::from(range.rows()) * u64::from(range.cols()) > MOST {
                continue;
            }
            let made = |at: CellPos| {
                let Content::Formula(text) = &cells.get(&at)?.content else { return None };
                let formula = Spark { data: text[1..].to_string(), ..bar.clone() }.formula();
                Spark::is(&formula).then_some((at, formula))
            };
            let Some(made) = range.cells().map(made).collect::<Option<Vec<_>>>() else { continue };
            let is_this = |item: &Item<Conditional>| {
                item.known().is_some_and(|own| {
                    own.range == range && matches!(own.rule, ConditionalRule::DataBar { .. })
                })
            };
            let Some(at) = rules.iter().position(is_this) else { continue };
            rules.remove(at);
            for (at, formula) in made {
                if let Some(line) = cells.get_mut(&at) {
                    line.content = Content::Formula(formula);
                }
            }
        }
    }

    fn bar(&self, bar: &Node) -> Option<Spark> {
        if bar.flag("showValue") != Some(false) {
            return None;
        }
        let ends: Vec<&Node> = bar.all("cfvo").collect();
        let [low, high] = ends[..] else { return None };
        if low.attr("type") != Some("num") || low.number("val") != Some(0.0) {
            return None;
        }
        let (max, scale) = match high.attr("type")? {
            "num" => (Some(high.number("val").filter(|n| *n > 0.0)?), None),
            "formula" => {
                let text = high.attr("val")?;
                let of = text.strip_prefix("MAX(").and_then(|own| own.strip_suffix(')'));
                let text = of.unwrap_or(text);
                text.replace('$', "").parse::<CellRange>().ok()?;
                (None, Some(text.to_string()))
            }
            _ => return None,
        };
        Some(Spark {
            kind: SparkKind::Bar,
            color: self.own(bar.child("color").and_then(|own| self.looks.colors().color(own))),
            max: max.filter(|max| *max != 1.0),
            scale,
            ..Spark::default()
        })
    }
}
