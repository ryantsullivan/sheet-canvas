//! The made-up clip in `tests/clip`: five scenes of eight seconds.

use std::path::Path;

use canvas_motion::{FontFace, Scene};

#[allow(dead_code)] // The tests of films, which share this file, draw none of these.
pub const SCENES: [&str; 5] = ["title", "bars", "flow", "line", "ask"];

pub fn font() -> FontFace {
    // The font the look crate ships, a variable one.
    let data = include_bytes!("../../../canvas-look/fonts/inter-latin-wght-normal.woff2");
    FontFace { family: "Inter".into(), weight: (100, 900), italic: false, data: data.to_vec() }
}

/// A scene from its code and its timeline.
pub fn scene(name: &str, tsx: &str, timeline: &str) -> Scene {
    let compiled = canvas_tsx::compile(name, tsx, &canvas_tsx::CompileOptions::default());
    Scene {
        code: compiled.expect("compiles").code,
        timeline: timeline.into(),
        length: 8.0,
        fonts: vec![font()],
        ..Scene::default()
    }
}

/// One scene of the clip.
#[allow(dead_code)]
pub fn clip(name: &str) -> Scene {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clip");
    let read = |file: String| std::fs::read_to_string(folder.join(file)).expect("is there");
    scene(name, &read(format!("{name}.tsx")), &read(format!("{name}.timeline.json")))
}

/// A scene that asks for the time of day and for random numbers, as some libraries do.
#[allow(dead_code)] // The example, which shares this file, draws only the clip.
pub fn restless() -> Scene {
    let tsx = r##"import { useEffect, useState } from 'react';
        import { useTime } from '@motion';
        const start = Date.now();
        const place = Math.random() * 800;
        export default function Restless() {
            const [late, setLate] = useState(false);
            useEffect(() => void setTimeout(() => setLate(true), 0), []);
            useTime();
            const passed = Date.now() - start + (new Date().getTime() - start) + performance.now();
            return <>
                <rect x={place} width={200} height={200} />
                <rect x={passed / 10} y={300} width={200} height={200} />
                <rect x={Math.random() * 1600} y={600} width={200} height={200} />
                {late && <rect width={1920} height={1080} />}
            </>;
        }"##;
    scene("restless", tsx, r#"{ "version": 1 }"#)
}

/// A scene that places and draws things in the other ways that SVG has.
#[allow(dead_code)]
pub fn styled() -> Scene {
    let tsx = r##"export default () => <>
        <rect data-dc-id="card" width={600} height={200} fill="#336699"
            style={{ transform: 'translate(300px, 100px) rotate(20deg)' }} />
        <rect width={300} height={200} fill="#993333"
            style={{ transform: 'scale(0.5)', transformOrigin: '1500px 200px' }} x={1500} y={200} />
        <g data-dc-id="lines" stroke="#000000" strokeWidth={20} fill="none">
            <path d="M100 600H1800" strokeDasharray="80 40" />
            <path d="M100 800H1800" pathLength={1} />
            <path d="M100 1000H1800" strokeDasharray="80 40" strokeDashoffset={30} />
        </g>
    </>;"##;
    let timeline = r#"{ "version": 1, "tracks": {
        "card": { "x": [[0, 0], [6, 600]], "scale": [[0, 1], [6, 0.5]] },
        "lines": { "enter": { "at": 0, "dur": 6, "preset": "draw", "ease": "linear" } }
    } }"#;
    scene("styled", tsx, timeline)
}
