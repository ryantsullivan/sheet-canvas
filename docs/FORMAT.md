# The workbook folder

A workbook is a folder of small text files whose name ends in `.sheet`. The files hold formulas and
typed values; calculated values are a cache and never part of the source. `.xlsx` is an export.

```
plans/bike-share.sheet/
  workbook.json          name, sheet order, named cells, watched outputs, kit
  sheets/<id>.cells      one file per sheet, one line per cell
  sheets/<id>.json       optional: widths, frozen panes, merges, validation, conditional formats
  styles.json            optional: number formats and named direct formatting
  tables/<id>.json       structured tables over ranges
  charts/<id>.json       charts bound to ranges
  dashboards/<id>.json   how the sheet with this id shows as a dashboard
  data/<id>.json         data files of the project that the workbook reads
  pivots/<id>.json       summaries of a table or of a linked data file
  scenarios/<id>.json    named sets of input overrides
  walkthroughs/<id>.json stops that show a person round the workbook
  comments/<id>.json     one file per comment thread
  suggestions/<id>.json  changes that wait to be taken or left, one file per suggestion
  publish/<name>.json    ranges published for other canvases (sheet-range.v1)
  publish/<name>.csv     optional: the same values as CSV
```

Every JSON file but the published ranges starts with `"version": 1`. Each kind has a schema in
[`schemas/`](../schemas), and
[`examples/bike-share.sheet`](../examples/bike-share.sheet) and
[`examples/harbour-kayaks.sheet`](../examples/harbour-kayaks.sheet), which has a dashboard, use all of
them. [`examples/lake-hire.sheet`](../examples/lake-hire.sheet) has a dashboard with controls and presets.
[`examples/flower-stand.sheet`](../examples/flower-stand.sheet) has small charts and a waterfall.

## Rules for every file

- An id is the file's name without its extension: lowercase letters, digits and hyphens, starting
  with a letter or digit, at most 64 characters. It never changes, so renaming a sheet or a chart
  does not move its file.
- Files are UTF-8 with `\n` line ends and a final newline; a file that has `\r\n` keeps it.
- JSON is indented by two spaces. An object or a list that fits in 100 characters is one line,
  unless it holds several objects or is a list of several lists. Those get a line each.
- The schemas are strict, so a typo is caught. The reader is not: a field it does not know is
  kept, and a line, a rule or a file it does not know is kept and reported.
- A file that cannot be read at all is reported and never written over or removed. Only a
  `workbook.json` that cannot be read keeps the workbook from opening.
- A file is rewritten only when something in it changed. In a `.cells` file, lines that did not change
  then keep their exact text, however they were typed.
- Ranges in JSON files are written with their sheet's name, as in a formula: `Plan!B4:D4`, or
  `'Unit costs'!B4`. A `$` is allowed and changes nothing. When rows or columns move, or a sheet is
  renamed, the engine updates them along with the formulas.

## Cells: `sheets/<id>.cells`

```
# sheet: Plan
# rows: r1..r9
# cols: c1..c4
A2   "Bikes in service"  @label
B2   =BikesStart  @link fmt:integer
C2   =B2+BikesAdded  @calc fmt:integer fill:C2:D2
A9   "Costs tie to profit"  @label
B9   =ROUND(B8-(B4-B5-B6),2)=0  @check fill:B9:D9
```

### Header

The file starts with header lines, `# key: value`.

- `sheet` (required) is the sheet's name, which formulas use. Names follow Excel's rules: 1 to 31
  characters, none of `: \ / ? * [ ]`, no apostrophe at either end, and unique in the workbook
  whatever the case. A name that starts with `"`, or starts or ends with a space, is written as a JSON
  string.
- `rows` and `cols` list the hidden ids of the rows and columns, in order. Comments and suggestions
  point at these ids, so they stay with their cell when rows are inserted, sorted or moved. `r1..r9`
  is a run. After a row is inserted below the fourth, the line reads `r1..r4 r10 r5..r9`.
  - An id is `r` or `c` and up to 12 lowercase letters and digits. Only ids that are a plain number
    after the first letter can form runs.
  - A sheet that is longer or wider than its list gets the next free numbers, so a file can be
    written by hand without these lines.
  - Ids are never used twice. When the highest number was deleted, `next=` at the end keeps its
    place: `r1..r8 next=r10`.
  - A writer that cannot see everyone else's edits, such as a page that is offline, makes up a random
    id with at least one letter, so two writers never pick the same one.

### Cell lines

Each line is one cell: its address, its content, then its attributes.

```
<address> <content>  <attributes>
```

One or more spaces follow the address. **Two or more spaces** separate the content from the
attributes, and single spaces separate attributes. Lines are sorted by row, then by column. An
address appears once.

| Content         | Written as                                                                                     |
| --------------- | ---------------------------------------------------------------------------------------------- |
| Number          | `400`, `-2.5`, `1.2e9`. Always with a point, never with separators, a currency or a percent    |
| Text            | `"Bikes in service"`, with JSON's escapes                                                      |
| Text with looks | `md"**Late**: [invoice](https://tea.example/7)"`, see [below](#words-with-a-look-of-their-own) |
| True or false   | `TRUE`, `FALSE`                                                                                |
| Date            | `2027-01-31`, or `2027-01-31T09:30:00` with a time. Never a time zone                          |
| Error           | `#N/A`, `#REF!` and the others Excel can hold as a value                                       |
| Formula         | `=B4*(1+Growth)`                                                                               |
| Escaped formula | `f"=A1&\"\\n\""`: the formula as a JSON string, for one that would not read back from one line |
| Nothing         | `blank`, for a cell that only has a style, or a gap in a fill run                              |

Dates are calculated as Excel's day numbers (the 1900 system). The earliest is 1900-03-01, since
Excel counts a day before that which never existed.

Formulas are Excel's, in English, with commas between arguments and without the `_xlfn.` prefixes
found inside `.xlsx` files. The attributes start at the first two spaces that are outside text,
quoted sheet names and square brackets, when everything after them reads as attributes. A formula
that this rule would cut short, or that holds a line break, is written escaped.

| Attribute        | Meaning                                                                                                    |
| ---------------- | ---------------------------------------------------------------------------------------------------------- |
| `@<role>`        | The style role: `input`, `calc`, `output`, `link`, `check`, `label`, `header` or `total`. The kit draws it |
| `fmt:<format>`   | A number format: a built-in name or one from `styles.json`                                                 |
| `link:<address>` | Where the cell leads: `https:`, `http:` or `mailto:`, or `#Plan!B4` for a place in the workbook            |
| `style:<style>`  | Direct formatting from `styles.json`, on top of the role                                                   |
| `fill:<range>`   | The cell is filled over the range, which starts at this cell                                               |

They are written in that order, each at most once.

The roles say what a cell is for. `input` is a value a person may change. `calc` is a formula. `link`
is a formula that only brings a value from elsewhere. `output` is a result the workbook exists to give.
`check` is a formula that is `TRUE` when all is well. `total` is a sum of the cells above or beside it.

### Words with a look of their own

`md"…"` holds a text in a small part of Markdown, with JSON's escapes around it. A text without such
words is always written as a plain string.

| Written as               | Means                                                                              |
| ------------------------ | ---------------------------------------------------------------------------------- |
| `**bold**`               | Bold                                                                               |
| `*italic*`               | Italic                                                                             |
| `~~struck~~`             | A line through                                                                     |
| `<u>underlined</u>`      | A line under                                                                       |
| `[words](address)`       | Where the words lead. The address is one that `link:` can have                     |
| `[words]{danger}`        | A color: a token of the kit, or `#rrggbb`                                          |
| `\\` before one of these | The sign itself. The backslash of Markdown is written twice, as in any JSON string |

- What the words have goes over the look of the cell, and never takes from it: in a bold cell, all words
  are bold. So a cell with one plain word is not bold itself, and its other words are.
- The value of the cell is the text without the marks. Formulas, filters and sorting read that.
- Only typed text has such words, never a formula, a number or a date.
- Words that lead somewhere are underlined in the accent color, as a cell with a link is. A cell with a
  `link:` of its own can have words that lead elsewhere.

### Fill runs

A formula filled across a range is stored once, the way a modeller thinks of it. `=B2+BikesAdded`
with `fill:C2:D2` puts `=C2+BikesAdded` in `D2`: references move as they do when a cell is copied in
Excel, and `$` holds them still. Values and `blank` repeat unchanged. The attributes apply to the
whole run. The runs of a sheet cover at most 2,000,000 cells together, counted from the top. A run
that goes past that is not filled. Its first cell shows `#ERROR!`, and so does any formula that reads
one of its cells.

A cell inside the run that differs has its own line, which replaces the run there completely,
attributes included. A gap is a line with `blank`. Audit reports such cells, since they are
often mistakes. Two runs must not overlap; if they do, the one that starts later in the file wins
and check reports it.

### Small charts

A formula that is only `=SPARKLINE(data, [options], [scale])` draws a small chart in its cell. `data` is one row,
column or block of cells. `options` are pairs in braces, as in `{"charttype","column";"highcolor","success"}`:

| Option                                                  | Values                                                        |
| ------------------------------------------------------- | ------------------------------------------------------------- |
| `charttype`                                             | `line` (the default), `column`, `winloss` or `bar`            |
| `color`, `negcolor`, `markercolor`                      | A token of the kit, `#rrggbb` or a plain word such as `red`   |
| `highcolor`, `lowcolor`, `firstcolor`, `lastcolor`      | The same, for one point                                       |
| `linewidth`, `ymin`, `ymax`, `max` (what fills a `bar`) | A number                                                      |
| `empty`                                                 | `gap`, `zero` or `ignore`, for blank cells                    |
| `axis`, `rtl`                                           | `TRUE` for a line at zero, and for the last value on the left |

`scale` is the cells whose lowest and highest number set the ends, so that a column of charts can be compared:
`=SPARKLINE(B2:G2,,$B$2:$G$9)`. A `bar` draws one number, and is full at the highest number of `scale`, at `max` or
at 1. The value of a cell with a bar is its number, and that of the others is an empty text.

### Notes and lines that do not read

Any other line that starts with `#` is a note, and it stays above the cell it was written above. A
line that cannot be read is kept in the same way and reported with its line number. The rest of the
sheet still opens, and a cell whose line cannot be read shows `#ERROR!`. Once
that cell is given a value or cleared, the line becomes a note in the way a second line does.

When an address has two lines, the first counts. The second is set aside as a note,
`# duplicate: B5   2`, and reported until someone deletes it. An attribute that cannot be used, such as
a second role, has no effect and goes when the cell next changes. An id in the header that cannot be
used is reported and replaced, and the ids around it keep their places. What the line said stays as
a note, `# replaced: rows: r1 r1`. A `# rows:` or `# cols:` line
that holds a sentence and not a list is a note.

## `workbook.json`

```json
{
  "version": 1,
  "name": "Bike share: three-year plan",
  "sheets": [{ "id": "inputs" }, { "id": "plan" }],
  "names": [{ "name": "BikesStart", "ref": "Inputs!$B$2" }],
  "watched": ["TotalProfit", "Plan!D8"],
  "kit": { "name": "neutral", "version": "0.1.0" }
}
```

- `sheets` gives the order. `hidden` hides one. A `.cells` file that is not listed opens after the
  others, and check reports it.
- `names` follow Excel's rules, so none can read as a cell address: `Q1`, `FY27` and `R1C1` are all
  refused, whatever the case. They are named cells, ranges, or formulas (`"ref": "=1+Inputs!$B$3"`). `sheet` limits one to a
  single sheet, by id.
- `watched` lists the few outputs that matter, by name or address. A name of one sheet is written with
  its sheet, `Plan!LastProfit`. Every suggestion shows what it does to them.
- `kit` is the brand kit and the version the workbook was built with. Without it the neutral kit is
  used.
- `moves` is another, random number after every cut and paste or renamed table column, and also after
  undoing one. It is not there before the first. It says which open suggestions still name the cells they
  were made for.
- `mode` is how Claude's changes arrive: `auto` (the default: direct while Claude builds a new sheet,
  suggestions once it has content), `suggest` or `direct`. A changed formula on a sheet with content is
  always a suggestion. Formulas that only follow a column to its new name are not changed in this sense.
- `state` is `draft` (the default), `review` or `approved`. In review every change of Claude's is a
  suggestion unless `mode` is `direct`, and once approved Claude changes nothing. Setting a dashboard's
  filter only shows other figures, so it is never a suggestion.

## `sheets/<id>.json`

Everything about a sheet that is not a cell: `columns` and `rows` (size in CSS pixels, `hidden`, and
outline `level`), `freeze`, `merges`, `gridlines`, `print`, `validation` and `conditional`. Ranges here are on
the sheet itself, so they carry no sheet name. Where two conditional
formats set the same thing for a cell, the first in the list wins, as in Excel.

Lines side by side with a `level` of 1 to 7 are one group, and those at level 2 are in a group of
level 1 too. `collapsed` on any line of a group, at the group's own level, closes the whole group and
hides what is in it. A column with `auto` got its size from what it shows or the numbers typed in it, and grows for longer
ones until someone sizes it. A row without a size grows with its text, by its line breaks, wrapping and text size,
and nothing about that is saved. `hidden` is separate: it stays when the group opens. No two entries of `rows`, or
of `columns`, cover the same line. `filtered` marks a row that a table's filter hides. `SUBTOTAL` leaves out
the rows that a filter, `hidden` or a closed group hides.

In `validation`, a `list` can give its choices `colors`, by their text: `{ "Done": "green" }`. The cell then
shows its words on that color, which is `gray`, `red`, `orange`, `yellow`, `green`, `teal`, `blue`, `purple` or
`pink`. The type `checkbox` takes `TRUE` and `FALSE` and shows a box to tick, also in an empty cell, which
stays empty until someone ticks it.

`print` says what goes on paper: `areas` are the ranges to print, each from a page of its own, and
`rows` (`1:2`) and `columns` (`A:B`) come back on every page. Without `areas` all of the sheet is
printed, and without `rows` the frozen rows come back.

## `styles.json`

`formats` names number formats by their Excel code. `styles` names direct formatting for `style:`.
Colours are kit token names such as `accent`, or `#rrggbb`. A format named here replaces the built-in
of the same name:

| Name       | Code       | Name        | Code               |
| ---------- | ---------- | ----------- | ------------------ |
| `general`  | `General`  | `currency0` | `$#,##0`           |
| `integer`  | `#,##0`    | `currency2` | `$#,##0.00`        |
| `decimal1` | `#,##0.0`  | `date`      | `yyyy-mm-dd`       |
| `decimal2` | `#,##0.00` | `month`     | `mmm yyyy`         |
| `percent0` | `0%`       | `year`      | `0`                |
| `percent1` | `0.0%`     | `datetime`  | `yyyy-mm-dd hh:mm` |
| `multiple` | `0.0"x"`   | `text`      | `@`                |

A date without a format shows as `date`, or as `datetime` when it has a time.

## Tables, charts and scenarios

- **A table** covers a range with one header row, and a totals row when `totals` is true. `columns`
  gives the names in order, which match the header cells. `name` is what formulas use:
  `Stations[Bikes]`. With `banded`, every other row is shaded. The cells themselves, formulas included, stay in the `.cells` file.
  `filters` choose the rows that show, each by the `value` of one `column`, as a pivot's do but without
  `ref`. A text finds the same text in any letter case, `""` finds empty cells and `"#N/A"` that error. The
  rows that they hide are `filtered` in the sheet's file. As in Excel, this is worked out when a filter is
  set, not each time a number changes.
- **A chart** names the ranges it draws and never holds their values. `place` is its sheet, top left
  cell and size in pixels; a chart that only dashboards show has none. A series' `name` is text, or `{ "ref": "Plan!A4" }` to read it from a cell.
  Scatter charts give each series its own `x`; the others share `categories`. What a linked source or a
  pivot shows is named instead, such as `RidesByMonth[Casual]`, since its cells are more or fewer with
  its rows. In a pie, `slices` of the series colors single slices, by their place: `{ "2": "chart-3" }`. A `waterfall` has one series
  that leads from one total to the next: `totals` lists the cells of `values` that hold a total, such as
  `["Plan!B2", "Plan!B9"]`, and every other value is a step up or down from the level before it. `good` is `down` where
  a rise is bad, as for costs. In a `column`, `bar` or `combo` chart, `good` colors the columns of a series by their
  sign: `up` makes those from zero up green and those below red, and `down` the other way around. It takes the place
  of `color`. Totals follow their cells when rows move. A dashboard's `trend` and `options` can be written so too.
- **A scenario** changes inputs without touching the sheets. Each override names one cell, by its
  defined name or its address, and gives it a value. With an address, `id` holds the sheet, row and column
  ids of the cell, such as `inputs/r4/c2`. It goes before `ref`, so the override follows its cell when rows
  move; leave it out when you write one by hand, and for a cell past the last row or column in use. When the cell is deleted, `ref` becomes `#REF!`. For the value, a date is written `{ "date": "2027-07-01" }`. The
  cell must not hold a formula, and no cell has two overrides. A scenario that breaks either rule or lost a cell is kept
  and reported, and not calculated. `Base` is the workbook itself, so no scenario has that name. `order` is its place among the
  scenarios; those without one come first, by the names of their files.

## Dashboards: `dashboards/<id>.json`

A dashboard is another way to see a sheet. It has the sheet's id, and the sheet's cells hold what the
dashboard needs: the values of filters and controls, and the formulas behind each tile. So every number on it is a
cell that can be explained, and the calculation is the workbook's own.

```json
{
  "version": 1,
  "title": "Kayak trips 2026",
  "takeaway": { "ref": "Dashboard!B9" },
  "filters": [{ "cell": "Dashboard!B1", "control": "choice", "columns": ["Trips[Region]"] }],
  "controls": [
    {
      "cell": "Dashboard!B5",
      "control": "slider",
      "min": 0,
      "max": 0.2,
      "step": 0.01,
      "start": 0.05
    }
  ],
  "tiles": [
    { "id": "revenue", "type": "kpi", "title": "Revenue", "value": "Dashboard!B12", "width": 4 },
    { "id": "by-month", "type": "chart", "chart": "revenue-by-month", "width": 8 }
  ]
}
```

- `title`, `subtitle`, `takeaway`, `label` and a note's `text` are words, or `{ "ref": "Dashboard!B9" }`
  to read them from a cell. Without a `title` a dashboard shows its sheet's name.
- **Layout.** Tiles are in reading order and flow into a grid of 12 columns, so there are no positions
  to keep right. `width` counts columns and `height` counts rows of 64 pixels with 16 between them.
  Without them a tile has the size of its kind:

  | Kind    | Width | Height                    |
  | ------- | ----- | ------------------------- |
  | `kpi`   | 3     | 2                         |
  | `chart` | 6     | 5                         |
  | `table` | 6     | 5                         |
  | `note`  | 12    | as much as its words need |

- **A filter** is an input cell with a control. Formulas read the cell, as they read any other.
  - `choice` writes one of the values in its first column, or of the cells in `options`. `All` stands for
    no choice, so a formula turns it into a condition that every row meets, blanks and numbers too:
    `IF(B1="All","<>All",B1)`.
  - `dates` writes the first day into `cell` and the last into `to`. An empty cell leaves that end open, and
    a condition such as `"<="&B3` is never met by a blank. So formulas read the days through
    `IF(B2="",0,B2)` and `IF(B3="",DATE(9999,12,31),B3+1)`, best each in a cell of its own, with `>=` and
    `<`: the last day counts in full.
    A row without a date meets neither condition, while a table shows it when both ends are open. Where
    there are such rows, add them: `+IF(AND(B2="",B3=""),SUMIFS(Trips[Revenue],Trips[Month],""),0)`.
  - `toggle` writes `TRUE` or `FALSE`.
  - `columns` names the table columns that the filter is about. Table tiles show only the rows of those
    tables that match.
- **A control** is an input cell too, for an assumption that people try other values of. It writes `cell`,
  which must not hold a formula, and one cell has one filter or control.
  - `slider` and `number` write a number from `min` to `max`, and a slider needs both. With `step`, only whole
    steps from `min` fit, or from 0 where there is no `min`, and `max` itself always does. Without it any number
    between the ends fits, and the page picks steps of a fair size. Numbers are as the cell holds them, so 8% is
    `0.08`; the page shows them in the cell's format.
  - `choice` writes one of its `options`: a list of values, or the cells that hold them.
  - `toggle` writes `TRUE` or `FALSE`.
  - `start` is what Reset puts back. When it is left out, whatever the cell holds as someone first uses the
    control is written here.
- **Presets** are the workbook's scenarios whose inputs all have a control on this dashboard, so they need no
  field. A preset sets its inputs and puts every other control back to its start. One with a value that a
  control does not take is shown and says why it cannot be used.
- **Tiles.** `kpi` shows one cell. `compare` sets it beside another, as a change in percent (the
  default), as the `change` itself or as the other `value`. `good` says which way is good, `up` or
  `down`; without it a change has no colour. `trend` is a row or a column of numbers, oldest first.
  `chart` shows a chart by its id. `table` shows a table, a name or a range whose first row is its
  header; sorting there never moves cells. `note` holds words.
- A tile's `id` is its own within the dashboard. A tile, a filter or a control that this version cannot
  read is kept and reported.

## Linked data: `data/<id>.json`

A linked source is a CSV, TSV, Parquet or Excel file of the project. Its rows stay in that file, and
the workbook holds only how to read them, so a source of millions of rows adds a few lines here.

- `name` is what formulas and pivots call it. `source.path` starts at the root of the project and never
  leaves it. A CSV file can have its `delimiter`, `decimal` mark and the rows to `skip` above its header.
- `columns` gives the columns the workbook reads, each with a `type`: `number`, `text`, `boolean` or
  `date`. `from` is the column's name in the file when that differs. `order` says whether `03/04/2027` is
  the third of April (`dmy`) or the fourth of March (`mdy`). A column of the file that is not listed is
  not read.
- `empty` lists texts that stand for an empty value, such as `n/a`.
- `confirmed` is true once a person has agreed to the types. Until then every reading of the source
  says that nobody has.
- `at` is the cell its header starts at. Without it no sheet shows the rows, and pivots still read them
  all. `rows` limits how many a sheet shows.

A value that does not fit its column's type is an error in its place, never a guess.

## Pivots: `pivots/<id>.json`

A pivot sums up a table or a linked source, every row of it, and shows the result on a sheet.

- `source` is the name of the table or linked source. `at` is the cell its header starts at.
- `rows` and `columns` are the fields to group by. A date can be grouped `by` `day`, `week`, `month`,
  `quarter` or `year`. `label` gives a field another header.
- `values` says what to work out, `as` a `sum`, `count`, `distinct` count, `average`, `min`, `max` or
  `share` of the whole. A `count` without a column counts rows. `label` is its header; without one it is
  the column's name for a sum, and `Average of Rides` and so on for the others. A pivot without rows and columns is one
  line for everything.
- `filters` choose the source's rows. `value` is a number, a text, a boolean or a date; a list, to match
  any of them; or `{ "ref": "Summary!B1" }` for what a cell holds. A cell that is empty turns its filter
  off, or leaves that end of a `between` open. A date without a time means the whole day.
- `totals` adds a row, and with `columns` a column, for everything together. `sort` orders the rows `by` a
  value's header. `top` keeps that many rows and puts the others together in one named Other.

Texts that differ only in capitals are one group, as in Excel. An empty value is a group named
`(blank)`. Groups are in order: numbers and dates, then texts.

Neither writes its rows to the `.cells` files. They are results, like the values of formulas: one header
row with a different name for each column, then the rows. Both can be used as a table by `name`, as in
`RidesByMonth[Member]`.

## Walkthroughs: `walkthroughs/<id>.json`

```json
{
  "version": 1,
  "name": "How profit comes about",
  "stops": [
    { "at": ["Inputs!A2:B4"], "say": "It starts with the [fleet](Inputs!B2)." },
    { "at": ["tile:dashboard/margin"], "say": "This is what is left." }
  ]
}
```

A walkthrough has 1 to 30 stops. Each lights up what `at` lists, and shows what `say` says on a card.

- `at` holds 1 to 12 places that are all on one sheet: ranges, names, tables and their columns
  (`Stations[Bikes]`), `chart:<id>`, or `tile:<sheet id>/<tile id>`. A stop has tiles or cells, not both.
- `say` is plain text. `[words](Plan!B4)` shows the value that the cell has now beside the words. A range
  of several cells has no value and is only a link.
- Ranges in both follow their cells. Words whose cells were deleted stay as words. A stop that has
  nothing left to light goes, and a walkthrough goes with its last stop.
- A walkthrough without a name is not kept in the workbook. The page shows it until another takes its place.

## Comments

One file per thread. `anchors` names each range the thread is on by sheet id and by the row and column
ids of its corners. `a1` and `formula` record what was there when the thread began, as a
fallback if those ids are gone. `toClaude` marks a comment sent with Ask AI. Times are UTC.
An author's `kind` is `person` or `claude`. What Claude writes has the name `AI`. Older files have `Claude` there,
which is shown as AI too, and `@claude` in a comment still asks it, as `@ai` does.

## Suggestions

A suggestion holds changes that are not made yet. Its file goes once every change in it is taken or
left. `reason` is one plain line, and suggestions made for one request share a `batch`.

```json
{
  "kind": "cells",
  "sheet": "inputs",
  "range": "B4",
  "before": ["B4 3.5  @input fmt:decimal1"],
  "after": ["B4 3  @input fmt:decimal1"]
}
```

- `before` and `after` of a `cells` change are lines of a `.cells` file, for the cells of `range` and no
  others. A change is taken only while those cells still are what `before` says.
- The other kinds are `sheet` (a new sheet, after the others), `name` (a defined name), `file` (another
  file of the folder, such as a chart), `style` (an entry of `styles.json`), `watched` (whether an output
  is watched, `true` or `false` before and after) and `workbook` (another field of `workbook.json`).
  Without `before` the thing is new, and without `after` it goes. A new number format or style comes with
  the cells that use it, and is not a change to choose.
- `arrange` holds something to do to a `sheet`, in `edit`, and not what comes out. `do` says what:

  | `do`     | Fields                                | What it does                                                       |
  | -------- | ------------------------------------- | ------------------------------------------------------------------ |
  | `insert` | `lines`, `at`, `count`, maybe `after` | Puts `count` lines before `at`, with the cells of `after`          |
  | `delete` | `lines`, `from`, `to`, `before`       | Takes lines out                                                    |
  | `move`   | `lines`, `from`, `to`, `at`           | Moves lines in front of `at`                                       |
  | `sort`   | `range`, `by`, maybe `table`          | Puts the rows of `range`, or of a table, in another order          |
  | `table`  | `table`, `name`, `range`, `to`        | Changes a table's name, range, totals or shading, or takes it away |
  | `rename` | `before`, `after`                     | Gives the sheet another name                                       |
  | `place`  | `to`                                  | Gives it another place among the sheets                            |
  | `hide`   | `hidden`                              | Hides or shows it                                                  |
  | `remove` | `before`                              | Takes it away                                                      |

  `lines` is `rows` or `columns`, both counted from 1. `before` holds the cells that go, and the change is
  only made while they are still the same. These changes are made after the others of the suggestion, in
  their order. `examples/tea-stall.sheet` has most of them.

- `frame` gives each sheet that the changes name as it was when they were written: its name, and the
  `rows` and `cols` of its header, as far as the sheet went. Through those ids, a suggestion keeps to its
  cells when rows or columns move, and its formulas read what they read.
- `names` lists the defined names and tables that the changes use. A name that is called, as one for a
  `LAMBDA` is, has `()` after it. A change waits until those it uses are in the workbook, and so it does
  for a sheet or a format.
- `moves` is what `workbook.json` had when the suggestion was made. Once it has another number, cells may
  have gone elsewhere, and a change that writes a formula or a reference, or fills an empty cell, cannot
  be taken.

## Published ranges: `sheet-range.v1`

A published range is how another canvas reads numbers from a workbook. It holds values, not
formulas, so the reader needs no calculation engine.

- `rows` holds the values, row by row, without the header. Each row has one value per column. A value
  is `null`, a number, a string, a boolean, `{ "date": "2027-01-01" }` or `{ "error": "#N/A" }`.
- `columns` names each column, gives the `type` of its values (`number`, `text`, `boolean`, `date` or
  `mixed`) and its Excel number format. `formats` gives single cells a format of
  their own and has the same shape as `rows`, with `null` where the column's applies.
- `source` is the workbook's path in the project, the range, and `hash`, which changes whenever the
  published content could have. Readers compare it for equality and nothing more. `commit` is the git
  commit that last changed the workbook, when it had no other changes. `publish/` itself does not count, and a workbook with
  linked data files has none, as those can change without it.

`publish_range` writes these files. They are copies: the numbers stay as they were until someone
publishes the range again under the same name, and a file whose content is the same is not written again.
Hidden rows and columns are left out. A column without a name in the header is called by its letter. A
date with a time is `{ "date": "2027-01-01T08:30:00" }`, and a time or a duration by itself a number.
The CSV beside it is for readers without JSON: full numbers, dates as `2027-01-01`, `TRUE` and `FALSE`,
and errors by their code.

This format is a contract with other canvases. A change that an existing reader would misread is a new
version, `sheet-range.v2`, never an edit to this one.

## Runtime state

`.sheet-canvas/` at the project root holds calculated values, the lock file and other state. It is
git-ignored and can be deleted at any time.
