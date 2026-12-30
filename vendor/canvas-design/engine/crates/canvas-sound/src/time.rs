use crate::{Event, RATE};

/// When things happen in a clip, as its canvas has worked them out.
pub struct Timing<'a> {
    pub fps: u32,
    /// The scenes that play, in order.
    pub scenes: Vec<Scene>,
    /// The ids of the scenes that are left out. A sound in one of them is left out too.
    pub hidden: Vec<String>,
    /// When something happens to an element, in seconds from the start of its scene: the scene, the
    /// element and what happens. `None` when the element has no such moment.
    pub moment: &'a dyn Fn(&str, &str, Event) -> Option<f64>,
}

/// A scene's place among the frames of the clip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scene {
    pub id: String,
    /// The clip's frame it starts on.
    pub start: u64,
    pub frames: u64,
}

impl Timing<'_> {
    /// How many frames the clip has.
    pub fn frames(&self) -> u64 {
        self.scenes.iter().map(|s| s.start.saturating_add(s.frames)).max().unwrap_or(0)
    }
}

/// The sample that sounds as `frame` appears. It is worked out from the whole number each time, so
/// sound and picture never drift apart.
pub fn sample_at(frame: u64, fps: u32) -> u64 {
    let fps = u128::from(fps.max(1));
    let samples = (u128::from(frame) * u128::from(RATE) + fps / 2) / fps;
    samples.try_into().unwrap_or(u64::MAX)
}

/// Seconds as samples, by way of whole milliseconds. Far too long stays far too long.
pub(crate) fn samples(seconds: f64) -> i64 {
    // The cast stops at the largest number there is, and halving leaves room to add to it.
    let millis = (seconds * 1000.0).round() as i64;
    millis.saturating_mul(i64::from(RATE / 1000)).clamp(i64::MIN / 4, i64::MAX / 4)
}
