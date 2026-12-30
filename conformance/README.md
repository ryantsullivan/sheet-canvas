# Conformance suite

Checks the plugin's calculations against Excel. Each fixture is a workbook that Excel calculated and
saved. The suite recalculates it and compares every formula cell with the value Excel stored.
[REPORT.md](REPORT.md) has the results: which functions are covered, what is missing and where the two
differ.

```sh
cargo test                     # what CI runs
cargo run -- --update          # after an engine change: also brings known.json up to date
cargo run                      # checks everything, lists what is new, rewrites REPORT.md
cargo run -- some-book.xlsx    # lists every difference in any workbook
```

The crate stands alone and never ships. The workbooks go through `crates/sheet-calc`, so they are
calculated as the plugin calculates them: by the shared engine's module, with IronCalc underneath.
`src/engine.rs` is the only file that knows about it.

## When the test fails

- **A cell is not explained.** The engine changed, or a new fixture found something. Fix it, or add the
  cell to a cause in `known.json`, with an example.
- **A listed cell gives another value.** The engine changed. Check it, then run `cargo run -- --update`.
- **A cell now matches Excel.** Run `cargo run -- --update`, which takes it out of `known.json`.
- **REPORT.md is out of date.** Run `cargo run` and commit the result.

`arrays.tsv`, `blanks.tsv` and `computed.tsv` work the same way: for functions that take one value and
get a range, for ranges with blank cells below the data, and for lists worked out inside a formula.
They are edited by hand.

## Where the workbooks come from

| Folder                   | Source                                                            | Licence         |
| ------------------------ | ----------------------------------------------------------------- | --------------- |
| `fixtures/ironcalc/`     | The `ironcalc` 0.9.1 crate on crates.io, `tests/`                 | MIT             |
| `fixtures/poi/`          | Apache POI 5.2.5 source release, `test-data/spreadsheet/`         | Apache-2.0      |
| `fixtures/poi-from-xls/` | The same release, `.xls` files turned into `.xlsx`                | Apache-2.0      |
| `fixtures/own/`          | Written for this suite, calculated and saved by Excel for Android | This repo's own |

Each folder with outside work holds its licence. `fixtures/index.tsv` lists every workbook with its checksum and the
program, version and calculation engine number that the file itself says saved it. A workbook that does
not name Excel is left out.

These files differ from the originals in two ways:

- `tools/clean.py` removed authors, companies, comments, printer settings, add-in panes and outside
  links. Formulas and values are untouched.
- `tools/from_xls.py` made `poi-from-xls/`. LibreOffice carried the formulas over, and then every
  formula cell got back the exact value Excel had stored in the original, and every typed-in empty
  text that LibreOffice drops was put back.

Left out on purpose: workbooks with real organizations' data, and two whose lookups over entire columns
take minutes.

## Adding a workbook

1. Check that its licence allows a copy here and that Excel saved it. Formulas you write yourself have to
   be calculated and saved by Excel, not by another program.
2. Run `python3 tools/clean.py` on it and put it under `fixtures/`, with the licence.
3. Add its line to `fixtures/index.tsv`, with the checksum taken after cleaning.
4. Run `cargo run` and explain any difference in `known.json`.

## What the suite leaves to the reader

The engine gets typed values and formulas, never a result that Excel saved. Some things in these files
have no place in the plugin's workbooks: array formulas over a fixed range of cells, tables without a
header row, the 1904 date system and other regional settings. Their differences are listed too, with
that as the cause. Formulas from before dynamic arrays get the `@` that Excel shows for them.

## How values are compared

- Numbers are equal at 11 significant digits. Between 7 and 11 they are counted as close, because Excel
  itself stops early in functions it solves by trial.
- Text, logical values and errors have to be identical, including which error it is.
- `NOW` and `TODAY` use the time the workbook was saved. Cells that use random numbers are skipped.
- Expected values are read by our own small reader, not by IronCalc's importer, so a mistake in the
  importer shows up as a difference.
