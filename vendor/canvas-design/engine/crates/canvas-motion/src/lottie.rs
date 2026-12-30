//! Writes scenes as one Lottie animation, for apps and pages that play those. Every shape that a frame draws
//! becomes a layer, and how it moves from frame to frame becomes its keyframes, so whatever moved it (the
//! timeline, the camera, the scene's own code) comes along. Letters are outlines, so no font is needed.
//!
//! Lottie has no filters, masks or blend modes that every player draws, so a scene that uses one is said in
//! [`Lottie::problems`]. Only a picture that is cut to a box keeps its cut.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use resvg::{
    tiny_skia::{Path, PathSegment, Point, Rect, Transform},
    usvg::{
        BlendMode, ClipPath, FillRule, Group, ImageKind, LineCap, LineJoin, LinearGradient, Node,
        Paint, PaintOrder, RadialGradient, SpreadMethod, Tree,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Frames, Notes, RenderError, Renderer, Scene, render::colour};

/// The most layers that a player can be expected to play.
const MOST: usize = 3_000;

/// What one frame draws, from the back to the front.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Outlines {
    shapes: Vec<Shape>,
    /// Pictures that this process has not handed over before, by name.
    pictures: Vec<(String, String)>,
    problems: BTreeSet<String>,
}

/// One shape at one moment.
#[derive(Clone, Serialize, Deserialize)]
struct Shape {
    /// What stays the same for as long as it is the same shape.
    is: Value,
    /// What can change, in this order: place, turn, size, opacity, the colours of the fill and the line with
    /// their opacity, the width of the line, the start of its dashes and the dashes. A picture that is cut
    /// has the corners of the box there. Empty while it does not show.
    now: Vec<f64>,
}

/// Where each of the things that can change is in [`Shape::now`], and how far off it may be.
const PLACE: (Range<usize>, f64) = (0..2, 0.1);
const TURN: (Range<usize>, f64) = (2..3, 0.02);
const SIZE: (Range<usize>, f64) = (3..5, 0.000_7);
const OPACITY: (Range<usize>, f64) = (5..6, 0.008);
const FILL: (Range<usize>, f64) = (6..9, 0.002);
const FILL_OPACITY: (Range<usize>, f64) = (9..10, 0.002);
const LINE: (Range<usize>, f64) = (10..13, 0.002);
const LINE_OPACITY: (Range<usize>, f64) = (13..14, 0.002);
const WIDTH: (Range<usize>, f64) = (14..15, 0.01);
const DASHES: usize = 15;
const DASH: f64 = 0.05;

/// Reads the shapes of the frames of a scene, in its process.
#[derive(Default)]
pub(crate) struct Reader {
    known: HashSet<String>,
}

/// Where something is drawn, and how.
#[derive(Clone, Copy)]
struct Within {
    place: Transform,
    opacity: f32,
    /// The box that it is cut to, and how what is drawn lies in the space of that box.
    cut: Option<(Rect, Transform)>,
}

impl Reader {
    pub fn read(&mut self, tree: &Tree) -> Outlines {
        let mut out = Outlines::default();
        let whole = Within { place: Transform::identity(), opacity: 1.0, cut: None };
        self.group(tree.root(), whole, &mut out);
        out
    }

    fn group(&mut self, group: &Group, mut within: Within, out: &mut Outlines) {
        within.place = within.place.pre_concat(group.transform());
        within.opacity *= group.opacity().get();
        within.cut = within.cut.map(|(cut, lies)| (cut, lies.pre_concat(group.transform())));
        let mut cannot = |what: &str| {
            out.problems.insert(what.into());
        };
        if !group.filters().is_empty() {
            cannot("a filter, such as blur");
        }
        let mut masked = group.mask().is_some();
        if let Some(clip) = group.clip_path() {
            match (box_of(clip), content(group)) {
                (Some(cut), Some(all)) if holds(cut, all) => {}
                (Some(_), None) => {}
                (Some(cut), _) => match within.cut {
                    None => within.cut = Some((cut, Transform::identity())),
                    // Two boxes come to one, as long as they lie the same way.
                    Some((outer, lies)) if lies.kx == 0.0 && lies.ky == 0.0 => {
                        let outer = lies.invert().and_then(|back| outer.transform(back));
                        let Some(both) = outer.and_then(|outer| cut.intersect(&outer)) else {
                            return;
                        };
                        within.cut = Some((both, Transform::identity()));
                    }
                    Some(_) => masked = true,
                },
                _ => masked = true,
            }
        }
        if masked {
            cannot(CLIP);
        }
        if group.blend_mode() != BlendMode::Normal {
            cannot("a blend mode");
        }
        for node in group.children() {
            match node {
                Node::Group(group) => self.group(group, within, out),
                Node::Text(text) => self.group(text.flattened(), within, out),
                Node::Path(path) if path.is_visible() => path_shape(path, within, out),
                Node::Image(image) if image.is_visible() => match image.kind() {
                    ImageKind::SVG(tree) => self.group(tree.root(), within, out),
                    ImageKind::PNG(data) => self.picture(image, "png", data, within, out),
                    ImageKind::JPEG(data) => self.picture(image, "jpeg", data, within, out),
                    ImageKind::GIF(data) => self.picture(image, "gif", data, within, out),
                    ImageKind::WEBP(data) => self.picture(image, "webp", data, within, out),
                },
                _ => {}
            }
        }
    }

    fn picture(
        &mut self,
        image: &resvg::usvg::Image,
        kind: &str,
        data: &[u8],
        within: Within,
        out: &mut Outlines,
    ) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        data.hash(&mut hash);
        let name = format!("picture-{:016x}", hash.finish());
        let size = image.size();
        let mut is = json!({ "picture": name, "w": size.width(), "h": size.height() });
        let mut cut_at = None;
        if let Some((cut, lies)) = within.cut {
            let mut corners = [
                Point::from_xy(cut.left(), cut.top()),
                Point::from_xy(cut.right(), cut.top()),
                Point::from_xy(cut.right(), cut.bottom()),
                Point::from_xy(cut.left(), cut.bottom()),
            ];
            let Some(back) = lies.invert() else { return };
            back.map_points(&mut corners);
            is["cut"] = json!(true);
            cut_at = Some(corners);
        }
        let Some(mut now) = placed(within.place, within.opacity, out) else { return };
        if !now.is_empty() {
            now.resize(DASHES, 0.0);
            now.extend(cut_at.iter().flatten().flat_map(|p| [p.x, p.y]).map(f64::from));
            if self.known.insert(name.clone()) {
                let data = if kind == "jpeg" { upright(data) } else { data.into() };
                let data = format!("data:image/{kind};base64,{}", STANDARD.encode(data));
                out.pictures.push((name, data));
            }
        }
        out.shapes.push(Shape { is, now });
    }
}

const CLIP: &str = "a mask or a clip";

/// A JPEG without its Exif part. The renderer does not turn a photo as that part says, but a browser would.
fn upright(data: &[u8]) -> Cow<'_, [u8]> {
    let mut at = 2;
    while let Some(&[0xff, kind, high, low]) = data.get(at..at + 4) {
        let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
        // The picture itself starts here.
        if kind == 0xda || end < at + 4 || end > data.len() {
            break;
        }
        if kind == 0xe1 && data[at + 4..end].starts_with(b"Exif") {
            return [&data[..at], &data[end..]].concat().into();
        }
        at = end;
    }
    data.into()
}

fn path_shape(path: &resvg::usvg::Path, within: Within, out: &mut Outlines) {
    let Some(mut now) = placed(within.place, within.opacity, out) else { return };
    let shows = !now.is_empty();
    if shows && within.cut.is_some() {
        out.problems.insert(CLIP.into());
    }
    now.resize(6, 0.0);
    let paint = |paint: &Paint, opacity: f32, now: &mut Vec<f64>| -> Option<Value> {
        let (kind, colour) = match paint {
            Paint::Color(c) => (json!("plain"), [c.red, c.green, c.blue]),
            Paint::LinearGradient(gradient) => (linear(gradient)?, [0; 3]),
            Paint::RadialGradient(gradient) => (radial(gradient)?, [0; 3]),
            Paint::Pattern(_) => return None,
        };
        now.extend(colour.map(|c| f64::from(c) / 255.0));
        now.push(f64::from(opacity));
        Some(kind)
    };
    let before = now.len();
    let mut is = json!({ "outline": outline(path.data()) });
    let mut whole = true;
    if let Some(fill) = path.fill() {
        let kind = paint(fill.paint(), fill.opacity().get(), &mut now);
        whole &= kind.is_some();
        is["fill"] = json!([kind, if fill.rule() == FillRule::EvenOdd { 2 } else { 1 }]);
    }
    now.resize(before + 4, 0.0);
    if let Some(line) = path.stroke() {
        let kind = paint(line.paint(), line.opacity().get(), &mut now);
        whole &= kind.is_some();
        now.resize(before + 8, 0.0);
        now.extend([line.width().get(), line.dashoffset()].map(f64::from));
        now.extend(line.dasharray().into_iter().flatten().map(|dash| f64::from(*dash)));
        let cap = match line.linecap() {
            LineCap::Butt => 1,
            LineCap::Round => 2,
            LineCap::Square => 3,
        };
        let join = match line.linejoin() {
            LineJoin::Miter | LineJoin::MiterClip => 1,
            LineJoin::Round => 2,
            LineJoin::Bevel => 3,
        };
        let dashes = line.dasharray().map_or(0, <[f32]>::len);
        is["line"] = json!([kind, cap, join, line.miterlimit().get(), dashes]);
        is["line_first"] = json!(path.paint_order() == PaintOrder::StrokeAndFill);
    }
    now.resize(now.len().max(DASHES), 0.0);
    if !shows {
        now.clear();
    } else if !whole {
        out.problems.insert("a pattern, or a gradient that Lottie does not have".into());
        return;
    }
    out.shapes.push(Shape { is, now });
}

/// The place, turn, size and opacity that a matrix comes to, or an empty list when nothing would show.
/// Nothing when Lottie cannot place it, which is then among the problems.
fn placed(t: Transform, opacity: f32, out: &mut Outlines) -> Option<Vec<f64>> {
    match matrix(t) {
        _ if opacity <= 0.0 => Some(Vec::new()),
        Ok(None) => Some(Vec::new()),
        Ok(Some(mut now)) => {
            now.push(opacity.into());
            Some(now)
        }
        Err(Slanted) => {
            out.problems.insert("a slanted shape".into());
            None
        }
    }
}

struct Slanted;

/// The place, turn and size that a matrix comes to. Nothing when it leaves no area.
fn matrix(t: Transform) -> Result<Option<Vec<f64>>, Slanted> {
    let [a, b, c, d] = [t.sx, t.ky, t.kx, t.sy].map(f64::from);
    let wide = a.hypot(b);
    let area = a * d - b * c;
    if wide < 1e-6 || area.abs() < 1e-9 {
        return Ok(None);
    }
    let high = area / wide;
    if (a * c + b * d).abs() / (wide * high.abs()) > 0.002 {
        return Err(Slanted);
    }
    Ok(Some(vec![f64::from(t.tx), f64::from(t.ty), b.atan2(a).to_degrees(), wide, high]))
}

/// The box that a clip is, when it is a plain upright one.
fn box_of(clip: &ClipPath) -> Option<Rect> {
    let [Node::Path(path)] = clip.root().children() else { return None };
    let t = clip.transform().pre_concat(clip.root().transform());
    let bounds = path.data().bounds();
    let mut points = path.data().points().to_vec();
    if points.len() == 5 && points[0] == points[4] {
        points.pop();
    }
    let straight = path.data().segments().all(|segment| {
        matches!(segment, PathSegment::MoveTo(_) | PathSegment::LineTo(_) | PathSegment::Close)
    });
    // Around a box, only one of the two numbers changes from corner to corner.
    let around = points.len() == 4
        && (0..4).all(|n| {
            let (a, b) = (points[n], points[(n + 1) % 4]);
            (a.x == b.x) != (a.y == b.y)
        })
        && points[0].x != points[2].x
        && points[0].y != points[2].y;
    let plain = clip.clip_path().is_none() && path.is_visible() && t.kx == 0.0 && t.ky == 0.0;
    (plain && straight && around).then(|| bounds.transform(t)).flatten()
}

/// Whether all of it is in the box.
fn holds(clip: Rect, all: Rect) -> bool {
    let near = 0.01;
    all.left() >= clip.left() - near
        && all.top() >= clip.top() - near
        && all.right() <= clip.right() + near
        && all.bottom() <= clip.bottom() + near
}

/// The bounds of what is in a group, in its own space and before its own clip. The group itself only knows
/// those that are left after a picture is cut.
fn content(group: &Group) -> Option<Rect> {
    let of = |node: &Node| match node {
        Node::Group(group) => {
            let all = content(group)?;
            let cut = group.clip_path().and_then(box_of);
            cut.map_or(Some(all), |cut| all.intersect(&cut))?.transform(group.transform())
        }
        Node::Text(text) => content(text.flattened())?.transform(text.flattened().transform()),
        Node::Path(path) => path.stroke_bounding_box(),
        Node::Image(image) => image.size().to_rect(0.0, 0.0),
    };
    group.children().iter().filter_map(of).reduce(|a, b| {
        let [left, top] = [a.left().min(b.left()), a.top().min(b.top())];
        let [right, bottom] = [a.right().max(b.right()), a.bottom().max(b.bottom())];
        Rect::from_ltrb(left, top, right, bottom).unwrap_or(a)
    })
}

/// A gradient as Lottie writes it, or nothing when it has none like it.
fn linear(gradient: &LinearGradient) -> Option<Value> {
    if gradient.spread_method() != SpreadMethod::Pad {
        return None;
    }
    let mut ends = [
        Point::from_xy(gradient.x1(), gradient.y1()),
        Point::from_xy(gradient.x2(), gradient.y2()),
        // On the line of one colour through the first.
        Point::from_xy(
            gradient.x1() - (gradient.y2() - gradient.y1()),
            gradient.y1() + (gradient.x2() - gradient.x1()),
        ),
    ];
    gradient.transform().map_points(&mut ends);
    let [from, to, side] = ends;
    // Stretched, that line may not be square to the gradient any more, as Lottie takes it to be.
    let (across, along) = (side - from, to - from);
    let normal = Point::from_xy(-across.y, across.x);
    let length = normal.x * normal.x + normal.y * normal.y;
    if length == 0.0 {
        return None;
    }
    let by = (along.x * normal.x + along.y * normal.y) / length;
    let to = Point::from_xy(from.x + normal.x * by, from.y + normal.y * by);
    Some(
        json!({ "t": 1, "s": still(&[from.x, from.y]), "e": still(&[to.x, to.y]), "g": stops(gradient.stops()) }),
    )
}

fn radial(gradient: &RadialGradient) -> Option<Value> {
    let t = gradient.transform();
    let middle = gradient.fx() == gradient.cx() && gradient.fy() == gradient.cy();
    let round = matrix(t).ok().flatten()?;
    let even = (round[3] - round[4].abs()).abs() < round[3] * 0.002;
    if gradient.spread_method() != SpreadMethod::Pad
        || !middle
        || gradient.fr().get() > 0.0
        || !even
    {
        return None;
    }
    let mut ends = [
        Point::from_xy(gradient.cx(), gradient.cy()),
        Point::from_xy(gradient.cx() + gradient.r().get(), gradient.cy()),
    ];
    t.map_points(&mut ends);
    let [from, to] = ends;
    Some(
        json!({ "t": 2, "s": still(&[from.x, from.y]), "e": still(&[to.x, to.y]), "h": { "a": 0, "k": 0 }, "a": { "a": 0, "k": 0 }, "g": stops(gradient.stops()) }),
    )
}

fn stops(stops: &[resvg::usvg::Stop]) -> Value {
    let colour = |stop: &resvg::usvg::Stop| {
        let c = stop.color();
        let [r, g, b] = [c.red, c.green, c.blue].map(|c| short(f64::from(c) / 255.0));
        [short(stop.offset().get().into()), r, g, b]
    };
    let mut all: Vec<f64> = stops.iter().flat_map(colour).collect();
    let clear =
        |s: &resvg::usvg::Stop| [s.offset().get(), s.opacity().get()].map(|n| short(n.into()));
    if stops.iter().any(|stop| stop.opacity().get() < 1.0) {
        all.extend(stops.iter().flat_map(clear));
    }
    json!({ "p": stops.len(), "k": { "a": 0, "k": all } })
}

fn short(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}

fn still(at: &[f32]) -> Value {
    json!({ "a": 0, "k": at.iter().map(|n| short(f64::from(*n))).collect::<Vec<_>>() })
}

/// Each line of an outline, with the handles of its points beside them.
fn outline(path: &Path) -> Vec<Value> {
    #[derive(Default)]
    struct Line {
        points: Vec<[f64; 2]>,
        into: Vec<[f64; 2]>,
        out: Vec<[f64; 2]>,
        closed: bool,
    }
    let pair = |p: Point| [f64::from(p.x), f64::from(p.y)];
    let from = |[x, y]: [f64; 2], [a, b]: [f64; 2]| [short(x - a), short(y - b)];
    let mut lines: Vec<Line> = Vec::new();
    for segment in path.segments() {
        if let PathSegment::MoveTo(to) = segment {
            let points = vec![pair(to)];
            lines.push(Line { points, into: vec![[0.0; 2]], out: vec![[0.0; 2]], closed: false });
            continue;
        }
        let Some(line) = lines.last_mut() else { continue };
        let last = line.points[line.points.len() - 1];
        let (a, b, to) = match segment {
            PathSegment::LineTo(to) => (last, pair(to), pair(to)),
            PathSegment::QuadTo(c, to) => {
                let (c, to) = (pair(c), pair(to));
                let near = |p: [f64; 2]| [0, 1].map(|n| p[n] + (c[n] - p[n]) * 2.0 / 3.0);
                (near(last), near(to), to)
            }
            PathSegment::CubicTo(a, b, to) => (pair(a), pair(b), pair(to)),
            PathSegment::Close | PathSegment::MoveTo(_) => {
                line.closed = true;
                // A line that comes back to its start by itself would have that point twice.
                let end = line.points.len() - 1;
                if end > 0 && line.points[end] == line.points[0] {
                    line.points.pop();
                    line.out.pop();
                    line.into[0] = line.into.pop().unwrap_or_default();
                }
                continue;
            }
        };
        if let Some(out) = line.out.last_mut() {
            *out = from(a, last);
        }
        line.points.push(to);
        line.into.push(from(b, to));
        line.out.push([0.0; 2]);
    }
    let written = lines.into_iter().map(|line| {
        let points: Vec<_> = line.points.iter().map(|point| point.map(short)).collect();
        json!({ "c": line.closed, "v": points, "i": line.into, "o": line.out })
    });
    written.collect()
}

/// A Lottie animation that scenes are added to, one after another.
pub struct Lottie {
    name: String,
    size: (u32, u32),
    fps: u32,
    /// How many frames it has so far.
    frames: u32,
    /// From the back to the front.
    layers: Vec<Value>,
    pictures: Vec<Value>,
    known: HashSet<String>,
    problems: Vec<String>,
}

/// One shape from the first to the last frame in a row that it is on.
struct Row {
    is: Value,
    start: u32,
    now: Vec<Vec<f64>>,
}

impl Lottie {
    pub fn new(name: &str, size: (u32, u32), fps: u32) -> Self {
        let name = name.to_owned();
        Self {
            name,
            size,
            fps,
            frames: 0,
            layers: Vec::new(),
            pictures: Vec::new(),
            known: HashSet::new(),
            problems: Vec::new(),
        }
    }

    /// What of the scenes so far it does not show, each in a few words, such as "a mask or a clip at 1.2 s".
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Play these frames of a scene next. `each` is called for every frame that is read.
    pub fn add(
        &mut self,
        renderer: &Renderer,
        scene: &Scene,
        frames: Range<u32>,
        mut each: impl FnMut() -> Result<(), RenderError>,
    ) -> Result<Notes, RenderError> {
        if (scene.width, scene.height) != self.size {
            return Err(RenderError::Scene("It has another size than the Lottie file.".into()));
        }
        let count = frames.end.saturating_sub(frames.start);
        if count == 0 {
            return Ok(Notes::default());
        }
        let first = frames.start;
        let frames = Frames { fps: self.fps, range: frames, scale: 1.0 };
        // Every shape by when it came, with a row for each time that it shows, and their numbers from the back
        // to the front.
        let mut rows: Vec<Vec<Row>> = Vec::new();
        let mut order: Vec<usize> = Vec::new();
        // The shapes of the frame before that are alike, in the order that they were drawn.
        let mut before: HashMap<String, Vec<usize>> = HashMap::new();
        let mut layers = self.layers.len() + usize::from(scene.background.is_some());
        let mut said = HashSet::new();
        let notes = renderer.outlines(scene, &frames, |number, outlines| {
            let frame = number - first;
            for what in outlines.problems {
                if said.insert(what.clone()) {
                    let at = f64::from(number) / f64::from(self.fps);
                    self.problems.push(format!("{what} at {} s", (at * 10.0).round() / 10.0));
                }
            }
            for (name, data) in outlines.pictures {
                if self.known.insert(name.clone()) {
                    self.pictures.push(json!([name, data]));
                }
            }
            let mut alike: HashMap<String, Vec<Vec<f64>>> = HashMap::new();
            let mut shapes = Vec::new();
            for Shape { is, now } in outlines.shapes {
                let text = is.to_string();
                let copies = alike.entry(text.clone()).or_default();
                copies.push(now);
                shapes.push((is, text, copies.len() - 1));
            }
            let mut same: HashMap<String, Vec<Option<usize>>> = HashMap::new();
            for (text, copies) in &alike {
                let was = before.get(text).map_or(&[][..], Vec::as_slice);
                let last = |row: usize| rows[row].last().and_then(|row| row.now.last());
                same.insert(text.clone(), pairs(was, copies, last));
            }
            before.clear();
            // A new shape comes right after the one that is drawn before it. So does one that is now drawn
            // in front of others than before.
            let mut place = 0;
            for (is, text, copy) in shapes {
                let found = same[&text][copy].and_then(|row| {
                    let on = order[place..].iter().position(|other| *other == row)?;
                    place += on + 1;
                    Some(row)
                });
                let row = found.unwrap_or_else(|| {
                    rows.push(Vec::new());
                    order.insert(place, rows.len() - 1);
                    place += 1;
                    rows.len() - 1
                });
                let now = std::mem::take(&mut alike.get_mut(&text).expect("it was put there")[copy]);
                before.entry(text).or_default().push(row);
                if now.is_empty() {
                    continue;
                }
                match rows[row].last_mut() {
                    Some(last) if last.start + last.now.len() as u32 == frame => last.now.push(now),
                    _ => {
                        layers += 1;
                        rows[row].push(Row { is, start: frame, now: vec![now] });
                    }
                }
            }
            if layers > MOST {
                return Err(RenderError::Scene(
                    "It draws other shapes in nearly every frame, which are too many for a Lottie file. \
                     Move and stretch shapes with the timeline instead."
                        .into(),
                ));
            }
            each()
        })?;
        let mut parts: Vec<Option<Vec<Row>>> = rows.into_iter().map(Some).collect();
        if let Some(background) = &scene.background {
            let colour = colour(background)?;
            let [w, h] = [self.size.0, self.size.1].map(f64::from);
            let none = [[0.0; 2]; 4];
            let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
            let mut now = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            now.extend([colour.red(), colour.green(), colour.blue(), 1.0].map(f64::from));
            now.resize(DASHES + 1, 0.0);
            let outline = json!([{ "c": true, "v": corners, "i": none, "o": none }]);
            let is = json!({ "outline": outline, "fill": ["plain", 1] });
            let row = Row { is, start: 0, now: vec![now; count as usize] };
            self.layers.push(layer(row, self.frames));
        }
        for row in order {
            for row in parts[row].take().into_iter().flatten() {
                self.layers.push(layer(row, self.frames));
            }
        }
        self.frames += count;
        Ok(notes)
    }

    /// The file.
    pub fn finish(self) -> Value {
        let picture = |picture: &Value| {
            let layer = self.layers.iter().find(|layer| layer["refId"] == picture[0])?;
            let (w, h) = (&layer["w"], &layer["h"]);
            Some(json!({ "id": picture[0], "p": picture[1], "e": 1, "u": "", "w": w, "h": h }))
        };
        let pictures: Vec<_> = self.pictures.iter().filter_map(picture).collect();
        // In the file the front comes first.
        let mut layers = self.layers;
        layers.reverse();
        for (n, layer) in layers.iter_mut().enumerate() {
            layer["ind"] = json!(n + 1);
        }
        json!({
            "v": "5.7.0",
            "nm": self.name,
            "fr": self.fps,
            "ip": 0,
            "op": self.frames,
            "w": self.size.0,
            "h": self.size.1,
            "ddd": 0,
            "assets": pictures,
            "layers": layers,
        })
    }
}

/// Which of the shapes `was` each of the shapes `now` is, that all have the same outline and paint. `last` has
/// how one was when it last showed.
fn pairs<'a>(
    was: &[usize],
    now: &[Vec<f64>],
    last: impl Fn(usize) -> Option<&'a Vec<f64>>,
) -> Vec<Option<usize>> {
    if was.len() == now.len() {
        return was.iter().copied().map(Some).collect();
    }
    // Some came or went, so the nearest are the same.
    let far = |a: &[f64], b: &[f64]| -> f64 {
        let part = |n: usize| (a[n] - b[n]).abs() * if n < 3 { 1.0 } else { 100.0 };
        (0..a.len().min(b.len())).map(part).sum()
    };
    let mut all = Vec::new();
    for (n, now) in now.iter().enumerate().filter(|(_, now)| !now.is_empty()) {
        for row in was {
            all.push((last(*row).map_or(f64::MAX, |last| far(last, now)), n, *row));
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![None; now.len()];
    let mut taken = HashSet::new();
    for (_, n, row) in all {
        if out[n].is_none() && taken.insert(row) {
            out[n] = Some(row);
        }
    }
    out
}

fn layer(row: Row, scene: u32) -> Value {
    let Row { is, start, mut now } = row;
    // A turn goes the short way from frame to frame, and a shape that is flipped does not turn.
    for n in 1..now.len() {
        let last = now[n - 1][2];
        let short_way = |turn: f64| turn + ((last - turn) / 360.0).round() * 360.0;
        now[n][2] = short_way(now[n][2]);
        if (now[n][2] - last).abs() > 90.0 {
            now[n][2] = short_way(now[n][2] + 180.0);
            now[n][3] = -now[n][3];
            now[n][4] = -now[n][4];
        }
    }
    // Lines and dashes are in the shape's own measure, which can be a large one.
    let size = now.iter().flat_map(|now| [now[3].abs(), now[4].abs()]).fold(0.01, f64::max);
    let own = |(range, near): (Range<usize>, f64)| (range, near / size);
    let start = scene + start;
    let value =
        |(range, near): (Range<usize>, f64), times: f64| property(&now, range, near, times, start);
    let transform = json!({
        "a": { "a": 0, "k": [0, 0] },
        "p": value(PLACE, 1.0),
        "s": value(SIZE, 100.0),
        "r": value(TURN, 1.0),
        "o": value(OPACITY, 100.0),
    });
    let mut out = json!({
        "ks": transform, "ip": start, "op": start + now.len() as u32, "st": 0, "sr": 1, "bm": 0,
    });
    if is.get("picture").is_some() {
        out["ty"] = json!(2);
        out["refId"] = is["picture"].clone();
        out["w"] = is["w"].clone();
        out["h"] = is["h"].clone();
        if is.get("cut").is_some() {
            let path = |at: &Value| {
                let at = at.as_array().map_or(&[][..], Vec::as_slice);
                let corners: Vec<_> = at.chunks(2).collect();
                let none = [[0; 2]; 4];
                json!({ "c": true, "v": corners, "i": none, "o": none })
            };
            let mut cut: Value = value(own((DASHES..DASHES + 8, PLACE.1)), 1.0);
            if cut["a"] == 1 {
                for key in cut["k"].as_array_mut().into_iter().flatten() {
                    key["s"] = json!([path(&key["s"])]);
                }
            } else {
                cut["k"] = path(&cut["k"]);
            }
            out["hasMask"] = json!(true);
            out["masksProperties"] = json!([{
                "nm": "cut", "inv": false, "mode": "a", "pt": cut,
                "o": { "a": 0, "k": 100 }, "x": { "a": 0, "k": 0 },
            }]);
        }
        return out;
    }
    let mut items: Vec<Value> = is["outline"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| json!({ "ty": "sh", "ks": { "a": 0, "k": line } }))
        .collect();
    let paint = |kind: &Value, plain: &str, gradient: &str, colour, opacity| {
        let mut item = match kind.as_object() {
            Some(kind) => {
                let mut item = Value::Object(kind.clone());
                item["ty"] = json!(gradient);
                item
            }
            None => json!({ "ty": plain, "c": value(colour, 1.0) }),
        };
        item["o"] = value(opacity, 100.0);
        item
    };
    let mut paints = Vec::new();
    if let Some(line) = is.get("line") {
        let mut item = paint(&line[0], "st", "gs", LINE, LINE_OPACITY);
        item["w"] = value(own(WIDTH), 1.0);
        item["lc"] = line[1].clone();
        item["lj"] = line[2].clone();
        item["ml"] = line[3].clone();
        let dashes = line[4].as_u64().unwrap_or_default() as usize;
        if dashes > 0 {
            let dash = |n: usize| value(own((DASHES + 1 + n..DASHES + 2 + n, DASH)), 1.0);
            let mut all: Vec<_> = (0..dashes)
                // A player that runs expressions needs a name for each that no other has.
                .map(|n| json!({ "n": if n % 2 == 0 { "d" } else { "g" }, "nm": format!("dash {n}"), "v": dash(n) }))
                .collect();
            all.push(
                json!({ "n": "o", "nm": "offset", "v": value(own((DASHES..DASHES + 1, DASH)), 1.0) }),
            );
            item["d"] = json!(all);
        }
        paints.push(item);
    }
    if let Some(fill) = is.get("fill") {
        let mut item = paint(&fill[0], "fl", "gf", FILL, FILL_OPACITY);
        item["r"] = fill[1].clone();
        paints.push(item);
    }
    // What is first in the list is in front.
    if is["line_first"] == true {
        paints.reverse();
    }
    items.extend(paints);
    items.push(json!({
        "ty": "tr", "p": { "a": 0, "k": [0, 0] }, "a": { "a": 0, "k": [0, 0] },
        "s": { "a": 0, "k": [100, 100] }, "r": { "a": 0, "k": 0 }, "o": { "a": 0, "k": 100 },
    }));
    out["ty"] = json!(4);
    out["shapes"] = json!([{ "ty": "gr", "it": items }]);
    out
}

/// One property, with as few keyframes as keep it within `near` on every frame.
fn property(now: &[Vec<f64>], range: Range<usize>, near: f64, times: f64, start: u32) -> Value {
    let at = |n: usize| &now[n][range.clone()];
    let written = |n: usize| at(n).iter().map(|value| short(value * times)).collect::<Vec<_>>();
    let one = |values: Vec<f64>| match values[..] {
        [value] => json!(value),
        _ => json!(values),
    };
    let same =
        |a: &[f64], b: &[f64], near: f64| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= near);
    if (1..now.len()).all(|n| same(at(n), at(0), near / 10.0)) {
        return json!({ "a": 0, "k": one(written(0)) });
    }
    let straight = |from: usize, to: usize| {
        (from + 1..to).all(|n| {
            let part = (n - from) as f64 / (to - from) as f64;
            let line = at(from).iter().zip(at(to)).map(|(a, b)| a + (b - a) * part);
            same(at(n), &line.collect::<Vec<_>>(), near)
        })
    };
    let mut keys = vec![0];
    let mut from = 0;
    while from + 1 < now.len() {
        let mut to = from + 1;
        // Far enough for a long film, and never slow.
        while to + 1 < now.len() && to - from < 600 && straight(from, to + 1) {
            to += 1;
        }
        keys.push(to);
        from = to;
    }
    let step = |n: usize| -> f64 {
        let Some(next) = now.get(n + 1) else { return 0.0 };
        at(n).iter().zip(&next[range.clone()]).map(|(a, b)| (a - b).abs()).sum()
    };
    // Much further than in the frames beside it, so it was put there and did not move there.
    let jumps = |n: usize| {
        let beside = step(n + 1).max(n.checked_sub(1).map_or(0.0, step));
        step(n) > near && step(n) > beside * 8.0
    };
    let key = |n: &usize| {
        let mut key = json!({ "t": start + *n as u32, "s": written(*n) });
        if jumps(*n) {
            key["h"] = json!(1);
        } else if *n + 1 < now.len() {
            // Evenly on to the next.
            key["o"] = json!({ "x": [0], "y": [0] });
            key["i"] = json!({ "x": [1], "y": [1] });
        }
        key
    };
    json!({ "a": 1, "k": keys.iter().map(key).collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use super::upright;

    #[test]
    fn a_photo_loses_how_it_was_held_and_nothing_else() {
        let part = |kind: u8, what: &[u8]| [&[0xff, kind, 0, what.len() as u8 + 2], what].concat();
        let start = [0xff, 0xd8];
        let (jfif, exif) = (part(0xe0, b"JFIF"), part(0xe1, b"Exif\0\0turned"));
        let rest = [part(0xdb, b"table"), part(0xda, b""), b"pixels".to_vec()].concat();
        let photo = [&start[..], &jfif, &exif, &rest].concat();
        let plain = [&start[..], &jfif, &rest].concat();
        assert_eq!(*upright(&photo), plain);
        assert_eq!(*upright(&plain), plain);
        assert_eq!(*upright(&photo[..12]), photo[..12]);
        let broken = [0xff, 0xd8, 0xff, 0xe1, 0, 0, 1];
        assert_eq!(*upright(&broken), broken);
    }
}
