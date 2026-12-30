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

## Cells compared

| Source | Workbooks | Formula cells | Same | Close | Different |
| --- | ---: | ---: | ---: | ---: | ---: |
| IronCalc's own test workbooks | 245 | 76868 | 76168 | 358 | 342 |
| Apache POI test workbooks | 37 | 4388 | 3264 | 1 | 1123 |
| Apache POI `.xls` workbooks, converted | 27 | 5792 | 5515 | 6 | 271 |
| Our own workbook, for what the others leave out | 1 | 225 | 202 | 4 | 19 |
| All | 310 | 87273 | 85149 | 369 | 1755 |

Same means equal to 11 digits, and close means equal to at least 7. Another 9 cells use random numbers and are left out.

## Function coverage

Excel has 521 worksheet functions. The engine calculates 491 of them. Checked means that at least one workbook here uses the function.

| Group | In Excel | In the engine | Checked | Not calculated |
| --- | ---: | ---: | ---: | --- |
| Lookup and reference | 38 | 34 | 34 | FORMULATEXT, GETPIVOTDATA, GROUPBY, PIVOTBY |
| Date and time | 25 | 25 | 25 |  |
| Financial | 55 | 55 | 55 |  |
| Statistical | 111 | 107 | 107 | FORECAST.ETS, FORECAST.ETS.CONFINT, FORECAST.ETS.SEASONALITY, FORECAST.ETS.STAT |
| Statistical, older names | 38 | 38 | 38 |  |
| Math | 82 | 81 | 78 | AGGREGATE |
| Logical | 19 | 19 | 19 |  |
| Text | 36 | 36 | 36 |  |
| Information | 21 | 21 | 20 |  |
| Database | 12 | 12 | 12 |  |
| Engineering | 54 | 54 | 53 |  |
| Online and language-specific | 30 | 9 | 0 | BAHTTEXT, COPILOT, CUBEKPIMEMBER, CUBEMEMBER, CUBEMEMBERPROPERTY, CUBERANKEDMEMBER, CUBESET, CUBESETCOUNT, CUBEVALUE, DBCS, DETECTLANGUAGE, FIELDVALUE, FILTERXML, IMAGE, JIS, PHONETIC, RTD, STOCKHISTORY, TRANSLATE, WEBSERVICE, YEN |

In the plan's scope and in the engine, but in no workbook here, so not yet checked against Excel (4): RAND, RANDARRAY, RANDBETWEEN, INFO.

## Blank cells below the data

These formulas give the same result in Excel when a range includes blank cells below its data, as a whole column does. 60 formulas tried, with 2, 5 and 9 in A1:A3 and A4:A8 blank. Those that change in the engine (0): none. `own/gaps.xlsx` has Excel's values for the lookups.

## Functions given a range where they take one value

In Excel these run once for each value, which is what makes `=SUMPRODUCT(ROUND(A1:A2,1))` add up rounded numbers. `own/gaps.xlsx` has Excel's values: 90 functions tried.

- A wrong number, because part of the range is ignored (0): none.
- An error (0): none.
- Right (90): & (joining text), ABS, CEILING, CEILING.MATH, CHAR, CHOOSE, CODE, COMBIN, COUNTIF criterion, DATE, DATEVALUE, DAY, DAYS, DAYS360, DB, DDB, EVEN, EXACT, EXP, FACT, FIND, FIXED, FLOOR, FLOOR.MATH, FV, HOUR, IF, IFERROR, IFNA, IFS, INT, IPMT, ISBLANK, ISERROR, ISLOGICAL, ISNA, ISNUMBER, ISTEXT, LARGE, LEFT, LEN, LN, LOG, LOG10, MATCH, MID, MINUTE, MOD, MONTH, NORM.DIST, NORM.S.INV, NOT, NPER, NUMBERVALUE, ODD, PERCENTILE, PMT, POWER, PPMT, PROPER, PV, RANK, RATE, REPLACE, REPT, RIGHT, ROUND, ROUNDDOWN, ROUNDUP, SEARCH, SECOND, SIGN, SLN, SMALL, SQRT, STANDARDIZE, SUBSTITUTE, SUMIF criterion, SUMIFS criterion, SWITCH, SYD, TEXT, TIME, TRIM, TRUNC, UPPER, VALUE, WEEKDAY, XMATCH, YEAR.

VLOOKUP, XLOOKUP and INDEX are left out of the list. The engine refuses them with #UNSUPPORTED!. In `own/gaps.xlsx` they are entered as array formulas, and there Excel uses only the first value of the range. What it does when they are typed normally still has to be checked in desktop Excel.

## Functions given a calculated list

These functions take a range, and Excel gives the same result for a list worked out inside the formula. 69 formulas tried, with 2, 5 and 9 in A1:A3. No workbook here has Excel's values for most of them, so the engine is compared with its own result for the plain range.

- Another value (0): none.
- An error (1): `=AVERAGEA((A1:A3*1))`.

## Differences by cause

In 290 cells the engine gives a value that is not Excel's, with nothing to warn the reader. In 1150 it shows an error, so nobody is misled but the formula does not work. The other 315 are formulas that the plugin's workbooks cannot hold.

| Cause | Example | Excel | Engine | Wrong value | Error |
| --- | --- | --- | --- | ---: | ---: |
| Array formulas entered over a fixed range of cells, and other habits from before dynamic arrays. The plugin has no such formulas, so this is a limit of the suite | `{=TRANSPOSE(B66:C66)} over 3 by 3 cells` | 1, 2, #N/A | (empty) | 281 | 34 |
| Results close to zero, where digits cancel out: the two differ by less than 0.00001 | `=NPV(IRR(A2:F2),A2:F2)` | 0.0000000000064 | -0.0000000000000098 | 82 | 0 |
| Approximate match on unsorted data, or with wildcards. Excel documents the result as undefined; the search takes another path | `=MATCH("ed*",H3:H8,-1)` | 3 | 5 | 34 | 0 |
| The text section of a number format is ignored, and logical values are not turned into text | `=TEXT(TRUE,"0")` | "TRUE" | TRUE | 28 | 0 |
| Workbooks using the 1904 date system are read as if they used 1900 | `=TEXT(C2,"yyyy") in such a workbook` | 1952 | 1948 | 28 | 0 |
| A number format with one condition applies it to every number; <> and spaces in a condition fail | `=TEXT(50,"[<10]0 ""low""")` | 50 | 50 low | 17 | 16 |
| Fixed digits with separators group from the left | `=TEXT(1234567,"000,000,000")` | 001,234,567 | 0,012,34567 | 14 | 52 |
| DGET handles computed criteria, blank criteria and "=" criteria differently | `=DGET(F2:J7,"name",G46:G47)` | Dewey | #VALUE! | 14 | 10 |
| Serial numbers 0 to 60 are a day off, because Excel counts a 29 February 1900 that never was | `=DAY(1)` | 1 | 31 | 14 | 0 |
| Milliseconds, A/P and negative elapsed times in formats are not supported | `=TEXT(1.5,"[h]:mm:ss.000")` | 36:00:00.000 | #VALUE! | 12 | 52 |
| SUMX2MY2, SUMX2PY2 and SUMXMY2 count text and blanks as 0 instead of skipping the pair | `=SUMXMY2(A1:A2,B1:B2) with "a",2 and 1,3` | 1 | 2 | 12 | 5 |
| Single cells with their own reason | `=MINA(B16,B10,B9) with a logical value in a cell` | 1 | 2 | 12 | 4 |
| BESSELJ agrees to about 5 digits; Excel uses a coarser approximation | `=BESSELJ(5,7)` | 0.216710 | 0.216711 | 6 | 0 |
| TAN at 90 degrees, where the exact answer is infinite | `=TAN(PI()/2)` | 1.6325E+16 | 1.6331E+16 | 4 | 0 |
| TREND with ranges of unusual shapes, or used inside another function | `=TREND(F2:F10,G2:G10,H2:I2)` | a number | #VALUE! | 3 | 40 |
| Numbers and logical values typed as arguments are skipped by some statistical functions | `=SUMSQ("2",3)` | 13 | 9 | 3 | 7 |
| Fraction formats, and scientific or literal text inside a number format, are not supported | `=TEXT(1234.5,"# ?/?")` | 1234 1/2 | 12 3/4 | 2 | 415 |
| Dates with month names, or in the order of the regional settings, typed as text | `=VALUE("2-Feb-2026")` | 46055 | #VALUE! | 2 | 3 |
| Functions that Excel for Android did not calculate, so its value is no evidence | `=FORECAST.ETS(9,B1:B8,A1:A8)` | #N/A | #UNSUPPORTED! | 1 | 5 |
| The space operator between ranges does not work | `=(C2:D3 D3:E4)` | the shared cell | #ERROR! | 1 | 1 |
| A carriage return inside a cell is dropped on loading | `=PROPER(A2)` | two line-end characters | one | 1 | 0 |
| FORMULATEXT, and SHEET given a table or a name, are refused | `=FORMULATEXT(A1)` | the formula | #UNSUPPORTED! | 0 | 234 |
| An empty number format is an error instead of empty text | `=TEXT(1,"")` | (empty text) | #VALUE! | 0 | 199 |
| A reference that runs across several sheets is refused | `=SUM(Jan:Dec!A1)` | the sum | #UNSUPPORTED! | 0 | 15 |
| INDEX refuses a single cell as its array, and gives #VALUE! for a position outside it | `=INDEX(A1,1,1)` | the cell | #VALUE! | 0 | 14 |
| Both give an error, but not the same one | `=AVEDEV(D7:E9) with no numbers` | #NUM! | #DIV/0! | 0 | 13 |
| Serial number 0 is an error, though an empty date cell reads as 0 | `=YEAR(0)` | 1900 | #NUM! | 0 | 12 |
| Tables without a header row, which the workbook files do not have | `=SUM(Table1[Column1])` | the sum | #ERROR! | 0 | 11 |
| Table names with a backslash or escaped characters do not parse | `=\_Prime.1[Name]` | one | #ERROR! | 0 | 9 |
| LEFT and RIGHT do not accept a count given as text or as TRUE | `=LEFT("a string","6")` | a stri | #VALUE! | 0 | 6 |
| A pound or yen sign typed straight into a number format is an error | `=TEXT(12.3,"£0.00")` | £12.30 | #VALUE! | 0 | 5 |
| Functions IronCalc does not have | `=AGGREGATE(14,6,C1:C8,3)` | 18 | #UNSUPPORTED! | 0 | 4 |
| OFFSET with an argument left empty is an error | `=SUM(OFFSET(A1:B2,0,0,1,))` | the sum | #REF! | 0 | 4 |
| Names limited to a sheet, or pointing into this workbook as [0], do not work | `=Defines!NR_To_A1` | the cell | #ERROR! | 0 | 4 |
| VLOOKUP, XLOOKUP and INDEX given a range where they take one value are refused | `=SUM(VLOOKUP(A1:A2,D1:E9,2,FALSE))` | a number | #UNSUPPORTED! | 0 | 3 |
| A range that ends in a function does not work | `=SUM(A1:INDEX(A1:A3,2))` | the sum | #VALUE! | 0 | 3 |
| Circular formulas that Excel is set to iterate are an error | `=0.1*(E4+E6) in a loop` | converged value | #CIRC! | 0 | 2 |
| A list of several areas in one argument does not work | `=AREAS((A1:B2,C3,D4))` | 3 | #ERROR! | 0 | 1 |
| Lookups treat a blank and an empty text as the same value | `=VLOOKUP(F33,K2:L13,2,FALSE) with F33 empty` | #N/A | 31 | 0 | 1 |
