//! What is wrong with a timeline that can be read, in sentences for a person or for Claude.

use crate::{Ease, Extra, Json, Key, Move, Piece, SAME_TIME, Timeline, Value};

/// The properties an element's keyframes can move, besides those of the scene's own (`--level`).
pub const PROPERTIES: [&str; 11] =
    ["x", "y", "scale", "scaleX", "scaleY", "rotate", "opacity", "draw", "blur", "fill", "stroke"];
/// The properties the camera has.
pub const CAMERA: [&str; 4] = ["x", "y", "zoom", "rotate"];
/// The entrances and exits every kit has.
pub const PRESETS: [&str; 10] = [
    "cut",
    "fade",
    "rise",
    "drop",
    "slide-left",
    "slide-right",
    "scale",
    "grow-up",
    "grow-right",
    "draw",
];
/// The easings every kit has.
pub const EASES: [&str; 6] = ["linear", "in", "out", "in-out", "back", "hold"];

/// The longest a time or a duration can be, in seconds.
const LONGEST: f64 = 3_600.0;

/// The furthest a value can be from 0.
const LARGEST: f64 = 1e9;

/// The least and the most a property can be.
fn range(property: &str) -> (f64, f64) {
    match property {
        "opacity" | "draw" => (0.0, 1.0),
        "blur" => (0.0, 1_000.0),
        "zoom" => (0.01, 1_000.0),
        own if own.starts_with("--") => (f64::MIN, f64::MAX),
        _ => (-LARGEST, LARGEST),
    }
}

/// The moment a time is written as.
fn millisecond(at: f64) -> f64 {
    (at * 1_000.0).round()
}

/// The names a kit adds to [`PRESETS`] and [`EASES`].
#[derive(Clone, Debug, Default)]
pub struct Names {
    pub presets: Vec<String>,
    pub eases: Vec<String>,
}

/// Something that would not play as it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The element whose track it is in. The camera when missing.
    pub element: Option<String>,
    /// `enter`, `exit`, `origin` or the property.
    pub field: String,
    pub message: String,
}

impl Timeline {
    /// Check it against the names of the kit, and against the length of the scene when it is known.
    pub fn problems(&self, names: &Names, length: Option<f64>) -> Vec<Problem> {
        let mut check = Check { names, length, element: None, problems: Vec::new() };
        for (id, track) in &self.tracks {
            check.element = Some(id);
            for (field, step) in [("enter", &track.enter), ("exit", &track.exit)] {
                if let Some(step) = step {
                    check.step(field, step);
                }
            }
            if let (Some(enter), Some(exit)) = (&track.enter, &track.exit)
                && exit.at + SAME_TIME < enter.at + enter.dur
            {
                check.say("exit", "It leaves before it has arrived.");
            }
            if track.origin.is_some_and(|at| at.iter().any(|part| !(-10.0..=10.0).contains(part))) {
                check
                    .say("origin", "Its parts have to be from -10 to 10, where 1 is a whole side.");
            }
            check.film(track.film.as_deref().unwrap_or_default());
            for (name, keys) in &track.properties {
                check.keys(name, keys);
            }
            for name in slips(&track.extra) {
                let known = PROPERTIES.join(", ");
                check.say(
                    name,
                    &format!(
                        "There is no property \"{name}\". Use {known}, or a name that starts with \
                         -- for one that the scene reads itself."
                    ),
                );
            }
        }
        check.element = None;
        for (name, keys) in &self.camera.properties {
            check.keys(name, keys);
        }
        for name in slips(&self.camera.extra) {
            let known = CAMERA.join(", ");
            check.say(name, &format!("The camera has no \"{name}\". Use {known}."));
        }
        check.problems
    }
}

/// The unknown fields that look like keyframes: a wrong name for a property, most likely.
fn slips(extra: &Extra) -> impl Iterator<Item = &str> {
    let keyframe =
        |key: &Json| matches!(key, Json::List(key) if matches!(key.first(), Some(Json::Number(_))));
    extra.iter().filter_map(move |(name, value)| match value {
        Json::List(keys) if !keys.is_empty() && keys.iter().all(keyframe) => Some(name.as_str()),
        _ => None,
    })
}

struct Check<'a> {
    names: &'a Names,
    length: Option<f64>,
    element: Option<&'a String>,
    problems: Vec<Problem>,
}

impl Check<'_> {
    fn say(&mut self, field: &str, message: &str) {
        let (element, message) = (self.element.cloned(), message.to_owned());
        self.problems.push(Problem { element, field: field.to_owned(), message });
    }

    fn step(&mut self, field: &str, step: &Move) {
        self.time(field, step.at);
        if !(0.0..=LONGEST).contains(&step.dur) {
            self.say(field, "\"dur\" has to be from 0 to 3600 seconds.");
        } else if let Some(length) = self.length
            && step.at <= length + SAME_TIME
            && step.at + step.dur > length + SAME_TIME
        {
            self.say(field, &format!("It is cut off: the scene ends at {length} s."));
        }
        if step.stagger.is_some_and(|stagger| !(0.0..=LONGEST).contains(&stagger)) {
            self.say(field, "\"stagger\" has to be from 0 to 3600 seconds.");
        }
        if let Some(preset) = &step.preset
            && !has(&PRESETS, &self.names.presets, preset)
        {
            let known = list(&PRESETS, &self.names.presets);
            self.say(field, &format!("There is no preset \"{preset}\". Use {known}."));
        }
        self.ease(field, step.ease.as_ref());
    }

    fn film(&mut self, pieces: &[Piece]) {
        for piece in pieces {
            self.time("film", piece.at);
            let (from, to) = (piece.from(), piece.end);
            if piece.src.is_empty() {
                self.say("film", "Each piece has to name its file in \"src\".");
            }
            if from < 0.0 || !from.is_finite() || !to.is_finite() || to < from + SAME_TIME {
                self.say(
                    "film",
                    "\"out\" has to come after \"in\", and \"in\" has to be 0 or more.",
                );
            }
            if piece.gain.is_some_and(|gain| !(-60.0..=12.0).contains(&gain)) {
                self.say("film", "\"gain\" has to be from -60 to 12 decibels.");
            }
        }
        for pair in pieces.windows(2) {
            if pair[1].at + SAME_TIME < pair[0].until() {
                self.say(
                    "film",
                    &format!(
                        "The piece at {} s starts before the one at {} s has ended.",
                        pair[1].at, pair[0].at
                    ),
                );
            }
        }
    }

    fn keys(&mut self, name: &str, keys: &[Key]) {
        if keys.is_empty() {
            self.say(name, "It has no keyframes. Take the property out, or give it one.");
        }
        let (least, most) = range(name);
        for key in keys {
            self.time(name, key.at);
            self.ease(name, key.ease.as_ref());
            let colour = matches!(name, "fill" | "stroke");
            match &key.value {
                Value::Number(_) if colour => {
                    self.say(name, "Its values have to be colours, such as \"#336699\".");
                }
                Value::Number(value) if !(least..=most).contains(value) => {
                    self.say(name, &format!("Its values have to be from {least} to {most}."));
                }
                Value::Text(text) if colour && !hex(text) => self.say(
                    name,
                    &format!("\"{text}\" is not a colour it can move to. Write it as #336699."),
                ),
                Value::Text(_) if !colour && !name.starts_with("--") => {
                    self.say(name, "Its values have to be numbers.");
                }
                _ => {}
            }
        }
        for pair in keys.windows(2) {
            if millisecond(pair[1].at) <= millisecond(pair[0].at) {
                let (first, second) = (pair[0].at, pair[1].at);
                self.say(
                    name,
                    &format!(
                        "The keyframe at {second} s has to come after the one at {first} s. For a \
                         jump, use the ease \"hold\"."
                    ),
                );
            }
        }
    }

    fn time(&mut self, field: &str, at: f64) {
        if !(0.0..=LONGEST).contains(&at) {
            self.say(field, &format!("{at} s is not a time from 0 to 3600 seconds."));
        } else if let Some(length) = self.length.filter(|length| at > length + SAME_TIME) {
            self.say(field, &format!("{at} s is after the scene ends, at {length} s."));
        }
    }

    fn ease(&mut self, field: &str, ease: Option<&Ease>) {
        match ease {
            Some(Ease::Named(name)) if !has(&EASES, &self.names.eases, name) => {
                let known = list(&EASES, &self.names.eases);
                self.say(
                    field,
                    &format!("There is no ease \"{name}\". Use {known}, or four numbers."),
                );
            }
            Some(Ease::Curve([x1, _, x2, _]))
                if ![x1, x2].iter().all(|x| (0.0..=1.0).contains(*x)) =>
            {
                self.say(field, "The first and third number of a curve have to be from 0 to 1.");
            }
            _ => {}
        }
    }
}

fn has(own: &[&str], kit: &[String], name: &str) -> bool {
    own.contains(&name) || kit.iter().any(|known| known == name)
}

fn list(own: &[&str], kit: &[String]) -> String {
    let all: Vec<_> = own.iter().copied().chain(kit.iter().map(String::as_str)).collect();
    all.join(", ")
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
fn hex(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 3 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit())
    })
}
