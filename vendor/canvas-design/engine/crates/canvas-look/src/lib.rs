//! Draws a React artboard to a PNG with no browser, so Claude can see a design while no page is open.
//!
//! The design runs in a JavaScript engine written in Rust ([Boa]), on a small DOM, and is laid out and
//! painted by a CSS engine written in Rust ([Takumi]). It needs no network and no files. Characters that
//! none of its fonts has come from the machine's. It is not a browser: [`Picture::missing`] says what it could not draw, and a canvas should
//! pass that on with the picture.
//!
//! A design is code, so it runs in a child process with a time limit and a memory limit. The child is
//! the same program, started again, which is why a canvas calls [`run_if_child`] first in its `main`.
//!
//! [Boa]: https://boajs.dev
//! [Takumi]: https://takumi.kane.tw

mod boxes;
mod child;
mod css;
mod limit;
mod lost;
mod machine;
mod page;
mod paint;
mod parts;

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub use child::run_if_child;
pub use parts::{Align, Area, Gradient, Is, Look, Part, Rgba, Row, Run, Shadow};

/// Everything a picture is made from. Nothing else is read.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Artboard {
    /// The compiled artboard: an ES module whose default export is a component.
    pub code: String,
    /// The props to give the component, as a JSON object.
    pub props: serde_json::Value,
    /// Other ES modules by the name the design imports them with, such as `@kit`. React is built in.
    pub modules: BTreeMap<String, String>,
    /// All the styles, in order. Fonts in `@font-face` are `data:` addresses or names in `assets`.
    pub css: String,
    /// Images by the name the design imports them with. The import gives an address for `src`. Fonts
    /// go here too, by the address `@font-face` has for them.
    #[serde(with = "files")]
    pub assets: BTreeMap<String, Vec<u8>>,
    /// Attributes of the root element, such as `data-theme`.
    pub attributes: BTreeMap<String, String>,
    /// The size of the frame, in CSS pixels.
    pub width: u32,
    pub height: u32,
    /// Draw all of a design that is taller than its frame.
    pub whole: bool,
    /// Pixels for each CSS pixel.
    pub scale: f32,
    /// What `prefers-color-scheme` answers.
    pub dark: bool,
    /// Also say what the picture is made of, in [`Picture::parts`] and [`Picture::places`].
    pub parts: bool,
    /// Also draw it as shapes, in [`Picture::svg`].
    pub svg: bool,
    /// Fonts of this machine, which [`Renderer::draw`] fills in when the picture needs them.
    pub borrowed: Vec<PathBuf>,
}

impl Default for Artboard {
    fn default() -> Self {
        Self {
            code: String::new(),
            props: serde_json::json!({}),
            modules: BTreeMap::new(),
            css: String::new(),
            assets: BTreeMap::new(),
            attributes: BTreeMap::new(),
            width: 1280,
            height: 800,
            whole: false,
            scale: 1.0,
            dark: false,
            parts: false,
            svg: false,
            borrowed: Vec::new(),
        }
    }
}

/// A drawn artboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Picture {
    #[serde(with = "bytes")]
    pub png: Vec<u8>,
    /// The size of the picture, in its own pixels.
    pub width: u32,
    pub height: u32,
    /// What a browser would show and this picture may not, in sentences.
    ///
    /// They are for the person whose design it is, and name what is on the page.
    pub missing: Vec<String>,
    /// The styles behind those sentences that the painter does not know, as CSS, for whoever writes the
    /// design.
    pub styles: Vec<String>,
    /// Characters that no font here or on this machine has. The picture has a box for each.
    pub unwritten: Vec<char>,
    /// Errors the design threw and carried on from.
    pub errors: Vec<String>,
    /// What it is made of, when [`Artboard::parts`] asks for it.
    pub parts: Vec<Part>,
    /// Where each element with a `data-dc-id` shows, with the parts. One that repeats has several places,
    /// and so has one inside a text, for each line.
    pub places: BTreeMap<String, Vec<Area>>,
    /// The links that lead to an address on the web, to a mail or to a phone number, with the parts.
    pub leads: Vec<Lead>,
    /// The same picture as an SVG document whose text is shapes, when [`Artboard::svg`] asks for it.
    pub svg: Option<String>,
}

/// A link that leads out of the design.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lead {
    /// The `data-dc-id` of the link, or of the nearest element around it that has one.
    pub element: Option<String>,
    pub to: String,
    /// Where it shows: one for each line, when it is in a text.
    pub areas: Vec<Area>,
}

/// Why there is no picture. The text is written for Claude.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LookError {
    /// The design does not run. Holds what it threw.
    Design(String),
    /// The design took longer than [`Renderer::timeout`].
    TimedOut(Duration),
    /// The design needed more than [`Renderer::memory`], or crashed the renderer.
    Stopped,
    /// The picture asked for is empty or too large.
    Size(String),
    /// The renderer itself could not start or answer.
    Renderer(String),
}

impl std::fmt::Display for LookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Design(why) => write!(f, "The design does not run: {why}"),
            Self::TimedOut(limit) => write!(
                f,
                "The design was still busy after {} seconds, so it was stopped. Look for a loop that \
                 does not end, or an effect that sets state every time it runs.",
                limit.as_secs_f32()
            ),
            Self::Stopped => f.write_str(
                "The design used more memory than a picture may, or is something the renderer cannot \
                 draw. Look for very large lists or images.",
            ),
            Self::Size(why) => f.write_str(why),
            Self::Renderer(why) => write!(f, "The renderer did not work: {why}"),
        }
    }
}

impl std::error::Error for LookError {}

/// Draws artboards, each in a process of its own.
#[derive(Debug, Clone)]
pub struct Renderer {
    /// A program that calls [`run_if_child`]. The running one, unless set.
    pub program: PathBuf,
    /// How long one picture may take.
    pub timeout: Duration,
    /// How much memory one picture may use, in bytes.
    pub memory: u64,
}

impl Default for Renderer {
    fn default() -> Self {
        Self { program: running_program(), timeout: Duration::from_secs(20), memory: 2 << 30 }
    }
}

/// Still the right file after an update has replaced it on disk. Windows does not let one do that.
fn running_program() -> PathBuf {
    match cfg!(windows) {
        true => std::env::current_exe().unwrap_or_default(),
        false => "/proc/self/exe".into(),
    }
}

impl Renderer {
    /// Draw one artboard. Blocks until it is drawn or the time is up. One with characters that no font
    /// here has is drawn a second time, with fonts of this machine.
    pub fn draw(&self, artboard: &Artboard) -> Result<Picture, LookError> {
        paint::size(artboard)?;
        let picture = self.once(artboard)?;
        let borrowed = match picture.unwritten.is_empty() {
            true => Vec::new(),
            false => machine::fonts_with(&picture.unwritten),
        };
        if borrowed.is_empty() {
            return Ok(picture);
        }
        // What was drawn already is better than nothing.
        Ok(self.once(&Artboard { borrowed, ..artboard.clone() }).unwrap_or(picture))
    }

    fn once(&self, artboard: &Artboard) -> Result<Picture, LookError> {
        let input = serde_json::to_vec(artboard).map_err(broken)?;
        let mut child = Command::new(&self.program)
            .arg(child::ARG)
            .arg(self.memory.to_string())
            .env_clear()
            // The second is where Windows finds its own libraries.
            .envs(["TZ", "SystemRoot"].iter().filter_map(|n| Some((n, std::env::var_os(n)?))))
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
        let _limits = limits.map_err(broken)?;
        let (mut stdin, mut stdout) = (child.stdin.take(), child.stdout.take());
        let (send, answer) = mpsc::channel();
        // A child that has stopped closes both pipes, so neither thread outlives it.
        thread::spawn(move || stdin.take().map(|mut pipe| pipe.write_all(&input)));
        thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stdout.take().map(|mut pipe| pipe.read_to_end(&mut text));
            let _ = send.send(text);
        });
        let answer = answer.recv_timeout(self.timeout);
        let _ = child.kill();
        let _ = child.wait();
        match answer {
            Err(_) => Err(LookError::TimedOut(self.timeout)),
            Ok(text) => serde_json::from_slice(&text).unwrap_or(Err(LookError::Stopped)),
        }
    }
}

fn broken(error: impl std::fmt::Display) -> LookError {
    LookError::Renderer(error.to_string())
}

mod bytes {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&STANDARD.encode(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        STANDARD.decode(String::deserialize(from)?).map_err(D::Error::custom)
    }
}

mod files {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct File(#[serde(with = "super::bytes")] Vec<u8>);

    pub fn serialize<S: Serializer>(
        files: &BTreeMap<String, Vec<u8>>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        to.collect_map(files.iter().map(|(name, bytes)| (name, File(bytes.clone()))))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        from: D,
    ) -> Result<BTreeMap<String, Vec<u8>>, D::Error> {
        let files = BTreeMap::<String, File>::deserialize(from)?;
        Ok(files.into_iter().map(|(name, file)| (name, file.0)).collect())
    }
}
