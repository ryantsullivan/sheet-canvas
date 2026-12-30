//! Films in scenes, on machines that have ffmpeg. CI has one.

mod support;

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use canvas_motion::{Browser, Ffmpeg, Frame, Frames, RenderError, Renderer, Scene};
use support::scene;

const FILM: &str = r##"import { Film } from '@motion';
    export default () => <Film data-dc-id="desk" x={0} y={0} width={1920} height={1080} />;"##;

/// A folder for a test, which goes with it.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("films-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    /// Make a file with ffmpeg.
    fn make(&self, name: &str, args: &[&str]) -> PathBuf {
        let to = self.0.join(name);
        let made = Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).arg(&to).status();
        assert!(made.unwrap().success(), "{name}");
        to
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffmpeg() -> Option<Ffmpeg> {
    let found = Ffmpeg::find();
    if found.is_none() {
        assert!(std::env::var_os("CI").is_none() || cfg!(windows), "CI has to have ffmpeg");
        eprintln!("There is no ffmpeg here, so nothing was drawn.");
    }
    found
}

fn renderer() -> Renderer {
    let program = env!("CARGO_BIN_EXE_canvas-motion").into();
    Renderer { program, workers: 2, ..Renderer::default() }
}

fn shows(film: &str) -> Scene {
    let timeline = format!(r#"{{ "version": 1, "tracks": {{ "desk": {{ "film": {film} }} }} }}"#);
    scene("scene", FILM, &timeline)
}

/// The pixel in the middle of each frame, and what was left out.
fn middles(
    ffmpeg: &Ffmpeg,
    mut scene: Scene,
    frames: &Frames,
    file: &Path,
) -> (Vec<[u8; 4]>, Vec<String>) {
    let find = |src: &str| (src == "media/film").then(|| file.to_owned());
    let _kept = ffmpeg.footage(&mut scene, frames, find, || false).unwrap();
    let mut all = Vec::new();
    let notes = renderer()
        .draw(&scene, frames, |frame| {
            let middle = (frame.height / 2 * frame.width + frame.width / 2) as usize * 4;
            all.push(frame.pixels[middle..middle + 4].try_into().unwrap());
            Ok(())
        })
        .unwrap();
    (all, notes.missing)
}

fn frames(range: std::ops::Range<u32>, fps: u32) -> Frames {
    Frames { fps, range, scale: 0.1 }
}

/// Frame `n` of this film starts at `n * n / 100` seconds and is a grey of `20 + 10 n`.
fn uneven(place: &Place) -> PathBuf {
    let grey = "color=black:s=64x36:r=100:d=0.2,format=gray,geq=lum='20+10*N',setpts='N*N/100/TB'";
    let args = ["-f", "lavfi", "-i", grey, "-fps_mode", "passthrough", "-c:v", "ffv1"];
    place.make("uneven.mkv", &args)
}

#[test]
fn shows_the_frame_that_has_started_last() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("uneven");
    let film = uneven(&place);
    // Times as a timeline has them: on a frame, to the millisecond, or not.
    let times = [(0.2, 0.0, 30), (0.017, 0.0, 60), (0.067, 0.255, 30), (0.2, 1.7, 30)];
    for (film_at, start, fps) in times.into_iter().chain([(0.31, 0.49, 25)]) {
        let piece = format!(
            r#"[{{ "src": "media/film", "at": {film_at}, "in": {start}, "out": {} }}]"#,
            start + 1.0
        );
        let (seen, missing) = middles(&ffmpeg, shows(&piece), &frames(0..fps * 3 / 2, fps), &film);
        assert_eq!(missing, Vec::<String>::new());
        for (number, seen) in seen.iter().enumerate() {
            let time = number as f64 / f64::from(fps) - film_at;
            if !(-0.0005..=1.0 - 0.0005).contains(&time) {
                assert_eq!(seen[3], 0, "nothing at frame {number}");
                continue;
            }
            // The last whole number whose square is not over the time in hundredths.
            let n = ((start + time + 0.001) * 100.0).sqrt().floor();
            let wanted = 20.0 + 10.0 * n;
            let off = (f64::from(seen[0]) - wanted).abs();
            assert!(
                off <= 3.0,
                "at {film_at} in {start}, {fps} fps, frame {number}: {seen:?}, not {wanted}"
            );
        }
    }
}

#[test]
fn a_part_of_the_scene_shows_what_the_whole_does() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("part");
    let film = uneven(&place);
    // A split with the second half played first, and a gap between.
    let split = r#"[{ "src": "media/film", "at": 0, "in": 0.8, "out": 1.6 },
        { "src": "media/film", "at": 1, "in": 0, "out": 0.8 }]"#;
    let (all, _) = middles(&ffmpeg, shows(split), &frames(0..60, 30), &film);
    let (some, _) = middles(&ffmpeg, shows(split), &frames(20..45, 30), &film);
    assert_eq!(all[20..45], some);
    assert_eq!(all[24..30], [[0; 4]; 6]);
    assert!(all[0][0] > all[31][0]);
}

#[test]
fn a_film_that_ends_early_keeps_its_last_frame() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("short");
    let args = ["-f", "lavfi", "-i", "color=red:s=64x36:r=30:d=0.5", "-c:v", "ffv1"];
    let film = place.make("short.mkv", &args);
    let long = r#"[{ "src": "media/film", "at": 0, "out": 2 }]"#;
    let (seen, _) = middles(&ffmpeg, shows(long), &frames(0..60, 30), &film);
    let red = |it: &[u8; 4]| it[0] > 240 && it[1] < 12 && it[3] == 255;
    assert!(seen.iter().all(red), "{seen:?}");
    // Also when none of what is drawn is in the file.
    let (seen, missing) = middles(&ffmpeg, shows(long), &frames(50..52, 30), &film);
    assert!(seen.iter().all(red) && missing.is_empty(), "{seen:?} {missing:?}");
}

#[test]
fn turns_a_film_that_a_phone_stored_on_its_side() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("turned");
    let halves = "color=red:s=64x36:r=10:d=1,drawbox=x=32:w=32:h=36:color=blue:t=fill";
    let args = ["-f", "lavfi", "-i", halves, "-c:v", "libx264", "-pix_fmt", "yuv420p"];
    let flat = place.make("flat.mp4", &args);
    let turned = place.make(
        "turned.mov",
        &["-display_rotation", "90", "-i", flat.to_str().unwrap(), "-c", "copy"],
    );
    let info = ffmpeg.film(&turned).unwrap();
    assert_eq!((info.width, info.height, info.sound), (36, 64, false));
    assert_eq!((info.codec.as_str(), info.seconds, info.fps), ("h264", Some(1.0), 10.0));

    let mut tall = shows(r#"[{ "src": "media/film", "at": 0, "out": 1 }]"#);
    (tall.width, tall.height) = (1080, 1920);
    tall.code = tall.code.replace("1080", "TALL").replace("1920", "1080").replace("TALL", "1920");
    let one = frames(3..4, 10);
    let _kept = ffmpeg.footage(&mut tall, &one, |_| Some(turned.clone()), || false).unwrap();
    let mut ends = Vec::new();
    let draw = |frame: Frame| {
        let row = |y: u32| (y * frame.width + frame.width / 2) as usize * 4;
        ends = [row(10), row(frame.height - 10)].map(|at| frame.pixels[at]).to_vec();
        Ok(())
    };
    renderer().draw(&tall, &one, draw).unwrap();
    // Turned to the left, so what was on the right is on top.
    assert!(ends[0] < 40 && ends[1] > 200, "{ends:?}");
}

#[test]
fn says_which_film_is_not_there() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("missing");
    let broken = place.0.join("broken.mp4");
    std::fs::write(&broken, "not a film").unwrap();
    let one = r#"[{ "src": "media/film", "at": 0, "out": 1 }]"#;
    for file in [&broken, Path::new("/nowhere/film.mp4")] {
        let (_, missing) = middles(&ffmpeg, shows(one), &frames(0..2, 30), file);
        assert_eq!(missing, ["The film media/film cannot be drawn."]);
    }
    let without = renderer().draw(&shows(one), &frames(0..1, 30), |_| Ok(())).unwrap();
    assert_eq!(without.missing, ["The film media/film cannot be drawn."]);
}

#[test]
fn stops_and_leaves_nothing_behind() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("stops");
    let args = ["-f", "lavfi", "-i", "testsrc=s=1280x720:r=30:d=20", "-c:v", "mpeg4"];
    let film = place.make("long.mp4", &args);
    let mut scene = shows(r#"[{ "src": "media/film", "at": 0, "out": 20 }]"#);
    let all = frames(0..600, 30);
    let stopped = ffmpeg.footage(&mut scene, &all, |_| Some(film.clone()), || true);
    assert!(matches!(stopped, Err(RenderError::Stopped)));
    let kept = ffmpeg.footage(&mut scene, &frames(0..3, 30), |_| Some(film.clone()), || false);
    let folder = |scene: &Scene| {
        let films = serde_json::to_value(&scene.films).unwrap();
        PathBuf::from(films[0]["folder"].as_str().unwrap())
    };
    assert!(folder(&scene).join("000002.jpg").is_file());
    drop(kept);
    assert!(!folder(&scene).exists() && !folder(&scene).parent().unwrap().exists());
}

fn keep(all: &mut Vec<Vec<u8>>) -> impl FnMut(Frame) -> Result<(), RenderError> {
    |frame| {
        all.push(frame.pixels.to_vec());
        Ok(())
    }
}

/// The browser path has the same frames, for a scene that also has HTML.
#[test]
fn a_browser_draws_the_same_film() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let bundled = Path::new("/opt/pw-browsers/chromium");
    let found = Browser::find().or_else(|| bundled.is_file().then(|| Browser::new(bundled)));
    let Some(browser) = found else { return eprintln!("There is no Chromium here.") };
    let place = Place::new("browser");
    let args = ["-f", "lavfi", "-i", "testsrc=s=640x360:r=30:d=2", "-pix_fmt", "yuv420p"];
    let film = place.make("film.mp4", &args);
    let mut scene = shows(
        r#"[{ "src": "media/film", "at": 0, "in": 0.5, "out": 0.6 },
            { "src": "media/film", "at": 0.2, "in": 0.6, "out": 1 },
            { "src": "media/film", "at": 0.7, "in": 1.5, "out": 1.8 }]"#,
    );
    let all = Frames { fps: 10, range: 0..9, scale: 0.25 };
    let _kept = ffmpeg.footage(&mut scene, &all, |_| Some(film.clone()), || false).unwrap();
    let (mut page, mut engine) = (Vec::new(), Vec::new());
    let one = Browser { workers: 2, timeout: Duration::from_secs(120), ..browser };
    let notes = one.draw(&scene, &all, keep(&mut page)).unwrap();
    assert_eq!(notes.missing, Vec::<String>::new());
    renderer().draw(&scene, &all, keep(&mut engine)).unwrap();
    for (at, (page, engine)) in page.iter().zip(&engine).enumerate() {
        let off = page.chunks(4).zip(engine.chunks(4));
        let off = off.filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 64)).count();
        let share = off as f64 / (page.len() / 4) as f64;
        println!("{at}: {share:.5}");
        assert!(share < 0.01, "frame {at}: {share} of the pixels are off");
    }
}

/// A recording of a screen on which nothing happens has no frames for a while.
#[test]
fn finds_a_frame_that_started_long_before() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("still");
    let grey = "color=black:s=64x36:r=1:d=3,format=gray,geq=lum='60+60*N',setpts='N*8/TB'";
    let args = ["-f", "lavfi", "-i", grey, "-fps_mode", "passthrough", "-pix_fmt", "yuv420p"];
    let film = place.make("still.mp4", &[&args[..], &["-c:v", "libx264"]].concat());
    let late = r#"[{ "src": "media/film", "at": 0, "in": 7.5, "out": 8.5 }]"#;
    let (seen, _) = middles(&ffmpeg, shows(late), &frames(0..10, 10), &film);
    let greys: Vec<_> = seen.iter().map(|it| (f64::from(it[0]) / 10.0).round() as u32).collect();
    assert_eq!(greys, [6, 6, 6, 6, 6, 12, 12, 12, 12, 12]);
}

#[test]
fn draws_unusual_files() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("unusual");
    let red = "color=red:s=65x37:r=10:d=1";
    let one = r#"[{ "src": "media/film", "at": 0, "out": 1 }]"#;
    let first = |file: &Path| {
        let (seen, missing) = middles(&ffmpeg, shows(one), &frames(2..3, 10), file);
        assert_eq!(missing, Vec::<String>::new(), "{}", file.display());
        seen[0]
    };
    // What a browser records does not say how long it is, so that is measured.
    let live = ["-f", "lavfi", "-i", red, "-c:v", "libvpx", "-live", "1", "-f", "webm"];
    let live = place.make("live.webm", &live);
    assert_eq!(ffmpeg.film(&live).unwrap().seconds, Some(1.0));
    assert!(first(&live)[0] > 230);
    // For a bright screen, with an odd size and without a word on most of its colours.
    // Newer versions of ffmpeg take that from the pictures and not from an option.
    let look = "format=yuv420p10le,setparams=color_trc=smpte2084";
    let bright = ["-f", "lavfi", "-i", red, "-vf", look, "-c:v", "ffv1"];
    let bright = place.make("bright.mkv", &bright);
    assert!(ffmpeg.film(&bright).unwrap().hdr);
    assert_eq!(first(&bright)[3], 255);
    // See-through on the whole frame, half of the way.
    let clear = "color=red@0.5:s=64x36:r=10:d=1,format=yuva420p";
    let clear = ["-f", "lavfi", "-i", clear, "-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p"];
    let seen = first(&place.make("clear.webm", &clear));
    assert!((120..136).contains(&seen[3]) && seen[0] > 230, "{seen:?}");
}

/// The box of a film is the one that it is given, as in a page, and not the picture in it.
#[test]
fn turns_around_a_point_of_its_box() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("box");
    let film = place.make("wide.mkv", &["-f", "lavfi", "-i", "color=red:s=64x32:d=1"]);
    let mut scene = shows(r#"[{ "src": "media/film", "at": 0, "out": 1 }]"#);
    let from = r#""film": ["#;
    let small = r#""origin": [0.5, 0], "scale": [[0, 0.5]], "film": ["#;
    scene.timeline = scene.timeline.replace(from, small);
    let square = "width={1000} height={1000} fit=\"contain\"";
    let tsx = FILM.replace("width={1920} height={1080}", square);
    scene.code = support::scene("scene", &tsx, "{}").code;
    let one = frames(0..1, 10);
    let _kept = ffmpeg.footage(&mut scene, &one, |_| Some(film.clone()), || false).unwrap();
    let mut rows = Vec::new();
    let draw = |frame: Frame| {
        let red = |y: &u32| frame.pixels[((y * frame.width + 50) * 4) as usize] > 128;
        rows = (0..frame.height).filter(red).collect();
        Ok(())
    };
    renderer().draw(&scene, &one, draw).unwrap();
    // The picture is 500 high in the middle of the box, and half of that a quarter down from the top.
    assert_eq!((rows[0], rows.len()), (12, 26));
}

/// What else is in a group with a film stays where it is when the film begins or ends.
#[test]
fn a_group_has_the_whole_box_of_its_film() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("group");
    let film = place.make("wide.mkv", &["-f", "lavfi", "-i", "color=red:s=64x32:d=1"]);
    let tsx = r##"import { Film } from '@motion';
        export default () => <g data-dc-id="card">
            <Film data-dc-id="desk" width={1000} height={1000} fit="contain" />
            <rect x={1000} y={400} width={200} height={200} fill="#ff0000" />
        </g>;"##;
    let timeline = r#"{ "version": 1, "tracks": {
        "card": { "origin": [0.5, 0], "scale": [[0, 0.5]] },
        "desk": { "film": [{ "src": "media/film", "at": 0.5, "out": 1 }] } } }"#;
    let mut scene = scene("scene", tsx, timeline);
    let all = frames(0..10, 10);
    let _kept = ffmpeg.footage(&mut scene, &all, |_| Some(film.clone()), || false).unwrap();
    let mut rows = Vec::new();
    let draw = |frame: Frame| {
        let red = |y: &u32| frame.pixels[((y * frame.width + 85) * 4) as usize] > 128;
        rows.push((0..frame.height).filter(red).collect::<Vec<_>>());
        Ok(())
    };
    renderer().draw(&scene, &all, draw).unwrap();
    assert_eq!(rows[0], (20..30).collect::<Vec<_>>());
    assert_eq!(rows[0], rows[9]);
}

/// The scene is measured at its start, for which a part of it has no frames.
#[test]
fn a_part_that_is_measured_misses_nothing() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("measured");
    let film = uneven(&place);
    let mut scene = shows(r#"[{ "src": "media/film", "at": 0, "out": 1 }]"#);
    scene.timeline = scene.timeline.replace(r#""film""#, r#""scale": [[0, 0.5]], "film""#);
    let (_, missing) = middles(&ffmpeg, scene, &frames(20..22, 30), &film);
    assert_eq!(missing, Vec::<String>::new());
}

/// Not all of these say where their frames are, and ffmpeg would begin at a later one.
#[test]
fn trims_every_kind_of_file() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("index");
    let grey = "color=black:s=64x36:r=10:d=6,format=gray,geq=lum='20+3*N'";
    for name in ["film.ts", "film.flv", "film.mpg", "film.avi", "film.h264", "film.mp4"] {
        let old = name.ends_with("mpg");
        let (codec, rate) = if old { ("mpeg2video", "25") } else { ("libx264", "10") };
        let look = ["-r", rate, "-pix_fmt", "yuv420p", "-c:v", codec, "-g", "20", "-bf", "0"];
        let film = place.make(name, &[&["-f", "lavfi", "-i", grey][..], &look].concat());
        // At the start of a frame and in the middle of one.
        for from in ["1", "1.05"] {
            let trim = format!(r#"[{{ "src": "media/film", "at": 0, "in": {from}, "out": 2 }}]"#);
            let (seen, missing) = middles(&ffmpeg, shows(&trim), &frames(0..9, 10), &film);
            assert_eq!(missing, Vec::<String>::new(), "{name}");
            for (at, seen) in seen.iter().enumerate() {
                let grey = 20.0 + 3.0 * (10 + at) as f64;
                // Some say that their greys go from 16 to 235.
                let off = [grey, (grey - 16.0) * 255.0 / 219.0];
                let off = off.map(|wanted| (f64::from(seen[0]) - wanted).abs());
                let near = if old { 4.0 } else { 1.6 };
                assert!(
                    off[0].min(off[1]) < near,
                    "{name} from {from}, frame {at}: {seen:?}, {grey}"
                );
            }
        }
    }
}

/// The pictures of such a file are not stored in the order they show, as in those of a phone.
#[test]
fn trims_just_before_a_key_frame() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let place = Place::new("order");
    let grey = "color=black:s=64x36:r=10:d=7,format=gray,geq=lum='20+3*N'";
    let open = ["-c:v", "libx264", "-g", "30", "-keyint_min", "30", "-bf", "3"];
    let more = ["-x264-params", "open-gop=1:scenecut=0:b-adapt=0", "-pix_fmt", "yuv420p"];
    for name in ["open.mp4", "open.mkv", "pieces.mp4"] {
        let kind: &[&str] = match name {
            "pieces.mp4" => &["-movflags", "frag_keyframe+empty_moov"],
            _ => &[],
        };
        let film =
            place.make(name, &[&["-f", "lavfi", "-i", grey][..], &open, &more, kind].concat());
        for from in [2.951, 5.951] {
            let trim = format!(r#"[{{ "src": "media/film", "at": 0, "in": {from}, "out": 6.5 }}]"#);
            let (seen, _) = middles(&ffmpeg, shows(&trim), &frames(0..3, 10), &film);
            for (at, seen) in seen.iter().enumerate() {
                let grey = 20.0 + 3.0 * ((from * 10.0_f64).floor() + at as f64);
                let off = [grey, (grey - 16.0) * 255.0 / 219.0];
                let off = off.map(|wanted| (f64::from(seen[0]) - wanted).abs());
                assert!(
                    off[0].min(off[1]) < 1.6,
                    "{name} from {from}, frame {at}: {seen:?}, {grey}"
                );
            }
        }
    }
}
