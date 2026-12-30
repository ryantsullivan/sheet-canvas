//! A picture of a dashboard as the page lays it out on a laptop, for Claude to look at its own work.
//! The sizes are those of `dashboard/src/dashboard.css` and `layout.ts`.

use std::fmt::Write;

use sheet_chart::{Frame, Look};
use sheet_model::Color;
use sheet_model::files::{Control, KnobKind};
use sheet_model::style::Rgb;

use crate::board::{self, ALL, Board, Compared, FilterView, Said, Shows, TableView, TileView, Way};
use crate::controls::ControlView;
use crate::draw::{Options, draw_spark, escape, family, wrap};
use crate::session::{Refused, Session};
use crate::sparks::Drawn;

const WIDTH: f64 = 1200.0;
const EDGE: f64 = 24.0;
const COLUMNS: usize = 12;
const ROW: f64 = 64.0;
const GAP: f64 = 16.0;
/// The grid's own rows, finer than a tile's, so that a note can be as high as its words.
const UNIT: f64 = 8.0;

const XS: f64 = 12.0;
const SM: f64 = 13.0;
const MD: f64 = 14.0;
/// The height of a line of small text, in font sizes.
const SNUG: f64 = 1.4;
/// The controls beside the tiles, with the space before them.
const SIDE: f64 = 264.0;
const BESIDE: f64 = 24.0;

/// The height of one row of a table, and the space beside its texts.
const LINE: f64 = 30.0;
const CELL: f64 = 8.0;
/// The width of a small chart in a table.
pub(crate) const SPARK: f64 = 96.0;

pub struct Scene {
    pub svg: String,
    pub width: f64,
    pub height: f64,
    /// What is wrong with the dashboard itself, such as a filter that cannot be used.
    pub problems: Vec<String>,
    /// What a reader should know about each tile that is not as it was meant to be.
    pub notes: Vec<(String, Vec<String>)>,
    /// The tiles below the end of the picture.
    pub left_out: Vec<String>,
    /// The tiles that are too small for all that is in them.
    pub cut: Vec<String>,
}

#[derive(Clone, Copy)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Middle,
    Right,
}

/// Draws a dashboard, or one of its tiles by itself.
pub fn scene(
    session: &Session,
    id: &str,
    only: Option<&str>,
    options: &Options,
) -> Result<Scene, Refused> {
    let mut board = board::board(session, id, &Default::default())?;
    let room = WIDTH - EDGE * 2.0 - if board.controls.is_empty() { 0.0 } else { SIDE + BESIDE };
    let areas = arrange(&board.tiles, room, options);
    let mut brush = Brush::new(session, options);
    let mut left_out = Vec::new();
    let (width, height) = match only {
        Some(only) => {
            let Some(at) = board.tiles.iter().position(|tile| tile.id == only) else {
                let all: Vec<&str> = board.tiles.iter().map(|tile| tile.id.as_str()).collect();
                return Err(Refused(format!(
                    "There is no tile `{only}`. The tiles are {}.",
                    all.join(", ")
                )));
            };
            let area = Area { x: GAP, y: GAP, ..areas[at] };
            brush.tile(&board.tiles.swap_remove(at), area);
            (area.w + GAP * 2.0, area.h + GAP * 2.0)
        }
        None => {
            let top = brush.top(&board);
            let mut bottom = top;
            for (tile, area) in board.tiles.iter().zip(areas) {
                let area = Area { x: EDGE + area.x, y: top + area.y, ..area };
                if bottom > top && area.y + area.h > options.most_height {
                    left_out.push(tile.id.clone());
                    continue;
                }
                bottom = bottom.max(area.y + area.h);
                brush.tile(tile, area);
            }
            if !board.controls.is_empty() {
                bottom = bottom.max(brush.controls(&board, WIDTH - EDGE - SIDE, top));
            }
            if board.tiles.is_empty() {
                let area = Area { x: EDGE, y: top, w: room, h: 160.0 };
                brush.state("This dashboard has no tiles yet.", area);
                bottom = bottom.max(top + 160.0);
            }
            (WIDTH, bottom + EDGE)
        }
    };
    let family = family(session);
    let page = brush.token("surface");
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\" font-family=\"{family}\">\
         <rect width=\"{width}\" height=\"{height}\" fill=\"{page}\"/>{}</svg>",
        brush.out
    );
    let mut problems = board.problems;
    problems.append(&mut brush.long);
    for filter in &board.filters {
        problems.extend(filter.problem.iter().map(|why| format!("Filter {}: {why}", filter.label)));
    }
    for control in &board.controls {
        let why = control.problem.iter();
        problems.extend(why.map(|why| format!("Control {}: {why}", control.label)));
    }
    for preset in &board.presets {
        let why = preset.problem.iter();
        problems.extend(why.map(|why| format!("Preset {}: {why}", preset.name)));
    }
    // A tile by itself is drawn without these words.
    if only.is_none() {
        problems.extend(board.title_problem);
        for said in [board.subtitle, board.takeaway].into_iter().flatten() {
            problems.extend(said.problem);
        }
    }
    Ok(Scene { svg, width, height, problems, notes: brush.notes, left_out, cut: brush.cut })
}

/// Where the tiles are, as a CSS grid places them: each after the one before it, where it has room.
fn arrange(tiles: &[TileView], width: f64, options: &Options) -> Vec<Area> {
    let column = (width + GAP) / COLUMNS as f64;
    let mut placed: Vec<(usize, usize, usize, usize)> = Vec::new();
    let (mut row, mut col) = (0, 0);
    let mut out = Vec::new();
    for tile in tiles {
        let across = (tile.width as usize).clamp(1, COLUMNS);
        let w = across as f64 * column - GAP;
        let h = match tile.height {
            Some(rows) => f64::from(rows) * (ROW + GAP) - GAP,
            // One that reads a very long cell goes on below the end of the picture.
            None => note(tile, w, options).1.min(options.most_height),
        };
        let down = ((h + GAP) / UNIT).ceil() as usize;
        let free = |row: usize, col: usize| {
            placed.iter().all(|(r, c, a, d)| {
                row >= r + d || *r >= row + down || col >= c + a || *c >= col + across
            })
        };
        while col + across > COLUMNS || !free(row, col) {
            col += 1;
            if col + across > COLUMNS {
                (row, col) = (row + 1, 0);
            }
        }
        placed.push((row, col, across, down));
        out.push(Area { x: col as f64 * column, y: row as f64 * UNIT, w, h });
        col += across;
    }
    out
}

const LEADING: f64 = 1.55;

/// The lines of a note, with how far down each begins, and the height of its tile.
fn note(tile: &TileView, w: f64, options: &Options) -> (Vec<(f64, String)>, f64) {
    let Shows::Note { text } = &tile.shows else { return (Vec::new(), ROW) };
    let room = w.min(75.0 * MD * 0.63);
    let (mut lines, mut down) = (Vec::new(), 0.0);
    // Paragraphs are a little apart, however many blank lines are between them.
    let paragraphs = words(text).split("\n\n").map(|text| text.trim_start_matches('\n'));
    for (at, paragraph) in paragraphs.filter(|text| !text.is_empty()).enumerate() {
        down += if at > 0 { 8.0 } else { 0.0 };
        for line in wrap(paragraph, room, |text| (options.measure)(text, false, MD)) {
            lines.push((down, line));
            down += MD * LEADING;
        }
    }
    let head = if tile.title.is_some() { 26.0 } else { 0.0 };
    let height = 8.0 + head + down + 8.0;
    (lines, height)
}

fn words(said: &Said) -> &str {
    said.problem.as_deref().unwrap_or(&said.text)
}

/// A filter as it is drawn.
struct Pill {
    label: String,
    /// What is chosen. A switch has none.
    value: Option<String>,
    on: bool,
    wrong: bool,
    /// Only words, to clear the filters.
    plain: bool,
    wide: f64,
}

/// The most of a filter's value that shows.
const VALUE: f64 = 260.0;

fn chosen(filter: &FilterView) -> (String, bool) {
    let on = |on: bool| (if on { "On" } else { "Off" }.to_string(), on);
    match filter.control {
        Control::Choice => (filter.value.clone(), filter.value != ALL),
        Control::Toggle => on(filter.value == "TRUE"),
        Control::Dates => {
            let to = filter.to.as_deref().unwrap_or_default();
            let text = match (filter.value.as_str(), to) {
                ("", "") => return ("All dates".into(), false),
                (from, "") => format!("From {from}"),
                ("", to) => format!("Until {to}"),
                (from, to) => format!("{from} to {to}"),
            };
            (text, true)
        }
    }
}

struct Brush<'a> {
    session: &'a Session,
    options: &'a Options<'a>,
    look: Look,
    out: String,
    cut: Vec<String>,
    notes: Vec<(String, Vec<String>)>,
    /// What is said about words that are too long to show.
    long: Vec<String>,
}

impl<'a> Brush<'a> {
    fn new(session: &'a Session, options: &'a Options<'a>) -> Self {
        let look = Look::new(session.kit(), options.theme);
        Self {
            session,
            options,
            look,
            out: String::new(),
            notes: Vec::new(),
            cut: Vec::new(),
            long: Vec::new(),
        }
    }

    fn token(&self, name: &str) -> Rgb {
        let color = self.session.kit().color(self.options.theme, &Color::token(name));
        color.unwrap_or(Rgb(128, 128, 128))
    }

    fn spark(&mut self, spark: &Drawn, area: [f64; 4]) {
        let (kit, theme) = (self.session.kit(), self.options.theme);
        let axis = self.token("border-strong");
        draw_spark(&mut self.out, spark, area, &|color| kit.color(theme, color), axis);
    }

    fn measure(&self, text: &str, bold: bool, size: f64) -> f64 {
        (self.options.measure)(text, bold, size)
    }

    fn card(&mut self, r: Area, radius: f64, fill: &str, line: &str) {
        let _ = write!(
            self.out,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{radius}\" \
             fill=\"{}\" stroke=\"{}\"/>",
            r.x + 0.5,
            r.y + 0.5,
            r.w - 1.0,
            r.h - 1.0,
            self.token(fill),
            self.token(line),
        );
    }

    /// Writes a line whose middle is at `y`, cut with an ellipsis where the room ends.
    fn text(
        &mut self,
        text: &str,
        (x, y, room): (f64, f64, f64),
        (size, bold, color): (f64, bool, &str),
        side: Side,
    ) {
        let mut text = text.to_string();
        if self.measure(&text, bold, size) > room {
            // From the start, as a cell may hold very much more than there is room for.
            let mut kept = String::new();
            for c in text.chars() {
                kept.push(c);
                if self.measure(&format!("{kept}…"), bold, size) > room {
                    kept.pop();
                    break;
                }
            }
            text = format!("{}…", kept.trim_end());
        }
        let anchor = match side {
            Side::Left => "start",
            Side::Middle => "middle",
            Side::Right => "end",
        };
        let weight = if bold { " font-weight=\"700\"" } else { "" };
        let _ = write!(
            self.out,
            "<text x=\"{x:.1}\" y=\"{:.1}\" font-size=\"{size}\" fill=\"{}\" \
             text-anchor=\"{anchor}\"{weight} xml:space=\"preserve\">{}</text>",
            y + size * 0.36,
            self.token(color),
            escape(&text)
        );
    }

    /// Writes the first lines of a text that fit, from `y` down, and gives where they end.
    fn lines(
        &mut self,
        lines: &[String],
        (x, y, room): (f64, f64, f64),
        look: (f64, bool, &str),
        leading: f64,
    ) -> f64 {
        let high = look.0 * leading;
        for (at, line) in lines.iter().enumerate() {
            self.text(line, (x, y + (at as f64 + 0.5) * high, room), look, Side::Left);
        }
        y + lines.len() as f64 * high
    }

    /// Says why there is nothing to show.
    fn state(&mut self, text: &str, r: Area) {
        let room = r.w * 0.8;
        let lines = wrap(text, room, |text| self.measure(text, false, SM));
        let high = SM * SNUG;
        let first = r.y + (r.h - lines.len() as f64 * high) / 2.0;
        for (at, line) in lines.iter().enumerate() {
            let y = first + (at as f64 + 0.5) * high;
            self.text(line, (r.x + r.w / 2.0, y, room), (SM, false, "text-muted"), Side::Middle);
        }
    }

    /// The lines of words above the tiles, which may come from a very long cell.
    fn few(&mut self, text: &str, room: f64, (size, bold): (f64, bool), name: &str) -> Vec<String> {
        let mut lines = wrap(text, room, |text| self.measure(text, bold, size));
        if lines.len() > 12 {
            lines.truncate(12);
            self.long.push(format!("The {name} is longer than what the picture shows."));
        }
        lines
    }

    fn pill(&self, filter: &FilterView) -> Pill {
        let (value, on) = chosen(filter);
        let value = (filter.control != Control::Toggle).then_some(value);
        // A switch has its knob before the label, and the others an arrow after the value.
        let texts = match &value {
            Some(value) => self.measure(value, true, SM).min(VALUE) + 8.0 + 14.0,
            None => 26.0,
        };
        let label = self.measure(&filter.label, false, SM);
        let wrong = filter.problem.is_some();
        // A label may be cut, so that the whole always has room.
        let label = label.min(WIDTH - EDGE * 2.0 - texts - 60.0);
        let wide = 24.0 + label + 8.0 + texts + if wrong { 26.0 } else { 0.0 };
        Pill { label: filter.label.clone(), value, on, wrong, plain: false, wide }
    }

    fn clear(&self, open: usize) -> Pill {
        let label = if open == 1 { "Clear filter" } else { "Clear filters" }.to_string();
        let wide = self.measure(&label, true, SM) + 20.0;
        Pill { label, value: None, on: false, wrong: false, plain: true, wide }
    }

    fn control(&mut self, pill: &Pill, x: f64, y: f64) {
        let middle = y + 17.0;
        if pill.plain {
            let at = (x + 10.0, middle, pill.wide);
            return self.text(&pill.label, at, (SM, true, "text-muted"), Side::Left);
        }
        let w = pill.wide - if pill.wrong { 26.0 } else { 0.0 };
        let (fill, edge) = if pill.on { ("accent-soft", "accent") } else { ("surface", "border") };
        self.card(Area { x, y, w, h: 34.0 }, 6.0, fill, edge);
        let label = (SM, false, "text-muted");
        if let Some(value) = &pill.value {
            let end = x + w - 12.0;
            let room = self.measure(value, true, SM).min(VALUE);
            self.text(value, (end - 22.0, middle, room + 0.1), (SM, true, "text"), Side::Right);
            let left = w - 24.0 - 30.0 - room;
            self.text(&pill.label, (x + 12.0, middle, left + 0.1), label, Side::Left);
            let _ = write!(
                self.out,
                "<path d=\"M{:.1} {:.1}l4 4l4 -4\" stroke=\"{}\" stroke-width=\"1.5\" fill=\"none\"/>",
                end - 11.0,
                middle - 2.0,
                self.token("text-muted")
            );
        } else {
            let (color, knob) = if pill.on { ("accent", 17.0) } else { ("text-faint", 9.0) };
            let _ = write!(
                self.out,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"26\" height=\"16\" rx=\"8\" fill=\"{}\"/>\
                 <circle cx=\"{:.1}\" cy=\"{middle:.1}\" r=\"6\" fill=\"{}\"/>",
                x + 12.0,
                middle - 8.0,
                self.token(color),
                x + 12.0 + knob,
                self.token("surface")
            );
            self.text(&pill.label, (x + 46.0, middle, w - 57.9), label, Side::Left);
        }
        if pill.wrong {
            let (left, color) = (x + w + 8.0, self.token("warning"));
            let _ = write!(
                self.out,
                "<path d=\"M{:.1} {:.1}l7 12h-14zm0 4v4m0 1.2v1.2\" stroke=\"{color}\" \
                 stroke-width=\"1.5\" stroke-linejoin=\"round\" fill=\"none\"/>",
                left + 7.0,
                middle - 7.0
            );
        }
    }

    /// The title, the filters and what the dashboard says. Gives where the tiles begin.
    fn top(&mut self, board: &Board) -> f64 {
        let room = WIDTH - EDGE * 2.0;
        let mut pills: Vec<Pill> = board.filters.iter().map(|f| self.pill(f)).collect();
        match pills.iter().filter(|pill| pill.on).count() {
            0 => {}
            open => pills.push(self.clear(open)),
        }
        let all: f64 = pills.iter().map(|pill| pill.wide + 8.0).sum::<f64>() - 8.0;
        let subtitle = board.subtitle.as_ref().map(words).unwrap_or_default();
        let names = self.measure(&board.title, true, 28.0).max(self.measure(subtitle, false, MD));
        // Beside each other, or else the filters are below, as wide as the page.
        let beside = !pills.is_empty() && all + names + EDGE <= room;
        let mut y = EDGE;
        for line in self.few(&board.title, room, (28.0, true), "title") {
            self.text(&line, (EDGE, y + 17.0, room), (28.0, true, "text"), Side::Left);
            y += 34.0;
        }
        if !subtitle.is_empty() {
            let lines = self.few(subtitle, room, (MD, false), "subtitle");
            y = self.lines(&lines, (EDGE, y + 4.0, room), (MD, false, "text-muted"), LEADING);
        }
        let (mut x, mut line) = match beside {
            true => (WIDTH - EDGE - all, y - 34.0),
            false => (EDGE, y + 12.0),
        };
        for pill in &pills {
            if x > EDGE && x + pill.wide > WIDTH - EDGE + 1.0 {
                (x, line) = (EDGE, line + 42.0);
            }
            self.control(pill, x, line);
            x += pill.wide + 8.0;
        }
        if !pills.is_empty() {
            y = y.max(line + 34.0);
        }
        if let Some(said) = &board.takeaway {
            let color = if said.problem.is_some() { "text-muted" } else { "text" };
            let room = room.min(75.0 * 19.0 * 0.63);
            let lines = self.few(words(said), room, (19.0, false), "takeaway");
            y = self.lines(&lines, (EDGE, y + 16.0, room + 19.0), (19.0, false, color), SNUG);
        }
        for problem in board.problems.iter().chain(&board.title_problem) {
            self.text(problem, (EDGE, y + 22.0, room), (MD, false, "text-muted"), Side::Left);
            y += 32.0;
        }
        y + EDGE
    }

    /// The controls from `y` down, and gives where they end.
    fn controls(&mut self, board: &Board, x: f64, y: f64) -> f64 {
        // What is under a card is drawn after it, once its height is known.
        let before = std::mem::take(&mut self.out);
        let (left, room) = (x + GAP, SIDE - GAP * 2.0);
        let mut at = y + 12.0;
        self.text("Assumptions", (left, at + 13.0, room), (MD, true, "text"), Side::Left);
        at += 34.0;
        let mut from = left;
        for preset in &board.presets {
            let wide = (self.measure(&preset.name, false, SM) + 20.0).min(room);
            if from > left && from + wide > left + room {
                (from, at) = (left, at + 34.0);
            }
            let (fill, edge) = match preset.on {
                true => ("accent-soft", "accent"),
                false => ("surface", "border"),
            };
            self.card(Area { x: from, y: at, w: wide, h: 28.0 }, 14.0, fill, edge);
            let color = if preset.problem.is_some() { "text-muted" } else { "text" };
            let place = (from + 10.0, at + 14.0, wide - 19.9);
            self.text(&preset.name, place, (SM, false, color), Side::Left);
            from += wide + 6.0;
        }
        if !board.presets.is_empty() {
            at += 28.0 + GAP;
        }
        for control in &board.controls {
            at = self.knob(control, (left, at, room)) + GAP;
        }
        if board.controls.iter().any(|control| control.changed) {
            let look = (SM, true, "text-muted");
            self.text("Reset", (left, at + 14.0, room), look, Side::Left);
            at += 28.0 + GAP;
        }
        let drawn = std::mem::replace(&mut self.out, before);
        self.card(Area { x, y, w: SIDE, h: at - y }, 10.0, "surface", "border");
        self.out.push_str(&drawn);
        at
    }

    /// One control from `y` down, and gives where it ends.
    fn knob(&mut self, control: &ControlView, (x, y, room): (f64, f64, f64)) -> f64 {
        let color = if control.problem.is_some() { "warning" } else { "text" };
        let label = (SM, false, "text-muted");
        let value = (SM, true, color);
        let faint = self.token("text-faint");
        let accent = self.token("accent");
        if control.control == KnobKind::Toggle {
            let on = control.value == "TRUE";
            let left = x + room - 26.0;
            let _ = write!(
                self.out,
                "<rect x=\"{left:.1}\" y=\"{:.1}\" width=\"26\" height=\"16\" rx=\"8\" fill=\"{}\"/>\
                 <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"6\" fill=\"{}\"/>",
                y + 4.0,
                if on { accent } else { faint },
                left + if on { 18.0 } else { 8.0 },
                y + 12.0,
                self.token("surface")
            );
            self.text(&control.label, (x, y + 12.0, room - 34.0), label, Side::Left);
            return y + 24.0;
        }
        if control.control == KnobKind::Number {
            self.text(&control.label, (x, y + 16.0, room - 112.0), label, Side::Left);
            self.card(Area { x: x + room - 104.0, y, w: 104.0, h: 32.0 }, 6.0, "surface", "border");
            let place = (x + room - 52.0, y + 16.0, 56.0);
            self.text(&control.value, place, value, Side::Middle);
            return y + 32.0;
        }
        let wide = self.measure(&control.value, true, SM).min(room / 2.0);
        let is_slider = control.control == KnobKind::Slider;
        let rest = if is_slider { room - wide - 8.0 } else { room };
        self.text(&control.label, (x, y + 9.0, rest), label, Side::Left);
        if is_slider {
            self.text(&control.value, (x + room, y + 9.0, room / 2.0), value, Side::Right);
            let (min, max) = (control.min.unwrap_or(0.0), control.max.unwrap_or(1.0));
            let along = |n: f64| {
                let share = ((n - min) / (max - min)).clamp(0.0, 1.0);
                x + 8.0 + share * (room - 16.0)
            };
            let knob = along(control.number.unwrap_or(min));
            let middle = y + 32.0;
            let _ = write!(
                self.out,
                "<path d=\"M{x:.1} {middle:.1}h{room:.1}\" stroke=\"{}\" stroke-width=\"4\" \
                 stroke-linecap=\"round\"/>",
                self.token("surface-active")
            );
            if let Some(start) = control.start_number.filter(|_| control.changed) {
                let _ = write!(
                    self.out,
                    "<path d=\"M{:.1} {:.1}v14\" stroke=\"{}\" stroke-width=\"2\"/>",
                    along(start),
                    middle - 7.0,
                    self.token("text-muted")
                );
            }
            let _ = write!(
                self.out,
                "<circle cx=\"{knob:.1}\" cy=\"{middle:.1}\" r=\"7\" fill=\"{accent}\" stroke=\"{}\" \
                 stroke-width=\"2\"/>",
                self.token("surface")
            );
            return y + 42.0;
        }
        let top = y + 22.0;
        self.card(Area { x, y: top, w: room, h: 32.0 }, 6.0, "surface", "border");
        if control.is_short() {
            let each = room / control.options.len() as f64;
            for (at, option) in control.options.iter().enumerate() {
                let left = x + at as f64 * each;
                let on = *option == control.value;
                if on {
                    self.card(
                        Area { x: left, y: top, w: each, h: 32.0 },
                        6.0,
                        "accent-soft",
                        "accent",
                    );
                }
                let place = (left + each / 2.0, top + 16.0, each - 8.0);
                self.text(option, place, (SM, on, "text"), Side::Middle);
            }
        } else {
            self.text(&control.value, (x + 12.0, top + 16.0, room - 44.0), value, Side::Left);
            let _ = write!(
                self.out,
                "<path d=\"M{:.1} {:.1}l4 4l4 -4\" stroke=\"{}\" stroke-width=\"1.5\" fill=\"none\"/>",
                x + room - 23.0,
                top + 14.0,
                self.token("text-muted")
            );
        }
        top + 32.0
    }

    fn tile(&mut self, tile: &TileView, r: Area) {
        // A note is words on the page itself.
        let plain = matches!(tile.shows, Shows::Note { .. });
        let (edge, above) = if plain { (0.0, 8.0) } else { (GAP, 12.0) };
        if !plain {
            self.card(r, 10.0, "surface", "border");
        }
        let (x, room) = (r.x + edge, r.w - edge * 2.0);
        let mut y = r.y + above;
        let mut cut = false;
        let mut notes: Vec<String> = tile.problem.iter().cloned().collect();
        if tile.waiting {
            notes.push("Its values are still being calculated.".into());
        }
        let kpi = matches!(tile.shows, Shows::Kpi { .. });
        if let Some(title) = &tile.title {
            if kpi {
                let mut lines = wrap(words(title), room, |text| self.measure(text, false, SM));
                if lines.len() > 2 {
                    let rest = lines.split_off(1).join(" ");
                    lines.push(rest);
                }
                y = self.lines(&lines, (x, y + 3.0, room), (SM, false, "text-muted"), SNUG) + 3.0;
            } else {
                self.text(words(title), (x, y + 13.0, room), (MD, true, "text"), Side::Left);
                y += 26.0;
            }
            notes.extend(title.problem.clone());
        } else if !plain {
            // The page has its menu there.
            y += if kpi { 24.0 } else { 26.0 };
        }
        let inside = Area { x, y, w: room, h: (r.y + r.h - edge.max(8.0) - y).max(0.0) };
        match &tile.shows {
            Shows::Kpi { value: Some(value), compare, trend } => {
                self.text(value, (x, y + 17.0, room), (28.0, true, "text"), Side::Left);
                y += 34.0;
                if let Some(compare) = compare {
                    y += self.compared(compare, (x, y + 8.5, room)) as f64 * XS * SNUG;
                }
                if let Some(problem) = &tile.problem {
                    y += self.follow(problem, (x, y + 8.5, room), 0.0) as f64 * XS * SNUG;
                }
                let high = r.y + r.h - 8.0 - y - 4.0;
                if let Some(line) = sheet_chart::spark(trend, &self.look, room, high) {
                    self.inlay(&line, x, y + 4.0);
                }
            }
            Shows::Chart { spec: Some(spec), data, .. } => {
                // The tile has the title already.
                let mut spec = spec.clone();
                spec.title = None;
                // A picture by itself has an edge, for which the tile has room of its own.
                let frame = |edge: f64| Frame {
                    width: inside.w + edge * 2.0,
                    height: inside.h + edge * 2.0,
                    whole: edge > 0.0,
                };
                let mut edge = sheet_chart::EDGE;
                let mut drawing = sheet_chart::draw(&spec, data, &self.look, frame(edge));
                let Frame { width, height, .. } = frame(edge);
                if drawing.bare || drawing.width > width + 0.5 || drawing.height > height + 0.5 {
                    cut = true;
                    notes.push(
                        "The tile is too small for the whole chart. The page still shows its \
                         legend, subtitle and source, where it has them, but this picture does not."
                            .into(),
                    );
                    edge = 0.0;
                    drawing = sheet_chart::draw(&spec, data, &self.look, frame(edge));
                }
                // It is never lower than its marks need, and the tile ends where it ends.
                let Frame { width, height, .. } = frame(edge);
                let _ = write!(
                    self.out,
                    "<svg x=\"{:.1}\" y=\"{:.1}\" width=\"{width:.1}\" height=\"{height:.1}\">{}</svg>",
                    inside.x - edge,
                    inside.y - edge,
                    drawing.svg
                );
                notes.extend(drawing.notes);
            }
            Shows::Table(table) if !table.columns.is_empty() => {
                let hidden = self.table(table, tile.problem.as_deref(), inside);
                cut = hidden.is_some();
                notes.extend(hidden);
            }
            Shows::Note { text } if tile.problem.is_none() => {
                let high = MD * LEADING;
                for (down, line) in note(tile, r.w, self.options).0 {
                    if down + high > inside.h + 0.1 {
                        cut = true;
                        notes.push("It is longer than what the picture shows.".into());
                        break;
                    }
                    let at = (x, y + down + high / 2.0, room);
                    self.text(&line, at, (MD, false, "text-muted"), Side::Left);
                }
                notes.extend(text.problem.clone());
            }
            _ => self.state(tile.problem.as_deref().unwrap_or("Nothing to show."), inside),
        }
        if cut {
            self.cut.push(tile.id.clone());
        }
        if !notes.is_empty() {
            self.notes.push((tile.id.clone(), notes));
        }
    }

    /// Puts another picture into this one.
    fn inlay(&mut self, svg: &str, x: f64, y: f64) {
        let at = format!("<svg x=\"{x:.1}\" y=\"{y:.1}\"");
        self.out.push_str(&svg.replacen("<svg", &at, 1));
    }

    /// Writes what a figure is compared with on one or two lines, and gives how many.
    fn compared(&mut self, compare: &Compared, (x, y, room): (f64, f64, f64)) -> usize {
        let or = |label: &str, other: &str| match label {
            "" => other.to_string(),
            label => label.to_string(),
        };
        if compare.text == compare.other {
            let text = format!("{} {}", or(&compare.label, "against"), compare.other);
            return self.follow(&text, (x, y, room), 0.0);
        }
        let color = match compare.good {
            Some(true) => "success",
            Some(false) => "danger",
            None => "text-muted",
        };
        let mut from = x;
        // Drawn, as the font may have no arrows.
        if compare.way != Way::Same {
            let (tip, end) =
                if compare.way == Way::Up { (y - 4.0, y + 4.0) } else { (y + 4.0, y - 4.0) };
            let wing = (tip + end) / 2.0;
            let middle = x + 5.0;
            let _ = write!(
                self.out,
                "<path d=\"M{middle} {end}V{tip}M{} {wing}L{middle} {tip}L{} {wing}\" \
                 stroke=\"{}\" stroke-width=\"1.8\" fill=\"none\"/>",
                x + 1.0,
                x + 9.0,
                self.token(color)
            );
            from += 13.0;
        }
        self.text(&compare.text, (from, y, room), (XS, true, color), Side::Left);
        let after = from + self.measure(&compare.text, true, XS) + 4.0;
        let label = or(&compare.label, &format!("against {}", compare.other));
        self.follow(&label, (x, y, room), after - x)
    }

    /// Writes small text after what is on the line already, and the rest of it on a second one.
    fn follow(&mut self, text: &str, (x, y, room): (f64, f64, f64), used: f64) -> usize {
        let look = (XS, false, "text-muted");
        let mut first = String::new();
        let mut rest = text.split_whitespace().peekable();
        while let Some(word) = rest.peek() {
            let longer =
                if first.is_empty() { word.to_string() } else { format!("{first} {word}") };
            if self.measure(&longer, false, XS) > room - used {
                break;
            }
            first = longer;
            rest.next();
        }
        self.text(&first, (x + used, y, room), look, Side::Left);
        let rest: Vec<&str> = rest.collect();
        if rest.is_empty() {
            return 1;
        }
        self.text(&rest.join(" "), (x, y + XS * SNUG, room), look, Side::Left);
        2
    }

    /// Draws a table, and gives what to know about it.
    fn table(&mut self, table: &TableView, problem: Option<&str>, r: Area) -> Option<String> {
        // Its lines go a little past the tile's texts, which are in line with its own.
        let r = Area { x: r.x - CELL, w: r.w + CELL * 2.0, ..r };
        // And it ends where the tile does, however low that is.
        let (Area { x, y, w, .. }, h) = (r, r.h.max(1.0));
        let frame = format!("{x:.1} {y:.1} {w:.1} {h:.1}");
        let _ = write!(
            self.out,
            "<svg x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" viewBox=\"{frame}\">"
        );
        let fit =
            |room: f64| ((room / LINE + 0.01).floor().max(0.0) as usize).min(table.rows.len());
        let more = fit(r.h - LINE) < table.total || problem.is_some();
        // Another line says that there are more.
        let count = if more { fit(r.h - LINE * 1.8) } else { table.rows.len() };
        let rows = &table.rows[..count];
        // As wide as what is in it, and what is left goes to each in proportion.
        let need = |at: usize| {
            let head = self.measure(&table.columns[at].name, true, XS);
            let widest = |most: f64, row: &Vec<String>| most.max(self.measure(&row[at], false, SM));
            // Every row that the page has counts, and the arrow that sorts by a column.
            let chart = if table.columns[at].sparks.is_empty() { 0.0 } else { SPARK };
            table.rows.iter().fold((head + 16.0).max(chart), widest) + CELL * 2.0
        };
        let needs: Vec<f64> = (0..table.columns.len()).map(need).collect();
        // One that is wider than its tile scrolls sideways on the page.
        let scale = (r.w / needs.iter().sum::<f64>().max(1.0)).max(1.0);
        let mut hidden = Vec::new();
        let mut x = r.x;
        for (at, (column, need)) in table.columns.iter().zip(needs).enumerate() {
            let mut w = need * scale;
            if x + w > r.x + r.w + 0.5 {
                hidden.push(column.name.as_str());
                if at > 0 {
                    x = f64::INFINITY;
                    continue;
                }
                w = r.w;
            }
            let (from, side) = match column.number {
                true => (x + w - CELL, Side::Right),
                false => (x + CELL, Side::Left),
            };
            let room = w - CELL * 2.0 + 1.0;
            let look = (XS, true, "text-muted");
            self.text(&column.name, (from, r.y + LINE / 2.0, room), look, side);
            for (n, row) in rows.iter().enumerate() {
                if let Some(spark) = column.sparks.get(n).and_then(Option::as_ref) {
                    let area = [
                        x + CELL - 5.0,
                        r.y + LINE * (n as f64 + 1.0) + 2.0,
                        SPARK + 9.0,
                        LINE - 4.0,
                    ];
                    self.spark(spark, area);
                    continue;
                }
                let y = r.y + LINE * (n as f64 + 1.5);
                self.text(&row[at], (from, y, room), (SM, false, "text"), side);
            }
            x += w;
        }
        let mut lines = String::new();
        for n in 1..=rows.len() {
            let _ = write!(lines, "M{:.1} {:.1}h{:.1}", r.x, r.y + LINE * n as f64 + 0.5, r.w);
        }
        let color = self.token("border");
        let _ = write!(self.out, "<path d=\"{lines}\" stroke=\"{color}\" fill=\"none\"/>");
        if more {
            let shown = format!("The first {count} of {} rows. ", table.total);
            let shown = if count < table.total { shown.as_str() } else { "" };
            let text = format!("{shown}{}", problem.unwrap_or_default());
            let y = r.y + LINE * (count as f64 + 1.4);
            self.text(
                &text,
                (r.x + CELL, y, r.w - CELL * 2.0),
                (XS, false, "text-muted"),
                Side::Left,
            );
        }
        self.out.push_str("</svg>");
        (!hidden.is_empty()).then(|| {
            let names = hidden.join(", ");
            format!("It is wider than its tile. These columns are reached by scrolling: {names}.")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{files, open};
    use serde_json::{Value, json};
    use sheet_kit::Theme;

    fn draw(tiles: Value, only: Option<&str>, most_height: f64) -> Result<Scene, Refused> {
        let cells = "# sheet: Plan\nA1 \"Sales < plan\"\nA2 1200  fmt:integer\nA3 =A2*2\nA4 900\n";
        let book = json!({"version": 1, "sheets": [{"id": "plan"}]});
        let mut files = files(&[("plan", cells)], book);
        let board = json!({"version": 1, "tiles": tiles, "takeaway": {"ref": "Plan!A1"}});
        files.parts.insert("dashboards/plan.json".into(), board);
        let (_, session) = open(&files);
        let measure = |text: &str, _: bool, size: f64| text.chars().count() as f64 * size * 0.6;
        let options =
            Options { theme: Theme::Light, most_width: WIDTH, most_height, measure: &measure };
        scene(&session, "plan", only, &options)
    }

    fn kpi(id: &str, width: u32) -> Value {
        json!({"id": id, "type": "kpi", "title": id, "width": width, "value": "Plan!A2"})
    }

    #[test]
    fn tiles_follow_each_other_and_wrap() {
        let tiles = json!([kpi("one", 8), kpi("two", 8), kpi("three", 4)]);
        let whole = draw(tiles.clone(), None, 2000.0).unwrap();
        assert!(whole.svg.contains("Sales &lt; plan") && whole.left_out.is_empty());
        assert_eq!(whole.svg.matches(">1,200</text>").count(), 3);
        // The third is beside the second, not up beside the first.
        let one = draw(json!([kpi("one", 8)]), None, 2000.0).unwrap();
        assert!(whole.height > one.height);
        let two = draw(json!([kpi("one", 8), kpi("two", 8)]), None, 2000.0).unwrap();
        assert_eq!(whole.height, two.height);

        let short = draw(tiles.clone(), None, 300.0).unwrap();
        assert_eq!(short.left_out, ["two", "three"]);
        let alone = draw(tiles.clone(), Some("three"), 300.0).unwrap();
        assert_eq!(alone.svg.matches(">1,200</text>").count(), 1);
        assert!(alone.width < 500.0);
        let error = draw(tiles, Some("four"), 300.0).err().unwrap();
        assert_eq!(error.0, "There is no tile `four`. The tiles are one, two, three.");
    }

    #[test]
    fn controls_stand_beside_the_tiles() {
        let cells = "# sheet: Plan\nA1 45  fmt:integer\nA2 \"Low\"\nA3 TRUE\nA4 7\nA5 =A1*2\n";
        let mut files =
            files(&[("plan", cells)], json!({"version": 1, "sheets": [{"id": "plan"}]}));
        let tiles = json!([{"id": "one", "type": "kpi", "value": "Plan!A5", "width": 12}]);
        let mut board = json!({"version": 1, "tiles": tiles});
        let options = |most_height| {
            let measure =
                &|text: &str, _: bool, size: f64| text.chars().count() as f64 * size * 0.6;
            Options { theme: Theme::Light, most_width: WIDTH, most_height, measure }
        };
        files.parts.insert("dashboards/plan.json".into(), board.clone());
        let plain = scene(&open(&files).1, "plan", None, &options(2000.0)).unwrap();
        board["controls"] = json!([
            {"cell": "Plan!A1", "control": "slider", "label": "Price", "min": 0, "max": 90},
            {"cell": "Plan!A2", "control": "choice", "label": "Case", "options": ["Low", "High"]},
            {"cell": "Plan!A3", "control": "toggle", "label": "Guide"},
            {"cell": "Plan!A4", "control": "number", "label": "Boats", "max": 5}
        ]);
        files.parts.insert("dashboards/plan.json".into(), board);
        let (_, session) = open(&files);
        let whole = scene(&session, "plan", None, &options(2000.0)).unwrap();
        for word in ["Assumptions", "Price", "45", "Low", "High", "Guide", "Boats"] {
            assert!(whole.svg.contains(&format!(">{word}</text>")), "{word}");
        }
        assert_eq!(whole.width, plain.width);
        assert!(whole.height > plain.height && whole.left_out.is_empty());
        assert!(whole.problems.len() == 1 && whole.problems[0].contains("Boats"));
        // One tile is on its own.
        let alone = scene(&session, "plan", Some("one"), &options(2000.0)).unwrap();
        assert!(!alone.svg.contains("Assumptions"));
    }
    #[test]
    fn what_differs_from_the_page_is_told() {
        let long = "word ".repeat(6000);
        let mut cells = format!(
            "# sheet: Plan\nA1 \"Nrth\"\nB1 \"{long}\u{fffe}\"\nA2 \"Region\"\nA3 \"South\"\n"
        );
        for (col, name) in ["B", "C", "D", "E", "F", "G"].iter().zip(1..) {
            cells += &format!("{col}2 \"A rather long name {name}\"\n{col}3 {name}\n");
        }
        let board = json!({"version": 1, "takeaway": {"ref": "Plan!B1"},
        "filters": [{"cell": "Plan!A1", "label": "Region", "control": "choice",
            "columns": ["Plan!A3:A3"]}],
        "tiles": [
            {"id": "wide", "type": "table", "source": "Plan!A2:G3", "width": 6},
            {"id": "note", "type": "note", "text": {"ref": "Plan!B1"}, "width": 6}
        ]});
        let mut files =
            files(&[("plan", &cells)], json!({"version": 1, "sheets": [{"id": "plan"}]}));
        files.parts.insert("dashboards/plan.json".into(), board);
        let (_, session) = open(&files);
        let measure = |text: &str, _: bool, size: f64| text.chars().count() as f64 * size * 0.6;
        let options = Options {
            theme: Theme::Light,
            most_width: WIDTH,
            most_height: 900.0,
            measure: &measure,
        };
        let out = scene(&session, "plan", None, &options).unwrap();
        let long = "The takeaway is longer than what the picture shows.";
        assert_eq!(out.problems, [long, "Filter Region: `Nrth` is not one of the options."]);
        let notes: Vec<&str> = out.notes.iter().map(|(_, notes)| notes[0].as_str()).collect();
        assert!(notes[0].starts_with("It is wider than its tile."), "{notes:?}");
        assert!(notes[0].ends_with("A rather long name 6."), "{notes:?}");
        assert_eq!(out.left_out, ["note"]);
        let note = scene(&session, "plan", Some("note"), &options).unwrap();
        assert_eq!(note.notes[0].1, ["It is longer than what the picture shows."]);
        assert!(!note.svg.contains('\u{fffe}') && note.height < 950.0);
        assert!(out.svg.contains(">A rather long name 1</text>"));
    }

    #[test]
    fn a_title_wraps_and_its_error_is_not_that_of_a_tile() {
        let draw = |title: Value, only: Option<&str>| {
            let board = json!({"version": 1, "title": title, "tiles": [
                {"id": "one", "type": "kpi", "title": "One", "value": "Plan!A2"}]});
            let cells = "# sheet: Plan\nA1 =1/0\nA2 5\n";
            let mut files =
                files(&[("plan", cells)], json!({"version": 1, "sheets": [{"id": "plan"}]}));
            files.parts.insert("dashboards/plan.json".into(), board);
            let (_, session) = open(&files);
            let measure = |text: &str, _: bool, size: f64| text.chars().count() as f64 * size * 0.6;
            let (theme, most_width) = (Theme::Light, WIDTH);
            let options = Options { theme, most_width, most_height: 900.0, measure: &measure };
            scene(&session, "plan", only, &options).unwrap()
        };
        let short = draw(json!("Trips"), None);
        let long = draw(json!("a title of many words ".repeat(8)), None);
        assert!(long.height > short.height + 30.0 && !long.svg.contains('…'), "{}", long.svg);
        let wrong = draw(json!({"ref": "Plan!A1"}), None);
        assert!(wrong.problems[0].starts_with("The title: "), "{:?}", wrong.problems);
        assert!(wrong.svg.contains(">Plan</text>"));
        let tile = draw(json!({"ref": "Plan!A1"}), Some("one"));
        assert!(tile.problems.is_empty(), "{:?}", tile.problems);
    }

    #[test]
    fn a_comparison_takes_a_second_line() {
        let tiles = json!([{"id": "one", "type": "kpi", "value": "Plan!A4", "width": 3,
            "compare": {"to": "Plan!A2", "label": "against the same month of the last year"}}]);
        let out = draw(tiles, None, 2000.0).unwrap();
        assert!(out.svg.contains("last year</text>"), "{}", out.svg);
    }

    #[test]
    fn a_low_table_ends_with_its_tile() {
        let tiles = json!([{"id": "low", "type": "table", "source": "Plan!A1:A3", "height": 1}]);
        let out = draw(tiles, Some("low"), 900.0).unwrap();
        assert!(out.svg.contains("y=\"54.0\" width=\"552.0\" height=\"10.0\""), "{}", out.svg);
        assert!(out.svg.contains("font-family=\"'Inter', sans-serif\""));
    }

    #[test]
    fn a_low_chart_stays_inside_its_tile() {
        let tiles = json!([{"id": "low", "type": "chart", "chart": "sales", "height": 1}]);
        let chart = json!({"version": 1, "type": "column", "title": "Sales",
            "series": [{"values": "Plan!A2:A4"}, {"values": "Plan!A2:A4"}]});
        let book = json!({"version": 1, "sheets": [{"id": "plan"}]});
        let cells = "# sheet: Plan\nA2 1200\nA3 2400\nA4 900\n";
        let mut files = files(&[("plan", cells)], book);
        files.parts.insert("dashboards/plan.json".into(), json!({"version": 1, "tiles": tiles}));
        files.parts.insert("charts/sales.json".into(), chart);
        let (_, session) = open(&files);
        let measure = |text: &str, _: bool, size: f64| text.chars().count() as f64 * size * 0.6;
        let options = Options {
            theme: Theme::Light,
            most_width: WIDTH,
            most_height: 900.0,
            measure: &measure,
        };
        let out = scene(&session, "plan", Some("low"), &options).unwrap();
        assert!(out.notes[0].1[0].starts_with("The tile is too small for the whole chart."));
        // The tile is 64 high: 12 above, 26 for the title and 16 below.
        assert!(
            out.svg.contains("y=\"54.0\" width=\"") && out.svg.contains("height=\"10.0\"><svg")
        );
    }

    #[test]
    fn a_tile_with_nothing_to_show_says_why() {
        let tiles = json!([
            {"id": "gone", "type": "chart", "chart": "gone"},
            {"id": "note", "type": "note", "text": "First.\n\nSecond."}
        ]);
        let out = draw(tiles, None, 2000.0).unwrap();
        assert!(out.svg.contains(">Second.</text>"));
        assert_eq!(out.notes.len(), 1);
        assert_eq!(out.notes[0].0, "gone");
        assert!(out.svg.contains(&escape(&out.notes[0].1[0])), "{:?}", out.notes);
        let none = draw(json!([]), None, 2000.0).unwrap();
        assert!(none.svg.contains("This dashboard has no tiles yet."));
    }
}
