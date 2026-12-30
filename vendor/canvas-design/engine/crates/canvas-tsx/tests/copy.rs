use canvas_tsx::{
    Copied, Edit, EditError, Reason, Refusal, apply_edits, copy_elements, own_props, write_out,
};
use serde_json::json;

const FROM: &str = "import photo, { alt } from '../media/desk.png';
import { BarChart as Bars } from '@chart';
import { color } from '@kit';

const rows = [1, 2];

export default function One() {
  return (
    <g>
      <g data-dc-id=\"card\" fill={color.accent}>
        <text data-dc-id=\"name\">Two
          lines</text>
        <image href={photo} {...{ photo, alt }} />
      </g>
      <Bars data-dc-id=\"bars\" />
      {rows.map((row) => <text key={row}>{row}</text>)}
      {rows.map((row, i) => <circle key={row} r={4} />)}
      <g>{[1].map((n) => <b>{Math.max(n, 2)}</b>)}</g>
    </g>
  );
}
";

fn copy(ids: &[&str], into: &str) -> Result<Copied, EditError> {
    let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    copy_elements("one.tsx", FROM, &ids, into)
}

fn refuse(ids: &[&str]) -> Refusal {
    match copy(ids, "export default () => <g />;") {
        Err(EditError::Refused(refusal)) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Put the copy into a file, as a canvas does.
fn paste(copied: &Copied, into: &str, parent: &str) -> String {
    let insert = copied.elements.iter().enumerate().map(|(index, element)| Edit::Insert {
        parent: parent.into(),
        index,
        jsx: element.jsx.clone(),
    });
    let edits: Vec<Edit> = copied.imports.iter().cloned().chain(insert).collect();
    apply_edits("two.tsx", into, &edits).unwrap_or_else(|e| panic!("{e}")).source
}

#[test]
fn a_copy_brings_its_imports_and_takes_names_that_are_free() {
    let into = "import photo from '../media/other.png';
import { color as paint } from '@kit';

export default () => (
  <g data-dc-id=\"root\">
    <text data-dc-id=\"name\" fill={paint.text}>{photo}</text>
  </g>
);
";
    let copied = copy(&["bars", "name", "card"], into).unwrap();
    // What is inside the card comes with it, once, and the order is that of the file.
    let ids: Vec<&str> = copied.elements.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["card", "bars"]);
    assert_eq!(copied.elements[0].ids["card"], "card");
    assert_eq!(copied.elements[0].ids["name"], "name-2");
    let out = paste(&copied, into, "root");
    assert!(out.contains("import photo2 from '../media/desk.png';"), "{out}");
    assert!(out.contains("import { BarChart as Bars } from '@chart';"), "{out}");
    assert!(
        out.contains(
            "    <g data-dc-id=\"card\" fill={paint.accent}>
      <text data-dc-id=\"name-2\">Two
        lines</text>
      <image href={photo2} {...{ photo: photo2, alt }} />
    </g>
    <Bars data-dc-id=\"bars\" />"
        ),
        "{out}"
    );
}

#[test]
fn a_copy_in_its_own_file_gets_ids_of_its_own() {
    let copied = copy(&["card"], FROM).unwrap();
    assert_eq!(copied.elements[0].ids["card"], "card-2");
    let again = paste(&copied, FROM, "One/g");
    let more = copy_elements("one.tsx", &again, &["card-2".into()], &again).unwrap();
    assert_eq!(more.elements[0].ids["card-2"], "card-3");
}

#[test]
fn an_element_that_needs_what_is_worked_out_is_refused() {
    let looped = canvas_tsx::outline("one.tsx", FROM).unwrap();
    assert_eq!(refuse(&["gone"]).reason, Reason::NotFound);
    let bold = looped.iter().find(|e| e.name == "b").unwrap();
    let refusal = refuse(&[&bold.id]);
    assert_eq!((refusal.reason, refusal.suggest), (Reason::Scope, true));
    assert!(refusal.message.contains("uses n from"), "{}", refusal.message);

    // One of a loop that needs nothing of it is an element like any other.
    let circle = looped.iter().find(|e| e.name == "circle").unwrap();
    let copied = copy(&[&circle.id], "export default () => <g />;").unwrap();
    assert_eq!(copied.elements[0].jsx, "<circle r={4} />");

    let own = looped.iter().find(|e| e.name == "g" && e.line == 18).unwrap();
    let copied = copy(&[&own.id], "export default () => <g />;").unwrap();
    assert!(copied.imports.is_empty() && copied.elements[0].jsx.contains("Math.max(n, 2)"));
}

const STREET: &str = "import { color } from '@kit';

const HOUSES = 10;
/** Where a house stands. */
const house = (n: number) => 160 + n * APART;
const APART = 163;

function Boat() {
  return <path d=\"M0 0\" fill={color.accent} />;
}

export default function Street() {
  const street = 850;
  return (
    <g data-dc-id=\"root\">
      <g data-dc-id=\"boat\"><Boat /></g>
      {Array.from({ length: HOUSES }, (_, n) => (
        <g key={n} data-dc-id=\"house\">
          <rect x={house(n)} />
        </g>
      ))}
      {[1, 2].map((n) => <circle key={n} data-dc-id=\"sun\" r={n} cy={street} />)}
    </g>
  );
}
";

fn street(id: &str, into: &str) -> Result<Copied, EditError> {
    copy_elements("street.tsx", STREET, &[id.into()], into)
}

#[test]
fn a_copy_brings_what_its_file_declares() {
    // In its own file nothing has to come along.
    let copied = street("boat", STREET).unwrap();
    assert_eq!(copied.elements[0].jsx, "<g data-dc-id=\"boat-2\"><Boat /></g>");
    assert!(copied.imports.iter().all(|edit| !matches!(edit, Edit::Declare { .. })));
    let again = paste(&copied, STREET, "root");
    assert_eq!(again.matches("function Boat()").count(), 1, "{again}");

    let into = "const other = 1;

export default () => <g data-dc-id=\"root\">{other}</g>;
";
    let out = paste(&street("house", into).unwrap(), into, "root");
    let top = "import { color } from '@kit';";
    assert!(!out.contains(top), "{out}");
    // In the order they had, and above what is exported.
    let declared = "const other = 1;

const HOUSES = 10;

const house = (n: number) => 160 + n * APART;

const APART = 163;

export default";
    assert!(out.contains(declared), "{out}");
    let boat = paste(&street("boat", into).unwrap(), into, "root");
    assert!(
        boat.contains("import { color } from \"@kit\";") && boat.contains("function Boat()"),
        "{boat}"
    );

    // Another thing of that name there is not taken for it.
    let taken = "const Boat = 2;\nexport default () => <g data-dc-id=\"root\">{Boat}</g>;\n";
    assert!(
        matches!(street("boat", taken), Err(EditError::Refused(r)) if r.reason == Reason::Scope)
    );
}

#[test]
fn what_a_loop_draws_is_copied_with_its_loop() {
    let copied = street("house", STREET).unwrap();
    assert_eq!(copied.elements[0].ids["house"], "house-2");
    let again = paste(&copied, STREET, "root");
    assert!(again.contains("<g key={n} data-dc-id=\"house-2\">"), "{again}");
    assert_eq!(again.matches("Array.from({ length: HOUSES }").count(), 2, "{again}");
    // Unless the loop goes by something that is worked out in the component.
    assert!(
        matches!(street("sun", STREET), Err(EditError::Refused(r)) if r.reason == Reason::Scope)
    );
}

#[test]
fn what_comes_along_gets_ids_of_its_own_and_is_known_again() {
    let from = "function Panel() {
  return <g><path data-dc-id=\"sail\" /><Bars rows=\"days.csv\" /></g>;
}
function Bars() { return <text />; }
export default function A() {
  return <g data-dc-id=\"root\"><g data-dc-id=\"one\"><Panel /></g></g>;
}
";
    let into = "export default function B() {
  return <g data-dc-id=\"root\"><path data-dc-id=\"sail\" /></g>;
}
";
    let take = |into: &str| copy_elements("a.tsx", from, &["one".into()], into).unwrap();
    let copied = take(into);
    assert_eq!(copied.elements[0].ids["sail"], "sail-2");
    let once = paste(&copied, into, "root");
    assert!(once.contains("<path data-dc-id=\"sail-2\" />"), "{once}");
    let copied = take(&once);
    assert!(copied.imports.is_empty(), "{copied:?}");
    let twice = paste(&copied, &once, "root");
    assert_eq!(twice.matches("function Panel").count(), 1);
    // One that reads other rows is another one, however alike the names of the files are.
    let other = once.replace("days.csv", "days-2.csv");
    assert!(copy_elements("a.tsx", from, &["one".into()], &other).is_err());
    // What it draws belongs to no element of the scene.
    let all = canvas_tsx::outline("b.tsx", &twice).unwrap();
    let sail = all.iter().find(|e| e.id == "sail-2").unwrap();
    assert_eq!(sail.component.as_deref(), Some("Panel"));
    assert_eq!(all.iter().find(|e| e.id == "root").unwrap().component, None);
}

#[test]
fn a_tag_is_no_name_of_the_code() {
    let from = "import { paths } from './paths';
export default () => (
  <g data-dc-id=\"root\">
    <g data-dc-id=\"lines\"><path d=\"M0 0\" />{paths.map((path) => <path key={path} d={path} />)}</g>
  </g>
);
";
    let ids = ["lines".to_string()];
    assert!(copy_elements("a.tsx", from, &ids, "export default () => <g />;").is_ok());
}

#[test]
fn a_name_inside_the_copy_does_not_take_the_place_of_an_import() {
    let from = "import { color } from '@kit';
export default () => (
  <g data-dc-id=\"root\">
    <g data-dc-id=\"rows\">{['red'].map((paint) => <path stroke={paint} fill={color.text} />)}</g>
  </g>
);
";
    let into = "import { color as paint } from '@kit';
const color = 1;
export default () => <g data-dc-id=\"root\"><path fill={paint.text} opacity={color} /></g>;
";
    let copied = copy_elements("a.tsx", from, &["rows".into()], into).unwrap();
    let out = paste(&copied, into, "root");
    assert!(out.contains("<path stroke={paint} fill={color2.text} />"), "{out}");
    assert!(out.contains("color as color2"), "{out}");
}

#[test]
fn a_copy_brings_the_types_it_uses() {
    let from = "import type { Tone } from './tones';
type Size = 'small' | 'large';
interface Row { size: Size; tone: Tone; next?: Row }
interface Other { a: 1 }
function Bar({ size }: Row) { return <rect height={size === 'small' ? 1 : 2} />; }
export default () => (
  <g data-dc-id=\"root\">
    <g data-dc-id=\"bar\"><Bar size=\"small\" tone=\"calm\" /></g>
    <g data-dc-id=\"size\">{('small' as Size).length}</g>
  </g>
);
";
    let into = "export default () => <g data-dc-id=\"root\" />;\n";
    let take = |id: &str, into: &str| copy_elements("a.tsx", from, &[id.into()], into).unwrap();
    let out = paste(&take("bar", into), into, "root");
    for code in ["type Size = 'small'", "interface Row {", "type Tone = import(\"./tones\").Tone;"]
    {
        assert_eq!(out.matches(code).count(), 1, "{out}");
    }
    assert!(!out.contains("interface Other"), "{out}");
    // They are there for the next one.
    assert!(take("bar", &out).imports.is_empty());
    // One that needs nothing but a type.
    assert!(paste(&take("size", into), into, "root").contains("type Size = 'small'"));
    // Another type of that name there changes nothing of what runs.
    let taken = "interface Row { b: 2 }\nexport default () => <g data-dc-id=\"root\" />;\n";
    let out = paste(&take("bar", taken), taken, "root");
    assert_eq!(out.matches("interface Row").count(), 1, "{out}");
}

#[test]
fn two_elements_of_one_loop_come_once() {
    let from = "export default () => (
  <g data-dc-id=\"root\">
    {[1, 2].map((n) => n > 1 ? <rect data-dc-id=\"one\" /> : <rect data-dc-id=\"two\" x={n} />)}
  </g>
);
";
    let into = "export default () => <g data-dc-id=\"root\" />;\n";
    let ids = ["one".to_string(), "two".to_string()];
    let copied = copy_elements("a.tsx", from, &ids, into).unwrap();
    assert_eq!(copied.elements.len(), 1, "{copied:?}");
    let out = paste(&copied, into, "root");
    assert_eq!(out.matches("<rect").count(), 2, "{out}");
}

#[test]
fn an_element_goes_after_words_that_follow_code() {
    let insert = |children: &str| {
        let from = format!("export default ({{ name }}) => <p data-dc-id=\"p\">{children}</p>;\n");
        let edit = Edit::Insert { parent: "p".into(), index: 1, jsx: "<i />".into() };
        apply_edits("a.tsx", &from, &[edit]).unwrap_or_else(|e| panic!("{e}")).source
    };
    assert!(insert("<b>Hi</b> {name} is here").contains("{name} is here<i /></p>"));
    assert!(insert("<b>Hi</b> {name}{/* the name */}").contains("{/* the name */}<i /></p>"));
    let lines = insert("\n  <b>Hi</b>\n  {name}\n  is here\n");
    assert!(lines.contains("is here\n") && lines.contains("<i />\n</p>"), "{lines}");
}

#[test]
fn a_type_never_takes_the_place_of_a_value() {
    let from = "const base = { a: 1 };
const Tone = { calm: 1 } as const;
type Tone = keyof typeof Tone;
type Theme = typeof theme;
const theme = { ...base };
export default () => (
  <g data-dc-id=\"root\">
    <path data-dc-id=\"tone\" x={Tone.calm} />
    <path data-dc-id=\"theme\" x={(theme as Theme).a} />
    <path data-dc-id=\"other\" x={(1 as Theme)} />
  </g>
);
";
    let take = |id: &str, into: &str| copy_elements("a.tsx", from, &[id.into()], into);
    let into = "export default () => <g data-dc-id=\"root\" />;\n";
    let out = paste(&take("tone", into).unwrap(), into, "root");
    assert!(out.contains("const Tone = {") && out.contains("type Tone = "), "{out}");
    let taken = "const base = 2;\nexport default () => <g data-dc-id=\"root\">{base}</g>;\n";
    let refused = take("theme", taken);
    assert!(matches!(refused, Err(EditError::Refused(r)) if r.reason == Reason::Scope));
    // A file that has the value and not the type is fine too, since the code runs.
    let half =
        "const Tone = { calm: 1 } as const;\n\nexport default () => <g data-dc-id=\"root\" />;\n";
    assert!(take("tone", half).unwrap().imports.is_empty());
    // A type that cannot come leaves nothing half brought.
    assert!(take("other", taken).unwrap().imports.is_empty());
}

#[test]
fn names_are_written_out_as_their_values() {
    let values = json!({ "size": 56, "by": -4, "tone": "it's", "on": true, "own": 1 });
    let out = |code: &str| {
        let file = format!("export default () => (\n{code}\n);\n");
        let out = write_out("one", &file, values.as_object().unwrap()).unwrap();
        out.trim_start_matches("export default () => (\n").trim_end_matches("\n);\n").to_string()
    };
    assert_eq!(
        out("<h1 style={{ fontSize: size, left: `${by}px`, size }}>Size</h1>"),
        "<h1 style={{ fontSize: 56, left: '-4px', size: 56 }}>Size</h1>"
    );
    assert_eq!(
        out(
            "<A size={size} b={-by + other.size} c={size.toFixed(1)}>{tone}{on && <b>size</b>}</A>"
        ),
        "<A size={56} b={-(-4) + other.size} c={(56).toFixed(1)}>{\"it's\"}{true && <b>size</b>}</A>"
    );
    // What the code means by a name itself stays, and so does a template with more in it.
    let own = "<ul>{rows.map((own) => <li key={own}>{`${own} ${size}`}</li>)}</ul>";
    assert_eq!(out(own), own.replace("${size}", "${56}"));
    assert_eq!(write_out("one", "const", values.as_object().unwrap()), None);
}

#[test]
fn the_props_of_a_component_are_its_own_unless_the_name_is_taken_again() {
    let own = |code: &str| own_props("one", code);
    let used =
        "export default function A({ size = 56, tone, a: b, ...rest }) { return <b>{size}</b>; }";
    assert_eq!(own(used), ["size", "tone"]);
    assert_eq!(
        own(&format!("function Tile({{ size }}) {{ return <i>{{size}}</i>; }}\n{used}")),
        ["tone"]
    );
    assert_eq!(
        own("export default ({ size }) => sizes.map((size) => <li>{size}</li>);"),
        [] as [&str; 0]
    );
    assert_eq!(own("const A = ({ size }) => <b>{size}</b>;\nexport default A;"), ["size"]);
    assert_eq!(
        own(
            "function T({ size }) { return <i>{size}</i>; }\nexport default (props) => <T {...props} />;"
        ),
        [] as [&str; 0]
    );
    assert_eq!(own("const"), [] as [&str; 0]);
}
