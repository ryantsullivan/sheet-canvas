# Kits for sheets

A brand kit is a separate plugin, installed beside sheet-canvas. The kit format, and how kits are
found, are in `vendor/canvas-design/docs/KITS.md`. This page describes the part that is only for
sheets: the **sheet add-on**. Everything in it is optional, and so is the add-on itself.

```
acme-brand/kit/
  kit.json                 "canvases": { "sheet": "canvases/sheet" }
  tokens/                  colours and fonts for every canvas
  canvases/sheet/
    sheet.json             styles, formats, charts and rules
    reviewer.md            the checklist for the model-auditor agent
    template.xlsx          the theme that exports start from
    fonts/                 .ttf files for pictures of cells
```

The neutral kit in [`kits/neutral`](../kits/neutral) ships with the plugin and is a complete example.
`crates/sheet-kit` reads add-ons, and [`schemas/kit-sheet.schema.json`](../schemas/kit-sheet.schema.json)
is their schema.

`list_kits` shows the kits sheet-canvas found. To use a kit that is not installed, or to work on one, set
`SHEET_CANVAS_KIT_PATH` to its folder. A workbook names its kit and version in `workbook.json`; when that
kit is not installed, the workbook is shown with the neutral one and its setting is left alone.

A kit changes how a workbook looks, never what it calculates, and never the canvas around the grid.

## `sheet.json`

```json
{
  "version": 1,
  "font": {
    "family": "Brand Sans",
    "excel": "Arial",
    "size": 10,
    "files": ["fonts/brand-sans.ttf"]
  },
  "roles": {
    "input": { "color": "accent", "fill": "accent-soft" },
    "total": { "bold": true, "border": { "top": { "line": "thin", "color": "text-muted" } } }
  },
  "failedCheck": { "bold": true, "color": "danger" },
  "formats": { "currency0": "$#,##0;($#,##0)" },
  "charts": { "palette": ["chart-1", "chart-2"], "gridlines": false },
  "rules": { "hard-coded-number": "error", "unused-input": "off" },
  "template": "template.xlsx",
  "reviewer": "reviewer.md"
}
```

Colours are the names of kit tokens, such as `accent`, or `#rrggbb`. Prefer names: they have a value
for the light and the dark theme, while a fixed colour stays the same in both. An `.xlsx` always
takes the light values.

### `font`

| Field    | What it is                                                                                   |
| -------- | -------------------------------------------------------------------------------------------- |
| `family` | The font the canvas draws cells in. Without it, the kit's `font.sans`                        |
| `excel`  | The font written into `.xlsx`. Choose one that the people who open the file have             |
| `size`   | Points                                                                                       |
| `files`  | `.ttf` files of `family`, regular and bold, so that a picture of a range looks like the page |

Only bundle fonts whose licence allows it, with the licence beside them.

### `roles` and `failedCheck`

`roles` gives a style to any of `input`, `calc`, `output`, `link`, `check`, `label`, `header` and
`total`. A style has the same fields as one in a workbook's `styles.json`. `failedCheck` goes on top
of `check` when the check does not hold.

A role in `sheet.json` is used exactly as written, so list everything it needs. Text needs a contrast
of 4.5:1 on its fill in both themes. The kit still loads when it falls short, with a note.

### `formats`

Excel number format codes by name. A name from the built-in list in [FORMAT.md](FORMAT.md) replaces
that format, and a new name can be used after `fmt:`. A workbook's own `styles.json` has the last word.

### `charts`

| Field                | What it is                                                                       |
| -------------------- | -------------------------------------------------------------------------------- |
| `palette`            | The series colours, in order                                                     |
| `highlight`, `muted` | A point that stands out, and the points beside it                                |
| `text`, `size`       | Labels, axis titles and the legend: their colour, and their size in points       |
| `title`              | `bold`, `size` and `color`                                                       |
| `axis`, `gridlines`  | Line colours. `false` draws no gridlines                                         |
| `lineWidth`          | Points                                                                           |
| `gap`                | The gap between groups of columns, as a percentage of a column's width, 0 to 500 |
| `legend`             | `none`, `top`, `right` or `bottom`                                               |
| `maxSeries`          | With more series than this, `too-many-series` suggests splitting the chart       |

### `rules`

How serious each audit finding is: `error`, `warning`, `note` or `off`.

| Rule                   | Finds                                                         | Neutral |
| ---------------------- | ------------------------------------------------------------- | ------- |
| `circular-reference`   | A cell that depends on itself                                 | error   |
| `failed-check`         | A check cell that is not `TRUE`                               | error   |
| `formula-error`        | A formula that gives an error                                 | error   |
| `broken-pattern`       | A cell that differs from the formula filled around it         | warning |
| `short-total`          | A total that leaves out the number right after its range      | warning |
| `hard-coded-number`    | A number typed inside a formula                               | warning |
| `empty-reference`      | A formula that reads an empty cell                            | warning |
| `text-reference`       | Arithmetic on a cell that holds text                          | warning |
| `mixed-units`          | A sum or comparison of different units                        | warning |
| `input-not-styled`     | A typed number that formulas read, without the `input` role   | warning |
| `input-without-source` | An input with no source and no comment that says it needs one | warning |
| `unused-input`         | An input nothing reads                                        | note    |
| `unnamed-input`        | A key input used by address instead of by name                | note    |
| `direct-formatting`    | A cell formatted by hand where a role would do                | note    |
| `too-many-series`      | A chart with more series than `charts.maxSeries`              | note    |

`input-not-styled` is at most a note in a workbook where no cell has the `input` role, and so is
`input-without-source` where no input says its source.

### `template` and `reviewer`

`template` is an `.xlsx` whose theme (its colours and fonts) goes into every export. Its cells are not
used. Without one, the theme is made from the kit's colours. Cell styles always come from
`sheet.json`, so the grid and the file agree.

`reviewer` is a Markdown checklist that the model-auditor agent follows. It replaces the neutral one.

## A kit without a sheet add-on

It still works. The neutral styles are the pattern, drawn in the kit's own colours: the accent marks
inputs, formulas are plain text, and a second colour marks links. The result is checked rather than
assumed:

- Text must reach 4.5:1 on its fill in both themes.
- Inputs, formulas and links must look different from each other in both themes.
- When a colour fails either test, the next of the kit's colours is tried. When none passes, the text
  colour is used with a mark: an underline for inputs, italics for links.

The canvas says that the styles were worked out. Each role that an add-on leaves out is worked out in
the same way, apart from the ones it gives.

## When something is wrong

A part that cannot be used is left out and named in a plain sentence, and the rest of the kit still
applies. A `version` other than 1 means the add-on was written for a newer canvas, so all of it is left
out and the styles are derived.
