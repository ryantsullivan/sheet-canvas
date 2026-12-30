# Architecture

sheet-canvas is one process: the shared canvas engine from canvas-design (see
`vendor/canvas-design/engine/ARCHITECTURE.md`) linked with the sheet module. Claude Code starts it over
stdio; it also serves the canvas on 127.0.0.1, where a cloud dev environment can forward the port to
the browser.

```
 Claude's tools ─┐                                     ┌─ grid (canvas and ARIA mirror)
                 ├─ live workbook (yrs) ─ calculation ─┼─ look (PNG, resvg)
 disk, git pull ─┘                                     ├─ .xlsx
                                                       └─ embeds for other canvases
```

## The parts

| Part              | Where                              | What it does                                                                       |
| ----------------- | ---------------------------------- | ---------------------------------------------------------------------------------- |
| Model             | `crates/sheet-model`               | Addresses, values, number formats, the workbook files, the calculation interface   |
| Live workbook     | `crates/sheet-live`                | One shared document, its versions and edits, the values, ranges and names          |
| Kits              | `crates/sheet-kit`, `kits/neutral` | Role styles, formats, chart style and audit rules from a brand kit                 |
| Charts            | `crates/sheet-chart`               | Draws a chart as SVG, with the places a pointer can rest on                        |
| Tracing           | `crates/sheet-trace`               | Which cells read which; explain, trace, find, audit                                |
| What-if           | `crates/sheet-whatif`              | Scenarios side by side, goal seek and sensitivity                                  |
| Data and pivots   | `crates/sheet-data`                | Types of columns, and pivots over rows from anywhere                               |
| Data files        | `crates/sheet-source`              | Reads CSV, TSV, Parquet and Excel files a row at a time                            |
| Calculation       | canvas-design, `engine/crates`     | IronCalc, with a plain API of its own                                              |
| Adapter           | `crates/sheet-calc`                | The calculation interface over canvas-design's `canvas-calc`                       |
| Export            | `crates/sheet-export`              | Native `.xlsx` with tables, charts, rules                                          |
| Import            | `crates/sheet-import`              | An Excel file as a workbook, checked by what Excel saved, and edits made in Excel  |
| For the page      | `crates/sheet-wasm`                | The live workbook and its calculation as WebAssembly                               |
| Module and binary | `crates/sheet-canvas`              | MCP tools, the live workbook, embeds                                               |
| Grid              | `grid/`                            | The canvas-drawn grid, its editor and its ARIA mirror                              |
| Dashboard         | `dashboard/`                       | A sheet shown as filters, tiles and charts; the page shows it in place of the grid |
| Page              | `canvas/`                          | The canvas page around the grid                                                    |
| In a conversation | `canvas/view`                      | The page that an app shows beside Claude's answer                                  |

The page opens at `/?sheet=<path>`. `canvas/src/live` runs `sheet-wasm` as the page's own workbook and carries document updates between it and the engine over the engine's websocket. The demo, and the tests in `canvas/e2e`, use a mock workbook in its place.

## Contract 1: the workbook folder

`docs/FORMAT.md`, with a schema for every JSON file in `schemas/`. The files are the source of truth;
calculated values are a cache.

## Contract 2: the calculation interface

`sheet_model::calc::CalcEngine` is all that the rest of sheet-canvas knows about calculating:

| Operation                  | What it does                                                           |
| -------------------------- | ---------------------------------------------------------------------- |
| `load`                     | Replaces the whole workbook: sheets, cells, names and tables           |
| `set_cells`                | Changes cells, all or none, without calculating                        |
| `recalculate`              | Brings values up to date; reports changed cells and cells it could not |
| `value`, `values`          | Reads a cell or a range, once recalculated                             |
| `precedents`, `dependents` | The ranges a cell reads, and the cells that read it, one step away     |
| `shadow`                   | An independent copy to try changes on                                  |
| `preview`                  | Edits a shadow and gives watched cells before and after                |

- The dependency runs one way, from here to the vendored canvas-design. So the IronCalc crate there has
  a plain API that knows nothing of this trait, and a thin adapter, `crates/sheet-calc`, implements
  the trait over it. A different library needs only a different adapter.
- Every call is synchronous. The page paints from its own copy built to WebAssembly (`wasm32-wasip1`), and the local
  engine, which is the authority, runs heavy work on its own threads.
- A cell is a sheet's zero-based position and a one-based row and column, so `A1` is (1, 1).
- Values cross to JavaScript as plain JSON: `null`, a number, a string, a boolean or
  `{ "error": "#N/A" }`. An input is one of those or `{ "formula": "=B4*2" }`.
- A cell the engine cannot calculate holds `#UNSUPPORTED!`, or `#ERROR!` when its formula cannot be read,
  and is listed by `recalculate`. One bad cell never keeps a workbook from opening. A cell that
  depends on itself holds `#CIRC!`. Neither ever shows a stale or made-up number.
- A failure reaches every cell that depends on it, so `IFERROR` or `COUNT` never turns one into a
  number. `recalculate` lists only where it began.
  A circle that an `IFERROR` inside the circle itself hides is not detected.
- `SUBTOTAL` leaves out hidden rows as Excel does: with 101 to 111 those a person hid or whose outline group is closed, and with every
  number those a filter hides. The engine learns of them only from a load, so hiding a row loads the workbook again.
  While any sheet has a hidden row, 101 to 111 over a range that is only known as it runs, such as from
  `OFFSET`, is `#UNSUPPORTED!`.
- Clashes in the files, such as two sheets with one name, are settled before a load (`Book::calc`) and
  reported when the files are read. They never keep the rest from calculating.
- A failure inside the library is an error, and no value is given until the workbook is loaded again. That needs a binary
  built with `panic = "unwind"`.
- Tracing over many steps, explain and audit are ours and sit above the interface, so they do not
  depend on the library. `crates/sheet-trace` reads the formulas itself and builds the graph from them;
  it only takes calculated values as they are.

## Pivots in an exported file

- `crates/sheet-export/src/native.rs` chooses the pivots that become PivotTables. One does when its source
  is a table in the file, no formula, name, rule or chart reads the pivot, and Excel would show the same groups and numbers. A
  PivotTable is no table that formulas can name, and it follows its source only when it is refreshed.
- `pivots.rs` writes the parts from the cells of the source, and refuses a pivot whose cells do not show the
  groups found there. A definition that does not agree with its cache makes Excel repair the file.
- Excel refreshes them when it opens the file. LibreOffice does as well, so `scripts/fidelity.py` compares
  numbers that it worked out from the source by itself.
- `sheet_export::native_pivots` chooses first, on the workbook as it is. `sheet_live::export::for_file_with`
  then leaves those pivots alone and makes tables of formulas of the others: those that something reads, and those
  with filters, months, quarters or years, distinct counts, or `top`.

The other way, `crates/sheet-import/src/pivots.rs` makes pivots of the PivotTables in a file that is imported.
It reads what one asks for, works out that pivot from the values Excel saved, and keeps it only when every
group and number is what the file shows. `sheet_import::read` leaves the cells as they are, since edits are
found by comparing them; `Import::with_pivots` is the step after it, for a new workbook. `filters.rs` has the
same rule for the filters of a table: they come along when they hide the very rows that the file hides.

## Linked data and pivots

A linked source never becomes cells in a file. `sheet-source` hands its rows one at a time to a
`sheet_data::Tally`, which keeps only the groups, so memory follows the size of the summary and not of the
source. Five million rows from a Parquet or a CSV file are summed by group in one to two seconds with
about 12 MB of memory (`cargo run --release -p sheet-source --example big`).

- A `Query` is what a sheet needs from a file, and an `Answer` repeats it. So a page can tell an answer
  to an older question, and never shows its numbers as current.
- A file is found inside the project only, links included.
- A value that does not fit its column is an error, with its row in the answer's notes. An error in a
  column that a filter reads leaves the whole pivot without a result.
- `crates/sheet-live/src/blocks.rs` lays the results over the sheets' own cells, in the page and in the
  engine alike. A pivot over a table is worked out there from the table's values, and again whenever they
  change. An answer from a file comes through the document's `results` map, which is never saved.
- The engine reads the files (`crates/sheet-canvas/src/sources.rs`): before a tool answers, when a page
  changes what is asked, and when a file changes on disk, which it is told of and does not poll for.
- A result that is not there yet, or cannot be there, shows an error in its first cell, and the cells it
  could fill count as unknown. So a formula that reads them shows an error too, and never a sum of
  blanks. The same goes for the first rows of a source that is longer than the sheet shows.
  INDIRECT and OFFSET pick their cells as they run, so they show an error while any cell is unknown.
- Pivots that read what they feed are found from the formulas (`circles.rs`), not by calculating until
  the numbers settle, since that could end differently on two screens.
- A file of its own, such as an .xlsx, can link nothing. `sheet_live::export` gives the workbook as such
  a file can hold it: what is shown becomes ordinary tables, and a pivot that is no PivotTable there becomes formulas
  (`sheet_data::formulas`) when all rows of its source are in the file. The formulas are calculated once,
  and a column whose formulas do not give the pivot's numbers keeps the numbers. What is different in the
  file comes back as sentences for the person. The `export` tool then maps that book, as it would any other.
- A dashboard can be a file of its own too: one HTML page (`canvas/offline`) with the workbook's module
  in it, so its filters and controls calculate as they do in the canvas. `sheet_live::offline` finds the cells that
  follow a filter or a control, which keep their formulas, and the cells that those and the tiles read, which become
  values. Nothing else goes into the file. Before it is written, the dashboard is worked out from those
  cells alone, as it is and with each filter and control set to something else, and compared with the workbook. Where
  a part of the workbook is not enough, as with INDIRECT, all of its cells go along and the tool says so.

## The live workbook

While a workbook is open, one yrs document holds it, and Claude's tools, every page and the files on
disk all write to that document. `crates/sheet-live` has no I/O, so the engine and the page run the same
code.

- **What it holds.** Maps from text to text: a cell is keyed by the hidden ids of its row and column, so
  putting a row in changes no other cell, and two writers collide only on the same cell or field. The
  table at the top of `wire.rs` lists every map.
- **Fill runs stay runs.** A run is one entry. `sheet_model::edit` splits one when an edit touches part of
  it, and never changes a cell outside the edit.
- **Merging.** A change on disk is merged three ways, against what the document and the folder last
  agreed on. Edits to different cells are both kept.
- **Versions.** A `Session` is one process's view: the content, the calculated values and a log of what
  changed. Every reading carries a version such as `4f2a9c1e-17`. A write names the version it is based
  on, and is refused, whole, only when something it touches has changed since.
- **One step.** An edit runs on a copy and is written in one transaction, so it lands whole or not at all,
  and it reports how each watched output moved.
- **What Claude's tools do** is here too, so the page can use it as well. `read.rs` gives capped readings,
  `build.rs` writes, fills, styles and names, and `draw.rs` makes a picture of a range as SVG.
- **What a person does in the page** is `page.rs`: what the grid shows, and typing, filling, moving,
  formatting, rows, columns and sheets. The page has its own copy of the document and its own
  calculation, so a value shows before the change has reached the server. `crates/sheet-wasm` is that as
  WebAssembly.
- **Undo** belongs to the page and takes back the person's own steps, over all sheets. A step is the
  list of entries it changed. Where someone else wrote since, theirs stays.
- **Undoing Claude's changes.** What Claude changes directly is signed in the same transaction, with a number
  in the root map `claude`, which is no part of the files. A page keeps the signed changes that it hears as
  steps, and taking one back is a step of the person's. A suggestion that Claude accepts is signed too; one
  accepted on a page is that person's step already.
- **A small change stays quick**, also in a workbook of a million cells. `following.rs` hears from the
  document which entries changed, and only those are read. The cells and the entries are in shared maps
  (`sheet_model::shared`): a copy costs next to nothing, and comparing two skips the parts that they share.
  The calculation runs only the formulas that a change can reach.
- **What still takes long** in such a workbook is what loads the calculation again: opening it, putting in or
  taking out rows and columns, and hiding a row. `cargo run --release -p sheet-canvas --example million` times
  all of it without a page, and `node scripts/million-page.mjs` times the page in a browser.

| A million cells, 400,000 of them formulas, on a four-core cloud machine | Before | Now    |
| ----------------------------------------------------------------------- | ------ | ------ |
| Claude opens the workbook                                               | 10 s   | 6 s    |
| The page opens                                                          | 15 s   | 9 s    |
| Type a number, in the page: the first time                              | 1.5 s  | 0.8 s  |
| Type a number, in the page: after that                                  | 1.2 s  | 0.2 s  |
| Change a rate that 100,000 formulas read (without a page)               | 1.4 s  | 0.4 s  |
| Save a typed number                                                     | 4 s    | 1 s    |
| Put a row in (without a page)                                           | 9.7 s  | 5.5 s  |
| Goal seek, 30 steps (without a page)                                    | 22 s   | 11 s   |
| Rank 120 inputs, in 300,000 cells (without a page)                      | 14 s   | 3 s    |
| Scroll, in the page                                                     | 60 fps | 60 fps |
| Write the `.xlsx`                                                       | 11 s   | 12 s   |

## Checking a workbook

`check.rs` in `crates/sheet-live` runs the audit of `sheet-trace` for the page and gives each finding with the
cells it is about. The page (`useCheck.ts`) runs it while the **Check** panel is open, and `check.ts` marks the
cells. After a change a workbook that is quick to check is checked again within half a second. In another the
marks go until someone asks, since rows can have moved.
`CitedText.tsx` makes the cells that a text names links, in explanations, findings, suggestions and comments.

## Walkthroughs

`walk.rs` in `crates/sheet-live` holds what `walk_through` shows. The one that shows now is in the root map `walk`,
which is no part of the files, so showing one leaves the workbook and its version as they are, and a page that opens
later finds it there. It holds the ids of the rows and columns of its cells, so they are found again after rows go in,
though not after a cut.
One with a name is also a file in `walkthroughs/`, whose ranges follow in `follow.rs` as those of a chart do.

On the page, `useWalk.ts` says which stop the person is at and `WalkCard.tsx` lights it: a veil over the sheet with
holes in it, which works for cells, charts and tiles alike. `placeCard` in `walk.ts` finds the place for the card that
covers nothing that is lit. How far the person got is kept in their browser, and never in the workbook.

## Suggestions

`suggest.rs` in `crates/sheet-live` keeps a change as a suggestion instead of making it, so any write can
become one.

- **The same change.** `Session::propose` runs what `Session::edit` would run, on a copy of the workbook
  with Claude's open suggestions on it. What came out different is written to `suggestions/<id>.json`, in
  rectangles of cells, and nothing else changes.
- **The impact.** `Session::preview` makes the changes on a shadow copy of the workbook, calculates it, and
  gives the watched outputs before and after, the checks that would start to fail and the cells that would
  start to show an error. With 100,000 cells, 80,000 of them formulas that all move, it takes about 0.4
  seconds.
- **Taking and leaving.** `Session::settle` works on whole suggestions, single changes or a range of cells,
  in one transaction, so one undo brings all of it back. A change is taken only while its cells still hold
  what they held when it was suggested, and only when the sheets, names and formats it uses are there or
  are taken with it. The others stay, each with the reason.
- **When a change is one.** `route.rs` decides, from the workbook's `mode` and `state` and from whether
  Claude is still building the sheet. It asks before anything is written, so the tools hold no rules of
  their own. What others do on such a sheet meanwhile is kept in `theirs.rs`, cell by cell and field by field, and
  a change that would alter any of it is a suggestion. The `listen` hook tells the engine when Claude's turn is
  over, and with that a sheet that others touched is no longer being built.
- **On the page.** `page/review.rs` gives the page the open suggestions and threads, and runs what the
  person decides through the same `settle` as one undo step. `canvas/src/review` draws them: the panel, the
  marks on the grid and the card at a cell. The page calculates the impact itself, and a suggestion can be
  accepted only once its impact is known for the workbook as it is now. It does so in an instance of
  the module beside its own, so that a suggestion the calculation cannot get through stops only that one.
- **Rows, columns, tables and sheets.** What puts in, takes out, moves, sorts or renames them is kept as
  what to do and not as what comes out (`arrange.rs`, `shape.rs`), since every cell after it has another
  address then. It is done to the workbook as it is when it is taken, after the other changes and one by
  one. So it is not on the workbook that Claude's next suggestion starts from: addresses there stay those
  of the workbook.
- **Taking back.** `undo_change` in `back.rs` takes back what Claude did directly, by the version its answer
  gave, the last one first. It keeps what others changed since, as the button on the page does with the
  same code. What a person has built on or approved stays.
- **Many changes from a file.** `run_changes` runs the calls that a script wrote into a file. The shared
  engine reads the file and holds each line to its tool's schema. `many.rs` in `crates/sheet-live` runs the
  lines on a shadow copy, then puts what came out into the workbook at once, through `route.rs` as any other
  tool. So one undo takes it back, and what cannot run leaves nothing behind. Where it waits as a suggestion
  it is one of cells, so a line that would move rows or sheets is refused with the reason.

## What-if

`crates/sheet-whatif` tries values out on shadow copies and answers with small tables. It has no I/O, so
the page can run it too. `scenario.rs` in `crates/sheet-live` reads and writes the scenarios themselves.

- **A scenario** is a copy of the workbook with its values typed in. What it does to checks, errors and
  watched outputs is found the same way as for a suggestion, with `Session::impact`.
- **Goal seek and sensitivity** need up to a few hundred calculations, so they copy only the calculation
  and change only the inputs that vary. A table is spread over up to four threads.
- **Pivots** are worked out between rounds of the calculation. When an input that varies can reach one,
  each try is a whole copy of the workbook instead, which is slower. A pivot over a data file whose
  filter reads such an input shows `#GETTING_DATA`, since files are read for the workbook as it stands.
- **Goal seek** steps out from the present value to both sides, closes in on the first crossing, and looks
  closer where the output turns back short of the goal.
- **The workbook stays free.** The tools copy it, let go of it, and then calculate.
- **On the page**, `canvas/src/scenarios` shows the base and the scenarios as columns, and their values
  are typed there as in a cell. `overview.rs` gives the table without calculating, and one scenario at a
  time after that, so the page takes in what is typed between two of them. Numbers of an earlier state
  of the workbook are pale until they are worked out again. Goal seek and the ranking of inputs run
  there as a `Job`, one calculation at a time: a search that pauses starts over with the values it has
  tried in memory, and a change to the workbook ends it.

## Inside another canvas

`crates/sheet-canvas/src/embed.rs` answers the engine's embed contract, so a deck shows a part of a
workbook and draws it again when the workbook changes. The other file keeps the workbook's path and a
view:

- `chart:<id>` is a chart, and `tile:<sheet id>/<tile id>` one tile of a dashboard.
- The name of a sheet with a dashboard is the whole dashboard. It shows with its filters as they are set
  in the workbook, so a slide follows a filter that someone changes there.
- Anything else is what `look` takes as a range: `Plan!A1:D12`, a name, a table or a sheet. A plain range
  stays where it is when rows are added; names, tables, charts and tiles go along.

Cells are drawn without letters, numbers and gridlines, and a column that cuts a number or a label
becomes as wide as it needs. A chart that lies only partly over the cells is left out. What would be
cut, hidden, too small to read or without all of its numbers is refused with a reason, never shown in
part.

The answer has the rows as well when they say all that the picture does, and then an export can make a
table or a chart of its own. A table needs a header row and no colours from rules. A chart may have units,
such as dollars, thousands or percent, labels on every series and a source, which go along as
`nativeChart`. One with highlights, a subtitle or axes of its own stays a picture.

## Inside a conversation

An app that shows pages beside a call (MCP Apps) gets one from `show_workbook`: `canvas/view`, built to
`canvas/dist/conversation.html`. canvas-design has what any canvas needs for it: the engine's `views.rs`, and
`@canvas/design/view`, which talks to the app.

- **It calculates nothing.** Such a frame has no network, and WebAssembly does not run in it. The grid, the
  dashboard and the charts are those of the canvas, over `RemoteBook` in place of the workbook's module.
- **It asks in batches.** While the page draws, `RemoteBook` collects what it lacks and shows the last answers.
  One call of `workbook_view` then asks for all of it, and `crates/sheet-canvas/src/view.rs` answers it at one
  moment of the workbook. An answer that did not change is left out. What does not fit in one answer comes with the
  next.
- **It looks again** every two seconds while someone uses it, every ten after a quiet minute, and not at all
  while it is out of sight.
- **A filter set there is the person's.** `workbook_view_filter` signs it so, and Claude hears of it in
  `changedByOthers`. What the page reads does not count as read by Claude.

`canvas/live/app.ts` stands in for the app in the tests, with the strictest rules an app may set.

## A save that stops halfway

A save can stop between two files. `write_folder` in `crates/sheet-canvas/src/store.rs` makes all texts first, then
writes the sheets, one that gave cells away after the one that got them, then the other files with `workbook.json`
last, and removes files at the end. Cells that move to
another sheet are then in both for a moment, and never in neither. When two sheets
give cells to each other within one save, those of one can still be lost. `tests/saving.rs` stops such saves at each step, with the shared engine's test.

## Comments and requests

`comments.rs` in `crates/sheet-live` holds the threads, and `converse.rs` in `crates/sheet-canvas` the tools
Claude answers them with.

- **Two people at once.** On disk a thread is one file. In the live document each comment is an entry of
  its own, so two answers written at the same moment both stay.
- **What waits for Claude.** A thread waits while it is open, a person has the last word in it, and it
  was addressed to Claude or Claude took part. `get_feedback` reads every workbook of the project, open or not. `await_requests`
  returns as soon as one comes, and never gives a request out twice.
  `reply` refuses, with what is new, when a person wrote in the thread after Claude read it.
- **On the page.** A person comments on a selection, or asks Claude about it, which is a comment that is
  addressed to Claude. Comments are not part of undo, since somebody may have read them.
- **Hooks.** `hooks/hooks.json` starts `scripts/sheet-canvas-engine` with `hook <event>`, which runs `hooks.rs`. At the start of a session and with each
  prompt it tells Claude which workbooks have requests, once for each, and never what they say. After an
  edit to a workbook's file it tells what no longer reads.
- **Waking Claude.** While a workbook is open, the engine keeps `sessions/<pid>.json` in the person's own state
  folder, since the project's files may come from someone else: which
  Claude process started it, and which requests from its own page wait for an answer, and whether Claude has read them (`listen.rs`).
  Those that it has read are not told of again at the next prompt.
  The hook `listen` runs in the background of the session, waits for one, and ends with code 2, which
  wakes the session even when it is idle. It names the thread, never what it asks. A request wakes
  Claude once, and up to twice more when the turn failed. One that Claude had read before the
  person went on, or before a turn ended well, does not come back, since the person may have stopped it. When the person interrupts a turn before
  Claude has used one of the plugin's tools, no listener may be left until Claude has been idle for a while or
  the next prompt comes. One that
  `await_requests` waits for wakes nobody, since that call hands it out. A comment that came with a file, such as
  from a pull, wakes nobody: it is told of at the next prompt.
