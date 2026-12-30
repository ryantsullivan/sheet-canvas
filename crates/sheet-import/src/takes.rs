//! Which arguments of Excel's functions take one value, and which take many.
//!
//! A formula from before Excel's dynamic arrays, or one that a program wrote, takes the value of its
//! own row or column where a function wants one value and gets a range. Today's formulas would work on
//! the whole range there, so the importer has to know the places and mark them with `@`.

/// What an argument does with a range of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// One value. From a range, the one on the formula's own row or column.
    One,
    /// All the cells of a range, but one value where the range is worked on first, as in
    /// `SUM(A1:A3*2)`.
    Cells,
    /// Everything, also what is worked out on the way, as in `SUMPRODUCT(A1:A3*2)`.
    Whole,
    /// What the function around it takes, because the function hands it on.
    Same,
}

const CELLS: &str = " AND AREAS AVEDEV AVERAGE AVERAGEA COLUMN COLUMNS CONCAT COUNT COUNTA COUNTBLANK \
    DAVERAGE DCOUNT DCOUNTA DEVSQ DGET DMAX DMIN DPRODUCT DSTDEV DSTDEVP DSUM DVAR DVARP FORMULATEXT \
    FREQUENCY GCD GEOMEAN GROWTH HARMEAN IMPRODUCT IMSUM ISFORMULA ISREF KURT LCM LINEST LOGEST MAX \
    MAXA MEDIAN MIN MINA MULTINOMIAL N OR PHONETIC PRODUCT ROW ROWS SHEET SHEETS SKEW SKEW.P STDEV \
    STDEV.P STDEV.S STDEVA STDEVP STDEVPA SUM SUMSQ T TREND VAR VAR.P VAR.S VARA VARP VARPA XOR ";

const WHOLE: &str = " ARRAYTOTEXT BYCOL BYROW CHISQ.TEST CHITEST CHOOSECOLS CHOOSEROWS CORREL COVAR \
    COVARIANCE.P COVARIANCE.S DROP EXPAND F.TEST FILTER FTEST GETPIVOTDATA GROUPBY HSTACK INTERCEPT \
    ISOMITTED LAMBDA LET MAKEARRAY MAP MDETERM MINVERSE MMULT MODE MODE.MULT MODE.SNGL PEARSON \
    PERCENTOF PIVOTBY REDUCE RSQ SCAN SEQUENCE SLOPE SORT SORTBY STEYX SUMPRODUCT SUMX2MY2 SUMX2PY2 \
    SUMXMY2 TAKE TOCOL TOROW TRANSPOSE TRIMRANGE UNIQUE VSTACK WRAPCOLS WRAPROWS XLOOKUP XMATCH ";

/// What the argument at `at`, counted from zero, takes. The name is in capitals.
pub fn takes(function: &str, at: usize) -> Takes {
    use Takes::{Cells, One, Same, Whole};
    let is_in = |list: &str| list.contains(&format!(" {function} "));
    let cells = |is: bool| if is { Cells } else { One };
    match function {
        "IF" | "CHOOSE" => {
            if at == 0 {
                One
            } else {
                Same
            }
        }
        "INDEX" | "IRR" | "MIRR" => {
            if at == 0 {
                Whole
            } else {
                One
            }
        }
        "LOOKUP" | "FORECAST" | "FORECAST.LINEAR" => {
            if at == 0 {
                One
            } else {
                Whole
            }
        }
        "FORECAST.ETS" | "FORECAST.ETS.CONFINT" => cells(at == 1 || at == 2),
        "FORECAST.ETS.SEASONALITY" | "FORECAST.ETS.STAT" => cells(at < 2),
        "TTEST" | "T.TEST" | "PROB" => {
            if at < 2 {
                Whole
            } else {
                One
            }
        }
        "MATCH" | "VLOOKUP" | "HLOOKUP" | "FVSCHEDULE" | "CELL" => cells(at == 1),
        "RANK" | "RANK.EQ" | "RANK.AVG" => cells(at == 1),
        "LARGE" | "SMALL" | "QUARTILE" | "QUARTILE.INC" | "QUARTILE.EXC" | "PERCENTILE"
        | "PERCENTILE.INC" | "PERCENTILE.EXC" | "PERCENTRANK" | "PERCENTRANK.INC"
        | "PERCENTRANK.EXC" | "TRIMMEAN" | "ZTEST" | "Z.TEST" | "OFFSET" | "COUNTIF" => {
            cells(at == 0)
        }
        "SUMIF" | "AVERAGEIF" => cells(at != 1),
        "SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS" => cells(at == 0 || at % 2 == 1),
        "COUNTIFS" => cells(at.is_multiple_of(2)),
        "NPV" | "SUBTOTAL" | "XNPV" => cells(at >= 1),
        "AGGREGATE" => cells(at >= 2),
        "TEXTJOIN" => cells(at >= 2),
        "XIRR" => cells(at < 2),
        "NETWORKDAYS" | "WORKDAY" => cells(at == 2),
        "NETWORKDAYS.INTL" | "WORKDAY.INTL" | "SERIESSUM" => cells(at == 3),
        _ if is_in(CELLS) => Cells,
        _ if is_in(WHOLE) => Whole,
        _ => One,
    }
}

/// Whether a function of old can give more than one value whatever it is given.
pub fn gives_many(function: &str) -> bool {
    " FREQUENCY GROWTH LINEST LOGEST MINVERSE MMULT MODE.MULT MUNIT TRANSPOSE TREND INDIRECT "
        .contains(&format!(" {function} "))
}
