//! Every kind of chart, and what must hold for each: nothing outside the picture, nothing made up.

use serde_json::{Value, json};
use sheet_chart::{ChartData, Drawing, Frame, Look, Mark, draw, spark};
use sheet_kit::{SheetKit, Theme};
use sheet_model::{CellValue, ErrorCode};

const KINDS: [&str; 14] = [
    "column",
    "column-stacked",
    "column-stacked-100",
    "bar",
    "bar-stacked",
    "bar-stacked-100",
    "line",
    "area",
    "area-stacked",
    "combo",
    "scatter",
    "pie",
    "doughnut",
    "waterfall",
];

fn look() -> Look {
    Look::new(&SheetKit::neutral(), Theme::Light)
}

fn chart(spec: Value, data: Value, width: f64, height: f64, whole: bool) -> Drawing {
    let mut full = json!({ "version": 1, "place": { "sheet": "plan", "cell": "A1", "width": 1, "height": 1 } });
    for (key, value) in spec.as_object().unwrap() {
        full[key] = value.clone();
    }
    let data: ChartData = serde_json::from_value(data).unwrap();
    draw(&serde_json::from_value(full).unwrap(), &data, &look(), Frame { width, height, whole })
}

fn plain(spec: Value, data: Value) -> Drawing {
    chart(spec, data, 480.0, 300.0, false)
}

fn series(n: usize) -> Value {
    (0..n).map(|_| json!({ "values": "Plan!B2:D2", "labels": true })).collect()
}

fn values(rows: &[Value]) -> Value {
    json!({
        "categories": [{ "text": "2027" }, { "text": "2028" }, { "text": "2029" }],
        "series": rows.iter().enumerate().map(|(i, v)| json!({ "name": format!("S{i}"), "values": v })).collect::<Vec<_>>()
    })
}

/// The heights of the columns of one series, read back from the picture.
fn columns(drawing: &Drawing, entry: usize) -> Vec<f64> {
    let spots = drawing.spots.iter().flat_map(|s| &s.values).filter(|v| v.entry == entry);
    let base = drawing.spots[0].y + drawing.spots[0].height;
    spots.filter_map(|v| v.at).map(|(_, y)| base - y).collect()
}

#[test]
fn every_kind_draws_at_every_size_without_a_broken_number() {
    let data = values(&[json!([4, 7, 9]), json!([3, null, 5]), json!([1, 2, 3])]);
    for kind in KINDS {
        for (width, height) in
            [(1.0, 1.0), (120.0, 80.0), (480.0, 300.0), (3000.0, 200.0), (f64::NAN, 300.0)]
        {
            for whole in [true, false] {
                let spec = json!({ "type": kind, "title": "A title", "source": "Plan", "series": series(3),
                    "axes": { "value": { "title": "Up" }, "category": { "title": "Along" } } });
                let drawing = chart(spec, data.clone(), width, height, whole);
                let svg = &drawing.svg;
                assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"), "{kind}");
                assert!(
                    !svg.contains("NaN") && !svg.contains("inf"),
                    "{kind} {width}x{height}: {svg}"
                );
                assert_eq!(svg.matches("<g ").count(), svg.matches("</g>").count());
                for spot in &drawing.spots {
                    for (x, y) in spot.values.iter().filter_map(|v| v.at) {
                        assert!((0.0..=drawing.width).contains(&x), "{kind} {width}: {x}");
                        assert!((0.0..=drawing.height).contains(&y), "{kind} {height}: {y}");
                    }
                }
            }
        }
    }
}

#[test]
fn an_empty_chart_says_so() {
    for kind in KINDS {
        let drawing = plain(json!({ "type": kind, "series": series(1) }), json!({}));
        assert!(drawing.svg.contains("no values to draw"), "{kind}");
        assert!(drawing.spots.is_empty());
    }
}

#[test]
fn column_heights_follow_the_values_from_zero() {
    let drawing =
        plain(json!({ "type": "column", "series": series(1) }), values(&[json!([100, 50, 25])]));
    let heights = columns(&drawing, 0);
    assert!(
        (heights[0] / heights[1] - 2.0).abs() < 0.01
            && (heights[1] / heights[2] - 2.0).abs() < 0.01
    );
}

#[test]
fn an_error_leaves_a_gap_and_is_told() {
    let rows = [json!([4, { "error": "#DIV/0!" }, 9]), json!([3, 4, 5])];
    let line = plain(json!({ "type": "line", "series": series(2) }), values(&rows));
    assert_eq!(line.notes, ["S0 has 1 cell with an error, not drawn."]);
    let rows = [json!([4, { "error": "#N/A" }, 9]), json!([3, 4, 5])];
    let told = plain(json!({ "type": "line", "series": series(2) }), values(&rows)).notes;
    assert_eq!(told, ["S0 has no value for 1 point."]);
    let there = &line.spots[1].values[0];
    assert_eq!((there.text.as_str(), there.at), ("#DIV/0!", None));

    // The stack it belongs to would show a wrong total, so all of it goes.
    let stack = plain(json!({ "type": "column-stacked", "series": series(2) }), values(&rows));
    assert!(stack.spots[1].values.iter().all(|v| v.at.is_none()));
    assert!(stack.notes[0].contains("1 stack is left out"));
    assert!(stack.spots[0].values.iter().all(|v| v.at.is_some()));

    let pie = plain(json!({ "type": "pie", "series": series(1) }), values(&rows));
    assert!(pie.spots.iter().all(|s| s.values[0].at.is_none() && s.values[0].share.is_none()));
    assert!(pie.svg.contains("not known") && !pie.svg.contains("data-at"));
}

#[test]
fn a_pie_refuses_parts_below_zero() {
    let pie =
        plain(json!({ "type": "doughnut", "series": series(1) }), values(&[json!([4, -1, 9])]));
    assert!(pie.notes[0].contains("below zero") && !pie.svg.contains("data-at"));
}

#[test]
fn shares_come_from_the_whole() {
    let rows = [json!([1, 1, 0]), json!([3, 1, 0])];
    let stack = plain(json!({ "type": "column-stacked-100", "series": series(2) }), values(&rows));
    let shares: Vec<_> =
        stack.spots[0].values.iter().map(|v| v.share.as_deref().unwrap()).collect();
    assert_eq!(shares, ["25%", "75%"]);
    let pie = plain(json!({ "type": "pie", "series": series(1) }), values(&[json!([1, 2, 1])]));
    assert_eq!(pie.spots[1].values[0].share.as_deref(), Some("50%"));
    assert_eq!(
        pie.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["2027", "2028", "2029"]
    );
}

#[test]
fn a_pie_of_one_part_is_a_full_circle() {
    let pie = plain(json!({ "type": "pie", "series": series(1) }), values(&[json!([5])]));
    assert_eq!(pie.spots[0].values[0].share.as_deref(), Some("100%"));
    assert!(pie.svg.contains("data-at=\"0\""));
}

#[test]
fn lines_keep_dates_their_true_distance_apart_and_columns_do_not() {
    let data = json!({
        "categories": [{ "text": "a", "number": 100, "date": true }, { "text": "b", "number": 101, "date": true }, { "text": "c", "number": 110, "date": true }],
        "series": [{ "name": "Price", "values": [1, 2, 3] }]
    });
    let xs = |kind| -> Vec<f64> {
        let drawing = plain(json!({ "type": kind, "series": series(1) }), data.clone());
        drawing.spots.iter().map(|s| s.values[0].at.unwrap().0).collect()
    };
    let line = xs("line");
    assert!(((line[2] - line[1]) / (line[1] - line[0]) - 9.0).abs() < 0.01, "{line:?}");
    let column = xs("column");
    assert!((column[2] - column[1] - (column[1] - column[0])).abs() < 0.01);
}

#[test]
fn a_second_axis_measures_its_own_series() {
    let spec = json!({ "type": "combo", "series": [
        { "values": "Plan!B4:D4" },
        { "values": "Plan!B7:D7", "as": "line", "axis": "secondary" }
    ], "axes": { "secondary": { "format": "percent0" } } });
    let drawing = plain(spec, values(&[json!([1000, 2000, 3000]), json!([0.1, 0.2, 0.3])]));
    assert_eq!((drawing.entries[0].mark, drawing.entries[1].mark), (Mark::Box, Mark::Line));
    let lines = columns(&drawing, 1);
    assert!(lines[2] > 50.0 && drawing.svg.contains(">30%<"), "{lines:?}");
}

#[test]
fn an_axis_the_person_set_holds_and_marks_stop_at_it() {
    let spec = json!({ "type": "column", "series": series(1), "axes": { "value": { "min": 0, "max": 5 } } });
    let drawing = plain(spec, values(&[json!([4, 7, 9])]));
    let heights = columns(&drawing, 0);
    assert!((heights[1] - drawing.spots[0].height).abs() < 0.01 && heights[1] == heights[2]);
}

#[test]
fn axis_formats_come_from_the_workbook_then_the_built_in_ones() {
    let spec = json!({ "type": "column", "series": series(1), "axes": { "value": { "format": "millions" } } });
    let mut data = values(&[json!([1_000_000, 2_000_000, 3_000_000])]);
    data["formats"] = json!({ "millions": "$0,,\"M\"" });
    assert!(plain(spec, data).svg.contains(">$3M<"));
}

#[test]
fn highlighted_points_stand_out_and_the_rest_step_back() {
    let spec =
        json!({ "type": "column", "series": [{ "values": "Plan!B2:D2", "highlight": [2] }] });
    let svg = plain(spec, values(&[json!([4, 7, 9])])).svg;
    let look = look();
    assert_eq!(svg.matches(&format!("Z\" fill=\"{}\"", look.highlight)).count(), 1);
    assert_eq!(svg.matches(&format!("Z\" fill=\"{}\"", look.muted)).count(), 2);
}

#[test]
fn a_series_that_says_which_way_is_good_is_coloured_by_its_sign() {
    let look = look();
    let (good, bad) = (look.tokens["success"], look.tokens["danger"]);
    let count = |svg: &str, color| svg.matches(&format!("Z\" fill=\"{color}\"")).count();
    let gap = values(&[json!([4, -7, 0.5])]);
    for (kind, way, of_good) in
        [("column", "up", 2), ("bar", "up", 2), ("combo", "up", 2), ("column", "down", 1)]
    {
        let one = json!({ "values": "Plan!B2:D2", "good": way, "labels": true });
        let drawing = plain(json!({ "type": kind, "series": [one] }), gap.clone());
        assert_eq!(count(&drawing.svg, good), of_good, "{kind} {way}");
        assert_eq!(count(&drawing.svg, bad), 3 - of_good, "{kind} {way}");
        assert!(drawing.svg.contains(">+4<") && drawing.svg.contains(">-7<"), "{}", drawing.svg);
        // The words beside the pointer have the colour of the mark they are about.
        let shown = |at: usize| drawing.spots[at].values[0].color.clone();
        let below = if way == "up" { bad } else { good };
        assert_eq!((shown(0), shown(1)), (None, Some(below.to_string())));
    }
    // One that does not say so has one colour, and so has a line, where nothing lies below zero.
    for one in [
        json!({ "type": "column", "series": [{ "values": "Plan!B2:D2" }] }),
        json!({ "type": "line", "series": [{ "values": "Plan!B2:D2", "good": "up" }] }),
    ] {
        let svg = plain(one, gap.clone()).svg;
        assert_eq!((count(&svg, good), count(&svg, bad)), (0, 0));
        assert!(!svg.contains(&bad.to_string()));
    }
    // A point that stands out keeps the colour of its side.
    let one = json!({ "values": "Plan!B2:D2", "good": "up", "highlight": [2] });
    let svg = plain(json!({ "type": "column", "series": [one] }), gap).svg;
    assert_eq!((count(&svg, good), count(&svg, bad)), (0, 1));
}

#[test]
fn past_the_palette_no_two_entries_share_a_colour() {
    let many: Vec<i32> = (1..=14).collect();
    let pie = plain(
        json!({ "type": "pie", "series": series(1) }),
        json!({ "series": [{ "values": many }] }),
    );
    let mut colors: Vec<_> = pie.entries.iter().map(|e| e.color.clone()).collect();
    colors.sort();
    colors.dedup();
    assert_eq!(colors.len(), 14);
}

#[test]
fn the_legend_is_left_out_for_one_series_unless_asked_for() {
    let one = values(&[json!([4, 7, 9])]);
    let place =
        |spec: Value, data: &Value| serde_json::to_value(plain(spec, data.clone()).legend).unwrap();
    assert_eq!(place(json!({ "type": "line", "series": series(1) }), &one), "none");
    assert_eq!(place(json!({ "type": "line", "series": series(1), "legend": "top" }), &one), "top");
    let two = values(&[json!([4]), json!([5])]);
    assert_eq!(place(json!({ "type": "line", "series": series(2) }), &two), "bottom");
}

#[test]
fn names_from_cells_are_escaped() {
    let data = json!({ "categories": [{ "text": "<script>" }], "series": [{ "name": "\"><b>", "values": [1] }] });
    let spec = json!({ "type": "column", "title": "<i>", "alt": "a\"b", "series": series(1), "legend": "top" });
    let svg = chart(spec, data, 480.0, 300.0, true).svg;
    assert!(!svg.contains("<script") && !svg.contains("<b>") && !svg.contains("<i>"));
    assert!(svg.contains("aria-label=\"a&quot;b\""));
}

#[test]
fn a_long_series_keeps_a_bounded_number_of_places_to_rest() {
    let many: Vec<i32> = (0..20_000).collect();
    let drawing = plain(
        json!({ "type": "line", "series": [{ "values": "A!A1" }] }),
        json!({ "series": [{ "name": "N", "values": many }] }),
    );
    assert!(drawing.spots.len() <= 1000);
    assert_eq!(drawing.notes, ["N is drawn up to its first 10000 points."]);
}

#[test]
fn scatter_pairs_need_both_numbers() {
    let data = json!({ "series": [{ "name": "S", "x": [1, null, 3], "values": [5, 6, { "error": "#N/A" }] }] });
    let drawing =
        plain(json!({ "type": "scatter", "series": [{ "values": "A!A1", "x": "A!A1" }] }), data);
    assert_eq!(drawing.spots.len(), 1);
    assert_eq!(drawing.notes[0], "1 point has no number along the bottom, not drawn.");
}

#[test]
fn a_trend_needs_two_numbers_and_never_hides_an_error_at_its_end() {
    let n = CellValue::Number;
    let draw = |values: &[CellValue]| spark(values, &look(), 96.0, 28.0);
    assert!(draw(&[n(1.0)]).is_none() && draw(&[]).is_none());
    let svg = draw(&[n(1.0), n(3.0), n(2.0), CellValue::Blank]).unwrap();
    assert!(svg.contains("<circle") && svg.contains("aria-hidden"));
    let broken = draw(&[n(1.0), n(3.0), CellValue::error(ErrorCode::Div0)]).unwrap();
    assert!(!broken.contains("<circle"));
}

#[test]
fn a_part_that_is_text_spoils_its_whole_too() {
    let rows = [json!([1, "n/a", 1])];
    let pie = plain(json!({ "type": "pie", "series": series(1) }), values(&rows));
    assert!(!pie.svg.contains("data-at"));
    let stack = plain(json!({ "type": "bar-stacked-100", "series": series(1) }), values(&rows));
    assert!(stack.spots[1].values[0].at.is_none() && stack.spots[0].values[0].at.is_some());
}

#[test]
fn a_stack_of_zeros_is_drawn_as_zero() {
    let rows = [json!([4, 0, 2]), json!([1, 0, 2])];
    let area = plain(json!({ "type": "area-stacked", "series": series(2) }), values(&rows));
    assert!(area.spots[1].values.iter().all(|v| v.at.is_some()) && area.notes.is_empty());
    let none =
        plain(json!({ "type": "column-stacked", "series": series(1) }), values(&[json!([0, 0])]));
    assert!(!none.svg.contains("None of these"));
}

#[test]
fn a_line_past_the_end_is_cut_there_and_not_bent() {
    let spec = json!({ "type": "line", "series": [{ "values": "A!A1" }], "axes": { "value": { "min": 0, "max": 5 } } });
    let drawing = plain(spec, values(&[json!([4, 9, 4])]));
    assert_eq!(drawing.notes, ["1 value lies past the ends set for an axis."]);
    let line = drawing.svg.split("d=\"").find(|d| d.contains("stroke-linejoin")).unwrap();
    let top = line.split('L').nth(1).unwrap().split(' ').nth(1).unwrap().parse::<f64>().unwrap();
    assert!(top < drawing.spots[0].y - 50.0, "{line}");
}

#[test]
fn numbers_near_the_largest_there_is_do_not_stop_a_drawing() {
    for kind in KINDS {
        for row in [
            json!([1, 1.7e308]),
            json!([-1.7e308, 1.7e308]),
            json!([-1e300, 1e300]),
            json!([1e-320, 0]),
            json!([1e15, 1.000_000_000_000_001e15]),
        ] {
            let drawing = plain(json!({ "type": kind, "series": series(1) }), values(&[row]));
            assert!(!drawing.svg.contains("NaN") && !drawing.svg.contains("inf"), "{kind}");
        }
    }
}

/// Every text of a drawing: where it starts and ends, its base line and its words.
fn texts(svg: &str) -> Vec<(f64, f64, f64, String)> {
    let texts = svg.split("<text ").skip(1);
    texts
        .map(|t| {
            let read = |name: &str| {
                t.split(&format!("{name}=\"")).nth(1).unwrap().split('"').next().unwrap()
            };
            let words = t.split('>').nth(1).unwrap().split('<').next().unwrap().to_string();
            let (x, y): (f64, f64) = (read("x").parse().unwrap(), read(" y").parse().unwrap());
            // Digits, which the tests use, are about this wide.
            let wide = words.chars().count() as f64 * 6.5;
            let start = match read("text-anchor") {
                "start" => x,
                "end" => x - wide,
                _ => x - wide / 2.0,
            };
            (start, start + wide, y, words)
        })
        .collect()
}

#[test]
fn months_all_take_two_lines_when_one_has_to() {
    let spec = json!({ "type": "column", "series": series(1) });
    let months = ["Jun 2026", "Jul 2026", "Aug 2026", "Sep 2026"];
    let categories: Vec<Value> = months.iter().map(|month| json!({ "text": month })).collect();
    let mut data = values(&[json!([1, 2, 3, 4])]);
    data["categories"] = categories.into();
    let mut wrapped = 0;
    for width in (200..420).step_by(4) {
        let found = texts(&chart(spec.clone(), data.clone(), f64::from(width), 260.0, true).svg);
        if found.iter().any(|text| text.3 == "2026") {
            wrapped += 1;
            assert!(!found.iter().any(|text| months.contains(&text.3.as_str())), "{width}");
        }
    }
    assert!(wrapped > 0);
}

#[test]
fn labels_stay_in_the_picture_and_off_each_other() {
    let days: Vec<Value> = (1..=31)
        .map(|d| json!({ "text": format!("2027-01-{d:02}"), "number": 46_387 + d, "date": true }))
        .collect();
    let rising: Vec<i32> = (1..=31).map(|d| d * 61_000).collect();
    let below = json!({ "categories": [{ "text": "Jan" }, { "text": "Feb" }], "series": [{ "name": "S", "values": [-100, -50] }] });
    let long = json!({ "categories": days, "series": [{ "name": "S", "values": rising }] });
    for kind in ["column", "line", "bar"] {
        for hidden in [true, false] {
            for data in [&below, &long] {
                for width in [300.0, 480.0] {
                    let spec = json!({ "type": kind, "series": series(1), "axes": { "category": { "hidden": hidden } } });
                    let drawing = chart(spec, data.clone(), width, 200.0, false);
                    let texts = texts(&drawing.svg);
                    for (at, a) in texts.iter().enumerate() {
                        assert!(a.0 > -4.0 && a.1 < width + 4.0, "{kind} {width}: {a:?}");
                        for b in &texts[at + 1..] {
                            let over =
                                a.0 + 3.0 < b.1 && b.0 + 3.0 < a.1 && (a.2 - b.2).abs() < 9.0;
                            assert!(!over, "{kind} {width} {hidden}: {a:?} {b:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_category_axis_can_have_a_format_of_its_own() {
    let data = json!({ "categories": [{ "text": "2027-01-31", "number": 46_418, "date": true }], "series": [{ "name": "S", "values": [1] }] });
    let spec = json!({ "type": "line", "series": series(1), "axes": { "category": { "format": "month" } } });
    let drawing = plain(spec, data);
    assert_eq!(drawing.spots[0].label, "Jan 2027");
    assert!(drawing.svg.contains(">Jan 2027<"));
}

#[test]
fn a_small_picture_gives_up_its_labels_before_its_marks() {
    let spec = json!({ "type": "column", "title": "A title", "series": series(1),
        "axes": { "value": { "title": "Up" }, "category": { "title": "Along" } } });
    let drawing = chart(spec, values(&[json!([1, 2, 3])]), 80.0, 60.0, true);
    assert!(drawing.svg.contains("data-at") && !drawing.svg.contains("height=\"-"));
    assert!(drawing.spots.iter().all(|s| s.height > 40.0));
}

#[test]
fn scatter_points_past_an_end_are_told() {
    let data = json!({ "series": [{ "name": "S", "x": [1, 2, 3], "values": [5, 60, 70] }] });
    let spec = json!({ "type": "scatter", "series": [{ "values": "A!A1" }], "axes": { "value": { "max": 10 } } });
    assert_eq!(plain(spec, data).notes, ["2 values lie past the ends set for an axis."]);
}

#[test]
fn a_trend_shows_numbers_that_stand_alone() {
    let values: Vec<CellValue> =
        serde_json::from_value(json!([1, { "error": "#N/A" }, 3, { "error": "#N/A" }, 2, 4]))
            .unwrap();
    assert_eq!(spark(&values, &look(), 96.0, 28.0).unwrap().matches("<circle").count(), 3);
}

#[test]
fn the_smallest_picture_of_any_chart_is_drawn() {
    let data = json!({ "categories": [{ "text": "A long name for a place" }],
        "series": [{ "name": "S", "x": [1e14, 5e14], "values": [1e14, 5e14], "xFormat": "$#,##0.00", "format": "$#,##0.00" }] });
    for kind in KINDS {
        for whole in [true, false] {
            let spec = json!({ "type": kind, "title": "T", "source": "S", "series": [{ "values": "A!A1", "labels": true }] });
            assert!(!chart(spec, data.clone(), 1.0, 1.0, whole).svg.contains("NaN"));
        }
    }
}

#[test]
fn a_blank_in_a_stacked_area_narrows_its_band() {
    let rows = [json!([5, null, 5]), json!([3, 3, 3])];
    let drawing = plain(json!({ "type": "area-stacked", "series": series(2) }), values(&rows));
    assert_eq!(drawing.svg.matches("fill-opacity").count(), 2);
    assert!(!drawing.svg.contains("<circle"));
    assert_eq!(drawing.spots[1].values.len(), 1, "a blank cell is not told as a value");
}

#[test]
fn the_label_of_the_tallest_column_stands_above_it() {
    let spec = json!({ "type": "column", "series": [{ "values": "A!A1", "labels": true }] });
    let drawing = plain(spec, values(&[json!([100, 50])]));
    let top = drawing.spots[0].values[0].at.unwrap().1;
    let label =
        texts(&drawing.svg).into_iter().filter(|t| t.3 == "100").min_by(|a, b| a.2.total_cmp(&b.2));
    assert!(label.unwrap().2 < top);
}

#[test]
fn dates_from_new_to_old_keep_their_distance_too() {
    let days = [110, 101, 100].map(|d| json!({ "text": d.to_string(), "number": d, "date": true }));
    let data = json!({ "categories": days, "series": [{ "name": "S", "values": [1, 2, 3] }] });
    let drawing = plain(json!({ "type": "line", "series": series(1) }), data);
    let at: Vec<f64> = drawing.spots.iter().map(|s| s.values[0].at.unwrap().0).collect();
    assert!(((at[1] - at[0]) / (at[2] - at[1]) - 9.0).abs() < 1e-6, "{at:?}");
}

#[test]
fn labels_of_close_points_are_left_out() {
    let data = json!({ "series": [{ "name": "S", "x": [1, 1.01, 1.02, 9], "values": [500, 501, 502, 100] }] });
    let drawing =
        plain(json!({ "type": "scatter", "series": [{ "values": "A!A1", "labels": true }] }), data);
    let shown = texts(&drawing.svg);
    let labels =
        shown.iter().filter(|t| ["500", "501", "502"].contains(&t.3.as_str()) && t.0 > 60.0);
    assert!(labels.count() <= 2);
    assert_eq!(drawing.spots.len(), 4);
}

#[test]
fn every_colour_of_a_long_pie_can_be_seen() {
    let many: Vec<i32> = (0..60).map(|_| 1).collect();
    let drawing = plain(json!({ "type": "pie", "series": series(1) }), values(&[json!(many)]));
    for entry in &drawing.entries {
        let part = |at| i32::from_str_radix(&entry.color[at..at + 2], 16).unwrap();
        assert!(part(1) + part(3) + part(5) < 3 * 232, "{}", entry.color);
    }
}

#[test]
fn a_highlight_keeps_the_colour_of_its_series_beside_others() {
    let spec = json!({ "type": "column", "series": [{ "values": "A!A1" }, { "values": "A!A2", "highlight": [2] }] });
    let drawing = plain(spec, values(&[json!([1, 2]), json!([3, 4])]));
    let second = drawing.svg.split("data-at=\"1\"").nth(2).unwrap();
    assert!(second.contains(&format!("fill=\"{}\"", drawing.entries[1].color)));
}

#[test]
fn many_labels_are_placed_in_good_time() {
    let row: Vec<i32> = (0..10_000).map(|i| i * 37 % 101).collect();
    let all: Vec<Value> = (0..5).map(|_| json!({ "values": "A!A1", "labels": true })).collect();
    let start = std::time::Instant::now();
    plain(json!({ "type": "column", "series": all }), values(&vec![json!(row); 5]));
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn a_label_wider_than_its_column_keeps_off_the_next_one() {
    let row = json!([1e6, 3e6, 1e6, 3e6, 1e6, 3e6]);
    let spec = json!({ "type": "column", "series": [{ "values": "A!A1", "labels": true }] });
    let data = json!({ "series": [{ "name": "S", "values": row, "format": "$#,##0" }] });
    let drawing = chart(spec, data, 300.0, 200.0, false);
    let first = drawing.spots[0].values[0].at.unwrap();
    assert!(
        !texts(&drawing.svg).iter().any(|t| t.3 == "$1,000,000" && t.0 > 60.0 && t.2 < first.1)
    );
}

#[test]
fn a_label_is_left_out_where_another_line_runs() {
    let one = json!([{ "values": "A!A1", "labels": true }, { "values": "A!A2" }]);
    let rows = |other: i32| values(&[json!([107, 107, 107]), json!([other, other, other])]);
    let count = |other: i32| {
        let drawing = plain(
            json!({ "type": "line", "axes": { "value": { "min": 0, "max": 200 } }, "series": one }),
            rows(other),
        );
        drawing.svg.matches(">107<").count()
    };
    assert_eq!((count(113), count(10)), (0, 3));
}

#[test]
fn a_loss_in_a_whole_keeps_its_sign() {
    let rows = [json!([70]), json!([-30])];
    let drawing =
        plain(json!({ "type": "column-stacked-100", "series": series(2) }), values(&rows));
    assert_eq!(drawing.spots[0].values[1].share.as_deref(), Some("-30%"));
}

#[test]
fn axis_labels_stand_clear_and_inside() {
    let names = json!([{ "text": "A rather long category name" }, { "text": "Another long category name" }]);
    for (kind, at) in [
        ("bar", (300.0, 200.0)),
        ("bar", (160.0, 120.0)),
        ("scatter", (160.0, 120.0)),
        ("scatter", (300.0, 200.0)),
        ("combo", (160.0, 120.0)),
        ("line", (300.0, 200.0)),
    ] {
        let one = json!({ "name": "S", "x": [-1_200_000, 400_000, 3_300_000], "values": [-120_000, 400_000, 220_000], "format": "#,##0", "xFormat": "#,##0" });
        let spec = json!({ "type": kind, "axes": { "category": { "hidden": kind == "line" } },
            "series": [{ "values": "A!A1", "labels": true }, { "values": "A!A2", "labels": true, "axis": "secondary", "as": "line" }] });
        let drawing =
            chart(spec, json!({ "categories": names, "series": [one, one] }), at.0, at.1, false);
        let texts = texts(&drawing.svg);
        assert!(texts.len() > 2, "{kind}");
        for (i, a) in texts.iter().enumerate() {
            assert!(a.0 > -6.0 && a.1 < at.0 + 6.0 && a.2 <= at.1, "{kind}: {a:?}");
            for b in &texts[i + 1..] {
                let over = a.0 + 4.0 < b.1 && b.0 + 4.0 < a.1 && (a.2 - b.2).abs() < 8.0;
                assert!(!over, "{kind}: {a:?} {b:?}");
            }
        }
    }
}

#[test]
fn a_pie_without_series_says_that_there_is_nothing() {
    let drawing = plain(json!({ "type": "pie", "series": [] }), values(&[json!([1, 2])]));
    assert!(drawing.svg.contains("no values to draw"));
}

#[test]
fn a_small_picture_keeps_the_format_of_its_categories() {
    let data = json!({ "categories": [{ "text": "2027-01-31", "number": 46_418, "date": true }], "series": [{ "name": "S", "values": [1] }] });
    let spec = json!({ "type": "line", "series": series(1), "axes": { "category": { "format": "month" } } });
    assert_eq!(chart(spec, data, 80.0, 60.0, true).spots[0].label, "Jan 2027");
}

#[test]
fn a_whole_in_one_part_is_drawn_at_any_size() {
    for kind in ["pie", "doughnut"] {
        let drawing = chart(
            json!({ "type": kind, "series": series(1) }),
            values(&[json!([5])]),
            160.0,
            100.0,
            false,
        );
        // Down to the lowest point and back up.
        assert!(drawing.svg.contains("80 98A48 48 0 0 1 80 2"), "{}", drawing.svg);
    }
}

#[test]
fn a_waterfall_steps_from_total_to_total() {
    let draw = |values: Value, more: Value| {
        let mut series = json!({ "values": "Plan!B2:B5", "labels": true });
        for (key, value) in more.as_object().unwrap() {
            series[key] = value.clone();
        }
        plain(
            json!({ "type": "waterfall", "series": [series, { "values": "Plan!C2:C5" }] }),
            json!({ "series": [{ "name": "Year", "values": values, "totals": [0, 3] }] }),
        )
    };
    let drawing = draw(json!([100, 40, -60, 80]), json!({}));
    let entries: Vec<&str> = drawing.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(entries, ["Total", "Increase", "Decrease"]);
    let spots: Vec<_> = drawing.spots.iter().map(|s| &s.values[0]).collect();
    assert_eq!(spots.iter().map(|v| v.entry).collect::<Vec<_>>(), [0, 1, 2, 0]);
    let texts: Vec<&str> = spots.iter().map(|v| v.text.as_str()).collect();
    assert_eq!(texts, ["100", "+40", "-60", "80"]);
    // The step down ends where the last total does.
    let at = |n: usize| spots[n].at.unwrap().1;
    assert!((at(2) - at(3)).abs() < 0.01 && at(1) < at(0));
    assert!(drawing.notes.is_empty(), "{:?}", drawing.notes);

    // Costs that rise are bad.
    let costs = draw(json!([100, 40, -60, 80]), json!({ "good": "down" }));
    assert_eq!(costs.entries[1].color, drawing.entries[2].color);
    // Past an error, the level is not known until the next total.
    let gap = draw(json!([100, { "error": "#N/A" }, -60, 80]), json!({}));
    let drawn: Vec<bool> = gap.spots.iter().map(|s| s.values[0].at.is_some()).collect();
    assert_eq!(drawn, [true, false, false, true]);
    assert!(gap.notes.iter().any(|note| note.contains("1 step is left out")), "{:?}", gap.notes);
    let off = draw(json!([100, 40, -60, 90]), json!({}));
    assert_eq!(off.notes, ["The steps before 4 come to 80, and its cell says 90."]);
}
