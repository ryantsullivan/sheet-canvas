//! Which box belongs to which element.
//!
//! The page writes a number on every element (`write` in `js/page.js`) in an attribute the painter
//! lets others read. Takumi measures boxes, so an element inside a line of text, which has none, gets
//! the space its text takes.

use std::{borrow::Cow, collections::HashMap};

use takumi::prelude::{Color, MeasuredNode, NodeKind};
use takumi_core::{
    geometry::NodeId,
    layout::tree::{LayoutResults, NodeOrigin, RenderNode},
    style::{TextTransformCase, WhiteSpaceCollapse},
};

use crate::{
    LookError, broken,
    parts::{Area, Around, Part, Parts, Row, grown},
};

/// Left, top, width and height as drawn, then three sizes before any transform: the whole box, the box
/// inside its border, and the content.
pub(crate) type Place = [f32; 10];

pub(crate) struct Boxes {
    /// The number of each element that is laid out, and its place, in CSS pixels.
    pub elements: Vec<(u32, Place)>,
    /// The lowest edge of what can be seen.
    pub bottom: f32,
    /// What it is made of, if that was asked for.
    pub parts: Vec<Part>,
    /// Where each element shows, by number, with the parts.
    pub seen: HashMap<u32, Vec<Area>>,
}

struct Walk<'a> {
    layout: &'a LayoutResults,
    scale: f32,
    places: HashMap<u32, Place>,
    bottom: f32,
    parts: Option<Parts>,
}

pub(crate) fn of(
    root: &RenderNode,
    layout: &LayoutResults,
    tree: &MeasuredNode,
    scale: f32,
    (width, height): (f32, f32),
    parts: Option<Parts>,
) -> Result<Boxes, LookError> {
    let mut walk = Walk { layout, scale, places: HashMap::new(), bottom: 0.0, parts };
    let around = Around::page(width, height);
    walk.enter((root, Vec::new()), NodeId::ROOT, tree, f32::INFINITY, &around)?;
    let (parts, seen) = walk.parts.map(Parts::finish).unwrap_or_default();
    Ok(Boxes { elements: walk.places.into_iter().collect(), bottom: walk.bottom, parts, seen })
}

/// The number the page gave the element this box was made for.
pub(crate) fn number(node: &RenderNode) -> Option<u32> {
    if !matches!(node.origin, NodeOrigin::Authored { .. }) {
        return None;
    }
    let source = node.node.as_ref()?;
    let text = if source.tag_name() == Some("img") { source.scope() } else { source.alt() };
    text?.parse().ok()
}

pub(crate) fn find<'a>(root: &'a RenderNode, id: &str) -> Option<&'a RenderNode> {
    let id = id.parse().ok()?;
    let mut left = vec![root];
    while let Some(node) = left.pop() {
        if number(node) == Some(id) {
            return Some(node);
        }
        left.extend(node.children.iter().flatten());
    }
    None
}

/// The elements whose text has another colour than that around them, by number, with the colour.
pub(crate) fn inks(root: &RenderNode) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    let mut left = vec![(root, None)];
    while let Some((node, around)) = left.pop() {
        let own = node.context.current_color;
        // One with no number gives its colour to nobody, so the next one inside has to be told.
        let told = match number(node) {
            Some(number) if around != Some(own) => {
                found.push((number, colour(own)));
                Some(own)
            }
            _ => around,
        };
        left.extend(node.children.iter().flatten().map(|child| (child, told)));
    }
    found
}

pub(crate) fn colour(Color([r, g, b, a]): Color) -> String {
    match a {
        255 => format!("rgb({r}, {g}, {b})"),
        _ => format!("rgba({r}, {g}, {b}, {:.3})", f32::from(a) / 255.0),
    }
}

pub(crate) fn background(node: &RenderNode) -> Color {
    node.context.style.background_data.background_color.resolve(node.context.current_color)
}

/// The colour of the body, if it has one.
pub(crate) fn body_colour(root: &RenderNode) -> Option<String> {
    let is_body = |node: &&RenderNode| {
        node.node.as_ref().is_some_and(|source| source.tag_name() == Some("body"))
    };
    let found = background(root.children.iter().flatten().find(is_body)?);
    (found.0[3] > 0).then(|| colour(found))
}

/// The place of a rectangle under a transform: the box around its four corners.
fn place_of(scale: f32, [a, b, c, d, e, f]: [f32; 6], [x, y, w, h]: [f32; 4]) -> Place {
    let corners = [(x, y), (x + w, y), (x, y + h), (x + w, y + h)];
    let xs = corners.map(|(x, y)| a * x + c * y + e);
    let ys = corners.map(|(x, y)| b * x + d * y + f);
    let least = |all: [f32; 4]| all.into_iter().fold(f32::INFINITY, f32::min);
    let most = |all: [f32; 4]| all.into_iter().fold(f32::NEG_INFINITY, f32::max);
    let (left, top) = (least(xs), least(ys));
    [left, top, most(xs) - left, most(ys) - top, w, h, w, h, w, h].map(|length| length / scale)
}

impl Walk<'_> {
    fn place(&self, transform: [f32; 6], area: [f32; 4]) -> Place {
        place_of(self.scale, transform, area)
    }

    fn enter(
        &mut self,
        (node, path): (&RenderNode, Vec<usize>),
        id: NodeId,
        measured: &MeasuredNode,
        clip: f32,
        around: &Around,
    ) -> Result<(), LookError> {
        let mut place = self.place(measured.transform, [0.0, 0.0, measured.width, measured.height]);
        let own = self.layout.layout(id).map_err(broken)?;
        place[6] = own.padding_box_width() / self.scale;
        place[7] = own.padding_box_height() / self.scale;
        place[8] = own.content_box_width() / self.scale;
        place[9] = own.content_box_height() / self.scale;
        if let Some(number) = number(node) {
            self.places.insert(number, place);
        }
        let mut inside = None;
        if let Some(parts) = &mut self.parts {
            let around = parts.element(
                (node, &path),
                number(node),
                measured,
                area(place),
                own.border,
                around,
            );
            inside = Some(around);
        }
        let around = inside.as_ref().unwrap_or(around);
        let end = (place[1] + place[3]).min(clip);
        self.bottom = self.bottom.max(end);
        let clip = if node.context.style.clips_overflow() { end } else { clip };

        let children = if node.children.is_some() {
            self.layout.box_children(id).map_err(broken)?
        } else {
            &[]
        };
        let (atoms, boxes) = measured.children.split_at(measured.children.len() - children.len());
        let mut paths = Vec::new();
        for (child, measured) in children.iter().zip(boxes) {
            let mut own = vec![child.render_index];
            own.extend(child.inline_path.iter().flatten());
            // An element of a line with a block in it, such as a link around a card, is where that is.
            let whole =
                area(self.place(measured.transform, [0.0, 0.0, measured.width, measured.height]));
            for depth in 1..own.len() {
                let number = node.node_at_path(&own[..depth]).and_then(number);
                if let (Some(parts), Some(number)) = (&mut self.parts, number) {
                    parts.place(number, whole, around);
                }
            }
            if let Some(node) = node.node_at_path(&own) {
                let path = [path.as_slice(), &own].concat();
                self.enter((node, path), child.node_id, measured, clip, around)?;
            }
            paths.push(own);
        }
        if !measured.runs.is_empty() || !atoms.is_empty() {
            let offset = own.content_box_offset();
            let mut line = Line { boxes: &paths, pieces: Vec::new(), inlines: Vec::new() };
            line.read(node, &mut Vec::new(), &mut Vec::new(), around, self.parts.as_ref());
            let runs: Vec<(usize, Place)> = measured
                .runs
                .iter()
                .map(|run| {
                    let area = [run.x + offset.x, run.y + offset.y, run.width, run.height];
                    (letters(&run.text), self.place(measured.transform, area))
                })
                .collect();
            let atoms: Vec<Place> = atoms
                .iter()
                .map(|atom| self.place(atom.transform, [0.0, 0.0, atom.width, atom.height]))
                .collect();
            if let Some(parts) = &mut self.parts {
                let whose = owners(&line.pieces, &runs);
                let place = |space| area(place_of(self.scale, measured.transform, space));
                for (number, inline, around) in &line.inlines {
                    let within = measured.runs.iter().zip(&runs).zip(&whose);
                    let within = within.filter(|((_, (letters, _)), piece)| {
                        // A space between two elements is of neither.
                        *letters > 0
                            && piece.is_some_and(|at| line.pieces[at].inside.contains(number))
                    });
                    let spaces = within.map(|((run, _), _)| {
                        [run.x + offset.x, run.y + offset.y, run.width, run.height]
                    });
                    parts.inline((*number, inline), measured, &lines(spaces), place, around);
                    let images = line.pieces.iter().filter(|piece| piece.letters.is_none());
                    for (_, atom) in
                        images.zip(&atoms).filter(|(piece, _)| piece.inside.contains(number))
                    {
                        parts.place(*number, area(*atom), around);
                    }
                }
                let grown = grown(measured);
                let texts = measured.runs.iter().zip(&runs).zip(whose);
                let at = rows(node, &line.pieces, measured, &runs, own.content_box_width());
                let styled = texts.zip(at).filter_map(|(((run, (_, place)), piece), row)| {
                    // What a field holds is no text of the page, so it has the style of the field.
                    let (context, around) = piece.map_or((&node.context, around), |piece| {
                        (&line.pieces[piece].node.context, &line.pieces[piece].around)
                    });
                    parts.run((&run.text, row), area(*place), (context, grown), around)
                });
                let styled = styled.collect();
                let [x, y] = [offset.x, offset.y];
                let content = [x, y, own.content_box_width(), own.content_box_height()];
                let content = place_of(self.scale, measured.transform, content);
                // Words with nothing around them are the block itself.
                let said: String = text_of(node).map_or_else(
                    || line.pieces.iter().filter_map(|piece| text_of(piece.node)).collect(),
                    Cow::into_owned,
                );
                parts.text((node, &said), measured, area(content), styled, around);
            }
            for (number, place) in share(line.pieces, runs, atoms) {
                self.places
                    .entry(number)
                    .and_modify(|all| *all = around_both(*all, place))
                    .or_insert(place);
            }
        }
        Ok(())
    }
}

fn area([left, top, width, height, ..]: Place) -> Area {
    [left, top, width, height]
}

/// Letters are counted, not compared, as `text-transform` changes them and space is collapsed.
fn letters(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

fn around_both(a: Place, b: Place) -> Place {
    let (left, top) = (a[0].min(b[0]), a[1].min(b[1]));
    let width = (a[0] + a[2]).max(b[0] + b[2]) - left;
    let height = (a[1] + a[3]).max(b[1] + b[3]) - top;
    [left, top, width, height, width, height, width, height, width, height]
}

/// Whether two runs are on one line. Lines can touch each other, so that is mostly beside each other.
fn beside(a: Area, b: Area) -> bool {
    (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]) > a[3].min(b[3]) / 2.0
}

fn union(a: Area, b: Area) -> Area {
    let (left, top) = (a[0].min(b[0]), a[1].min(b[1]));
    let (right, bottom) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
    [left, top, right - left, bottom - top]
}

/// The space of runs on each line, from the space of each run.
fn lines(runs: impl Iterator<Item = Area>) -> Vec<Area> {
    let mut lines: Vec<Area> = Vec::new();
    for run in runs {
        match lines.last_mut() {
            Some(line) if beside(*line, run) => *line = union(*line, run),
            _ => lines.push(run),
        }
    }
    lines
}

/// Something in a block's lines: text, or an image.
struct Piece<'a> {
    /// How many letters it has, if it is text.
    letters: Option<usize>,
    /// Where the design breaks the line in it: after how many of its letters, for each time.
    breaks: Vec<usize>,
    /// The elements it is inside, by number.
    inside: Vec<u32>,
    node: &'a RenderNode,
    around: Around,
}

/// What is in a block's lines, in order.
struct Line<'a> {
    /// The paths of children with boxes of their own.
    boxes: &'a [Vec<usize>],
    pieces: Vec<Piece<'a>>,
    /// The elements in it, by number.
    inlines: Vec<(u32, &'a RenderNode, Around)>,
}

impl<'a> Line<'a> {
    fn read(
        &mut self,
        node: &'a RenderNode,
        path: &mut Vec<usize>,
        inside: &mut Vec<u32>,
        around: &Around,
        parts: Option<&Parts>,
    ) {
        for (index, child) in node.children.iter().flatten().enumerate() {
            path.push(index);
            if !self.boxes.contains(path) {
                let number = number(child);
                inside.extend(number);
                let text = text_of(child);
                let within = match parts {
                    Some(parts) => parts.within(child, number, around),
                    None => around.clone(),
                };
                if let Some(number) = number.filter(|_| parts.is_some()) {
                    self.inlines.push((number, child, within.clone()));
                }
                if text.is_none() && child.children.is_some() {
                    self.read(child, path, inside, &within, parts);
                } else {
                    let breaks = text.as_ref().map_or(Vec::new(), |text| breaks(child, text));
                    let (letters, inside) = (text.map(|text| letters(&text)), inside.clone());
                    self.pieces.push(Piece {
                        letters,
                        breaks,
                        inside,
                        node: child,
                        around: within,
                    });
                }
                inside.truncate(inside.len() - usize::from(number.is_some()));
            }
            path.pop();
        }
    }
}

/// The text that a node is, and not what is in it, with as many letters as are drawn.
pub(crate) fn text_of(node: &RenderNode) -> Option<Cow<'_, str>> {
    let text = match (&node.anonymous_text_content, node.node.as_ref().map(|it| &it.kind)) {
        (Some(text), _) => text.as_str(),
        (None, Some(NodeKind::Text(data))) => data.text.as_str(),
        _ => return None,
    };
    // Some letters are two in capitals.
    let capitals =
        node.context.style.inherited_data.text_transform.case == TextTransformCase::Uppercase;
    Some(if capitals { text.to_uppercase().into() } else { text.into() })
}

/// After how many of its letters a text breaks the line, for each time that it does.
fn breaks(node: &RenderNode, text: &str) -> Vec<usize> {
    let tag = node.node.as_ref().and_then(|source| source.tag_name());
    let kept = match node.context.style.inherited_data.white_space_collapse {
        WhiteSpaceCollapse::Collapse | WhiteSpaceCollapse::PreserveSpaces => tag == Some("br"),
        _ => true,
    };
    let ends = text.match_indices('\n').filter(|_| kept);
    ends.map(|(at, _)| letters(&text[..at])).collect()
}

/// The line each run is on. `wide` is how wide the block is inside.
fn rows(
    block: &RenderNode,
    pieces: &[Piece],
    measured: &MeasuredNode,
    runs: &[(usize, Place)],
    wide: f32,
) -> Vec<Row> {
    let mut before = 0;
    let mut broken: HashMap<usize, usize> = HashMap::new();
    for piece in pieces {
        for at in &piece.breaks {
            *broken.entry(before + at).or_default() += 1;
        }
        before += piece.letters.unwrap_or_default();
    }
    // A block with nothing but text can be that text itself.
    let own = text_of(block).filter(|_| before == 0);
    for at in own.as_ref().map_or(Vec::new(), |text| breaks(block, text)) {
        *broken.entry(at).or_default() += 1;
    }
    let mut found: Vec<Row> = Vec::new();
    // The space of each line.
    let mut lines: Vec<Area> = Vec::new();
    let (mut passed, mut last) = (0, f32::MAX);
    for (run, (letters, _)) in measured.runs.iter().zip(runs) {
        let area = [run.x, run.y, run.width, run.height];
        // A line has its runs from left to right.
        let goes_on = lines.last().is_some_and(|on| beside(*on, area)) && run.x > last - 0.5;
        // A break counts once, for the first letters after it.
        let ended = *letters > 0 && !lines.is_empty() && broken.contains_key(&passed);
        let breaks = if goes_on && !ended {
            let on = lines.len() - 1;
            lines[on] = union(lines[on], area);
            found.last().map_or(0, |row| row.breaks)
        } else {
            let breaks = broken.remove(&passed).unwrap_or_default();
            let first = lines.is_empty();
            lines.push(area);
            if first { 0 } else { breaks }
        };
        found.push(Row { line: lines.len() - 1, breaks });
        (passed, last) = (passed + letters, run.x);
    }
    // What a field holds is in neither, and its lines are the only sign of how it is broken.
    if before == 0 && own.is_none() {
        field(&mut found, &lines, measured, wide);
    }
    found
}

/// Tell from where the lines of a field are which of them its text breaks.
fn field(rows: &mut [Row], lines: &[Area], measured: &MeasuredNode, wide: f32) {
    let gaps = lines.windows(2).map(|two| two[1][1] - two[0][1]);
    let least = gaps.fold(f32::MAX, f32::min);
    let mut at = 0;
    while at < rows.len() {
        let line = rows[at].line;
        let on = rows[at..].iter().take_while(|row| row.line == line).count();
        if line > 0 {
            let (before, run) = (lines[line - 1], &measured.runs[at]);
            let usual = run.height * 1.25;
            let apart = if least < run.height * 1.9 { least.max(usual) } else { usual };
            let word = run.text.split_whitespace().next().unwrap_or_default().chars().count();
            let letter = run.width / run.text.chars().count().max(1) as f32;
            let full = before[0] + before[2] + (word + 1) as f32 * letter > wide;
            let steps = ((run.y - before[1]) / apart).round().max(1.0) as usize;
            let breaks = if steps == 1 && full { 0 } else { steps };
            rows[at..at + on].iter_mut().for_each(|row| row.breaks = breaks);
        }
        at += on;
    }
}

/// The piece of text that each run holds letters of.
fn owners(pieces: &[Piece], runs: &[(usize, Place)]) -> Vec<Option<usize>> {
    let mut texts = pieces.iter().enumerate().filter_map(|(at, it)| Some((at, it.letters?)));
    let (mut now, mut left) = (None, 0);
    let mut found = Vec::new();
    for (count, _) in runs {
        while *count > 0 && left == 0 {
            let Some((at, letters)) = texts.next() else { break };
            (now, left) = (Some(at), letters);
        }
        found.push(now);
        left = left.saturating_sub(*count);
    }
    found
}

/// Give each run of text to the elements whose letters it holds, and each image its box.
fn share(pieces: Vec<Piece>, runs: Vec<(usize, Place)>, atoms: Vec<Place>) -> Vec<(u32, Place)> {
    let (mut runs, mut atoms) = (runs.into_iter().peekable(), atoms.into_iter());
    let mut found = Vec::new();
    for Piece { letters, inside, .. } in pieces {
        let mut give = |place: Place| found.extend(inside.iter().map(|number| (*number, place)));
        let Some(mut left) = letters else {
            atoms.next().map(&mut give);
            continue;
        };
        while left > 0 {
            let Some((count, place)) = runs.next() else { break };
            if count > 0 {
                give(place);
            }
            left = left.saturating_sub(count);
        }
    }
    found
}
