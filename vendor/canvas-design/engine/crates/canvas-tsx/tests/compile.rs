use canvas_tsx::{
    CompileOptions, Compiled, Element, MAX_SOURCE_BYTES, Setting, Severity, compile, outline,
};
use serde_json::json;

const INBOX: &str = include_str!("fixtures/inbox.tsx");
const POSTER: &str = include_str!("fixtures/poster.tsx");

fn build(source: &str) -> Compiled {
    compile("a.tsx", source, &CompileOptions::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn ids(elements: &[Element]) -> Vec<&str> {
    elements.iter().map(|e| &*e.id).collect()
}

#[test]
fn an_artboard_becomes_a_module_the_page_can_run() {
    let out = build(INBOX);
    assert!(out.code.contains("from \"react/jsx-runtime\""), "{}", out.code);
    assert!(out.code.contains("from '@kit'") || out.code.contains("from \"@kit\""));
    assert!(out.code.contains("\"data-dc-id\": \"Inbox/main/header/Stack/Button\""));
    for gone in ["interface", "ReactNode", "ButtonProps", "as const", "<main"] {
        assert!(!out.code.contains(gone), "{gone} is left in:\n{}", out.code);
    }
    assert_eq!(out.exports, ["tweaks", "default"]);
    let from: Vec<_> = out.imports.iter().map(|i| (i.from.as_deref(), i.line)).collect();
    assert_eq!(
        from,
        [(Some("react"), 1), (Some("@kit"), 3), (Some("./data/requests"), 5)],
        "a type-only import is not listed"
    );
    assert_eq!(out.warnings, []);
}

#[test]
fn ids_are_paths_that_name_the_component_and_the_tags() {
    assert_eq!(
        ids(&build(INBOX).elements),
        [
            "Row/Card",
            "Row/Card/h3",
            "Inbox/main",
            "Inbox/main/header",
            "Inbox/main/header/h1",
            "Inbox/main/header/p",
            "Inbox/main/header/p/b",
            "Inbox/main/header/Stack",
            "Inbox/main/header/Stack/Button",
            "Inbox/main/header/Stack/Button:2",
            "Inbox/main/header/Stack/Badge",
            "Inbox/main/section",
            "Inbox/main/section/p",
            "Inbox/main/section/Row",
            "Inbox/main/section/Row/span",
            "Inbox/main/section/Row/Button",
            "Inbox/main/aside",
            "Inbox/main/aside/h2",
            "Inbox/main/footer",
        ]
    );
}

#[test]
fn an_outline_says_what_a_panel_needs() {
    let elements = outline("a.tsx", INBOX).unwrap();
    let get = |id: &str| elements.iter().find(|e| e.id == id).unwrap();

    let main = get("Inbox/main");
    assert_eq!((main.line, main.column, main.parent.as_deref()), (33, 5, None));
    assert_eq!(main.style["padding"], Setting::Value(json!(24)));

    let button = get("Inbox/main/header/Stack/Button");
    assert_eq!(button.props["variant"], Setting::Value(json!("primary")));
    assert_eq!(button.props["size"], Setting::Code("size".into()));
    assert_eq!(button.props["onClick"], Setting::Code("() => setOpen('new')".into()));
    assert!(button.text && button.direct && !button.repeated);
    assert_eq!(button.texts, ["Approve all"]);

    assert_eq!(
        get("Inbox/main/header/Stack/Button:2").props["disabled"],
        Setting::Value(json!(true))
    );
    let p = get("Inbox/main/header/p");
    assert!(!p.text);
    assert_eq!(p.texts, ["Everything waiting for ", ", newest first."]);

    let row = get("Inbox/main/section/Row");
    assert!(row.repeated && !row.direct);
    let inside = get("Inbox/main/section/Row/Button");
    assert!(inside.repeated && inside.direct);
    assert!(!get("Inbox/main/section/p").direct);
    assert!(get("Row/Card").spread);
}

#[test]
fn an_id_goes_before_the_props_so_a_component_can_pass_its_own_on() {
    let code = build("export const B = (p) => <button className=\"b\" {...p}>x</button>;").code;
    let id = code.find("data-dc-id").unwrap();
    assert!(id < code.find("className").unwrap() && id < code.find("...p").unwrap(), "{code}");
}

#[test]
fn fragments_get_no_id_by_any_name() {
    let source = "import R, { Fragment as F } from 'react';\n\
        export default () => <><F key=\"a\"><i /></F><R.Fragment><i /></R.Fragment></>;";
    let out = build(source);
    assert_eq!(ids(&out.elements), ["default/i", "default/i:2"]);
    assert_eq!(out.code.matches("data-dc-id").count(), 2);
}

#[test]
fn written_ids_win_and_stay_unique() {
    let source = "export default () => <div><a data-dc-id=\"x\" /><a data-dc-id=\"x\" />\
        <a data-dc-id={y} /><b data-dc-id=\"default/div/a:2\" /></div>;";
    let out = build(source);
    assert_eq!(
        ids(&out.elements),
        ["default/div", "x", "default/div/a:3", "default/div/a:4", "default/div/b"]
            .map(|id| if id == "default/div/b" { "default/div/a:2" } else { id })
    );
    assert_eq!(out.warnings.len(), 2);
    assert!(out.warnings.iter().all(|w| w.severity == Severity::Warning));
    for id in ids(&out.elements) {
        assert_eq!(out.code.matches(&format!("\"data-dc-id\": \"{id}\"")).count(), 1, "{id}");
    }
    assert!(!out.code.contains("\"data-dc-id\": y"));
}

#[test]
fn an_export_can_leave_every_id_out() {
    let options = CompileOptions { ids: false, source_map: false, minify: true };
    let source = "export default () => <p data-dc-id=\"x\">Hi</p>;";
    let out = compile("a.tsx", source, &options).unwrap();
    assert!(!out.code.contains("data-dc-id"));
    assert_eq!(out.source_map, None);
    assert_eq!(ids(&out.elements), ["x"]);
}

#[test]
fn svg_names_with_a_colon_and_tabs_compile() {
    let out = build(POSTER);
    assert!(out.code.contains("xlink:href") || out.code.contains("xlinkHref"), "{}", out.code);
    let h1 = out.elements.iter().find(|e| e.name == "h1").unwrap();
    assert_eq!(h1.texts, ["Fish & chips — “Friday”"]);
    assert_eq!(h1.style["top"], Setting::Value(json!(-12.5)));
}

#[test]
fn code_is_safe_inside_a_script_tag() {
    let code = build("export default () => <p title=\"</script>\">{'</script>'}</p>;").code;
    assert!(!code.contains("</script>"), "{code}");
}

#[test]
fn tweaks_keep_their_order_and_must_be_data() {
    let out = build(INBOX);
    let names: Vec<_> = out.tweaks.iter().map(|t| &*t.name).collect();
    assert_eq!(names, ["gap", "accent", "dense"]);
    assert_eq!(out.tweaks[0].value["max"], json!(32));

    let out = build("export const tweaks = { a: { value: 1 }, b: make() };");
    assert_eq!(out.tweaks.len(), 1);
    assert_eq!((out.warnings[0].line, out.warnings[0].column), (1, 42));
    assert_eq!(build("export const tweaks = make();").warnings.len(), 1);
}

#[test]
fn a_source_map_names_the_file_and_holds_it() {
    let map: serde_json::Value = serde_json::from_str(&build(POSTER).source_map.unwrap()).unwrap();
    assert_eq!(map["sources"], json!(["a.tsx"]));
    assert_eq!(map["sourcesContent"], json!([POSTER]));
    assert!(map["mappings"].as_str().unwrap().len() > 100);
}

#[test]
fn imports_that_cannot_be_known_are_listed() {
    let out = build("import './a.css'; export * from 'b'; const c = import(name); import('d');");
    let from: Vec<_> = out.imports.iter().map(|i| i.from.as_deref()).collect();
    assert_eq!(from, [Some("./a.css"), Some("b"), None, Some("d")]);
}

#[test]
fn an_error_says_where_and_shows_the_line() {
    let source = "export default () => (\n  <div>\n    <p>é😀 </b>\n  </div>\n);\n";
    let problems = compile("inbox.tsx", source, &CompileOptions::default()).unwrap_err();
    let first = &problems.0[0];
    assert_eq!(first.severity, Severity::Error);
    assert_eq!(first.line, 3);
    assert!(first.excerpt.starts_with("3 |     <p>é😀 </b>\n  | "), "{}", first.excerpt);
    assert!(first.excerpt.ends_with('^'));
    assert!(problems.to_string().starts_with("inbox.tsx:3:"), "{problems}");
    let json = serde_json::to_value(&problems).unwrap();
    assert_eq!(json[0]["endLine"], json!(first.end_line));
}

#[test]
fn every_broken_file_gives_an_error_and_never_a_crash() {
    for source in [
        "<",
        "<div",
        "<div>",
        "export default () => <div></p>;",
        "const a = ;",
        "}",
        "`${",
        "/*",
        "<div style={{ a: }} />",
        "import { from 'x'",
        "<a b=\"",
        "\u{0}",
        "<a>{</a>",
        "const a; const a;",
        "let x = 1; let x = 2;",
        "<a:b.c />",
        "\"\\u{110000}\"",
        "<a>&#xffffffff;</a>",
    ] {
        match compile("a.tsx", source, &CompileOptions::default()) {
            Ok(_) => {}
            Err(problems) => assert!(!problems.0.is_empty(), "{source}"),
        }
    }
    // Cut the sample anywhere: it compiles or explains itself.
    for (at, _) in INBOX.char_indices().step_by(13) {
        if let Err(problems) = compile("a.tsx", &INBOX[..at], &CompileOptions::default()) {
            assert!(problems.0[0].line >= 1, "{at}");
        }
    }
}

#[test]
fn a_long_line_is_cut_around_the_problem() {
    let source = format!("const picture = \"{}\"; const = 1;", "A".repeat(20_000));
    let problems = compile("a.tsx", &source, &CompileOptions::default()).unwrap_err();
    assert!(problems.0[0].excerpt.len() < 300);
    assert!(problems.0[0].column > 20_000);
}

#[test]
fn a_file_that_is_too_large_is_refused() {
    let source = "a".repeat(MAX_SOURCE_BYTES + 1);
    let problems = compile("a.tsx", &source, &CompileOptions::default()).unwrap_err();
    assert!(problems.0[0].message.contains("256 KB"));
}

#[test]
fn a_byte_order_mark_does_not_shift_anything() {
    let out = build("\u{feff}export default () => <p>Hi</p>;");
    assert_eq!((out.elements[0].line, out.elements[0].column), (1, 22));
}

#[test]
fn code_that_nests_too_deeply_is_refused_rather_than_ending_the_engine() {
    let n = 4_000;
    for (open, close) in [("(", ")"), ("!", ""), ("a=>", ""), ("a?b:", "")] {
        let source = format!("const a = {}1{};", open.repeat(n), close.repeat(n));
        let problems = compile("a.tsx", &source, &CompileOptions::default()).unwrap_err();
        assert!(problems.0[0].message.contains("1000 levels"), "{open}");
    }
    let n = 4_000;
    let source = format!("const a = {}x{};", "<a>".repeat(n), "</a>".repeat(n));
    assert!(outline("a.tsx", &source).is_err());
    let fine = format!("export default () => {}x{};", "<a>".repeat(200), "</a>".repeat(200));
    assert_eq!(build(&fine).elements.len(), 200);
}

#[test]
fn says_all_the_words_of_a_text_with_some_in_other_elements() {
    let source = r#"export default function A() {
  return (
    <main>
      <p><span style={{ fontWeight: 700 }}>Small</span> walk <em>big <b>v</b>iew</em></p>
      <p>Plain</p>
      <p>See <a href="/x">more</a></p>
    </main>
  );
}
"#;
    let all = canvas_tsx::outline("a.tsx", source).unwrap();
    let whole = |id: &str| all.iter().find(|e| e.id == id).unwrap().whole.as_deref();
    assert_eq!(whole("A/main/p"), Some("Small walk big view"));
    assert_eq!(whole("A/main/p/em"), Some("big view"));
    assert_eq!(whole("A/main/p:2"), None);
    assert_eq!(whole("A/main/p:3"), Some("See more"));
    assert_eq!(whole("A/main"), None);
}
