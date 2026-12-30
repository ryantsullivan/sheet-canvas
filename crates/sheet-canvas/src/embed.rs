//! Parts of a workbook inside another canvas's file: a range or a chart on a slide, drawn again when
//! the workbook changes. The view says which part:
//!
//! - `chart:<id>` is a chart, and `tile:<sheet id>/<tile id>` a tile of a dashboard,
//! - the name of a sheet with a dashboard is that dashboard,
//! - anything else is what `look` takes as a range: `Plan!A1:D12`, a name, a table or a sheet,
//! - without a view, it is the first sheet that is not hidden.
//!
//! `chart:` and `tile:` go first, as a sheet's name cannot hold a colon. A dashboard has its filters as
//! they are set in the workbook, so a slide follows a filter that someone changes there.
//!
//! Names, tables, charts and tiles go on meaning the same when rows are added. A plain range does not:
//! nothing in the other file moves with the cells.

use std::sync::Arc;

use canvas_engine::embed::{EmbedOption, EmbedRequest, EmbedView, NativeChart};
use canvas_engine::serde_json::{Value, json};
use canvas_engine::{Engine, ToolError, doc_key};
use sheet_chart::{ChartData, Frame, Look, SeriesData};
use sheet_kit::Theme;
use sheet_live::board::{self, Shows, TileView};
use sheet_live::draw::{self, Options};
use sheet_live::{Refused, Session, chart, scene, target};
use sheet_model::files::{Axis, AxisSide, Chart, ChartKind};
use sheet_model::numfmt::{NumberFormat, Unit};
use sheet_model::{CellRange, CellValue};

use crate::kits::Kits;
use crate::tools::{book_kit, book_path, fonts, width};
use crate::{KIND, SheetModule};

/// The least a picture may be scaled to. Smaller, its text is under 5 pixels high.
const LEAST: f64 = 0.4;

/// What was drawn, before it is known which document it came from.
struct Drawn {
    svg: String,
    title: String,
    rows: Option<Vec<Vec<Value>>>,
    chart: Option<String>,
    native_chart: Option<NativeChart>,
}

impl SheetModule {
    pub(crate) async fn draw_embed(
        &self,
        engine: &Arc<Engine>,
        request: &EmbedRequest,
    ) -> Result<EmbedView, ToolError> {
        let path = book_path(&request.src)?;
        let (w, h) = (request.width, request.height);
        if !(w >= 1.0 && h >= 1.0 && w <= 20_000.0 && h <= 20_000.0) {
            return Err(ToolError::new(
                "A part of a workbook needs a frame between 1 and 20,000 pixels.",
            ));
        }
        let theme = match request.theme.as_deref() {
            Some("dark") => Theme::Dark,
            _ => Theme::Light,
        };
        let (search, view) = (self.kits.clone(), request.view.clone());
        let drawn = self.on(engine, &path, move |session, _| {
            let kits = Kits::find(&search);
            let fonts = fonts(book_kit(&kits, session).0);
            let family = session.kit().font.family.clone();
            let measure =
                |text: &str, bold: bool, size: f64| width(&fonts, &family, text, bold, size);
            let options =
                Options { theme, most_width: w / LEAST, most_height: h / LEAST, measure: &measure };
            part(session, view.as_deref(), &options, (w, h)).map_err(|why| {
                // It is written on one line of the frame, which has no room for what to do instead.
                let first = why.0.split_once(". ").map_or(&*why.0, |(first, _)| first);
                ToolError::new(first.trim_end_matches('.'))
            })
        });
        let drawn = drawn.await?;
        Ok(EmbedView {
            svg: drawn.svg,
            title: drawn.title,
            live: vec![doc_key(KIND, &path)],
            rows: drawn.rows,
            chart: drawn.chart,
            native_chart: drawn.native_chart,
            video: None,
            problem: None,
        })
    }

    pub(crate) async fn list_embeds(
        &self,
        engine: &Arc<Engine>,
        src: &str,
    ) -> Result<Vec<EmbedOption>, ToolError> {
        self.on(engine, &book_path(src)?, |session, _| Ok(views(session))).await
    }
}

/// The part of a workbook that a view means, drawn in a frame.
fn part(
    session: &Session,
    view: Option<&str>,
    options: &Options,
    frame: (f64, f64),
) -> Result<Drawn, Refused> {
    let view = view.map(str::trim).filter(|view| !view.is_empty());
    let first = || {
        let open = session.order().iter().find(|id| !session.is_hidden(id));
        let id = open.or(session.order().first());
        id.map(|id| sheet_view(session, id))
            .ok_or_else(|| Refused("This workbook has no sheets yet.".into()))
    };
    let view = match view {
        Some(view) => view.to_string(),
        None => first()?,
    };
    if let Some(id) = view.strip_prefix("chart:") {
        return a_chart(session, id, options.theme, frame);
    }
    let board = match view.strip_prefix("tile:") {
        Some(tile) => {
            let (sheet, tile) = tile.split_once('/').ok_or_else(|| {
                Refused(format!(
                    "`{view}` needs a sheet and a tile, such as tile:dashboard/revenue."
                ))
            })?;
            // The id goes first here, as another sheet can be called what this one's id is.
            let own = session.order().iter().find(|id| *id == sheet).cloned();
            Some((own.map_or_else(|| target::sheet(session, sheet), Ok)?, Some(tile)))
        }
        None => draw::board_meant(session, &view, false).map(|sheet| (sheet, None)),
    };
    if let Some((sheet, tile)) = board {
        let scene = scene::scene(session, &sheet, tile, options)?;
        if !scene.left_out.is_empty() {
            return Err(too_small(&view));
        }
        if let Some(tile) = scene.cut.first() {
            return Err(Refused(format!("The tile `{tile}` is too small for all that is in it")));
        }
        if let Some(why) = scene.problems.first() {
            return Err(Refused(why.clone()));
        }
        let shown = board::board(session, &sheet, &Default::default())?.tiles;
        let mut shown = shown.iter().filter(|own| tile.is_none_or(|tile| own.id == tile));
        if let Some(why) = shown.find_map(|tile| missing_in(session, tile, options.theme)) {
            return Err(why);
        }
        let title = match tile {
            Some(tile) => tile_title(session, &sheet, tile),
            None => None,
        };
        return Ok(Drawn {
            svg: placed(&scene.svg, (scene.width, scene.height), frame)
                .ok_or_else(|| too_small(&view))?,
            title: title.unwrap_or_else(|| named(session, session.sheet_name(&sheet))),
            rows: None,
            chart: None,
            native_chart: None,
        });
    }
    let at = draw::with_ends(session, target::resolve(session, &view)?, &view);
    let picture = draw::cells(session, &at, options);
    // A part of a range would read as all of it.
    if picture.range != at.range {
        return Err(too_small(&view));
    }
    // The line at the end of the cells is all that is left of hidden ones.
    if picture.width <= 1.0 || picture.height <= 1.0 {
        return Err(Refused(format!("{view} is hidden in its workbook")));
    }
    for (id, _) in &picture.charts {
        numbers(session, id, options.theme)?;
    }
    if let Some(id) = picture.bare.first() {
        return Err(Refused(format!("The chart `{id}` is too small on its sheet for its words")));
    }
    if let Some(cell) = picture.narrow.iter().chain(&picture.cut).next() {
        let cell = session.address(&at.sheet, CellRange::cell(*cell));
        return Err(Refused(format!("{cell} has more text than fits: wrap it in a higher row")));
    }
    let svg = placed(&picture.svg, (picture.width, picture.height), frame)
        .ok_or_else(|| too_small(&view))?;
    let words = if picture.charts.is_empty() { draw::words(session, &at) } else { None };
    let rows = words.map(|rows| {
        rows.into_iter().map(|row| row.into_iter().map(Value::from).collect()).collect()
    });
    Ok(Drawn { svg, title: named(session, &view), rows, chart: None, native_chart: None })
}

fn too_small(view: &str) -> Refused {
    Refused(format!("{view} is too large to read here: show less, or enlarge the frame"))
}

/// A picture scaled to a frame and centred in it. None when it would be too small to read.
fn placed(svg: &str, (width, height): (f64, f64), (w, h): (f64, f64)) -> Option<String> {
    let scale = (w / width).min(h / height);
    // A pixel more is the line at the end of the cells.
    if !scale.is_finite() || scale < LEAST * 0.99 {
        return None;
    }
    let (x, y) = ((w - width * scale) / 2.0, (h - height * scale) / 2.0);
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
         viewBox=\"0 0 {w} {h}\"><g transform=\"translate({x:.2} {y:.2}) scale({scale:.4})\">{svg}\
         </g></svg>"
    ))
}

fn a_chart(
    session: &Session,
    id: &str,
    theme: Theme,
    (width, height): (f64, f64),
) -> Result<Drawn, Refused> {
    let (spec, data) = numbers(session, id, theme)?;
    let drawing = chart::picture(session, id, theme, Frame { width, height, whole: true })?;
    if drawing.bare || drawing.width > width + 0.5 || drawing.height > height + 0.5 {
        return Err(too_small(spec.title.as_deref().unwrap_or(id)));
    }
    let native = native(&spec, &data);
    // A chart lies on whatever the other canvas has there, and its words need the sheet's own ground.
    let ground = Look::new(session.kit(), theme).surface;
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\"><rect width=\"{width}\" height=\"{height}\" \
         fill=\"{ground}\"/>{}</svg>",
        drawing.svg
    );
    // Rows say it all only when there is nothing on the numbers and around them.
    let bare =
        |native: &NativeChart| native.units.is_none() && native.source.is_none() && !native.labels;
    Ok(match native {
        Some(native) if bare(&native) => {
            let (chart, rows) = (Some(native.chart), Some(native.rows));
            // The other canvas makes this its heading, so only words of its own.
            let title = drawing.title.unwrap_or_default();
            Drawn { svg, title, rows, chart, native_chart: None }
        }
        native => {
            let native_chart =
                native.map(|native| NativeChart { title: drawing.title.clone(), ..native });
            let title = drawing.title.unwrap_or(drawing.alt);
            Drawn { svg, title, rows: None, chart: None, native_chart }
        }
    })
}

/// A chart and its numbers, or why it does not have them all.
fn numbers(session: &Session, id: &str, theme: Theme) -> Result<(Chart, ChartData), Refused> {
    let spec = chart::spec(session, id)?;
    let (data, problems) = chart::data(session, &spec);
    match problems.into_iter().next().or_else(|| missing(session, &spec, &data, theme)) {
        Some(why) => Err(Refused(why)),
        None => Ok((spec, data)),
    }
}

/// What a chart leaves out of its numbers, if anything. Values past the ends that a person set for an
/// axis do not count: the axis says so.
fn missing(session: &Session, spec: &Chart, data: &ChartData, theme: Theme) -> Option<String> {
    let mut whole = spec.clone();
    let axes = whole.axes.iter_mut();
    let axes = axes.flat_map(|a| [&mut a.category, &mut a.value, &mut a.secondary]);
    for axis in axes.flatten() {
        (axis.min, axis.max) = (None, None);
    }
    let frame = Frame { width: 640.0, height: 400.0, whole: true };
    let drawing = sheet_chart::draw(&whole, data, &Look::new(session.kit(), theme), frame);
    drawing.notes.into_iter().next()
}

/// The same for a tile that is a chart. Other tiles say in the picture what is wrong
/// with them.
fn missing_in(session: &Session, tile: &TileView, theme: Theme) -> Option<Refused> {
    if tile.waiting {
        return Some(Refused("Its values are still being calculated".into()));
    }
    let Shows::Chart { spec: Some(spec), data, .. } = &tile.shows else { return None };
    tile.problem.clone().or_else(|| missing(session, spec, data, theme)).map(Refused)
}

/// A chart as another canvas can make it itself without saying something else. It has no colours, axes
/// or subtitle of its own, so a chart that has those stays a picture.
fn native(spec: &Chart, data: &ChartData) -> Option<NativeChart> {
    let kind = match spec.kind {
        ChartKind::Column => "column",
        ChartKind::ColumnStacked => "stackedColumn",
        ChartKind::ColumnStacked100 => "percentColumn",
        ChartKind::Bar => "bar",
        ChartKind::BarStacked => "stackedBar",
        ChartKind::BarStacked100 => "percentBar",
        ChartKind::Line => "line",
        ChartKind::Pie => "pie",
        ChartKind::Doughnut => "doughnut",
        ChartKind::Area
        | ChartKind::AreaStacked
        | ChartKind::Combo
        | ChartKind::Scatter
        | ChartKind::Waterfall => {
            return None;
        }
    };
    let own_look = spec.series.iter().any(|series| {
        !series.highlight.is_empty()
            || series.color.is_some()
            || series.good.is_some()
            || series.axis == Some(AxisSide::Secondary)
    });
    // Dates have a format, and a line keeps them their distance apart.
    let dates = data.categories.iter().any(|category| category.date);
    if own_look || dates || spec.subtitle.is_some() {
        return None;
    }
    let shares = kind.starts_with("percent");
    let unit = unit(spec, data, shares)?;
    let labels = spec.series.iter().any(|series| series.labels);
    if labels {
        // A label can be the share instead of the value, or be on some series only.
        let shares = shares || matches!(kind, "pie" | "doughnut");
        if shares || !spec.series.iter().all(|series| series.labels) {
            return None;
        }
    }
    // Blank cells at the end are room to grow into, which the picture leaves out too.
    let filled = |series: &SeriesData| {
        series.values.iter().rposition(|value| *value != CellValue::Blank).map(|last| last + 1)
    };
    let long = data.series.iter().filter_map(filled).max()?;
    if data.categories.len() < long {
        return None;
    }
    let names = data.series.iter().enumerate().map(|(at, series)| match &*series.name {
        "" => json!(format!("Series {}", at + 1)),
        name => json!(name),
    });
    let mut rows = vec![std::iter::once(json!("")).chain(names).collect::<Vec<_>>()];
    for (at, category) in data.categories.iter().take(long).enumerate() {
        let mut row = vec![json!(category.text)];
        for (series, own) in data.series.iter().zip(&unit.each) {
            row.push(match series.values.get(at) {
                Some(CellValue::Number(value)) => {
                    let shown = moved(*value, unit.places);
                    // The other canvas writes the label, with digits that are hidden here and a plain 0.
                    let hides = (shown - rounded(shown, own.decimals)).abs() > 1e-9;
                    if labels && (hides || own.own_zero && *value == 0.0) {
                        return None;
                    }
                    json!(shown)
                }
                Some(CellValue::Blank) | None => Value::Null,
                Some(_) => return None,
            });
        }
        rows.push(row);
    }
    let units = match (&*unit.before, &*unit.after) {
        ("", "") => None,
        // Words after a sign, such as `$ per ride`.
        (before, after) if !before.is_empty() && after.chars().count() > 2 => {
            Some(format!("{before} {after}"))
        }
        (before, after) => Some(format!("{before}{after}")),
    };
    let source = spec.source.clone().filter(|source| !source.trim().is_empty());
    Some(NativeChart { chart: kind.into(), rows, units, labels, source, ..NativeChart::default() })
}

/// What the numbers of a chart are in.
struct Units {
    before: String,
    after: String,
    places: i32,
    /// How each series writes its numbers beyond that.
    each: Vec<Unit>,
}

/// What the numbers of a chart are in, when all of them and the axis say the same. A chart of `shares`
/// has percentages on its axis, whatever its numbers are in.
fn unit(spec: &Chart, data: &ChartData, shares: bool) -> Option<Units> {
    let mut own = None;
    if let Some(axes) = &spec.axes {
        if axes.category.is_some() || axes.secondary.is_some() {
            return None;
        }
        if let Some(axis) = &axes.value {
            // A chart that is made elsewhere has an axis of its own, which can only have the units.
            let Axis { title: None, min: None, max: None, hidden: false, .. } = axis else {
                return None;
            };
            own = axis.format.as_ref().map(|name| data.formats.get(name));
        }
    }
    let read = |code: Option<&str>| match code {
        Some(code) => NumberFormat::parse(code).ok()?.unit(),
        None => Some(Unit::default()),
    };
    let each = data.series.iter().map(|series| read(series.format.as_deref()));
    let each: Vec<Unit> = each.collect::<Option<_>>()?;
    if shares {
        return own.is_none().then(|| Units {
            before: String::new(),
            after: String::new(),
            places: 0,
            each,
        });
    }
    let Unit { before, after, places, .. } = each.first()?.clone();
    // Without words for it, nobody could tell that these are thousands.
    if places != 0 && after.is_empty() {
        return None;
    }
    let same = |unit: &Unit| unit.before == before && unit.after == after && unit.places == places;
    let axis = match own {
        Some(code) => Some(read(Some(code?))?),
        None => None,
    };
    // Any other text before a number, as in FY27, has no place in the units.
    let sign = before.chars().all(|c| "$€£¥₹".contains(c));
    (sign && each.iter().chain(&axis).all(same)).then_some(Units { before, after, places, each })
}

/// A number with its point moved, without the digits that a multiplication adds.
fn moved(value: f64, places: i32) -> f64 {
    if places == 0 {
        return value;
    }
    let shown = value * 10f64.powi(places);
    format!("{shown:.13e}").parse().unwrap_or(shown)
}

fn rounded(value: f64, decimals: usize) -> f64 {
    format!("{value:.decimals$}").parse().unwrap_or(value)
}

/// A part of the workbook and whose it is, for someone who does not see the picture.
fn named(session: &Session, part: &str) -> String {
    match session.files().book.get("name").and_then(Value::as_str) {
        Some(book) => format!("{part} in {book}"),
        None => part.to_string(),
    }
}

/// The view of a whole sheet. A table or a name that is called the same goes first, unless the sheet's
/// name is in quotes.
fn sheet_view(session: &Session, id: &str) -> String {
    let name = session.sheet_name(id);
    let lower = name.to_lowercase();
    let taken = session.named_tables().iter().any(|table| table.name.to_lowercase() == lower)
        || session.blocks().iter().any(|block| block.name.to_lowercase() == lower)
        || session.names().iter().any(|own| own.name.to_lowercase() == lower);
    if taken { format!("'{}'", name.replace('\'', "''")) } else { target::quoted(name) }
}

fn tile_title(session: &Session, sheet: &str, tile: &str) -> Option<String> {
    let board = board::board(session, sheet, &Default::default()).ok()?;
    let title = board.tiles.into_iter().find(|own| own.id == tile)?.title?.text;
    (!title.trim().is_empty()).then_some(title)
}

/// What can be shown elsewhere: charts and dashboards first, then what has a name, then the sheets.
fn views(session: &Session) -> Vec<EmbedOption> {
    let option = |view: String, title: String| EmbedOption { view, title };
    let mut out = Vec::new();
    for path in session.files().parts.keys() {
        let Some(id) = path.strip_prefix("charts/").and_then(|f| f.strip_suffix(".json")) else {
            continue;
        };
        if let Ok(spec) = chart::spec(session, id) {
            let title = spec.title.unwrap_or_else(|| id.to_string());
            out.push(option(format!("chart:{id}"), title));
        }
    }
    let mut sheets = Vec::new();
    for id in session.order() {
        let name = session.sheet_name(id);
        match board::board(session, id, &Default::default()) {
            Ok(board) if board::has(session, id) => {
                out.push(option(sheet_view(session, id), format!("{name}, the dashboard")));
                for tile in board.tiles {
                    let title = tile.title.map(|title| title.text).filter(|t| !t.trim().is_empty());
                    let title = title.unwrap_or_else(|| tile.id.clone());
                    out.push(option(format!("tile:{id}/{}", tile.id), format!("{name}: {title}")));
                }
            }
            _ if !session.is_hidden(id) => {
                sheets.push(option(sheet_view(session, id), name.to_string()));
            }
            _ => {}
        }
    }
    let tables = session.named_tables().into_iter();
    out.extend(tables.map(|table| option(table.name.clone(), table.name)));
    for name in session.names() {
        let view = match &name.sheet {
            Some(id) if !session.order().contains(id) => continue,
            Some(id) => format!("{}!{}", target::quoted(session.sheet_name(id)), name.name),
            None => name.name.clone(),
        };
        // A name can also stand for a formula, which has no cells to show.
        if target::resolve(session, &view).is_ok() {
            out.push(option(view.clone(), view));
        }
    }
    out.extend(sheets);
    out
}
