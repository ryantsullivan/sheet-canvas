use super::Dice;
use super::instruments::{Note, Stage};
use super::voice::long;
use crate::{Key, Samples};

/// The music every kit has.
pub const MUSIC: [&str; 4] = ["warm", "bright", "calm", "drive"];

/// What makes a piece of music sound the way it does.
struct Style {
    tempo: f64,
    key: Key,
    /// The chord of each bar, by the step of the scale it is built on, from 0.
    major: [i32; 4],
    minor: [i32; 4],
    /// Where the strings are cut off, in hertz. Higher is brighter.
    bright: f64,
    pad: f32,
    lead: Lead,
    /// How likely each of the eight parts of a bar has a note, in tenths.
    busy: usize,
    lead_level: f32,
    bass: Bass,
    /// The eighths of a bar with a bass drum and with a cymbal.
    kick: &'static [usize],
    hat: &'static [usize],
    room: f32,
}

#[derive(PartialEq)]
enum Lead {
    Pluck,
    Bell,
}

enum Bass {
    /// One note a bar.
    Long,
    /// A note on every eighth.
    Pulse,
}

fn style(preset: &str) -> Option<Style> {
    let major = |root| Key { root, minor: false };
    let minor = |root| Key { root, minor: true };
    Some(match preset {
        "warm" => Style {
            tempo: 84.0,
            key: major(0),
            major: [0, 5, 3, 4],
            minor: [0, 5, 2, 6],
            bright: 1100.0,
            pad: 0.55,
            lead: Lead::Pluck,
            busy: 6,
            lead_level: 0.3,
            bass: Bass::Long,
            kick: &[],
            hat: &[],
            room: 0.5,
        },
        "bright" => Style {
            tempo: 108.0,
            key: major(7),
            major: [0, 4, 5, 3],
            minor: [0, 2, 6, 5],
            bright: 2200.0,
            pad: 0.35,
            lead: Lead::Pluck,
            busy: 8,
            lead_level: 0.42,
            bass: Bass::Long,
            kick: &[0, 4],
            hat: &[2, 6],
            room: 0.35,
        },
        "calm" => Style {
            tempo: 66.0,
            key: major(5),
            major: [0, 3, 5, 3],
            minor: [0, 3, 5, 3],
            bright: 800.0,
            pad: 0.65,
            lead: Lead::Bell,
            busy: 3,
            lead_level: 0.2,
            bass: Bass::Long,
            kick: &[],
            hat: &[],
            room: 0.8,
        },
        "drive" => Style {
            tempo: 122.0,
            key: minor(9),
            major: [0, 5, 3, 4],
            minor: [0, 5, 2, 6],
            bright: 1500.0,
            pad: 0.4,
            lead: Lead::Pluck,
            busy: 7,
            lead_level: 0.3,
            bass: Bass::Pulse,
            kick: &[0, 2, 4, 6],
            hat: &[1, 3, 5, 7],
            room: 0.3,
        },
        _ => return None,
    })
}

/// The half steps above the root of a step of the scale.
fn scale(key: Key, step: i32) -> i32 {
    let steps = if key.minor { [0, 2, 3, 5, 7, 8, 10] } else { [0, 2, 4, 5, 7, 9, 11] };
    key.root + 12 * step.div_euclid(7) + steps[step.rem_euclid(7) as usize]
}

/// The note in the octave from `low` that has the same name.
fn within(note: i32, low: i32) -> i32 {
    low + (note - low).rem_euclid(12)
}

/// A piece of music of `len` samples. It has an ending: the last chord is the home chord, and it is
/// left to ring. `None` when there is no such preset.
///
/// A longer piece starts the same as a shorter one, so a clip that grows keeps its music.
pub fn music(
    preset: &str,
    len: usize,
    tempo: Option<f64>,
    key: Option<Key>,
    seed: u64,
) -> Option<Samples> {
    let style = style(preset)?;
    let key = key.unwrap_or(style.key);
    let eighth = 30.0 / tempo.unwrap_or(style.tempo).clamp(40.0, 220.0);
    let bar = eighth * 8.0;
    let seconds = len as f64 / f64::from(crate::RATE);
    // The last bar that starts with at least a second and a half to ring.
    let last = ((seconds - 1.5) / bar).floor().max(0.0) as usize;
    let chords = if key.minor { style.minor } else { style.major };

    let mut dice = Dice(seed);
    // Two bars of tune that take turns, as chord notes to pick, so it repeats like a tune does.
    let tunes: [[Option<usize>; 8]; 2] = std::array::from_fn(|_| {
        std::array::from_fn(|n| {
            let (plays, which) = (dice.below(10) < style.busy, dice.below(5));
            (n == 0 || plays).then_some(which)
        })
    });

    let mut stage = Stage::new(len);
    for n in 0..=last {
        let start = n as f64 * bar;
        let ends = n == last;
        let at = |eighths: usize| long(start + eighths as f64 * eighth);
        let hold = if ends { len - at(0) } else { long(bar) };
        let root = if ends { 0 } else { chords[n % 4] };
        let chord = [0, 2, 4].map(|above| scale(key, root + above));

        for (n, note) in chord.into_iter().enumerate() {
            let side = [-0.3, 0.3, 0.0][n];
            let note = f64::from(within(note, 55));
            stage.pad(Note { at: at(0), note, hold, level: style.pad, side }, style.bright);
        }
        // The rest comes in after a bar.
        let full = n >= 1;
        let low = f64::from(within(chord[0], 36));
        if ends || (full && matches!(style.bass, Bass::Long)) {
            let level = if ends { 0.35 } else { 0.45 };
            stage.bass(Note { at: at(0), note: low, hold, level, side: 0.0 });
        } else if full {
            for n in 0..8 {
                let level = if n % 2 == 0 { 0.4 } else { 0.3 };
                let hold = long(eighth * 0.7);
                stage.bass(Note { at: at(n), note: low, hold, level, side: 0.0 });
            }
        }
        let tune = if ends { [Some(0); 1].to_vec() } else { tunes[n % 2].to_vec() };
        for (n, which) in tune.into_iter().enumerate() {
            let Some(which) = which else { continue };
            // The chord's three notes, then the lowest two again an octave up.
            let note = within(chord[which % 3], 67) + 12 * (which / 3) as i32;
            let side = if n % 2 == 0 { -0.25 } else { 0.25 };
            let level = style.lead_level * if n % 4 == 0 { 1.0 } else { 0.75 };
            let note = Note { at: at(n), note: f64::from(note), hold: 0, level, side };
            if style.lead == Lead::Bell { stage.bell(note) } else { stage.pluck(note) }
        }
        if full && !ends {
            let hit = |n: usize, level| Note { at: at(n), note: 0.0, hold: 0, level, side: 0.0 };
            style.kick.iter().for_each(|&n| stage.kick(hit(n, 0.5)));
            style.hat.iter().for_each(|&n| stage.hat(hit(n, 0.22)));
        }
    }
    Some(stage.finish(style.room))
}
