//! The browser path, on machines that have a Chromium. CI has one.

mod support;

use std::{collections::BTreeMap, path::Path, process::Command, time::Duration};

use canvas_motion::{Browser, Frame, Frames, RenderError, Renderer, Scene, encode_png};
use support::{clip, scene};

/// The machine's browser, or the one that comes with Playwright in a cloud environment.
fn browser() -> Option<Browser> {
    let bundled = Path::new("/opt/pw-browsers/chromium");
    let found = Browser::find().or_else(|| bundled.is_file().then(|| Browser::new(bundled)));
    if found.is_none() {
        assert!(std::env::var_os("CI").is_none(), "CI has to have a browser");
        eprintln!("There is no Chromium here, so nothing was drawn.");
    }
    // A machine that has just started can take a minute to open its first browser.
    found.map(|browser| Browser { workers: 2, timeout: Duration::from_secs(120), ..browser })
}

fn quarter(range: std::ops::Range<u32>, fps: u32) -> Frames {
    Frames { fps, range, scale: 0.25 }
}

fn keep(all: &mut Vec<Vec<u8>>) -> impl FnMut(Frame) -> Result<(), RenderError> {
    |frame| {
        all.push(frame.pixels.to_vec());
        Ok(())
    }
}

fn draw(browser: &Browser, scene: &Scene, frames: &Frames) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    browser.draw(scene, frames, keep(&mut all)).expect("draws");
    all
}

const STILL: &str = r#"{ "version": 1 }"#;

fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
    let at = (y / 4 * 480 + x / 4) * 4;
    pixels[at..at + 4].try_into().unwrap()
}

/// What a page shows is what the engine draws, so a preview can be trusted.
#[test]
fn both_paths_draw_the_same() {
    let Some(browser) = browser() else { return };
    let program = env!("CARGO_BIN_EXE_canvas-motion").into();
    // A build for tests is slow, and it shares the machine with the other tests' browsers.
    let timeout = std::time::Duration::from_secs(90);
    let renderer = Renderer { program, workers: 2, timeout, ..Renderer::default() };
    let scenes = support::SCENES.map(|name| (name, clip(name)));
    let others = [("restless", support::restless()), ("styled", support::styled())];
    for (name, scene) in scenes.into_iter().chain(others) {
        let frames = quarter(0..8, 1);
        let (page, mut engine) = (draw(&browser, &scene, &frames), Vec::new());
        renderer.draw(&scene, &frames, keep(&mut engine)).unwrap();
        for (at, (page, engine)) in page.iter().zip(&engine).enumerate() {
            // Edges are smoothed a little differently, so a few pixels may be off. Windows draws letters
            // in its own way: 0.54 % for the scene with the largest ones, where Linux has 0.40 %.
            let most = if cfg!(windows) { 0.0075 } else { 0.005 };
            let off = page.chunks(4).zip(engine.chunks(4));
            let off = off.filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 64));
            let share = off.count() as f64 / (page.len() / 4) as f64;
            if let Some(folder) = std::env::var_os("KEEP_FRAMES") {
                for (path, pixels) in [("page", page), ("engine", engine)] {
                    let frame = Frame { number: 0, width: 480, height: 270, pixels };
                    let file = Path::new(&folder).join(format!("{name}-{at}-{path}.png"));
                    std::fs::write(file, encode_png(&frame).unwrap()).unwrap();
                }
            }
            println!("{name} {at}: {share:.5}");
            assert!(share < most, "{name} at {at} s: {share} of the pixels are off");
        }
    }
}

#[test]
fn draws_html_and_css_animations_at_the_time() {
    let Some(browser) = browser() else { return };
    let tsx = r##"export default () => <foreignObject width={1920} height={1080}>
        <style>{`@keyframes go { to { transform: translateX(1600px) } }`}</style>
        <div data-dc-id="box" style={{ width: 160, height: 160, background: '#336699',
            animation: 'go 2s linear forwards' }} />
        <p data-dc-id="late" style={{ width: 800, height: 400, background: '#ff0000' }} />
    </foreignObject>;"##;
    let timeline = r#"{ "version": 1, "tracks": {
        "late": { "enter": { "at": 0.5, "dur": 0, "preset": "cut" } }
    } }"#;
    let scene = scene("scene", tsx, timeline);
    let frames = draw(&browser, &scene, &quarter(0..3, 2));
    let blue = [51, 102, 153, 255];
    assert_eq!(pixel(&frames[0], 80, 80), blue);
    assert_eq!(pixel(&frames[1], 80, 80), [0; 4]);
    assert_eq!(pixel(&frames[1], 480, 80), blue);
    assert_eq!(pixel(&frames[2], 880, 80), blue);
    assert_eq!(pixel(&frames[0], 400, 400), [0; 4]);
    assert_eq!(pixel(&frames[1], 400, 400), [255, 0, 0, 255]);
}

#[test]
fn plays_films_and_shaders_at_the_time() {
    let Some(browser) = browser() else { return };
    let film = std::env::temp_dir().join(format!("{}-film.webm", std::process::id()));
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=red:s=64x64:r=10:d=1"])
        .args(["-f", "lavfi", "-i", "color=blue:s=64x64:r=10:d=1"])
        .args(["-filter_complex", "[0][1]concat", "-c:v", "libvpx-vp9"])
        .arg(&film)
        .status();
    if !made.is_ok_and(|status| status.success()) {
        return eprintln!("There is no ffmpeg here to make a film with.");
    }
    let tsx = r##"import { useLayoutEffect, useRef } from 'react';
        import { useTime } from '@motion';
        import film from './media/film.webm';
        function Shader() {
            const [ref, time] = [useRef(null), useTime()];
            useLayoutEffect(() => {
                const gl = ref.current.getContext('webgl', { preserveDrawingBuffer: true });
                gl.clearColor(0, time > 1 ? 1 : 0, 0, 1);
                gl.clear(gl.COLOR_BUFFER_BIT);
            }, [time]);
            return <canvas ref={ref} width={64} height={64} style={{ width: 800, height: 800 }} />;
        }
        export default () => <foreignObject width={1920} height={1080}>
            <video src={film} style={{ width: 800, height: 800 }} /><Shader />
        </foreignObject>;"##;
    let mut scene = scene("scene", tsx, STILL);
    scene.images = BTreeMap::from([("./media/film.webm".into(), std::fs::read(&film).unwrap())]);
    let _ = std::fs::remove_file(film);
    let frames = draw(&browser, &scene, &quarter(0..4, 2));
    let shows = |at: usize| (pixel(&frames[at], 400, 400), pixel(&frames[at], 1200, 400));
    let red = |colour: [u8; 4]| colour[0] > 200 && colour[2] < 50;
    assert!(red(shows(1).0), "{:?}", shows(1));
    assert!(!red(shows(3).0) && shows(3).0[2] > 200, "{:?}", shows(3));
    assert_eq!((shows(1).1, shows(3).1), ([0, 0, 0, 255], [0, 255, 0, 255]));
}

/// A picture is on the first frame, and a film that cannot be read holds nothing up.
#[test]
fn waits_for_pictures_and_not_for_broken_films() {
    let Some(browser) = browser() else { return };
    let white = Frame { number: 0, width: 1, height: 1, pixels: &[255; 4] };
    let tsx = r##"import dot from './dot.png';
        export default () => <>
            <image href={dot} width={400} height={400} />
            <foreignObject x={800} width={400} height={400}>
                <video><source src="data:video/mp4;base64,AAAA" /></video><video />
            </foreignObject>
        </>;"##;
    let mut scene = scene("scene", tsx, STILL);
    scene.images = BTreeMap::from([("./dot.png".into(), encode_png(&white).unwrap())]);
    let mut frames = Vec::new();
    let notes = browser.draw(&scene, &quarter(0..1, 1), keep(&mut frames)).unwrap();
    assert_eq!(pixel(&frames[0], 200, 200), [255; 4]);
    assert_eq!(notes.missing, ["The film data:video/mp4;base64,AAAA cannot be drawn."]);
}

/// What differs from machine to machine, or could leave the page.
#[test]
fn depends_on_nothing_of_the_machine() {
    let Some(browser) = browser() else { return };
    let tsx = r##"import { mark } from '@kit';
        import logo from './Logo.SVG';
        import { useTime } from '@motion';
        const day = new Date('2026-01-01').toLocaleDateString();
        const id = crypto.randomUUID();
        const calls = new RTCPeerConnection({ iceServers: [{ urls: 'stun:127.0.0.1:9' }] });
        export default () => (useTime(), <g fontFamily="Inter">
            <image href={mark} width={400} height={400} />
            <image href={logo} x={1000} width={400} height={400} />
            <text x={20} y={900} fontSize={60}>{day} {id} {crypto.randomUUID()}</text>
            {useTime() > 0 && <g data-dc-id="late" />}
            <text x={20} y={990} fontFamily="Nowhere">{calls.connectionState}</text>
        </g>);"##;
    let timeline = r#"{ "version": 1, "tracks": {
        "late": { "x": [[0, 1]] }, "never": { "x": [[0, 1]] }
    } }"#;
    let mut scene = scene("scene", tsx, timeline);
    let red = Frame { number: 0, width: 1, height: 1, pixels: &[255, 0, 0, 255] };
    scene.images = BTreeMap::from([("./mark.png".into(), encode_png(&red).unwrap())]);
    // A drawing is one by what is in it, whatever it is called.
    let drawing = r##"<?xml version="1.0"?>
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><rect width="1" height="1" fill="#0000ff"/></svg>"##;
    scene.images.insert("./Logo.SVG".into(), drawing.into());
    let kit = "import mark from './mark.png'; export { mark };";
    scene.modules = BTreeMap::from([("@kit".into(), kit.into())]);
    let render = |workers: usize| {
        let mut all = Vec::new();
        let browser = Browser { workers, ..browser.clone() };
        let notes = browser.draw(&scene, &quarter(0..3, 2), keep(&mut all)).unwrap();
        assert_eq!(notes.unused, ["never"]);
        assert_eq!(
            notes.missing,
            ["The scene has no font Nowhere, so one of this machine is used."]
        );
        all
    };
    let frames = render(1);
    assert_eq!(pixel(&frames[0], 200, 200), [255, 0, 0, 255]);
    assert_eq!(pixel(&frames[0], 1200, 200), [0, 0, 255, 255]);
    assert!(frames == render(3), "another number of browsers gives other frames");
}

#[test]
fn says_why_a_scene_does_not_run() {
    let Some(browser) = browser() else { return };
    let why = |tsx: &str| {
        let scene = scene("scene", tsx, STILL);
        browser.draw(&scene, &quarter(0..1, 1), |_| Ok(())).unwrap_err().to_string()
    };
    let thrown = why("export default () => { throw new Error('No rows.') };");
    assert_eq!(thrown, "The scene does not run: No rows.");
    let word = "export default () => <g />; throw 'No rows.';";
    assert_eq!(why(word), "The scene does not run: No rows.");
    assert_ne!(why("export default () => { throw null };"), "");
    let later = "import { useTime } from '@motion';
        export default () => { if (useTime() > 0) throw 'Too late.'; return <g />; };";
    let later = browser.draw(&scene("scene", later, STILL), &quarter(0..2, 1), |_| Ok(()));
    assert_eq!(later.unwrap_err().to_string(), "The scene does not run: Too late.");
    assert!(why("import x from 'left-pad'; export default x;").contains("left-pad"));
    let mut mistyped = scene("scene", "export default () => <g />;", STILL);
    mistyped.background = Some("#33669".into());
    let error = browser.draw(&mistyped, &quarter(0..1, 1), |_| Ok(())).unwrap_err();
    assert!(error.to_string().contains("#33669"), "{error}");
    let nowhere = Browser::new("/nowhere/chromium");
    let gone = nowhere.draw(&scene("scene", "", STILL), &quarter(0..1, 1), |_| Ok(()));
    assert!(matches!(gone, Err(RenderError::Browser(_))), "{gone:?}");
}

/// A browser that is busy, as with four at once, can have the picture of a film late.
#[test]
fn shows_the_right_picture_of_a_film_in_every_frame() {
    let Some(browser) = browser() else { return };
    let film = std::env::temp_dir().join(format!("{}-steps.webm", std::process::id()));
    // Two seconds with a picture every tenth of one, each lighter than the last.
    let steps = "color=black:s=320x240:r=10:d=2,format=yuv444p,geq=lum='30+N*10':cb=128:cr=128";
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", steps, "-c:v", "libvpx-vp9"])
        .args(["-crf", "10", "-b:v", "0"])
        .arg(&film)
        .status();
    if !made.is_ok_and(|status| status.success()) {
        return eprintln!("There is no ffmpeg here to make a film with.");
    }
    let tsx = r##"import film from './media/film.webm';
        export default () => <foreignObject width={1920} height={1080}>
            <video src={film} style={{ width: 800, height: 800, objectFit: 'cover', padding: 40,
                background: 'linear-gradient(#00ff00, #00ff00)' }} />
        </foreignObject>;"##;
    let mut scene = scene("scene", tsx, STILL);
    scene.images = BTreeMap::from([("./media/film.webm".into(), std::fs::read(&film).unwrap())]);
    let _ = std::fs::remove_file(film);
    // Six frames for each picture, so most jumps stay within one.
    let frames = draw(&Browser { workers: 4, ..browser }, &scene, &quarter(0..114, 60));
    for (at, frame) in frames.iter().enumerate() {
        let [shade, .., alpha] = pixel(frame, 400, 400);
        let expected = (14.0 + (at / 6) as f64 * 10.0) * 255.0 / 219.0;
        let off = (f64::from(shade) - expected).abs();
        assert!(alpha == 255 && off < 5.0, "frame {at} has {shade}, not {expected}");
        assert_eq!(pixel(frame, 20, 400), [0, 255, 0, 255], "its own background");
    }
}

/// Such as on a system that lets only some browsers start their sandbox.
#[cfg(unix)]
#[test]
fn says_why_the_browser_stopped() {
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/stops.sh");
    let scene = scene("scene", "export default () => <g />;", STILL);
    let error = Browser::new(program).draw(&scene, &quarter(0..1, 1), |_| Ok(())).unwrap_err();
    let expected = "it stopped. It said: No usable sandbox. See the notes.";
    assert!(matches!(&error, RenderError::Browser(why) if why == expected), "{error:?}");
}

/// What WebGL drew is white once a browser has lost its graphics, and says nothing of it.
#[test]
fn does_not_hand_over_a_frame_that_lost_its_graphics() {
    let Some(browser) = browser() else { return };
    let tsx = |when: &str| {
        format!(
            "import {{ useLayoutEffect, useRef }} from 'react';
            import {{ useTime }} from '@motion';
            export default () => {{
                const [ref, time] = [useRef(null), useTime()];
                useLayoutEffect(() => {{
                    const gl = ref.current.getContext('webgl');
                    gl.clearColor(0, 1, 0, 1);
                    gl.clear(gl.COLOR_BUFFER_BIT);
                    if ({when}) gl.getExtension('WEBGL_lose_context')?.loseContext();
                }}, [time]);
                return <foreignObject width={{1920}} height={{1080}}>
                    <canvas ref={{ref}} style={{{{ width: 800, height: 800 }}}} />
                </foreignObject>;
            }};"
        )
    };
    let lost = scene("scene", &tsx("time > 0"), STILL);
    let mut drawn = 0;
    let one = Browser { workers: 1, ..browser.clone() };
    let error = one.draw(&lost, &quarter(0..2, 1), |_| {
        drawn += 1;
        Ok(())
    });
    let expected = "it lost the graphics that WebGL draws with";
    assert!(matches!(&error, Err(RenderError::Browser(why)) if why == expected), "{error:?}");
    assert_eq!(drawn, 1, "the frame before it is good");

    // A library can have them given back before the frame is taken, with nothing drawn on them yet.
    let back = "import { useLayoutEffect, useRef } from 'react';
        export default () => {
            const ref = useRef(null);
            useLayoutEffect(() => {
                const canvas = ref.current;
                const gl = canvas.getContext('webgl');
                const lose = gl.getExtension('WEBGL_lose_context');
                canvas.addEventListener('webglcontextlost', (event) => {
                    event.preventDefault();
                    // It may be asked for once this event is over.
                    const { port1, port2 } = new MessageChannel();
                    port1.onmessage = () => lose.restoreContext();
                    port2.postMessage(0);
                });
                lose.loseContext();
            }, []);
            return <foreignObject width={1920} height={1080}><canvas ref={ref} /></foreignObject>;
        };";
    let error = one.draw(&scene("scene", back, STILL), &quarter(0..1, 1), |_| Ok(()));
    assert!(matches!(&error, Err(RenderError::Browser(why)) if why == expected), "{error:?}");

    // A browser that loses them only the first time it is started.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("{}-graphics", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("browser.sh");
        let script = format!(
            "#!/bin/sh\nif mkdir '{0}/started' 2>/dev/null; then set -- --user-agent=first \"$@\"; fi\n\
             exec '{1}' \"$@\"\n",
            folder.display(),
            browser.program.display()
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        let once = scene("scene", &tsx("time > 0 && navigator.userAgent === 'first'"), STILL);
        let frames = draw(&Browser { program, ..one }, &once, &quarter(0..3, 1));
        let started = folder.join("started").is_dir();
        let _ = std::fs::remove_dir_all(folder);
        assert!(started);
        assert_eq!(frames.len(), 3);
        assert!(frames.iter().all(|frame| pixel(frame, 400, 400) == [0, 255, 0, 255]));
    }
}
