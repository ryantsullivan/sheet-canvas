//! Scenes drawn for real, each in the crate's own binary as a child process.

mod support;

use std::{collections::BTreeMap, hash::Hasher, ops::Range, time::Duration};

use canvas_motion::{Ffmpeg, Format, Frame, Frames, Lottie, Notes, RenderError, Renderer, Scene};
use support::{clip, scene};

/// Two processes each, because the tests themselves run side by side.
fn renderer() -> Renderer {
    let program = env!("CARGO_BIN_EXE_canvas-motion").into();
    Renderer { program, workers: 2, ..Renderer::default() }
}

/// A number for the pixels of each frame. The same everywhere, unlike the standard library's.
fn hashes(renderer: &Renderer, scene: &Scene, frames: &Frames) -> (Vec<u64>, Notes) {
    struct Fnv(u64);
    impl Hasher for Fnv {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for four in bytes.chunks(4) {
                let number = four.iter().fold(0, |n, byte| n << 8 | u64::from(*byte));
                self.0 = (self.0 ^ number).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    let mut all = Vec::new();
    let notes = renderer
        .draw(scene, frames, |frame| {
            let mut hash = Fnv(0xcbf2_9ce4_8422_2325);
            hash.write(frame.pixels);
            all.push(hash.finish());
            Ok(())
        })
        .expect("draws");
    (all, notes)
}

/// A small frame is quicker to draw.
fn few(range: Range<u32>, fps: u32) -> Frames {
    Frames { fps, range, scale: 0.25 }
}

fn still(scene: &Scene, frame: u32) -> Vec<u8> {
    let mut pixels = Vec::new();
    let frames = Frames { fps: 10, range: frame..frame + 1, scale: 0.25 };
    let keep = |frame: canvas_motion::Frame| {
        pixels = frame.pixels.to_vec();
        Ok(())
    };
    renderer().draw(scene, &frames, keep).expect("draws");
    pixels
}

/// The pixel at a point of a scene that is 1920 wide, drawn by [`still`].
fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
    let at = (y / 4 * 480 + x / 4) * 4;
    pixels[at..at + 4].try_into().unwrap()
}

/// Every frame has to be the same on every run and every machine. The numbers are in `frames.txt`;
/// after a deliberate change, write them again with `WRITE_FRAMES=1 cargo test -p canvas-motion`.
#[test]
fn a_clip_is_the_same_every_time() {
    let mut text = String::new();
    for name in support::SCENES {
        let scene = clip(name);
        let frames = few(0..16, 2);
        let (many, notes) = hashes(&renderer(), &scene, &frames);
        let alone = Renderer { workers: 1, ..renderer() };
        assert_eq!(hashes(&alone, &scene, &frames).0, many, "{name}");
        assert_eq!(notes, Notes::default(), "{name}");
        let numbers: Vec<_> = many.iter().map(|hash| format!("{hash:016x}")).collect();
        text += &format!("{name}\n{}\n", numbers.join("\n"));
    }
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/clip/frames.txt");
    if std::env::var_os("WRITE_FRAMES").is_some() {
        std::fs::write(file, &text).unwrap();
    }
    let known = std::fs::read_to_string(file).unwrap_or_default();
    let pairs = text.lines().zip(known.lines()).enumerate();
    let changed: Vec<_> = pairs.filter(|(_, (now, was))| now != was).map(|(at, _)| at).collect();
    assert!(changed.is_empty() && text.len() == known.len(), "other frames, on lines {changed:?}");
}

#[test]
fn the_clock_and_random_numbers_go_by_the_time_of_the_frame() {
    let (scene, frames) = (support::restless(), few(0..6, 2));
    let (many, _) = hashes(&renderer(), &scene, &frames);
    let alone = Renderer { workers: 1, ..renderer() };
    assert_eq!(hashes(&alone, &scene, &frames).0, many);
    assert_eq!(hashes(&alone, &scene, &few(5..6, 2)).0, many[5..]);
    assert_ne!(many[1], many[2]);
    // At 2 seconds the second square is at three times 200.
    assert_eq!(pixel(&still(&scene, 20), 604, 400), [0, 0, 0, 255]);
    assert_eq!(pixel(&still(&scene, 20), 596, 400), [0; 4]);
}

#[test]
fn frames_at_30_and_60_a_second_meet() {
    let scene = clip("bars");
    let (thirty, _) = hashes(&renderer(), &scene, &few(60..68, 30));
    let (sixty, _) = hashes(&renderer(), &scene, &few(120..136, 60));
    assert_eq!(thirty, sixty.into_iter().step_by(2).collect::<Vec<_>>());
}

#[test]
fn a_changed_word_changes_only_the_frames_that_show_it() {
    let before = clip("title");
    let mut after = before.clone();
    after.code = after.code.replace("first two weeks", "first ten days");
    assert_ne!(before.code, after.code);
    let frames = few(0..40, 5);
    let (before, after) =
        (hashes(&renderer(), &before, &frames).0, hashes(&renderer(), &after, &frames).0);
    // The line arrives at 0.8 s and has left at 7.9 s. It is still see-through as it starts.
    let changed: Vec<_> = (0..40).filter(|&at| before[at] != after[at]).collect();
    assert_eq!(changed, (5..40).collect::<Vec<_>>());
}

#[test]
fn says_which_words_a_frame_shows_and_how_well() {
    let tsx = r##"export default () => <g fontFamily="Inter">
        <rect width={1920} height={1080} fill="#ffffff" />
        <text x={160} y={200} fontSize={80} fill="#111111">Fifteen days</text>
        <text x={1700} y={400} fontSize={80} fill="#111111">Runs off the frame</text>
        <g transform="scale(0.5)"><text x={320} y={1200} fontSize={40} fill="#111111">Small</text></g>
        <rect y={800} width={960} height={200} fill="#dddddd" />
        <text x={160} y={900} fontSize={60} fill="#cccccc">Faint</text>
        <text x={1160} y={900} fontSize={60} fill="#111111" opacity={0.5}>Dimmed</text>
        <text x={160} y={1000} fontSize={60} opacity={0}>Not there</text>
        <text x={1160} y={1000} fontSize={60} fill="#111111">Ten <tspan fill="#eeeeee">days</tspan></text>
        <text data-dc-id="it" x={160} y={600} fontSize={60} fill="#111111">Arrives</text>
        <foreignObject width={100} height={100}><p>Left out</p></foreignObject>
    </g>;"##;
    let scene = scene("words", tsx, ONE);
    let (words, notes) = renderer().words(&scene, 10, 5).unwrap();
    let said: Vec<_> = words.iter().map(|words| &*words.text).collect();
    let all =
        ["Fifteen days", "Runs off the frame", "Small", "Faint", "Dimmed", "Ten days", "Arrives"];
    assert_eq!(said, all);
    let [first, off, small, faint, dimmed, two, arrives] = &words[..] else { unreachable!() };
    let within = |area: [f32; 4]| area[0] > 0.0 && area[0] + area[2] < 1920.0;
    assert!(within(first.area) && !within(off.area), "{first:?} {off:?}");
    assert!((60.0..80.0).contains(&first.area[3]), "{first:?}");
    assert_eq!((first.size, small.size), (80.0, 20.0));
    assert_eq!((first.inks[0].color, first.behind), (Some([17; 3]), Some([255; 3])));
    assert_eq!((faint.inks[0].color, faint.behind), (Some([204; 3]), Some([221; 3])));
    // What stays dimmed is told from what is only on its way.
    assert_eq!((dimmed.inks[0].color, dimmed.inks[0].steady), (Some([136; 3]), true));
    assert!(!arrives.inks[0].steady && arrives.inks[0].opacity < 1.0, "{arrives:?}");
    let inks: Vec<_> = two.inks.iter().map(|ink| (&*ink.text, ink.color)).collect();
    assert_eq!(inks, [("Ten", Some([17; 3])), ("days", Some([238; 3]))]);
    assert_eq!(notes.html.len(), 1, "{notes:?}");

    // The first frame has none before it.
    let (words, _) = renderer().words(&scene, 10, 0).unwrap();
    assert!(words.iter().all(|words| words.inks.iter().all(|ink| ink.steady)));
}

#[test]
fn takes_words_as_they_stand_on_the_frame() {
    let tsx = r##"export default () => <g fontFamily="Inter" fontSize={80} fill="#111111">
        <rect width={1920} height={1080} fill="#ffffff" />
        <text x={2400} y={200}>Waits outside</text>
        <text x="160 230 300" y={200}>Day</text>
        <text x={160} y={320}><tspan x={160}>One</tspan><tspan x={160} dy={90}>Two</tspan></text>
        <text x={960} y={200}>Hel<tspan fontWeight={700}>lo</tspan></text>
        <text x={960} y={320} fontSize={12}><tspan fontSize={80}>A</tspan> <tspan fontSize={80}>B</tspan></text>
        <text x={960} y={440} fill="none" stroke="#336699" strokeWidth={3}>Outline</text>
        <g opacity={0.5}>
            <rect y={600} width={900} height={200} fill="#000000" />
            <text x={160} y={720} fill="#ffffff">On a panel</text>
            <text x={1160} y={720}>Beside it</text>
        </g>
    </g>;"##;
    let (words, _) = renderer().words(&scene("words", tsx, r#"{ "version": 1 }"#), 10, 0).unwrap();
    let said: Vec<_> = words.iter().map(|words| (&*words.text, words.size)).collect();
    let all = ["Day", "One Two", "Hello", "A B", "Outline", "On a panel", "Beside it"];
    assert_eq!(said, all.map(|text| (text, 80.0)));
    let inks: Vec<_> = words.iter().map(|words| (words.inks.len(), words.inks[0].color)).collect();
    let (dark, line, half) = (Some([17; 3]), Some([51, 102, 153]), Some([136; 3]));
    assert_eq!(inks, [dark, dark, dark, dark, line, None, half].map(|color| (1, color)));
    assert_eq!(words[2].inks[0].text, "Hello");
}

const ONE: &str = r#"{ "version": 1, "tracks": { "it": { "enter": { "at": 0, "dur": 1 } } } }"#;

#[test]
fn uses_modules_images_and_a_see_through_frame() {
    let tsx = r##"import { side } from '@kit';
        import dot from './media/dot.png';
        export default () => <g>
            <image href={dot} width={side} height={side} preserveAspectRatio="none" />
            <rect x={960} width={side} height={side} fill="#336699" fillOpacity={0.5} />
        </g>;"##;
    let mut scene = scene("scene", tsx, r#"{ "version": 1 }"#);
    scene.modules = BTreeMap::from([("@kit".into(), "export const side = 800;".into())]);
    let mut red = resvg::tiny_skia::Pixmap::new(4, 4).unwrap();
    red.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
    scene.images = BTreeMap::from([("./media/dot.png".into(), red.encode_png().unwrap())]);

    let pixels = still(&scene, 0);
    assert_eq!(pixel(&pixels, 400, 400), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixels, 1200, 400), [52, 102, 153, 128]);
    assert_eq!(pixel(&pixels, 400, 1000), [0; 4]);

    scene.background = Some("#ffffff".into());
    let pixels = still(&scene, 0);
    assert_eq!(pixel(&pixels, 400, 1000), [255; 4]);
    assert_eq!(pixel(&pixels, 1200, 400)[3], 255);
}

/// A scene plays in a page before it is rendered, and what a page takes has to do here too.
#[test]
fn draws_what_a_page_draws() {
    let tsx = r##"import { useEffect, useState } from 'react';
        import { useTime } from '@motion';
        import photo from './photo.png';
        import logo from './logo.svg';
        const Late = () => {
            const [ready, setReady] = useState(false);
            useEffect(() => { const id = setInterval(() => {}, 9); return () => clearInterval(id); });
            useEffect(() => setReady(true), []);
            return ready && <rect x={400} width={200} height={200} fill="#00ff00" />;
        };
        export default () => <g id="m0" aria-label="R&D <3">
            <image data-dc-id="photo" href={photo} x={100} y={100} width={200} height={200} />
            <image href={logo} x={1200} width={200} height={200} />
            <defs>
                <rect id="dot" width={100} height={100} fill="#0000ff" />
                <mask id="drawn">
                    <path data-dc-id="line" d="M0 800H1000" stroke="#ffffff" strokeWidth={200} />
                </mask>
            </defs>
            <use xlinkHref="#dot" x={800} />
            <rect y={700} width={1000} height={200} mask="url(#drawn)" />
            {useTime() >= 1 && <g data-dc-id="result"><Late /></g>}
            <foreignObject width={9} height={9}><p>One<br />Two <input disabled /></p></foreignObject>
        </g>;"##;
    let timeline = r#"{ "version": 1, "tracks": {
        "photo": { "scale": [[0, 0.5]] },
        "line": { "draw": [[0, 0.5]] },
        "result": { "x": [[0, 400]] },
        "gone": { "x": [[0, 400]] }
    } }"#;
    let mut scene = scene("scene", tsx, timeline);
    let mut red = resvg::tiny_skia::Pixmap::new(40, 40).unwrap();
    red.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
    let logo = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 2">
        <rect width="2" height="2" fill="#ff00ff"/></svg>"##;
    scene.images = BTreeMap::from([
        ("./photo.png".into(), red.encode_png().unwrap()),
        ("./logo.svg".into(), logo.into()),
    ]);
    let mut frames = Vec::new();
    let all = Frames { fps: 2, range: 0..4, scale: 0.25 };
    let keep = |frame: Frame| {
        frames.push(frame.pixels.to_vec());
        Ok(())
    };
    let notes = renderer().draw(&scene, &all, keep).unwrap();
    assert_eq!(notes.unused, ["gone"]);
    assert_eq!(notes.html, ["br", "input", "p"]);
    assert_eq!(notes.missing, Vec::<String>::new());
    let (first, last) = (&frames[0], &frames[3]);
    // Half its size around its own middle.
    assert_eq!(pixel(first, 200, 200), [255, 0, 0, 255]);
    assert_eq!((pixel(first, 120, 200), pixel(first, 280, 200)), ([0; 4], [0; 4]));
    assert_eq!(pixel(first, 1300, 100), [255, 0, 255, 255]);
    assert_eq!(pixel(first, 850, 50), [0, 0, 255, 255]);
    // Half of the line in the mask.
    assert_eq!((pixel(first, 400, 800), pixel(first, 600, 800)), ([0, 0, 0, 255], [0; 4]));
    assert_eq!((pixel(first, 900, 150), pixel(last, 900, 150)), ([0; 4], [0, 255, 0, 255]));
}

#[test]
fn measures_in_a_mask_and_blurs_past_the_box() {
    let tsx = r##"export default () => <>
        <mask id="wipe"><rect data-dc-id="wipe" x={400} width={800} height={200} fill="#ffffff" /></mask>
        <rect width={1920} height={200} mask="url(#wipe)" />
        <mask id="word"><g fill="#ffffff" style={{ fontFamily: 'Inter', fontSize: 400 }}>
            <text data-dc-id="word" x={1000} y={600}>HHH</text>
        </g></mask>
        <rect width={1920} height={560} y={210} mask="url(#word)" />
        <rect data-dc-id="soft" y={600} width={1920} height={40} />
        <path data-dc-id="line" d="M0 900H1920" stroke="#000000" strokeWidth={40} />
    </>;"##;
    let timeline = r#"{ "version": 1, "tracks": {
        "word": { "scaleX": [[0, 0.1]] },
        "wipe": { "scaleX": [[0, 0.5]] },
        "soft": { "blur": [[0, 40]] },
        "line": { "blur": [[0, 40]] }
    } }"#;
    let pixels = still(&scene("scene", tsx, timeline), 0);
    let alpha = |x: usize, y: usize| pixel(&pixels, x, y)[3];
    assert_eq!((alpha(500, 100), alpha(640, 100), alpha(960, 100)), (0, 255, 255));
    assert_eq!((alpha(1040, 100), alpha(200, 100)), (0, 0));
    // The word is narrow around its own middle, and not at its start.
    assert!((1300..1600).step_by(4).any(|x| alpha(x, 460) > 0));
    assert!((960..1200).step_by(4).all(|x| alpha(x, 460) == 0));
    for y in [600, 880] {
        assert!(alpha(960, y - 44) > 20 && alpha(960, y + 20) > 60, "{}", alpha(960, y - 44));
    }
}

#[test]
fn fills_a_frame_whose_sides_are_rounded() {
    let mut scene =
        scene("scene", "export default () => <rect width='100%' height='100%' />;", ONE);
    scene.timeline = r#"{ "version": 1 }"#.into();
    (scene.width, scene.height) = (1080, 1350);
    let mut whole = Vec::new();
    let frames = Frames { fps: 1, range: 0..1, scale: 0.5 };
    let keep = |frame: Frame| {
        assert_eq!((frame.width, frame.height), (540, 676));
        whole = frame.pixels.to_vec();
        Ok(())
    };
    renderer().draw(&scene, &frames, keep).unwrap();
    assert!(whole.chunks(4).all(|pixel| pixel == [0, 0, 0, 255]));
}

#[test]
fn plays_only_a_timeline_it_can_open() {
    let newer = scene("scene", "export default () => null;", r#"{ "version": 2 }"#);
    let why = renderer().still(&newer, 30, 0, 0.25).unwrap_err();
    assert!(matches!(&why, RenderError::Timeline(text) if text.contains("version 2")), "{why}");
}

#[test]
fn says_what_it_leaves_out() {
    let tsx = r#"export default () => <g fontFamily="Inter">
        <text y={100} fontSize={40}>Done 漢</text>
        <foreignObject width={400} height={200}><div><p>Words</p></div></foreignObject>
    </g>;"#;
    let scene = scene("scene", tsx, ONE);
    let (_, notes) = renderer().still(&scene, 30, 0, 0.25).unwrap();
    assert_eq!(notes.unused, ["it"]);
    assert_eq!(notes.html, ["div", "p"]);
    assert_eq!(notes.missing, ["No font here has these characters: 漢"]);
}

#[test]
fn names_the_pictures_that_cannot_be_drawn() {
    let tsx = r#"import png from './a.png';
        import jpeg from './b.jpg';
        import gif from './c.gif';
        import webp from './d.webp';
        import svg from './e.svg';
        const all = [png, jpeg, gif, webp, svg, 'nowhere.png'];
        export default () => all.map((one) => <image key={one} href={one} width={9} height={9} />);"#;
    let mut scene = scene("scene", tsx, r#"{ "version": 1 }"#);
    let mut png = resvg::tiny_skia::Pixmap::new(40, 40).unwrap().encode_png().unwrap();
    png.truncate(png.len() / 2);
    let broken: [(&str, &[u8]); 5] = [
        ("./a.png", &png),
        ("./b.jpg", &[0xFF, 0xD8, 0xFF, 0xE0]),
        ("./c.gif", b"GIF89a\x01\0"),
        ("./d.webp", b"RIFF\x10\0\0\0WEBP"),
        ("./e.svg", b"<svg"),
    ];
    scene.images = broken.map(|(name, data)| (name.into(), data.to_vec())).into();
    let (_, notes) = renderer().still(&scene, 30, 0, 0.25).unwrap();
    let names = ["./a.png", "./b.jpg", "./c.gif", "./d.webp", "./e.svg", "nowhere.png"];
    assert_eq!(notes.missing, names.map(|name| format!("The picture {name} cannot be drawn.")));
}

#[test]
fn says_why_a_scene_does_not_run() {
    let why = |tsx: &str| renderer().still(&scene("scene", tsx, ONE), 30, 0, 0.25).unwrap_err();
    let thrown = |text: &str| RenderError::Scene(text.into());
    assert_eq!(why("export default () => { throw new Error('No rows.') };"), thrown("No rows."));
    assert_eq!(why("export const a = 1;"), thrown("The scene has no default export to draw."));
    let missing = why("import x from 'left-pad'; export default () => <g>{x}</g>;").to_string();
    assert!(missing.contains("nothing can be imported from \"left-pad\""), "{missing}");
}

#[test]
fn stops_a_scene_that_never_ends() {
    let limit = Duration::from_secs(3);
    let forever = scene("scene", "export default () => { for (;;); };", ONE);
    let stopped = Renderer { timeout: limit, ..renderer() }.still(&forever, 30, 0, 0.25);
    assert_eq!(stopped.unwrap_err(), RenderError::TimedOut(limit));
}

#[test]
fn a_frame_has_a_size_that_can_be_drawn() {
    let scene = Scene { width: 1081, height: 608, ..Scene::default() };
    let size = |scale| Frames { fps: 30, range: 0..1, scale }.size(&scene);
    assert_eq!(size(1.0), Ok((1082, 608)));
    assert!(matches!(size(0.0), Err(RenderError::Size(_))));
    assert!(matches!(size(100.0), Err(RenderError::Size(_))));
    assert_eq!(Frames::of(&Scene { length: 40.0, ..scene }, 30).range, 0..1200);
}

#[test]
fn writes_a_video() {
    let Some(ffmpeg) = Ffmpeg::find().filter(|it| it.writes(Format::Mp4, true)) else {
        return eprintln!("There is no ffmpeg here, so no video was written.");
    };
    let file = |name: &str| std::env::temp_dir().join(format!("{}-{name}.mp4", std::process::id()));
    let write = |to: &std::path::Path| {
        let mut video = ffmpeg.mp4(to, (480, 270), 30, None)?;
        renderer().draw(&clip("title"), &few(0..15, 30), |frame| video.add(&frame))?;
        video.finish()?;
        Ok::<_, RenderError>(std::fs::read(to).unwrap())
    };
    let (one, two) = (file("one"), file("two"));
    let written = write(&one).unwrap();
    assert_eq!(&written[4..8], b"ftyp");
    assert!(written == write(&two).unwrap(), "the same frames give another file");
    let _ = (std::fs::remove_file(one), std::fs::remove_file(two));

    // A render that stops leaves the video that was there.
    // Windows does not allow a colon.
    let named = file(if cfg!(windows) { "Q1 plan" } else { "Q1: plan" });
    std::fs::write(&named, "before").unwrap();
    drop(ffmpeg.mp4(&named, (64, 64), 30, None).unwrap());
    assert_eq!(std::fs::read(&named).unwrap(), b"before");
    assert!(write(&named).unwrap().len() > 100);
    std::fs::remove_file(named).unwrap();

    let nowhere = write("/nowhere/at/all.mp4".as_ref()).unwrap_err().to_string();
    assert!(nowhere.contains("No such file"), "{nowhere}");
}

#[test]
fn uses_only_an_ffmpeg_that_can_write_a_video() {
    assert!(Ffmpeg::at("/nowhere/ffmpeg").is_none());
    assert!(Ffmpeg::at(std::env::current_exe().unwrap()).is_none());
    assert_eq!(Ffmpeg::at("ffmpeg").is_some(), Ffmpeg::find().is_some());
}

/// Half a second of a tone, as a WAV file of 48 kHz, stereo and 16 bits.
fn tone() -> Vec<u8> {
    let samples = (0..24_000).flat_map(|at| {
        let height = (f64::from(at) * 440.0 * std::f64::consts::TAU / 48_000.0).sin();
        let sample = ((height * 8000.0) as i16).to_le_bytes();
        [sample, sample].concat()
    });
    let data: Vec<u8> = samples.collect();
    let long = |number: usize| (number as u32).to_le_bytes();
    let format = [16, 0, 0, 0, 1, 0, 2, 0];
    let rates = [&long(48_000)[..], &long(192_000), &[4, 0, 16, 0]].concat();
    let head = [b"RIFF", &long(36 + data.len())[..], b"WAVEfmt ", &format, &rates, b"data"];
    [head.concat(), long(data.len()).to_vec(), data].concat()
}

#[test]
fn writes_the_sound_beside_the_frames() {
    let Some(ffmpeg) = Ffmpeg::find().filter(|it| it.writes(Format::Mp4, true)) else {
        return eprintln!("There is no ffmpeg here, so no video was written.");
    };
    let file = |name: &str| std::env::temp_dir().join(format!("{}-{name}", std::process::id()));
    let (wav, mp4) = (file("tone.wav"), file("tone.mp4"));
    std::fs::write(&wav, tone()).unwrap();
    let pixels = vec![255; 64 * 64 * 4];
    let mut video = ffmpeg.mp4(&mp4, (64, 64), 30, Some(&wav)).unwrap();
    for number in 0..15 {
        video.add(&Frame { number, width: 64, height: 64, pixels: &pixels }).unwrap();
    }
    video.finish().unwrap();

    // Read back, it is as loud as it was, and there from the first moment to the last.
    let heard = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&mp4)
        .args(["-map", "0:a", "-f", "s16le", "-"])
        .output()
        .unwrap()
        .stdout;
    let samples: Vec<i16> = heard
        .as_chunks::<4>()
        .0
        .iter()
        .map(|both| i16::from_le_bytes([both[0], both[1]]))
        .collect();
    assert!((24_000..25_100).contains(&samples.len()), "{} samples", samples.len());
    for part in samples[..24_000].chunks(2400) {
        let loudest = part.iter().map(|sample| sample.unsigned_abs()).max().unwrap();
        assert!((7000..9000).contains(&loudest), "{loudest}");
    }
    let nowhere = ffmpeg.mp4(&mp4, (64, 64), 30, Some("/nowhere.wav".as_ref())).unwrap();
    assert!(matches!(nowhere.finish(), Err(RenderError::Encoder(_))));
    let _ = (std::fs::remove_file(wav), std::fs::remove_file(mp4));
}

/// What ffmpeg reads in a file, as the bytes of these pixels.
fn read_back(file: &std::path::Path, decoder: &[&str], pixels: &str) -> Vec<u8> {
    let mut ffmpeg = std::process::Command::new("ffmpeg");
    ffmpeg.args(["-v", "error"]).args(decoder).arg("-i").arg(file);
    ffmpeg.args(["-map", "0:v", "-f", "rawvideo", "-pix_fmt", pixels, "-"]);
    ffmpeg.output().unwrap().stdout
}

#[test]
fn keeps_a_clear_background() {
    let ffmpeg =
        Ffmpeg::find().filter(|it| it.writes(Format::WebM, false) && it.writes(Format::Mov, false));
    let Some(ffmpeg) = ffmpeg else {
        return eprintln!("There is no ffmpeg here with VP9 and ProRes, so no video was written.");
    };
    // Clear on the left, half a red in the middle and all of it on the right.
    let row = [[0, 0, 0, 0], [200, 40, 40, 128], [200, 40, 40, 255]].map(|pixel| pixel.repeat(32));
    let pixels = row.concat().repeat(64);
    let file = std::env::temp_dir().join(format!("{}-clear", std::process::id()));
    for (format, decoder) in [(Format::WebM, &["-c:v", "libvpx-vp9"][..]), (Format::Mov, &[])] {
        for clear in [true, false] {
            let mut video = ffmpeg.video(format, &file, (96, 64), 30, None, clear).unwrap();
            for number in 0..4 {
                video.cut(|| false).unwrap();
                video.add(&Frame { number, width: 96, height: 64, pixels: &pixels }).unwrap();
            }
            video.finish().unwrap();
            let read = read_back(&file, decoder, "rgba");
            assert_eq!(read.len(), 4 * pixels.len(), "{format:?}");
            let at = |x: usize| <[u8; 4]>::try_from(&read[(32 * 96 + x) * 4..][..4]).unwrap();
            let near = |pixel: [u8; 4], wanted: [u8; 4]| {
                pixel.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 6)
            };
            assert!(near(at(80), [200, 40, 40, 255]), "{format:?} {:?}", at(80));
            if clear {
                assert!(near(at(48), [200, 40, 40, 128]), "{format:?} {:?}", at(48));
                assert!(at(16)[3] <= 1, "{format:?} {:?}", at(16));
            } else {
                assert_eq!((at(48)[3], at(16)[3]), (255, 255), "{format:?}");
            }
        }
    }
    let _ = std::fs::remove_file(&file);
    for format in [Format::Mp4, Format::Gif] {
        assert!(ffmpeg.video(format, &file, (96, 64), 30, None, true).is_err());
    }
}

#[test]
fn writes_a_gif_with_colours_for_each_scene() {
    let Some(ffmpeg) = Ffmpeg::find().filter(|it| it.writes(Format::Gif, false)) else {
        return eprintln!("There is no ffmpeg here, so no GIF was written.");
    };
    let to = std::env::temp_dir().join(format!("{}-scenes.gif", std::process::id()));
    // Two scenes with 250 colours each: no one palette has room for both.
    let frame = |scene: u8, number: u32| -> Vec<u8> {
        let pixel = |at: u32| match scene {
            _ if at / 64 == number => [255, 255, 255, 255],
            0 => [(at % 250) as u8, 0, 0, 255],
            _ => [0, 0, (at % 250) as u8, 255],
        };
        (0..64 * 64).flat_map(pixel).collect()
    };
    let write = || {
        let mut video = ffmpeg.video(Format::Gif, &to, (64, 64), 30, None, false).unwrap();
        for scene in 0..2 {
            video.cut(|| false).unwrap();
            for number in 0..4 {
                let pixels = frame(scene, number);
                video.add(&Frame { number, width: 64, height: 64, pixels: &pixels }).unwrap();
            }
        }
        video.finish().unwrap();
        std::fs::read(&to).unwrap()
    };
    let written = write();
    assert!(written == write(), "the same frames give another file");

    let delays = |file: &[u8]| {
        let mut gif = gif::DecodeOptions::new().read_info(file).unwrap();
        let mut delays = Vec::new();
        while let Some(frame) = gif.read_next_frame().unwrap() {
            delays.push(frame.delay);
        }
        delays
    };
    // 8 frames at 30 a second last 27 hundredths, and none is off by one.
    assert_eq!(delays(&written), [3, 4, 3, 3, 4, 3, 3, 4]);
    let read = read_back(&to, &[], "rgba");
    assert_eq!(read.len(), 8 * 64 * 64 * 4);
    for (at, read) in read.chunks(64 * 64 * 4).enumerate() {
        let drawn = frame((at / 4) as u8, at as u32 % 4);
        let furthest = read.iter().zip(&drawn).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(furthest <= 12, "frame {at} is off by {furthest}");
    }

    // One plain frame is a scene too.
    let mut video = ffmpeg.video(Format::Gif, &to, (64, 64), 50, None, false).unwrap();
    for number in 0..3 {
        video.cut(|| false).unwrap();
        let pixels = [number as u8 * 100, 0, 0, 255].repeat(64 * 64);
        video.add(&Frame { number, width: 64, height: 64, pixels: &pixels }).unwrap();
    }
    video.finish().unwrap();
    assert_eq!(delays(&std::fs::read(&to).unwrap()), [2, 2, 2]);
    assert!(ffmpeg.video(Format::Gif, &to, (64, 64), 60, None, false).is_err());

    // One that stops leaves nothing.
    std::fs::remove_file(&to).unwrap();
    let mut video = ffmpeg.video(Format::Gif, &to, (64, 64), 30, None, false).unwrap();
    video.add(&Frame { number: 0, width: 64, height: 64, pixels: &frame(0, 0) }).unwrap();
    assert_eq!(video.finish_unless(|| true), Err(RenderError::Stopped));
    let name = to.file_name().unwrap().to_str().unwrap();
    let left = std::fs::read_dir(to.parent().unwrap()).unwrap().flatten();
    assert!(!left.into_iter().any(|file| file.file_name().to_string_lossy().starts_with(name)));
}

#[test]
fn writes_what_moves_as_a_lottie_file() {
    let tsx = r##"import { useValue } from '@motion';
        const Count = () => <>{useValue('count', '--n', 0)}</>;
        export default () => <>
            <rect data-dc-id="box" x={10} y={20} width={100} height={50} fill="#ff0000" />
            <line data-dc-id="line" x1={0} y1={300} x2={400} y2={300} stroke="#0000ff" strokeWidth={4} />
            <text data-dc-id="count" x={10} y={200} fontSize={40}><Count /></text>
        </>;"##;
    let timeline = r#"{ "version": 1, "tracks": {
        "box": { "x": [[0, 0], [1, 100, "linear"]] },
        "line": { "enter": { "at": 0, "dur": 1, "preset": "draw", "ease": "linear" } },
        "count": { "--n": [[0, 1], [0.5, 2, "hold"]] } } }"#;
    let moving =
        Scene { length: 1.0, background: Some("#ffffff".into()), ..scene("m", tsx, timeline) };
    let mut lottie = Lottie::new("Moving", (1920, 1080), 10);
    let mut read = 0;
    let mut count = || {
        read += 1;
        Ok(())
    };
    // The same scene twice, the second time from its middle.
    lottie.add(&renderer(), &moving, 0..10, &mut count).unwrap();
    lottie.add(&renderer(), &moving, 5..10, &mut count).unwrap();
    assert_eq!((read, lottie.problems()), (15, &[][..]));
    let file = lottie.finish();
    assert_eq!((&file["op"], &file["fr"]), (&15.into(), &10.into()));
    let layers = file["layers"].as_array().unwrap();
    let paint = |layer: &serde_json::Value| {
        let items = layer["shapes"][0]["it"].as_array().unwrap();
        items
            .iter()
            .find(|item| ["fl", "st"].iter().any(|kind| item["ty"] == *kind))
            .cloned()
            .unwrap()
    };
    let red =
        layers.iter().filter(|layer| paint(layer)["c"]["k"] == serde_json::json!([1.0, 0.0, 0.0]));
    let red: Vec<_> = red.map(|layer| (&layer["ip"], &layer["op"], &layer["ks"]["p"])).collect();
    assert_eq!(red.len(), 2, "{red:?}");
    // The second scene lies in front of the first, and the front comes first.
    assert_eq!(
        (red[0].0, red[0].1, red[1].0, red[1].1),
        (&10.into(), &15.into(), &0.into(), &10.into())
    );
    // It moves evenly, so two keyframes say it all.
    let keys = red[1].2["k"].as_array().unwrap();
    assert_eq!((keys.len(), &keys[1]["t"], &keys[1]["s"][0]), (2, &9.into(), &90.0.into()));
    // The line draws itself with dashes, and the number is another shape once it is another number.
    assert!(layers.iter().any(|layer| paint(layer)["d"].is_array()));
    let numbers = layers.iter().filter(|layer| layer["op"] == 5 || layer["ip"] == 5);
    assert_eq!(numbers.count(), 2, "{file}");

    let tsx = r#"export default () => <g>
        <rect width={9} height={9} style={{ filter: "blur(4px)" }} />
        <rect width={9} height={9} transform="skewX(20)" />
    </g>"#;
    let mut lottie = Lottie::new("Cannot", (1920, 1080), 10);
    let cannot = scene("c", tsx, r#"{ "version": 1 }"#);
    lottie.add(&renderer(), &cannot, 0..2, || Ok(())).unwrap();
    assert_eq!(lottie.problems(), ["a filter, such as blur at 0 s", "a slanted shape at 0 s"]);
}

#[test]
fn a_lottie_file_keeps_what_is_in_front_and_what_is_cut() {
    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAADUlEQVR4nGP4zwAE/wEHAAH/4iOeWQAAAABJRU5ErkJggg==";
    let write = |tsx: &str, timeline: &str| {
        let mut lottie = Lottie::new("Front", (1920, 1080), 10);
        lottie.add(&renderer(), &scene("f", tsx, timeline), 0..10, || Ok(())).unwrap();
        let problems = lottie.problems().to_vec();
        (lottie.finish()["layers"].as_array().unwrap().clone(), problems)
    };
    let colour = |layer: &serde_json::Value| {
        let items = layer["shapes"][0]["it"].as_array().unwrap();
        let c = &items.iter().find(|item| item["ty"] == "fl").unwrap()["c"]["k"];
        ["red", "green", "blue"][(0..3).find(|n| c[n] == 1.0).unwrap()]
    };

    // The red box and the blue one are alike. When the red one is gone, the blue one stays in front.
    let boxes = r##"export default () => <>
        <rect data-dc-id="a" width={9} height={9} fill="#ff0000" />
        <circle cx={5} cy={5} r={90} fill="#00ff00" />
        <rect data-dc-id="b" width={9} height={9} fill="#0000ff" />
    </>;"##;
    let gone = r#"{ "version": 1, "tracks": { "a": { "opacity": [[0, 1], [0.5, 0, "hold"]] } } }"#;
    let (layers, _) = write(boxes, gone);
    assert_eq!(layers.iter().map(colour).collect::<Vec<_>>(), ["blue", "green", "red"]);
    assert_eq!((&layers[0]["op"], &layers[2]["op"]), (&10.into(), &5.into()));

    // What comes to the front halfway is another layer from then on.
    let turns = r##"import { useValue } from '@motion';
        export default () => {
            const later = Number(useValue('turns', '--n', 0)) > 0;
            const red = <rect key="r" width={9} height={9} fill="#ff0000" />;
            const blue = <circle key="b" r={9} fill="#0000ff" />;
            return <g data-dc-id="turns">{later ? [blue, red] : [red, blue]}</g>;
        };"##;
    let at = r#"{ "version": 1, "tracks": { "turns": { "--n": [[0, 0], [0.5, 1, "hold"]] } } }"#;
    let (layers, _) = write(turns, at);
    assert_eq!(layers.iter().map(colour).collect::<Vec<_>>(), ["red", "blue", "red"]);

    // A jump stays a jump between the frames.
    let jumps = r#"{ "version": 1, "tracks": { "a": { "x": [[0, 0], [0.5, 500, "hold"]] } } }"#;
    let (layers, _) = write(boxes, jumps);
    let keys = layers[2]["ks"]["p"]["k"].as_array().unwrap();
    assert!(keys.iter().any(|key| key["t"] == 4 && key["h"] == 1), "{keys:?}");

    // A picture that fills a square is cut to it, and other shapes are cut only by a box around them.
    let picture = format!(
        r##"export default () => <>
            <image href="data:image/png;base64,{DOT}" x={{10}} width={{40}} height={{40}} preserveAspectRatio="xMidYMid slice" />
        </>;"##
    );
    let (layers, problems) = write(&picture, r#"{ "version": 1 }"#);
    assert_eq!((layers.len(), problems.len()), (1, 0), "{problems:?}");
    let cut = &layers[0]["masksProperties"][0]["pt"]["k"]["v"];
    assert_eq!(cut, &serde_json::json!([[0.5, 0.0], [1.5, 0.0], [1.5, 1.0], [0.5, 1.0]]));
    // It can move behind the box that it is cut to, and a box around both changes nothing.
    let pans = picture
        .replace("<image", r#"<clipPath id="c"><rect width={60} height={60} /></clipPath><g clipPath="url(#c)"><image data-dc-id="p""#)
        .replace(" />\n        </>", " /></g>\n        </>");
    let (layers, problems) = write(
        &pans,
        r#"{ "version": 1, "tracks": { "p": { "x": [[0, 0], [1, 90, "linear"]] } } }"#,
    );
    assert!(problems.is_empty() && layers.len() == 1, "{problems:?} {}", layers.len());
    let keys = layers[0]["masksProperties"][0]["pt"]["k"].as_array().unwrap();
    assert!((2..5).contains(&keys.len()) && keys[0]["s"][0]["v"][1][0] == 1.5, "{keys:?}");
    let clip = |by: &str| {
        let tsx = format!(
            r##"export default () => <><clipPath id="c">{by}</clipPath>
                <g clipPath="url(#c)"><rect width={{100}} height={{100}} /></g></>;"##
        );
        write(&tsx, r#"{ "version": 1 }"#).1.len()
    };
    assert_eq!(clip("<rect width={100} height={100} />"), 0);
    assert_eq!(clip("<rect width={50} height={100} />"), 1);
    assert_eq!(clip(r#"<polygon points="0,0 100,0 0,100" />"#), 1);
    assert_eq!(clip(r#"<rect width={100} height={100} transform="rotate(45 50 50)" />"#), 1);
}
