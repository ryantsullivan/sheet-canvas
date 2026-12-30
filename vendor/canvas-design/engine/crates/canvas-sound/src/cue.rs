use serde::Deserialize;

/// The kinds of cue this version plays.
pub const KINDS: [&str; 4] = ["music", "effect", "narration", "media"];

/// One sound of a clip, as it is written in the clip's file. `docs/SOUND.md` explains the fields.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Cue {
    pub id: String,
    pub kind: String,
    pub muted: bool,
    /// The scene that its time counts from. The start of the clip when missing.
    pub scene: Option<String>,
    /// The element of that scene that its time counts from, and what happens to it.
    pub element: Option<String>,
    pub event: Event,
    /// When it starts, in seconds.
    pub at: f64,
    /// How long it sounds.
    pub seconds: Option<f64>,
    /// Louder or softer than its kind usually is, in decibels.
    pub gain: f64,
    pub fade_in: Option<f64>,
    pub fade_out: Option<f64>,
    /// Which music or which effect.
    pub preset: Option<String>,
    /// Beats a minute.
    pub tempo: Option<f64>,
    pub key: Option<String>,
    /// Another number is another tune in the same style.
    pub seed: u64,
    /// How much it goes down while someone speaks, in decibels.
    pub duck: Option<f64>,
    /// The file of a recording, in the clip's folder.
    pub src: Option<String>,
    /// The part of the recording that is used, in seconds of the recording.
    #[serde(rename = "in")]
    pub from: f64,
    #[serde(rename = "out")]
    pub to: Option<f64>,
}

/// Something that happens to an element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    /// It starts to arrive.
    Enter,
    /// It has arrived.
    #[default]
    Landed,
    /// It starts to leave.
    Exit,
    /// It has left.
    Gone,
}

/// A musical key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// Half steps above C.
    pub root: i32,
    pub minor: bool,
}

impl Key {
    /// Read `C`, `F#`, `Bb major`, `A minor` or `Am`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut rest = text.trim().chars();
        let root = match rest.next()? {
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            'A' => 9,
            'B' => 11,
            _ => return None,
        };
        let rest = rest.as_str();
        let (shift, rest) = match rest.strip_prefix(['#', '♯']) {
            Some(rest) => (1, rest),
            None => rest.strip_prefix(['b', '♭']).map_or((0, rest), |rest| (-1, rest)),
        };
        let minor = match rest.trim() {
            "" | "major" => false,
            "m" | "minor" => true,
            _ => return None,
        };
        Some(Self { root: (root + shift + 12) % 12, minor })
    }
}

impl Cue {
    /// Whether it is recorded, not made here.
    pub(crate) fn recorded(&self) -> bool {
        matches!(&*self.kind, "narration" | "media")
    }

    /// What is wrong with the cue by itself, in a sentence. A cue with a problem is left out.
    pub(crate) fn problem(&self) -> Option<String> {
        if !KINDS.contains(&&*self.kind) {
            return Some(format!(
                "`{}` is not a kind of sound this version plays; it plays {}.",
                self.kind,
                KINDS.join(", ")
            ));
        }
        let limits = [
            ("at", Some(self.at), -60.0, 3600.0),
            ("gain", Some(self.gain), -60.0, 12.0),
            ("seconds", self.seconds, 0.001, 3600.0),
            ("fadeIn", self.fade_in, 0.0, 60.0),
            ("fadeOut", self.fade_out, 0.0, 60.0),
            ("duck", self.duck, 0.0, 60.0),
            ("tempo", self.tempo, 40.0, 220.0),
            ("in", Some(self.from), 0.0, 3600.0),
            ("out", self.to, 0.0, 3600.0),
        ];
        for (name, value, least, most) in limits {
            if let Some(value) = value
                && !(least..=most).contains(&value)
            {
                return Some(format!("`{name}` is {value}; it must be from {least} to {most}."));
            }
        }
        if self.element.is_some() && self.scene.is_none() {
            return Some("It names an element but not the element's scene.".into());
        }
        if self.recorded() {
            if self.src.is_none() {
                return Some("It has no `src`, the file to play.".into());
            }
            if self.to.is_some_and(|to| to <= self.from) {
                return Some("Its `out` has to be later than its `in`.".into());
            }
            return None;
        }
        let presets: Vec<&str> = match &*self.kind {
            "music" => crate::MUSIC.to_vec(),
            _ => crate::EFFECTS.to_vec(),
        };
        match &self.preset {
            Some(preset) if !presets.contains(&&**preset) => {
                return Some(format!(
                    "There is no {} `{preset}`; there is {}.",
                    self.kind,
                    presets.join(", ")
                ));
            }
            None if self.kind == "effect" => {
                return Some(format!("It has no `preset`: {}.", presets.join(", ")));
            }
            _ => {}
        }
        match &self.key {
            Some(key) if self.kind == "music" && Key::parse(key).is_none() => {
                Some(format!("`{key}` is not a key; write one as `C`, `F#` or `A minor`."))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_as_people_write_them() {
        let key = |text| Key::parse(text).map(|k| (k.root, k.minor));
        assert_eq!(key("C"), Some((0, false)));
        assert_eq!(key("Bb major"), Some((10, false)));
        assert_eq!(key("Cb"), Some((11, false)));
        assert_eq!(key("F#m"), Some((6, true)));
        assert_eq!(key("A minor"), Some((9, true)));
        for wrong in ["", "H", "a", "C dorian", "C##"] {
            assert_eq!(key(wrong), None, "{wrong}");
        }
    }
}
