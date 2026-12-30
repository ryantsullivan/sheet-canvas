//! Turns a frame's SVG into pixels, with the fonts and images of the scene and no others.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use resvg::{
    tiny_skia::{Color, Pixmap, Transform},
    usvg::{self, Font, FontData, FontFamily, FontKey, FontResolver, FontStyle, ImageKind, Node},
};
use serde::{Deserialize, Serialize};
use skrifa::MetadataProvider;

use crate::{Reel, RenderError, bytes, emoji, film, mixed, picture::is_whole};

/// One font file, as a kit or a stylesheet declares it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FontFace {
    /// The name that scenes use, which may not be the one in the file.
    pub family: String,
    /// The lightest and the boldest it can be. The same twice, unless the font is variable.
    pub weight: (u16, u16),
    pub italic: bool,
    /// WOFF2, WOFF, TrueType or OpenType.
    #[serde(with = "bytes")]
    pub data: Vec<u8>,
}

/// The fonts of a scene. A family can have several files, for its weights and for its alphabets.
struct Fonts {
    faces: Vec<Face>,
    /// Letters that no font has.
    missing: Mutex<BTreeSet<char>>,
    /// The emoji so far.
    pictures: Mutex<Vec<Picture>>,
}

struct Face {
    family: String,
    weight: (u16, u16),
    italic: bool,
    data: FontData,
}

impl Face {
    fn has(&self, letter: char) -> bool {
        let font = skrifa::FontRef::from_index(self.data.as_bytes(), self.data.index).ok();
        font.is_some_and(|font| font.charmap().map(letter).is_some())
    }

    /// How far it is from what was asked for. The slant counts before the weight, as in CSS.
    fn distance(&self, font: &Font) -> (bool, u16) {
        let wanted = font.weight();
        let nearest = wanted.clamp(self.weight.0, self.weight.1);
        (self.italic != (font.style() != FontStyle::Normal), wanted.abs_diff(nearest))
    }
}

impl Fonts {
    fn new(faces: &[FontFace]) -> Result<Self, RenderError> {
        let read = |face: &FontFace| {
            let data = match face.data.get(..4) {
                Some(b"wOF2") => wuff::decompress_woff2(&face.data).ok(),
                Some(b"wOFF") => wuff::decompress_woff1(&face.data).ok(),
                _ => Some(face.data.clone()),
            };
            let data = data.filter(|data| skrifa::FontRef::new(data).is_ok()).ok_or_else(|| {
                RenderError::Font(format!("A font file of {} cannot be read.", face.family))
            })?;
            Ok(Face {
                family: face.family.to_lowercase(),
                weight: face.weight,
                italic: face.italic,
                data: FontData::new(data, 0),
            })
        };
        let faces = faces.iter().map(read).collect::<Result<_, _>>()?;
        Ok(Self { faces, missing: Mutex::default(), pictures: Mutex::default() })
    }

    /// The families to look in: those that the scene names, and its first one, which stands in for
    /// `sans-serif` and for a name it does not have.
    fn families(&self, font: &Font) -> Vec<String> {
        let named = font.families().iter().filter_map(|family| match family {
            FontFamily::Named(name) => Some(name.to_lowercase()),
            _ => None,
        });
        named.chain(self.faces.first().map(|first| first.family.clone())).collect()
    }

    /// The nearest face that passes, of one family or of all.
    fn nearest(
        &self,
        family: Option<&str>,
        font: &Font,
        passes: impl Fn(usize, &Face) -> bool,
    ) -> Option<FontKey> {
        let faces = self.faces.iter().enumerate();
        let these = faces.filter(|(at, face)| {
            family.is_none_or(|family| face.family == family) && passes(*at, face)
        });
        these.min_by_key(|(_, face)| face.distance(font)).map(|(at, _)| FontKey(at as u64))
    }
}

/// The letters of a text that none of these fonts has, each once, in the order they come. In a picture
/// they are empty boxes.
pub fn unwritten(fonts: &[FontFace], text: &str) -> Result<String, RenderError> {
    let fonts = Fonts::new(fonts)?;
    let mut out = String::new();
    for letter in text.chars() {
        // What joins letters or picks a variant of one shows nothing by itself.
        let joins =
            matches!(letter, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{fe00}'..='\u{fe0f}');
        if letter.is_whitespace() || letter.is_control() || joins || out.contains(letter) {
            continue;
        }
        if !fonts.faces.iter().any(|face| face.has(letter)) {
            out.push(letter);
        }
    }
    Ok(out)
}

/// An emoji that a drawing had, with the font in which one character stands in for it.
struct Picture {
    emoji: String,
    data: Option<FontData>,
}

/// Before the number of a face and that of a letter, as the name of the font for that letter: the family of
/// that face.
const BY_LETTER: &str = "canvas-letter-";

/// The names in a `font-family`, as [`Face::family`] has them.
fn family_names(families: &str) -> impl Iterator<Item = String> {
    families.split(',').map(|name| name.trim().trim_matches(['"', '\'']).to_lowercase())
}

/// Before the number of a [`Picture`], as the name of its font.
const PICTURE: &str = "canvas-emoji-";

impl Fonts {
    /// What stands in for an emoji, and the name of the font for that.
    fn stand_in(&self, emoji: &str) -> Option<(char, String)> {
        let mut pictures = self.pictures.lock().unwrap();
        let had = pictures.iter().position(|had| had.emoji == emoji);
        let at = had.unwrap_or(pictures.len());
        let letter = char::from_u32(emoji::STAND_INS.start + u32::try_from(at).ok()?)?;
        if !emoji::STAND_INS.contains(&u32::from(letter)) {
            return None;
        }
        if had.is_none() {
            // The last one that can, since what a kit lacks comes after what it has.
            let data = self.faces.iter().rev().find_map(|face| {
                let picture = emoji::picture(&face.data, emoji)?;
                let font = emoji::font_of(face.data.as_bytes(), letter, picture)?;
                Some(FontData::new(font, 0))
            });
            pictures.push(Picture { emoji: emoji.into(), data });
        }
        pictures[at].data.as_ref().map(|_| (letter, format!("{PICTURE}{at}")))
    }

    /// The font for the picture with this number, which comes after those of the scene.
    fn of_picture(&self, at: usize) -> Option<FontKey> {
        let there = self.pictures.lock().unwrap().get(at)?.data.is_some();
        there.then_some(FontKey((self.faces.len() + at) as u64))
    }

    /// The drawing with what `usvg` needs to find the right font for every letter.
    fn sorted(&self, svg: &str) -> String {
        let svg = emoji::replaced(svg, |emoji| self.stand_in(emoji));
        let Some(first) = self.faces.first() else { return svg.into_owned() };
        // The family that writes the words where these are named, as in `select_font`.
        let base = |families: &str| {
            let there = |name: &String| self.faces.iter().any(|face| face.family == *name);
            family_names(families).find(there).unwrap_or_else(|| first.family.clone())
        };
        let font = |families: &str, letter: char| {
            let base = base(families);
            let plain = letter < '\u{250}' && base == first.family;
            if plain || letter.is_whitespace() || emoji::STAND_INS.contains(&u32::from(letter)) {
                return None;
            }
            if self.faces.iter().any(|face| face.family == base && face.has(letter)) {
                return None;
            }
            let of = |family: Option<&str>| {
                self.faces.iter().position(|face| {
                    family.is_none_or(|family| face.family == family) && face.has(letter)
                })
            };
            let at =
                family_names(families).find_map(|name| of(Some(&name))).or_else(|| of(None))?;
            Some(format!("{BY_LETTER}{at}-{}", u32::from(letter)))
        };
        let same = |families: &str, open: &str, letter: char| {
            let face = |name: &str| name.rsplit_once('-').map(|(face, _)| face.to_string());
            emoji::joins(letter)
                || font(families, letter).is_some_and(|name| face(&name) == face(open))
        };
        let lost = |letter: char| {
            self.missing.lock().unwrap().insert(letter);
        };
        mixed::named(&svg, font, same, lost).into_owned()
    }

    /// A text with its emoji again.
    fn spelled(&self, text: &str) -> String {
        let pictures = self.pictures.lock().unwrap();
        let mut out = String::with_capacity(text.len());
        for letter in text.chars().filter(|&letter| letter != mixed::LEAD) {
            let at = u32::from(letter).checked_sub(emoji::STAND_INS.start);
            match at.and_then(|at| pictures.get(at as usize)) {
                Some(picture) => out.push_str(&picture.emoji),
                None => out.push(letter),
            }
        }
        out
    }
}

impl FontResolver for Fonts {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        if let Some(FontFamily::Named(name)) = font.families().first()
            && let Some(at) = name.strip_prefix(PICTURE)
        {
            return self.of_picture(at.parse().ok()?);
        }
        if let Some(FontFamily::Named(name)) = font.families().first()
            && let Some(letter) = name.strip_prefix(BY_LETTER)
        {
            let (at, letter) = letter.split_once('-')?;
            let letter = char::from_u32(letter.parse().ok()?)?;
            let family = &self.faces.get(at.parse::<usize>().ok()?)?.family;
            return self.nearest(Some(family), font, |_, face| face.has(letter));
        }
        self.families(font).iter().find_map(|family| {
            // A family in several alphabets is chosen by its Latin file, and the others fill in.
            let latin = self.nearest(Some(family), font, |_, face| face.has('a'));
            latin.or_else(|| self.nearest(Some(family), font, |_, _| true))
        })
    }

    fn select_fallback(&self, letter: char, font: &Font, used: &[FontKey]) -> Option<FontKey> {
        // The words around an emoji are looked up with what stands in for it among them.
        if let Some(at) = u32::from(letter).checked_sub(emoji::STAND_INS.start)
            && let Some(font) = self.of_picture(at as usize)
        {
            return Some(font);
        }
        let new = |at: usize, face: &Face| !used.contains(&FontKey(at as u64)) && face.has(letter);
        let families = self.families(font);
        let found = families.iter().find_map(|family| self.nearest(Some(family), font, new));
        let found = found.or_else(|| self.nearest(None, font, new));
        if found.is_none() && !letter.is_whitespace() && letter != mixed::LEAD {
            self.missing.lock().unwrap().insert(letter);
        }
        found
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        let at = usize::try_from(key.0).ok()?;
        match at.checked_sub(self.faces.len()) {
            Some(picture) => self.pictures.lock().unwrap().get(picture)?.data.clone(),
            None => Some(self.faces[at].data.clone()),
        }
    }
}

/// What the player asks about an element. `Ruler` in `src/motion/stage.ts` has the other side.
#[derive(Serialize)]
pub(crate) struct Measure {
    r#box: Option<Area>,
    length: f32,
}

#[derive(Serialize)]
struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

pub(crate) struct Painter {
    fonts: Fonts,
    images: BTreeMap<String, Arc<Vec<u8>>>,
    films: Vec<Reel>,
    /// Pictures that could not be drawn.
    blank: Mutex<BTreeSet<String>>,
}

impl Painter {
    pub fn new(
        fonts: &[FontFace],
        images: &BTreeMap<String, Vec<u8>>,
        films: &[Reel],
    ) -> Result<Self, RenderError> {
        let whole = images.iter().filter(|(_, data)| is_whole(data));
        let images = whole.map(|(name, data)| (name.clone(), Arc::new(data.clone())));
        Ok(Self {
            fonts: Fonts::new(fonts)?,
            images: images.collect(),
            films: films.to_vec(),
            blank: Mutex::default(),
        })
    }

    /// `noted` is whether what cannot be read is said to be missing.
    pub fn read(&self, svg: &str, noted: bool) -> Result<usvg::Tree, RenderError> {
        let known = |name: &str, options: &usvg::Options| {
            // `js/entry.js` names the picture of a film by its file and the moment.
            if let Some((src, time)) = film::named(name) {
                let data = Arc::new(film::still(&self.films, src, time)?);
                return Some(match data.starts_with(b"\x89PNG") {
                    true => ImageKind::PNG(data),
                    false => ImageKind::JPEG(data),
                });
            }
            let data = self.images.get(name)?.clone();
            Some(match data.get(..4)? {
                [0x89, b'P', b'N', b'G'] => ImageKind::PNG(data),
                [0xFF, 0xD8, ..] => ImageKind::JPEG(data),
                b"GIF8" => ImageKind::GIF(data),
                b"RIFF" => ImageKind::WEBP(data),
                _ => {
                    // As on a page, a picture shows no other files.
                    let alone = usvg::Resolvers {
                        image_href: usvg::ImageHrefResolver {
                            resolve_string: Box::new(|_, _, _| None),
                            ..usvg::ImageHrefResolver::default()
                        },
                        font: &self.fonts,
                    };
                    ImageKind::SVG(usvg::Tree::from_data(&data, options, &alone).ok()?)
                }
            })
        };
        let given = |name: &str, options: &usvg::Options, _: &usvg::Resolvers| {
            let found = known(name, options);
            if found.is_none() && noted {
                let what = match film::named(name) {
                    Some((src, _)) => format!("film {src}"),
                    None => format!("picture {name}"),
                };
                self.blank.lock().unwrap().insert(what);
            }
            found
        };
        let resolvers = usvg::Resolvers {
            image_href: usvg::ImageHrefResolver {
                resolve_string: Box::new(given),
                ..usvg::ImageHrefResolver::default()
            },
            font: &self.fonts,
        };
        usvg::Tree::from_str(&self.fonts.sorted(svg), &usvg::Options::default(), &resolvers)
            .map_err(|error| RenderError::Scene(format!("The frame cannot be drawn: {error}")))
    }

    /// A text of a drawing as the scene has it.
    pub fn spelled(&self, text: &str) -> String {
        self.fonts.spelled(text)
    }

    /// What the frames so far could not show.
    pub fn notes(&self) -> Vec<String> {
        let blank = self.blank.lock().unwrap();
        let mut notes: Vec<_> =
            blank.iter().map(|name| format!("The {name} cannot be drawn.")).collect();
        let missing: String = self.fonts.missing.lock().unwrap().iter().collect();
        if self.fonts.faces.is_empty() {
            notes.push("The scene has no fonts, so its text is left out.".into());
        } else if !missing.is_empty() {
            notes.push(format!("No font here has these characters: {missing}"));
        }
        notes
    }

    /// The boxes and outlines of the elements that `js/xml.js` numbered.
    pub fn measure(&self, svg: &str, count: usize) -> Result<Vec<Measure>, RenderError> {
        // The scene is measured at its start too, which may be no frame of the video.
        let tree = self.read(svg, false)?;
        let measure = |at: usize| {
            let node = tree.node_by_id(&format!("canvas-motion-measured-{at}"));
            let area = node.and_then(Node::bounding_box);
            let length = match node {
                Some(Node::Path(path)) => length(path.data()),
                _ => 0.0,
            };
            Measure {
                r#box: area.map(|r| Area {
                    x: r.x(),
                    y: r.y(),
                    width: r.width(),
                    height: r.height(),
                }),
                length,
            }
        };
        Ok((0..count).map(measure).collect())
    }

    /// Draw a frame that fills this size.
    pub fn paint(
        &self,
        svg: &str,
        size: (u32, u32),
        background: Option<Color>,
    ) -> Result<Pixmap, RenderError> {
        let tree = self.read(svg, true)?;
        let mut pixels = Pixmap::new(size.0, size.1)
            .ok_or_else(|| RenderError::Size("The frame has no size.".into()))?;
        if let Some(colour) = background {
            pixels.fill(colour);
        }
        // The sides are rounded to whole pixels, each in its own way.
        let whole = tree.size();
        let fill =
            Transform::from_scale(size.0 as f32 / whole.width(), size.1 as f32 / whole.height());
        resvg::render(&tree, fill, &mut pixels.as_mut());
        Ok(pixels)
    }
}

/// How long the outline of a shape is.
fn length(path: &resvg::tiny_skia::Path) -> f32 {
    use resvg::tiny_skia::{PathSegment, Point};
    let steps = 64;
    let (mut start, mut last, mut total) = (Point::zero(), Point::zero(), 0.0);
    let mut line = |from: Point, to: Point| {
        total += (to - from).length();
        to
    };
    for segment in path.segments() {
        last = match segment {
            PathSegment::MoveTo(to) => {
                start = to;
                to
            }
            PathSegment::LineTo(to) => line(last, to),
            PathSegment::Close => line(last, start),
            PathSegment::QuadTo(a, to) => (1..=steps).fold(last, |at, step| {
                let (t, from) = (step as f32 / steps as f32, last);
                let r = 1.0 - t;
                let on = |p: f32, a: f32, b: f32| r * r * p + 2.0 * r * t * a + t * t * b;
                line(at, Point::from_xy(on(from.x, a.x, to.x), on(from.y, a.y, to.y)))
            }),
            PathSegment::CubicTo(a, b, to) => (1..=steps).fold(last, |at, step| {
                let (t, from) = (step as f32 / steps as f32, last);
                let r = 1.0 - t;
                let on = |p: f32, a: f32, b: f32, q: f32| {
                    r * r * r * p + 3.0 * r * r * t * a + 3.0 * r * t * t * b + t * t * t * q
                };
                line(at, Point::from_xy(on(from.x, a.x, b.x, to.x), on(from.y, a.y, b.y, to.y)))
            }),
        };
    }
    total
}
