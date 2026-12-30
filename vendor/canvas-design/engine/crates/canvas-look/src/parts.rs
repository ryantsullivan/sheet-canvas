//! What a drawn artboard is made of, for a file that keeps text as text: a slide, or a page to search.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use takumi::prelude::{Color, MeasuredNode};
use takumi_core::{
    context::RenderContext,
    geometry::{Rect, Size},
    layout::{
        border::BorderProperties,
        tree::{NodeOrigin, RenderNode},
    },
    paint_chunk::{ChunkPart, PaintChunk},
    scene::Scene,
    style::{
        BackgroundClip, BackgroundImage, BasicShape, BlendMode, BorderStyle, BoxDecorationBreak,
        ColorInterpolationMethod, ComputedStyle, Direction, Length, LinearGradient, TextAlign,
        TextDecorationLines, ToCss, Visibility,
    },
};

/// Left, top, width and height, in CSS pixels from the corner of the artboard.
pub type Area = [f32; 4];
/// Red, green, blue and alpha.
pub type Rgba = [u8; 4];

/// Something that shows on an artboard. Parts come in the order they are painted, so a later one lies
/// over an earlier one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// The `data-dc-id` of the element, or of the nearest one around it that has one.
    pub element: Option<String>,
    pub area: Area,
    /// What of `area` shows: less than all when a box around it, or the artboard, cuts some off.
    pub shown: Area,
    /// It is turned or skewed, and `area` is the box around that.
    pub turned: bool,
    /// Its opacity together with that of what is around it. The colours have it in them already.
    pub opacity: f32,
    pub is: Is,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    /// The background, border and shadow of an element.
    Box(Look),
    /// An image, an `<svg>` or another thing with a picture of its own.
    Picture,
    /// The lines of one block of text.
    Text { align: Align, runs: Vec<Run> },
}

/// How a box looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub fill: Rgba,
    /// Its width and colour, when it is one solid line on all sides.
    pub border: Option<(f32, Rgba)>,
    /// The width and colour of each side from the top on, clockwise, when they are solid lines that
    /// are not the same on all sides.
    pub sides: Option<[Option<(f32, Rgba)>; 4]>,
    /// A straight gradient that lies over the fill.
    pub gradient: Option<Gradient>,
    /// The radius of the corners. The largest, when they differ.
    pub radius: f32,
    /// Its outer shadow. The softest, when there are more.
    pub shadow: Option<Shadow>,
    /// There is more to it than that, such as a background image or a dashed border.
    pub more: bool,
    /// How far its shadows and outline go past its sides, at most.
    pub reach: f32,
}

/// Colours that go over into each other, as `linear-gradient` in CSS: from corner to corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gradient {
    /// Where it goes, right and down, one long.
    pub to: [f32; 2],
    /// How far along each colour is, from 0 to 1.
    pub stops: Vec<(f32, Rgba)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    pub right: f32,
    pub down: f32,
    pub blur: f32,
    pub spread: f32,
    pub colour: Rgba,
}

/// Letters in one style, on one line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub text: String,
    pub area: Area,
    pub row: Row,
    /// `font-family` as the design has it.
    pub family: String,
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub colour: Rgba,
    /// `letter-spacing`.
    pub spacing: f32,
}

/// A line of a block of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// Which line it is, from 0. One with nothing on it is not counted.
    pub line: usize,
    /// How many times the design breaks the line just before it: more than once when empty lines come
    /// before it, and never when it only starts here because the line before was full.
    pub breaks: usize,
}

impl Run {
    /// Whether `next` comes right after it, on the same line and in the same style.
    fn goes_on(&self, next: &Run) -> bool {
        let [x, y, w, h] = self.area;
        let alike = Run { text: self.text.clone(), area: self.area, ..next.clone() };
        let near = (next.area[0] - x - w).abs() < 1.0 + self.spacing.abs();
        near && (next.area[1] - y).abs() < 0.5 && (next.area[3] - h).abs() < 0.5 && alike == *self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

/// When a box is painted, and when what is in it is, as places in the order of all of them.
pub(crate) type Turns = [usize; 2];

/// When each box is painted, by its path from the root.
pub(crate) fn turns(scene: &Scene) -> HashMap<Vec<usize>, Turns> {
    let mut found = HashMap::new();
    for (at, chunk) in PaintChunk::in_paint_order(&scene.contexts).into_iter().enumerate() {
        // An element in a line is counted with its block.
        if chunk.node.inline_layer.is_some() {
            continue;
        }
        let turns: &mut Turns = found.entry(chunk.node.path.clone()).or_insert([at; 2]);
        if chunk.part == ChunkPart::Content {
            turns[1] = at;
        }
    }
    found
}

/// What the boxes around an element do to it.
#[derive(Clone)]
pub(crate) struct Around {
    /// Left, top, right and bottom of what is not cut off.
    clip: [f32; 4],
    opacity: f32,
    element: Option<String>,
    underline: bool,
    strike: bool,
    turns: Turns,
}

pub(crate) struct Parts {
    all: Vec<(usize, Part)>,
    /// Where each element shows, by number.
    places: HashMap<u32, Vec<Area>>,
    /// The `data-dc-id` of the elements that have one, by number.
    names: HashMap<u32, String>,
    scale: f32,
    turns: HashMap<Vec<usize>, Turns>,
}

impl Around {
    /// An artboard of this size with nothing around it.
    pub fn page(width: f32, height: f32) -> Self {
        let clip = [0.0, 0.0, width, height];
        Self { clip, opacity: 1.0, element: None, underline: false, strike: false, turns: [0; 2] }
    }

    fn colour(&self, Color([r, g, b, a]): Color) -> Rgba {
        [r, g, b, (f32::from(a) * self.opacity).round() as u8]
    }

    /// What of it shows, if any of it does.
    fn shown(&self, area @ [x, y, w, h]: Area) -> Option<Area> {
        let [left, top, right, bottom] = self.clip;
        let open = right > left && bottom > top;
        let shows = open && x < right && y < bottom && x + w > left && y + h > top;
        // Half a pixel is rounding.
        if x > left - 0.5 && y > top - 0.5 && x + w < right + 0.5 && y + h < bottom + 0.5 {
            return shows.then_some(area);
        }
        let (left, top) = (left.max(x), top.max(y));
        shows.then(|| [left, top, right.min(x + w) - left, bottom.min(y + h) - top])
    }

    fn lined(mut self, style: &ComputedStyle) -> Self {
        if let Some(lines) = style.visual_data.text_decoration_line {
            self.underline |= lines.contains(TextDecorationLines::UNDERLINE);
            self.strike |= lines.contains(TextDecorationLines::LINE_THROUGH);
        }
        self
    }
}

/// Whether it has letters that are read from right to left.
fn is_rtl(text: &str) -> bool {
    let ranges = ['\u{590}'..='\u{8ff}', '\u{fb1d}'..='\u{fdff}', '\u{fe70}'..='\u{fefc}'];
    text.chars().any(|c| ranges.iter().any(|range| range.contains(&c)))
}

/// The runs in the order of the words that are `said`, or `None` when these are other words.
fn as_said(runs: &[Run], said: &str) -> Option<Vec<Run>> {
    let mut rest = said.trim_start();
    let mut read: Vec<Run> = Vec::with_capacity(runs.len());
    for on in runs.chunk_by(|a, b| a.row.line == b.row.line) {
        let blank = |run: &&Run| run.text.trim().is_empty();
        let (mut spaces, mut words): (Vec<&Run>, Vec<&Run>) = on.iter().partition(blank);
        while !words.is_empty() {
            let far = |run: &Run| read.last().map_or(0.0, |last| between(last, run));
            let next =
                words.iter().enumerate().filter(|(_, run)| rest.starts_with(run.text.trim()));
            // The longest one that comes next, and of the same words the closest.
            let (at, _) = next.min_by(|(_, a), (_, b)| {
                let long = |run: &Run| run.text.trim().len();
                long(b).cmp(&long(a)).then(far(a).total_cmp(&far(b)))
            })?;
            let word = words.remove(at);
            let after = &rest[word.text.trim().len()..];
            rest = after.trim_start();
            read.push(word.clone());
            // The space after it is beside it, on the side to which it is read, or at the end of
            // the words that are read the other way.
            if rest.len() < after.len() && !word.text.ends_with(char::is_whitespace) {
                let start = |run: &Run| if is_rtl(&word.text) { run.area[0] } else { -run.area[0] };
                let beside = spaces.iter().enumerate().min_by(|(_, a), (_, b)| {
                    let away = |run: &Run| between(word, run) >= 1.0;
                    away(a).cmp(&away(b)).then(start(a).total_cmp(&start(b)))
                });
                let beside = beside.map(|(at, _)| at);
                read.extend(beside.map(|at| spaces.remove(at).clone()));
            }
        }
        read.extend(spaces.into_iter().cloned());
    }
    Some(read)
}

/// How far two runs of a line are apart.
fn between(a: &Run, b: &Run) -> f32 {
    let ends = |run: &Run| run.area[0] + run.area[2];
    (a.area[0] - ends(b)).max(b.area[0] - ends(a)).max(0.0)
}

/// Whether its sides are not upright and level.
fn turned(measured: &MeasuredNode) -> bool {
    measured.transform[1].abs() > 1e-4 || measured.transform[2].abs() > 1e-4
}

/// How many times larger a transform makes it.
pub(crate) fn grown(measured: &MeasuredNode) -> f32 {
    let [a, b, c, d, ..] = measured.transform;
    (a * d - b * c).abs().sqrt()
}

/// Whether its colours go over into each other without a turn around the colour wheel.
fn straight(gradient: &LinearGradient) -> bool {
    let usual = LinearGradient::builder().stops([]).build().interpolation;
    [usual, ColorInterpolationMethod::default()].contains(&gradient.interpolation)
}

impl Look {
    fn shows(&self) -> bool {
        self.fill[3] > 0
            || self.border.is_some()
            || self.sides.is_some()
            || self.gradient.is_some()
            || self.shadow.is_some()
            || self.more
    }
}

impl Parts {
    pub fn new(names: HashMap<u32, String>, turns: HashMap<Vec<usize>, Turns>, scale: f32) -> Self {
        Self { all: Vec::new(), places: HashMap::new(), names, scale, turns }
    }

    /// All of them, in the order they are painted, and where each element shows.
    pub fn finish(mut self) -> (Vec<Part>, HashMap<u32, Vec<Area>>) {
        self.all.sort_by_key(|(turn, _)| *turn);
        (self.all.into_iter().map(|(_, part)| part).collect(), self.places)
    }

    /// Note that an element is here, as far as it shows.
    pub fn place(&mut self, number: u32, [x, y, w, h]: Area, around: &Around) {
        let [left, top, right, bottom] = around.clip;
        let (left, top) = (left.max(x), top.max(y));
        let (width, height) = (right.min(x + w) - left, bottom.min(y + h) - top);
        if around.opacity > 0.0 && width > 0.0 && height > 0.0 {
            self.places.entry(number).or_default().push([left, top, width, height]);
        }
    }

    fn add(&mut self, around: &Around, turn: usize, area: Area, turned: bool, is: Is) {
        if let Some(shown) = around.shown(area).filter(|_| around.opacity > 0.0) {
            let (element, opacity) = (around.element.clone(), around.opacity);
            self.all.push((turn, Part { element, area, shown, turned, opacity, is }));
        }
    }

    /// Take in what an element inside a line of text looks like. `lines` has the space of its text on
    /// each line, and `place` says where a space of the block is on the artboard.
    pub fn inline(
        &mut self,
        (number, node): (u32, &RenderNode),
        measured: &MeasuredNode,
        lines: &[Area],
        place: impl Fn(Area) -> Area,
        around: &Around,
    ) {
        let style = &node.context.style;
        let own = |length: Length| length.to_px(&node.context.sizing, 0.0);
        let set = &style.box_data;
        let [left, right] = [set.padding_left, set.padding_right].map(own);
        let [top, bottom] = [set.padding_top, set.padding_bottom].map(own);
        let rtl = style.inherited_data.direction == Direction::Rtl;
        if style.inherited_data.visibility != Visibility::Visible {
            return;
        }
        let each = set.box_decoration_break == BoxDecorationBreak::Clone;
        for (at, [x, y, w, h]) in lines.iter().enumerate() {
            // It starts on the first line and ends on the last.
            let (starts, ends) = (at == 0, at + 1 == lines.len());
            let (on_left, on_right) = if rtl { (ends, starts) } else { (starts, ends) };
            let left = if on_left || each { left } else { 0.0 };
            let right = if on_right || each { right } else { 0.0 };
            let (width, height) = (w + left + right, h + top + bottom);
            let grown = grown(measured);
            let mut look =
                self.look(&node.context, (width, height), Default::default(), grown, around);
            // The layout does not say how wide the border of such an element is.
            look.more |= set.border_top_style != BorderStyle::None
                || set.border_bottom_style != BorderStyle::None
                || set.border_left_style != BorderStyle::None
                || set.border_right_style != BorderStyle::None;
            let area = place([x - left, y - top, width, height]);
            self.place(number, area, around);
            if look.shows() {
                self.add(around, around.turns[1], area, turned(measured), Is::Box(look));
            }
        }
    }

    /// What an element inside a line of text does to what is in it.
    pub fn within(&self, node: &RenderNode, number: Option<u32>, around: &Around) -> Around {
        let mut inside = around.clone();
        // A text without an element has the style of what it is in, which is counted already.
        if let Some(number) = number {
            inside = inside.lined(&node.context.style);
            inside.opacity *= node.context.style.svg_data.opacity.0.clamp(0.0, 1.0);
            inside.element = self.names.get(&number).cloned().or(inside.element);
        }
        inside
    }

    /// Take in what an element looks like itself. Gives what it does to what is in it.
    pub fn element(
        &mut self,
        (node, path): (&RenderNode, &[usize]),
        number: Option<u32>,
        measured: &MeasuredNode,
        area: Area,
        widths: Rect<f32>,
        around: &Around,
    ) -> Around {
        let style = &node.context.style;
        let mut inside = around.clone().lined(style);
        let grown = grown(measured);
        inside.turns = self.turns.get(path).copied().unwrap_or(around.turns);
        if let Some(name) = number.and_then(|number| self.names.get(&number)) {
            inside.element = Some(name.clone());
        }
        inside.opacity *= style.svg_data.opacity.0.clamp(0.0, 1.0);
        // The way to keep words for a screen reader only is to cut all of them off.
        if let Some(BasicShape::Inset(shape)) = &style.misc1_data.clip_path {
            let [x, y, w, h] = area;
            let [top, right, bottom, left] = shape.inset.0;
            let sizing = &node.context.sizing;
            let own = |side: Length, whole: f32| side.to_px(sizing, whole) * grown / self.scale;
            let (wide, high) = (measured.width, measured.height);
            inside.clip = [
                inside.clip[0].max(x + own(left, wide)),
                inside.clip[1].max(y + own(top, high)),
                inside.clip[2].min(x + w - own(right, wide)),
                inside.clip[3].min(y + h - own(bottom, high)),
            ];
        }
        if style.inherited_data.visibility == Visibility::Visible && area[2] > 0.0 && area[3] > 0.0
        {
            if let Some(number) = number {
                self.place(number, area, &inside);
            }
            let turned = turned(measured);
            let size = (measured.width, measured.height);
            let look = self.look(&node.context, size, widths, grown, &inside);
            // A box that only the layout has takes the style of what it is in, and is not painted.
            if look.shows() && node.origin != NodeOrigin::Anonymous {
                self.add(&inside, inside.turns[0], area, turned, Is::Box(look));
            }
            let tag = node.node.as_ref().and_then(|source| source.tag_name());
            if matches!(tag, Some("img" | "svg")) {
                self.add(&inside, inside.turns[1], area, turned, Is::Picture);
            }
        }
        if style.clips_overflow() {
            let [x, y, w, h] = area;
            let [left, top, right, bottom] = inside.clip;
            inside.clip = [left.max(x), top.max(y), right.min(x + w), bottom.min(y + h)];
        }
        inside
    }

    fn look(
        &self,
        context: &RenderContext,
        (width, height): (f32, f32),
        widths: Rect<f32>,
        grown: f32,
        around: &Around,
    ) -> Look {
        let style = &context.style;
        let border = BorderProperties::from_context(context, Size { width, height }, widths);
        let even = border.is_uniform_all_sides_style(BorderStyle::Solid);
        let line = border.has_uniform_visible_color().filter(|_| even);
        let radii = border.radius.0.map(|corner| corner.x.max(corner.y));
        let radius = radii.into_iter().fold(0.0, f32::max);

        let fill = style.background_data.background_color.resolve(context.current_color);
        let own = |length: f32| length * grown / self.scale;
        let px = |length: Length| own(length.to_px(&context.sizing, width));
        let shadows = style.misc1_data.box_shadow.iter().flat_map(|all| all.iter());
        let (inner, outer): (Vec<_>, Vec<_>) = shadows
            .map(|it| (it, it.color.resolve(context.current_color)))
            .filter(|(_, colour)| colour.0[3] > 0)
            .partition(|(it, _)| it.inset);
        let outer = outer.into_iter().map(|(it, colour)| Shadow {
            right: px(it.offset_x),
            down: px(it.offset_y),
            blur: px(it.blur_radius),
            spread: px(it.spread_radius),
            colour: around.colour(colour),
        });
        let outer: Vec<_> = outer.collect();
        let misc = &style.misc1_data;
        let outlined = style.misc_data.outline_style != BorderStyle::None;
        let outline =
            px(style.misc3_data.outline_width.into()) + px(style.misc3_data.outline_offset);
        let reach = outer
            .iter()
            .map(|it| it.blur + it.spread + it.right.abs().max(it.down.abs()))
            .chain(outlined.then_some(outline))
            .fold(0.0, f32::max);
        let sides = || border.painted_sides();
        let solid = line.is_none()
            && sides().next().is_some()
            && sides().all(|side| side.style == BorderStyle::Solid);
        let back = &style.background_data;
        let images = back.background_image.iter().flat_map(|all| all.iter());
        let images: Vec<_> = images.filter(|image| image.paints()).collect();
        let clip = back.background_clip;
        let clipped = matches!(clip, BackgroundClip::Text | BackgroundClip::BorderArea);
        let whole = !clipped && back.background_size.iter().all(|size| *size == Default::default());
        let gradient = match images[..] {
            [BackgroundImage::Linear(it)] if whole && !it.repeating && straight(it) => {
                let found =
                    it.resolve_geometry(width, height, &context.sizing, context.current_color);
                let along = |at: f32| (at / found.axis_length.max(1e-6)).clamp(0.0, 1.0);
                let stops = found.stops().iter();
                let stops = stops.map(|stop| (along(stop.position), around.colour(stop.color)));
                Some(Gradient { to: [found.dir_x, found.dir_y], stops: stops.collect() })
            }
            _ => None,
        };
        Look {
            fill: around.colour(fill),
            border: line
                .filter(|colour| colour.0[3] > 0)
                .map(|colour| (own(border.width.top), around.colour(colour))),
            sides: solid.then(|| {
                let mut four = [None; 4];
                for side in sides() {
                    let colour = around.colour(side.color);
                    four[side.side as usize] = Some((own(side.width), colour));
                }
                four
            }),
            radius: own(radius.min(width.min(height) / 2.0)),
            shadow: outer
                .into_iter()
                .max_by(|a, b| (a.blur + a.spread).total_cmp(&(b.blur + b.spread))),
            more: (!images.is_empty() && gradient.is_none())
                || clipped
                || (line.is_none() && !solid && sides().next().is_some())
                || radii.iter().any(|corner| (corner - radius).abs() > 0.5)
                || !inner.is_empty()
                || outlined
                || !misc.filter.is_empty()
                || !misc.backdrop_filter.is_empty()
                || misc.clip_path.is_some()
                || style.misc2_data.mask_image.is_some()
                || style.misc_data.mix_blend_mode != BlendMode::Normal,
            gradient,
            reach,
        }
    }

    /// Take in the lines of one block, which holds the words that are `said`.
    pub fn text(
        &mut self,
        (block, said): (&RenderNode, &str),
        measured: &MeasuredNode,
        area: Area,
        mut runs: Vec<Run>,
        around: &Around,
    ) {
        if runs.iter().all(|run| run.text.trim().is_empty()) {
            return;
        }
        let rtl = block.context.style.inherited_data.direction == Direction::Rtl;
        let align = match block.context.style.inherited_data.text_align {
            TextAlign::Center => Align::Center,
            TextAlign::Justify => Align::Justify,
            TextAlign::Right => Align::Right,
            TextAlign::Left => Align::Left,
            TextAlign::End if !rtl => Align::Right,
            TextAlign::End => Align::Left,
            _ if rtl => Align::Right,
            _ => Align::Left,
        };
        let turned = turned(measured);
        // The layout has them from left to right, and some are read the other way.
        let mixed = rtl || runs.iter().any(|run| is_rtl(&run.text));
        if mixed && let Some(read) = as_said(&runs, said) {
            runs = read;
        } else if rtl {
            runs.sort_by(|a, b| a.row.line.cmp(&b.row.line).then(b.area[0].total_cmp(&a.area[0])));
            let mut at = 0;
            while at < runs.len() {
                // But words of another script in between are read from left to right.
                let here = |run: &&Run| run.row.line == runs[at].row.line && !is_rtl(&run.text);
                let few = runs[at..].iter().take_while(here).collect::<Vec<_>>();
                let worded = |run: &&Run| run.text.contains(char::is_alphanumeric);
                let first = few.iter().position(worded).unwrap_or_default();
                let end = few.iter().rposition(worded).map_or(first, |last| last + 1);
                let next = at + few.len().max(1);
                runs[at + first..at + end].reverse();
                at = next;
            }
        }
        // The layout has a run for each word.
        let mut joined: Vec<Run> = Vec::new();
        for run in runs {
            match joined.last_mut().filter(|last| last.goes_on(&run)) {
                Some(last) => {
                    last.text.push_str(&run.text);
                    last.area[2] = run.area[0] + run.area[2] - last.area[0];
                }
                None => joined.push(run),
            }
        }
        self.add(around, around.turns[1], area, turned, Is::Text { align, runs: joined });
    }

    /// One run in the style of the element whose letters it holds, if that shows.
    pub fn run(
        &self,
        (text, row): (&str, Row),
        area: Area,
        (context, grown): (&RenderContext, f32),
        around: &Around,
    ) -> Option<Run> {
        let style = &context.style;
        let set = &style.inherited_data;
        // Another way to keep words for a screen reader is to leave a speck of a pixel of them.
        let [left, top, right, bottom] = around.clip;
        let speck = right - left < 1.5 || bottom - top < 1.5;
        let shows = set.visibility == Visibility::Visible && !speck && around.shown(area).is_some();
        // Letters can be painted in another colour than the text has, or in none.
        let fill = style.misc_inherited1_data.webkit_text_fill_color;
        let colour = fill.map(|fill| fill.resolve(context.current_color));
        shows.then(|| Run {
            text: text.to_owned(),
            area,
            row,
            family: set.font_family.to_css_string(),
            size: context.sizing.font_size * grown / self.scale,
            weight: set.font_weight.value(),
            italic: set.font_style != Default::default(),
            underline: around.underline,
            strike: around.strike,
            colour: around.colour(colour.unwrap_or(context.current_color)),
            spacing: set.letter_spacing.to_px(&context.sizing, 0.0) * grown / self.scale,
        })
    }
}
