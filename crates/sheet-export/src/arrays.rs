//! Tells whether a formula must be marked as an array formula in the file.
//!
//! Excel stores two kinds of formula. In a plain one, a range where a single value belongs means
//! "the value in this row", so `=SUM(A1:A3*B1:B3)` stored plainly gives a different answer and
//! shows as `=SUM(@A1:A3*@B1:B3)`. Excel marks a formula whenever that could happen, and so do we.
//! A mark that was not needed changes nothing, so every doubt here ends in a mark.

use std::collections::HashSet;

use sheet_model::CellPos;

use crate::book::Book;
use crate::formula::{braces, closing, is_word, quoted, stored};

/// Names that stand for more than one cell: tables, and named ranges. Lowercase.
pub type Ranges = HashSet<String>;

/// Whether `formula`, in its stored form, works on whole arrays.
pub fn needs_mark(formula: &str, ranges: &Ranges) -> bool {
    let mut reader = Reader { rest: formula, ranges, mark: false };
    let whole = reader.expression();
    // Text left over is syntax this reader does not know.
    whole || reader.mark || !reader.rest.is_empty()
}

/// The book's tables, and its names that stand for more than one cell.
pub fn ranges(book: &Book) -> Ranges {
    let tables = book.sheets.iter().flat_map(|s| &s.tables);
    let mut ranges: Ranges = tables.map(|table| table.name.to_lowercase()).collect();
    // A name may stand for another name, so look again until nothing new turns up.
    loop {
        let known = ranges.len();
        for name in &book.names {
            // A name that cannot be stored is reported when it is written.
            let refers_to = stored(&name.refers_to, CellPos::new(1, 1), &[]);
            if refers_to.is_ok_and(|refers_to| needs_mark(&refers_to, &ranges)) {
                ranges.insert(name.name.to_lowercase());
            }
        }
        if ranges.len() == known {
            return ranges;
        }
    }
}

/// The functions that may return a range or an array.
const MANY: [&str; 49] = [
    "ANCHORARRAY",
    "BYCOL",
    "BYROW",
    "CHOOSE",
    "CHOOSECOLS",
    "CHOOSEROWS",
    "DROP",
    "EXPAND",
    "FILTER",
    "FILTERXML",
    "FREQUENCY",
    "GROUPBY",
    "GROWTH",
    "HSTACK",
    "INDEX",
    "INDIRECT",
    "LAMBDA",
    "LET",
    "LINEST",
    "LOGEST",
    "MAKEARRAY",
    "MAP",
    "MINVERSE",
    "MMULT",
    "MODE.MULT",
    "MUNIT",
    "OFFSET",
    "PIVOTBY",
    "RANDARRAY",
    "REDUCE",
    "REGEXEXTRACT",
    "SCAN",
    "SEQUENCE",
    "SORT",
    "SORTBY",
    "STOCKHISTORY",
    "SWITCH",
    "TAKE",
    "TEXTSPLIT",
    "TOCOL",
    "TOROW",
    "TRANSPOSE",
    "TREND",
    "TRIMRANGE",
    "UNIQUE",
    "VSTACK",
    "WRAPCOLS",
    "WRAPROWS",
    "XLOOKUP",
];

struct Reader<'a> {
    rest: &'a str,
    ranges: &'a Ranges,
    mark: bool,
}

impl Reader<'_> {
    /// Reads up to a comma or a closing bracket. True when the value may be more than one cell.
    fn expression(&mut self) -> bool {
        let (mut many, mut operators) = (false, false);
        loop {
            self.rest = self.rest.trim_start();
            let Some(c) = self.rest.chars().next() else { break };
            match c {
                ',' | ';' | ')' | '}' => break,
                '+' | '-' | '*' | '/' | '^' | '&' | '=' | '<' | '>' | '%' => {
                    operators = true;
                    self.rest = &self.rest[1..];
                }
                // `A1:B2`, and `A1:INDEX(…)`: a range, whatever stands on each side.
                ':' => {
                    many = true;
                    self.rest = &self.rest[1..];
                }
                _ => match self.operand(c) {
                    Some(operand) => many |= operand,
                    None => break,
                },
            }
        }
        self.mark |= many && operators;
        many
    }

    fn operand(&mut self, c: char) -> Option<bool> {
        match c {
            '"' => {
                self.rest = &self.rest[quoted(self.rest)..];
                Some(false)
            }
            '(' => Some(self.arguments(|_, _| true, "")),
            '{' => {
                self.rest = &self.rest[braces(self.rest)..];
                Some(true)
            }
            // An error value, such as `#N/A` or `#DIV/0!`.
            '#' => {
                let end = self.rest.find(['!', '?', 'A']).map_or(self.rest.len(), |i| i + 1);
                self.rest = &self.rest[end..];
                Some(false)
            }
            '[' => self.brackets(),
            _ => {
                if c == '\'' {
                    self.rest = &self.rest[quoted(self.rest)..];
                }
                let end = self.rest.find(|c| !is_word(c)).unwrap_or(self.rest.len());
                if end == 0 && c != '\'' {
                    return None;
                }
                let (word, rest) = self.rest.split_at(end);
                self.rest = rest;
                if rest.starts_with('(') {
                    let name = word.to_uppercase();
                    let name = name.trim_start_matches("_XLFN.").trim_start_matches("_XLWS.");
                    self.arguments(takes_range, name);
                    // A name can stand for a function too: `=LAMBDA(k,SEQUENCE(k))`.
                    let own = word.rsplit('!').next().unwrap_or(word).to_lowercase();
                    return Some(MANY.contains(&name) || self.ranges.contains(&own));
                }
                if rest.starts_with('[') {
                    return self.brackets();
                }
                // A name may carry the sheet it belongs to: `Plan!Rates`.
                let name = word.rsplit('!').next().unwrap_or(word);
                Some(self.ranges.contains(&name.to_lowercase()))
            }
        }
    }

    /// Reads a bracketed list. Marks the formula when an argument is a range the function takes
    /// one value from. Returns whether any argument was a range.
    fn arguments(&mut self, takes: fn(&str, usize) -> bool, function: &str) -> bool {
        self.rest = &self.rest[1..];
        let (mut any, mut index) = (false, 0);
        loop {
            let many = self.expression();
            any |= many;
            self.mark |= many && !takes(function, index);
            index += 1;
            let Some(c) = self.rest.chars().next() else { break };
            if c != ',' && c != ')' {
                break;
            }
            self.rest = &self.rest[1..];
            if c == ')' {
                break;
            }
        }
        any
    }

    /// The brackets of a table reference. One row of one column is one cell.
    fn brackets(&mut self) -> Option<bool> {
        let end = closing(self.rest)?;
        let (inside, rest) = self.rest.split_at(end);
        self.rest = rest;
        let parts = |names: &[&str]| names.iter().filter(|name| inside.contains(*name)).count();
        let one_row = parts(&["[#This Row]", "[#Totals]", "[#Headers]"]) == 1
            && parts(&["[#Data]", "[#All]"]) == 0;
        let one_column = inside.starts_with("[[") && !inside.contains("]:[");
        Some(!(one_row && one_column))
    }
}

/// Whether a function reads a whole range at this argument, counted from zero. A function that is
/// missing here only gets a mark it did not need.
fn takes_range(function: &str, index: usize) -> bool {
    match function {
        "SUM" | "SUMSQ" | "SUMPRODUCT" | "PRODUCT" | "AVERAGE" | "AVERAGEA" | "COUNT"
        | "COUNTA" | "COUNTBLANK" | "MIN" | "MINA" | "MAX" | "MAXA" | "MEDIAN" | "MODE"
        | "MODE.SNGL" | "STDEV" | "STDEV.S" | "STDEV.P" | "STDEVP" | "VAR" | "VAR.S" | "VAR.P"
        | "VARP" | "GEOMEAN" | "HARMEAN" | "AND" | "OR" | "XOR" | "CORREL" | "SLOPE"
        | "INTERCEPT" | "RSQ" | "ROWS" | "COLUMNS" | "CONCAT" | "ANCHORARRAY" | "SINGLE" => true,
        "NPV" | "XNPV" | "SUBTOTAL" => index > 0,
        "IRR" | "MIRR" => index == 0,
        "XIRR" => index < 2,
        // The fourth argument is one more range, or which value to take.
        "AGGREGATE" => index == 2,
        "SUMIF" | "AVERAGEIF" | "TEXTJOIN" => index != 1,
        "SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS" => index == 0 || index % 2 == 1,
        "COUNTIFS" => index.is_multiple_of(2),
        "COUNTIF" | "INDEX" | "OFFSET" | "LARGE" | "SMALL" | "PERCENTILE" | "PERCENTILE.INC"
        | "PERCENTILE.EXC" | "QUARTILE" | "QUARTILE.INC" | "QUARTILE.EXC" => index == 0,
        "MATCH" | "XMATCH" | "VLOOKUP" | "HLOOKUP" | "RANK" | "RANK.EQ" | "RANK.AVG" => index == 1,
        "LOOKUP" => index > 0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Name;

    fn marked(formula: &str) -> bool {
        needs_mark(formula, &Ranges::from(["rates".into(), "orders".into()]))
    }

    #[test]
    fn a_range_where_one_value_belongs_needs_the_mark() {
        for formula in [
            "SUM(A1:A3*B1:B3)",
            "SUM((A1:A3)*2)",
            "SUM(-A:A)",
            "SUM(IF(A1:A3>1,1,0))",
            "MAX(LEN(A1:A3))",
            "A1:A3",
            "SUM(Rates*2)",
            "SUM(Orders[Units]*Orders[Price])",
            "SUM(Orders[[#This Row],[Jan]:[Mar]]*2)",
            "SUM({1,2,3}*2)",
            "COUNTIF(A1:A9,B1:B3)",
            "'a ''b'' c'!A1:A3&\"x\"",
            "INDEX(A1:A9,2)*2",
            "SUM(Orders*2)",
            "SUM(A1:INDEX(A:A,3)*2)",
            "SUM(A1 ~ B1)",
            "SUM(Plan!Rates*2)",
            "SUM('a b'!Rates*2)",
            "SUM(ANCHORARRAY(C1)*2)",
            "SUM(MUNIT(3)*2)",
            "SUM(NPV(B1:B3,C1:C9))",
            "SUM(IRR(C1:C9,B1:B3))",
            "SUM(AGGREGATE(14,6,A1:A9,D1:D3))",
            "SUM(Orders[[#Data],[#Totals],[Units]]*2)",
            "SUM(Rates(3)*2)",
        ] {
            assert!(marked(formula), "{formula}");
        }
    }

    #[test]
    fn everyday_formulas_stay_plain() {
        for formula in [
            "SUM(A1:A3)*2",
            "SUM(A1:A3,'b c'!B1:B3)-Inputs!$C$4%",
            "IF(SUM(A:A)>=10,\"a:b*\"\"c\"\"\",#N/A)",
            "IFERROR(A1/B1,#DIV/0!)+1",
            "SUMIFS(C1:C9,A1:A9,\">0\",B1:B9,D1)",
            "VLOOKUP(A1,B1:C9,2,FALSE)",
            "SUMPRODUCT(A1:A3,B1:B3)",
            "NPV(D1,A1:A3)+IRR(A1:A3)+SUBTOTAL(9,A1:A3)",
            "Orders[[#This Row],[Units]]*Orders[[#Totals],[Price]]",
            "SUM(Orders[Units])/COUNT(Rates)",
            "SUBTOTAL(109,Orders['[a'] b])",
            "(A1+B1)*-2^2",
            "TODAY()-PI()",
            "SINGLE(A1:A9)*2",
            "MonthlyChurn*1.5E-3",
        ] {
            assert!(!marked(formula), "{formula}");
        }
    }

    #[test]
    fn names_for_more_than_one_cell_are_ranges() {
        let name = |name: &str, refers_to: &str| Name {
            name: name.into(),
            refers_to: refers_to.into(),
            sheet: None,
        };
        let names = vec![
            name("Again", "=Alias"),
            name("Alias", "=Inputs!Rates"),
            name("Rates", "=Inputs!$B$4:$B$9"),
            name("Moving", "=OFFSET(Inputs!$B$4,0,0,3)"),
            name("Active", "=FILTER(Inputs!$A$1:$A$9,Inputs!$B$1:$B$9>0)"),
            name("Seq", "=SEQUENCE(5)"),
            name("Spilled", "=Inputs!$C$1#"),
            name("Rate", "=Inputs!$B$4"),
            name("Share", "=0.25"),
        ];
        let found = ranges(&Book { names, ..Book::default() });
        assert_eq!(
            found,
            ["again", "alias", "rates", "moving", "active", "seq", "spilled"]
                .map(String::from)
                .into()
        );
    }
}
