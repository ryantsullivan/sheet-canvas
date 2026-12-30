//! Writing a timeline file: one line for each entrance, exit and property, so that a drag on the
//! timeline is a change of one line.

use serde::Serialize;

use crate::{Camera, Ease, Extra, Json, Key, Keys, Move, Piece, Timeline, Track, Value};

impl Timeline {
    /// The text of the file. Times are written to the millisecond and values to four decimals, except
    /// those of the scene's own properties, which are written in full.
    pub fn to_json(&self) -> String {
        let mut fields = vec![("version".to_owned(), self.version.to_string())];
        let tracks = self.tracks.iter().map(|(id, track)| (id.clone(), block(lines(track), 2)));
        fields.push(("tracks".into(), block(tracks.collect(), 1)));
        let camera = camera(&self.camera);
        if !camera.is_empty() {
            fields.push(("camera".into(), block(camera, 1)));
        }
        fields.extend(extra(&self.extra));
        block(fields, 0) + "\n"
    }
}

/// An object with a line for each field.
fn block(fields: Vec<(String, String)>, depth: usize) -> String {
    if fields.is_empty() {
        return "{}".into();
    }
    let pad = "  ".repeat(depth);
    let lines: Vec<_> = fields
        .iter()
        .map(|(name, text)| format!("{pad}  {}: {text}", inline(&name.as_str().into())))
        .collect();
    format!("{{\n{}\n{pad}}}", lines.join(",\n"))
}

fn lines(track: &Track) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut add = |name: &str, value: Option<Json>| {
        fields.extend(value.map(|value| (name.to_owned(), inline(&value))));
    };
    add("enter", track.enter.as_ref().map(entrance));
    add("exit", track.exit.as_ref().map(entrance));
    add("origin", track.origin.map(|[x, y]| [number(x, 4), number(y, 4)].into_iter().collect()));
    // A line for each piece, so that a trim is a change of one line.
    fields.extend(track.film.as_ref().map(|film| ("film".to_owned(), pieces(film))));
    fields
        .extend(track.properties.iter().map(|(name, keys)| (name.clone(), keyframes(name, keys))));
    fields.extend(extra(&track.extra));
    fields
}

fn camera(camera: &Camera) -> Vec<(String, String)> {
    let keys = camera.properties.iter().map(|(name, keys)| (name.clone(), keyframes(name, keys)));
    keys.chain(extra(&camera.extra)).collect()
}

fn extra(extra: &Extra) -> impl Iterator<Item = (String, String)> {
    extra.iter().map(|(name, value)| (name.clone(), inline(value)))
}

fn entrance(step: &Move) -> Json {
    let mut fields = Extra::new();
    fields.insert("at".into(), number(step.at, 3));
    fields.insert("dur".into(), number(step.dur, 3));
    if let Some(preset) = &step.preset {
        fields.insert("preset".into(), preset.as_str().into());
    }
    if let Some(it) = &step.ease {
        fields.insert("ease".into(), ease(it));
    }
    if let Some(stagger) = step.stagger {
        fields.insert("stagger".into(), number(stagger, 3));
    }
    fields.extend(step.extra.clone());
    Json::Object(fields)
}

fn pieces(film: &[Piece]) -> String {
    let lines: Vec<_> = film.iter().map(|it| format!("        {}", inline(&piece(it)))).collect();
    if lines.is_empty() { "[]".into() } else { format!("[\n{}\n      ]", lines.join(",\n")) }
}

fn piece(piece: &Piece) -> Json {
    let mut fields = Extra::new();
    fields.insert("src".into(), piece.src.as_str().into());
    fields.insert("at".into(), number(piece.at, 3));
    fields.extend(piece.start.map(|start| ("in".into(), number(start, 3))));
    fields.insert("out".into(), number(piece.end, 3));
    fields.extend(piece.gain.map(|gain| ("gain".into(), number(gain, 2))));
    fields.extend(piece.muted.map(|muted| ("muted".into(), Json::Bool(muted))));
    fields.extend(piece.extra.clone());
    Json::Object(fields)
}

fn keyframes(name: &str, keys: &Keys) -> String {
    let own = name.starts_with("--");
    inline(&keys.iter().map(|it| key(it, own)).collect())
}

fn key(key: &Key, own: bool) -> Json {
    let value = match &key.value {
        Value::Number(value) if own && value.fract() != 0.0 => (*value).into(),
        Value::Number(value) => number(*value, 4),
        Value::Text(text) => text.as_str().into(),
    };
    let parts = [Some(number(key.at, 3)), Some(value), key.ease.as_ref().map(ease)];
    parts.into_iter().flatten().collect()
}

fn ease(ease: &Ease) -> Json {
    match ease {
        Ease::Named(name) => name.as_str().into(),
        Ease::Curve(points) => points.iter().map(|&point| number(point, 4)).collect(),
    }
}

/// A number to so many decimals, and without any when it is whole.
fn number(value: f64, decimals: i32) -> Json {
    let unit = 10f64.powi(decimals);
    let short = (value * unit).round() / unit;
    // What is whole already stays as it is: rounding a large number would change it.
    let short = if value.fract() == 0.0 { value } else { short };
    if short.fract() == 0.0 && short.abs() < 9e15 { (short as i64).into() } else { short.into() }
}

/// A value on one line, with the spaces a person would write.
fn inline(value: &Json) -> String {
    struct Spaced;
    impl serde_json::ser::Formatter for Spaced {
        fn begin_array_value<W: ?Sized + std::io::Write>(
            &mut self,
            to: &mut W,
            first: bool,
        ) -> std::io::Result<()> {
            to.write_all(if first { b"" } else { b", " })
        }
        fn begin_object_key<W: ?Sized + std::io::Write>(
            &mut self,
            to: &mut W,
            first: bool,
        ) -> std::io::Result<()> {
            to.write_all(if first { b" " } else { b", " })
        }
        fn begin_object_value<W: ?Sized + std::io::Write>(
            &mut self,
            to: &mut W,
        ) -> std::io::Result<()> {
            to.write_all(b": ")
        }
        fn end_object<W: ?Sized + std::io::Write>(&mut self, to: &mut W) -> std::io::Result<()> {
            to.write_all(b" }")
        }
    }
    let mut text = Vec::new();
    // Writing a value that is already JSON to memory cannot fail.
    let _ = value.serialize(&mut serde_json::Serializer::with_formatter(&mut text, Spaced));
    String::from_utf8(text).unwrap_or_default()
}
