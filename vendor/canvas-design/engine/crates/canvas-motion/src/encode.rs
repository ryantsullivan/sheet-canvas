//! Turns frames into a video with the machine's ffmpeg, which runs as a process of its own.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::File,
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    thread::{self, JoinHandle},
    time::Duration,
};

use crate::{Frame, RenderError};

/// A kind of file that ffmpeg makes from frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// H.264 and AAC, which play everywhere.
    Mp4,
    /// VP9 and Opus, for web pages.
    WebM,
    /// ProRes 4444 and plain sound, for video editors.
    Mov,
    /// No sound, and at most 256 colours for each scene.
    Gif,
}

impl Format {
    /// Whether it can keep a see-through background.
    pub fn clear(self) -> bool {
        matches!(self, Self::WebM | Self::Mov)
    }

    /// Whether it can hold sound.
    pub fn sound(self) -> bool {
        self.encoders().1.is_some()
    }

    /// The encoders that its frames take, and the one for its sound.
    fn encoders(self) -> (&'static [&'static str], Option<&'static str>) {
        match self {
            Self::Mp4 => (&["libx264"], Some("aac")),
            Self::WebM => (&["libvpx-vp9"], Some("libopus")),
            Self::Mov => (&["prores_ks"], Some("pcm_s16le")),
            Self::Gif => (&["qtrle", "gif"], None),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::WebM => "WebM",
            Self::Mov => "MOV",
            Self::Gif => "GIF",
        }
    }
}

/// The machine's ffmpeg.
#[derive(Clone, Debug)]
pub struct Ffmpeg {
    pub(crate) program: PathBuf,
    /// The names of its encoders.
    encoders: BTreeSet<String>,
}

impl Ffmpeg {
    /// The first on the `PATH` that writes MP4, or the first that runs when none does.
    pub fn find() -> Option<Self> {
        let path = std::env::var_os("PATH")?;
        let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
        let programs = std::env::split_paths(&path).map(|folder| folder.join(&name));
        let mut other = None;
        for found in programs.filter(|program| program.is_file()).filter_map(Self::at) {
            if found.writes(Format::Mp4, true) {
                return Some(found);
            }
            other = other.or(Some(found));
        }
        other
    }

    /// Use this one, such as one that a person chose. It is `None` when it does not run. Not every
    /// ffmpeg has every encoder, so ask [`Ffmpeg::writes`] before using it.
    pub fn at(program: impl Into<PathBuf>) -> Option<Self> {
        let program = program.into();
        // A name without a folder is looked for on the `PATH`. Any other is meant from here, and it is
        // started from other folders too.
        let named = program.components().count() == 1;
        let program =
            if named { program.clone() } else { std::path::absolute(&program).unwrap_or(program) };
        let mut found = Self { program, encoders: BTreeSet::new() };
        let list = found.command().arg("-encoders").output().ok()?;
        let list = String::from_utf8_lossy(&list.stdout);
        // After the legend, each line has flags and then a name: ` V....D libx264  H.264 …`.
        let (_, list) = list.split_once("------")?;
        let names = list.lines().filter_map(|line| line.split_whitespace().nth(1));
        found.encoders = names.map(str::to_owned).collect();
        Some(found)
    }

    /// Whether it has the encoders for this kind of file, with or without sound.
    pub fn writes(&self, format: Format, sound: bool) -> bool {
        let (frames, sounds) = format.encoders();
        let sounds = sounds.filter(|_| sound);
        frames.iter().copied().chain(sounds).all(|name| self.encoders.contains(name))
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
        command
    }

    /// Start an MP4. See [`Ffmpeg::video`].
    pub fn mp4(
        &self,
        to: &Path,
        size: (u32, u32),
        fps: u32,
        sound: Option<&Path>,
    ) -> Result<Video, RenderError> {
        self.video(Format::Mp4, to, size, fps, sound, false)
    }

    /// Start a file of frames of this size, which has to be even both ways. The sound is a WAV file as
    /// long as all the frames together. It is encoded in one piece, because AAC adds a gap wherever
    /// two pieces meet. With `clear`, what the frames leave see-through stays so, in a format that
    /// can. Without it their background has to be solid.
    pub fn video(
        &self,
        format: Format,
        to: &Path,
        size: (u32, u32),
        fps: u32,
        sound: Option<&Path>,
        clear: bool,
    ) -> Result<Video, RenderError> {
        let refuse = |why: &str| Err(broken(format!("{} files {why}", format.name())));
        if !self.writes(format, sound.is_some()) {
            return Err(RenderError::Encoder(format!(
                "this ffmpeg has no encoder for {} files.",
                format.name()
            )));
        }
        if clear && !format.clear() {
            return refuse("have no see-through background");
        }
        if sound.is_some() && !format.sound() {
            return refuse("have no sound");
        }
        if format == Format::Gif && fps > 50 {
            // Browsers take a shorter wait than two hundredths of a second for a tenth.
            return refuse("have at most 50 frames a second");
        }
        // Beside the file and not in its place, so that a render that stops leaves the last one whole.
        let part = Part::beside(to);
        let mut command = self.command();
        command
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", size.0, size.1)])
            .args(["-r", &fps.to_string(), "-i", "pipe:0"]);
        if let Some(sound) = sound {
            command.args(["-f", "wav", "-i"]).arg(file(sound)).args(["-map", "0:v", "-map", "1:a"]);
        }
        // The colours of high definition video, and said so in the file, or players guess.
        let colours = |kind: &str| {
            let filter = format!("scale=out_color_matrix=bt709:out_range=tv,format={kind}");
            let said = ["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"];
            ["-vf".to_owned(), filter].into_iter().chain(said.map(str::to_owned))
        };
        match format {
            Format::Mp4 => command
                .args(colours("yuv420p"))
                .args(["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-tune", "animation"])
                .args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", "-f", "mp4"]),
            Format::WebM => command
                .args(colours(if clear { "yuva420p" } else { "yuv420p" }))
                .args(["-c:v", "libvpx-vp9", "-crf", "24", "-b:v", "0", "-row-mt", "1"])
                .args(["-deadline", "good", "-cpu-used", "4", "-tile-columns", "2"])
                // Its frames that are never shown have no place for the alpha.
                .args(clear.then_some(["-auto-alt-ref", "0"]).into_iter().flatten())
                .args(["-c:a", "libopus", "-b:a", "160k", "-f", "webm"]),
            Format::Mov => command
                .args(colours(if clear { "yuva444p10le" } else { "yuv444p10le" }))
                // With a fixed quality it does not look for the best one, which takes five times as long.
                .args(["-c:v", "prores_ks", "-profile:v", "4444", "-vendor", "apl0", "-q:v", "3"])
                .args(["-alpha_bits", if clear { "16" } else { "0" }])
                .args(["-c:a", "pcm_s16le", "-f", "mov"]),
            // As they are, until the scene is over: its colours are chosen from all its frames. This
            // is quick to write and read, and small where little moves.
            Format::Gif => command.args(["-vf", "format=rgb24", "-c:v", "qtrle", "-f", "mov"]),
        };
        exactly(&mut command);
        command.arg(file(&part.0)).stdin(Stdio::piped());
        let running = Running::start(command)?;
        let gif =
            (format == Format::Gif).then(|| Gif { ffmpeg: self.clone(), fps, scenes: vec![] });
        Ok(Video { running, part, size, count: 0, gif, to: to.to_owned() })
    }
}

/// The same frames give the same file.
fn exactly(command: &mut Command) {
    command.args(["-map_metadata", "-1", "-fflags", "+bitexact", "-y"]);
    command.args(["-flags:v", "+bitexact", "-flags:a", "+bitexact"]);
}

/// A file that is not whole yet, which goes when this does.
struct Part(PathBuf);

impl Part {
    fn beside(to: &Path) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let mut part = to.as_os_str().to_owned();
        part.push(format!(".{}-{count}.part", std::process::id()));
        Self(part.into())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        // There is none any more when it is whole and has its own name.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// An ffmpeg at work, which stops when this goes.
struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    errors: Option<JoinHandle<String>>,
}

impl Running {
    fn start(mut command: Command) -> Result<Self, RenderError> {
        let command = command.stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(broken)?;
        let (stdin, stderr) = (child.stdin.take(), child.stderr.take());
        let errors = thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.map(|mut pipe| pipe.read_to_string(&mut text));
            text
        });
        Ok(Self { child, stdin, errors: Some(errors) })
    }

    /// Wait until its file is whole, or until `stop` says that nobody wants it any more.
    fn finish(&mut self, stop: &dyn Fn() -> bool) -> Result<(), RenderError> {
        drop(self.stdin.take());
        let status = loop {
            if let Some(status) = self.child.try_wait().map_err(broken)? {
                break status;
            }
            if stop() {
                return Err(RenderError::Stopped);
            }
            thread::sleep(Duration::from_millis(10));
        };
        if status.success() { Ok(()) } else { Err(self.why()) }
    }

    fn why(&mut self) -> RenderError {
        drop(self.stdin.take());
        let _ = self.child.wait();
        let said = self.errors.take().and_then(|errors| errors.join().ok()).unwrap_or_default();
        RenderError::Encoder(said.trim().to_owned())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A video that is being written. Dropped before [`Video::finish`], it stops and is not whole.
pub struct Video {
    // Before the file it writes to, which Windows does not remove while it is open.
    running: Running,
    part: Part,
    size: (u32, u32),
    /// How many frames there are, or in a GIF, how many of this scene.
    count: u32,
    gif: Option<Gif>,
    to: PathBuf,
}

impl Video {
    /// Add a frame at the end.
    pub fn add(&mut self, frame: &Frame) -> Result<(), RenderError> {
        if (frame.width, frame.height) != self.size {
            return Err(broken("the frames of a video have to be the same size"));
        }
        self.count += 1;
        let sent = self.running.stdin.as_mut().map(|stdin| stdin.write_all(frame.pixels));
        // A broken pipe only says that ffmpeg has stopped, and ffmpeg says why.
        if matches!(sent, Some(Ok(()))) { Ok(()) } else { Err(self.running.why()) }
    }

    /// Say that the next frame starts another scene. A GIF has colours of its own for each, and the
    /// other formats take no notice. This can wait for scenes before, unless `stop` says that nobody
    /// wants the file any more. That is [`RenderError::Stopped`].
    pub fn cut(&mut self, stop: impl Fn() -> bool) -> Result<(), RenderError> {
        let Some(gif) = self.gif.as_mut().filter(|_| self.count > 0) else { return Ok(()) };
        self.running.finish(&stop)?;
        let next = gif.ffmpeg.video(Format::Gif, &self.to, self.size, gif.fps, None, false)?;
        self.running = next.running;
        gif.colour(std::mem::replace(&mut self.part, next.part), self.count, &self.to, &stop)?;
        self.count = 0;
        Ok(())
    }

    /// Wait until the file is whole.
    pub fn finish(self) -> Result<(), RenderError> {
        self.finish_unless(|| false)
    }

    /// Wait until the file is whole, or until `stop` says that nobody wants it any more. That is
    /// [`RenderError::Stopped`].
    pub fn finish_unless(mut self, stop: impl Fn() -> bool) -> Result<(), RenderError> {
        self.running.finish(&stop)?;
        if let Some(gif) = &mut self.gif {
            let part = std::mem::replace(&mut self.part, Part::beside(&self.to));
            if self.count > 0 {
                gif.colour(part, self.count, &self.to, &stop)?;
            }
            gif.join(&self.part.0, self.size, &stop)?;
        }
        std::fs::rename(&self.part.0, &self.to).map_err(broken)
    }
}

/// A GIF on its way: each scene becomes one by itself, with its own 256 colours, and the end joins them.
/// ffmpeg could do that in one go, but where the colours change it writes every frame whole, which makes
/// the file ten times as large.
struct Gif {
    ffmpeg: Ffmpeg,
    fps: u32,
    scenes: Vec<Coloured>,
}

struct Coloured {
    // Before its files, as in `Video`.
    running: Option<Running>,
    /// The frames as they were drawn, for as long as they are needed.
    from: Option<Part>,
    gif: Part,
    count: u32,
}

impl Gif {
    /// Start to make a GIF of one scene.
    fn colour(
        &mut self,
        from: Part,
        count: u32,
        to: &Path,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), RenderError> {
        // The frames as they were drawn are large, so few scenes wait with theirs.
        let most = thread::available_parallelism().map_or(2, usize::from).min(4);
        let mut at_work = Vec::new();
        for scene in &mut self.scenes {
            if !scene.finished()? {
                at_work.push(scene);
            }
        }
        if at_work.len() >= most {
            at_work[0].finish(stop)?;
        }
        let gif = Part::beside(to);
        let mut command = self.ffmpeg.command();
        // Read twice, once for the colours and once to use them, so that no frame waits in memory.
        for _ in 0..2 {
            command.args(["-threads", "1", "-f", "mov", "-i"]).arg(file(&from.0));
        }
        let filter = "[0:v]palettegen=reserve_transparent=0[colours];[1:v][colours]paletteuse=\
                      dither=bayer:bayer_scale=5:diff_mode=rectangle[all]";
        command.args(["-filter_complex", filter, "-map", "[all]"]);
        command.args(["-f", "gif"]);
        exactly(&mut command);
        command.arg(file(&gif.0)).stdin(Stdio::null());
        let running = Some(Running::start(command)?);
        self.scenes.push(Coloured { running, from: Some(from), gif, count });
        Ok(())
    }

    /// Wait for all scenes and write them one after the other.
    fn join(
        &mut self,
        to: &Path,
        size: (u32, u32),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), RenderError> {
        let out = BufWriter::new(File::create(to).map_err(broken)?);
        let side = |side: u32| u16::try_from(side).map_err(broken);
        let mut out = gif::Encoder::new(out, side(size.0)?, side(size.1)?, &[]).map_err(broken)?;
        out.set_repeat(gif::Repeat::Infinite).map_err(broken)?;
        // A GIF counts in hundredths of a second. Counted from the start, so that no rounding adds up.
        let time = |frame: u32| (u64::from(frame) * 200 / u64::from(self.fps)).div_ceil(2);
        let mut number = 0;
        for scene in &mut self.scenes {
            scene.finish(stop)?;
            let mut options = gif::DecodeOptions::new();
            // The frames are moved as they are.
            options.skip_frame_decoding(true);
            let from = BufReader::new(File::open(&scene.gif.0).map_err(broken)?);
            let mut from = options.read_info(from).map_err(broken)?;
            let colours = from.global_palette().map(<[u8]>::to_vec);
            let end = number + scene.count;
            while let Some(frame) = from.read_next_frame().map_err(broken)? {
                let mut frame = frame.clone();
                frame.palette = frame.palette.take().or_else(|| colours.clone());
                frame.delay = (time(number + 1) - time(number)) as u16;
                out.write_lzw_pre_encoded_frame(&frame).map_err(broken)?;
                number += 1;
            }
            if number != end {
                return Err(broken("the GIF does not have all the frames"));
            }
        }
        out.into_inner().map_err(broken)?.flush().map_err(broken)
    }
}

impl Coloured {
    /// Whether it is done, without waiting.
    fn finished(&mut self) -> Result<bool, RenderError> {
        match self.finish(&|| true) {
            Ok(()) => Ok(true),
            Err(RenderError::Stopped) => Ok(false),
            Err(why) => Err(why),
        }
    }

    fn finish(&mut self, stop: &dyn Fn() -> bool) -> Result<(), RenderError> {
        if let Some(running) = &mut self.running {
            running.finish(stop)?;
        }
        (self.running, self.from) = (None, None);
        Ok(())
    }
}

/// As ffmpeg reads the name of a file. Without this, one with a colon in it names a protocol.
pub(crate) fn file(path: &Path) -> OsString {
    let mut name = OsString::from("file:");
    name.push(path);
    name
}

fn broken(error: impl std::fmt::Display) -> RenderError {
    RenderError::Renderer(error.to_string())
}
