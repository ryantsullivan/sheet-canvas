//! Draws the frames of a scene, in processes of their own.
//!
//! A scene is code, so it never runs in the canvas's own process: a scene that loops or needs too much
//! memory costs a render, not the engine. The processes share the frames out one by one, which works
//! because a frame depends on nothing but the scene and its time.

use std::{
    io::{Read, Write},
    ops::Range,
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    thread,
    time::Duration,
};

use resvg::tiny_skia::{Color, Pixmap};
use serde::{Deserialize, Serialize};

use crate::{
    Notes, RenderError, Scene, limit,
    lottie::{Outlines, Reader},
    scene::Playing,
    words::{Words, steady, wordless, words},
};

const ARG: &str = "--render-scene";

/// The JavaScript engine calls itself for callbacks, and scenes nest them deeply.
const STACK: usize = 256 << 20;

/// The most pixels a frame can have: 8K, both ways up.
const MOST_PIXELS: u64 = 7_680 * 4_320;

/// Which frames to draw, and how.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Frames {
    /// Frames a second. Frame `n` shows the time `n / fps`.
    pub fps: u32,
    /// The numbers of the frames, from 0.
    pub range: Range<u32>,
    /// Pixels for each of the scene's.
    pub scale: f32,
}

impl Frames {
    /// All the frames of a scene.
    pub fn of(scene: &Scene, fps: u32) -> Self {
        let milliseconds = (scene.length * 1_000.0).round();
        let count = (milliseconds * f64::from(fps) / 1_000.0).round().max(1.0);
        Self { fps, range: 0..count as u32, scale: 1.0 }
    }

    /// The size of each frame in pixels. Even both ways, as video needs.
    pub fn size(&self, scene: &Scene) -> Result<(u32, u32), RenderError> {
        let side =
            |side: u32| ((f64::from(side) * f64::from(self.scale) / 2.0).round() * 2.0) as u32;
        let (width, height) = (side(scene.width), side(scene.height));
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MOST_PIXELS {
            return Err(RenderError::Size(format!(
                "A frame of {width} by {height} pixels cannot be drawn. Use a size from 2 by 2 to \
                 7680 by 4320."
            )));
        }
        Ok((width, height))
    }
}

/// One frame: four bytes for each pixel (red, green, blue, alpha), row by row from the top.
pub struct Frame<'a> {
    pub number: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
}

/// Draws scenes, each in processes of its own.
#[derive(Clone, Debug)]
pub struct Renderer {
    /// A program that calls [`run_if_child`]. The running one, unless set.
    pub program: PathBuf,
    /// How long one frame may take.
    pub timeout: Duration,
    /// How much memory one process may use, in bytes.
    pub memory: u64,
    /// How many processes share the frames. As many as there are processors, unless set.
    pub workers: usize,
}

impl Default for Renderer {
    fn default() -> Self {
        Self {
            program: running_program(),
            timeout: Duration::from_secs(20),
            memory: 4 << 30,
            workers: thread::available_parallelism().map_or(2, usize::from),
        }
    }
}

/// Still the right file after an update has replaced it on disk. Windows does not let one do that.
fn running_program() -> PathBuf {
    match cfg!(windows) {
        true => std::env::current_exe().unwrap_or_default(),
        false => "/proc/self/exe".into(),
    }
}

/// What one process has to do: every `step`th frame from `first`.
#[derive(Serialize, Deserialize)]
struct Job {
    scene: Scene,
    frames: Frames,
    step: u32,
    memory: u64,
    want: Want,
}

/// What to say of each frame.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Want {
    Pixels,
    /// What it is made of, as [`Outlines`]. Nothing is painted.
    Outlines,
    /// The [`Words`] on it.
    Words,
}

/// What a process says, before the pixels or the outlines of a frame if there are any.
#[derive(Serialize, Deserialize)]
enum Said {
    Frame { bytes: usize },
    Done(Notes),
    Failed(RenderError),
}

impl Renderer {
    /// Draw frames and hand them over in order. Blocks until they are all drawn.
    pub fn draw(
        &self,
        scene: &Scene,
        frames: &Frames,
        mut each: impl FnMut(Frame) -> Result<(), RenderError>,
    ) -> Result<Notes, RenderError> {
        let (width, height) = frames.size(scene)?;
        self.each(scene, frames, Want::Pixels, |number, pixels| {
            each(Frame { number, width, height, pixels: &pixels })
        })
    }

    /// Hand over what each frame is made of, in order.
    pub(crate) fn outlines(
        &self,
        scene: &Scene,
        frames: &Frames,
        mut each: impl FnMut(u32, Outlines) -> Result<(), RenderError>,
    ) -> Result<Notes, RenderError> {
        self.each(scene, frames, Want::Outlines, |number, outlines| {
            each(number, serde_json::from_slice(&outlines).map_err(broken)?)
        })
    }

    /// The words that one moment of a scene shows, to check them, and what the scene is that no frame shows.
    /// The frame before is drawn too, so films need that one as well.
    pub fn words(
        &self,
        scene: &Scene,
        fps: u32,
        frame: u32,
    ) -> Result<(Vec<Words>, Notes), RenderError> {
        // Half the size tells the colours apart, and is drawn sooner.
        let frames = Frames { fps, range: frame.saturating_sub(1)..frame + 1, scale: 0.5 };
        let one = Self { workers: 1, ..self.clone() };
        let (mut before, mut found) = (None, Vec::new());
        let notes = one.each(scene, &frames, Want::Words, |_, words| {
            let words = serde_json::from_slice(&words).map_err(broken)?;
            let last = std::mem::replace(&mut found, words);
            before = (frames.range.len() > 1).then_some(last);
            Ok(())
        })?;
        if let Some(before) = before {
            steady(&mut found, &before);
        }
        Ok((found, notes))
    }

    fn each(
        &self,
        scene: &Scene,
        frames: &Frames,
        want: Want,
        mut each: impl FnMut(u32, Vec<u8>) -> Result<(), RenderError>,
    ) -> Result<Notes, RenderError> {
        let count = frames.range.len();
        let step = self.workers.clamp(1, count.max(1)) as u32;
        let mut workers = (0..step)
            .map(|at| {
                let range = frames.range.start + at..frames.range.end;
                let frames = Frames { range, ..frames.clone() };
                let job = Job { scene: scene.clone(), frames, step, memory: self.memory, want };
                self.start(&job)
            })
            .collect::<Result<Vec<_>, _>>()?;
        for number in frames.range.clone() {
            let worker = &mut workers[((number - frames.range.start) % step) as usize];
            match worker.hear(self.timeout)? {
                (Said::Frame { .. }, frame) => each(number, frame)?,
                (Said::Failed(why), _) => return Err(why),
                (Said::Done(_), _) => return Err(stopped()),
            }
        }
        let mut notes = Notes::default();
        for (at, worker) in workers.iter_mut().enumerate() {
            match worker.hear(self.timeout)?.0 {
                Said::Done(first) if at == 0 => notes = first,
                Said::Done(more) => notes.add(more),
                Said::Failed(why) => return Err(why),
                Said::Frame { .. } => return Err(stopped()),
            }
        }
        Ok(notes)
    }

    /// One moment of a scene as a PNG.
    pub fn still(
        &self,
        scene: &Scene,
        fps: u32,
        frame: u32,
        scale: f32,
    ) -> Result<(Vec<u8>, Notes), RenderError> {
        let frames = Frames { fps, range: frame..frame + 1, scale };
        let mut png = Vec::new();
        let notes = self.draw(scene, &frames, |frame| {
            png = encode_png(&frame)?;
            Ok(())
        })?;
        Ok((png, notes))
    }

    fn start(&self, job: &Job) -> Result<Worker, RenderError> {
        let input = serde_json::to_vec(job).map_err(broken)?;
        let mut child = Command::new(&self.program)
            .arg(ARG)
            .env_clear()
            // Where Windows finds its own libraries.
            .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(broken)?;
        let limits = limit::on_child(&child, self.memory);
        if limits.is_err() {
            let _ = child.kill();
        }
        let limits = limits.map_err(broken)?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        // A child that has stopped closes both pipes, so neither thread outlives it. The queue is
        // short, so that a process that is ahead waits instead of filling the memory.
        let (send, heard) = sync_channel(1);
        thread::spawn(move || {
            stdin.map(|mut pipe: ChildStdin| pipe.write_all(&input));
        });
        thread::spawn(move || {
            let mut stdout = stdout?;
            loop {
                let mut size = [0; 4];
                stdout.read_exact(&mut size).ok()?;
                let mut text = vec![0; u32::from_le_bytes(size) as usize];
                stdout.read_exact(&mut text).ok()?;
                let said: Said = serde_json::from_slice(&text).ok()?;
                let mut pixels = Vec::new();
                if let Said::Frame { bytes } = said {
                    pixels.reserve_exact(bytes);
                    let read = (&mut stdout).take(bytes as u64).read_to_end(&mut pixels).ok()?;
                    (read == bytes).then_some(())?;
                }
                send.send((said, pixels)).ok()?;
            }
            #[allow(unreachable_code)]
            Some(())
        });
        Ok(Worker { child, heard, _limits: limits })
    }
}

struct Worker {
    child: Child,
    _limits: limit::Held,
    heard: Receiver<(Said, Vec<u8>)>,
}

impl Worker {
    fn hear(&mut self, timeout: Duration) -> Result<(Said, Vec<u8>), RenderError> {
        self.heard.recv_timeout(timeout).map_err(|error| match error {
            RecvTimeoutError::Timeout => RenderError::TimedOut(timeout),
            RecvTimeoutError::Disconnected => stopped(),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn stopped() -> RenderError {
    RenderError::Stopped
}

fn broken(error: impl std::fmt::Display) -> RenderError {
    RenderError::Renderer(error.to_string())
}

/// A frame as a PNG.
pub fn encode_png(frame: &Frame) -> Result<Vec<u8>, RenderError> {
    let size = resvg::tiny_skia::IntSize::from_wh(frame.width, frame.height);
    let mut pixels = frame.pixels.to_vec();
    // A picture in memory holds colours that are already dimmed by their alpha.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        pixel[..3].iter_mut().for_each(|c| *c = ((u16::from(*c) * alpha + 127) / 255) as u8);
    }
    size.and_then(|size| Pixmap::from_vec(pixels, size))
        .ok_or_else(|| broken("the frame has another size"))?
        .encode_png()
        .map_err(broken)
}

/// Draw frames and exit, if this process was started to do that. Call it first in `main`, before
/// starting threads or reading arguments.
pub fn run_if_child() {
    if std::env::args().nth(1).as_deref() != Some(ARG) {
        return;
    }
    let work = || -> Result<Notes, RenderError> {
        let mut input = Vec::new();
        std::io::stdin().read_to_end(&mut input).map_err(broken)?;
        let job: Job = serde_json::from_slice(&input).map_err(broken)?;
        limit::in_child(Some(job.memory)).map_err(broken)?;
        let run = move || run(&job);
        let thread = thread::Builder::new().stack_size(STACK).spawn(run).map_err(broken)?;
        thread.join().unwrap_or(Err(RenderError::Stopped))
    };
    let last = match work() {
        Ok(notes) => Said::Done(notes),
        Err(why) => Said::Failed(why),
    };
    std::process::exit(i32::from(say(&last, &[]).is_err()));
}

fn say(said: &Said, pixels: &[u8]) -> std::io::Result<()> {
    let text = serde_json::to_vec(said)?;
    let mut out = std::io::stdout().lock();
    out.write_all(&(text.len() as u32).to_le_bytes())?;
    out.write_all(&text)?;
    out.write_all(pixels)?;
    out.flush()
}

fn run(job: &Job) -> Result<Notes, RenderError> {
    let Job { scene, frames, step, .. } = job;
    let size = frames.size(scene)?;
    let background = scene.background.as_deref().map(colour).transpose()?;
    let mut playing = Playing::start(scene)?;
    let mut reader = Reader::default();
    // Many frames are the same as the one before.
    let mut last: Option<(String, Vec<u8>)> = None;
    for number in frames.range.clone().step_by(*step as usize) {
        let svg = playing.frame(f64::from(number) / f64::from(frames.fps))?;
        let pixels = match last.take() {
            Some((same, pixels)) if same == svg => pixels,
            _ if job.want == Want::Outlines => {
                let outlines = reader.read(&playing.painter.read(&svg, true)?);
                serde_json::to_vec(&outlines).map_err(broken)?
            }
            _ if job.want == Want::Words => {
                let tree = playing.painter.read(&svg, true)?;
                let drawn = playing.painter.paint(&wordless(&svg), size, background)?;
                let mut all = words(&tree, &drawn);
                for words in &mut all {
                    words.text = playing.painter.spelled(&words.text);
                    for ink in &mut words.inks {
                        ink.text = playing.painter.spelled(&ink.text);
                    }
                }
                serde_json::to_vec(&all).map_err(broken)?
            }
            _ => plain(playing.painter.paint(&svg, size, background)?),
        };
        say(&Said::Frame { bytes: pixels.len() }, &pixels).map_err(broken)?;
        last = Some((svg, pixels));
    }
    Ok(playing.notes())
}

/// The pixels with the alpha apart from the colours, as other programs have them.
pub(crate) fn plain(pixmap: Pixmap) -> Vec<u8> {
    let mut pixels = pixmap.take();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            let full = |c: u8| ((u32::from(c) * 255 + alpha / 2) / alpha).min(255) as u8;
            pixel[..3].iter_mut().for_each(|c| *c = full(*c));
        }
    }
    pixels
}

pub(crate) fn colour(text: &str) -> Result<Color, RenderError> {
    let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6);
    let number = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
    let [_, r, g, b] = number
        .ok_or_else(|| {
            RenderError::Scene(format!(
                "The background \"{text}\" is not a colour such as #336699."
            ))
        })?
        .to_be_bytes();
    Ok(Color::from_rgba8(r, g, b, 255))
}
