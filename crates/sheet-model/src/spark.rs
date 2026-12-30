//! `=SPARKLINE(B2:G2, {"charttype","column"}, B2:G9)`: a small chart in the cell that holds it.
//!
//! No calculation engine has the function, and Excel keeps sparklines beside its cells. So the formula
//! is read here, once for everyone: [`Spark::calculated`] is what the engine is given in its place,
//! and the picture comes from the cells it reads. The names of the options are those that Google
//! Sheets uses, which people and models know.

use std::borrow::Cow;
use std::fmt::Write;

use serde::Deserialize;

use crate::formula::enclosed_len;
use crate::style::Color;

const NAME: &str = "SPARKLINE";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SparkKind {
    #[default]
    Line,
    Column,
    /// Every number is a step up or a step down, whatever its size.
    WinLoss,
    /// How far one number is on the way to another.
    Bar,
}

impl SparkKind {
    const ALL: [(&'static str, Self); 4] = [
        ("line", Self::Line),
        ("column", Self::Column),
        ("winloss", Self::WinLoss),
        ("bar", Self::Bar),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(_, kind)| *kind == self).expect("every kind is listed").0
    }
}

/// What a cell without a number is in a line or among columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Empty {
    #[default]
    Gap,
    Zero,
    /// The line goes straight on to the next number.
    Join,
}

/// A small chart, as its formula says it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spark {
    pub kind: SparkKind,
    /// What it draws, as the formula has it: a reference, or for a bar anything that gives a number.
    pub data: String,
    /// The cells whose smallest and largest number are the ends, so that several charts share them. For
    /// a bar, the cell with the number that fills it.
    pub scale: Option<String>,
    pub color: Option<Color>,
    pub negative: Option<Color>,
    pub high: Option<Color>,
    pub low: Option<Color>,
    pub first: Option<Color>,
    pub last: Option<Color>,
    /// A dot on every point of a line.
    pub markers: Option<Color>,
    /// Of a line, in pixels.
    pub width: Option<f64>,
    /// The ends. For a bar, `max` is what fills it.
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub empty: Empty,
    /// A line at zero.
    pub axis: bool,
    pub right_to_left: bool,
}

impl Spark {
    /// The chart that a formula draws. None for any other formula, and the reason when it cannot be read.
    /// SPARKLINE has to be all of the formula, since it gives a picture and no value.
    pub fn read(formula: &str) -> Option<Result<Self, String>> {
        let text = formula.trim_start().strip_prefix('=')?.trim();
        let start = text.get(..NAME.len()).filter(|name| name.eq_ignore_ascii_case(NAME))?;
        let inside = text[start.len()..].trim_start().strip_prefix('(')?;
        let args = match split(inside, ',') {
            // The bracket that closes the call has to be the end.
            Some((args, ")")) => args,
            _ => return None,
        };
        Some(Self::from_args(&args))
    }

    /// Whether a formula is one, for those who look at many.
    pub fn is(formula: &str) -> bool {
        matches!(Self::read(formula), Some(Ok(_)))
    }

    fn from_args(args: &[&str]) -> Result<Self, String> {
        let (data, rest) = args.split_first().expect("a split gives one part at least");
        if data.is_empty() {
            return Err("SPARKLINE needs the cells to draw, such as B2:G2.".into());
        }
        if rest.len() > 2 {
            return Err(
                "SPARKLINE takes the cells, the options and the cells that set its scale.".into()
            );
        }
        let mut spark = Self { data: data.to_string(), ..Self::default() };
        if let Some(options) = rest.first().filter(|options| !options.is_empty()) {
            spark.options(options)?;
        }
        spark.scale = rest.get(1).filter(|scale| !scale.is_empty()).map(|s| s.to_string());
        if spark.kind != SparkKind::Bar && !is_reference(&spark.data) {
            return Err(format!("SPARKLINE draws cells, such as B2:G2, and not `{data}`."));
        }
        if spark.kind == SparkKind::Bar && is_reference(&spark.data) && bare(data).contains(':') {
            return Err("A bar shows one number, so it takes one cell.".into());
        }
        if let Some(scale) = spark.scale.as_ref().filter(|scale| !is_reference(scale)) {
            return Err(format!(
                "The scale of a SPARKLINE is cells, such as B2:G9, not `{scale}`."
            ));
        }
        if spark.kind == SparkKind::Bar && spark.max.is_some_and(|max| max <= 0.0) {
            return Err("What fills a bar has to be a number above 0.".into());
        }
        if let (Some(min), Some(max)) = (spark.min, spark.max)
            && min >= max
        {
            return Err("The `ymin` of a SPARKLINE has to be less than its `ymax`.".into());
        }
        Ok(spark)
    }

    fn options(&mut self, text: &str) -> Result<(), String> {
        const SHAPE: &str = "The options of a SPARKLINE are pairs, such as {\"charttype\",\"column\";\"color\",\"accent\"}.";
        let inside = text.strip_prefix('{').ok_or(SHAPE)?;
        let Some((rows, "}")) = split(inside, ';') else { return Err(SHAPE.into()) };
        for row in rows {
            // The rest of the row, as `split` ends at a bracket that closes.
            let closed = format!("{row}}}");
            let Some((pair, _)) = split(&closed, ',') else { return Err(SHAPE.into()) };
            let [name, value] = pair[..] else { return Err(SHAPE.into()) };
            let name = quoted(name).ok_or(SHAPE)?.to_lowercase();
            self.option(&name, value)?;
        }
        Ok(())
    }

    fn option(&mut self, name: &str, value: &str) -> Result<(), String> {
        let word = quoted(value).map(|word| word.trim().to_lowercase());
        let word = word.as_deref();
        let wrong = |what: &str| format!("The option `{name}` of a SPARKLINE is {what}.");
        let color = || {
            let color = word.and_then(named).ok_or_else(|| {
                wrong("a color of the kit such as \"accent\", or one such as \"#d97757\"")
            });
            color.map(Some)
        };
        let number = || {
            let given: Option<f64> = word.unwrap_or(value).parse().ok();
            given.filter(|n| n.is_finite()).ok_or_else(|| wrong("a number")).map(Some)
        };
        let yes = || match word.unwrap_or(value).to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(wrong("TRUE or FALSE")),
        };
        match name {
            "charttype" => {
                let kind = SparkKind::ALL.iter().find(|(name, _)| Some(*name) == word);
                self.kind = kind.ok_or_else(|| wrong("line, column, winloss or bar"))?.1;
            }
            "color" | "color1" => self.color = color()?,
            "negcolor" => self.negative = color()?,
            "highcolor" => self.high = color()?,
            "lowcolor" => self.low = color()?,
            "firstcolor" => self.first = color()?,
            "lastcolor" => self.last = color()?,
            "markercolor" => self.markers = color()?,
            "linewidth" => {
                let width = number()?.filter(|width| (0.25..=6.0).contains(width));
                self.width = Some(width.ok_or_else(|| wrong("a number from 0.25 to 6"))?);
            }
            "ymin" => self.min = number()?,
            "ymax" => self.max = number()?,
            "max" => {
                let max = number()?.filter(|max| *max > 0.0);
                self.max = Some(max.ok_or_else(|| wrong("a number above 0"))?);
            }
            "empty" => {
                self.empty = match word {
                    Some("gap") => Empty::Gap,
                    Some("zero") => Empty::Zero,
                    Some("ignore") => Empty::Join,
                    _ => return Err(wrong("gap, zero or ignore")),
                }
            }
            "axis" => self.axis = yes()?,
            "rtl" => self.right_to_left = yes()?,
            _ => {
                return Err(format!(
                    "SPARKLINE has no option `{name}`. It has charttype, color, negcolor, highcolor, \
                     lowcolor, firstcolor, lastcolor, markercolor, linewidth, ymin, ymax, max, empty, \
                     axis and rtl."
                ));
            }
        }
        Ok(())
    }

    /// The formula that an engine calculates in its place. It reads the same cells in the same order, gives
    /// the error of a reference that is gone, and else an empty text. A bar gives its number, which other
    /// formulas, a sort and a screen reader can use.
    pub fn calculated(&self) -> String {
        let Self { data, scale, .. } = self;
        match (self.kind, scale) {
            (SparkKind::Bar, None) => format!("=({data})"),
            (SparkKind::Bar, Some(scale)) => format!("=CHOOSE(1,({data}),ROWS({scale}))"),
            (_, None) => format!("=IF(ROWS({data})>0,\"\",\"\")"),
            (_, Some(scale)) => format!("=IF(ROWS({data})+ROWS({scale})>0,\"\",\"\")"),
        }
    }

    /// The formula that says all this.
    pub fn formula(&self) -> String {
        let mut options: Vec<String> = Vec::new();
        let mut text = |name: &str, value: &str| options.push(format!("\"{name}\",\"{value}\""));
        if self.kind != SparkKind::Line {
            text("charttype", self.kind.name());
        }
        for (name, color) in [
            ("color", &self.color),
            ("negcolor", &self.negative),
            ("highcolor", &self.high),
            ("lowcolor", &self.low),
            ("firstcolor", &self.first),
            ("lastcolor", &self.last),
            ("markercolor", &self.markers),
        ] {
            if let Some(color) = color {
                text(name, &color.to_string());
            }
        }
        match self.empty {
            Empty::Gap => {}
            Empty::Zero => text("empty", "zero"),
            Empty::Join => text("empty", "ignore"),
        }
        let top = if self.kind == SparkKind::Bar { "max" } else { "ymax" };
        for (name, number) in [("linewidth", self.width), ("ymin", self.min), (top, self.max)] {
            if let Some(number) = number {
                options.push(format!("\"{name}\",{number}"));
            }
        }
        for (name, is) in [("axis", self.axis), ("rtl", self.right_to_left)] {
            if is {
                options.push(format!("\"{name}\",TRUE"));
            }
        }
        let mut out = format!("={NAME}({}", self.data);
        if !options.is_empty() || self.scale.is_some() {
            out.push(',');
        }
        if !options.is_empty() {
            let _ = write!(out, "{{{}}}", options.join(";"));
        }
        if let Some(scale) = &self.scale {
            let _ = write!(out, ",{scale}");
        }
        out.push(')');
        out
    }
}

/// What an engine is given for a formula: a sparkline's stand-in, an error for one that cannot be read, and
/// any other formula as it is.
pub fn calculated(formula: &str) -> Cow<'_, str> {
    match Spark::read(formula) {
        None => Cow::Borrowed(formula),
        Some(Ok(spark)) => Cow::Owned(spark.calculated()),
        Some(Err(_)) => Cow::Borrowed("=#VALUE!"),
    }
}

/// A colour by its token, its value or a plain word for it.
fn named(word: &str) -> Option<Color> {
    let token = match word {
        "red" => "danger",
        "green" => "success",
        "orange" | "yellow" => "warning",
        "blue" => "accent",
        "gray" | "grey" => "text-muted",
        "black" => "text",
        word => word,
    };
    Color::try_from(token.to_string()).ok()
}

/// The text in quotes.
fn quoted(text: &str) -> Option<String> {
    let inside = text.strip_prefix('"')?.strip_suffix('"')?;
    Some(inside.replace("\"\"", "\""))
}

/// Splits what stands before the bracket that closes, at each `mark` that no bracket or quote encloses.
/// Gives the trimmed parts, and the text from that bracket on.
fn split(text: &str, mark: char) -> Option<(Vec<&str>, &str)> {
    let (mut parts, mut from, mut depth, mut at) = (Vec::new(), 0, 0_u32, 0);
    while let Some(c) = text[at..].chars().next() {
        match c {
            '(' | '{' => depth += 1,
            ')' | '}' if depth == 0 => {
                parts.push(text[from..at].trim());
                return Some((parts, text[at..].trim_end()));
            }
            ')' | '}' => depth -= 1,
            c if c == mark && depth == 0 => {
                parts.push(text[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
        at += enclosed_len(&text[at..]).unwrap_or(c.len_utf8());
    }
    None
}

/// A text without its quoted sheet names and the brackets of its tables.
fn bare(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(c) = rest.chars().next() {
        let len = enclosed_len(rest).unwrap_or_else(|| {
            out.push(c);
            c.len_utf8()
        });
        rest = &rest[len..];
    }
    out
}

/// Whether a text can only be cells: an address, a name or a part of a table.
fn is_reference(text: &str) -> bool {
    let inner = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '$' | '!' | ':');
    let is_word = |c: char| c.is_alphabetic() || matches!(c, '_' | '\\' | '$' | '\'' | '[');
    // Rows such as `2:2` begin with a digit, and a number has no colon.
    let bare = bare(text);
    let starts = text.starts_with(is_word) || bare.contains(':') || text == "#REF!";
    starts && (bare.chars().all(inner) || bare.contains("#REF!")) && !text.contains('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(formula: &str) -> Spark {
        Spark::read(formula).expect("a sparkline").expect("one that reads")
    }

    #[test]
    fn reads_what_a_formula_draws() {
        let plain = read("=SPARKLINE(B2:G2)");
        assert_eq!((plain.kind, plain.data.as_str()), (SparkKind::Line, "B2:G2"));
        let full = read(
            "= sparkline( 'Unit, costs'!B2:G2 , {\"chartType\",\"column\";\"color\",\"#D97757\";\
             \"lowcolor\",\"red\";\"ymin\",-1.5;\"axis\",true} , Trips[@[Jan]:[Dec, all]] ) ",
        );
        assert_eq!(full.data, "'Unit, costs'!B2:G2");
        assert_eq!(full.scale.as_deref(), Some("Trips[@[Jan]:[Dec, all]]"));
        assert_eq!((full.kind, full.min, full.axis), (SparkKind::Column, Some(-1.5), true));
        assert_eq!(full.low, Some(Color::token("danger")));
        let bar = read("=SPARKLINE(MIN(B2/C2,1),{\"charttype\",\"bar\";\"max\",1})");
        assert_eq!((bar.data.as_str(), bar.max), ("MIN(B2/C2,1)", Some(1.0)));
        assert_eq!(read("=SPARKLINE(B2:G2,,B2:G9)").scale.as_deref(), Some("B2:G9"));
        for data in ["2:2", "B:B", "Sales", "$B$2:$G$2", "Plan!#REF!", "#REF!"] {
            read(&format!("=SPARKLINE({data})"));
        }
    }

    #[test]
    fn leaves_other_formulas_alone() {
        for other in
            ["=SUM(B2:G2)", "=SPARKLINE(B2)+1", "=SPARKLINES(B2)", "SPARKLINE(B2)", "=SPARKLINE"]
        {
            assert_eq!(Spark::read(other), None, "{other}");
            assert_eq!(calculated(other), other);
        }
        assert!(!Spark::is("=IF(A1,SPARKLINE(B2:G2),0)"));
    }

    #[test]
    fn says_what_is_wrong() {
        for (formula, part) in [
            ("=SPARKLINE()", "needs the cells"),
            ("=SPARKLINE(B2:G2*2)", "draws cells"),
            ("=SPARKLINE(12)", "draws cells"),
            ("=SPARKLINE(B2:G2,\"column\")", "pairs"),
            ("=SPARKLINE(B2:G2,{\"charttype\"})", "pairs"),
            ("=SPARKLINE(B2:G2,{\"charttype\",\"pie\"})", "line, column, winloss or bar"),
            ("=SPARKLINE(B2:G2,{\"colour\",\"red\"})", "no option `colour`"),
            ("=SPARKLINE(B2:G2,{\"color\",\"Not one\"})", "a color of the kit"),
            ("=SPARKLINE(B2:G2,{\"ymin\",4;\"ymax\",4})", "less than"),
            ("=SPARKLINE(B2:G2,{\"charttype\",\"bar\"})", "one number"),
            ("=SPARKLINE(B2,{\"charttype\",\"bar\";\"ymax\",-5})", "above 0"),
            ("=SPARKLINE(B2:G2,,MAX(B2:G9))", "The scale"),
            ("=SPARKLINE(B2:G2,,B2,B3)", "takes the cells"),
        ] {
            let why = Spark::read(formula).unwrap().unwrap_err();
            assert!(why.contains(part), "{formula}: {why}");
            assert_eq!(calculated(formula), "=#VALUE!");
        }
    }

    #[test]
    fn writes_what_it_reads() {
        for formula in [
            "=SPARKLINE(B2:G2)",
            "=SPARKLINE(B2:G2,,$B$2:$G$9)",
            "=SPARKLINE(B2:G2,{\"charttype\",\"winloss\";\"negcolor\",\"danger\"})",
            "=SPARKLINE(B2/C2,{\"charttype\",\"bar\";\"color\",\"success\";\"max\",1})",
            "=SPARKLINE(A!B2:G2,{\"lastcolor\",\"#d97757\";\"empty\",\"zero\";\"linewidth\",2.25;\
             \"ymin\",0;\"ymax\",9;\"axis\",TRUE;\"rtl\",TRUE},A!B2:G9)",
        ] {
            assert_eq!(read(formula).formula(), formula);
        }
    }

    #[test]
    fn an_engine_reads_the_same_cells() {
        assert_eq!(calculated("=SPARKLINE(B2:G2)"), "=IF(ROWS(B2:G2)>0,\"\",\"\")");
        assert_eq!(calculated("=SPARKLINE(B2/C2,{\"charttype\",\"bar\"})"), "=(B2/C2)");
    }
}
