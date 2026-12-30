//! The sound of a clip. A clip lists its sounds as [`Cue`]s: music and effects made from code,
//! narration, and the sound of its videos. [`mix`] turns them into one [`Track`] that is as long as
//! the clip, to the sample. `docs/SOUND.md` is the contract.
//!
//! Only [`Folder`] and [`read`] touch files. Nothing here knows the time, the network or a random
//! number, so the same cues and files are the same track each time.

mod cue;
mod level;
mod mix;
mod mp4;
mod resample;
mod source;
mod synth;
mod time;
mod track;

pub use cue::{Cue, Event, KINDS, Key};
pub use level::{loudness, true_peak};
pub use mix::{Mix, Problem, mix};
pub use source::{Folder, read};
pub use synth::{EFFECTS, MUSIC, effect, music};
pub use time::{Scene, Timing, sample_at};
pub use track::Track;

/// Samples a second, of everything in this crate.
pub const RATE: u32 = 48_000;

/// The longest clip that is mixed, and the longest recording that is read, in seconds.
pub const LONGEST: u32 = 20 * 60;

/// Sound at [`RATE`]: a left and a right sample at a time, where 1 is as loud as a file can hold.
pub type Samples = Vec<[f32; 2]>;

/// A change in decibels as a factor.
fn factor(db: f64) -> f64 {
    libm::pow(10.0, db / 20.0)
}
