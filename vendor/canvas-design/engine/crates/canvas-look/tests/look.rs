//! Draws small designs in a child process, as a canvas does, and looks at the pixels.

use std::time::{Duration, Instant};

use canvas_look::{
    Align, Artboard, Gradient, Is, Look, LookError, Part, Picture, Renderer, Run, Shadow,
};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];
const WHITE: [u8; 3] = [255, 255, 255];

fn renderer() -> Renderer {
    Renderer {
        program: env!("CARGO_BIN_EXE_canvas-look").into(),
        timeout: Duration::from_secs(60),
        ..Renderer::default()
    }
}

/// A design of 100 by 100. `h` makes elements, and React's hooks are at hand.
fn design(body: &str) -> Artboard {
    Artboard {
        code: format!(
            "import {{ createElement as h, useState, useEffect, useLayoutEffect, useRef }} from \
             'react';\nimport {{ createPortal }} from 'react-dom';\n{body}"
        ),
        css: "body { margin: 0; font: 16px Inter } .red { background: red } .green { background: \
              green } .box { width: 50px; height: 50px }"
            .into(),
        width: 100,
        height: 100,
        ..Artboard::default()
    }
}

fn draw(artboard: &Artboard) -> Picture {
    let picture = renderer().draw(artboard).expect("a picture");
    assert_eq!(picture.errors, Vec::<String>::new());
    picture
}

struct Pixels {
    width: usize,
    data: Vec<[u8; 3]>,
}

impl Pixels {
    fn of(picture: &Picture) -> Self {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(&picture.png));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().expect("a PNG");
        let mut bytes = vec![0; reader.output_buffer_size().expect("a size")];
        let info = reader.next_frame(&mut bytes).expect("pixels");
        assert_eq!((info.width, info.height), (picture.width, picture.height));
        let size = info.color_type.samples();
        let data = bytes.chunks(size).map(|p| [p[0], p[1], p[2]]).collect();
        Self { width: info.width as usize, data }
    }
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        self.data[y * self.width + x]
    }
    fn count(&self, test: impl Fn([u8; 3]) -> bool) -> usize {
        self.data.iter().filter(|pixel| test(**pixel)).count()
    }
}

fn pixels(artboard: &Artboard) -> Pixels {
    Pixels::of(&draw(artboard))
}

#[test]
fn draws_state_effects_portals_and_measured_layout() {
    // The left box turns green in an effect, after a timer. The right one is in a portal, placed with
    // a measurement of the left one.
    let drawn = pixels(&design(
        "export default function Board() {
           const [ready, set] = useState(false), [left, move] = useState(0), box = useRef();
           useEffect(() => { const id = setTimeout(() => set(true), 300); return () => clearTimeout(id) }, []);
           useLayoutEffect(() => move(box.current.getBoundingClientRect().right), []);
           return h('main', null,
             h('div', { ref: box, className: `box ${ready ? 'green' : 'red'}` }),
             createPortal(h('div', { className: 'box red', style: { position: 'absolute', top: 0, left } }), document.body));
         }",
    ));
    assert_eq!(drawn.at(25, 25), GREEN);
    assert_eq!(drawn.at(75, 25), RED);
    assert_eq!(drawn.at(25, 75), WHITE);
}

#[test]
fn measures_again_after_every_kind_of_change() {
    let picture = renderer()
        .draw(&design(
            "export default () => { const box = useRef(); useLayoutEffect(() => {
               const el = box.current, seen = [], look = () => seen.push(Math.round(el.getBoundingClientRect().width));
               look(); el.style.width = '20px'; look(); el.style.setProperty('width', '30px'); look();
               el.setAttribute('style', 'width: 40px'); look(); el.className = 'box'; el.removeAttribute('style'); look();
               el.className = ''; el.style.float = 'left'; el.textContent = 'M'; const one = el.offsetWidth;
               el.firstChild.data = 'MM'; seen.push(el.offsetWidth > one);
               el.firstChild.nodeValue = 'M'; seen.push(el.offsetWidth === one);
               reportError(seen.join());
             }, []); return h('div', { ref: box }) }",
        ))
        .expect("a picture");
    assert_eq!(picture.errors, ["100,20,30,40,50,true,true"]);
}

#[test]
fn uses_modules_props_attributes_scale_and_the_colour_scheme() {
    let mut artboard = design(
        "import { Box } from '@kit';
         export default ({ kind }) => h(Box, { kind, dark: matchMedia('(prefers-color-scheme: dark)').matches });",
    );
    artboard.modules.insert(
        "@kit".into(),
        "import { jsx } from 'react/jsx-runtime';
         export const Box = ({ kind, dark }) => jsx('div', { className: `box ${dark ? kind : 'red'}` });"
            .into(),
    );
    artboard.css += "[data-theme=dark] body { background: red }";
    artboard.attributes.insert("data-theme".into(), "dark".into());
    artboard.props = serde_json::json!({ "kind": "green" });
    (artboard.dark, artboard.scale) = (true, 2.0);
    let picture = draw(&artboard);
    assert_eq!((picture.width, picture.height), (200, 200));
    let drawn = Pixels::of(&picture);
    assert_eq!(drawn.at(99, 99), GREEN);
    assert_eq!(drawn.at(150, 150), RED);
}

#[test]
fn draws_all_of_a_tall_design_when_asked() {
    let mut artboard = design("export default () => h('div', { style: { height: 250 } });");
    assert_eq!(draw(&artboard).height, 100);
    artboard.whole = true;
    assert_eq!(draw(&artboard).height, 250);
}

#[test]
fn reads_images_and_icons() {
    let mut artboard = design(
        "import photo from '../assets/photo.webp';
         export default () => h('div', { style: { display: 'flex' } },
           h('img', { src: photo, width: 50, height: 50 }),
           h('svg', { width: 50, height: 50, fill: 'green', dangerouslySetInnerHTML:
             { __html: '<rect width=\"50\" height=\"20\"/><rect y=\"30\" width=\"50\" height=\"20\"/>' } }));",
    );
    let mut webp = Vec::new();
    image_webp::WebPEncoder::new(&mut webp)
        .encode(&RED.repeat(4), 2, 2, image_webp::ColorType::Rgb8)
        .expect("a WebP");
    artboard.assets.insert("../assets/photo.webp".into(), webp);
    let drawn = pixels(&artboard);
    assert_eq!(drawn.at(25, 25), RED);
    assert_eq!((drawn.at(75, 10), drawn.at(75, 25), drawn.at(75, 40)), (GREEN, WHITE, GREEN));
}

#[test]
fn draws_the_state_of_controls() {
    let css = "input, textarea, select { display: block; border: 0; margin: 0; padding: 0; width: \
               100px; height: 40px; color: green } ::placeholder { color: red }";
    let control = |control: &str| {
        let mut artboard = design(&format!("export default () => h({control});"));
        artboard.css += css;
        pixels(&artboard)
    };
    let red = |drawn: &Pixels| drawn.count(|[r, g, _]| r > 200 && g < 90);
    let green = |drawn: &Pixels| drawn.count(|[r, g, _]| r < 90 && g > 100);
    for name in ["input", "textarea"] {
        let empty = control(&format!("'{name}', {{ placeholder: 'MMMM' }}"));
        assert!(red(&empty) > 50 && green(&empty) == 0, "{name} placeholder");
        let full = control(&format!("'{name}', {{ placeholder: 'M', defaultValue: 'MMMM' }}"));
        assert!(green(&full) > 50 && red(&full) == 0, "{name} value");
    }
    let select = control(
        "'select', { defaultValue: 'b' }, h('option', { value: 'a' }, ''), h('option', { value: 'b' }, 'MMMM')",
    );
    assert!(green(&select) > 50, "the chosen option");
    let other = control(
        "'select', { defaultValue: 'a' }, h('option', { value: 'a' }, ''), h('option', { value: 'b' }, 'MMMM')",
    );
    assert_eq!(green(&other), 0, "an option that is not chosen");
}

#[test]
fn draws_native_controls() {
    let blue = |drawn: &Pixels| drawn.count(|[r, g, b]| r < 60 && g > 90 && b > 200);
    let native = |props: &str| {
        blue(&pixels(&design(&format!("export default () => h('input', {{ {props} }});"))))
    };
    for kind in ["checkbox", "radio"] {
        assert!(native(&format!("type: '{kind}', defaultChecked: true")) > 20, "{kind}");
        assert_eq!(native(&format!("type: '{kind}'")), 0, "{kind} that is off");
    }
    let low = native("type: 'range', defaultValue: 10");
    assert!(low > 50 && native("type: 'range', defaultValue: 60") > low + 50, "range");
}

#[test]
fn draws_the_focus_ring() {
    let mut artboard = design(
        "export default () => { const r = useRef(); useEffect(() => r.current.focus(), []);
           return h('button', { ref: r, className: 'box' }) }",
    );
    artboard.css += "button { border: 0; padding: 0 } button:focus-visible { background: green }";
    assert_eq!(pixels(&artboard).at(25, 25), GREEN);
}

#[test]
fn says_what_it_could_not_draw() {
    let mut artboard = design(
        "export default () => h('div', null, h('canvas'), h('img', { src: 'https://img.example/a.png' }), '\u{10fffd}',
           new Intl.NumberFormat('de-DE').format(1));",
    );
    artboard.css += "div { writing-mode: vertical-rl }";
    let picture = draw(&artboard);
    let missing = picture.missing.join("\n");
    for part in ["<canvas>", "https://img.example/a.png", "\u{10fffd}", "de-DE", "The layout of"] {
        assert!(missing.contains(part), "{part} is not in: {missing}");
    }
    assert_eq!(picture.styles, ["writing-mode: vertical-rl"]);
}

#[test]
fn speaks_only_of_styles_that_something_on_the_page_has() {
    let mut artboard = design(
        "export default () => h('div', null,
           h('p', { className: 'a over' }, 'Taken back'), h('p', { className: 'a' }, 'Day pass'),
           h('p', { style: { borderColor: 'wrong(2)' } }, 'For a day'), h('i', { className: 'gone a' }));",
    );
    artboard.css += ".unused { box-shadow: wrong(1) } .a { background-color: wrong(1) }
        .over { background: none } .gone { display: none } @keyframes x { to { filter: wrong(1) } }";
    let picture = draw(&artboard);
    assert_eq!(
        picture.missing,
        [
            "The background of \"Day pass\" may look different.",
            "The border of \"For a day\" may look different."
        ]
    );
    assert_eq!(picture.styles, ["background-color: wrong(1)", "border-color: wrong(2)"]);
}

#[test]
fn draws_a_mix_with_the_colour_of_the_text() {
    let half = |[red, green, blue]: [u8; 3]| {
        red == 255 && green.abs_diff(128) < 2 && blue.abs_diff(128) < 2
    };
    let mut artboard = design(
        "export default () => [h('div', { key: 1, className: 'mix' }),
           h('div', { key: 2, className: 'box', style: { color: 'red', transform: 'translate(100%)',
             backgroundColor: 'color-mix(in srgb, currentColor 50%, white)' } })];",
    );
    // The top is said after the mix, so it stays as it is said.
    artboard.css += "@layer kit { .mix { box-sizing: border-box; color: red; width: 30px; height: 30px; border: 10px solid;
        background: color-mix(in srgb, currentColor 50%, white);
        border-color: color-mix(in srgb, currentColor 50%, white); border-top-color: currentColor } }";
    let picture = draw(&artboard);
    assert_eq!(picture.missing, [""; 0]);
    let pixels = Pixels::of(&picture);
    assert_eq!(pixels.at(15, 5), RED);
    for (x, y) in [(15, 15), (15, 25), (75, 55)] {
        assert!(half(pixels.at(x, y)), "{x} {y}: {:?}", pixels.at(x, y));
    }
    assert_eq!(pixels.at(25, 55), WHITE);
}

#[test]
fn a_picture_written_in_a_style_keeps_its_shifts() {
    let artboard = design(
        r##"export default () => h('div', { style: { width: 40, height: 40, backgroundImage:
             `url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='40' height='40'%3E%3Cg transform='translate(20)'%3E%3Crect width='20' height='40' fill='red'/%3E%3C/g%3E%3C/svg%3E")` } })"##,
    );
    let pixels = Pixels::of(&draw(&artboard));
    assert_eq!(pixels.at(30, 20), RED);
    assert_ne!(pixels.at(10, 20), RED);
}

#[test]
fn explains_a_design_that_does_not_run() {
    let why = |code: &str| match renderer().draw(&design(code)) {
        Err(LookError::Design(why)) => why,
        other => panic!("{code} gave {other:?}"),
    };
    assert!(why("export default () => { throw new Error('no vendor') };").contains("no vendor"));
    assert!(why("export default () => nothing.here;").contains("nothing"));
    assert!(why("export const Board = 1;").contains("default export"));
    assert!(why("import x from 'left-pad'; export default x;").contains("left-pad"));
    assert!(why("import { Nope } from 'react'; export default Nope;").contains("Nope"));
    assert!(!why("export default () => {").is_empty());
    assert!(!why("const f = () => f(); export default f;").is_empty());
}

#[test]
fn carries_on_after_an_error_in_an_effect_boundary() {
    let picture = renderer()
        .draw(&design(
            "export default () => { useEffect(() => { setTimeout(() => { throw new Error('late') }) }, []);
               return h('div', { className: 'box red' }) }",
        ))
        .expect("a picture");
    assert_eq!(picture.errors, ["late"]);
    assert_eq!(Pixels::of(&picture).at(25, 25), RED);
}

#[test]
fn stops_a_design_that_never_ends_or_takes_all_the_memory() {
    let quick = Renderer { timeout: Duration::from_secs(4), ..renderer() };
    let started = Instant::now();
    let endless = quick.draw(&design("export default () => { for (;;); };"));
    assert_eq!(endless.unwrap_err(), LookError::TimedOut(quick.timeout));
    assert!(started.elapsed() < Duration::from_secs(8));

    let small = Renderer { memory: 1 << 30, ..renderer() };
    let greedy = small.draw(&design(
        "export default () => { const all = []; for (;;) all.push(new ArrayBuffer(1e8)); };",
    ));
    assert!(matches!(greedy, Err(LookError::Stopped | LookError::Design(_))), "{greedy:?}");
}

#[test]
fn gives_a_design_nothing_of_this_machine() {
    // Values a design can reach, and an image that names a file.
    let path = std::env::temp_dir().join(format!("canvas-look-{}.svg", std::process::id()));
    std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"><rect width="50" height="50" fill="red"/></svg>"#)
        .expect("a file");
    let file = path.display().to_string().replace('\\', "/");
    let mut artboard = design(&format!(
        "const found = ['require', 'XMLHttpRequest', 'WebSocket', 'Deno', 'Bun'].filter((k) => k in globalThis);
         if (found.length || Object.keys(process.env).join() !== 'NODE_ENV') throw new Error('found ' + found);
         export default () => h('div', {{ className: 'box file' }}, h('img', {{ src: 'file://{file}' }}), h('img', {{ src: '{file}' }}),
           h('svg', {{ width: 50, height: 50 }}, h('image', {{ href: '{file}', width: 50, height: 50 }})));"
    ));
    artboard.css += &format!(".file {{ background: url('file://{file}') }}");
    let red = pixels(&artboard).count(|pixel| pixel == RED);
    std::fs::remove_file(&path).expect("the file");
    assert_eq!(red, 0);
}

#[test]
fn refuses_pictures_that_are_too_large() {
    let size = |width, height, scale| {
        renderer().draw(&Artboard { width, height, scale, ..design("export default () => null;") })
    };
    for (width, height, scale) in
        [(0, 10, 1.0), (10, 10, 0.0), (10, 10, f32::NAN), (20_000, 10, 1.0), (9_000, 9_000, 1.0)]
    {
        assert!(matches!(size(width, height, scale), Err(LookError::Size(_))), "{width}×{height}");
    }
}

/// What a design finds out while it runs, as it reports it.
fn learns(code: &str) -> String {
    let artboard = Artboard { width: 200, height: 200, ..design(code) };
    let picture = renderer().draw(&artboard).expect("a picture");
    picture.errors.join("; ")
}

#[test]
fn measures_the_right_element_as_drawn() {
    let code = "const place = (el) => { const r = el.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join(' ') };
         export default () => { const main = useRef(); useLayoutEffect(() => {
             const all = Object.fromEntries([...main.current.querySelectorAll('[id]')].map((el) => [el.id, place(el)]));
             const turned = main.current.querySelector('#turned');
             reportError([all.gone, all.box, all.last, all.turned, turned.offsetWidth].join());
             const [a, b] = [...main.current.querySelectorAll('b, i')].map((el) => el.getBoundingClientRect());
             reportError([a.left > 20, a.width > 20, b.left > a.right, b.width > 5, a.top >= 80, a.height > 10].join());
           }, []);
           return h('main', { ref: main },
             h('div', { id: 'gone', style: { display: 'none' } }), h('div', { id: 'box', className: 'box', style: { marginLeft: 20 } }), 'text',
             h('div', { id: 'last', style: { width: 30, height: 10 } }), h('p', { style: { margin: 0 } }, 'some ', h('b', null, 'bold'), ' ', h('i', null, 'it')),
             h('div', { id: 'turned', className: 'box', style: { transform: 'scale(2)', transformOrigin: '0 0' } })) }";
    let mut artboard = Artboard { width: 200, height: 200, scale: 2.0, ..design(code) };
    artboard.css += "main { line-height: 20px } main::before { content: 'before'; display: block; height: 20px }";
    let picture = renderer().draw(&artboard).expect("a picture");
    assert_eq!(
        picture.errors,
        ["0 0 0 0,20 20 50 50,0 90 30 10,0 120 100 100,50", "true,true,true,true,true,true"]
    );
}

#[test]
fn keeps_time_as_a_browser_does() {
    let seen = learns(
        "export default () => { useEffect(() => {
             const start = Date.now(), clock = performance.now(); let n = 0, slow = 0;
             const id = setInterval(() => { if (++n === 3) clearInterval(id) }, 10);
             const all = setInterval(() => slow++, 100);
             const never = setTimeout(() => reportError('cancelled'), 5); setTimeout(() => clearTimeout(never), 1);
             setTimeout(() => { reportError([n, slow, Date.now() - start, Math.round(performance.now() - clock)].join()) }, 1550);
           }, []); return h('div') }",
    );
    assert_eq!(seen, "3,15,1550,1550");
}

#[test]
fn has_what_designs_ask_of_a_browser() {
    let seen = learns(
        "export default () => { const [s, set] = useState(''), box = useRef(), dialog = useRef(); useEffect(() => {
             fetch('/api').then((r) => r.json()).catch(() => set('offline'));
             dialog.current.showModal(); box.current.focus(); dialog.current.parentNode.focus();
             const css = getComputedStyle(box.current), wide = (q) => matchMedia(q).matches;
             reportError([typeof crypto.randomUUID(), new URL('../b?x=1', 'https://a.example/p/q').href, new URLSearchParams('a=1').get('a'),
               box.current.matches(':focus-visible'), box.current.closest(':focus-within') === box.current, dialog.current.open,
               css.getPropertyValue('--brand'), css.color, css.fontSize,
               wide('(width < 100px)'), wide('(100px <= width <= 300px) and (min-height: 10px)'), wide('not print'), wide('(made-up)'),
               structuredClone(new Map([[1, new Date(5)]])).get(1).getTime(), [...new Intl.Segmenter('en').segment('ab')].length].join('|'));
           }, []); useEffect(() => { if (s) reportError(s) }, [s]);
           return h('div', null, h('button', { ref: box, style: { '--brand': '#f00', color: 'red', fontSize: 20 } }), h('dialog', { ref: dialog }, h('input', { autoFocus: true }))) }",
    );
    assert_eq!(
        seen,
        "string|https://a.example/b?x=1|1|true|true|true|#f00|rgb(255, 0, 0)|20px|false|true|true|false|5|2; offline"
    );
}

#[test]
fn applies_styles_a_design_writes_itself() {
    let mut artboard = design(
        "export default () => { const style = useRef(); useLayoutEffect(() => { style.current.sheet.insertRule('.b { background: green }', 0) }, []);
           return h('div', null, h('style', { ref: style }, '.a { background: red }'), h('div', { className: 'box a' }), h('div', { className: 'box b' })) }",
    );
    artboard.css += "body { background: rgb(0, 0, 255); margin: 0 8px }";
    let drawn = pixels(&artboard);
    assert_eq!((drawn.at(30, 25), drawn.at(30, 75)), (RED, GREEN));
    // The body's colour reaches past its margin.
    assert_eq!((drawn.at(2, 2), drawn.at(70, 50)), ([0, 0, 255], [0, 0, 255]));
}

#[test]
fn leaves_out_what_a_browser_hides() {
    let drawn = pixels(&design(
        "const red = { className: 'box red' };
         export default () => h('div', null, h('div', { ...red, hidden: true }), h('dialog', null, h('div', red)),
           h('details', null, h('summary', null, ''), h('div', red)), h('div', { popover: 'auto', ...red }))",
    ));
    assert_eq!(drawn.count(|pixel| pixel == RED), 0);
}

#[test]
fn draws_every_kind_of_input() {
    // One picture with all of them, each on its own line, so an empty line is one that is missing.
    let kinds = [
        "type: 'submit', value: 'Send'",
        "type: 'date', defaultValue: '2026-03-05'",
        "type: 'time'",
        "type: 'password', defaultValue: 'secret'",
        "type: 'number', defaultValue: 12",
        "type: 'file'",
        "type: 'color', defaultValue: '#ff0000'",
    ];
    let inputs = kinds.map(|props| format!("h('input', {{ {props} }})")).join(", ");
    let mut artboard = design(&format!(
        "export default () => h('main', null, {inputs}, h('progress', {{ value: 0.5 }}), h('i'));"
    ));
    artboard.css += "main > * { display: block; height: 20px; margin: 0; border: 0; padding: 0 } input[type=submit] { background: red }";
    (artboard.width, artboard.height) = (200, 180);
    let drawn = pixels(&artboard);
    for line in 0..9 {
        let marks = (line * 20..line * 20 + 20)
            .flat_map(|y| (0..200).map(move |x| (x, y)))
            .filter(|(x, y)| drawn.at(*x, *y).iter().any(|level| *level < 120))
            .count();
        assert_eq!(marks > 20, line < 8, "line {line} has {marks}");
    }
    assert_eq!(drawn.at(1, 1), RED, "a selector for the type still matches");
}

#[test]
fn a_whole_picture_ends_where_the_design_does() {
    let height = |css: &str, scale: f32| {
        let mut artboard = design(
            "export default () => h('div', { className: 'list' }, h('div', { style: { height: 250 } }));",
        );
        artboard.css = css.into();
        (artboard.whole, artboard.scale) = (true, scale);
        draw(&artboard).height
    };
    assert_eq!(height("body { margin: 0 }", 2.0), 500);
    assert_eq!(height(".list { height: 50px; overflow: auto }", 1.0), 100);
}

#[test]
fn a_whole_picture_keeps_the_frame_that_vh_is_of() {
    let mut artboard = design(
        "export default () => h('div', null, h('div', { className: 'red', style: { height: '100vh' } }), \
         h('div', { className: 'green', style: { height: 150 } }));",
    );
    artboard.whole = true;
    let picture = draw(&artboard);
    assert_eq!(picture.height, 250);
    let drawn = Pixels::of(&picture);
    assert_eq!([99, 101, 249].map(|y| drawn.at(50, y)), [RED, GREEN, GREEN]);
}

#[test]
fn a_whole_picture_is_filled_by_the_page_behind_it() {
    for css in [
        "body { height: 100vh; background: green }",
        "body { height: 100vh; background: linear-gradient(green, green) }",
        "html, body { height: 100% } body { background: linear-gradient(green, green) }",
        "html { background: green } body { margin: 20px 0; min-height: 0 }",
        "html { background: green }",
        "html { height: 100vh; background: linear-gradient(green, green) }",
        "html, body { height: 100vh; min-height: 0 } html { background: green }",
    ] {
        let mut artboard = design("export default () => h('div', { style: { height: 250 } });");
        artboard.css += css;
        artboard.whole = true;
        let drawn = pixels(&artboard);
        assert_eq!([50, 150, 249].map(|y| drawn.at(50, y)), [GREEN; 3], "{css}");
    }
}

#[test]
fn draws_images_inside_an_svg_and_says_when_it_cannot() {
    let mut artboard = design(
        "import photo from './photo.svg';
         export default () => h('svg', { width: 100, height: 100 }, h('image', { href: photo, width: 50, height: 50 }),
           h('image', { href: 'gone.png' }), h('foreignObject', { width: 9, height: 9 }))",
    );
    let red = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"><rect width="50" height="50" fill="red"/></svg>"#;
    artboard.assets.insert("./photo.svg".into(), red.into());
    let picture = draw(&artboard);
    assert_eq!(Pixels::of(&picture).at(25, 25), RED);
    let missing = picture.missing.join(" ");
    assert!(missing.contains("gone.png") && missing.contains("foreignObject"), "{missing}");
}

#[test]
fn answers_as_a_browser_does_when_asked_twice() {
    let mut artboard = design(
        "import photo from './photo.svg';
         export default () => { const box = useRef(), one = useRef(), two = useRef(), [seen, set] = useState([]);
           useEffect(() => {
             const el = box.current, { style, classList } = el, said = [];
             const width = () => said.push(el.offsetWidth);
             width(); style.width = '30px'; width(); style.setProperty('width', '20px'); width(); classList.add('wide'); width();
             said.push(el.clientWidth);
             one.current.focus(); two.current.focus();
             said.push(document.querySelectorAll(':focus').length); two.current.blur(); said.push(document.activeElement === document.body);
             said.push(new Date(NaN).toLocaleDateString(), new Date(2026, 0, 1, 9).toLocaleTimeString('en', { timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone }));
             said.push(new Intl.NumberFormat('en', { notation: 'compact', minimumFractionDigits: 1 }).format(12345));
             reportError(said.join('|'));
             new ResizeObserver(([{ contentRect, borderBoxSize }]) => reportError(`${contentRect.width} of ${borderBoxSize[0].inlineSize}`)).observe(el);
             const image = new Image(); image.onload = () => reportError(`${image.naturalWidth} by ${image.naturalHeight}`); image.src = photo;
           }, []);
           return h('div', null, h('div', { ref: box, className: 'pad' }), h('button', { ref: one }), h('button', { ref: two }),
             h('img', { src: photo, onLoad: () => reportError('loaded') }), h('img', { src: 'https://a.example/b.png', onError: () => reportError('failed') })) }",
    );
    artboard.css += ".pad { box-sizing: border-box; width: 60px; padding: 0 5px; border: 1px solid } .wide { min-width: 80px }";
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='12' height='8'/>";
    artboard.assets.insert("./photo.svg".into(), svg.into());
    let picture = renderer().draw(&artboard).expect("a picture");
    let mut seen = picture.errors;
    seen.sort();
    assert_eq!(
        seen,
        [
            "12 by 8",
            "60|30|20|80|78|1|true|Invalid Date|9:00:00 AM|12.345K",
            "68 of 80",
            "failed",
            "loaded"
        ]
    );
    let missing = "The image https://a.example/b.png is not one of the design's files.";
    assert_eq!(picture.missing, [missing]);
}

#[test]
fn keeps_a_dialog_readable_on_a_dark_page() {
    let mut artboard = design(
        "export default () => { const dialog = useRef(); useEffect(() => dialog.current.showModal(), []); return h('dialog', { ref: dialog }, 'M') }",
    );
    artboard.css += "body { background: rgb(0, 0, 60); color: white }";
    let drawn = pixels(&artboard);
    assert_eq!(drawn.at(2, 2), [0, 0, 60]);
    assert!(drawn.count(|pixel| pixel == WHITE) > 100);
}

/// What a design is made of, as `parts` has it.
fn parts(artboard: Artboard) -> Vec<Part> {
    draw(&Artboard { parts: true, ..artboard }).parts
}

fn texts(parts: &[Part]) -> Vec<(&Part, Align, &[Run])> {
    let mut found = Vec::new();
    for part in parts {
        if let Is::Text { align, runs } = &part.is {
            found.push((part, *align, runs.as_slice()));
        }
    }
    found
}

#[test]
fn a_picture_says_what_it_is_made_of() {
    let mut artboard = design(
        "export default () => h('main', { 'data-dc-id': 'n0', style: { padding: 10 } },
            h('div', { 'data-dc-id': 'card', className: 'card' },
                h('p', { 'data-dc-id': 'line' }, 'One ', h('b', { 'data-dc-id': 'bold' }, 'two'),
                    h('u', null, ' three'))),
            h('div', { className: 'gradient box' }),
            h('svg', { 'data-dc-id': 'icon', width: 20, height: 20, viewBox: '0 0 2 2' },
                h('path', { d: 'M0 0h2v2z' })));",
    );
    artboard.css += ".card { width: 200px; background: #fff; border: 2px solid #102030; \
        border-radius: 8px; box-shadow: 0 1px 4px rgba(0,0,0,.5); opacity: .5 } \
        p { margin: 0; text-align: center; color: rgb(1,2,3); letter-spacing: 1px } \
        .gradient { background: linear-gradient(red, blue); border-bottom: 1px solid red }";
    (artboard.width, artboard.height, artboard.scale) = (300, 200, 2.0);
    let parts = parts(artboard);

    let named = |name: &str| parts.iter().find(|p| p.element.as_deref() == Some(name)).unwrap();
    let card = named("card");
    assert_eq!(card.area[..3], [10.0, 10.0, 200.0]);
    let half = |rgb: [u8; 3], a: u8| [rgb[0], rgb[1], rgb[2], a];
    let Is::Box(look) = &card.is else { panic!("{card:?}") };
    assert_eq!(look.fill, half([255; 3], 128));
    assert_eq!(look.border, Some((2.0, half([16, 32, 48], 128))));
    assert_eq!((look.radius, look.more), (8.0, false));
    let colour = half([0; 3], 64);
    let shadow = Shadow { right: 0.0, down: 1.0, blur: 4.0, spread: 0.0, colour };
    assert_eq!((look.shadow, card.opacity), (Some(shadow), 0.5));

    let all = texts(&parts);
    let [(text, align, runs)] = all[..] else { panic!("{parts:?}") };
    assert_eq!((text.element.as_deref(), align), (Some("line"), Align::Center));
    assert_eq!((text.area[0], text.area[2]), (12.0, 196.0));
    let words: Vec<_> = runs.iter().map(|r| (r.text.trim(), r.weight, r.underline)).collect();
    assert_eq!(words, [("One", 400.0, false), ("two", 700.0, false), ("three", 400.0, true)]);
    assert_eq!((runs[1].size, runs[1].spacing), (16.0, 1.0));
    assert_eq!(runs[1].colour, half([1, 2, 3], 128));
    assert!(runs[0].area[0] + runs[0].area[2] <= runs[1].area[0] + 0.5, "{runs:?}");
    assert!(runs[0].family.starts_with("Inter"));

    let more = |part: &&Part| matches!(&part.is, Is::Box(look) if look.more);
    assert_eq!(parts.iter().filter(more).count(), 0);
    let gradient = parts.iter().find_map(|part| match &part.is {
        Is::Box(look) if look.gradient.is_some() => Some(look),
        _ => None,
    });
    let look = gradient.unwrap();
    let Some(Gradient { to, stops }) = &look.gradient else { unreachable!() };
    assert_eq!((*to, stops.len()), ([0.0, 1.0], 2));
    assert_eq!((stops[0].0, stops[1].0), (0.0, 1.0));
    assert_eq!(stops[0].1[..3], [255, 0, 0]);
    let [None, None, Some((1.0, colour)), None] = look.sides.unwrap() else { panic!("{look:?}") };
    assert_eq!((look.border, &colour[..3]), (None, &[255, 0, 0][..]));
    assert_eq!(named("icon").is, Is::Picture);
}

#[test]
fn parts_leave_out_what_cannot_be_seen() {
    let parts = parts(design(
        "export default () => h('div', null,
            h('div', { style: { height: 20, overflow: 'hidden' } },
                h('p', { style: { margin: 0, height: 30 } }, 'cut'),
                h('p', null, 'below')),
            h('p', { style: { visibility: 'hidden' } }, 'hidden'),
            h('p', { style: { position: 'absolute', top: 500 } }, 'far'),
            h('p', { style: { width: 50, marginLeft: 20, transform: 'rotate(10deg)' } }, 'turned'));",
    ));
    let found: Vec<_> = texts(&parts)
        .iter()
        .map(|(p, _, runs)| (runs[0].text.clone(), p.shown == p.area, p.turned))
        .collect();
    assert_eq!(found, [("cut".into(), false, false), ("turned".into(), true, true)]);
    assert_eq!(texts(&parts)[0].0.shown[3], 20.0);
}

#[test]
fn parts_come_in_the_order_they_are_painted() {
    let artboard = design(
        "const at = (name, style) => h('i', { 'data-dc-id': name, style: {
            position: 'absolute', background: 'red', width: 9, height: 9, top: 0, left: 0, ...style } });
        export default () => h('div', { style: { position: 'relative', zIndex: 0 } },
            at('top', { zIndex: 3 }), at('under', { zIndex: -1 }), at('over'),
            h('p', { 'data-dc-id': 'text', style: { margin: 0 } }, 'text'),
            h('div', { style: { position: 'relative' } }, at('higher', { zIndex: 4 })),
            at('gone', { opacity: 0 }));",
    );
    let order: Vec<_> = parts(artboard).into_iter().filter_map(|part| part.element).collect();
    assert_eq!(order, ["under", "text", "over", "top", "higher"]);

    let artboard = design(
        "const at = (name, style, ...inside) => h('div', { 'data-dc-id': name, style: {
            background: 'red', width: 9, height: 9, ...style } }, ...inside);
        export default () => h('div', null,
            h('div', { style: { display: 'flex' } }, at('first', { zIndex: 1 }), at('second')),
            at('kept', { isolation: 'isolate' }, at('behind', { position: 'relative', zIndex: -1 })),
            at('float', { float: 'left' }), at('beside', { width: 40 }));",
    );
    let order: Vec<_> = parts(artboard).into_iter().filter_map(|part| part.element).collect();
    assert_eq!(order, ["beside", "float", "second", "kept", "behind", "first"]);
}

#[test]
fn what_is_only_for_a_screen_reader_is_no_part() {
    let mut artboard = design(
        "export default () => h('main', null, 'Seen', h('p', { className: 'heard' }, 'Heard'),
            h('p', { className: 'speck' }, 'Speck'), h('p', { className: 'half' }, 'Half'));",
    );
    artboard.css += ".speck.speck { position: absolute; width: 1px; height: 1px; overflow: hidden } \
        p { margin: 0; line-height: 20px; height: 20px; width: 100px } \
        .heard { position: absolute; clip-path: inset(50%); white-space: nowrap; background: red } \
        .half { clip-path: inset(0 0 50% 25%) }";
    let parts = parts(artboard);
    let words: Vec<_> = texts(&parts).iter().map(|(_, _, runs)| runs[0].text.clone()).collect();
    assert_eq!(words, ["Seen", "Half"]);
    let half = parts.iter().rev().find(|part| matches!(part.is, Is::Text { .. })).unwrap();
    assert_eq!((half.shown[3], half.shown[0] - half.area[0]), (10.0, 25.0));
    assert!(
        !parts
            .iter()
            .any(|part| matches!(&part.is, Is::Box(look) if look.fill[..3] == [255, 0, 0]))
    );
}

#[test]
fn words_have_the_colour_their_letters_are_painted_in() {
    let mut artboard = design(
        "export default () => h('main', null, h('h1', null, 'Unseen'), h('p', null, 'Blue'));",
    );
    artboard.css += "h1 { color: red; -webkit-text-fill-color: transparent } \
        p { color: blue; -webkit-text-fill-color: currentcolor }";
    let parts = parts(artboard);
    let colours: Vec<_> = texts(&parts).iter().map(|(_, _, runs)| runs[0].colour).collect();
    assert_eq!((colours[0][3], colours[1]), (0, [0, 0, 255, 255]));
}

#[test]
fn a_box_around_words_is_there_once() {
    let mut artboard = design(
        "export default () => h('main', null, h('button', { className: 'box' }, 'Go'),
            h('a', { className: 'box' }, 'Home'), h('p', { className: 'box' }, 'Text'));",
    );
    artboard.css += ".box { display: inline-flex; background: rgb(1,2,3); padding: 5px; border: 0 } \
        p { margin: 0 }";
    let parts = parts(artboard);
    let boxes = parts.iter().filter(|part| matches!(&part.is, Is::Box(look) if look.fill[0] == 1));
    assert_eq!((boxes.count(), texts(&parts).len()), (3, 3));
}

#[test]
fn what_is_scaled_or_in_a_line_keeps_its_look() {
    let mut artboard = design(
        "export default () => h('main', null,
            h('div', { className: 'large' }, 'Big'),
            h('p', null, 'a ', h('mark', null, 'word'), ' b'),
            h('p', { style: { direction: 'rtl' } }, 'abc'),
            h('hr'));",
    );
    artboard.css += ".large { transform: scale(2); transform-origin: 0 0; width: 40px; border: 1px solid \
        red; border-radius: 4px; box-shadow: 0 0 0 3px blue, 0 8px 9px red } \
        mark { background: rgb(9,9,9); padding: 0 5px; opacity: .5 } hr { outline: 1px solid red; \
        outline-offset: 2px; \
        border: 0; height: 3px }";
    (artboard.width, artboard.height) = (200, 200);
    let parts = parts(artboard);
    let looks: Vec<_> = parts
        .iter()
        .filter_map(|part| match &part.is {
            Is::Box(look) if part.area[2] < 200.0 || look.more => Some((part.area, look)),
            _ => None,
        })
        .collect();
    let find = |yes: &dyn Fn(&Look) -> bool| looks.iter().find(|(_, look)| yes(look)).unwrap();
    let (large, big) = find(&|look| look.border.is_some());
    assert_eq!((large[2], big.border.unwrap().0, big.radius), (80.0, 2.0, 8.0));
    let shadow = big.shadow.unwrap();
    assert_eq!((shadow.down, shadow.blur, shadow.spread), (16.0, 18.0, 0.0));
    let (word, mark) = find(&|look| look.fill[..3] == [9, 9, 9]);
    assert_eq!((mark.fill[3], mark.more), (128, false));
    let outlined: Vec<_> = looks.iter().filter(|(_, look)| look.more).collect();
    assert_eq!((outlined.len(), outlined[0].1.reach, big.reach), (1, 3.0, 34.0));
    let all = texts(&parts);
    let run = |text: &str| {
        let mut runs = all.iter().flat_map(|(_, align, runs)| runs.iter().map(|r| (*align, r)));
        runs.find(|(_, run)| run.text.trim() == text).unwrap()
    };
    assert_eq!(run("Big").1.size, 32.0);
    let (_, marked) = run("word");
    assert_eq!((marked.colour[3], marked.area[0] - word[0]), (128, 5.0));
    assert_eq!(run("abc").0, Align::Right);
}

#[test]
fn an_element_in_a_line_has_a_box_on_each_line() {
    let mut artboard = design(
        "export default () => h('div', { className: 'large' },
            h('p', { 'data-dc-id': 'text' },
                h('mark', { 'data-dc-id': 'one' }, 'aaaa bbbb'), ' ',
                h('mark', { 'data-dc-id': 'two' }, 'c', h('small', null, 'd'))));",
    );
    artboard.css += ".large { transform: scale(2); transform-origin: 0 0; width: 60px } \
        p { margin: 0; font-size: 20px } small { font-size: 8px } \
        mark { background: rgb(9,9,9); padding: 0 5px; border-radius: 3px }";
    (artboard.width, artboard.height) = (200, 300);
    let parts = parts(artboard);
    let boxes = |name: &str| -> Vec<_> {
        let own = parts.iter().filter(|part| part.element.as_deref() == Some(name));
        own.filter_map(|part| match &part.is {
            Is::Box(look) => Some((part.area, look.radius)),
            _ => None,
        })
        .collect()
    };
    let (one, two) = (boxes("one"), boxes("two"));
    assert_eq!((one.len(), two.len()), (2, 1), "{one:?} {two:?}");
    let all = texts(&parts);
    let run = |text: &str| all[0].2.iter().find(|run| run.text.trim() == text).unwrap();
    let (first, last) = (run("aaaa").area, run("bbbb").area);
    // The start of it is on the first line and the end on the last, twice as large.
    assert_eq!((first[0] - one[0].0[0], last[0] - one[1].0[0]), (10.0, 0.0));
    assert!((one[1].0[2] - last[2] - 10.0).abs() < 0.5, "{one:?} {last:?}");
    assert_eq!(two[0].1, 6.0);
    assert!(two[0].0[0] >= one[1].0[0] + one[1].0[2] || two[0].0[1] > one[1].0[1]);
}

#[test]
fn elements_have_places_also_when_they_draw_nothing() {
    let artboard = design(
        "export default () => h('div', null, [1, 2].map((n) =>
            h('div', { key: n, 'data-dc-id': 'row', style: { height: 10 } })));",
    );
    let places = draw(&Artboard { parts: true, ..artboard }).places;
    assert_eq!(places["row"], [[0.0, 0.0, 100.0, 10.0], [0.0, 10.0, 100.0, 10.0]]);
}

#[test]
fn places_are_only_what_shows_of_an_element() {
    let artboard = design(
        "const at = (id, style, ...inside) => h('div', { 'data-dc-id': id, style: { height: 20, ...style } }, ...inside);
        export default () => h('div', null,
            at('list', { height: 30, overflow: 'hidden' }, at('one'), at('two'), at('three')),
            at('faded', { opacity: 0 }, at('in it')), at('hidden', { visibility: 'hidden' }),
            h('p', { style: { margin: 0 } }, 'xx ',
                h('a', { 'data-dc-id': 'words' }, 'aaaa aaaa aaaa'), ' xx'),
            h('a', { 'data-dc-id': 'card' }, at('inside')),
            h('p', { style: { margin: 0 } }, h('a', { 'data-dc-id': 'icon' },
                h('i', { style: { display: 'inline-block', width: 9, height: 9 } }))));",
    );
    let places = draw(&Artboard { parts: true, height: 400, ..artboard }).places;
    let names: Vec<_> = places.keys().map(String::as_str).collect();
    assert_eq!(names, ["card", "icon", "inside", "list", "one", "two", "words"]);
    assert_eq!(places["two"], [[0.0, 20.0, 100.0, 10.0]]);
    assert_eq!(places["card"], places["inside"]);
    assert_eq!(places["icon"][0][2..], [9.0, 9.0]);
    let words = &places["words"];
    assert!(words.len() > 1 && words[0][0] > 0.0 && words[1][0] == 0.0, "{words:?}");
}

#[test]
fn links_to_an_address_say_where_they_are() {
    let artboard = design(
        "export default () => h('p', { 'data-dc-id': 'p', style: { margin: 0 } }, 'xx ',
            h('a', { href: 'https://tide.example/a?b=1' }, 'aaaa aaaa aaaa'), ' ',
            h('a', { 'data-dc-id': 'mail', href: 'mailto:hello@tide.example' }, 'yy'),
            h('a', { href: '#' }, 'zz'), h('a', { href: 'javascript:alert(1)' }, 'zz'));",
    );
    let picture = draw(&Artboard { parts: true, height: 400, ..artboard });
    let leads: Vec<_> = picture.leads.iter().map(|l| (l.element.as_deref(), &*l.to)).collect();
    let all =
        [(Some("p"), "https://tide.example/a?b=1"), (Some("mail"), "mailto:hello@tide.example")];
    assert_eq!(leads, all);
    assert!(picture.leads[0].areas.len() > 1, "{:?}", picture.leads);
    assert_eq!(picture.leads[1].areas, picture.places["mail"]);
}

#[test]
fn a_link_with_no_styles_looks_as_in_a_browser() {
    let runs =
        "export default () => h('p', null, h('a', { href: '#' }, 'one'), h('a', null, 'two'));";
    let parts = parts(design(runs));
    let all: Vec<_> = texts(&parts).into_iter().flat_map(|(_, _, runs)| runs).collect();
    let looks: Vec<_> = all.iter().map(|run| (run.colour, run.underline)).collect();
    assert_eq!(looks, [([0, 0, 238, 255], true), ([0, 0, 0, 255], false)]);
}

#[test]
fn a_wrapped_text_has_a_run_for_each_line() {
    let parts =
        parts(design("export default () => h('p', null, 'several words that take lines');"));
    let all = texts(&parts);
    let runs = all[0].2;
    assert!(runs.len() >= 2 && runs[1].area[1] > runs[0].area[1], "{runs:?}");
    let joined: String = runs.iter().map(|run| run.text.trim()).collect::<Vec<_>>().join(" ");
    assert_eq!(joined, "several words that take lines");
}

#[test]
fn a_picture_can_be_shapes_too() {
    let mut artboard = design("export default () => h('div', { className: 'red box' }, 'Hello');");
    assert_eq!(draw(&artboard).svg, None);
    artboard.svg = true;
    let svg = draw(&artboard).svg.expect("an SVG document");
    assert!(svg.starts_with("<svg") && svg.contains("<path"), "{svg}");
    assert!(!svg.contains("<text"), "{svg}");
}

#[test]
fn an_image_with_effects_is_a_png_among_the_shapes() {
    let mut artboard = design(
        "export default () => h('svg', { width: 80, height: 40, viewBox: '0 0 80 40' },
            h('filter', { id: 'f' }, h('feGaussianBlur', { stdDeviation: 1 })),
            h('rect', { width: 80, height: 40, fill: '#0000ff' }),
            h('rect', { width: 8, height: 8, filter: 'url(#f)' }),
            h('text', { x: 40, y: 30, fontSize: 20, fill: '#ffffff' }, 'Axis'));",
    );
    artboard.svg = true;
    let svg = draw(&artboard).svg.unwrap();
    assert!(!svg.contains("data:image/svg+xml"), "{svg}");
    let data = svg.split("data:image/png;base64,").nth(1).expect("a PNG").split('"').next();
    let png = base64::Engine::decode(&base64::prelude::BASE64_STANDARD, data.unwrap()).unwrap();
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (160, 80));
    // Its text is in it.
    let each = pixels.len() / (160 * 80);
    assert!(pixels.chunks(each).any(|pixel| pixel[..3] == [255; 3]));
}

#[test]
fn words_say_which_line_they_are_on_and_who_broke_it() {
    let mut artboard = design(
        r"export default () => h('main', { style: { width: 200 } },
            h('p', null, 'One two three four five six seven eight', h('br'), h('b', null, 'big'),
                h('br'), h('br'), 'end', h('sup', null, '2')),
            h('pre', null, 'a {\n\n  b\n}'),
            h('p', { style: { lineHeight: 3 } }, 'One two three four five six seven eight'),
            h('p', { style: { whiteSpace: 'pre-line' } }, 'x\ny'),
            h('p', null, 'x\ny'),
            h('p', { dir: 'rtl' }, '\u05d0\u05d0 ', h('b', null, '\u05d1\u05d1'), ' \u05d2\u05d2'),
            h('textarea', { defaultValue: 'one\n\ntwo' }));",
    );
    (artboard.width, artboard.height) = (300, 700);
    let parts = parts(artboard);
    let found: Vec<Vec<_>> = texts(&parts)
        .iter()
        .map(|(_, _, runs)| {
            runs.iter().map(|run| (run.text.trim(), run.row.line, run.row.breaks)).collect()
        })
        .collect();
    let [mixed, code, far, kept, collapsed, back, field] = &found[..] else { panic!("{found:?}") };
    assert_eq!(
        mixed[..],
        [
            ("One two three four five six", 0, 0),
            ("seven eight", 1, 0),
            ("big", 2, 1),
            ("end", 3, 2),
            ("2", 3, 2)
        ]
    );
    assert_eq!(code[..], [("a {", 0, 0), ("b", 1, 2), ("}", 2, 1)]);
    assert_eq!(far[..], [("One two three four five six", 0, 0), ("seven eight", 1, 0)]);
    assert_eq!(kept[..], [("x", 0, 0), ("y", 1, 1)]);
    assert_eq!(collapsed[..], [("x y", 0, 0)]);
    let back: Vec<_> = back.iter().filter(|(text, ..)| !text.is_empty()).collect();
    assert_eq!(
        back,
        [&("\u{5d0}\u{5d0}", 0, 0), &("\u{5d1}\u{5d1}", 0, 0), &("\u{5d2}\u{5d2}", 0, 0)]
    );
    assert_eq!(field[..], [("one", 0, 0), ("two", 1, 2)]);
}

#[test]
fn words_from_right_to_left_are_in_the_order_they_are_read() {
    let mut artboard = design(
        r"export default () => h('main', { style: { width: 500 } },
            h('p', null, '\u05d0\u05d0 \u05d1\u05d1 \u05d2\u05d2 \u05d1\u05d1.'),
            h('p', null, 'Say \u05d0\u05d0 \u05d1\u05d1 now'),
            h('p', null, '\u05d0\u05d0 \u05d1\u05d1 2024'),
            h('p', { dir: 'rtl' }, '\u05d0\u05d0 Hello world \u05d1\u05d1'));",
    );
    (artboard.width, artboard.height) = (600, 300);
    let parts = parts(artboard);
    let found: Vec<String> = texts(&parts)
        .iter()
        .map(|(_, _, runs)| runs.iter().map(|run| run.text.as_str()).collect::<String>())
        .collect();
    let said = [
        "\u{5d0}\u{5d0} \u{5d1}\u{5d1} \u{5d2}\u{5d2} \u{5d1}\u{5d1}.",
        "Say \u{5d0}\u{5d0} \u{5d1}\u{5d1} now",
        "\u{5d0}\u{5d0} \u{5d1}\u{5d1} 2024",
        "\u{5d0}\u{5d0} Hello world \u{5d1}\u{5d1}",
    ];
    assert_eq!(found, said);
}

#[test]
fn lines_are_told_apart_when_they_are_close_or_change_their_letters() {
    let mut artboard = design(
        r"export default () => h('main', { style: { width: 200 } },
            h('p', { style: { lineHeight: 1 } }, h('b', { style: { fontSize: 96 } }, '42'), h('br'), 'open'),
            h('p', { style: { textTransform: 'uppercase' } }, 'Stra\u00dfe', h('br'), 'Ma\u00dfe', h('br'), 'Mitte'),
            h('p', { dir: 'rtl' }, '\u05d0\u05d0 Hello big world \u05d1\u05d1'),
            h('textarea', { style: { width: 120, height: 200, lineHeight: 2 }, defaultValue: 'one two three four five six\nseven' }));",
    );
    (artboard.width, artboard.height) = (300, 700);
    let parts = parts(artboard);
    let found: Vec<Vec<_>> = texts(&parts)
        .iter()
        .map(|(_, _, runs)| {
            let seen = runs.iter().filter(|run| !run.text.trim().is_empty());
            seen.map(|run| (run.text.trim(), run.row.breaks)).collect()
        })
        .collect();
    let [near, capitals, back, field] = &found[..] else { panic!("{found:?}") };
    assert_eq!(near[..], [("42", 0), ("open", 1)]);
    assert_eq!(capitals[..], [("STRASSE", 0), ("MASSE", 1), ("MITTE", 1)]);
    let back: Vec<_> = back.iter().flat_map(|(text, _)| text.split_whitespace()).collect();
    assert_eq!(back, ["\u{5d0}\u{5d0}", "Hello", "big", "world", "\u{5d1}\u{5d1}"]);
    let breaks: Vec<_> = field.iter().map(|(_, breaks)| *breaks).collect();
    assert_eq!(breaks[..breaks.len() - 1], vec![0; breaks.len() - 1], "{field:?}");
    assert_eq!(field.last(), Some(&("seven", 1)));
}

#[test]
fn letters_beyond_the_design_s_own_fonts_are_drawn() {
    let words = |text: &str| Artboard {
        svg: true,
        ..design(&format!(
            "export default () => h('p', {{ style: {{ margin: 0, color: 'green' }} }}, '{text}')"
        ))
    };
    for text in ["→ ≤ ★", "Привет", "Γειά", "☑ ✕ ⌘", "🚀"] {
        let picture = draw(&words(text));
        assert_eq!(picture.unwritten, Vec::<char>::new(), "{text}");
        assert_eq!(picture.missing, Vec::<String>::new(), "{text}");
    }
    // An emoji keeps its own colours, also as shapes.
    let rocket = words("🚀");
    assert!(pixels(&rocket).count(|[r, g, b]| r > 140 && g < 60 && b < 80) > 3);
    let red = draw(&rocket).svg.unwrap();
    assert!(!red.contains("<text") && red.matches("fill=").count() > 3, "{red}");
    // The font of the emoji has digits, which the words do not take from it.
    let digits = Artboard { svg: false, ..words("1 2 3") };
    assert!(pixels(&digits).count(|[r, g, b]| r < 40 && g > 110 && b < 40) > 10);
}

#[test]
fn a_character_that_no_font_has_is_named() {
    let picture = draw(&design("export default () => h('p', null, 'a\\u{8}\\u{10FFFD}')"));
    assert_eq!(picture.unwritten, ['\u{10FFFD}']);
    assert!(picture.missing[0].contains("characters"), "{:?}", picture.missing);
}

#[test]
fn other_scripts_come_from_the_fonts_of_this_machine() {
    let picture = draw(&design("export default () => h('p', null, 'a\u{6f22}')"));
    // A machine without such a font says so, and draws the rest.
    let said = picture.missing.iter().any(|it| it.contains('\u{6f22}'));
    assert_eq!(said, !picture.unwritten.is_empty());
}
