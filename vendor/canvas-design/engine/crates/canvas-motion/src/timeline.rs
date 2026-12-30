//! The types of a timeline file, and reading one.

use std::fmt;

use indexmap::IndexMap;
use serde::{
    Deserialize, Deserializer,
    de::{self, DeserializeOwned},
};

use crate::{Extra, Json};

/// The newest timeline version this code reads and writes.
pub const VERSION: u32 = 1;

/// Two times closer than this are the same moment: files hold whole milliseconds.
pub const SAME_TIME: f64 = 0.000_5;

/// When and how the elements of one scene move. Times are seconds from the start of the scene.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Timeline {
    pub version: u32,
    /// By the `data-dc-id` that the scene's source gives the element, in the order of the file.
    #[serde(default, deserialize_with = "tracks")]
    pub tracks: IndexMap<String, Track>,
    #[serde(default)]
    pub camera: Camera,
    #[serde(flatten)]
    pub extra: Extra,
}

/// How one element moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    /// How it arrives. It is not on the frame before.
    pub enter: Option<Move>,
    /// How it leaves. It is not on the frame after.
    pub exit: Option<Move>,
    /// The point it scales and turns around, as parts of its box: `[0.5, 1]` is the middle of the
    /// bottom edge. The centre when missing.
    pub origin: Option<[f64; 2]>,
    /// The pieces of a film, in time order, for an element that is a `Film`.
    pub film: Option<Vec<Piece>>,
    /// Keyframes by property, in the order of the file.
    pub properties: IndexMap<String, Keys>,
    pub extra: Extra,
}

/// A part of a film: what plays from `start` to `end` in the file is on the frame from `at` on.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Piece {
    /// The file, by its path in the clip.
    pub src: String,
    pub at: f64,
    #[serde(rename = "in", default)]
    pub start: Option<f64>,
    #[serde(rename = "out")]
    pub end: f64,
    /// Decibels that its sound is louder or softer.
    #[serde(default)]
    pub gain: Option<f64>,
    /// Leaves its sound out.
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Piece {
    /// Where in the file it starts.
    pub fn from(&self) -> f64 {
        self.start.unwrap_or_default()
    }

    /// When it goes from the frame, in seconds from the start of the scene.
    pub fn until(&self) -> f64 {
        self.at + self.end - self.from()
    }
}

/// The view of the scene. The frame as it is drawn when empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Camera {
    /// Keyframes of `x` and `y` (the point of the scene in the middle of the frame), `zoom` and
    /// `rotate`.
    pub properties: IndexMap<String, Keys>,
    pub extra: Extra,
}

/// An entrance or an exit.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Move {
    /// When it starts.
    pub at: f64,
    /// How long it takes.
    pub dur: f64,
    /// `fade` when missing.
    #[serde(default)]
    pub preset: Option<String>,
    /// The preset's own when missing.
    #[serde(default)]
    pub ease: Option<Ease>,
    /// For an element drawn in a loop: how much later each copy starts than the one before.
    #[serde(default)]
    pub stagger: Option<f64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The keyframes of one property, in time order.
pub type Keys = Vec<Key>;

/// One keyframe, written `[at, value]` or `[at, value, ease]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub at: f64,
    pub value: Value,
    /// How the value gets here from the keyframe before. `in-out` when missing.
    pub ease: Option<Ease>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    /// A colour, or for a property of the scene's own any text.
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Ease {
    /// One of [`EASES`](crate::EASES), or of the kit's.
    Named(String),
    /// The control points of a cubic Bézier curve, as in CSS.
    Curve([f64; 4]),
}

/// Why a timeline cannot be opened. The text is written for Claude.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Not JSON, or not in the shape of a timeline.
    Broken(String),
    /// From a newer version of the format. It must not be written over.
    Newer(u64),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Broken(why) => write!(f, "The timeline cannot be read: {why}."),
            Self::Newer(version) => write!(
                f,
                "The timeline has version {version}, and this canvas knows {VERSION}. Update the \
                 plugin to open it."
            ),
        }
    }
}

impl std::error::Error for ParseError {}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            version: VERSION,
            tracks: IndexMap::new(),
            camera: Camera::default(),
            extra: Extra::new(),
        }
    }
}

impl Timeline {
    /// Read a timeline file. Fields it does not know are kept. [`Timeline::problems`] says what is
    /// wrong in one that can be read.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        #[derive(Deserialize)]
        struct Version {
            version: Option<serde_json::Value>,
        }
        let broken = |error: serde_json::Error| ParseError::Broken(error.to_string());
        // The version first: a newer file may have another shape.
        let version = serde_json::from_str::<Version>(text).map_err(broken)?.version;
        match version.as_ref().and_then(serde_json::Value::as_u64) {
            Some(1) => serde_json::from_str::<Json>(text).and_then(Json::read).map_err(broken),
            Some(newer) if newer > u64::from(VERSION) => Err(ParseError::Newer(newer)),
            _ => Err(ParseError::Broken(format!("\"version\" has to be {VERSION}"))),
        }
    }
}

fn tracks<'de, D: Deserializer<'de>>(from: D) -> Result<IndexMap<String, Track>, D::Error> {
    let mut tracks = IndexMap::new();
    for (id, fields) in IndexMap::<String, Extra>::deserialize(from)? {
        let track = Fields::read(fields, &crate::PROPERTIES, true).and_then(Fields::track);
        tracks.insert(id.clone(), track.map_err(|why| named(&id, &why))?);
    }
    Ok(tracks)
}

fn named<E: de::Error>(id: &str, why: &str) -> E {
    E::custom(format!("in \"{id}\", {why}"))
}

/// The fields of a track or the camera, with the lists of keyframes told apart.
struct Fields {
    properties: IndexMap<String, Keys>,
    rest: Extra,
}

impl Fields {
    /// `own` is whether names of the scene's own (`--level`) are properties too.
    fn read(all: Extra, known: &[&str], own: bool) -> Result<Self, String> {
        let mut fields = Self { properties: IndexMap::new(), rest: Extra::new() };
        for (name, value) in all {
            // Anything else is kept word for word, and `problems` says so when it looks like a slip.
            if !known.contains(&name.as_str()) && !(own && name.starts_with("--")) {
                fields.rest.insert(name, value);
                continue;
            }
            if !matches!(value, Json::List(_)) {
                return Err(format!(
                    "\"{name}\" has to be a list of keyframes, such as [[0, 0], [1.5, 120]]"
                ));
            }
            let keys = value.read().map_err(|e| format!("\"{name}\": {e}"))?;
            fields.properties.insert(name, keys);
        }
        Ok(fields)
    }

    fn take<T: DeserializeOwned>(&mut self, name: &str) -> Result<Option<T>, String> {
        let value = self.rest.shift_remove(name);
        value.map(|v| v.read().map_err(|e| format!("\"{name}\": {e}"))).transpose()
    }

    fn track(mut self) -> Result<Track, String> {
        Ok(Track {
            enter: self.take("enter")?,
            exit: self.take("exit")?,
            origin: self.take("origin")?,
            film: self.take("film")?,
            properties: self.properties,
            extra: self.rest,
        })
    }
}

impl<'de> Deserialize<'de> for Camera {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let all = Extra::deserialize(from)?;
        let fields =
            Fields::read(all, &crate::CAMERA, false).map_err(|why| named("camera", &why))?;
        Ok(Self { properties: fields.properties, extra: fields.rest })
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Eased(f64, Value, Ease),
            Plain(f64, Value),
        }
        match Written::deserialize(from) {
            Ok(Written::Eased(at, value, ease)) => Ok(Self { at, value, ease: Some(ease) }),
            Ok(Written::Plain(at, value)) => Ok(Self { at, value, ease: None }),
            Err(_) => Err(de::Error::custom(
                "a keyframe is [seconds, value] or [seconds, value, ease], where the ease is a \
                 name or four numbers",
            )),
        }
    }
}
