//! Data that code gives to elements: where it is found, and how a change is written.

use canvas_tsx::{Datum, Edit, EditError, Reason, apply_edits, outline};
use serde_json::{Value, json};

const PAGE: &str = r##"import { BarChart, Calendar, DatePicker, Table } from '@kit';

// The boats of today.
const boats = [
  { name: 'Saltmarsh', owner: 'Ines', nights: 3, tags: ['a', 'b'] }, // the first
  { name: 'Grey Heron', owner: 'Tobias', nights: 1, tags: ['c'] },
  { name: 'North Wind', owner: "Oskar", nights: 2, tags: [] },
] as const;
const moved = [3, 1, 2];
moved.sort();

export default function Page({ title }) {
  const series = [{ key: 'nights', label: 'Nights' }];
  return (
    <main>
      <h1>{title}</h1>
      <BarChart data={boats} x="name" series={series} label="Nights" />
      <table>
        {boats.map((boat, i) => (
          <tr key={boat.name}>
            <td>{i + 1}</td>
            <td>{boat.name}</td>
            <td>{boat.nights} nights for {boat.owner}</td>
            <td title={boat.owner}>{boat.nights.toFixed(2)}</td>
            {boat.tags.map((tag) => <b>{tag}</b>)}
          </tr>
        ))}
      </table>
      {boats.map(({ name, owner: who }) => <p title={name}>{who}</p>)}
      {boats.filter((b) => b.nights > 1).map((boat) => <i>{boat.name}</i>)}
      {moved.map((n) => <u>{n}</u>)}
      <DatePicker defaultValue={new Date(2030, 4, 14)} />
      <Calendar selected={{ from: new Date(2030, 4, 14, 9), to: new Date('2030-05-20') }} />
    </main>
  );
}
"##;

fn data(id: &str) -> Vec<Datum> {
    of(PAGE, id)
}

fn of(source: &str, id: &str) -> Vec<Datum> {
    let all = outline("a.tsx", source).unwrap();
    all.into_iter().find(|e| e.id == id).unwrap_or_else(|| panic!("no {id}")).data
}

fn set(source: &str, edit: Value) -> String {
    let mut edit = edit;
    edit["op"] = json!("setData");
    let edit: Edit = serde_json::from_value(edit).unwrap();
    apply_edits("a.tsx", source, &[edit]).unwrap_or_else(|e| panic!("{e}")).source
}

fn refused(edit: Value) -> Reason {
    let mut edit = edit;
    edit["op"] = json!("setData");
    match apply_edits("a.tsx", PAGE, &[serde_json::from_value(edit).unwrap()]) {
        Err(EditError::Refused(refusal)) => refusal.reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn swap(from: &str, to: &str) -> String {
    assert_eq!(PAGE.matches(from).count(), 1, "{from}");
    PAGE.replace(from, to)
}

#[test]
fn a_list_in_the_file_is_known_to_what_shows_it() {
    let chart = data("Page/main/BarChart");
    assert_eq!(chart.len(), 2);
    assert_eq!((chart[0].prop.as_deref(), chart[0].each), (Some("data"), false));
    assert_eq!(chart[0].values[0][1]["name"], "Grey Heron");
    assert_eq!(chart[1].values, [json!([{ "key": "nights", "label": "Nights" }])]);

    let cell = data("Page/main/table/tr/td:2");
    let names = json!(["Saltmarsh", "Grey Heron", "North Wind"]);
    assert_eq!((cell[0].part, cell[0].each, json!(cell[0].values)), (Some(0), true, names.clone()));
    let mixed = data("Page/main/table/tr/td:3");
    assert_eq!(json!(mixed[0].values), json!([3, 1, 2]));
    assert_eq!((mixed[1].part, &mixed[1].values[2]), (Some(1), &json!("Oskar")));
    // A list in a list, in the order it is drawn.
    assert_eq!(json!(data("Page/main/table/tr/b")[0].values), json!(["a", "b", "c"]));
    let taken = data("Page/main/p");
    assert_eq!(json!(taken[0].values), names);
    assert_eq!(json!(taken[1].values), json!(["Ines", "Tobias", "Oskar"]));
}

#[test]
fn what_code_works_out_is_not_data() {
    assert_eq!(data("Page/main/h1"), []);
    assert_eq!(data("Page/main/table/tr/td"), []);
    let last = data("Page/main/table/tr/td:4");
    assert_eq!((last.len(), last[0].prop.as_deref()), (1, Some("title")));
    assert_eq!(data("Page/main/i"), []);
    // It is sorted in place, so it is not in the order it is written.
    assert_eq!(data("Page/main/u"), []);
    assert_eq!(refused(json!({ "id": "Page/main/h1", "part": 0, "value": "x" })), Reason::FromCode);
    assert_eq!(
        refused(json!({ "id": "Page/main/table/tr/td:2", "part": 0, "copy": 3, "value": "x" })),
        Reason::NotFound
    );
}

#[test]
fn a_name_that_may_be_another_is_left_to_code() {
    // The inner `row` is a parameter of a component, not the item.
    let hidden = "const rows = [{ a: 'x' }];\nexport default () => <div>{rows.map((row) => <Each of={other} draw={(row) => <b>{row.a}</b>} />)}</div>;";
    assert_eq!(of(hidden, "default/div/Each/b"), []);
    let twice = "const a = 'x';\nexport default function P() { const a = f(); return <b>{a}</b>; }";
    assert_eq!(of(twice, "P/b"), []);
    let unknown = "const label = 'L';\nexport default () => <div>{load().map((x) => <b title={label}>{x}</b>)}</div>;";
    let known = of(unknown, "default/div/b");
    assert_eq!((known.len(), known[0].prop.as_deref()), (1, Some("title")));
}

#[test]
fn words_of_one_row_are_changed_where_they_are_written() {
    let id = "Page/main/table/tr/td:2";
    let out = set(PAGE, json!({ "id": id, "part": 0, "copy": 1, "value": "Heron's" }));
    assert_eq!(out, swap("'Grey Heron'", "\"Heron's\""));
    let out =
        set(PAGE, json!({ "id": "Page/main/table/tr/b", "part": 0, "copy": 2, "value": "d" }));
    assert_eq!(out, swap("['c']", "['d']"));
}

#[test]
fn only_what_differs_of_a_list_is_written() {
    let chart = "Page/main/BarChart";
    let now = data(chart)[0].values[0].clone();
    let with = |change: &dyn Fn(&mut Vec<Value>)| {
        let mut rows = now.as_array().unwrap().clone();
        change(&mut rows);
        set(PAGE, json!({ "id": chart, "prop": "data", "value": rows }))
    };
    assert_eq!(with(&|_| {}), PAGE);
    assert_eq!(with(&|r| r[1]["nights"] = json!(12.0)), swap("nights: 1", "nights: 12"));
    assert_eq!(
        with(&|r| drop(r.remove(1))),
        swap("  { name: 'Grey Heron', owner: 'Tobias', nights: 1, tags: ['c'] },\n", "")
    );
    let new = json!({ "name": "Ferry", "owner": "Priya", "nights": 7, "tags": [] });
    let row = "{ name: 'Ferry', owner: 'Priya', nights: 7, tags: [] },\n";
    let last = "  { name: 'North Wind', owner: \"Oskar\", nights: 2, tags: [] },\n";
    assert_eq!(with(&|r| r.push(new.clone())), swap(last, &format!("{last}  {row}")));
    let first = "  { name: 'Saltmarsh'";
    assert_eq!(with(&|r| r.insert(0, new.clone())), swap(first, &format!("  {row}{first}")));
    // The comment at the end of a line stays with its row.
    let out = with(&|r| r.insert(1, new.clone()));
    assert_eq!(out, swap("// the first\n", &format!("// the first\n  {row}")));
    let out = with(&|r| r.iter_mut().for_each(|r| r["more"] = Value::Null));
    assert_eq!(out.matches(", more: null }").count(), 3);
    // One line holds several.
    let short = |rows: Value| {
        let source = "const n = [1, 2, 3];\nexport default () => <Line of={n} />;\n";
        set(source, json!({ "id": "default/Line", "prop": "of", "value": rows }))
    };
    assert!(short(json!([1, 3])).contains("= [1, 3];"));
    assert!(short(json!([2, 3])).contains("= [2, 3];"));
    assert!(short(json!([1])).contains("= [1];"));
    assert!(short(json!([1, 2, 3, 4])).contains("= [1, 2, 3, 4];"));
    assert_eq!(with(&|r| r.truncate(2)), swap(last, ""));
    let one = with(&|r| r.truncate(1));
    assert!(one.contains("tags: ['a', 'b'] }, // the first\n] as const;"), "{one}");
    assert!(with(&|r| r.clear()).contains("const boats = [] as const;"));
}

#[test]
fn a_date_is_a_day() {
    let (picker, calendar) = ("Page/main/DatePicker", "Page/main/Calendar");
    assert_eq!(data(picker)[0].values, [json!({ "$date": "2030-05-14" })]);
    let range = json!({ "from": { "$date": "2030-05-14" }, "to": { "$date": "2030-05-20" } });
    assert_eq!(data(calendar)[0].values[0], range);
    let day = json!({ "$date": "2031-12-01" });
    let out = set(PAGE, json!({ "id": picker, "prop": "defaultValue", "value": day }));
    assert_eq!(out, swap("new Date(2030, 4, 14)}", "new Date(2031, 11, 1)}"));
    let out = set(
        PAGE,
        json!({ "id": calendar, "prop": "selected", "value": { "from": day, "to": range["to"] } }),
    );
    assert_eq!(out, swap("2030, 4, 14, 9", "2031, 11, 1, 9"));
    // One that is not there yet, and one that goes.
    let out = set(PAGE, json!({ "id": calendar, "prop": "defaultMonth", "value": day }));
    assert!(out.contains(" defaultMonth={new Date(2031, 11, 1)} />"), "{out}");
    let out = set(PAGE, json!({ "id": picker, "prop": "defaultValue", "value": null }));
    assert_eq!(out, swap("<DatePicker defaultValue={new Date(2030, 4, 14)} />", "<DatePicker />"));
    for wrong in ["2030-02-30", "soon", "2030-5-1"] {
        let edit = json!({ "id": picker, "prop": "defaultValue", "value": { "$date": wrong } });
        assert_eq!(refused(edit), Reason::Invalid);
    }
}

#[test]
fn data_that_stands_in_the_prop_keeps_its_lines() {
    let source = "import { Chart } from '@kit';\nexport default () => (\n  <Chart\n    data={[\n      { m: 'Jan', n: 1 },\n      { m: 'Feb', n: 2 },\n    ]}\n    x=\"m\"\n  />\n);\n";
    let rows = json!([{ "m": "Jan", "n": 1 }, { "m": "Feb", "n": 3 }, { "m": "Mar", "n": 4 }]);
    let out = set(source, json!({ "id": "default/Chart", "prop": "data", "value": rows }));
    let want = source.replace("n: 2 },\n", "n: 3 },\n      { m: 'Mar', n: 4 },\n");
    assert_eq!(out, want);
    // It is a plain prop already, so it is not listed a second time.
    assert_eq!(outline("a.tsx", source).unwrap()[0].data, []);
}

#[test]
fn every_parameter_of_a_loop_hides_a_name_around() {
    let head = "const cols = ['x', 'y'];\nconst rows = [{ n: 1 }, { n: 2 }];\n";
    let index = format!(
        "{head}export default () => <ul>{{cols.map((c) => rows.map((r, c) => <li title={{r.n}}>{{c}}</li>))}}</ul>;"
    );
    let found = of(&index, "default/ul/li");
    assert_eq!((found.len(), found[0].prop.as_deref()), (1, Some("title")));
    assert_eq!(json!(found[0].values), json!([1, 2, 1, 2]));
    // So does what the body of a loop declares.
    for own in [
        "const c = f();",
        "let c = 1;",
        "function c() {}",
        "if (a) { var c = 1; }",
        "switch (a) { case 1: const c = 2; }",
    ] {
        let source = format!(
            "{head}export default () => <ul>{{cols.map((c) => rows.map((r) => {{ {own} return <li>{{c}}</li>; }}))}}</ul>;"
        );
        assert_eq!(of(&source, "default/ul/li"), [], "{own}");
    }
}

#[test]
fn data_that_code_changes_by_another_name_is_not_offered() {
    let page = |code: &str| {
        format!(
            "const rows = [{{ name: 'a', nights: 1, tags: ['t'], day: new Date(2030, 4, 14) }}, {{ name: 'b', nights: 2, tags: [], day: new Date(2030, 4, 15) }}];\nconst plain = 'p';\n{code}\nexport default () => <ul title={{plain}}>{{rows.map((r) => <li>{{r.nights}}</li>)}}</ul>;"
        )
    };
    for code in [
        "rows.forEach((r) => { r.nights *= 2; });",
        "rows?.forEach(function (one) { one.nights++; });",
        "const s = rows; s.sort();",
        "const s = rows; const t = s; t[0].nights = 4;",
        "let s; s = rows; s.reverse();",
        "for (const r of rows) r.nights = 0;",
        "for (const { tags } of rows) tags.push('x');",
        "const [first] = rows; first.nights = 9;",
        "const { length, ...rest } = rows; rest[0].nights = 9;",
        "const s = [...rows]; s[0].nights = 3;",
        "const held = { rows }; held.rows.pop();",
        "const held = {}; held.all = rows; held.all.pop();",
        "rows.filter((r) => r.nights).map((r) => { delete r.nights; });",
        "rows.find((r) => r.nights === 1)!.nights = 5;",
        "rows.reduce((sum, r) => { r.nights = sum; return sum; }, 0);",
        "function double(list) { list.forEach((r) => { r.nights *= 2; }); }\ndouble(rows);",
        "const double = (r) => { r.nights *= 2; };\nrows.forEach(double);",
        "const List = ({ of }) => { of.sort(); return null; };\nconst a = <List of={rows} />;",
        "const List = (props) => { props.of.sort(); return null; };\nconst a = <List of={rows} />;",
        "Object.assign(rows[0], { nights: 3 });",
        "rows.forEach((r) => r.day.setDate(1));",
        "[rows[0].nights] = [7];",
        "(rows as any)[0].nights = 7;",
    ] {
        let source = page(code);
        assert_eq!(of(&source, "default/ul/li"), [], "{code}");
        assert_eq!(of(&source, "default/ul").len(), 1, "{code}");
    }
    // A copy is another list, and what only reads it changes nothing.
    for code in [
        "const s = [...rows].sort();",
        "const s = [...rows]; s.sort();",
        "const s = rows.slice(); s.pop();",
        "const names = rows.map((r) => r.name); names.sort();",
        "const s = structuredClone(rows); s[0].nights = 3;",
        "let most = 0; rows.forEach((r) => { most = Math.max(most, r.nights); });",
        "const count = {}; for (const r of rows) count[r.name] = r.nights;",
    ] {
        let found = of(&page(code), "default/ul/li");
        assert_eq!(found.len(), 1, "{code}");
        assert_eq!(json!(found[0].values), json!([1, 2]), "{code}");
    }
}

#[test]
fn a_parameter_that_is_given_another_value_is_left_to_code() {
    let head = "const rows = [{ name: 'a', nights: 1 }, { name: 'b', nights: 2 }];\n";
    for change in
        ["name = name.toUpperCase();", "name += '!';", "[name] = ['x'];", "({ name } = f());"]
    {
        let source = format!(
            "{head}export default () => <ul>{{rows.map(({{ name, nights }}) => {{ {change} return <li title={{name}}>{{nights}}</li>; }})}}</ul>;"
        );
        let found = of(&source, "default/ul/li");
        // Its neighbor is still as it is written.
        assert_eq!((found.len(), found[0].part), (1, Some(0)), "{change}");
        assert_eq!(json!(found[0].values), json!([1, 2]), "{change}");
    }
}

#[test]
fn a_constant_of_a_loop_belongs_to_the_item_it_was_made_with() {
    let source = "const groups = [{ title: 'A', items: [{ title: 'a1' }, { title: 'a2' }] }, { title: 'B', items: [{ title: 'b1' }] }];\nexport default () => <div>{groups.map((x) => { const title = x.title; const items = x.items; return items.map((x) => <b title={x.title}>{title}</b>); })}</div>;";
    let found = of(source, "default/div/b");
    let values: Vec<Value> = found.iter().map(|d| json!([d.prop, d.values])).collect();
    assert_eq!(json!(values), json!([["title", ["a1", "a2", "b1"]], [null, ["A", "A", "B"]]]),);
    let out = set(source, json!({ "id": "default/div/b", "part": 0, "copy": 2, "value": "C" }));
    assert_eq!(out, source.replace("'B'", "\"C\""));
}

#[test]
fn a_new_day_keeps_the_time_and_the_zone() {
    let day = json!({ "$date": "2031-12-01" });
    for text in ["2030-05-14T09:30:00Z", "2030-05-14T09:30:00+02:00", "2030-05-14 09:30"] {
        let source = format!("export default () => <Picker day={{new Date('{text}')}} />;");
        assert_eq!(of(&source, "default/Picker")[0].values, [json!({ "$date": "2030-05-14" })]);
        let out = set(&source, json!({ "id": "default/Picker", "prop": "day", "value": day }));
        assert_eq!(out, source.replace("2030-05-14", "2031-12-01"));
    }
    // Midnight far away can be another day here, so it is written as this day.
    for text in ["2030-05-14", "2030-05-14T00:00Z", "2030-05-14T00:00:00.000Z"] {
        let alone = format!("export default () => <Picker day={{new Date('{text}')}} />;");
        let out = set(&alone, json!({ "id": "default/Picker", "prop": "day", "value": day }));
        assert_eq!(out, alone.replace(&format!("'{text}'"), "2031, 11, 1"));
    }
}

/// A list whose sets of sample data the person can switch between.
const SAMPLED: &str = "export const samples = {\n  few: { title: 'Today', rows: [{ who: 'Ines' }] },\n  many: { title: 'This week', rows: [{ who: 'Tobias' }, { who: 'Oskar' }] },\n};\n";

fn sampled(of: &[Datum]) -> Value {
    json!(of.iter().map(|d| json!([d.sample, d.each, d.values])).collect::<Vec<_>>())
}

#[test]
fn words_of_sample_data_are_known_for_each_set() {
    let body = "<main><h1>{sample.title}</h1>{sample.rows.map((row) => <p>{row.who}</p>)}</main>";
    let heads = [
        format!("export default function P({{ sample = samples.few }}) {{ return {body}; }}"),
        format!("function P({{ sample = samples.few, dense }}) {{ return {body}; }}\nexport default P;"),
        format!("const P = ({{ sample }}) => {body};\nexport default P;"),
        format!("export default (props) => {body};").replace("{sample.", "{props.sample."),
        "export default function P({ sample: { title, rows } = samples.few }) { return <main><h1>{title}</h1>{rows.map(({ who }) => <p>{who}</p>)}</main>; }".into(),
        "export default function P({ sample = samples.few }) { const { title, rows } = sample; return <main><h1>{title}</h1>{rows.map((row) => { const { who } = row; return <p>{who}</p>; })}</main>; }".into(),
    ];
    for head in heads {
        let source = format!("{SAMPLED}{head}");
        let root = if head.contains("default (props)") { "default" } else { "P" };
        assert_eq!(
            sampled(&of(&source, &format!("{root}/main/h1"))),
            json!([["few", false, ["Today"]], ["many", false, ["This week"]]]),
            "{head}"
        );
        let row = format!("{root}/main/p");
        assert_eq!(
            sampled(&of(&source, &row)),
            json!([["few", true, ["Ines"]], ["many", true, ["Tobias", "Oskar"]]]),
            "{head}"
        );
        let edit = json!({ "id": row, "part": 0, "copy": 1, "sample": "many", "value": "Mara" });
        assert_eq!(set(&source, edit), source.replace("'Oskar'", "\"Mara\""));
    }
}

#[test]
fn sample_data_is_only_changed_in_the_set_that_is_named() {
    let source = format!(
        "{SAMPLED}const last = 'Bye';\nexport default ({{ sample }}) => <p>{{sample.title}}{{last}}</p>;"
    );
    let all = of(&source, "default/p");
    // What no set changes is told once.
    assert_eq!(
        sampled(&all),
        json!([[null, false, ["Bye"]], ["few", false, ["Today"]], ["many", false, ["This week"]]])
    );
    let edit = json!({ "op": "setData", "id": "default/p", "part": 0, "value": "x" });
    let edits = [serde_json::from_value(edit).unwrap()];
    let Err(EditError::Refused(refusal)) = apply_edits("a.tsx", &source, &edits) else {
        panic!("expected a refusal")
    };
    assert_eq!(refusal.reason, Reason::FromCode);
    let last = json!({ "id": "default/p", "part": 1, "sample": "many", "value": "Ciao" });
    assert_eq!(set(&source, last), source.replace("'Bye'", "\"Ciao\""));
}

#[test]
fn copies_with_and_without_sample_data_are_known_together() {
    let list = "[{ label: sample.title }, { label: 'Archive' }]";
    let source = format!(
        "{SAMPLED}export default ({{ sample }}) => <nav>{{{list}.map((tab) => <p>{{tab.label}}</p>)}}</nav>;"
    );
    assert_eq!(
        sampled(&of(&source, "default/nav/p")),
        json!([["few", true, ["Today", "Archive"]], ["many", true, ["This week", "Archive"]]])
    );
    let edit = |copy: usize, value: &str| {
        let id = "default/nav/p";
        json!({ "id": id, "part": 0, "copy": copy, "sample": "many", "value": value })
    };
    assert_eq!(set(&source, edit(0, "All")), source.replace("'This week'", "\"All\""));
    assert_eq!(set(&source, edit(1, "Old")), source.replace("'Archive'", "\"Old\""));
}
