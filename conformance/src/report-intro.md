# Does the plugin calculate like Excel?

Written by `cargo run` in `conformance/`; the test fails when it is out of date. The introduction is
in `src/report-intro.md`, and every number comes from the run. The formulas go through the shared
engine's calculation module, as they do in the plugin. The module uses IronCalc.

**Yes for everyday formulas.** The gaps that gave wrong numbers in formulas people use every day are
closed in the module:

1. **Approximate lookups with room to grow.** `VLOOKUP`, `MATCH` and `LOOKUP` give Excel's result when the
   range has blank cells below the data, as a whole column does.
2. **A range passed where a function takes one value.** `SUMPRODUCT(ROUND(...))` and formulas like it run
   once for each value.
3. **Calculated lists.** `COUNT(IF(A1:A9>2,A1:A9))` counts, and `XLOOKUP` finds a value in such a list.
4. **Hidden and filtered rows.** `SUBTOTAL` leaves out the rows that Excel leaves out.
5. **Criteria.** `">3%"`, `"<TRUE"` and an empty text select the cells that Excel selects.

What still gives another result with nothing to warn the reader is rare in everyday work: some number
formats in `TEXT`, dates before March 1900, text or blanks inside `SUMXMY2` and its relatives, and
computed criteria for `DGET`.

Where the module knows that it cannot match Excel, it shows `#UNSUPPORTED!` instead of a number:
references across several sheets, `FORMULATEXT`, and `VLOOKUP`, `XLOOKUP` or `INDEX` given a list of
values to look up.

**Recommendation: stay with IronCalc.** Nothing here calls
for the plan's fallback engine, which has not been run against this suite.

**How far to trust this.** Most of the evidence is IronCalc's own test workbooks, which it was built to
pass, and they did not show the first two problems. The Apache POI workbooks are the independent check.
They are written to probe odd cases, so their share of differences says nothing about everyday models.
Our own workbook, `own/gaps.xlsx`, was calculated by Excel for Android. It is no evidence for
`FORECAST.ETS` and its family or for `INFO`, which gave errors there.
