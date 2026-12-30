use std::collections::BTreeMap;

use canvas_tsx::{
    Edit, EditError, Edited, Element, Reason, Refusal, Setting, apply_edits, outline,
};
use serde_json::{Value, json};

const INBOX: &str = include_str!("fixtures/inbox.tsx");
const POSTER: &str = include_str!("fixtures/poster.tsx");

fn edits(list: Value) -> Vec<Edit> {
    serde_json::from_value(list).unwrap()
}

fn apply(source: &str, list: Value) -> Edited {
    apply_edits("a.tsx", source, &edits(list)).unwrap_or_else(|e| panic!("{e}"))
}

fn refuse(source: &str, list: Value) -> Refusal {
    match apply_edits("a.tsx", source, &edits(list)) {
        Err(EditError::Refused(refusal)) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Wrap JSX in a component, apply one edit, and give the JSX back.
fn on(jsx: &str, edit: Value) -> String {
    let (before, after) = ("export default () => (\n  ", "\n);\n");
    let out = apply(&format!("{before}{jsx}{after}"), json!([edit])).source;
    out.strip_prefix(before).unwrap().strip_suffix(after).unwrap().to_string()
}

fn reason(jsx: &str, edit: Value) -> Reason {
    refuse(&format!("export default (p) => (\n  {jsx}\n);\n"), json!([edit])).reason
}

/// The lines two texts do not share, as (removed, added).
fn diff(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let start = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(a, b)| a == b);
    let end = end.count();
    let lines = |l: &[&str]| l[start..l.len() - end].iter().map(|s| s.to_string()).collect();
    (lines(&a), lines(&b))
}

#[test]
fn text_is_retyped_and_nothing_else_changes() {
    let out = apply(
        INBOX,
        json!([{ "op": "setText", "id": "Inbox/main/header/Stack/Button", "text": "Approve 3" }]),
    );
    let (removed, added) = diff(INBOX, &out.source);
    assert_eq!(removed, ["            Approve all"]);
    assert_eq!(added, ["            Approve 3"]);
}

#[test]
fn text_that_jsx_would_change_is_written_as_a_string() {
    let set =
        |text: &str| on("<p>Old</p>", json!({ "op": "setText", "id": "default/p", "text": text }));
    assert_eq!(set("a & b"), "<p>a & b</p>");
    assert_eq!(set(" spaced "), "<p> spaced </p>");
    assert_eq!(set("it's \"it\""), "<p>it's \"it\"</p>");
    assert_eq!(set("{a} <b>"), r#"<p>{"{a} <b>"}</p>"#);
    assert_eq!(set("&amp;"), r#"<p>{"&amp;"}</p>"#);
    assert_eq!(set("two\nlines"), r#"<p>{"two\nlines"}</p>"#);
    assert_eq!(set(" "), r#"<p>{" "}</p>"#);
    assert_eq!(set("\u{a0}é😀"), "<p>\u{a0}é😀</p>");
    assert_eq!(set(""), "<p></p>");
}

#[test]
fn text_goes_into_an_empty_element() {
    let set = |jsx: &str| on(jsx, json!({ "op": "setText", "id": "default/p", "text": "Hi" }));
    assert_eq!(set("<p></p>"), "<p>Hi</p>");
    assert_eq!(set("<p className=\"a\" />"), "<p className=\"a\">Hi</p>");
    assert_eq!(set("<p/>"), "<p>Hi</p>");
    assert_eq!(set("<p>{'Old'}</p>"), "<p>{\"Hi\"}</p>");
}

#[test]
fn one_piece_of_mixed_text_can_change() {
    let id = "Inbox/main/header/p";
    let out = apply(
        INBOX,
        json!([{ "op": "setText", "id": id, "run": 0, "text": "All that waits for " }]),
    );
    let (_, added) = diff(INBOX, &out.source);
    assert_eq!(added, ["          All that waits for <b>you</b>, newest first."]);
    let no = refuse(INBOX, json!([{ "op": "setText", "id": id, "text": "x" }]));
    assert_eq!((no.reason, no.suggest), (Reason::Invalid, false));
    let no = refuse(INBOX, json!([{ "op": "setText", "id": id, "run": 2, "text": "x" }]));
    assert_eq!(no.reason, Reason::Invalid);
}

#[test]
fn some_of_the_words_get_a_style_of_their_own() {
    let bold = |words: [&str; 3]| json!({ "op": "styleText", "id": "default/p", "words": words, "style": { "fontWeight": 700 } });
    assert_eq!(
        on("<p>One two three</p>", bold(["One ", "two", " three"])),
        "<p>One <span style={{ fontWeight: 700 }}>two</span> three</p>"
    );
    assert_eq!(
        on("<p>\n    One two\n  </p>", bold(["One ", "two", ""])),
        "<p>\n    One <span style={{ fontWeight: 700 }}>two</span>\n  </p>"
    );
    assert_eq!(
        on("<p>{'One {two}'}</p>", bold(["", "One", " {two}"])),
        "<p><span style={{ fontWeight: 700 }}>One</span>{\" {two}\"}</p>"
    );
    // One of several texts, whose own spaces stay outside.
    let mut edit = bold(["one", " two", ""]);
    edit["run"] = json!(1);
    assert_eq!(
        on("<p>Zero <b>half</b> one two <b>three</b></p>", edit),
        "<p>Zero <b>half</b> one<span style={{ fontWeight: 700 }}> two</span>{\" \"}<b>three</b></p>"
    );
    // The new element is told, and those after it keep their names.
    let source = "export default () => (\n  <div><p>One two</p><i>Three</i></div>\n);\n";
    let edit = json!([{ "op": "styleText", "id": "default/div/p", "words": ["", "One", " two"], "style": { "fontStyle": "italic" } }]);
    let made = apply(source, edit);
    assert_eq!(made.created, [Some("default/div/p/span".to_string())]);
    assert_eq!(made.ids["default/div/i"], "default/div/i");
    assert_eq!(reason("<p>One two</p>", bold(["One", "three", ""])), Reason::Invalid);
    assert_eq!(reason("<p>{p.name}</p>", bold(["", "One", ""])), Reason::FromCode);
}

#[test]
fn a_line_of_words_is_written_anew_with_the_elements_in_it() {
    let words = |words: Value| json!({ "op": "setWords", "id": "default/p", "words": words });
    let bold = json!({ "id": "default/p/b" });
    let new = json!({ "style": { "fontWeight": 700 } });
    // What is typed goes where it was typed, and the rest stays as it was written.
    let source = "<p>\n    One <b title=\"x\">two</b>, three\n  </p>";
    assert_eq!(
        on(
            source,
            words(
                json!([{ "text": "One " }, { "text": "two and a half", "in": [bold] }, { "text": " four" }])
            )
        ),
        "<p>\n    One <b title=\"x\">two and a half</b> four\n  </p>"
    );
    // Plain words get a bold one, and an element with nothing in it gets words.
    assert_eq!(
        on("<p>One two</p>", words(json!([{ "text": "One " }, { "text": "two", "in": [new] }]))),
        "<p>One <span style={{ fontWeight: 700 }}>two</span></p>"
    );
    assert_eq!(
        on("<p />", words(json!([{ "text": "One", "in": [new] }, { "text": " two" }]))),
        "<p><span style={{ fontWeight: 700 }}>One</span> two</p>"
    );
    // One that is parted becomes two, with one id between them.
    assert_eq!(
        on(
            "<p>Go <b data-dc-id=\"b\" title=\"x\">right now</b></p>",
            words(json!([
                { "text": "Go " }, { "text": "right", "in": [{ "id": "b" }] },
                { "text": " or " }, { "text": "now", "in": [{ "id": "b" }] },
            ]))
        ),
        "<p>Go <b data-dc-id=\"b\" title=\"x\">right</b> or <b title=\"x\">now</b></p>"
    );
    // Another tag, another style, and elements in elements.
    assert_eq!(
        on(
            "<p>Go <b style={{ color: \"red\", opacity: 1 }}>now</b></p>",
            words(json!([
                { "text": "Go " },
                { "text": "n", "in": [{ "id": "default/p/b", "name": "span", "style": { "color": null, "top": 1 } }] },
                { "text": "o", "in": [{ "name": "a", "props": { "href": "/x" } }, new] },
                { "text": "w", "in": [{ "name": "a", "props": { "href": "/x" } }] },
            ]))
        ),
        "<p>Go <span style={{ opacity: 1, top: 1 }}>n</span><a href=\"/x\"><span style={{ fontWeight: 700 }}>o</span>w</a></p>"
    );
    // Taking the elements away leaves the words, and spaces at an edge hold.
    assert_eq!(
        on("<p>\n    One <b>two</b>\n  </p>", words(json!([{ "text": "One two " }]))),
        "<p>\n    {\"One two \"}\n  </p>"
    );
    // Some of its parts, beside an icon and in another line.
    let mut edit = words(json!([{ "text": "c", "in": [new] }]));
    edit["line"] = json!(1);
    edit["skip"] = json!([1, 0]);
    assert_eq!(
        on("<p>a <b>x</b><Icon /><i>y</i> b</p>", edit.clone()),
        "<p>a <b>x</b><Icon /><i>y</i><span style={{ fontWeight: 700 }}>c</span></p>"
    );
    assert_eq!(reason("<p>a</p>", edit.clone()), Reason::NotFound);
    edit["words"][0]["in"][0] = bold;
    assert_eq!(reason("<p>a <b>x</b><Icon /><i>y</i> b</p>", edit), Reason::Invalid);
    assert_eq!(reason("<p>{p.name}</p>", words(json!([{ "text": "a" }]))), Reason::NotFound);
}

#[test]
fn a_component_for_links_stands_among_words() {
    let source =
        "import { Text } from '@kit';\n\nexport default () => <Text>See the plan.</Text>;\n";
    let link = json!({ "name": "Link", "props": { "href": "https://fair.example" } });
    let words = json!([{ "text": "See " }, { "text": "the plan", "in": [link] }, { "text": "." }]);
    let edit = json!({ "op": "setWords", "id": "default/Text", "words": words });
    let import = json!({ "op": "import", "from": "@kit", "name": "Link", "local": "Link" });
    let made = apply(source, json!([import, edit])).source;
    assert_eq!(
        made,
        "import { Text, Link } from '@kit';\n\nexport default () => <Text>See <Link href=\"https://fair.example\">the plan</Link>.</Text>;\n"
    );
    // It is one text still, and typing in it leaves the link as it is.
    let all = canvas_tsx::outline("a.tsx", &made).unwrap();
    assert_eq!(all[0].lines.len(), 1);
    let edit = json!([{ "op": "setWords", "id": all[0].id, "words": [
        { "text": "See " }, { "text": "our plan", "in": [{ "id": all[1].id }] }, { "text": " now." },
    ] }]);
    assert!(
        apply(&made, edit)
            .source
            .contains(">See <Link href=\"https://fair.example\">our plan</Link> now.</")
    );
}

#[test]
fn elements_around_words_are_followed() {
    let source = "export default () => (\n  <div><p>a <b>b</b> c <b>d</b></p><i>e</i></div>\n);\n";
    let edit = json!([{ "op": "setWords", "id": "default/div/p", "words": [
        { "text": "a", "in": [{ "name": "b" }] }, { "text": " " }, { "text": "d", "in": [{ "id": "default/div/p/b:2" }] },
    ] }]);
    let made = apply(source, edit);
    assert_eq!(made.ids["default/div/p/b:2"], "default/div/p/b:2");
    assert!(!made.ids.contains_key("default/div/p/b"));
    assert_eq!(made.ids["default/div/i"], "default/div/i");
}

#[test]
fn lines_of_words_are_told() {
    let lines = |jsx: &str| {
        let source = format!("export default (p) => (\n  {jsx}\n);\n");
        serde_json::to_value(&canvas_tsx::outline("a.tsx", &source).unwrap()[0].lines).unwrap()
    };
    assert_eq!(lines("<p>One</p>"), json!([]));
    assert_eq!(lines("<p>One<Icon />two</p>"), json!([]));
    assert_eq!(
        lines("<p>One <b>two <i>three</i></b><Icon />{'four'}<br />five{p.six}<b>{p.x}</b></p>"),
        json!([
            ["One ", { "id": "default/p/b", "words": ["two ", { "id": "default/p/b/i", "words": ["three"] }] }],
            ["four"],
            ["five"],
        ])
    );
}

#[test]
fn text_from_code_is_refused_as_a_suggestion() {
    let no = refuse(INBOX, json!([{ "op": "setText", "id": "Row/Card/h3", "text": "x" }]));
    assert_eq!(
        (no.reason, no.suggest, no.id.as_deref()),
        (Reason::FromCode, true, Some("Row/Card/h3"))
    );
    let edit = json!({ "op": "setText", "id": "default/img", "text": "x" });
    assert_eq!(reason("<img />", edit), Reason::Invalid);
    let edit = json!({ "op": "setText", "id": "default/p", "text": "x" });
    assert_eq!(reason("<p children={p.a} />", edit), Reason::FromCode);
}

#[test]
fn props_are_set_added_and_taken_away() {
    let set = |jsx: &str, name: &str, value: Value| {
        on(jsx, json!({ "op": "setProp", "id": "default/B", "name": name, "value": value }))
    };
    assert_eq!(set("<B a=\"1\" b />", "a", json!("2")), "<B a=\"2\" b />");
    assert_eq!(set("<B a={1} />", "a", json!(2.0)), "<B a={2} />");
    assert_eq!(set("<B a />", "a", json!(false)), "<B a={false} />");
    assert_eq!(set("<B />", "a", json!(true)), "<B a />");
    assert_eq!(set("<B<string>>x</B>", "a", json!("b")), "<B<string> a=\"b\">x</B>");
    assert_eq!(set("<B a=\"1\" b />", "a", json!(null)), "<B b />");
    assert_eq!(set("<B b />", "a", json!(null)), "<B b />");
    assert_eq!(set("<B />", "a", json!("say \"x\" & \\")), "<B a={\"say \\\"x\\\" & \\\\\"} />");
    assert_eq!(set("<B />", "a", json!([1, { "b-c": null }])), "<B a={[1, { \"b-c\": null }]} />");
    assert_eq!(set("<B {...p} />", "a", json!("1")), "<B {...p} a=\"1\" />");
    assert_eq!(set("<B aria-label=\"x\" />", "aria-label", json!("y")), "<B aria-label=\"y\" />");
    assert_eq!(set("<B\n    a=\"1\"\n  />", "b", json!(2)), "<B\n    a=\"1\"\n    b={2}\n  />");
}

#[test]
fn props_worked_out_by_code_are_refused() {
    let set = |name: &str, value: Value| json!({ "op": "setProp", "id": "default/B", "name": name, "value": value });
    assert_eq!(reason("<B a={p.a} />", set("a", json!(1))), Reason::FromCode);
    assert_eq!(reason("<B a={p.a} />", set("a", json!(null))), Reason::FromCode);
    assert_eq!(reason("<B a=\"1\" {...p} />", set("a", json!("2"))), Reason::Spread);
    assert_eq!(reason("<B />", set("onClick", json!("alert(1)"))), Reason::FromCode);
    assert_eq!(reason("<B />", set("dangerouslySetInnerHTML", json!({}))), Reason::FromCode);
    assert_eq!(reason("<B />", set("style", json!({}))), Reason::Invalid);
    assert_eq!(reason("<B />", set("a b", json!(1))), Reason::Invalid);
    assert_eq!(reason("<B />", set("a=\"\" onClick", json!(1))), Reason::Invalid);
}

#[test]
fn styles_merge_into_the_object() {
    let set = |jsx: &str, style: Value| {
        on(jsx, json!({ "op": "setStyle", "id": "default/p", "style": style }))
    };
    assert_eq!(set("<p />", json!({ "left": 12 })), "<p style={{ left: 12 }} />");
    assert_eq!(
        set(
            "<p style={{ left: 1, top: 2 }} />",
            json!({ "left": 12, "color": "var(--x)", "top": null })
        ),
        "<p style={{ left: 12, color: \"var(--x)\" }} />"
    );
    assert_eq!(set("<p style={{ left: 1 }} a />", json!({ "left": null })), "<p a />");
    assert_eq!(set("<p style={{}} />", json!({ "left": -1.5 })), "<p style={{ left: -1.5 }} />");
    assert_eq!(
        set("<p style={{ ...p, left: 1 }} />", json!({ "left": 2, "top": 3 })),
        "<p style={{ ...p, left: 2, top: 3 }} />"
    );
    assert_eq!(
        set("<p style={{ left: 1 } as X} />", json!({ "--gap": "4px" })),
        "<p style={{ left: 1, \"--gap\": \"4px\" } as X} />"
    );
    assert_eq!(set("<p />", json!({ "left": null })), "<p />");
}

#[test]
fn styles_keep_the_files_own_layout_and_quotes() {
    let out = apply(
        POSTER,
        json!([{ "op": "setStyle", "id": "default/div", "style": { "width": 1200, "color": "red" } }]),
    );
    let (removed, added) = diff(POSTER, &out.source);
    assert_eq!(removed[0], "\t\t\twidth: 1080, // the social tile size");
    assert_eq!(added[0], "\t\t\twidth: 1200, // the social tile size");
    assert_eq!(added.last().unwrap(), "\t\t\tcolor: \"red\",");
    let out = apply(
        INBOX,
        json!([{ "op": "setStyle", "id": "Inbox/main", "style": { "display": "flex" } }]),
    );
    assert!(out.source.contains("display: 'flex', gap"));
}

#[test]
fn styles_the_object_does_not_decide_are_refused() {
    let set = |style: Value| json!({ "op": "setStyle", "id": "default/p", "style": style });
    assert_eq!(reason("<p style={p.s} />", set(json!({ "left": 1 }))), Reason::FromCode);
    assert_eq!(reason("<p style={{ left: p.x }} />", set(json!({ "left": 1 }))), Reason::FromCode);
    assert_eq!(
        reason("<p style={{ left: 1, ...p }} />", set(json!({ "left": 2 }))),
        Reason::Spread
    );
    assert_eq!(
        reason("<p style={{ left: 1 }} {...p} />", set(json!({ "left": 2 }))),
        Reason::Spread
    );
    assert_eq!(reason("<p {...p} />", set(json!({ "left": 2 }))), Reason::Spread);
    assert_eq!(reason("<p />", set(json!({ "padding-top": 2 }))), Reason::Invalid);
    assert_eq!(reason("<p />", set(json!({ "left": [1] }))), Reason::Invalid);
}

const ROW: &str = "export default (p) => (
  <Row>
    {/* first */}
    <A
      x={`
    kept`}
    />
    <B>two</B>
    {p.more && <C />}
    <D />
    <Box />
  </Row>
);
";

#[test]
fn a_move_takes_whole_lines_and_ids_follow() {
    let out = apply(ROW, json!([{ "op": "move", "id": "default/Row/A", "index": 1 }]));
    assert_eq!(
        out.source,
        ROW.replace(
            "    <A\n      x={`\n    kept`}\n    />\n    <B>two</B>\n",
            "    <B>two</B>\n    <A\n      x={`\n    kept`}\n    />\n"
        )
    );
    let same = "export default () => <R><a>1</a><a>2</a><a>3</a></R>;";
    let out = apply(same, json!([{ "op": "move", "id": "default/R/a:3", "index": 0 }]));
    assert_eq!(out.source, "export default () => <R><a>3</a><a>1</a><a>2</a></R>;");
    let ids = BTreeMap::from([
        ("default/R", "default/R"),
        ("default/R/a", "default/R/a:2"),
        ("default/R/a:2", "default/R/a:3"),
        ("default/R/a:3", "default/R/a"),
    ]);
    assert!(out.ids.iter().map(|(a, b)| (&**a, &**b)).eq(ids));
}

#[test]
fn the_last_place_is_also_after_what_code_draws() {
    let jsx = "<g>\n    <a />\n    <b />\n    {p.days.map((day) => (\n      <i key={day} />\n    ))}\n  </g>";
    let last = "<g>\n    <a />\n    {p.days.map((day) => (\n      <i key={day} />\n    ))}\n    <b />\n  </g>";
    let to = |id: &str, index: usize| json!({ "op": "move", "id": id, "index": index });
    assert_eq!(on(jsx, to("default/g/b", 1)), last);
    // There it is the last already, and the one before it goes no further.
    assert_eq!(on(last, to("default/g/b", 1)), last);
    assert_eq!(on(last, to("default/g/b", 0)).find("<b />"), Some(8));
    let new = json!({ "op": "insert", "parent": "default/g", "index": 2, "jsx": "<u />" });
    assert!(on(jsx, new).ends_with("))}\n    <u />\n  </g>"));
}

#[test]
fn a_move_into_another_element_takes_its_indentation_but_not_a_values() {
    let out = apply(
        ROW,
        json!([{ "op": "move", "id": "default/Row/A", "parent": "default/Row/Box", "index": 0 }]),
    );
    assert!(
        out.source.contains(
            "    <Box>\n      <A\n        x={`\n    kept`}\n      />\n    </Box>\n  </Row>"
        ),
        "{}",
        out.source
    );
    assert_eq!(out.ids["default/Row/A"], "default/Row/Box/A");
}

#[test]
fn moves_that_code_decides_are_refused() {
    let go = |id: &str, parent: Option<&str>, index: usize| {
        refuse(INBOX, json!([{ "op": "move", "id": id, "parent": parent, "index": index }])).reason
    };
    let stack = Some("Inbox/main/header/Stack");
    assert_eq!(go("Inbox/main/section/p", None, 0), Reason::Placement);
    assert_eq!(go("Inbox/main", None, 0), Reason::Placement);
    assert_eq!(go("Inbox/main/section/Row/Button", stack, 0), Reason::Scope);
    assert_eq!(go("Inbox/main/header", stack, 0), Reason::Invalid);
    assert_eq!(go("Inbox/main/header/h1", stack, 9), Reason::Invalid);
    assert_eq!(go("nothing", None, 0), Reason::NotFound);
}

#[test]
fn a_function_child_or_an_empty_tag_takes_no_children() {
    let add = |id: &str| json!({ "op": "insert", "parent": id, "index": 0, "jsx": "<i />" });
    assert_eq!(reason("<List>{(x) => <b />}</List>", add("default/List")), Reason::FromCode);
    assert_eq!(reason("<img />", add("default/img")), Reason::Invalid);
}

#[test]
fn a_copy_gets_an_id_and_a_style_of_its_own() {
    let source = "export default () => (\n  <div>\n    <p key=\"k\" data-dc-id=\"intro\" style={{ left: 1 }}>\n      <b data-dc-id=\"n\">Hi</b>\n    </p>\n  </div>\n);\n";
    let out = apply(source, json!([{ "op": "duplicate", "id": "intro", "style": { "left": 9 } }]));
    let copy = "\n    <p style={{ left: 9 }}>\n      <b>Hi</b>\n    </p>\n  </div>";
    assert!(out.source.contains(copy), "{}", out.source);
    assert_eq!(out.created, [Some("default/div/p:2".to_string())]);
    assert_eq!(out.ids["intro"], "intro");
}

#[test]
fn removing_takes_the_lines_and_the_id() {
    let id = "Inbox/main/header/Stack/Button";
    let out = apply(INBOX, json!([{ "op": "remove", "id": id }]));
    let (removed, added) = diff(INBOX, &out.source);
    assert_eq!((removed.len(), added.len()), (3, 0));
    assert!(!out.ids.contains_key(id));
    assert_eq!(out.ids["Inbox/main/header/Stack/Button:2"], id);
    let list = json!([{ "op": "remove", "id": id }, { "op": "setText", "id": id, "text": "x" }]);
    let no = refuse(INBOX, list);
    assert_eq!((no.edit, no.reason), (1, Reason::NotFound));
}

#[test]
fn a_group_wraps_and_ungrouping_undoes_it() {
    let out = apply(
        ROW,
        json!([{ "op": "group", "ids": ["default/Row/D", "default/Row/B"], "style": { "left": 4 } }]),
    );
    let group = "    <div style={{ left: 4 }}>\n      <B>two</B>\n      <D />\n    </div>\n    {p.more && <C />}\n    <Box />";
    assert!(out.source.contains(group), "{}", out.source);
    assert_eq!(out.created, [Some("default/Row/div".to_string())]);
    assert_eq!(out.ids["default/Row/D"], "default/Row/div/D");

    let next = json!([{ "op": "group", "ids": ["default/Row/A", "default/Row/B"] }]);
    let grouped = apply(ROW, next).source;
    let back = apply(&grouped, json!([{ "op": "ungroup", "id": "default/Row/div" }]));
    assert_eq!(back.source, ROW);
}

#[test]
fn a_group_in_a_drawing_lies_where_the_front_one_lay() {
    let drawing = "export default () => (\n  <g>\n    <rect />\n    <circle />\n    <path />\n    <line />\n  </g>\n);\n";
    let group =
        |ids: Value, name: &str| json!([{ "op": "group", "ids": ids, "tag": "g", "name": name }]);
    let out = apply(drawing, group(json!(["default/g/rect", "default/g/path"]), "group"));
    assert_eq!(
        out.source,
        "export default () => (\n  <g>\n    <circle />\n    <g data-dc-id=\"group\">\n      <rect />\n      <path />\n    </g>\n    <line />\n  </g>\n);\n"
    );
    assert_eq!(out.created, [Some("group".to_string())]);
    let back = apply(&out.source, json!([{ "op": "ungroup", "id": "group" }]));
    assert_eq!(
        back.source,
        "export default () => (\n  <g>\n    <circle />\n    <rect />\n    <path />\n    <line />\n  </g>\n);\n"
    );
    for (ids, name) in [(json!(["default/g/line"]), "group"), (json!(["default/g/line"]), "a b")] {
        assert_eq!(refuse(&out.source, group(ids, name)).reason, Reason::Invalid);
    }
}

#[test]
fn ungrouping_keeps_what_would_be_lost() {
    let un = |id: &str| json!({ "op": "ungroup", "id": id });
    assert_eq!(
        reason("<R><div onClick={p.f}><i /></div></R>", un("default/R/div")),
        Reason::FromCode
    );
    assert_eq!(reason("<R><Card><i /></Card></R>", un("default/R/Card")), Reason::Placement);
    assert_eq!(on("<R><div>Hi {n} <i /></div></R>", un("default/R/div")), "<R>Hi {n} <i /></R>");
    assert_eq!(on("<R><div></div></R>", un("default/R/div")), "<R></R>");
    assert_eq!(on("<R><div data-dc-id=\"g\"></div></R>", un("g")), "<R></R>");
    // With nothing inside to keep, all of it would go.
    for (jsx, id) in [
        ("<R><img src=\"a.png\" /></R>", "default/R/img"),
        ("<R><hr /></R>", "default/R/hr"),
        ("<R><div style={{ background: 'red' }} /></R>", "default/R/div"),
        ("<R><img src=\"a.png\">{/* later */}</img></R>", "default/R/img"),
    ] {
        assert_eq!(reason(jsx, un(id)), Reason::Invalid, "{jsx}");
    }
}

#[test]
fn a_new_element_is_checked_and_placed() {
    let add = |jsx: &str, index: usize| json!([{ "op": "insert", "parent": "Inbox/main/header/Stack", "index": index, "jsx": jsx }]);
    let out = apply(INBOX, add("<Badge>\n  New\n</Badge>", 1));
    let (removed, added) = diff(INBOX, &out.source);
    assert!(removed.is_empty());
    assert_eq!(added, ["          <Badge>", "            New", "          </Badge>"]);
    assert_eq!(out.created, [Some("Inbox/main/header/Stack/Badge".to_string())]);
    assert_eq!(out.ids["Inbox/main/header/Stack/Badge"], "Inbox/main/header/Stack/Badge:2");

    assert_eq!(refuse(INBOX, add("<Dialog />", 0)).reason, Reason::Scope);
    for jsx in ["", "<a", "text", "<a /><b />", "<a />; steal()", "<></>", "(<a />)"] {
        assert_eq!(refuse(INBOX, add(jsx, 0)).reason, Reason::Invalid, "{jsx}");
    }
}

#[test]
fn a_pinned_id_outlives_what_happens_around_it() {
    let id = "Inbox/main/header/Stack/Button:2";
    let pinned = apply(INBOX, json!([{ "op": "pin", "id": id }]));
    let new = &pinned.ids[id];
    assert!(new.starts_with("button-"), "{new}");
    assert!(
        pinned
            .source
            .contains(&format!("<Button data-dc-id=\"{new}\" variant=\"quiet\" disabled>"))
    );
    let out = apply(
        &pinned.source,
        json!([
            { "op": "move", "id": new, "index": 0 },
            { "op": "remove", "id": "Inbox/main/header/Stack/Button" },
            { "op": "pin", "id": new },
        ]),
    );
    assert_eq!(out.ids[new], *new);
    let named = apply(INBOX, json!([{ "op": "pin", "id": id, "as": "later" }]));
    assert_eq!(named.ids[id], "later");
    let taken = json!([{ "op": "pin", "id": "Inbox/main", "as": "later" }]);
    assert_eq!(refuse(&named.source, taken).reason, Reason::Invalid);
}

#[test]
fn a_list_is_applied_whole_or_not_at_all_and_uses_the_ids_it_was_given() {
    let source = "export default () => <R><a>1</a><a>2</a></R>;";
    let out = apply(
        source,
        json!([
            { "op": "move", "id": "default/R/a:2", "index": 0 },
            { "op": "setText", "id": "default/R/a", "text": "one" },
            { "op": "insert", "parent": "default/R", "index": 0, "jsx": "<a>0</a>" },
            { "op": "duplicate", "id": "default/R/a:2" },
        ]),
    );
    assert_eq!(out.source, "export default () => <R><a>0</a><a>2</a><a>2</a><a>one</a></R>;");
    let created = [None, None, Some("default/R/a".into()), Some("default/R/a:3".into())];
    assert_eq!(out.created, created);
    assert_eq!(out.ids["default/R/a"], "default/R/a:4");
}

#[test]
fn broken_source_is_reported_as_such() {
    let result = apply_edits("a.tsx", "<div", &[]);
    assert!(matches!(result, Err(EditError::Broken(d)) if d.0[0].line == 1));
}

#[test]
fn windows_line_endings_stay() {
    let source = ROW.replace('\n', "\r\n");
    for edit in [
        json!({ "op": "move", "id": "default/Row/A", "parent": "default/Row/Box", "index": 0 }),
        json!({ "op": "duplicate", "id": "default/Row/A" }),
        json!({ "op": "group", "ids": ["default/Row/A", "default/Row/B"] }),
        json!({ "op": "insert", "parent": "default/Row", "index": 0, "jsx": "<i>\n  x\n</i>" }),
        json!({ "op": "remove", "id": "default/Row/B" }),
    ] {
        let windows = apply(&source, json!([edit])).source;
        assert_eq!(windows, apply(ROW, json!([edit])).source.replace('\n', "\r\n"));
    }
}

#[test]
fn comments_stay_with_what_they_are_about() {
    let jsx = "<R\n    a=\"1\" // why\n    style={{\n      left: 1, // x\n      /* y */ top: 2, // z\n    }}\n  />";
    let style =
        |style: Value| on(jsx, json!({ "op": "setStyle", "id": "default/R", "style": style }));
    assert_eq!(style(json!({ "left": null })), jsx.replace("left: 1, // x", "// x"));
    assert_eq!(style(json!({ "top": null })), jsx.replace("top: 2, // z", "// z"));
    let jsx = "<R\n    a=\"1\" // why\n  />";
    let edit = json!({ "op": "setProp", "id": "default/R", "name": "b", "value": 2 });
    assert_eq!(on(jsx, edit), "<R\n    a=\"1\" // why\n    b={2}\n  />");
}

#[test]
fn a_new_style_goes_under_the_comment_of_the_one_before() {
    let jsx = "<R\n    style={{\n      left: 1, // x\n    }}\n  />";
    let edit = json!({ "op": "setStyle", "id": "default/R", "style": { "color": "red" } });
    assert_eq!(on(jsx, edit), jsx.replace("// x", "// x\n      color: \"red\","));
}

#[test]
fn an_element_can_leave_its_place_between_words_and_comments() {
    let remove = |jsx: &str| on(jsx, json!({ "op": "remove", "id": "default/p/b" }));
    assert_eq!(remove("<p>\n    Save <b />\n  </p>"), "<p>\n    Save \n  </p>");
    assert_eq!(remove("<p>\n    one\n    <b />\n    two\n  </p>"), "<p>\n    one\n    two\n  </p>");
    assert_eq!(
        remove("<p>\n    <b /> {/* tail */}\n    <i />\n  </p>"),
        "<p>\n     {/* tail */}\n    <i />\n  </p>"
    );
}

/// Every edit on every element of the samples: it is made and reads back right, or it is refused.
/// Undoing it, where there is a way back, gives the same outline.
#[test]
fn every_edit_on_every_element_holds() {
    let get = |list: &[Element], id: &str| list.iter().find(|e| e.id == id).cloned().unwrap();
    for source in [INBOX, POSTER, ROW] {
        let before = outline("a.tsx", source).unwrap();
        let mut made = 0;
        for element in &before {
            let id = &element.id;
            let mut list = vec![
                json!({ "op": "setText", "id": id, "text": "A {b} & <c>" }),
                json!({ "op": "setText", "id": id, "text": "Plain", "run": 0 }),
                json!({ "op": "setProp", "id": id, "name": "title", "value": "T" }),
                json!({ "op": "setStyle", "id": id, "style": { "left": 7, "--x": "a'b\"c" } }),
                json!({ "op": "duplicate", "id": id, "style": { "top": 1 } }),
                json!({ "op": "remove", "id": id }),
                json!({ "op": "group", "ids": [id], "style": { "left": 1 } }),
                json!({ "op": "group", "ids": [id], "tag": "g", "name": "new-group" }),
                json!({ "op": "ungroup", "id": id }),
                json!({ "op": "insert", "parent": id, "index": 0, "jsx": "<i>new</i>" }),
                json!({ "op": "pin", "id": id }),
            ];
            for to in &before {
                for index in 0..3 {
                    list.push(json!({ "op": "move", "id": id, "parent": to.id, "index": index }));
                }
            }
            for edit in list {
                let result = match apply_edits("a.tsx", source, &edits(json!([edit]))) {
                    Ok(result) => result,
                    Err(EditError::Refused(no)) => {
                        assert!(!no.message.is_empty());
                        // The checks should foresee problems; the proof is only the safety net.
                        assert_ne!(no.reason, Reason::Unproven, "{edit} on\n{source}");
                        continue;
                    }
                    Err(other) => panic!("{edit}: {other}"),
                };
                made += 1;
                let after = outline("a.tsx", &result.source).unwrap();
                for (old, new) in &result.ids {
                    let (old, new) = (get(&before, old), get(&after, new));
                    assert_eq!(old.name, new.name, "{edit}");
                    if old.id != *id {
                        assert_eq!((&old.props, &old.style), (&new.props, &new.style), "{edit}");
                    }
                }
                match edit["op"].as_str().unwrap() {
                    "setStyle" => {
                        let style = get(&after, &result.ids[id]).style;
                        assert_eq!(style["--x"], Setting::Value(json!("a'b\"c")));
                    }
                    "group" => {
                        let back = json!([{ "op": "ungroup", "id": result.created[0] }]);
                        assert_eq!(apply(&result.source, back).source, source, "{edit}");
                    }
                    "duplicate" => {
                        let back = json!([{ "op": "remove", "id": result.created[0] }]);
                        assert_eq!(apply(&result.source, back).source, source, "{edit}");
                    }
                    _ => {}
                }
            }
        }
        assert!(made > 40, "only {made} edits were made");
    }
}

const SLIDER: &str = "import { Card } from '@kit';\n\nexport default function Plans() {\n  return <Card style={{ gap: 8 }}>Plans</Card>;\n}\n";

fn slider(name: &str) -> Value {
    json!({ "op": "addTweak", "name": name, "tweak": { "type": "slider", "value": 24 } })
}

#[test]
fn a_tweak_is_declared_taken_as_a_prop_and_used() {
    let source = SLIDER.replace("gap: 8", "color: 'red'");
    let id = "Plans/Card";
    let out = apply(
        &source,
        json!([
            slider("gap"),
            { "op": "useTweak", "id": id, "tweak": "gap", "style": "paddingTop" },
            { "op": "useTweak", "id": id, "tweak": "gap", "style": "gap" },
            { "op": "useTweak", "id": id, "tweak": "gap", "style": "width", "unit": "%" },
            { "op": "useTweak", "id": id, "tweak": "gap", "prop": "size" },
            { "op": "useTweak", "id": id, "tweak": "gap", "prop": "size" },
        ]),
    );
    assert_eq!(
        out.source,
        "import { Card } from '@kit';\n\nexport const tweaks = {\n  gap: { type: 'slider', value: 24 },\n};\n\nexport default function Plans({ gap = 24 }) {\n  return <Card style={{ color: 'red', paddingTop: gap, gap, width: `${gap}%` }} size={gap}>Plans</Card>;\n}\n"
    );
    let compiled = canvas_tsx::compile("a.tsx", &out.source, &Default::default()).unwrap();
    assert_eq!(compiled.tweaks[0].value, json!({ "type": "slider", "value": 24 }));
}

#[test]
fn a_tweak_joins_or_replaces_the_ones_there() {
    let out = apply(SLIDER, json!([slider("gap"), slider("size")])).source;
    assert!(out.contains(
        "  gap: { type: 'slider', value: 24 },\n  size: { type: 'slider', value: 24 },\n};"
    ));
    assert!(out.contains("Plans({ gap = 24, size = 24 })"));
    let change =
        json!([{ "op": "addTweak", "name": "gap", "tweak": { "type": "toggle", "value": true } }]);
    let again = apply(&out, change).source;
    let (removed, added) = diff(&out, &again);
    assert_eq!((removed.len(), added.len()), (5, 5), "{again}");
    assert!(again.contains("  gap: { type: 'toggle', value: true },\n  size:"));
    assert!(again.contains("Plans({ gap = true, size = 24 })"));
}

#[test]
fn every_way_to_write_a_component_can_take_a_tweak() {
    for (before, after) in [
        ("export default () => <p />;\n", "export default ({ gap = 24 }) => <p />;\n"),
        ("export default ({}) => <p />;\n", "export default ({ gap = 24 }) => <p />;\n"),
        ("export default ({ gap }) => <p />;\n", "export default ({ gap = 24 }) => <p />;\n"),
        (
            "export default ({ a, ...rest }: Props) => <p {...rest} />;\n",
            "export default ({ a, gap = 24, ...rest }: Props) => <p {...rest} />;\n",
        ),
        (
            "export default (function <T,>() { return <p />; });\n",
            "export default (function <T,>({ gap = 24 }) { return <p />; });\n",
        ),
        (
            "const A = () => <p />;\nexport default A;\n",
            "const A = ({ gap = 24 }) => <p />;\nexport default A;\n",
        ),
        (
            "function A(/* none */) { return <p />; }\nexport { x } from './x';\nexport default A;\n",
            "function A({ gap = 24 }/* none */) { return <p />; }\nexport { x } from './x';\nexport default A;\n",
        ),
    ] {
        let out = apply(before, json!([slider("gap")])).source;
        let declared = "export const tweaks = {\n  gap: { type: \"slider\", value: 24 },\n};\n\n";
        assert_eq!(out.replace('\'', "\""), format!("{declared}{after}").replace('\'', "\""));
    }
}

#[test]
fn a_tweak_that_the_code_cannot_take_is_refused() {
    let add = |source: &str, name: &str| refuse(source, json!([slider(name)])).reason;
    assert_eq!(add("export default (props) => <p />;", "gap"), Reason::FromCode);
    assert_eq!(add("export default ({ gap: g }) => <p />;", "gap"), Reason::FromCode);
    assert_eq!(add("export default ({ gap = BASE }) => <p />;", "gap"), Reason::FromCode);
    assert_eq!(add("export default memo(() => <p />);", "gap"), Reason::FromCode);
    assert_eq!(add("const tweaks = {};\nexport default () => <p />;", "gap"), Reason::FromCode);
    assert_eq!(
        add("export const tweaks = { ...more };\nexport default () => <p />;", "gap"),
        Reason::Spread
    );
    assert_eq!(add("export default () => { const gap = 2; return <p />; };", "gap"), Reason::Scope);
    for name in ["class", "key", "a b", "1", ""] {
        assert_eq!(add("export default () => <p />;", name), Reason::Invalid, "{name}");
    }
    let no_value = json!([{ "op": "addTweak", "name": "gap", "tweak": { "type": "slider" } }]);
    assert_eq!(refuse(SLIDER, no_value).reason, Reason::Invalid);
}

#[test]
fn a_tweak_is_used_only_where_the_code_can_see_it() {
    let source = "const Row = () => <li />;\nexport default ({ gap = 4 }) => <ul style={{ gap: n * 2 }}><Row /></ul>;\n";
    let put = |edit: Value| refuse(source, json!([edit])).reason;
    let used = |id: &str, tweak: &str, style: &str| {
        put(json!({ "op": "useTweak", "id": id, "tweak": tweak, "style": style }))
    };
    assert_eq!(used("Row/li", "gap", "gap"), Reason::Scope);
    assert_eq!(used("default/ul", "gap", "gap"), Reason::FromCode);
    assert_eq!(used("default/ul", "size", "gap"), Reason::Invalid);
    let both = json!({ "op": "useTweak", "id": "default/ul", "tweak": "gap" });
    assert_eq!(put(both), Reason::Invalid);
    let unit = json!({ "op": "useTweak", "id": "default/ul", "tweak": "gap", "style": "top", "unit": "`" });
    assert_eq!(put(unit), Reason::Invalid);
}

#[test]
fn a_name_is_imported_beside_the_others_from_its_module() {
    let import = |source: &str, from: &str, name: Option<&str>, local: &str| {
        apply(source, json!([{ "op": "import", "from": from, "name": name, "local": local }]))
            .source
    };
    let source = "import { Stack } from '@kit'; // the kit\nimport a from '../assets/a.png';\n\nexport default () => <Stack />;\n";
    assert_eq!(
        import(source, "@kit", Some("Image"), "Image"),
        source.replace("{ Stack }", "{ Stack, Image }")
    );
    assert_eq!(
        import(source, "../assets/b.png", None, "b"),
        source.replace("a.png';", "a.png';\nimport b from '../assets/b.png';")
    );
    assert_eq!(
        import(source, "@other", Some("Stack"), "Stack2"),
        source.replace("a.png';", "a.png';\nimport { Stack as Stack2 } from '@other';")
    );
    assert_eq!(import(source, "../assets/a.png", None, "a"), source, "it is there already");

    let bare = "export default () => <div />;\n";
    assert_eq!(import(bare, "./b", None, "b"), format!("import b from \"./b\";\n\n{bare}"));
    // Types from the module go away with their import, so the name gets one of its own.
    let types = "import type { Props } from '@kit';\nexport default (p: Props) => <div />;\n";
    assert_eq!(
        import(types, "@kit", Some("Image"), "Image"),
        types.replace("'@kit';", "'@kit';\nimport { Image } from '@kit';")
    );
    let lines = "import {\n  Card,\n  Stack,\n} from '@kit';\nexport default () => <Card />;\n";
    assert_eq!(
        import(lines, "@kit", Some("Image"), "Image"),
        lines.replace("Stack,\n", "Stack,\n  Image,\n")
    );
}

#[test]
fn an_import_never_takes_a_name_that_is_used() {
    let source = "import a from './a';\nexport default function A({ b }) { return <div title={x.free}>{a}{b}{new Map().size}</div>; }";
    for (local, reason) in [
        ("a", Reason::Scope),
        ("b", Reason::Scope),
        ("Map", Reason::Scope),
        ("no-name", Reason::Invalid),
        ("if", Reason::Invalid),
    ] {
        let refusal = refuse(source, json!([{ "op": "import", "from": "./c", "local": local }]));
        assert_eq!(refusal.reason, reason, "{local}");
    }
    apply(source, json!([{ "op": "import", "from": "./c", "local": "free" }]));
    // An import and what uses it go in together.
    let done = apply(
        source,
        json!([
            { "op": "import", "from": "./c.png", "local": "c" },
            { "op": "insert", "parent": "A/div", "index": 0, "jsx": "<img src={c} alt=\"\" />" },
        ]),
    );
    assert_eq!(done.created, [None, Some("A/div/img".into())]);
    assert!(done.source.contains("import c from './c.png';"));
}

#[test]
fn an_import_may_take_a_name_that_only_looks_used() {
    let source = "import { Image as KitImage } from '@kit';\nexport { Badge } from './badge';\ntype Props = { photo: string; pick(id: string): void };\nexport default (p: Props) => <img src={p.photo} />;\n";
    for local in ["Image", "Badge", "photo", "pick", "img"] {
        let out = apply(source, json!([{ "op": "import", "from": "./c", "local": local }]));
        assert!(out.source.contains(&format!("import {local} from './c';")), "{}", out.source);
    }
}

#[test]
fn an_import_that_something_hides_does_not_count_as_there() {
    let source = "import photo from './photo.png';\nexport default function A({ photo }) { return <div />; }";
    let again = json!([{ "op": "import", "from": "./photo.png", "local": "photo" }]);
    assert_eq!(refuse(source, again).reason, Reason::Scope);
}

#[test]
fn new_statements_keep_directives_first_and_the_line_endings() {
    let import = json!([{ "op": "import", "from": "./b", "local": "b" }]);
    let client = "'use client';\n\nexport default () => <div />;\n";
    assert_eq!(
        apply(client, import.clone()).source,
        client.replace("client';", "client';\nimport b from \"./b\";")
    );
    let windows = "import a from './a'; // first\r\nexport default () => <div />;\r\n";
    assert_eq!(
        apply(windows, import).source,
        windows.replace("first", "first\r\nimport b from './b';")
    );
}

#[test]
fn a_prop_takes_a_name_of_an_import_and_gives_it_up_again() {
    let source = "import { color } from '@kit';\nimport look from './look';\n\nexport default (p) => <p b={p.b} c={look} fill={color.text} />;\n";
    let id = "default/p";
    let set = |name: &str, to: &str| json!([{ "op": "setName", "id": id, "name": name, "to": to }]);
    let out = apply(source, set("fill", "color.accent")).source;
    assert!(out.contains("fill={color.accent}"), "{out}");
    let out = apply(source, set("stroke", "color.text")).source;
    assert!(out.contains("fill={color.text} stroke={color.text}"), "{out}");
    let plain = json!([{ "op": "setProp", "id": id, "name": "fill", "value": "#112233" }]);
    assert!(apply(source, plain).source.contains("fill=\"#112233\""));

    // What is worked out stays, and only names of imports go in.
    assert_eq!(refuse(source, set("b", "color.text")).reason, Reason::FromCode);
    assert_eq!(refuse(source, set("c", "color.text")).reason, Reason::FromCode);
    for to in ["p.b", "colour.text", "color.text()", "color['text']", "color.", ""] {
        assert_eq!(refuse(source, set("fill", to)).reason, Reason::Scope, "{to}");
    }
}
