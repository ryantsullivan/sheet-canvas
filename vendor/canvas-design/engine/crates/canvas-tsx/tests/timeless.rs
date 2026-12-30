use canvas_tsx::{Severity, timeless};

/// The lines and columns that are found, with the first words of what is said.
fn found(source: &str) -> Vec<(usize, usize, String)> {
    let all = timeless("scene.tsx", source).expect("parses");
    assert!(all.iter().all(|it| it.severity == Severity::Warning && it.file == "scene.tsx"));
    let words = |text: &str| text.split(' ').take(2).collect::<Vec<_>>().join(" ");
    all.iter().map(|it| (it.line, it.column, words(&it.message))).collect()
}

fn says(source: &str) -> Vec<String> {
    found(source).into_iter().map(|(.., words)| words).collect()
}

#[test]
fn finds_what_a_frame_cannot_depend_on() {
    let source = "const start = Date.now();
export default function Scene() {
  setTimeout(() => {}, 10);
  return <text x={Math.random() * 10}>{new Date().getFullYear()}</text>;
}";
    let expected = [(1, 15, "A scene"), (3, 3, "Nothing can"), (4, 19, "Random numbers")];
    let expected = expected.into_iter().chain([(4, 40, "A scene")]);
    assert_eq!(found(source), expected.map(|(l, c, w)| (l, c, w.into())).collect::<Vec<_>>());
}

#[test]
fn finds_every_way_to_say_it() {
    for (code, count) in [
        ("window.Math.random()", 1),
        ("globalThis['Math']['random']()", 1),
        ("(Math as any).random()", 1),
        ("const { random } = Math; random()", 1),
        ("const { random: r, round } = window.Math; const { now } = performance;", 2),
        ("const { Math: { random }, setTimeout: wait } = globalThis;", 2),
        ("Math?.random()", 1),
        ("window?.Math.random(); window?.Math?.random?.()", 2),
        ("<image href=\"https://pictures.example/a.png\" />", 1),
        ("<video src={'//films.example/a.mp4'} />", 1),
        ("<img src={`http://pictures.example/${1}.png`} />", 1),
        ("<img src={'https://pictures.example/' + 1} />", 1),
        ("import x from 'https://code.example/x.js'; import('https://code.example/y.js');", 2),
        ("export { x } from 'https://code.example/x.js'; export * from '//code.example/y.js';", 2),
        ("const f = () => Math.random() + D.now(); const { Math, Date: D } = window;", 2),
        ("const M = Math; const w = window; M.random(); w.fetch('a'); new w.Date();", 3),
        ("const { random } = (Math as { random: typeof setTimeout });", 1),
        ("[1].map(Math.random)", 1),
        ("Date()", 1),
        ("new Date", 1),
        ("performance.now()", 1),
        ("window.performance.now()", 1),
        ("window.setInterval(() => {}, 1)", 1),
        ("window.requestAnimationFrame?.(() => {})", 1),
        ("crypto.randomUUID()", 1),
        ("fetch('data.json').then(() => setTimeout(() => {}))", 2),
    ] {
        assert_eq!(says(code).len(), count, "{code}: {:?}", says(code));
    }
}

#[test]
fn leaves_what_is_the_scenes_own() {
    for code in [
        "import { random } from '@motion'; random(3)();",
        "const Math = { random: () => 4 }; Math.random();",
        "function f(setTimeout: () => void) { setTimeout(); }",
        "const fetch = 1; const x = { fetch, setTimeout: 2 }; x.setTimeout; x.fetch;",
        "new Date('2020-01-01').getTime(); new Date(2020, 1); Date.UTC(2020, 1);",
        "const { round } = Math; const { random } = { random: 1 }; const { Text } = window;",
        "import a from './a.png'; <image href={a} />; <use href=\"#a\" />; 'https://a.example';",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" />;",
        "<a href=\"https://shop.example\">Shop</a>; const a = 1; export { a };",
        "let s: WebSocket | null = null; type W = ReturnType<typeof setTimeout>;",
        "interface Own extends WebSocket {} class Mine implements WebSocket {}",
        "const { Math } = { Math: { random: () => 1 } }; Math.random();",
        "Math.round(1.5); clock.now(); type T = Date; let d: Date | null = null;",
        "export default () => <text data-x=\"Math.random()\">Date.now()</text>;",
    ] {
        assert_eq!(says(code), Vec::<String>::new(), "{code}");
    }
    assert!(timeless("scene.tsx", "const = 1").is_err());
}
