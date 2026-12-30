//! Writes every kind of chart into one HTML page, in both themes, to look at.
//!
//!   cargo run -p sheet-chart --example gallery -- out/charts.html

use serde_json::{Value, json};
use sheet_chart::{ChartData, Frame, Look, draw};
use sheet_kit::{SheetKit, Theme};

fn main() {
    let path = std::env::args().nth(1).expect("the file to write");
    let kit = SheetKit::neutral();
    let mut page = String::from(
        "<!doctype html><meta charset=utf-8><style>body{margin:0;font-family:sans-serif}section{display:flex;flex-wrap:wrap;gap:16px;padding:16px}.d{background:#1e1e1c;color:#eee}figure{margin:0;border:1px solid #8884}</style>",
    );
    for (theme, class) in [(Theme::Light, "l"), (Theme::Dark, "d")] {
        let look = Look::new(&kit, theme);
        page += &format!("<section class={class}>");
        for (spec, data, (width, height)) in charts() {
            let mut full = json!({ "version": 1, "place": { "sheet": "plan", "cell": "A1", "width": 1, "height": 1 } });
            for (key, value) in spec.as_object().expect("an object") {
                full[key] = value.clone();
            }
            let spec = serde_json::from_value(full).expect("a chart");
            let data: ChartData = serde_json::from_value(data).expect("data");
            let drawing = draw(&spec, &data, &look, Frame { width, height, whole: true });
            page += &format!(
                "<figure>{}<small>{}</small></figure>",
                drawing.svg,
                drawing.notes.join(" ")
            );
        }
        page += "</section>";
    }
    std::fs::write(path, page).expect("the page is written");
}

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn named(names: &[&str]) -> Value {
    names.iter().map(|text| json!({ "text": text })).collect()
}

fn charts() -> Vec<(Value, Value, (f64, f64))> {
    let years = named(&["2027", "2028", "2029"]);
    let months = named(&MONTHS);
    let money = "$#,##0";
    let three = json!([
        { "name": "Members", "format": money, "values": [420_000, 760_000, 1_100_000] },
        { "name": "Day passes", "format": money, "values": [310_000, 420_000, 540_000] },
        { "name": "Sponsors", "format": money, "values": [90_000, 150_000, 264_000] }
    ]);
    let series =
        |n: usize| -> Value { (0..n).map(|_| json!({ "values": "Plan!B2:D2" })).collect() };
    let labelled = |n: usize| -> Value {
        (0..n).map(|_| json!({ "values": "Plan!B2:D2", "labels": true })).collect()
    };
    let wave = |a: f64, b: f64| -> Vec<f64> {
        (0..12)
            .map(|i| (a + b * (f64::from(i) * 0.7).sin() + f64::from(i) * b * 0.1).round())
            .collect()
    };
    let days: Vec<Value> = [0, 1, 2, 3, 10, 11, 12, 30, 31, 45]
        .iter()
        .map(|d| json!({ "text": format!("2027-{:02}-{:02}", 1 + d / 31, 1 + d % 31), "number": 46_388 + d, "date": true }))
        .collect();
    let mut out = Vec::new();
    let size = (440.0, 300.0);
    for kind in [
        "column",
        "column-stacked",
        "column-stacked-100",
        "bar",
        "bar-stacked",
        "bar-stacked-100",
        "area-stacked",
    ] {
        out.push((
            json!({ "type": kind, "title": format!("Revenue by source: {kind}"), "series": labelled(3), "source": "Plan sheet",
                    "axes": { "value": { "title": "US dollars" } } }),
            json!({ "categories": years, "series": three }),
            size,
        ));
    }
    out.push((
        json!({ "type": "line", "title": "Rides in the summer months pass every other season of the year", "subtitle": "Rides a month, by district", "series": series(3) }),
        json!({ "categories": months, "series": [
            { "name": "Harbour", "format": "#,##0", "values": wave(8000.0, 2000.0) }, { "name": "Old town", "format": "#,##0", "values": wave(5000.0, 1500.0) },
            { "name": "Hill", "format": "#,##0", "values": [2000, 2100, null, 2500, { "error": "#N/A" }, 2600, 2700, 2900, null, null, 2400, 2300] } ] }),
        size,
    ));
    out.push((
        json!({ "type": "line", "title": "Uneven dates keep their distance", "series": [{ "values": "A!A1", "highlight": [6] }] }),
        json!({ "categories": days, "series": [{ "name": "Price", "format": "0.00", "values": [101.2, 101.4, 102.0, 101.7, 103.1, 103.4, 103.2, 105.0, 104.8, 106.3] }] }),
        size,
    ));
    out.push((
        json!({ "type": "area", "title": "Two washes", "series": series(2) }),
        json!({ "categories": months, "series": [{ "name": "This year", "values": wave(800.0, 200.0) }, { "name": "Last year", "values": wave(600.0, 220.0) }] }),
        size,
    ));
    out.push((
        json!({ "type": "combo", "title": "Revenue and margin", "series": [{ "values": "A!A1" }, { "values": "A!A1", "as": "line", "axis": "secondary", "labels": true }],
                "axes": { "value": { "title": "US dollars", "format": "currency0" }, "secondary": { "title": "Margin", "format": "percent0" } } }),
        json!({ "categories": years, "series": [{ "name": "Revenue", "values": [820_000, 1_330_000, 1_904_000] }, { "name": "Margin", "format": "0.0%", "values": [-0.043, 0.081, 0.172] }] }),
        size,
    ));
    let steps = named(&["2027", "Members", "Day passes", "Repairs", "Before tax", "Tax", "2028"]);
    for (title, values, good) in [
        ("Members carried the year", json!([820, 340, 110, -210, 1060, -240, 820]), "up"),
        ("Costs that go below zero", json!([120, 90, -40, -310, -140, 200, 60]), "down"),
    ] {
        out.push((
            json!({ "type": "waterfall", "title": title, "series": [{ "values": "A!A1", "labels": true, "good": good }], "legend": "top" }),
            json!({ "categories": steps, "series": [{ "name": "Profit", "format": "$#,##0", "values": values, "totals": [0, 4, 6] }] }),
            size,
        ));
    }
    out.push((
        json!({ "type": "scatter", "title": "Busy stations need more repairs", "series": [{ "values": "A!A1", "x": "A!A1", "highlight": [3] }, { "values": "A!A1", "x": "A!A1" }],
                "axes": { "category": { "title": "Rides a day" }, "value": { "title": "Repairs a month" } } }),
        json!({ "series": [
            { "name": "Harbour", "x": [120, 180, 260, 300, 340, 410], "values": [4, 5, 14, 9, 12, 13] },
            { "name": "Hill", "x": [60, 90, 130, 200], "values": [3, 2, 6, 5] } ] }),
        size,
    ));
    for kind in ["pie", "doughnut"] {
        out.push((
            json!({ "type": kind, "title": "Where the money goes", "series": labelled(1), "legend": "right" }),
            json!({ "categories": named(&["Repairs", "Wages", "Rent", "Bikes", "Insurance", "Software", "Other", "Fees"]), "series": [{ "name": "Cost", "format": money, "values": [120, 340, 90, 210, 60, 30, 25, 3] }] }),
            size,
        ));
    }
    out.push((
        json!({ "type": "column", "title": "Revenue above or below target", "series": [{ "values": "A!A1", "good": "up", "labels": true }],
                "axes": { "value": { "format": "gap" } } }),
        json!({ "categories": months, "formats": { "gap": "+$#,##0;-$#,##0;\"Target\"" }, "series": [{ "name": "Gap", "format": "$#,##0", "values": [-1200, -800, 400, 650, -300, 900, 1400, 1700, 820, -450, 260, 1100] }] }),
        size,
    ));
    out.push((
        json!({ "type": "column", "title": "One bad month", "series": [{ "values": "A!A1", "highlight": [3], "labels": true }] }),
        json!({ "categories": months, "series": [{ "name": "Profit", "format": "#,##0", "values": [120, 80, -140, 60, 90, 130, 150, 170, 120, 95, 60, 40] }] }),
        size,
    ));
    out.push((
        json!({ "type": "bar", "title": "Rides by station", "series": labelled(1) }),
        json!({ "categories": named(&["Harbour Street and Pier", "Central Station", "Museum", "University Library North Entrance", "Hill Park", "Ferry"]), "series": [{ "name": "Rides", "format": "#,##0", "values": [48210, 39120, 21050, 18400, 9120, 4300] }] }),
        size,
    ));
    out.push((
        json!({ "type": "column", "title": "Long names wrap", "series": series(1) }),
        json!({ "categories": named(&["Harbour Street", "Central Station", "Museum Quarter East", "University", "Hill Park"]), "series": [{ "name": "Rides", "format": "#,##0", "values": [48210, 39120, 21050, 18400, 9120] }] }),
        size,
    ));
    out.push((
        json!({ "type": "column", "series": series(1) }),
        json!({ "series": [{ "name": "Rides", "values": (0..200).map(|i| (i * 37) % 101).collect::<Vec<_>>() }] }),
        (300.0, 160.0),
    ));
    out.push((
        json!({ "type": "pie", "title": "A share that is not known", "series": series(1) }),
        json!({ "categories": years, "series": [{ "name": "Cost", "values": [1, { "error": "#DIV/0!" }, 3] }] }),
        (300.0, 160.0),
    ));
    out
}
