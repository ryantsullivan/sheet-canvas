//! Animated scenes for the canvases that need them. A scene is a TSX file that says what is on the
//! frame, and a [`Timeline`] beside it says when and how it moves. `docs/MOTION.md` is the contract.
//!
//! The timeline part is pure functions with no I/O. The rest draws the frames and writes the video.

use std::time::Duration;

use serde::{Deserialize, Serialize};

mod browser;
mod bytes;
mod check;
mod emoji;
mod encode;
mod film;
mod json;
#[path = "../../canvas-look/src/limit.rs"]
mod limit;
mod lottie;
mod mixed;
mod paint;
mod picture;
mod render;
mod scene;
mod timeline;
mod words;
mod write;

pub use browser::Browser;
pub use check::{CAMERA, EASES, Names, PRESETS, PROPERTIES, Problem};
pub use emoji::emoji;
pub use encode::{Ffmpeg, Format, Video};
pub use film::{FilmInfo, Footage, Reel};
pub use json::{Extra, Json};
pub use lottie::Lottie;
pub use paint::{FontFace, unwritten};
pub use render::{Frame, Frames, Renderer, encode_png, run_if_child};
pub use scene::{Notes, Scene};
pub use timeline::{
    Camera, Ease, Key, Keys, Move, ParseError, Piece, SAME_TIME, Timeline, Track, VERSION, Value,
};
pub use words::{Ink, Words};

/// Why there is no frame. The text is written for Claude.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderError {
    /// The scene does not run. Holds what it threw.
    Scene(String),
    /// The timeline is not one that this version can play.
    Timeline(String),
    /// A font that is not one.
    Font(String),
    /// The frame asked for is empty or too large.
    Size(String),
    /// A frame took longer than [`Renderer::timeout`].
    TimedOut(Duration),
    /// The scene needed more than [`Renderer::memory`], or crashed the renderer.
    Stopped,
    /// The browser did not do what it was asked.
    Browser(String),
    /// ffmpeg stopped. Holds what it said.
    Encoder(String),
    /// The renderer itself could not start or answer.
    Renderer(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Scene(why) => write!(f, "The scene does not run: {why}"),
            Self::Timeline(why) | Self::Font(why) | Self::Size(why) => f.write_str(why),
            Self::TimedOut(limit) => write!(
                f,
                "The scene was still busy with one frame after {} seconds, so it was stopped. Look for \
                 a loop that does not end.",
                limit.as_secs_f32()
            ),
            Self::Stopped => f.write_str(
                "The scene used more memory than a render may, or is something the renderer cannot \
                 draw. Look for very large lists or images.",
            ),
            Self::Browser(why) => write!(f, "The browser could not draw the scene: {why}."),
            Self::Encoder(why) => write!(f, "ffmpeg could not write the video: {why}"),
            Self::Renderer(why) => write!(f, "The renderer did not work: {why}"),
        }
    }
}

impl std::error::Error for RenderError {}
