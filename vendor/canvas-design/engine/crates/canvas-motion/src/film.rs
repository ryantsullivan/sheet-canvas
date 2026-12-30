//! The films of a scene. The machine's ffmpeg writes the frames that are needed to a folder, and what
//! draws the scene reads them there as pictures. So a scene can show whatever ffmpeg reads, without a
//! browser.
//!
//! At the time `t` a piece shows the last frame of its file that starts at or before `in + t - at`, to
//! within a millisecond, since times in a timeline are whole ones. `pieceAt` in `src/motion/timeline.ts`
//! works the moment out in the same way.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::Duration,
};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Ffmpeg, Frames, Piece, RenderError, SAME_TIME, Scene, Timeline, browser::private, encode::file,
};

/// How far a film may be ahead, because times in a timeline are rounded to a millisecond.
const EARLY: f64 = 0.001;

/// How the name of a film's picture starts. No import does.
const NAMED: &str = "film:";

/// What a film file is.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FilmInfo {
    /// Measured when the file does not say, as with some recordings. `None` when that fails too.
    pub seconds: Option<f64>,
    /// As it shows, after a turn that the file asks for.
    pub width: u32,
    pub height: u32,
    /// Frames a second, on average.
    pub fps: f64,
    /// Whether it has sound.
    pub sound: bool,
    /// Such as `h264`.
    pub codec: String,
    /// How its colours are written, or nothing when the file does not say.
    pub matrix: Option<String>,
    /// Made for bright screens, with colours that others cannot show.
    pub hdr: bool,
    /// Has see-through parts.
    pub alpha: bool,
    /// How long before a moment ffmpeg has to be asked to begin, in seconds, to have the frame of that
    /// moment. Nothing when only reading it from its start is sure to be right.
    #[serde(skip)]
    early: Option<f64>,
}

/// Frames of a film in a folder, one after another at the pace of the video that is being made.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reel {
    src: String,
    folder: PathBuf,
    /// The moment of the film that the first one shows.
    start: f64,
    fps: u32,
    /// How many were asked for, and how many there are. The film can end before.
    asked: u32,
    count: u32,
    /// `jpg`, or `png` for a film with see-through parts.
    kind: String,
}

/// The folder with the frames, which goes when this is dropped.
pub struct Footage {
    folder: Option<PathBuf>,
}

impl Drop for Footage {
    fn drop(&mut self) {
        if let Some(folder) = &self.folder {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// The piece that is on the frame at a time, and the moment of its file that shows.
pub(crate) fn at(pieces: &[Piece], time: f64) -> Option<(&Piece, f64)> {
    let now = time + SAME_TIME;
    let piece = pieces.iter().rfind(|piece| piece.at <= now)?;
    (now < piece.until()).then(|| (piece, piece.from() + time - piece.at + EARLY))
}

/// The film and the moment in the name of a picture.
pub(crate) fn named(name: &str) -> Option<(&str, f64)> {
    let (src, time) = name.strip_prefix(NAMED)?.rsplit_once('@')?;
    Some((src, time.parse().ok()?))
}

/// The picture that a film shows at a moment.
pub(crate) fn still(reels: &[Reel], src: &str, time: f64) -> Option<Vec<u8>> {
    let number = reels.iter().filter(|reel| reel.src == src && reel.count > 0).find_map(|reel| {
        let number = (time - reel.start) * f64::from(reel.fps);
        let whole = number.round();
        let here = (number - whole).abs() < 0.01 && (0.0..f64::from(reel.asked)).contains(&whole);
        here.then(|| (reel, (whole as u32).min(reel.count - 1)))
    });
    let (reel, number) = number?;
    std::fs::read(reel.picture(number)).ok()
}

impl Reel {
    fn picture(&self, number: u32) -> PathBuf {
        self.folder.join(format!("{number:06}.{}", self.kind))
    }
}

/// The largest that a property gets, or 1.
fn most(properties: &IndexMap<String, crate::Keys>, name: &str) -> f64 {
    let keys = properties.get(name).into_iter().flatten();
    let values = keys.map(|key| match key.value {
        crate::Value::Number(value) => value.abs(),
        crate::Value::Text(_) => 1.0,
    });
    values.fold(1.0, f64::max)
}

impl Ffmpeg {
    /// What a film is, as the ffprobe says that comes with ffmpeg.
    pub fn film(&self, path: &Path) -> Option<FilmInfo> {
        let said = self.probe(path, &["-show_format", "-show_streams"])?;
        let streams = said["streams"].as_array()?;
        let of = |kind: &'static str| streams.iter().filter(move |it| it["codec_type"] == kind);
        // The picture on the sleeve of a song is one too.
        let film = of("video").find(|it| it["disposition"]["attached_pic"] != 1)?;
        let number = |value: &Value| value.as_str().and_then(|text| text.parse::<f64>().ok());
        let side = |name: &str| film[name].as_u64().and_then(|side| u32::try_from(side).ok());
        let (mut width, mut height) = (side("width")?, side("height")?);
        // Pixels that are not square.
        if let Some((x, y)) = film["sample_aspect_ratio"].as_str().and_then(|it| it.split_once(':'))
            && let (Ok(x), Ok(y)) = (x.parse::<f64>(), y.parse::<f64>())
            && x > 0.0
            && y > 0.0
        {
            width = (f64::from(width) * x / y).round() as u32;
        }
        let turns = film["side_data_list"].as_array().into_iter().flatten();
        let turn = turns.filter_map(|it| it["rotation"].as_f64()).next().unwrap_or_default();
        if (turn.abs() / 90.0).round() % 2.0 == 1.0 {
            (width, height) = (height, width);
        }
        let fps = film["avg_frame_rate"].as_str().and_then(|rate| {
            let (frames, seconds) = rate.split_once('/')?;
            Some(frames.parse::<f64>().ok()? / seconds.parse::<f64>().ok()?)
        });
        let seconds = number(&film["duration"])
            .or_else(|| number(&said["format"]["duration"]))
            .or_else(|| self.measure(path, film["index"].as_u64()?));
        let pixels = film["pix_fmt"].as_str().unwrap_or_default();
        let clear = ["yuva", "rgba", "argb", "bgra", "abgr", "gbrap", "ya", "pal8"];
        let container = said["format"]["format_name"].as_str().unwrap_or_default();
        let is = |names: &[&str]| container.split(',').any(|name| names.contains(&name));
        // Some have no list of where their frames are, and ffmpeg begins at a later key frame.
        // In an MP4 whose pictures are not stored in the order they show, it can be the one just after.
        let early = if is(&["matroska"]) {
            Some(0.0)
        } else if is(&["mp4"]) {
            Some(1.0)
        } else {
            is(&["mpegts", "mpeg", "flv"]).then_some(30.0)
        };
        let transfer = film["color_transfer"].as_str().unwrap_or_default();
        Some(FilmInfo {
            seconds,
            width,
            height,
            fps: fps.filter(|fps| fps.is_finite()).unwrap_or_default(),
            sound: of("audio").next().is_some(),
            codec: film["codec_name"].as_str().unwrap_or_default().to_owned(),
            matrix: film["color_space"].as_str().filter(|it| *it != "unknown").map(str::to_owned),
            alpha: clear.iter().any(|name| pixels.starts_with(name))
                || ["alpha_mode", "ALPHA_MODE"].iter().any(|name| film["tags"][name] == "1"),
            early,
            hdr: ["smpte2084", "arib-std-b67"].contains(&transfer),
        })
    }

    /// How long a film is that does not say, such as one that a browser recorded: until its last frame
    /// is over.
    fn measure(&self, path: &Path, stream: u64) -> Option<f64> {
        let entries = "packet=pts_time,duration_time";
        let said =
            self.probe(path, &["-select_streams", &stream.to_string(), "-show_entries", entries])?;
        let number = |value: &Value| value.as_str().and_then(|text| text.parse::<f64>().ok());
        let ends = said["packets"].as_array()?.iter().filter_map(|packet| {
            Some(number(&packet["pts_time"])? + number(&packet["duration_time"]).unwrap_or(0.0))
        });
        ends.reduce(f64::max)
    }

    fn probe(&self, path: &Path, about: &[&str]) -> Option<Value> {
        let name = format!("ffprobe{}", std::env::consts::EXE_SUFFIX);
        let beside = self.program.with_file_name(&name);
        let probe = if beside.is_file() { beside } else { name.into() };
        let mut command = Command::new(probe);
        command.args(["-v", "error", "-print_format", "json"]).args(about).arg(file(path));
        let said = command.stdin(Stdio::null()).output().ok()?;
        serde_json::from_slice(&said.stdout).ok()
    }

    /// The start of a chain of filters, after which a film has the colours of an ordinary screen and
    /// says so. What a file does not say goes by its size, as in a browser.
    pub fn colours(&self, film: &FilmInfo) -> String {
        let guess = if film.height.min(film.width) >= 720 { "bt709" } else { "smpte170m" };
        if film.hdr && self.has_filter("zscale") {
            // Not every file says all of it, and an odd size has no halves for its colours.
            return "setparams=colorspace=bt2020nc:color_primaries=bt2020,format=yuv444p10le,\
                    zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
                    tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv444p,"
                .into();
        }
        match film.matrix {
            Some(_) => String::new(),
            None => format!("setparams=colorspace={guess},"),
        }
    }

    fn has_filter(&self, name: &str) -> bool {
        let list = self.command().arg("-filters").output();
        list.is_ok_and(|list| {
            String::from_utf8_lossy(&list.stdout)
                .lines()
                .any(|line| line.split_whitespace().nth(1) == Some(name))
        })
    }

    /// Have the frames ready that these frames of a scene show of its films. `find` says where a
    /// film is. One that is not there or cannot be read is left out, and the notes of the drawing say
    /// so. Keep the answer until the scene is drawn. `stop` is asked now and then.
    pub fn footage(
        &self,
        scene: &mut Scene,
        frames: &Frames,
        find: impl Fn(&str) -> Option<PathBuf>,
        stop: impl Fn() -> bool,
    ) -> Result<Footage, RenderError> {
        scene.films.clear();
        let mut footage = Footage { folder: None };
        let timeline = Timeline::parse(&scene.timeline)
            .map_err(|error| RenderError::Timeline(error.to_string()))?;
        let films =
            timeline.tracks.values().filter_map(|track| Some((track, track.film.as_ref()?)));
        let pieces = films.flat_map(|(track, film)| film.iter().map(move |piece| (track, piece)));
        let (width, height) = frames.size(scene)?;
        let zoom = most(&timeline.camera.properties, "zoom");
        for (track, piece) in pieces {
            // How much larger than the frame it can show.
            let side = |name: &str| most(&track.properties, name);
            let closer = zoom * side("scale") * side("scaleX").max(side("scaleY"));
            let size = (f64::from(width) * closer, f64::from(height) * closer);
            let time = |number: u32| f64::from(number) / f64::from(frames.fps);
            let on = |number: &u32| at(std::slice::from_ref(piece), time(*number)).is_some();
            let Some(first) = frames.range.clone().find(on) else { continue };
            let asked = (first..frames.range.end).take_while(on).count() as u32;
            let start = at(std::slice::from_ref(piece), time(first)).map_or(0.0, |(_, at)| at);
            let same = |reel: &Reel| {
                reel.src == piece.src && reel.asked >= asked && (reel.start - start).abs() < 1e-6
            };
            if scene.films.iter().any(same) {
                continue;
            }
            // ffmpeg runs in another folder.
            let path = find(&piece.src).and_then(|path| std::path::absolute(path).ok());
            let Some(path) = path else { continue };
            let Some(info) = self.film(&path) else { continue };
            let all = match &footage.folder {
                Some(folder) => folder.clone(),
                None => footage.folder.insert(folder().map_err(broken)?).clone(),
            };
            let folder = all.join(scene.films.len().to_string());
            std::fs::create_dir(&folder).map_err(broken)?;
            let kind = if info.alpha { "png" } else { "jpg" }.to_owned();
            let (src, fps) = (piece.src.clone(), frames.fps);
            let mut reel = Reel { src, folder, start, fps, asked, count: 0, kind };
            self.write_reel(&mut reel, &path, &info, size, &stop)?;
            scene.films.push(reel);
        }
        Ok(footage)
    }

    fn write_reel(
        &self,
        reel: &mut Reel,
        path: &Path,
        info: &FilmInfo,
        size: (f64, f64),
        stop: &impl Fn() -> bool,
    ) -> Result<(), RenderError> {
        // No larger than it can show, and never larger than it is.
        let (width, height) = (f64::from(info.width.max(1)), f64::from(info.height.max(1)));
        let part = (size.0 / width).max(size.1 / height).min(1.0);
        let side = |side: f64| ((side * part).round() as u32).max(2);
        let look = format!(
            "{colours}scale={width}:{height}:flags=bicubic+accurate_rnd+full_chroma_int:\
             out_color_matrix=bt601:out_range=pc,setsar=1,format={format}",
            colours = self.colours(info),
            width = side(width),
            height = side(height),
            format = if info.alpha { "rgba" } else { "yuvj444p" },
        );
        let begin = |moment: f64| info.early.map_or(0.0, |early| (moment - early).max(0.0));
        let input = |from: f64| {
            let mut command = self.command();
            // Only these decoders read the see-through parts of a WebM.
            match (info.alpha, info.codec.as_str()) {
                (true, "vp8") => drop(command.args(["-c:v", "libvpx"])),
                (true, "vp9") => drop(command.args(["-c:v", "libvpx-vp9"])),
                _ => {}
            }
            let from = begin(from);
            // Not every kind can be asked, also not for 0.
            if from > 0.0 {
                command.args(["-noaccurate_seek", "-ss", &format!("{from:.6}")]);
            }
            command.arg("-i").arg(file(path));
            command.args(["-map", "0:V:0", "-an", "-sn", "-dn", "-fps_mode", "passthrough"]);
            command.args(match info.alpha {
                true => ["-c:v", "png", "-compression_level", "1"],
                false => ["-c:v", "mjpeg", "-q:v", "2"],
            });
            command.current_dir(&reel.folder);
            command
        };
        // The first moment is most often in the middle of a frame, which started before it. So ffmpeg
        // hands on what it reads before that moment too, from the key frame on, at times below 0.
        // Rounding up puts a frame at the first step when it has started, and it stays until the next.
        let before = reel.start - begin(reel.start);
        let pace = format!(
            "settb=1/1000000,setpts=PTS-{before:.6}/TB,fps=fps={}:start_time=0:round=up,{look}",
            reel.fps
        );
        let mut all = input(reel.start);
        all.args(["-vf", &pace, "-frames:v", &reel.asked.to_string()]);
        // A name in a folder and not a path, in which a `%` would count.
        all.args(["-f", "image2", "-start_number", "0"]).arg(format!("%06d.{}", reel.kind));
        // One that stops halfway would stand still from there on, so it is left out and said so.
        if !run(all, stop)? {
            return Ok(());
        }
        let there = (0..reel.asked).take_while(|number| reel.picture(*number).is_file());
        reel.count = there.count() as u32;
        if reel.count == 0 {
            // The file ends before the first moment, so its last frame is the one that stays. Each
            // frame near the end takes the place of the one before.
            let near = info.seconds.map_or(0.0, |seconds| (seconds - 1.0).max(0.0));
            let mut last = input(near);
            last.args(["-vf", &look, "-f", "image2", "-update", "1"]);
            last.arg(format!("000000.{}", reel.kind));
            let made = run(last, stop)? && reel.picture(0).is_file();
            reel.count = u32::from(made);
        }
        Ok(())
    }
}

/// Run a program to its end, or until `stop` says so. Answers whether it did what it was asked.
fn run(mut command: Command, stop: &impl Fn() -> bool) -> Result<bool, RenderError> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(broken)?;
    loop {
        if let Some(status) = child.try_wait().map_err(broken)? {
            return Ok(status.success());
        }
        if stop() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RenderError::Stopped);
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// A new folder that only this user can open.
fn folder() -> std::io::Result<PathBuf> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    loop {
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("canvas-films-{}-{count}", std::process::id());
        let folder = std::path::absolute(std::env::temp_dir().join(name))?;
        match private(&folder) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            made => return made.map(|()| folder),
        }
    }
}

fn broken(error: impl std::fmt::Display) -> RenderError {
    RenderError::Renderer(error.to_string())
}
