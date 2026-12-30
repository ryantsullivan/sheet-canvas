use std::collections::HashMap;
use std::ops::Range;

use serde::Deserialize;
use serde_json::Value;

use crate::level::limit;
use crate::time::samples;
use crate::{
    Cue, Key, LONGEST, RATE, Samples, Timing, Track, effect, factor, loudness, music, sample_at,
};

/// How loud the mix is, in LUFS: what video sites and phones play at.
const LOUDNESS: f64 = -16.0;
/// The highest the mix goes, in decibels. What is left over is for encoders, which overshoot.
const CEILING: f64 = -1.5;

/// The most the whole mix is turned up, in decibels: what music needs when it is alone.
const UP: f64 = 4.0;

/// How loud each kind is by itself, in LUFS, and the most a quiet recording is turned up for it. The
/// room of a quiet video is meant to be quiet, so with [`UP`] it is turned up by no more than 6.
const NARRATION: (f64, f64) = (-16.0, 24.0);
const MEDIA: (f64, f64) = (-18.0, 2.0);
const MUSIC: (f64, f64) = (-20.0, 60.0);

/// The mixed sound of a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    /// `None` when nothing sounds.
    pub track: Option<Track>,
    /// The cues that are not heard as they are written.
    pub problems: Vec<Problem>,
}

/// What is wrong with a cue, in a sentence for a person or for Claude.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The cue's id. Empty when it has none, or when it is about the whole mix.
    pub cue: String,
    pub message: String,
}

/// A cue that sounds, with its sound at the level of its kind.
struct Part {
    cue: Cue,
    /// The sample of the clip it starts at, which can be before the clip does.
    at: i64,
    /// What of it falls in the clip or before.
    sound: Samples,
    /// How long all of it is, which its fades go by.
    long: usize,
}

/// Mix the sounds of a clip into one track that is exactly as long as its frames. `cues` are as the
/// clip's file has them, and `read` gives the sound of a recording by its path (see [`Folder`]).
///
/// A cue that cannot be played is left out and said, so one mistake does not silence a clip.
///
/// [`Folder`]: crate::Folder
pub fn mix(
    cues: &[Value],
    timing: &Timing,
    read: &mut dyn FnMut(&str) -> Result<Samples, String>,
) -> Mix {
    let mut problems = Vec::new();
    let len = sample_at(timing.frames(), timing.fps);
    if len > u64::from(LONGEST) * u64::from(RATE) {
        let message = format!("A clip longer than {} minutes has no sound.", LONGEST / 60);
        problems.push(Problem { cue: String::new(), message });
        return Mix { track: None, problems };
    }
    let mut parts = Vec::new();
    let mut recordings = Recordings { read, known: HashMap::new() };
    for json in cues {
        let id = json["id"].as_str().unwrap_or_default().to_owned();
        let mut say = |message| problems.push(Problem { cue: id.clone(), message });
        match Cue::deserialize(json) {
            Ok(cue) if cue.muted => {}
            Ok(cue) => match part(cue, timing, len as i64, &mut recordings, &mut say) {
                Ok(part) => parts.extend(part),
                Err(message) => say(message),
            },
            Err(e) => say(format!("It cannot be read: {e}.")),
        }
    }
    let track = (!parts.is_empty() && len > 0)
        .then(|| Track { samples: together(parts, len as usize), fps: timing.fps });
    Mix { track, problems }
}

/// The recordings of a clip. A take that is cut at each scene is read once.
struct Recordings<'a> {
    read: &'a mut dyn FnMut(&str) -> Result<Samples, String>,
    known: HashMap<String, Result<(Samples, Option<f64>), String>>,
}

impl Recordings<'_> {
    /// A recording and how loud all of it is, so its parts keep their levels among each other.
    fn get(&mut self, src: &str) -> &Result<(Samples, Option<f64>), String> {
        self.known.entry(src.to_owned()).or_insert_with(|| {
            let sound = (self.read)(src)?;
            // One word can be shorter than the measure needs, so it is measured over and over.
            let least = RATE as usize / 2;
            let loud = if sound.len() < least {
                loudness(&sound.iter().copied().cycle().take(least).collect::<Samples>())
            } else {
                loudness(&sound)
            };
            Ok((sound, loud))
        })
    }
}

/// The sound of a cue and where it goes. `None` when it is in a scene that is left out.
fn part(
    cue: Cue,
    timing: &Timing,
    len: i64,
    recordings: &mut Recordings,
    say: &mut dyn FnMut(String),
) -> Result<Option<Part>, String> {
    if let Some(problem) = cue.problem() {
        return Err(problem);
    }
    let mut at = samples(cue.at);
    if let Some(scene) = &cue.scene {
        if timing.hidden.contains(scene) {
            return Ok(None);
        }
        let place = timing.scenes.iter().find(|s| s.id == *scene);
        let place = place.ok_or_else(|| format!("There is no scene `{scene}`."))?;
        at += sample_at(place.start, timing.fps) as i64;
        if let Some(element) = &cue.element {
            let moment = (timing.moment)(scene, element, cue.event).ok_or_else(|| {
                let what = match cue.event {
                    crate::Event::Enter | crate::Event::Landed => "entrance",
                    crate::Event::Exit | crate::Event::Gone => "exit",
                };
                format!("Scene `{scene}` has no element `{element}` with an {what}.")
            })?;
            at += samples(moment);
        }
    }
    if at >= len {
        return Err("It starts after the clip has ended.".into());
    }
    let most = cue.seconds.map_or(i64::MAX, samples);
    let preset = cue.preset.as_deref();
    let mut long = 0;
    let sound = if cue.recorded() {
        let src = cue.src.as_deref().unwrap_or_default();
        let (sound, loud) = recordings.get(src).as_ref().map_err(Clone::clone)?;
        let from = samples(cue.from) as usize;
        let to = cue.to.map_or(sound.len(), |to| samples(to) as usize).min(sound.len());
        if from >= to {
            let long = sound.len() as f64 / f64::from(RATE);
            return Err(format!("Its `in` is after the end of `{src}`, at {long:.1} seconds."));
        }
        let to = to.min(from.saturating_add(usize::try_from(most).unwrap_or(usize::MAX)));
        let over = at + (to - from) as i64 - len;
        // A last breath or the end of a room's sound is no loss.
        if over > i64::from(RATE / 4) {
            let over = over as f64 / f64::from(RATE);
            say(format!("The clip ends {over:.1} seconds before it does."));
        }
        let (target, up) = if cue.kind == "narration" { NARRATION } else { MEDIA };
        long = to - from;
        // Many cues can use one long take, so only what is heard is copied.
        let to = to.min(from + (len - at) as usize);
        level(sound[from..to].to_vec(), *loud, target, up)
    } else if cue.kind == "music" {
        let len = most.min(len - at) as usize;
        let key = cue.key.as_deref().and_then(Key::parse);
        let sound = music(preset.unwrap_or(crate::MUSIC[0]), len, cue.tempo, key, cue.seed);
        let sound = sound.unwrap_or_default();
        let loud = loudness(&sound);
        level(sound, loud, MUSIC.0, MUSIC.1)
    } else {
        let mut sound = effect(preset.unwrap_or_default(), cue.seconds).unwrap_or_default();
        sound.truncate(most as usize);
        sound
    };
    if at + (sound.len() as i64) <= 0 {
        return Err("It is over before the clip starts.".into());
    }
    let long = long.max(sound.len());
    Ok(Some(Part { cue, at, sound, long }))
}

/// Bring a sound to `target`, turning it up by no more than `up`.
fn level(mut sound: Samples, loud: Option<f64>, target: f64, up: f64) -> Samples {
    if let Some(loud) = loud {
        turn(&mut sound, (target - loud).min(up));
    }
    sound
}

fn turn(sound: &mut Samples, db: f64) {
    let gain = factor(db) as f32;
    for sample in sound {
        *sample = sample.map(|x| x * gain);
    }
}

fn together(parts: Vec<Part>, len: usize) -> Samples {
    let mut out: Samples = vec![[0.0; 2]; len];
    let mut speech = Speech::new(len);
    let of = |kind: &'static str| parts.iter().filter(move |part| part.cue.kind == kind);

    // Speech first, since the rest makes way for it: videos for the narration, music for both.
    for part in of("narration") {
        part.add(&mut out, None, Some(&mut speech));
    }
    let under = speech.over();
    for part in of("media") {
        part.add(&mut out, Some((&under, part.cue.duck.unwrap_or(0.0))), Some(&mut speech));
    }
    let under = speech.over();
    for part in of("music") {
        part.add(&mut out, Some((&under, part.cue.duck.unwrap_or(12.0))), None);
    }
    // Brought to the usual loudness, unless all of it was turned down, which is then meant.
    let lasting = parts.iter().filter(|part| part.cue.kind != "effect");
    let most = lasting.map(|part| part.cue.gain).reduce(f64::max);
    if let (Some(most), Some(loud)) = (most, loudness(&out)) {
        turn(&mut out, (LOUDNESS + most.min(0.0) - loud).min(UP));
    }
    // Effects have a level of their own, whatever else there is.
    for part in of("effect") {
        part.add(&mut out, None, None);
    }
    limit(&mut out, CEILING);
    // Whatever still sounds when the clip ends would click.
    let end = (RATE as usize / 100).min(len);
    for (n, sample) in out.iter_mut().rev().take(end).enumerate() {
        *sample = sample.map(|x| x * n as f32 / end as f32);
    }
    out
}

impl Part {
    /// The samples of the clip it is heard in.
    fn place(&self, len: usize) -> Range<usize> {
        let end = self.at + self.sound.len() as i64;
        self.at.max(0) as usize..end.clamp(0, len as i64) as usize
    }

    /// Add it to the mix. `under` is where someone speaks, and how much softer it is there.
    /// `speech` is told where it sounds.
    fn add(
        &self,
        out: &mut Samples,
        under: Option<(&[f32], f64)>,
        mut speech: Option<&mut Speech>,
    ) {
        let len = self.long;
        // A sound that is cut in the middle of a wave would click without a short fade. What is made
        // here starts by itself.
        let least = 0.005;
        let music = self.cue.kind == "music";
        let usual = if music { (len as f64 / f64::from(RATE) / 4.0).min(2.0) } else { least };
        let fade_in = samples(self.cue.fade_in.unwrap_or(0.0).max(if self.cue.recorded() {
            least
        } else {
            0.0
        })) as f32;
        let fade_out = samples(self.cue.fade_out.unwrap_or(usual).max(least)) as f32;
        let gain = factor(self.cue.gain) as f32;
        let duck = under
            .filter(|(_, db)| *db > 0.0)
            .map(|(under, db)| (under, db / 20.0 * std::f64::consts::LN_10));
        for at in self.place(out.len()) {
            let n = (at as i64 - self.at) as usize;
            let mut gain = gain;
            if (n as f32) < fade_in {
                gain *= n as f32 / fade_in;
            }
            let left = (len - 1 - n) as f32;
            if left < fade_out {
                gain *= left / fade_out;
            }
            if let Some((under, by)) = duck {
                let step = at / Speech::STEP;
                let part = (at % Speech::STEP) as f32 / Speech::STEP as f32;
                let over = under[step] + (under[step + 1] - under[step]) * part;
                if over > 0.0 {
                    gain *= libm::exp(-by * f64::from(over)) as f32;
                }
            }
            let [left, right] = self.sound[n].map(|x| x * gain);
            out[at][0] += left;
            out[at][1] += right;
            if let Some(speech) = &mut speech {
                speech.hear(at, left, right);
            }
        }
    }
}

/// Where in the clip someone speaks, in steps of a hundredth of a second.
struct Speech {
    power: Vec<f32>,
}

impl Speech {
    const STEP: usize = RATE as usize / 100;
    /// Steps it takes to go down, so that it is down when the first word comes.
    const DOWN: usize = 25;
    /// Steps to wait for the next word, and to come back up.
    const WAIT: usize = 60;
    const UP: usize = 80;

    fn new(len: usize) -> Self {
        Self { power: vec![0.0; len / Self::STEP + 2] }
    }

    fn hear(&mut self, at: usize, left: f32, right: f32) {
        self.power[at / Self::STEP] += (left * left + right * right) / (2 * Self::STEP) as f32;
    }

    /// How much of the way down the rest is at the start of each step: 1 where someone speaks.
    fn over(&self) -> Vec<f32> {
        // Speech at its usual level is well over this, and the room it was recorded in is under it.
        let least = factor(-42.0 * 2.0) as f32;
        let mut wanted = vec![false; self.power.len()];
        for (n, _) in self.power.iter().enumerate().filter(|(_, power)| **power > least) {
            let end = (n + Self::WAIT).min(wanted.len());
            wanted[n.saturating_sub(Self::DOWN)..end].fill(true);
        }
        let mut now = if wanted[0] { 1.0f32 } else { 0.0 };
        wanted
            .into_iter()
            .map(|down| {
                let before = now;
                let step = if down { 1.0 / Self::DOWN as f32 } else { -1.0 / Self::UP as f32 };
                now = (now + step).clamp(0.0, 1.0);
                before
            })
            .collect()
    }
}
