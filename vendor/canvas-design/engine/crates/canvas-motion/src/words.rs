//! The words that a frame shows, with where they are and how well they stand out. Whoever checks a scene
//! goes by this, since only the finished frame has the place, size and colours of everything on it.

use resvg::tiny_skia::Pixmap;
use resvg::usvg::{Group, Node, Paint, Rect, Text, TextChunk, Transform, Tree};
use serde::{Deserialize, Serialize};

/// Words that a `<text>` draws. Measures are in the pixels of the scene, at its full size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Words {
    pub text: String,
    /// The box around the letters as they are drawn: x, y, width and height.
    pub area: [f32; 4],
    /// The size of the smallest letters, with every scale and the camera.
    pub size: f32,
    /// The colour that most of what is behind them has. Nothing over a photo or a gradient.
    pub behind: Option<[u8; 3]>,
    /// The colours that they are in, each with its words.
    pub inks: Vec<Ink>,
}

/// Some of the words, all in one colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ink {
    pub text: String,
    /// As `[r, g, b]`, already dimmed as the words are. Nothing for a gradient or a pattern, or when a shape
    /// under the words is dimmed with them.
    pub color: Option<[u8; 3]>,
    /// How much of the colour is there, from 0 to 1.
    pub opacity: f32,
    /// Whether they were as plain one frame before. Words that are on their way in or out were not.
    pub steady: bool,
}

/// Say which inks have been as plain as they are since the frame `before`.
pub(crate) fn steady(words: &mut [Words], before: &[Words]) {
    for one in words {
        // The same words, however far they have moved.
        let same = before.iter().filter(|was| was.text == one.text);
        for ink in &mut one.inks {
            let as_plain =
                |was: &Ink| was.text == ink.text && (was.opacity - ink.opacity).abs() < 0.001;
            ink.steady = same.clone().any(|was| was.inks.iter().any(as_plain));
        }
    }
}

/// Colours this near to one another are taken for the same one.
const NEAR: i32 = 8;
/// The share of what is behind that has to have one colour.
const MOST: f32 = 0.6;
/// What is fainter than this is not there.
const NOTHING: f32 = 0.05;

/// The frame without its words, to see what is behind them.
pub(crate) fn wordless(svg: &str) -> String {
    const NONE: &str = "<style>text{opacity:0 !important}</style>";
    match svg.split_once('>') {
        Some((root, rest)) if !root.ends_with('/') => format!("{root}>{NONE}{rest}"),
        _ => svg.into(),
    }
}

/// What the tree shows. `drawn` is a picture of [`wordless`] with the background, of any size.
pub(crate) fn words(tree: &Tree, drawn: &Pixmap) -> Vec<Words> {
    let mut out = Vec::new();
    group(tree.root(), 1.0, &mut Vec::new(), &mut |text, opacity, dimmed| {
        out.extend(read(text, opacity, dimmed, tree, drawn));
    });
    out
}

/// `dimmed` are the groups around that are see-through as one.
fn group<'a>(
    all: &'a Group,
    opacity: f32,
    dimmed: &mut Vec<&'a Group>,
    each: &mut impl FnMut(&Text, f32, &[&Group]),
) {
    let own = all.opacity().get();
    let opacity = opacity * own;
    // What is cut or masked may not show, and nobody can say how much of it does.
    if opacity < NOTHING || all.mask().is_some() || all.clip_path().is_some() {
        return;
    }
    if own < 1.0 {
        dimmed.push(all);
    }
    for node in all.children() {
        match node {
            Node::Group(inside) => group(inside, opacity, dimmed, each),
            Node::Text(text) => each(text, opacity, dimmed),
            _ => {}
        }
    }
    if own < 1.0 {
        dimmed.pop();
    }
}

/// The box around what a group shows, placed by `around`. The box that comes with a text is wrong once it
/// has an emoji: the shapes of that have no place on the frame of their own, and each is cut to size.
fn seen(all: &Group, around: Transform) -> Option<Rect> {
    let place = around.pre_concat(all.transform());
    let boxes = all.children().iter().filter_map(|node| match node {
        Node::Group(inside) => seen(inside, place),
        other => other.bounding_box()?.transform(place),
    });
    let whole = boxes.reduce(|a, b| {
        let (left, top) = (a.left().min(b.left()), a.top().min(b.top()));
        let (right, bottom) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
        Rect::from_ltrb(left, top, right, bottom).unwrap_or(a)
    })?;
    let Some(cut) = all.clip_path() else { return Some(whole) };
    whole.intersect(&cut.root().bounding_box()?.transform(place.pre_concat(cut.transform()))?)
}

/// Whether a group has a shape or a picture where the words are.
fn holds(all: &Group, area: Rect) -> bool {
    all.children().iter().any(|node| match node {
        Node::Group(inside) => holds(inside, area),
        Node::Text(_) => false,
        other => other.abs_stroke_bounding_box().is_some_and(|it| it.intersect(&area).is_some()),
    })
}

fn read(
    text: &Text,
    opacity: f32,
    dimmed: &[&Group],
    tree: &Tree,
    drawn: &Pixmap,
) -> Option<Words> {
    // Of the letters, without the room that a font keeps around them.
    let area = seen(text.flattened(), text.abs_transform())?;
    // Words that wait beside the frame, or that the camera has left behind, are not on it.
    area.intersect(&Rect::from_xywh(0.0, 0.0, tree.size().width(), tree.size().height())?)?;
    // What is dimmed together with a shape under it shows what is behind both, which the picture does not
    // tell.
    let known = !dimmed.iter().any(|group| holds(group, area));
    let area = [area.x(), area.y(), area.width(), area.height()];
    let behind = behind(area, tree, drawn);
    let (mut said, mut inks, mut size) = (String::new(), Vec::<Ink>::new(), f32::MAX);
    let mut before: Option<&TextChunk> = None;
    for chunk in text.chunks() {
        let apart = if before.is_some_and(|before| goes_on(before, chunk)) { "" } else { " " };
        before = Some(chunk);
        said.push_str(apart);
        said.push_str(chunk.text());
        // Where the last ink stopped in this chunk.
        let mut done: Option<usize> = None;
        for span in chunk.spans() {
            let words = chunk.text().get(span.start()..span.end()).unwrap_or_default();
            if !span.is_visible() || plain(words).is_empty() {
                continue;
            }
            // Letters that are only an outline have the colour of that.
            let fill = span.fill().map(|fill| (fill.paint(), fill.opacity()));
            let line = span.stroke().map(|stroke| (stroke.paint(), stroke.opacity()));
            let Some((paint, own)) = fill.filter(|(_, own)| own.get() >= NOTHING).or(line) else {
                continue;
            };
            let opacity = opacity * own.get();
            if opacity < NOTHING {
                continue;
            }
            size = size.min(span.font_size().get());
            let own = match paint {
                Paint::Color(color) if known || opacity > 0.99 => {
                    Some([color.red, color.green, color.blue])
                }
                _ => None,
            };
            let color = own.map(|own| behind.map_or(own, |behind| mixed(own, behind, opacity)));
            // What is between two spans, or two chunks. Words that do not show can be there too.
            let between = match done {
                Some(done) => chunk.text().get(done..span.start()).unwrap_or_default(),
                None => apart,
            };
            let between = if between.trim().is_empty() { between } else { " " };
            match inks.last_mut() {
                Some(last) if last.color == color && last.opacity == opacity => {
                    last.text.push_str(between);
                    last.text.push_str(words);
                }
                _ => inks.push(Ink { text: words.into(), color, opacity, steady: true }),
            }
            done = Some(span.end());
        }
    }
    let place = text.abs_transform();
    let size = size * (place.sx * place.sy - place.kx * place.ky).abs().sqrt();
    inks.iter_mut().for_each(|ink| ink.text = plain(&ink.text));
    (!inks.is_empty()).then_some(Words { text: plain(&said), area, size, behind, inks })
}

/// With one space between words, and without what only leads a line of several scripts.
fn plain(text: &str) -> String {
    let text = text.replace(crate::mixed::LEAD, "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a chunk goes on with the word before it: each letter with a place of its own, on one line.
fn goes_on(before: &TextChunk, chunk: &TextChunk) -> bool {
    let right = before.x().zip(chunk.x()).is_some_and(|(before, now)| now > before);
    let line = chunk.y().is_none() || chunk.y() == before.y();
    before.text().chars().count() == 1 && right && line
}

/// Dimmed words look like what is behind them shows through.
fn mixed(own: [u8; 3], behind: [u8; 3], opacity: f32) -> [u8; 3] {
    let mix = |n: usize| f32::from(own[n]) * opacity + f32::from(behind[n]) * (1.0 - opacity);
    [0, 1, 2].map(|n| mix(n).round() as u8)
}

/// The colour that most of the box has behind the words.
fn behind(area: [f32; 4], tree: &Tree, drawn: &Pixmap) -> Option<[u8; 3]> {
    let [x, y, width, height] = area;
    let (across, down) =
        (drawn.width() as f32 / tree.size().width(), drawn.height() as f32 / tree.size().height());
    // Thin letters can be less than a pixel high in the picture.
    let room = 2.0;
    let edge = |at: f32, scale: f32, most: u32| (at * scale).clamp(0.0, most as f32) as u32;
    let columns =
        edge(x - room, across, drawn.width())..edge(x + width + room, across, drawn.width());
    let rows = edge(y - room, down, drawn.height())..edge(y + height + room, down, drawn.height());
    let mut seen: Vec<([u8; 3], u32)> = Vec::new();
    let mut all = 0;
    for row in rows {
        for column in columns.clone() {
            let pixel = drawn.pixel(column, row)?.demultiply();
            // Nothing is there, and what will be is not known.
            if pixel.alpha() < 255 {
                return None;
            }
            let color = [pixel.red(), pixel.green(), pixel.blue()];
            all += 1;
            match seen.iter().position(|(known, _)| near(*known, color)) {
                Some(at) => seen[at].1 += 1,
                // A photo has very many. One that comes this late is not the one that most of it has.
                None if seen.len() < 64 => seen.push((color, 1)),
                None => {}
            }
        }
    }
    let (color, count) = seen.into_iter().max_by_key(|(_, count)| *count)?;
    (count as f32 >= all as f32 * MOST).then_some(color)
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    (0..3).all(|n| (i32::from(a[n]) - i32::from(b[n])).abs() <= NEAR)
}
