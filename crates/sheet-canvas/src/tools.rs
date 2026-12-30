//! Claude's tools for building in a workbook: their descriptions, and the way from a call to the live
//! document. What they do is in `sheet_live`, which the page runs as well.

use std::path::{Component, Path};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use canvas_engine::asks::is_drafting;
use canvas_engine::docs::LiveDoc;
use canvas_engine::render::svg_to_png;
use canvas_engine::tools::{arg_opt_str, arg_str};
use canvas_engine::yrs::Transact;
use canvas_engine::{Engine, Fonts, ToolError, ToolOutput, ToolSpec, doc_key, encode_query};
use serde_json::{Map as Json, Value, json};
use sheet_chart::Frame;
use sheet_kit::Theme;
use sheet_live::draw::{self, Options};
use sheet_live::route::{self, Call, Kind, Tool};
use sheet_live::{
    Files, Refused, Session, arrange, board, build, chart, read, scenario, scene, shape, show,
    target,
};
use sheet_model::CellRange;
use sheet_model::cells::SheetCells;

use crate::kits::{Kit, Kits, Origin};
use crate::{
    KIND, SheetModule, blocking, converse, data, edits, export, import, listen, many, numbers,
    presence, publish, review, store, walk, whatif,
};

/// Marks Claude's changes to a document, so each person's undo leaves them alone.
pub(crate) const ORIGIN_CLAUDE: &str = "claude";

/// The largest picture, before scaling. Beyond this a model sees it shrunk.
const PICTURE: (f64, f64) = (1480.0, 1100.0);

/// The most of a dashboard that one picture shows. It is as wide as on a laptop.
const DASHBOARD: f64 = 1500.0;

/// The size of a chart that has none of its own: a tile's, on a dashboard as wide as a laptop.
const TILE: (f64, f64) = (632.0, 384.0);

/// How old values may be before `NOW` and `TODAY` are calculated again.
const CLOCK: Duration = Duration::from_secs(60);

pub(crate) fn path_schema() -> Value {
    json!({ "type": "string", "description": "The workbook's folder, such as `plans/fleet.sheet`." })
}

pub(crate) fn version_schema() -> Value {
    json!({ "type": "string", "description": "The `version` of your last reading or change." })
}

/// What a changing tool takes about how its change lands.
fn with_route(tool: ToolSpec) -> ToolSpec {
    let mut tool = tool;
    let more = json!({
        "mode": { "type": "string", "enum": ["direct", "suggest"], "description": "Leave it out, unless the person asks for one." },
        "reason": { "type": "string", "description": "For a suggestion: one plain line saying why." },
        "batch": { "type": "string", "description": "A name shared by the suggestions of one request." }
    });
    let own = tool.input_schema["properties"].take();
    tool.input_schema["properties"] = with(own, more);
    tool
}

pub(crate) fn suggested_schema() -> Value {
    json!({ "type": "boolean", "description": "Shows the workbook as it would be with your open suggestions." })
}

fn look_schema(what: &str) -> Value {
    let null = "null takes it away, and leaving it out keeps what is there.";
    json!({
        "role": { "type": ["string", "null"], "enum": ["input", "calc", "output", "link", "check", "label", "header", "total", null], "description": format!("What {what} is for; the kit draws it. {null}") },
        "format": { "type": ["string", "null"], "description": format!("A number format by name: general, integer, decimal1, decimal2, percent0, percent1, multiple, currency0, currency2, date, month, year, datetime, text, or one of the kit's or the workbook's own. {null}") },
        "style": { "type": ["string", "null"], "description": format!("Direct formatting by its name in the workbook, on top of the role. Prefer a role. {null}") },
        "link": { "type": ["string", "null"], "description": format!("Where {what} leads when it is clicked: a web address, a mail address, or cells such as `Plan!B4`. A cell whose text is a web address is a link by itself. {null}") }
    })
}

/// Words of a dashboard: text, or the cell that holds them.
fn words_schema(what: &str) -> Value {
    json!({ "type": ["string", "object", "null"], "description": format!("{what} Text, or {{\"ref\": \"Dashboard!B9\"}} to read it from a cell.") })
}

fn chart_schema() -> Value {
    let cells = "a range, a name or a table's column such as `Trips[Revenue]`";
    let format = json!({ "type": ["string", "null"], "description": "A number format's name, such as currency0." });
    let axis = object(
        json!({
            "title": { "type": ["string", "null"] },
            "format": format,
            "min": { "type": ["number", "null"] },
            "max": { "type": ["number", "null"] },
            "hidden": { "type": "boolean" }
        }),
        &[],
    );
    json!({
        "path": path_schema(),
        "version": version_schema(),
        "id": { "type": "string", "description": "The chart to change or remove, or an id for a new one, such as revenue-by-month. Without it, a new chart gets one from its title." },
        "remove": { "type": "boolean" },
        "type": { "type": "string", "enum": ["column", "column-stacked", "column-stacked-100", "bar", "bar-stacked", "bar-stacked-100", "line", "area", "area-stacked", "combo", "scatter", "pie", "doughnut", "waterfall"], "description": "Line or column for time, bar for categories with long names, scatter for how two numbers relate, waterfall for the steps from one total to another. A pie only for two to five parts of one whole." },
        "title": { "type": ["string", "null"], "description": "What the chart says, in a few words." },
        "subtitle": { "type": ["string", "null"], "description": "The unit, the period or what it is compared with." },
        "categories": { "type": ["string", "null"], "description": format!("The labels along the axis: {cells}.") },
        "series": {
            "type": "array",
            "description": "Replaces all the series there are.",
            "items": object(
                json!({
                    "name": words_schema("What the legend says."),
                    "values": { "type": "string", "description": format!("The numbers: {cells}.") },
                    "x": { "type": "string", "description": "Scatter only: the range with this series' x values." },
                    "as": { "type": "string", "enum": ["column", "line", "area"], "description": "Combo only: how this series is drawn." },
                    "axis": { "type": "string", "enum": ["primary", "secondary"], "description": "Two scales mislead easily, so prefer two charts to a secondary axis." },
                    "color": { "type": "string", "description": "A kit token or #rrggbb. Leave it out for the kit's own order." },
                    "labels": { "type": "boolean", "description": "Writes the value at each point. Only where there are few." },
                    "highlight": { "type": "array", "items": { "type": "integer", "minimum": 1 }, "description": "The points to stand out, counted from 1." },
                    "slices": { "type": "object", "description": "Pie and doughnut only: colors of single slices by their place from 1, such as {\"2\": \"chart-4\"}. The others keep the kit's." },
                    "totals": { "type": "array", "items": { "type": "string" }, "description": "Waterfall only: the cells of `values` with a total, such as [\"Plan!B2\", \"Plan!B9\"]. Every other value is a step up or down, so costs are negative. Left out, they are found: the first value, and each that the ones before it add up to." },
                    "good": { "type": "string", "enum": ["up", "down"], "description": "Column and bar: colors the values green on the good side of zero and red on the other, as for a gap to a target. Waterfall: down when a rise is bad, as for costs." }
                }),
                &["values"],
            )
        },
        "axes": object(json!({ "category": axis, "value": axis, "secondary": axis }), &[]),
        "legend": { "type": ["string", "null"], "enum": ["none", "top", "right", "bottom", null] },
        "source": { "type": ["string", "null"], "description": "Where the numbers come from, under the chart." },
        "alt": { "type": ["string", "null"], "description": "What a screen reader says: what the chart shows and its main point." },
        "place": {
            "type": ["object", "null"],
            "description": "Floats the chart on a sheet. Leave it out for a chart that only a dashboard shows.",
            "properties": {
                "cell": { "type": "string", "description": "The cell under its top left corner, such as `Plan!F2`." },
                "width": { "type": "number", "description": "In pixels; 480 unless set. A column is 96 wide unless set." },
                "height": { "type": "number", "description": "In pixels; 300 unless set. A row is 24 high unless set." }
            },
            "additionalProperties": false
        }
    })
}

fn dashboard_schema() -> Value {
    let filter = object(
        json!({
            "cell": { "type": "string", "description": "The input cell it writes. An empty one starts at All, or FALSE for a toggle." },
            "control": { "type": "string", "enum": ["choice", "dates", "toggle"] },
            "to": { "type": "string", "description": "For dates: the cell for the last day. `cell` holds the first." },
            "label": words_schema("What it is called."),
            "columns": { "type": "array", "items": { "type": "string" }, "description": "The table columns it is about, such as `Trips[Region]`. The first gives a choice its options, and table tiles show only the rows that match." },
            "options": { "type": "string", "description": "The cells that list a choice's options, instead of its first column." }
        }),
        &["cell", "control"],
    );
    let control = object(
        json!({
            "cell": { "type": "string", "description": "The input cell it writes. An empty one gets `start`." },
            "control": { "type": "string", "enum": ["slider", "number", "choice", "toggle"] },
            "label": words_schema("What it is called."),
            "min": { "type": "number", "description": "As the cell holds it: 8% is 0.08. A slider needs both ends." },
            "max": { "type": "number" },
            "step": { "type": "number", "description": "Values are whole steps from `min`." },
            "options": { "type": ["array", "string"], "description": "choice: the values, or the cells that list them." },
            "start": { "type": ["number", "string", "boolean"], "description": "What Reset puts back. Unless set, what the cell holds when someone first uses the control." }
        }),
        &["cell", "control"],
    );
    let tile = object(
        json!({
            "id": { "type": "string", "description": "The tile to change, or an id for a new one. Without it, a new tile gets one from its title." },
            "type": { "type": "string", "enum": ["kpi", "chart", "table", "note"], "description": "Needed for a new tile." },
            "title": words_schema("Its heading. A chart has its own."),
            "width": { "type": ["integer", "null"], "minimum": 1, "maximum": 12, "description": "In columns of 12. Unless set: kpi 3, chart and table 6, note 12." },
            "height": { "type": ["integer", "null"], "minimum": 1, "maximum": 12, "description": "In rows of 64 pixels. Unless set: kpi 2, chart and table 5, a note as high as its words." },
            "value": { "type": "string", "description": "kpi: the cell with the number." },
            "format": { "type": ["string", "null"], "description": "kpi: a number format's name, instead of the cell's own." },
            "compare": {
                "type": ["object", "null"],
                "description": "kpi: another cell to compare with.",
                "properties": {
                    "to": { "type": "string" },
                    "label": words_schema("Such as `against budget`."),
                    "show": { "type": "string", "enum": ["percent", "change", "value"], "description": "The change in percent unless set, the change itself, or the other value." }
                },
                "required": ["to"],
                "additionalProperties": false
            },
            "good": { "type": ["string", "null"], "enum": ["up", "down", null], "description": "kpi: which way is good. Without it a change has no color." },
            "trend": { "type": ["string", "null"], "description": "kpi: a row or column of numbers for a small line, oldest first." },
            "chart": { "type": "string", "description": "chart: the id of a chart from add_chart." },
            "source": { "type": "string", "description": "table: a table's name, or a range whose first row is its header." },
            "columns": { "type": ["array", "null"], "items": { "type": "string" }, "description": "table: the columns to show, in order. All unless set." },
            "sort": { "type": ["object", "null"], "description": "table: {\"column\": \"Revenue\", \"descending\": true}." },
            "rows": { "type": ["integer", "null"], "minimum": 1, "maximum": 1000, "description": "table: the most rows before `Show all`." },
            "text": words_schema("note: its words.")
        }),
        &[],
    );
    let ids =
        |what: &str| json!({ "type": "array", "items": { "type": "string" }, "description": what });
    json!({
        "path": path_schema(),
        "version": version_schema(),
        "sheet": { "type": "string", "description": "The sheet it shows, by name. A sheet that is not there is added. A cell without a sheet, such as `B7`, is on this one." },
        "title": words_schema("What the dashboard is about, such as `Kayak trips 2026`. The sheet's name when left out."),
        "subtitle": words_schema("Under the title."),
        "takeaway": words_schema("The one thing to remember, in a sentence. Best a formula, so that it stays true."),
        "filters": { "type": "array", "items": filter, "description": "Replaces all the filters there are." },
        "controls": { "type": "array", "items": control, "description": "For assumptions to try other values of. Replaces all the controls there are. A scenario whose inputs all have a control here shows as a preset." },
        "tiles": { "type": "array", "items": tile, "description": "New tiles go at the end. A tile whose id is there changes only the fields you give, and null takes one away." },
        "remove_tiles": ids("Tiles to take away, by id."),
        "order": ids("Tile ids in the order to read them. Those left out follow after."),
        "remove": { "type": "boolean", "description": "Takes the dashboard away and leaves the sheet and its cells." }
    })
}

/// An object schema from its properties, with those that must be there.
pub(crate) fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

fn with(mut base: Value, more: Value) -> Value {
    if let (Value::Object(base), Value::Object(more)) = (&mut base, more) {
        base.extend(more);
    }
    base
}

/// The tools whose changes can be suggestions.
const ROUTED: [&str; 17] = [
    "write_range",
    "fill",
    "edit_rows",
    "edit_sheet",
    "sort_range",
    "merge_cells",
    "set_table",
    "set_validation",
    "set_rule",
    "set_style",
    "name_range",
    "add_chart",
    "add_dashboard",
    "link_data",
    "add_pivot",
    "set_scenario",
    many::NAME,
];

/// The tools that a file of changes can call. The others read files of their own.
pub(crate) const FROM_FILE: [&str; 14] = [
    "write_range",
    "fill",
    "edit_rows",
    "edit_sheet",
    "sort_range",
    "merge_cells",
    "set_table",
    "set_validation",
    "set_rule",
    "set_style",
    "name_range",
    "add_chart",
    "add_dashboard",
    "set_scenario",
];

/// The tool of `sheet-live` behind a tool that changes the workbook, when that is all there is to it.
pub(crate) fn writes(name: &str) -> Option<(Tool, Kind)> {
    Some(match name {
        "write_range" => (build::write_range, Kind::Content),
        "fill" => (build::fill, Kind::Content),
        "edit_rows" => (arrange::edit_rows, Kind::Content),
        "edit_sheet" => (arrange::edit_sheet, Kind::Content),
        "sort_range" => (shape::sort_range, Kind::Content),
        "merge_cells" => (shape::merge_cells, Kind::Content),
        "set_table" => (shape::set_table, Kind::Around),
        "set_validation" => (shape::set_validation, Kind::Around),
        "set_rule" => (shape::set_rule, Kind::Around),
        "set_style" => (build::set_style, Kind::Around),
        "name_range" => (build::name_range, Kind::Around),
        "add_chart" => (show::add_chart, Kind::Around),
        "add_dashboard" => (show::add_dashboard, Kind::Around),
        "set_filter" => (show::set_filter, Kind::View),
        "set_scenario" => (scenario::set_scenario, Kind::Around),
        _ => return None,
    })
}

pub fn specs() -> Vec<ToolSpec> {
    let all = all_specs()
        .into_iter()
        .chain(arrange_specs())
        .chain([many::spec()])
        .chain(data::specs())
        .chain(whatif::specs());
    all.map(|tool| match ROUTED.contains(&tool.name.as_str()) {
        true => with_route(tool),
        false => tool,
    })
    .collect()
}

/// The tools for rows, columns, sheets and blocks of cells.
fn arrange_specs() -> Vec<ToolSpec> {
    let ops = [
        "between",
        "notBetween",
        "equal",
        "notEqual",
        "greater",
        "less",
        "greaterOrEqual",
        "lessOrEqual",
    ];
    let to = json!({ "type": ["number", "string"], "description": "The upper end, for between and notBetween." });
    let cells = |what: &str| {
        json!({
            "type": ["string", "array"],
            "items": { "type": "string" },
            "description": format!("{what} A range such as `Plan!B4:B40`, or a list of ranges on one sheet.")
        })
    };
    vec![
        ToolSpec::new(
            "edit_rows",
            "Insert, delete or move whole rows or columns. Formulas, charts, names and comments follow their cells. New rows look like the one above them, calculated columns of a table go on in them, and `values` fills them in the same step. A range such as `SUM(B2:B9)` grows when a row goes in between its first and its last cell, not right under it. Use this instead of writing cells again somewhere else.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "sheet": { "type": "string", "description": "The sheet's name." },
                    "action": { "type": "string", "enum": ["insert", "delete", "move"] },
                    "rows": { "type": ["string", "integer"], "description": "Rows such as 5 or `5:7`. For insert: where the new ones will be, so `5:7` puts three above what is row 5 now." },
                    "columns": { "type": "string", "description": "Columns such as `C` or `C:D`, instead of `rows`." },
                    "to": { "type": ["string", "integer"], "description": "For move: the row or column they go in front of, by its address now." },
                    "values": { "type": "array", "items": { "type": "array" }, "description": "For insert: one list for each new row, from column A on, or for each new column, from row 1 on. As in write_range, with formulas as they read once the new ones are in; null leaves a cell empty." }
                }),
                &["path", "version", "sheet", "action"],
            ),
        ),
        ToolSpec::new(
            "edit_sheet",
            "Rename, move, copy, hide, show or remove a sheet. Formulas follow a new name. Add an empty sheet with write_range's `new_sheets`. Rename without `sheet` gives the workbook its title.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "sheet": { "type": "string", "description": "The sheet's name now." },
                    "action": { "type": "string", "enum": ["rename", "move", "copy", "hide", "show", "remove"] },
                    "name": { "type": "string", "description": "For rename and copy: the new name." },
                    "to": { "type": "integer", "minimum": 1, "description": "For move: its new place among the sheets, from 1." }
                }),
                &["path", "version", "action"],
            ),
        ),
        ToolSpec::new(
            "sort_range",
            "Put the rows of a table or a range in the order of one or more columns. Whole rows of the range move, with their look and comments, and formulas go on reading their own row. Empty cells go last. Formulas elsewhere keep reading the same addresses, as in Excel.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "at": { "type": "string", "description": "A table's name, or a range such as `Plan!A2:F40` with every column that belongs to a row." },
                    "header": { "type": "boolean", "description": "Whether the first row of the range is a header, which stays. A table knows its own." },
                    "by": {
                        "type": "array",
                        "description": "The first decides, and each next one among rows that are equal so far.",
                        "items": object(
                            json!({
                                "column": { "type": "string", "description": "A column's letter, or its name in a table." },
                                "descending": { "type": "boolean", "description": "Largest or latest first." }
                            }),
                            &["column"],
                        )
                    }
                }),
                &["path", "version", "at", "by"],
            ),
        ),
        ToolSpec::new(
            "merge_cells",
            "Make one cell of each range, or split merged cells again. The first cell keeps its content and the others are emptied; the answer lists those that held something. Merge titles only: merged cells get in the way of sorting and of tables.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "at": cells("The cells to merge."),
                    "split": { "type": "boolean", "description": "Splits the merged cells that these ranges touch." }
                }),
                &["path", "version", "at"],
            ),
        ),
        ToolSpec::new(
            "set_table",
            "Make a table of cells whose first row holds the headers, or change one: its name, its cells, its total row or its shading. Formulas can then read `Trips[Cost]`, the table grows as rows are typed under it, and it is a real table in Excel. Taking a table away leaves its cells.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "at": { "type": "string", "description": "The cells of a new table, headers included, or the new cells of the one in `table`." },
                    "table": { "type": "string", "description": "The table to change, by its name. Leave it out for a new one." },
                    "name": { "type": "string", "description": "Its name, or its new name: letters, digits and underscores, such as Trips." },
                    "totals": { "type": "boolean", "description": "Whether it has a total row, which goes under the last one." },
                    "banded": { "type": "boolean", "description": "Whether every other row is shaded. A new table is." },
                    "remove": { "type": "boolean", "description": "Makes `table` plain cells. What reads it by name reads the same cells." }
                }),
                &["path", "version"],
            ),
        ),
        ToolSpec::new(
            "set_validation",
            "Say what cells accept: a list to choose from, which shows as a dropdown, a checkbox, or a number, a date, text of some length or a formula that has to be true. It replaces what the cells had. Values that are there already stay, so check them yourself.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "at": cells("The cells it is for."),
                    "type": { "type": "string", "enum": ["list", "checkbox", "integer", "decimal", "date", "textLength", "formula", "any"], "description": "`checkbox` shows TRUE or FALSE as a box to tick, for things that are done or not. `any` takes the validation away." },
                    "values": { "type": "array", "items": { "type": ["string", "number"] }, "description": "list: the choices, without commas in them. Give long lists in cells, as `source`." },
                    "source": { "type": "string", "description": "list: the cells with the choices, such as `Lists!A2:A20`, or a name for them." },
                    "colors": { "type": "object", "additionalProperties": { "type": "string", "enum": ["gray", "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink"] }, "description": "list: the color that a choice shows on, by its text, such as {\"Done\": \"green\"}. Good for a status or a priority." },
                    "op": { "type": "string", "enum": ops, "description": "integer, decimal, date and textLength: how to compare with `value`." },
                    "value": { "type": ["number", "string"], "description": "A number, a date such as `2027-01-31`, or a formula that starts with `=`." },
                    "to": to,
                    "formula": { "type": "string", "description": "formula: what has to be true, written for the first cell, such as `=B4<=C4`." },
                    "message": { "type": "string", "description": "What a person reads when their typing is refused. It says what the cell takes unless set." },
                    "allowBlank": { "type": "boolean", "description": "false refuses an empty cell." }
                }),
                &["path", "version", "at", "type"],
            ),
        ),
        ToolSpec::new(
            "set_rule",
            "Color cells by what they hold: a look for the cells that meet a condition, a color scale, data bars or icons. The new rule goes before the others on those cells and wins where two set the same. The answer lists the rules that the cells have then.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "at": cells("The cells it is for."),
                    "rule": { "type": "string", "enum": ["cell", "formula", "colorScale", "dataBar", "icons", "none"], "description": "`none` takes all rules of these cells away." },
                    "op": { "type": "string", "enum": ops, "description": "cell: how to compare with `value`." },
                    "value": { "type": ["number", "string"], "description": "cell: a number, a text, a date such as `2027-01-31`, or a formula that starts with `=`." },
                    "to": to,
                    "formula": { "type": "string", "description": "formula: the cells for which this is true get the look. Written for the first cell, with `$` where it must not move: `=$D2>$F$1` colors whole rows." },
                    "style": { "type": ["string", "object"], "description": "cell and formula: a style of the workbook by its name, or the look itself, such as {\"fill\": \"#fde8e8\", \"color\": \"danger\", \"bold\": true}. Fields and colors are those of set_style's `styles`." },
                    "stops": {
                        "type": "array",
                        "description": "colorScale: two or three colors, from low to high.",
                        "items": object(
                            json!({
                                "at": { "description": "`min`, `max`, a number, or {\"percentile\": 50}." },
                                "color": { "type": "string", "description": "A kit token or #rrggbb." }
                            }),
                            &["at", "color"],
                        )
                    },
                    "color": { "type": "string", "description": "dataBar: a kit token or #rrggbb." },
                    "set": { "type": "string", "enum": ["arrows3", "arrows5", "lights3", "signs3", "flags3", "ratings5"], "description": "icons: which ones." },
                    "reverse": { "type": "boolean", "description": "icons: the best one for the lowest value." }
                }),
                &["path", "version", "at", "rule"],
            ),
        ),
    ]
}

fn all_specs() -> Vec<ToolSpec> {
    let range = "A range such as `Plan!B4:D9`, a name, a table or a whole sheet by its name.";
    vec![
        ToolSpec::new(
            "new_workbook",
            "Create a workbook folder and open it. Start from sheet names, or from a copy of another workbook. Returns its overview and version.",
            object(
                json!({
                    "path": path_schema(),
                    "name": { "type": "string", "description": "The workbook's name, as people will read it." },
                    "sheets": { "type": "array", "items": { "type": "string" }, "description": "The sheets' names, in order. Defaults to one sheet named Sheet1." },
                    "from": { "type": "string", "description": "Another workbook's folder to copy, instead of `sheets`. Its comments and suggestions stay behind." },
                    "kit": { "type": "string", "description": "The brand kit, by its id in list_kits. Without it, the one installed kit is used, or the neutral one when there are none or several." }
                }),
                &["path", "name"],
            ),
        ),
        ToolSpec::new(
            "open_workbook",
            "Open a workbook and return its overview: sheets, names, tables, charts, dashboards, watched outputs, problems, the version to write with and, when the canvas page is running, the link to give the person.",
            object(json!({ "path": path_schema() }), &["path"]),
        ),
        ToolSpec::new(
            "read_workbook",
            "Read a workbook's overview again: each sheet's id, name and used range, names with what they show, tables, charts, dashboards with their tiles, watched outputs, cells that cannot be calculated and problems in the files.",
            object(json!({ "path": path_schema() }), &["path"]),
        )
        .read_only(),
        ToolSpec::new(
            "read_range",
            "Read the cells of a range that hold something, one line each: address, content, role and format, then `->` and the value for a formula. An answer holds at most 500 cells; when there are more, call again with `from` set to the `next` it gives.",
            object(
                json!({
                    "path": path_schema(),
                    "range": { "type": "string", "description": range },
                    "from": { "type": "string", "description": "The cell to go on from: the `next` of the answer before." },
                    "suggested": suggested_schema()
                }),
                &["path", "range"],
            ),
        )
        .read_only(),
        ToolSpec::new(
            "get_selection",
            "What the person has selected in the canvas: the workbook, the sheet, the range and its first cells. On a dashboard it is the tile they are in and the cells behind it. Use it when they say \"this\" or \"here\".",
            object(json!({ "path": path_schema() }), &[]),
        )
        .read_only(),
        ToolSpec::new(
            "look",
            "See a range as the person sees it, as a picture with its column letters, row numbers and the charts that lie over it. Look after building a part, to catch cramped columns and wrong styles. The name of a sheet with a dashboard shows the dashboard, or one `tile` of it larger; a range of that sheet shows its cells.",
            object(
                json!({
                    "path": path_schema(),
                    "range": { "type": "string", "description": range },
                    "tile": { "type": "string", "description": "A tile of the dashboard, by its id." },
                    "theme": { "type": "string", "enum": ["light", "dark"], "description": "Defaults to light." },
                    "suggested": suggested_schema()
                }),
                &["path", "range"],
            ),
        )
        .read_only(),
        ToolSpec::new(
            "write_range",
            "Write values and formulas, all or nothing. A cell without a role gets one from its content: numbers and dates are inputs, formulas are calculations, a formula that is only a reference is a link, and text is a label. Returns the new version, what the formulas show, new errors and how watched outputs moved.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "new_sheets": { "type": "array", "items": { "type": "string" }, "description": "Names of sheets to add first, which the blocks can then use." },
                    "blocks": {
                        "type": "array",
                        "items": object(
                            with(
                                json!({
                                    "at": { "type": "string", "description": "The first cell, such as `Plan!B4`, or the whole range." },
                                    "values": { "description": "A list of rows, one list for a single row, or one value for the whole range. A formula starts with `=` and is Excel's, in English; given once for a range it is filled, with its references moving. Dates are `2027-01-31`. null leaves a cell alone, \"\" empties it, {\"text\": \"=1\"} is always text, and {\"md\": \"**Late**: [invoice](https://…)\"} gives some of the words of a text a look: `**bold**`, `*italic*`, `~~struck~~`, `<u>underlined</u>`, `[words](address)`, `[words]{danger}` for a color (a kit token or #rrggbb), and `\\` before a sign that is text. A string with the words that are there keeps their looks. Write numbers as numbers, never as \"1,200\" or \"12%\"." }
                                }),
                                look_schema("the block"),
                            ),
                            &["at", "values"],
                        )
                    }
                }),
                &["path", "version"],
            ),
        ),
        ToolSpec::new(
            "fill",
            "Fill a cell, a row or a column over a range, as Excel's fill handle does: references move and `$` holds them. Write a row's first formula, then fill it, so the row stays one pattern.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "from": { "type": "string", "description": "The cells to repeat: one cell, or the first row or column of `to`." },
                    "to": { "type": "string", "description": "The whole range to fill, `from` included." }
                }),
                &["path", "version", "from", "to"],
            ),
        ),
        ToolSpec::new(
            "set_style",
            "Change how cells look without touching their content (a style that says bold, italic, underline, strike or color takes that off single words); name number formats and styles; set column widths, row heights and frozen panes.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "cells": {
                        "type": "array",
                        "items": object(with(json!({ "range": { "type": "string", "description": range } }), look_schema("the range")), &["range"])
                    },
                    "formats": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Number formats to name, in lowercase as `loss-share`, by their Excel code: {\"bps\": \"0 \\\"bps\\\"\"}." },
                    "styles": { "type": "object", "additionalProperties": { "type": "object" }, "description": "Direct formatting to name: {\"loss\": {\"color\": \"danger\", \"bold\": true}}. Fields: bold, italic, underline, strike, size, color, fill, align, vertical, wrap, indent, border. Colors are kit tokens or #rrggbb." },
                    "layout": {
                        "type": "array",
                        "items": object(
                            json!({
                                "sheet": { "type": "string" },
                                "columns": { "type": ["object", "string"], "additionalProperties": { "type": ["number", "string"] }, "description": "`fit` makes every column as wide as what it shows, which is right for most sheets once their cells are written. Or by column, in pixels or `fit`: {\"A\": 220, \"B:D\": \"fit\"}. 96 unless set." },
                                "rows": { "type": "object", "additionalProperties": { "type": "number" }, "description": "Heights in pixels: {\"1\": 36}. A row is 24 high unless set, also with wrapped text." },
                                "freeze": object(json!({ "rows": { "type": "integer", "minimum": 0 }, "cols": { "type": "integer", "minimum": 0 } }), &[]),
                                "gridlines": { "type": "boolean" }
                            }),
                            &["sheet"],
                        )
                    }
                }),
                &["path", "version"],
            ),
        ),
        ToolSpec::new(
            "name_range",
            "Name cells, ranges and formulas so that formulas read well, note where an input comes from, and choose the few outputs to watch.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "names": {
                        "type": "array",
                        "items": object(
                            json!({
                                "name": { "type": "string", "description": "Letters, digits, dots and underscores, such as GrowthRate. Not what reads as a cell, such as Q1." },
                                "ref": { "type": "string", "description": "A range such as `Inputs!B2`, or a formula starting with `=` whose references all name their sheet. Leave it out to keep the one there is." },
                                "sheet": { "type": "string", "description": "Only for a name that belongs to one sheet: that sheet's name." },
                                "note": { "type": ["string", "null"], "description": "Where the number comes from, or what it means." },
                                "watch": { "type": "boolean", "description": "Whether every change shows what it does to this output. Only for cells, not for a formula." },
                                "remove": { "type": "boolean" }
                            }),
                            &["name"],
                        )
                    }
                }),
                &["path", "version", "names"],
            ),
        ),
        ToolSpec::new(
            "add_chart",
            "Add a chart, change the fields you give of one, or remove it. It is drawn in the kit's style from cells, so it moves with them, and it is a real chart in Excel. Returns a picture of it with notes on what may be wrong. Give it a `place` to float on a sheet, or show it on a dashboard with add_dashboard.",
            object(chart_schema(), &["path", "version"]),
        ),
        ToolSpec::new(
            "add_dashboard",
            "Show a sheet as a dashboard: filters, controls to try assumptions, a takeaway and tiles in a grid of 12 columns, over cells that hold the filters' values and the formulas behind each tile. Call it first with the layout, so the person sees it take shape, and then write the cells and charts. Call it again to change it. Formulas read a choice as `IF(B1=\"All\",\"<>All\",B1)`, and dates, whose cells can be empty, as `IF(B2=\"\",0,B2)` and `IF(B3=\"\",DATE(9999,12,31),B3+1)` with `<`, so that the last day counts in full; rows without a date never meet those, so add them where there are any. Returns what each tile shows and what is still missing.",
            object(dashboard_schema(), &["path", "version", "sheet"]),
        ),
        ToolSpec::new(
            "set_filter",
            "Set a dashboard's filters and controls as the person would, for everyone who has it open. Returns what each tile shows then. Set them back when you only wanted to look.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "sheet": { "type": "string", "description": "The dashboard's sheet. Needed when there are several." },
                    "values": {
                        "type": "array",
                        "items": object(
                            json!({
                                "filter": { "type": "string", "description": "Its label or its cell." },
                                "value": { "description": "One of the options or `All`; true or false for a toggle; {\"from\": \"2027-01-01\", \"to\": \"2027-03-31\"} for dates, where \"\" leaves an end open, or `All` for every day. For a control: its new value, null to put back its start, or {\"keep\": true} to make what it holds the start." }
                            }),
                            &["filter", "value"],
                        )
                    }
                }),
                &["path", "version", "values"],
            ),
        ),
    ]
}

/// The folder a call names, spelled one way, so a workbook never opens twice.
pub(crate) fn book_path(given: &str) -> Result<String, ToolError> {
    let parts: Vec<String> = Path::new(given)
        .components()
        .filter_map(|part| match part {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let path = parts.join("/");
    if path.is_empty() || !canvas_engine::docs::is_project_path(given) {
        return Err(ToolError::new(format!(
            "`{given}` must be a path inside the project, such as `plans/fleet.sheet`."
        )));
    }
    if let Some(why) = canvas_engine::os::name_problem(&path) {
        return Err(ToolError::new(format!("`{given}` cannot be the workbook's path. {why}.")));
    }
    if !path.ends_with(".sheet") || path == ".sheet" || path.ends_with("/.sheet") {
        let stem = Path::new(&path).file_stem().and_then(|s| s.to_str()).unwrap_or("fleet");
        return Err(ToolError::new(format!(
            "A workbook is a folder whose name ends in `.sheet`, such as `plans/{}.sheet`.",
            stem.trim_start_matches('.')
        )));
    }
    Ok(path)
}

/// The path of a new workbook, which on Windows must spell the folders that are there as they are: it would
/// be written into them, and then not open by this name.
pub(crate) fn new_book_path(root: &Path, given: &str) -> Result<String, ToolError> {
    let path = book_path(given)?;
    match spelled_on_disk(root, &path).filter(|_| cfg!(windows)) {
        Some(real) => Err(ToolError::new(format!(
            "`{given}` would be `{real}` on this computer. Use that path."
        ))),
        None => Ok(path),
    }
}

/// A path with each folder that is there under another mix of capitals spelled as on disk.
fn spelled_on_disk(root: &Path, path: &str) -> Option<String> {
    let mut real: Vec<String> = Vec::new();
    for name in path.split('/') {
        let here = std::fs::read_dir(root.join(real.join("/"))).into_iter().flatten().flatten();
        let all: Vec<String> =
            here.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        let lower = name.to_lowercase();
        let other = all.iter().find(|there| there.to_lowercase() == lower);
        let found = if all.iter().any(|there| there == name) { None } else { other };
        real.push(found.map_or(name, String::as_str).to_string());
    }
    let real = real.join("/");
    (real != path).then_some(real)
}

pub(crate) fn refused(why: Refused) -> ToolError {
    ToolError(why.0)
}

/// The kit a new workbook starts with: the one asked for, or the only one installed.
pub(crate) fn choose_kit<'a>(kits: &'a Kits, asked: Option<&str>) -> Result<&'a Kit, ToolError> {
    if let Some(id) = asked {
        return kits.kits.iter().find(|kit| kit.sheet.id == id).ok_or_else(|| {
            let all: Vec<&str> = kits.kits.iter().map(|kit| kit.sheet.id.as_str()).collect();
            ToolError::new(format!("There is no kit `{id}`. The kits are {}.", all.join(", ")))
        });
    }
    let mut own = kits.kits.iter().filter(|kit| kit.origin != Origin::BuiltIn);
    Ok(match (own.next(), own.next()) {
        (Some(only), None) => only,
        _ => &kits.kits[0],
    })
}

impl SheetModule {
    /// The workbook's document and its values, opened when they are not yet, and up to date.
    async fn session(
        &self,
        engine: &Arc<Engine>,
        path: &str,
    ) -> Result<(Arc<LiveDoc>, Arc<Mutex<Session>>), ToolError> {
        let live = engine.docs.open(&doc_key(KIND, path)).await?;
        // A command may have changed the files a moment ago, before the watcher tells.
        engine.docs.handle_disk_changes(self.store.files(path)).await;
        if !self.root.join(path).join(store::BOOK_FILE).is_file() {
            return Err(ToolError::new(format!(
                "`{path}` is not there any more: its folder was deleted, moved or belongs to another \
                 branch. Find it with list_workbooks, or make a new one."
            )));
        }
        let (doc, search) = (live.clone(), self.kits.clone());
        let (sources, key) = (self.sources.clone(), path.to_string());
        let root = self.root.clone();
        let session = blocking(move || {
            listen::expect_turns(&root);
            let session = sources.session(&key);
            let mut open = session.lock().unwrap();
            // Today is what it is for the person at the page, who may be far from this computer.
            // Set first, because a later change calculates again.
            if let Some(zone) = presence::timezone(doc.awareness()) {
                open.set_timezone(Some(zone));
            }
            open.sync(doc.doc());
            // The date first, since a pivot over a file can ask by it.
            open.refresh(CLOCK);
            drop(open);
            sources.refresh(&key, doc.doc());
            let mut open = session.lock().unwrap();
            open.sync(doc.doc());
            // A kit can change while it is being designed, and a workbook can change its kit.
            let kits = Kits::find(&search);
            let kit = book_kit(&kits, &open).0.sheet.clone();
            open.set_kit(kit);
            drop(open);
            session
        })
        .await?;
        Ok((live, session))
    }

    /// Runs `work` on an open workbook, away from the async threads.
    pub(crate) async fn on<T: Send + 'static>(
        &self,
        engine: &Arc<Engine>,
        path: &str,
        work: impl FnOnce(&mut Session, &LiveDoc) -> Result<T, ToolError> + Send + 'static,
    ) -> Result<T, ToolError> {
        let (live, session) = self.session(engine, path).await?;
        let (root, path) = (self.root.clone(), path.to_string());
        blocking(move || {
            let mut session = session.lock().unwrap();
            session.sync(live.doc());
            if session.is_asked() {
                session.still_asked(is_drafting(&root, &path));
            }
            if let Some(ago) = listen::since_turn(&root) {
                session.turn_ended(ago);
            }
            work(&mut session, &live)
        })
        .await?
    }

    /// The page of a workbook says that its person asked Claude to write all of it.
    pub(crate) async fn expect_draft(
        &self,
        engine: &Arc<Engine>,
        ask: &Value,
    ) -> Result<Value, ToolError> {
        let path = book_path(arg_str(ask, "path")?)?;
        let (root, book) = (self.root.clone(), path.clone());
        self.on(engine, &path, move |session, _| {
            session.begin_asked();
            session.still_asked(is_drafting(&root, &book));
            Ok(json!({}))
        })
        .await
    }

    async fn overview(&self, engine: &Arc<Engine>, path: &str) -> Result<Value, ToolError> {
        let search = self.kits.clone();
        let mut out = self
            .on(engine, path, move |session, _| {
                session.begin();
                let mut out = read::overview(session);
                if let Some(note) = book_kit(&Kits::find(&search), session).1 {
                    out["kitNote"] = note.into();
                }
                Ok(out)
            })
            .await?;
        let problems = self.store.problems(path);
        if !problems.is_empty() {
            out["problems"] = problems.into();
        }
        let mut all = Json::from_iter([("path".to_string(), Value::from(path))]);
        if let Value::Object(out) = out {
            all.extend(out);
        }
        Ok(Value::Object(all))
    }

    pub(crate) async fn open(
        &self,
        engine: &Arc<Engine>,
        path: &str,
    ) -> Result<ToolOutput, ToolError> {
        let mut out = self.overview(engine, path).await?;
        if engine.has_page() {
            out["canvas"] = engine.link(&format!("sheet={}", encode_query(path))).into();
        }
        Ok(ToolOutput::json(out))
    }

    pub(crate) async fn create(
        &self,
        engine: &Arc<Engine>,
        args: &Value,
    ) -> Result<String, ToolError> {
        let path = new_book_path(&self.root, arg_str(args, "path")?)?;
        let name = arg_str(args, "name")?.trim().to_string();
        if name.is_empty() {
            return Err(ToolError::new("Give the workbook a name."));
        }
        let names: Option<Vec<String>> = match args.get("sheets") {
            None | Some(Value::Null) => None,
            Some(list) => Some(serde_json::from_value(list.clone()).map_err(|_| {
                ToolError::new("`sheets` is a list of names, such as [\"Inputs\", \"Plan\"].")
            })?),
        };
        let from = arg_opt_str(args, "from").map(book_path).transpose()?;
        if from.is_some() && names.is_some() {
            return Err(ToolError::new("Give `sheets` or `from`, not both."));
        }
        if let Some(from) = &from {
            // The copy is made from the files, so what was just typed has to be in them.
            engine.docs.flush(&doc_key(KIND, from)).await.map_err(|e| {
                ToolError::new(format!(
                    "`{from}` has changes that cannot be saved yet, so it was not copied: {e:#}."
                ))
            })?;
        }
        let asked = arg_opt_str(args, "kit").map(str::to_string);
        let (root, folder) = (self.root.clone(), self.root.join(&path));
        let search = self.kits.clone();
        blocking(move || {
            let kits = Kits::find(&search);
            let mut files = match &from {
                Some(from) => store::read(&root.join(from))?,
                None => blank(names.unwrap_or_else(|| vec!["Sheet1".into()]))?,
            };
            files.parts.retain(|file, _| {
                !["comments/", "suggestions/"].iter().any(|folder| file.starts_with(folder))
            });
            files.book.insert("name".into(), name.into());
            files.book.shift_remove("state");
            if from.is_none() || asked.is_some() {
                let kit = &choose_kit(&kits, asked.as_deref())?.sheet;
                let kit = json!({ "name": kit.id, "version": kit.version });
                files.book.insert("kit".into(), kit);
            }
            store::create(&folder, files).map_err(ToolError::from)
        })
        .await??;
        Ok(path)
    }

    async fn selection(&self, engine: &Arc<Engine>, args: &Value) -> Result<ToolOutput, ToolError> {
        let only = match arg_opt_str(args, "path") {
            Some(path) => Some(doc_key(KIND, &book_path(path)?)),
            None => None,
        };
        let open = engine.docs.keys().into_iter().filter(|key| {
            key.starts_with(&format!("{KIND}:")) && only.as_ref().is_none_or(|only| only == key)
        });
        let latest = open
            .filter_map(|key| {
                let (at, selection) = selected(&*engine.docs.get(&key)?)?;
                Some((at, key, selection))
            })
            .max_by_key(|(at, _, _)| *at);
        let Some((_, key, selection)) = latest else {
            return Ok(ToolOutput::json(json!({ "selection": null })));
        };
        let path = key[KIND.len() + 1..].to_string();
        let mut out = self
            .on(engine, &path, move |session, _| {
                let text = |key: &str| selection.get(key).and_then(Value::as_str);
                let sheet = text("sheet").unwrap_or_default().to_string();
                // A page that shows a dashboard names the tile the person is in, or none.
                if selection.get("tile").is_some() && board::has(session, &sheet) {
                    return in_tile(session, &sheet, text("tile"));
                }
                let range: Option<CellRange> = text("range").and_then(|range| range.parse().ok());
                let (Some(range), true) = (range, session.files().sheets.contains_key(&sheet))
                else {
                    return Ok(json!({ "selection": null }));
                };
                let cell = text("cell")
                    .map(|cell| format!("{}!{cell}", target::quoted(session.sheet_name(&sheet))));
                let at = sheet_live::Target { sheet, range };
                let mut out = read::range(session, &at, None, 50).map_err(refused)?;
                out["cell"] = json!(cell);
                Ok(out)
            })
            .await?;
        out["path"] = path.into();
        Ok(ToolOutput::json(out))
    }

    async fn look(&self, engine: &Arc<Engine>, args: &Value) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(args, "path")?)?;
        let range = arg_str(args, "range")?.to_string();
        let theme = match arg_opt_str(args, "theme") {
            None | Some("light") => Theme::Light,
            Some("dark") => Theme::Dark,
            Some(other) => {
                return Err(ToolError::new(format!(
                    "`{other}` is not a theme: use light or dark."
                )));
            }
        };
        let tile = arg_opt_str(args, "tile").map(str::to_string);
        let search = self.kits.clone();
        let asked = args.clone();
        let look = self.on(engine, &path, move |session, _| {
            let with = suggested(session, asked["suggested"] == true)?;
            let session = with.as_ref().unwrap_or(session);
            let place = presence::place(session, "look", &asked);
            let board = draw::board_meant(session, &range, tile.is_some());
            let kits = Kits::find(&search);
            let fonts = fonts(book_kit(&kits, session).0);
            let family = session.kit().font.family.clone();
            let measure =
                |text: &str, bold: bool, size: f64| width(&fonts, &family, text, bold, size);
            let mut options =
                Options { theme, most_width: PICTURE.0, most_height: PICTURE.1, measure: &measure };
            if let Some(sheet) = board {
                options.most_height = DASHBOARD;
                let scene = scene::scene(session, &sheet, tile.as_deref(), &options);
                let scene = scene.map_err(refused)?;
                // One tile is drawn larger, up to the size of a picture that is not made smaller again.
                let fits = (PICTURE.0 / scene.width).min(DASHBOARD / scene.height);
                let scale = if tile.is_some() { fits.clamp(1.0, 2.0) as f32 } else { 1.0 };
                let png = svg_to_png(&scene.svg, &fonts, scale)?;
                let mut out = json!({
                    "version": session.version(),
                    "dashboard": session.sheet_name(&sheet),
                });
                if !scene.problems.is_empty() {
                    out["problems"] = json!(scene.problems);
                }
                if !scene.notes.is_empty() {
                    let notes = scene.notes.iter();
                    out["tiles"] =
                        notes.map(|(id, notes)| json!({ "id": id, "notes": notes })).collect();
                }
                if !scene.left_out.is_empty() {
                    out["cut"] = format!(
                        "The picture ends before these tiles: {}. Look at each with `tile`.",
                        scene.left_out.join(", ")
                    )
                    .into();
                }
                return Ok((ToolOutput::json(out).with_png(png), place));
            }
            let at = target::resolve(session, &range).map_err(refused)?;
            let at = draw::with_charts(session, at, &range);
            let picture = draw::picture(session, &at, &options);
            // A small range is drawn larger, so its text is easy to read.
            let scale = if picture.width <= PICTURE.0 / 2.0 && picture.height <= PICTURE.1 / 2.0 {
                2.0
            } else {
                1.0
            };
            let png = svg_to_png(&picture.svg, &fonts, scale)?;
            let mut out = json!({
                "version": session.version(),
                "range": session.address(&at.sheet, picture.range),
            });
            if picture.range != at.range {
                out["cut"] = format!(
                    "Only {} fits in one picture. Look at the rest on its own.",
                    session.address(&at.sheet, picture.range)
                )
                .into();
            }
            if !picture.narrow.is_empty() {
                let cells = picture.narrow.iter().take(20).map(ToString::to_string);
                out["tooNarrowFor"] = cells.collect();
            }
            if !picture.rounded.is_empty() {
                let cells = picture.rounded.iter().take(20).map(ToString::to_string);
                out["roundedToFit"] = cells.collect();
            }
            if !picture.cut.is_empty() {
                let cells = picture.cut.iter().take(20).map(ToString::to_string);
                out["cutTextIn"] = cells.collect();
            }
            if !picture.charts.is_empty() {
                let charts = picture.charts.iter().map(|(id, notes)| match notes.is_empty() {
                    true => json!({ "id": id }),
                    false => json!({ "id": id, "notes": notes }),
                });
                out["charts"] = charts.collect();
            }
            Ok((ToolOutput::json(out).with_png(png), place))
        });
        let (out, place) = look.await?;
        presence::show(engine, &path, place);
        Ok(out)
    }

    pub(crate) async fn build(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        (tool, kind): (Tool, Kind),
        mut args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(&args, "path")?)?;
        let Some(own) = args.as_object_mut() else {
            return Err(ToolError::new("The arguments are an object."));
        };
        own.shift_remove("path");
        let call = Call::read(kind, own, converse::stamp()).map_err(refused)?;
        let name = name.to_string();
        let (out, place) = self
            .on(engine, &path, move |session, live| {
                let mut txn = live.doc().transact_mut_with(ORIGIN_CLAUDE);
                let out =
                    route::land(session, &mut txn, tool, &call, args.clone()).map_err(refused)?;
                Ok((out, presence::place(session, &name, &args)))
            })
            .await?;
        presence::show(engine, &path, place);
        Ok(self.saved(engine, &path, out).await)
    }

    /// Finishes a change: reads the data files that it asks for, and puts it on disk before its call
    /// returns, so the next command, a commit or a script, sees it. Says when either did not work.
    pub(crate) async fn saved(&self, engine: &Arc<Engine>, path: &str, out: Value) -> ToolOutput {
        let mut problems = Vec::new();
        // The change is made, whatever comes of reading the data files.
        let mut out = match self.with_sources(engine, path, out.clone()).await {
            Ok(out) => out,
            Err(problem) => {
                problems.push(format!("The change is made, but then: {problem}"));
                out
            }
        };
        if let Err(problem) = engine.docs.flush(&doc_key(KIND, path)).await {
            problems.push(format!("The change is made but not on disk yet: {problem:#}."));
        }
        let waiting = self.store.waiting(path);
        if !waiting.is_empty() {
            problems.push(format!(
                "What changed in {} is not on disk, because the file there does not read. Repair it, \
                 and the change is saved.",
                waiting.join(" and ")
            ));
        }
        if !problems.is_empty() {
            out["notSaved"] = problems.join(" ").into();
        }
        ToolOutput::json(out)
    }

    /// Reads the data files that a change made the workbook ask for, and puts what they changed into
    /// the answer.
    async fn with_sources(
        &self,
        engine: &Arc<Engine>,
        path: &str,
        mut out: Value,
    ) -> Result<Value, ToolError> {
        let live = engine.docs.open(&doc_key(KIND, path)).await?;
        let (sources, key) = (self.sources.clone(), path.to_string());
        if !blocking(move || sources.refresh(&key, live.doc())).await? {
            return Ok(out);
        }
        self.on(engine, path, move |session, _| {
            build::settle(session, &mut out);
            Ok(out)
        })
        .await
    }

    /// Answers a building or reading tool, or none when the name is not one. The answer says what the
    /// person changed since the last one: its version covers that, so a write would go over it unseen.
    pub(crate) async fn tool_call(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        let path = args.get("path").and_then(Value::as_str).and_then(|path| book_path(path).ok());
        let mut answer = self.answer(engine, name, args).await?;
        if let Ok(out) = &mut answer
            && let Some(Value::Object(said)) = &mut out.structured
        {
            let own = said.get("path").and_then(Value::as_str).map(str::to_string);
            let session = path.or(own).and_then(|path| self.sources.known(&path));
            if let Some(session) = session {
                let news = session.lock().unwrap().news();
                if !news.is_empty() {
                    said.insert("changedByOthers".into(), news.into());
                    // The model reads the text, so that has to say it too.
                    let pictures = out.content.split_off(out.content.len().min(1));
                    *out = ToolOutput::json(Value::Object(std::mem::take(said)));
                    out.content.extend(pictures);
                }
            }
        }
        Some(answer)
    }

    async fn answer(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        let build = match name {
            _ if writes(name).is_some() => writes(name).expect("it was just found"),
            many::NAME => return Some(self.run_changes(engine, args).await),
            walk::NAME => return Some(self.walk_through(engine, args).await),
            _ if numbers::TOOLS.contains(&name) => {
                return Some(self.numbers_call(engine, name.to_string(), args).await);
            }
            _ if whatif::TOOLS.contains(&name) => {
                return Some(self.whatif_call(engine, name.to_string(), args).await);
            }
            _ if review::TOOLS.contains(&name) => {
                return Some(self.review(engine, name, &args).await);
            }
            _ if export::TOOLS.contains(&name) => {
                return Some(self.export(engine, &args).await);
            }
            _ if publish::TOOLS.contains(&name) => {
                return Some(self.publish(engine, &args).await);
            }
            _ if import::TOOLS.contains(&name) => {
                return Some(self.import(engine, &args).await);
            }
            _ if edits::TOOLS.contains(&name) => {
                return Some(self.import_edits(engine, &args).await);
            }
            _ if converse::TOOLS.contains(&name) => {
                return Some(self.converse(engine, name, &args).await);
            }
            _ => {
                return match self.data_call(engine, name, &args).await {
                    Some(answer) => Some(answer),
                    None => self.read_call(engine, name, &args).await,
                };
            }
        };
        let path = args.get("path").and_then(Value::as_str).map(str::to_string);
        let built = self.build(engine, name, build, args).await;
        match (name, built, path) {
            ("add_chart", Ok(out), Some(path)) => Some(self.with_chart(engine, &path, out).await),
            (_, built, _) => Some(built),
        }
    }

    /// Adds the picture of the chart that was just made, as the person sees it.
    async fn with_chart(
        &self,
        engine: &Arc<Engine>,
        path: &str,
        out: ToolOutput,
    ) -> Result<ToolOutput, ToolError> {
        let mut out = out.structured.unwrap_or_default();
        let waits = out.get("suggestion").is_some();
        let Some(id) = out["chart"].as_str().map(str::to_string) else {
            return Ok(ToolOutput::json(out));
        };
        let search = self.kits.clone();
        let drawn = self
            .on(engine, &book_path(path)?, move |session, _| {
                let with = suggested(session, waits)?;
                let session = with.as_ref().unwrap_or(session);
                let spec = chart::spec(session, &id).map_err(refused)?;
                let (width, height) =
                    spec.place.as_ref().map_or(TILE, |place| (place.width, place.height));
                let frame = Frame { width, height, whole: true };
                let drawing = chart::picture(session, &id, Theme::Light, frame).map_err(refused)?;
                let fonts = fonts(book_kit(&Kits::find(&search), session).0);
                let small = width <= PICTURE.0 / 2.0 && height <= PICTURE.1 / 2.0;
                let png = svg_to_png(&drawing.svg, &fonts, if small { 2.0 } else { 1.0 })?;
                let mut notes = drawing.notes;
                notes.extend(chart::doubts(session, &spec));
                Ok((notes, png))
            })
            .await;
        // The chart is made whether or not it can be drawn.
        match drawn {
            Ok((notes, png)) => {
                if !notes.is_empty() {
                    out["notes"] = notes.into();
                }
                Ok(ToolOutput::json(out).with_png(png))
            }
            Err(why) => {
                out["notDrawn"] = why.to_string().into();
                Ok(ToolOutput::json(out))
            }
        }
    }

    /// Answers a tool that says where numbers come from.
    async fn numbers_call(
        &self,
        engine: &Arc<Engine>,
        name: String,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(&args, "path")?)?;
        let search = self.kits.clone();
        let answer = self.on(engine, &path, move |session, _| {
            let mut out = numbers::call(&name, session, &args).map_err(refused)?;
            if name == "audit" && args["checklist"] == true {
                let kits = Kits::find(&search);
                out["checklist"] = book_kit(&kits, session).0.reviewer.as_str().into();
            }
            Ok((out, presence::place(session, &name, &args)))
        });
        let (out, place) = answer.await?;
        presence::show(engine, &path, place);
        Ok(ToolOutput::json(out))
    }

    /// Answers a tool that tries values out, on a copy of the workbook. The workbook itself stays free
    /// meanwhile, since a large one can take seconds.
    async fn whatif_call(
        &self,
        engine: &Arc<Engine>,
        name: String,
        mut args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(&args, "path")?)?;
        if let Some(args) = args.as_object_mut() {
            args.shift_remove("path");
        }
        let waits = args.as_object_mut().and_then(|args| args.shift_remove("suggested"));
        let copy = self.on(engine, &path, move |session, _| {
            match suggested(session, waits == Some(Value::Bool(true)))? {
                Some(with) => Ok(with),
                None => session.shadow().map_err(refused),
            }
        });
        let copy = copy.await?;
        let out = blocking(move || whatif::call(&name, &copy, args)).await?;
        Ok(ToolOutput::json(out.map_err(refused)?))
    }

    async fn read_call(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: &Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        let path = || book_path(arg_str(args, "path")?);
        let answer = async {
            match name {
                "new_workbook" => {
                    let path = self.create(engine, args).await?;
                    self.open(engine, &path).await
                }
                "open_workbook" => self.open(engine, &path()?).await,
                "read_workbook" => Ok(ToolOutput::json(self.overview(engine, &path()?).await?)),
                "read_range" => {
                    let range = arg_str(args, "range")?.to_string();
                    let from = arg_opt_str(args, "from").map(str::to_string);
                    let (path, args) = (path()?, args.clone());
                    let read = self.on(engine, &path, move |session, _| {
                        let with = suggested(session, args["suggested"] == true)?;
                        let session = with.as_ref().unwrap_or(session);
                        let at = target::resolve(session, &range).map_err(refused)?;
                        let out = read::range(session, &at, from.as_deref(), read::MOST_CELLS)
                            .map_err(refused)?;
                        Ok((out, presence::place(session, "read_range", &args)))
                    });
                    let (out, place) = read.await?;
                    presence::show(engine, &path, place);
                    Ok(ToolOutput::json(out))
                }
                "get_selection" => self.selection(engine, args).await,
                "show_workbook" => self.show(engine, args).await,
                _ => self.look(engine, args).await,
            }
        };
        let known = [
            "new_workbook",
            "open_workbook",
            "read_workbook",
            "read_range",
            "get_selection",
            "show_workbook",
            "look",
        ];
        if known.contains(&name) { Some(answer.await) } else { None }
    }
}

/// The workbook with Claude's open suggestions on it, when it is asked for.
pub(crate) fn suggested(session: &Session, asked: bool) -> Result<Option<Session>, ToolError> {
    asked.then(|| session.suggested()).transpose().map_err(refused)
}

/// The time zone of this computer by its IANA name, for `TODAY` and `NOW`.
pub(crate) fn timezone() -> Option<String> {
    let set = std::env::var("TZ").ok().map(|zone| zone.trim_start_matches(':').to_string());
    let local = || iana_time_zone::get_timezone().ok();
    set.filter(|zone| sheet_calc::Engine::knows_timezone(zone)).or_else(local)
}

/// The kit a workbook is drawn with, and what to say about it.
pub(crate) fn book_kit<'a>(kits: &'a Kits, session: &Session) -> (&'a Kit, Option<String>) {
    let kit = session.files().book.get("kit");
    let field = |key: &str| kit.and_then(|kit| kit.get(key)).and_then(Value::as_str);
    kits.for_workbook(field("name"), field("version"))
}

/// A workbook with empty sheets.
fn blank(names: Vec<String>) -> Result<Files, ToolError> {
    if names.is_empty() {
        return Err(ToolError::new("Give at least one sheet."));
    }
    let mut files = Files::default();
    let mut list = Vec::new();
    let mut seen = Vec::new();
    for name in names {
        target::check_sheet_name(&name).map_err(refused)?;
        if seen.contains(&name.to_lowercase()) {
            return Err(ToolError::new(format!("There are two sheets named `{name}`.")));
        }
        seen.push(name.to_lowercase());
        let id = target::new_id(&name, |id| files.sheets.contains_key(id));
        list.push(json!({ "id": id }));
        files.sheets.insert(id, SheetCells::new(name));
    }
    files.book.insert("version".into(), 1.into());
    files.book.insert("sheets".into(), list.into());
    Ok(files)
}

/// What someone who looks at a dashboard means by "this": the tile they are in, with the cells it
/// shows first.
fn in_tile(session: &Session, sheet: &str, tile: Option<&str>) -> Result<Value, ToolError> {
    let board = board::board(session, sheet, &Default::default()).map_err(refused)?;
    let Some(tile) = board.tiles.iter().find(|t| Some(t.id.as_str()) == tile) else {
        return Ok(
            json!({ "sheet": session.sheet_name(sheet), "dashboard": board.title, "tile": null }),
        );
    };
    let mut out = match tile.cells.first() {
        Some(cells) => {
            let at = target::resolve(session, cells).map_err(refused)?;
            read::range(session, &at, None, 50).map_err(refused)?
        }
        None => json!({}),
    };
    out["sheet"] = json!(session.sheet_name(sheet));
    out["dashboard"] = json!(board.title);
    out["tile"] = json!({
        "id": tile.id,
        "title": tile.title.as_ref().map(|title| &title.text),
        "cells": tile.cells,
    });
    Ok(out)
}

/// The newest selection a page shares, with its time.
fn selected(live: &LiveDoc) -> Option<(u64, Value)> {
    let awareness = live.awareness();
    let states = awareness.iter();
    let shared = states.filter_map(|(_, state)| {
        let value: Value = serde_json::from_str(state.data.as_deref()?).ok()?;
        let selection = value.get("selection")?.clone();
        selection.get("sheet")?.as_str()?;
        Some((selection.get("at").and_then(Value::as_u64).unwrap_or(0), selection))
    });
    shared.max_by_key(|(at, _)| *at)
}

/// The fonts to draw a kit's cells with. Inter is always there, for a kit without files of its own.
pub(crate) fn fonts(kit: &Kit) -> Fonts {
    static NEUTRAL: OnceLock<Fonts> = OnceLock::new();
    let neutral = NEUTRAL.get_or_init(|| {
        let mut fonts = Fonts::new();
        fonts.load_data(
            include_bytes!("../../../kits/neutral/canvases/sheet/fonts/Inter-Regular.ttf").to_vec(),
        );
        fonts.load_data(
            include_bytes!("../../../kits/neutral/canvases/sheet/fonts/Inter-Bold.ttf").to_vec(),
        );
        fonts.set_fallback("Inter");
        fonts
    });
    let mut fonts = neutral.clone();
    if let (Some(folder), Some(files)) = (&kit.addon, &kit.sheet.font.files) {
        for file in files.iter().filter(|file| canvas_engine::docs::is_project_path(file)) {
            if let Ok(data) = std::fs::read(folder.join(file)) {
                fonts.load_data(data);
            }
        }
    }
    fonts
}

/// The width of a text in the font it will be drawn with.
pub(crate) fn width(fonts: &Fonts, family: &str, text: &str, bold: bool, size: f64) -> f64 {
    let db = fonts.database();
    let named = |name: &str| {
        let mut faces: Vec<_> =
            db.faces().filter(|face| face.families.iter().any(|(own, _)| own == name)).collect();
        // The heaviest for bold text, and the one closest to regular for the rest.
        faces.sort_by_key(
            |face| {
                if bold { 1000 - face.weight.0 } else { face.weight.0.abs_diff(400) }
            },
        );
        faces.first().map(|face| face.id)
    };
    let guess = || text.chars().count() as f64 * size * 0.6;
    let Some(id) = named(family).or_else(|| named("Inter")) else { return guess() };
    let measured = db.with_face_data(id, |data, index| {
        let face = ttf_parser::Face::parse(data, index).ok()?;
        let advance = |c: char| {
            let glyph = face.glyph_index(c)?;
            face.glyph_hor_advance(glyph)
        };
        let em = f64::from(face.units_per_em());
        // A character the font lacks is drawn as wide as it is tall.
        let units = |c: char| advance(c).map_or(em, f64::from);
        Some(text.chars().map(units).sum::<f64>() * size / em)
    });
    measured.flatten().unwrap_or_else(guess)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_is_there_keeps_its_spelling() {
        let root = std::env::temp_dir().join(format!("sheet-spelling-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Plans/Next")).unwrap();
        let real = |path| spelled_on_disk(&root, path);
        assert_eq!(real("plans/next/fleet.sheet").as_deref(), Some("Plans/Next/fleet.sheet"));
        assert_eq!(real("Plans/Next/Fleet.sheet"), None);
        assert_eq!(real("other/fleet.sheet"), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
