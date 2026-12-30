//! What a loop draws once for each item of a list: one more, one less, and a new field for all.

use canvas_tsx::{Edit, EditError, Items, Reason, apply_edits, outline};
use serde_json::{Value, json};

const PAGE: &str = r##"const boats = [
  { id: 'b-1', name: 'Saltmarsh', nights: 3 }, // the first
  { id: 'b-2', name: 'Grey Heron', nights: 1 },
  { id: 'b-7', name: 'North Wind', nights: 2 },
];
const days = ['Mon', 'Tue'];

export default function Page() {
  return (
    <main>
      <table>
        {boats.map((boat) => (
          <tr key={boat.id}>
            <td>{boat.name}</td>
          </tr>
        ))}
      </table>
      {boats.map(({ name }) => {
        const first = name[0];
        return <p key={name}>{first}</p>;
      })}
      {days.map((day) => <i key={day}>{day}</i>)}
      {boats.map((boat) => boat.nights > 1 && <b>{boat.name}</b>)}
      {boats.filter((b) => b.nights > 1).map((boat) => <u>{boat.name}</u>)}
      <h1>Boats</h1>
    </main>
  );
}
"##;

fn items(source: &str, id: &str) -> Vec<Items> {
    let all = outline("a.tsx", source).unwrap();
    all.into_iter().find(|e| e.id == id).unwrap_or_else(|| panic!("no {id}")).items
}

fn change(source: &str, edit: Value) -> Result<String, Reason> {
    match apply_edits("a.tsx", source, &[serde_json::from_value::<Edit>(edit).unwrap()]) {
        Ok(edited) => Ok(edited.source),
        Err(EditError::Refused(refusal)) => Err(refusal.reason),
        Err(e) => panic!("{e}"),
    }
}

fn more(source: &str, id: &str, copy: usize) -> Result<String, Reason> {
    change(source, json!({ "op": "copyItems", "of": [{ "id": id, "copy": copy }] }))
}

fn less(source: &str, id: &str, copy: usize) -> Result<String, Reason> {
    change(source, json!({ "op": "removeItems", "of": [{ "id": id, "copy": copy }] }))
}

const ROW: &str = "Page/main/table/tr";

#[test]
fn a_loop_over_a_list_in_the_file_says_how_many_it_draws() {
    let three = vec![Items { sample: None, count: 3 }];
    assert_eq!(items(PAGE, ROW), three);
    assert_eq!(items(PAGE, "Page/main/p"), three);
    assert_eq!(items(PAGE, "Page/main/i")[0].count, 2);
    // Only what is drawn for every item, and only the outermost of it.
    for other in ["table/tr/td", "b", "u", "h1", "table"] {
        assert_eq!(items(PAGE, &format!("Page/main/{other}")), [], "{other}");
    }
}

#[test]
fn a_copy_of_an_item_goes_after_it_with_a_key_of_its_own() {
    let after = more(PAGE, ROW, 1).unwrap();
    let line = "  { id: 'b-2', name: 'Grey Heron', nights: 1 },\n";
    let copy = line.replace("b-2", "b-3");
    assert_eq!(after, PAGE.replace(line, &format!("{line}{copy}")));
    assert_eq!(items(&after, ROW)[0].count, 4);
    // The note stays with the one it is about.
    let after = more(PAGE, ROW, 0).unwrap();
    assert!(after.contains("nights: 3 }, // the first\n  { id: 'b-3', name: 'Saltmarsh'"));
    // Words that people read are the same.
    assert!(more(PAGE, "Page/main/i", 1).unwrap().contains("['Mon', 'Tue', 'Tue']"));
}

#[test]
fn an_item_is_taken_out_of_its_list() {
    let line = "  { id: 'b-2', name: 'Grey Heron', nights: 1 },\n";
    assert_eq!(less(PAGE, ROW, 1).unwrap(), PAGE.replace(line, ""));
    let one = less(PAGE, "Page/main/i", 1).unwrap();
    assert!(one.contains("const days = ['Mon'];"));
    let none = less(&one, "Page/main/i", 0).unwrap();
    assert!(none.contains("const days = [];"));
    assert_eq!(less(&none, "Page/main/i", 0), Err(Reason::NotFound));
}

#[test]
fn what_code_decides_stays() {
    for (id, reason) in [
        (ROW, Reason::NotFound),
        ("Page/main/u", Reason::Placement),
        ("Page/main/b", Reason::Placement),
        ("Page/main/h1", Reason::Invalid),
    ] {
        assert_eq!(more(PAGE, id, 3), Err(reason), "{id}");
        assert_eq!(less(PAGE, id, 3), Err(reason), "{id}");
    }
}

fn field(source: &str, row: &str, index: usize) -> Result<String, Reason> {
    let id = format!("{row}/td");
    change(
        source,
        json!({ "op": "insertLike", "id": id, "index": index, "text": "–", "field": true }),
    )
}

#[test]
fn a_new_field_is_in_every_item() {
    let after = field(PAGE, ROW, 1).unwrap();
    assert!(after.contains("<td>{boat.name}</td>\n            <td>{boat.column}</td>\n"));
    assert_eq!(after.matches("column: \"–\" }").count(), 3);
    let all = outline("a.tsx", &after).unwrap();
    let cell = all.into_iter().filter(|e| e.name == "td").nth(1);
    let data = &cell.expect("the new cell").data;
    assert_eq!(data[0].values, [json!("–"), json!("–"), json!("–")]);
    // The next one has another name.
    let again = field(&after, ROW, 0).unwrap();
    assert!(again.contains("column: \"–\", column2: \"–\" }"));
    // A list of words has no fields.
    let words = PAGE.replace("<i key={day}>{day}</i>", "<i key={day}><td>{day}</td></i>");
    assert_eq!(field(&words, "Page/main/i", 0), Err(Reason::FromCode));
    let title = json!({ "op": "insertLike", "id": "Page/main/h1", "index": 0, "field": true });
    assert_eq!(change(PAGE, title), Err(Reason::FromCode));
}

#[test]
fn a_new_field_is_taken_out_of_an_item_as_the_others_are() {
    let taken = PAGE.replace("(boat) => (", "({ id, name }) => (");
    let taken = taken.replace("{boat.id}", "{id}").replace("<td>{boat.name}", "<td>{name}");
    let after = field(&taken, ROW, 1).unwrap();
    assert!(after.contains("({ column, id, name }) => ("));
    assert!(after.contains("<td>{column}</td>"));
}

#[test]
fn a_list_of_the_sample_data_is_changed_in_the_set_that_is_shown() {
    let source = r##"export const samples = {
  few: { rows: [{ name: 'Ash' }] },
  many: { rows: [{ name: 'Ash' }, { name: 'Elm' }] },
};
export default function Page({ sample }) {
  return <ul>{sample.rows.map((row) => <li key={row.name}><b>{row.name}</b></li>)}</ul>;
}
"##;
    let item = "Page/ul/li";
    let count = |source: &str| items(source, item).iter().map(|i| i.count).collect::<Vec<_>>();
    assert_eq!(count(source), [1, 2]);
    let of = |op: &str| json!({ "op": op, "of": [{ "id": item }], "sample": "many" });
    assert_eq!(count(&change(source, of("copyItems")).unwrap()), [1, 3]);
    assert_eq!(count(&change(source, of("removeItems")).unwrap()), [1, 1]);
    let edit = json!({ "op": "insertLike", "id": "Page/ul/li/b", "index": 0, "field": true });
    assert_eq!(change(source, edit).unwrap().matches("column: \"\"").count(), 3);
}

#[test]
fn several_items_change_at_once_and_each_one_time() {
    // The two loops go through the same list.
    let of = json!([{ "id": ROW, "copy": 0 }, { "id": "Page/main/p", "copy": 0 }, { "id": ROW, "copy": 1 }]);
    let after = change(PAGE, json!({ "op": "copyItems", "of": of })).unwrap();
    assert_eq!(items(&after, ROW)[0].count, 5);
    let after = change(PAGE, json!({ "op": "removeItems", "of": of })).unwrap();
    assert_eq!(items(&after, ROW)[0].count, 1);
    assert!(after.contains("North Wind") && !after.contains("Heron"));
    let days = json!([{ "id": "Page/main/i", "copy": 0 }, { "id": "Page/main/i", "copy": 1 }]);
    let after = change(PAGE, json!({ "op": "removeItems", "of": days })).unwrap();
    assert!(after.contains("const days = [];"));
}

#[test]
fn an_item_that_was_cut_comes_back_after_another() {
    let cut = less(PAGE, ROW, 0).unwrap();
    let paste = |into: &str| {
        let edit = json!({ "op": "copyItems", "of": [{ "id": ROW, "copy": 1 }], "source": PAGE,
            "from": [{ "id": ROW, "copy": 0 }] });
        change(into, edit).unwrap()
    };
    let end = "{ id: 'b-7', name: 'North Wind', nights: 2 },\n  { id: 'b-1', name: 'Saltmarsh', nights: 3 },\n];";
    assert!(paste(&cut).contains(end));
    // Beside the one it was copied from it gets another key.
    assert!(paste(PAGE).contains("{ id: 'b-3', name: 'Saltmarsh', nights: 3 },\n  { id: 'b-7'"));
}

#[test]
fn a_column_is_copied_with_words_of_its_own() {
    let cell = format!("{ROW}/td");
    let after = change(PAGE, json!({ "op": "copyField", "id": cell })).unwrap();
    assert!(after.contains("<td>{boat.name}</td>\n            <td>{boat.column}</td>\n"));
    assert!(after.contains("name: 'Grey Heron', nights: 1, column: 'Grey Heron' }"));
    for other in ["Page/main/p", "Page/main/u", "Page/main/h1"] {
        assert_eq!(change(PAGE, json!({ "op": "copyField", "id": other })), Err(Reason::FromCode));
    }
}

#[test]
fn what_was_cut_goes_back_into_a_list_that_is_empty_since() {
    let of: Vec<Value> = (0..3).map(|copy| json!({ "id": ROW, "copy": copy })).collect();
    let none = change(PAGE, json!({ "op": "removeItems", "of": of })).unwrap();
    assert!(none.contains("const boats = [];"), "{none}");
    assert_eq!(items(&none, ROW)[0].count, 0);
    let back = json!({
        "op": "copyItems", "of": [{ "id": ROW, "copy": 0 }], "source": PAGE, "from": of[1..],
    });
    let after = change(&none, back).unwrap();
    let list = "const boats = [\n  { id: 'b-2', name: 'Grey Heron', nights: 1 },\n  { id: 'b-7',";
    assert!(after.contains(list), "{after}");
    assert_eq!(items(&after, ROW)[0].count, 2);
}

#[test]
fn a_comment_in_an_empty_list_stays() {
    let none = PAGE.replace(
        PAGE.split_once("const boats = [").unwrap().1.split_once("];").unwrap().0,
        "\n  // Ask first\n",
    );
    let back = json!({
        "op": "copyItems", "of": [{ "id": ROW, "copy": 0 }], "source": PAGE,
        "from": [{ "id": ROW, "copy": 1 }],
    });
    let after = change(&none, back).unwrap();
    let list =
        "const boats = [\n  // Ask first\n  { id: 'b-2', name: 'Grey Heron', nights: 1 },\n];";
    assert!(after.contains(list), "{after}");
}

#[test]
fn what_was_cut_goes_back_into_its_own_list_when_several_are_empty() {
    let source = "const groups = [\n  { name: 'A', tasks: [{ text: 'One' }] },\n  { name: 'B', tasks: [] },\n];\n\
        export default function Page() {\n  return (\n    <main>\n      {groups.map((g) => (\n        \
        <ul key={g.name}>\n          {g.tasks.map((t) => (\n            <li key={t.text}>{t.text}</li>\n          \
        ))}\n        </ul>\n      ))}\n    </main>\n  );\n}\n";
    let li = outline("a.tsx", source).unwrap().last().unwrap().id.clone();
    let one = json!([{ "id": li, "copy": 0 }]);
    let none = change(source, json!({ "op": "removeItems", "of": one })).unwrap();
    assert!(none.contains("{ name: 'A', tasks: [] }"), "{none}");
    let back = json!({ "op": "copyItems", "of": one, "source": source, "from": one });
    assert_eq!(change(&none, back.clone()).unwrap().replace(' ', ""), source.replace(' ', ""));
    // Another group meanwhile, and nobody knows which one it was.
    let more = none.replace("const groups = [", "const groups = [\n  { name: 'C', tasks: [] },");
    assert_eq!(change(&more, back), Err(Reason::Invalid));
}

#[test]
fn a_new_cell_or_row_looks_like_the_one_beside_it() {
    let source = r##"export default function Page() {
  return (
    <table>
      <tr key="a" style={{ height: 48 }}>
        <td id="x" align="right" colSpan={2}><b>9</b></td>
        <td className="end" />
      </tr>
    </table>
  );
}
"##;
    let row = "Page/table/tr";
    let id = outline("a.tsx", source).unwrap()[2].id.clone();
    let after = change(source, json!({ "op": "insertLike", "id": id, "index": 1 })).unwrap();
    assert!(after.contains("</td>\n        <td align=\"right\"></td>\n"), "{after}");
    let edit = json!({ "op": "insertLike", "id": row, "index": 1, "cells": true });
    let after = change(source, edit).unwrap();
    let made = "      <tr style={{ height: 48 }}>\n        <td align=\"right\" colSpan={2}></td>\n        \
                <td className=\"end\"></td>\n      </tr>\n";
    assert!(after.contains(made), "{after}");
}
