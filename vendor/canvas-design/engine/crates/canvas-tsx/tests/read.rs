use canvas_tsx::{Literal, read};
use serde_json::{Value, json};

const SOURCE: &str = r##"import { Button as Go, Stack } from '@kit';
import * as React from 'react';
import type { ReactNode } from 'react';

const palette = { card: { background: '#fff', 'border-color': dark ? '#000' : '#eee' } };
type Tone = 'loud' | 'quiet';

export default function Card({ gap = 13, tone = 'quiet' as Tone }) {
  const Tag = 'section';
  return (
    <Stack style={{ gap: wide && 24, padding: gap * 2, border: `1px solid ${line}` }}>
      <>
        <Go title="Send" onClick={() => track('sent')}>#123</Go>
        {tone ? 'Loud' : 'Quiet'}
      </>
      <Tag />
      <Missing icon={<svg fill="#abc" />} />
    </Stack>
  );
}
"##;

fn find(literals: &[Literal], value: Value) -> &Literal {
    literals.iter().find(|l| l.value == value).unwrap_or_else(|| panic!("no {value}"))
}

#[test]
fn values_come_with_the_names_they_are_given_under() {
    let reading = read("card.tsx", SOURCE).unwrap();
    let at = |value: Value| {
        let l = find(&reading.literals, value);
        (l.path.join("."), l.whole, l.element.as_deref().unwrap_or_default())
    };
    assert_eq!(at(json!("#fff")), ("palette.card.background".into(), true, ""));
    assert_eq!(at(json!("#000")), ("palette.card.border-color".into(), true, ""));
    assert_eq!(at(json!("#eee")), ("palette.card.border-color".into(), true, ""));
    assert_eq!(at(json!(13)), ("gap".into(), true, ""));
    assert_eq!(at(json!(24)), ("style.gap".into(), true, "Card/Stack"));
    assert_eq!(at(json!(2)), ("style.padding".into(), false, "Card/Stack"));
    assert_eq!(at(json!("1px solid ${}")), ("style.border".into(), false, "Card/Stack"));
    assert_eq!(at(json!("Send")), ("title".into(), true, "Card/Stack/Go"));
    assert_eq!(at(json!("sent")), ("onClick".into(), false, "Card/Stack/Go"));
    assert_eq!(at(json!("Loud")), (String::new(), true, "Card/Stack"));
    assert_eq!(at(json!("#abc")).0, "fill");
    let place = find(&reading.literals, json!("#fff"));
    assert_eq!((place.line, place.column), (5, 39));
}

#[test]
fn types_modules_and_words_are_not_values() {
    let reading = read("card.tsx", SOURCE).unwrap();
    for absent in ["loud", "@kit", "react", "#123"] {
        assert!(reading.literals.iter().all(|l| l.value != absent), "{absent}");
    }
}

#[test]
fn names_and_imports_say_where_a_component_comes_from() {
    let reading = read("card.tsx", SOURCE).unwrap();
    for name in ["Go", "Stack", "React", "Tag", "gap", "tone", "Card", "palette"] {
        assert!(reading.names.contains(name), "{name}");
    }
    assert!(!reading.names.contains("Missing"));
    assert!(!reading.names.contains("Button"));

    let imports: Vec<_> = reading
        .imports
        .iter()
        .map(|i| {
            let names: Vec<_> = i.names.iter().map(|n| (&*n.name, &*n.local)).collect();
            (i.from.as_deref().unwrap(), names)
        })
        .collect();
    assert_eq!(
        imports,
        [("@kit", vec![("Button", "Go"), ("Stack", "Stack")]), ("react", vec![("*", "React")])]
    );
}

#[test]
fn styles_are_the_names_a_style_comes_from() {
    let styles = |style: &str| {
        let source = format!("export default () => <p title={{other}} style={{{style}}} />;");
        read("a.tsx", &source).unwrap().styles.into_iter().collect::<Vec<_>>()
    };
    assert_eq!(styles("card"), ["card"]);
    assert_eq!(styles("(order.late || old) ? (late) : looks[tone].card"), ["late", "looks"]);
    assert_eq!(styles("given?.style ?? (wide && card as Style)"), ["card", "given"]);
    assert_eq!(styles("{ ...card, ...(wide && row), color: brand[500] }"), ["card", "row"]);
    assert_eq!(styles("{ a: card!, row }[tone]"), ["card", "row"]);
    assert_eq!(styles("{ ...looks[tone]! }"), ["looks"]);
    assert_eq!(styles("{ color: 'red' }"), [] as [&str; 0]);
}

#[test]
fn broken_code_comes_back_as_diagnostics() {
    assert_eq!(read("card.tsx", "const a = <p>").unwrap_err().0[0].line, 1);
}

/// Each value with its path and whether it is whole, as `path=value` or `path~value`.
fn listed(source: &str) -> Vec<String> {
    let show = |l: Literal| {
        let value = l.value.as_str().map_or_else(|| l.value.to_string(), str::to_string);
        format!("{}{}{value}", l.path.join("."), if l.whole { "=" } else { "~" })
    };
    read("a.tsx", source).unwrap().literals.into_iter().map(show).collect()
}

#[test]
fn every_way_to_give_a_value_keeps_its_name() {
    for (source, expected) in [
        ("const box = css`color: #f00; gap: ${g}`;", vec!["box~color: #f00; gap: ${}"]),
        ("const brand = { 50: '#eef', [x]: 1 };", vec!["brand.50=#eef", "brand.[…]=1"]),
        (
            "function A({ background: bg = '#fff', gap = 4 }, size = 2) {}",
            vec!["background=#fff", "gap=4", "size=2"],
        ),
        ("s['color'] = '#fff'; s.gap += 3;", vec!["~color", "color=#fff", "gap~3"]),
        ("({ gap = 13 } = props);", vec!["gap=13"]),
        ("const t = { a() { return '#f00' }, get b() { return 1 } };", vec!["t.a~#f00", "t.b~1"]),
        ("enum Tone { Brand = '#f00' }", vec!["Brand=#f00"]),
        ("class A { background = '#fff'; #gap = 4 }", vec!["background=#fff", "gap=4"]),
    ] {
        assert_eq!(listed(source), expected, "{source}");
    }
}

#[test]
fn only_what_is_there_when_the_code_runs_is_a_name() {
    let source = "import type { A } from 'a'; import { type B, C } from 'a'; import D = C.D;
        namespace E { export const F = 1 } let g: (h: number) => void;";
    let names: Vec<_> = read("a.tsx", source).unwrap().names.into_iter().collect();
    assert_eq!(names, ["C", "D", "E", "F", "g"]);
}

#[test]
fn a_long_line_of_values_is_read_quickly_and_placed_right() {
    let source = format!("// é\nconst é = [{}7];", "0,".repeat(100_000));
    let started = std::time::Instant::now();
    let last = read("a.tsx", &source).unwrap().literals.pop().unwrap();
    assert_eq!((last.line, last.column), (2, 12 + 200_000));
    assert!(started.elapsed().as_secs() < 20);
}
