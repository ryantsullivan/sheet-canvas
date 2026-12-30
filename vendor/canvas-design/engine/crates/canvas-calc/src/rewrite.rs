//! Where IronCalc's answer differs from Excel's, the formula is changed before it runs into one that
//! IronCalc computes as Excel does. What a cell reads is still taken from the formula as written.
//!
//! - **Functions of one value given many** (`SUM(ROUND(A1:A9,1))`). IronCalc takes the value on the
//!   formula's own row, or the first. They run through `MAP`, once for each value.
//! - **Approximate lookups.** IronCalc reads blank cells as 0, and finds the first of equal values.
//!   Excel skips blanks and whatever is of another type, and finds the last.
//! - **Aggregates given a computed array** (`COUNT(IF(A1:A9>2,A1:A9))`). IronCalc ignores the array in
//!   some functions, and refuses it in others. They run through `REDUCE`.
//! - **Criteria** (`COUNTIF(A1:A9,"<>x")`). IronCalc skips every cell that is not text for that one,
//!   takes `<=x` for `>x`, and does not read `>3%` or `<TRUE`. They are put into ones it gets right.
//! - **Hidden rows.** `SUBTOTAL` gets only the rows that show.
//! - **Whole columns.** IronCalc visits all 1,048,576 rows in some functions that only care for the
//!   filled ones. Those get the column down to a row past the last in use.

use std::collections::HashMap;

use ironcalc_base::expressions::parser::{ArrayNode, Node, Parser};
use ironcalc_base::expressions::types::CellReferenceRC;

use crate::refs::{
    PASS_ERRORS_ON, Problem, called, children, children_mut, parameter_names, range_of,
};
use crate::types::{Cell, LAST_COLUMN, LAST_ROW, Range};

/// Which arguments of a function take one value.
enum Single {
    /// All of them.
    All,
    /// These, from 0.
    At(&'static [usize]),
    /// This one and every second after it: the criteria of `SUMIFS`.
    EverySecond(usize),
}

/// Functions, as IronCalc prints them in lower case, whose arguments all take one value.
const OF_ONE_VALUE: &str = " \
    abs acos acosh acot acoth asin asinh atan atan2 atanh base ceiling ceilingmath ceilingprecise \
    combin combina cos cosh cot coth csc csch decimal degrees even exp fact factdouble floor \
    floormath floorprecise int isoceiling ln log log10 mod odd permut permutationa power radians \
    roman round rounddown roundup sec sech sign sin sinh sqrt tan tanh trunc \
    errortype isblank iserr iserror islogical isna isnontext isnumber isoweeknum istext not \
    char clean code dollar exact find findb fixed left leftb len lenb lower mid midb numbervalue \
    proper replace replaceb rept right rightb search searchb substitute text textafter textbefore \
    trim unichar unicode upper value \
    date datevalue day days days360 hour minute month second time timevalue weekday year \
    db ddb fv ipmt ispmt nper pduration pmt ppmt pv rate rri sln syd \
    betadist betainv binomdist binomdistrange binominv chisqdist chisqdistrt chisqinv chisqinvrt \
    confidencenorm confidencet expondist fdist fdistrt finv finvrt fisher fisherinv gamma gammadist \
    gammainv gammaln gammalnprecise gauss hypgeomdist lognormdist lognorminv negbinomdist normdist \
    norminv normsdist normsinv phi poissondist standardize tdist tdist2t tdistrt tinv tinv2t \
    weibulldist betadistcompat hypgeomdistcompat lognormdistcompat negbinomdistcompat \
    normsdistcompat tdistcompat betainvcompat binomdistcompat chidistcompat chiinvcompat \
    confidencecompat critbinomcompat expondistcompat fdistcompat finvcompat gammadistcompat \
    gammainvcompat loginvcompat normdistcompat norminvcompat normsinvcompat poissoncompat \
    tinvcompat weibullcompat \
    bitand bitlshift bitor bitrshift bitxor ";

/// Functions that give an array whatever they are given.
const GIVE_ARRAYS: &str = " \
    bycol byrow choosecols chooserows drop expand filter frequency growth hstack linest logest \
    makearray map minverse mmult modemult munit randarray scan sequence sort sortby take textsplit \
    tocol torow transpose trend trimrange unique vstack wrapcols wraprows ";

/// Functions Excel refuses a range in, so that no answer would be right, and those whose answer for
/// many values has not been checked against Excel.
const NOT_MANY: &str = " \
    edate eomonth iseven isodd mround networkdays quotient weeknum workday yearfrac ";

/// Functions that skip blank cells in all their ranges, and take time over whole columns.
const SKIP_BLANKS: &str = " \
    average averagea avedev devsq geomean harmean kurt large max maxa median min mina modecompat \
    modesingl percentilecompat percentileexc percentileinc product quartilecompat quartileexc \
    quartileinc rankavg rankcompat rankeq skew skewp small stdev stdeva stdevp stdevpa stdevs \
    stdevpcompat subtotal sumsq trimmean vara varcompat varp varpa varpcompat vars lookup match vlookup \
    xlookup xmatch ";

/// Aggregates that IronCalc gives a computed array to in the wrong way, or not at all.
const NO_ARRAYS: &str = " concat count npv product textjoin ";

/// What the variables of our own begin with.
const OURS: &str = "canvas_calc_";

/// Functions of our own, which every workbook has as names so that a formula holds only their calls.
/// The operator and what follows are read from the criterion `our_c`; `our_n` is whether what follows is a
/// number, `our_v` that number, and `our_s` whether it is written in a way that IronCalc's criteria do
/// not read.
///
/// `canvas_calc_odd` says whether IronCalc reads a criterion in another way than Excel does.
/// `canvas_calc_part` gives the criteria to use for it: the first (`our_w` is 1) or the second (2), `<`
/// standing for none, and what to ask of the same cell besides (3 and 4). No cell meets both.
///
/// - `<>x` in IronCalc is text other than `x`. Here it is text on one line (`*`) other than `x`, or
///   whatever is not that (`<>*`). When `x` has several lines the second leaves it out as a pattern, its
///   first character standing for any.
/// - `<=x` in IronCalc is `>=x` when `x` is text, and the other way around. Here it is `<x` or `=x`, and
///   IronCalc's own `>=x` when `x` begins with a sign or holds a wildcard.
/// - `=` is a blank cell, for which IronCalc takes empty text too.
/// - `5%`, `5:30` and `31 Jul 2023` are numbers, or the same text.
///   IronCalc reads `<>7/31/2023` as the number alone, so text is compared with `7?31/2023`.
/// - `1.2.10` is text, which IronCalc reads as a date.
///
/// `canvas_calc_date` reads a date the way Excel does in the United States. It gives the number as text,
/// an empty text for what is no date, and `?` for what looks like one when we are not certain how Excel
/// reads it, such as `Jul 31 2023` without a comma. A formula with such a criterion is unsupported. A day
/// without a year (`5-9`) is in this year.
///
/// `canvas_calc_time` reads a time, which may come after a date. It gives `?` as above, and an error for
/// other text. It writes the number out to 28 places, as a text of 15 digits is not the number that a
/// cell holds. Hours, minutes or seconds, all digits but for the last one's fraction, are put between
/// other characters to see that `VALUE` does not take a sign, a percent or an exponent in them. Only one
/// of them may be more than a clock shows (`36:00`), and `5:30.5` is minutes and seconds.
///
/// `canvas_calc_when` reads what follows the operator of a criterion with these two, once for all that
/// the others ask. It gives 0 for no date or time, and `.` for text that IronCalc takes for a date.
pub(crate) fn own_functions() -> [(String, String); 5] {
    // Months are found by where they are in these.
    const SHORT: &str = " JAN FEB MAR APR MAY JUN JUL AUG SEP OCT NOV DEC ";
    const LONG: &str = " JANUARY   FEBRUARY  MARCH     APRIL     MAY       JUNE      JULY      \
        AUGUST    SEPTEMBER OCTOBER   NOVEMBER  DECEMBER  ";
    const DAYS: &str = " MON TUE TUES WED THU THUR THURS FRI SAT SUN MONDAY TUESDAY WEDNESDAY THURSDAY \
        FRIDAY SATURDAY SUNDAY ";
    const NUMBERS: &str = "[0-9]{1,4}([-/ ,.]{1,2}[0-9]{1,4})?";
    // `our_l` has the day, month and year in some order, the name of a month being `M` and `our_k` its
    // number. `our_p`, `our_q` and `our_r` are its first part, the one after it when there are three, and
    // the last. IronCalc makes a regular expression anew each time, so these are short.
    let date = format!(
        "LAMBDA(our_x,LET(our_l,SUBSTITUTE(SUBSTITUTE(SUBSTITUTE(SUBSTITUTE(UPPER(TRIM(our_x)),\" -\",\"-\"),\
        \"- \",\"-\"),\
        \" /\",\"/\"),\"/ \",\"/\"),\
        our_w,IFERROR(REGEXEXTRACT(our_l,\"[A-Z]+\"),\"\"),\
        our_k,IF(our_w=\"\",0,IF(our_w=\"SEPT\",99,IFERROR(IF(LEN(our_w)=3,\
        (FIND(\" \"&our_w&\" \",\"{SHORT}\")+3)/4,(FIND(\" \"&our_w&\" \",\"{LONG}\")+9)/10),0))),\
        IF((our_w<>\"\")*(our_k=0),IF(ISNUMBER(FIND(\" \"&our_w&\" \",\"{DAYS}\")),\
        IF(REGEXTEST(our_l,\"^[A-Z]+,? ?([-0-9/ ,]*(JAN|FEB|MAR|APR|MAY|JUN|JUL|AUG|SEP|OCT|NOV|DEC)[A-Z]*\
        [-0-9/ ,]*|[0-9]+[-/][0-9]+[-/][0-9]+)$\")*REGEXTEST(our_l,\"[0-9]\"),\"?\",\"\"),\"\"),\
        LET(our_l,IF(our_k=0,our_l,SUBSTITUTE(our_l,our_w,\"M\",1)),\
        our_is,LAMBDA(our_e,REGEXTEST(our_l,\"^(\"&our_e&\")$\")),\
        our_day,LAMBDA(our_y,our_m,our_d,IF((our_y<1900)+(our_m>12)+(our_m<1),\"\",\
        LET(our_n,IFERROR(DATEVALUE(our_y&\"-\"&our_m&\"-\"&our_d),\"\"),\
        IF(our_n=\"\",\"\",our_n-(our_n<60)*(our_y=1900)&\"\")))),\
        our_year,LAMBDA(our_y,VALUE(our_y)+IF(LEN(our_y)>2,0,IF(VALUE(our_y)<30,2000,1900))),\
        our_p,REGEXEXTRACT(our_l,\"^[^-/ ,]*\"),our_r,REGEXEXTRACT(our_l,\"[^-/ ,]*$\"),\
        our_q,REGEXREPLACE(our_l,\"^[^-/ ,]+[-/ ,]+|[-/ ,]+[^-/ ,]+$\",\"\"),\
        IF(our_k=0,\
        IF(our_is(\"[0-9]{{1,2}}(-[0-9]{{1,2}}-|/[0-9]{{1,2}}/)([0-9]{{1,2}}|[0-9]{{4}})\"),\
        IF((VALUE(our_p)>12)*(LEN(our_r)<3)*(our_day(2000,VALUE(our_q),our_r)<>\"\"),\"?\",\
        our_day(our_year(our_r),VALUE(our_p),our_q)),\
        IF(our_is(\"[0-9]{{4}}(-[0-9]{{1,2}}-|/[0-9]{{1,2}}/)[0-9]{{1,2}}\"),\
        our_day(VALUE(our_p),VALUE(our_q),our_r),\
        IF(our_is(\"[0-9]{{1,2}}[-/]([0-9]{{1,2}}|[0-9]{{4}})\"),\
        IF(VALUE(our_p)>12,\
        IF((LEN(our_r)<3)*(our_day(2000,VALUE(our_r),our_p)<>\"\"),\"?\",\"\"),\
        IF(LEN(our_r)>2,our_day(VALUE(our_r),VALUE(our_p),1),\
        LET(our_n,our_day(YEAR(TODAY()),VALUE(our_p),our_r),\
        IF(our_n=\"\",our_day(our_year(our_r),VALUE(our_p),1),our_n)))),\
        IF(our_is(\"[0-9]{{4}}[-/][0-9]{{1,2}}\"),our_day(VALUE(our_p),VALUE(our_r),1),\
        IF(our_is(\"[0-9]{{1,2}}[-/][0-9]{{1,2}}[-/]([0-9]{{1,2}}|[0-9]{{4}})\
        |[0-9]{{4}}[-/][0-9]{{1,2}}[-/][0-9]{{1,2}}|[0-9]+ [0-9]+/[0-9]+\"),\"?\",\"\"))))),\
        IF(IF(our_k=99,FALSE,our_is(\"[0-9]{{1,2}}(-M-|/M/| M )([0-9]{{2}}|[0-9]{{4}})\")),\
        our_day(our_year(our_r),our_k,our_p),\
        IF(IF(our_k=99,FALSE,our_is(\"M [0-9]{{1,2}}, ?[0-9]{{4}}\")),our_day(VALUE(our_r),our_k,our_q),\
        IF(IF(our_k=99,FALSE,our_is(\"M[-/ ]([0-9]{{1,2}}|[0-9]{{4}})\")),\
        IF(LEN(our_r)>2,our_day(VALUE(our_r),our_k,1),\
        LET(our_n,our_day(YEAR(TODAY()),our_k,our_r),\
        IF(our_n=\"\",our_day(our_year(our_r),our_k,1),our_n))),\
        LET(our_n,IF(IF(our_k=99,FALSE,our_is(\"[0-9]{{1,2}}[-/ ]M\")),\
        our_day(YEAR(TODAY()),our_k,our_p),\"\"),\
        IF(our_n<>\"\",our_n,IF(our_is(\"({NUMBERS}[-/ ,.]{{0,2}})?M[.]?([-/ ,.]{{0,2}}{NUMBERS})?\"),\
        IF(REGEXTEST(our_l,\"[0-9]\"),\"?\",\"\"),\"\")))))))))))"
    );
    const TIME: &str = "\
        LAMBDA(our_x,LET(our_y,REGEXREPLACE(UPPER(TRIM(our_x)),\" ?: ?\",\":\"),our_e,FIND(\":\",our_y),\
        our_h,LEFT(our_y,our_e-1),\
        our_g,ISNUMBER(VALUE(\"1\"&our_h&\".0E1\"))*(RIGHT(our_y)<>\"M\"),\
        our_z,IF(our_g,\"\",REGEXREPLACE(our_y,\"(^| )[0-9]+(:[0-9.]*)*( ?[AP]M)?$\",\"\")),\
        our_j,MID(our_y,LEN(our_z)+1,LEN(our_y)),\
        our_d,IF(our_z=\"\",IF(REGEXTEST(our_y,\"^[0-9]+(:[0-9.]+)+( ?[AP]M)? .*[0-9]\"),\"?\",\"0\"),\
        our_date(our_z)),IF(our_d=\"?\",\"?\",LET(our_d,VALUE(our_d)\
        +IF((our_z=\"\")+(RIGHT(our_y)=\"M\"),0,INT(VALUE(REGEXEXTRACT(our_j,\"[0-9]+\"))/24)),\
        our_m,IF(our_g,LET(our_r,MID(our_y,our_e+1,LEN(our_y)),our_f,FIND(\":\",our_r),\
        our_a,IF(ISNUMBER(our_f),LEFT(our_r,our_f-1),our_r),\
        our_b,IF(ISNUMBER(our_f),MID(our_r,our_f+1,LEN(our_r)),\"0\"),\
        IF(ISNUMBER(FIND(\",\",our_y))+ISERROR(VALUE(\"1\"&our_b&\"E1\"))\
        +ISERROR(VALUE(\"1\"&our_a&IF(ISNUMBER(our_f),\".0E1\",\"E1\"))),#VALUE!,\
        LET(our_h,VALUE(our_h),our_a,VALUE(our_a),our_b,VALUE(our_b),\
        IF((((our_h>23)+(our_a>=60)+(our_b>=60))>1)\
        +(MAX(our_h,our_a,our_b)>=10000),#VALUE!,\
        IF(ISNUMBER(our_f),our_h*3600000+our_a*60000+ROUND(our_b*1000,0),\
        IF(ISNUMBER(FIND(\".\",our_r)),our_h*60000+ROUND(our_a*1000,0),our_h*3600000+our_a*60000)))))),\
        ROUND(TIMEVALUE(our_j)*86400000,0)),\
        our_i,INT(our_m/86400000),\
        our_p,(our_m-our_i*86400000)*10000000,our_q,INT(our_p/86400000),\
        our_s,(our_p-our_q*86400000)*10000000,our_t,INT(our_s/86400000),\
        our_u,(our_s-our_t*86400000)*10000000,our_v,INT(our_u/86400000),\
        our_w,INT((our_u-our_v*86400000)*10000000/86400000),\
        (our_d+our_i)&\".\"&MID(10000000+our_q,2,7)&MID(10000000+our_t,2,7)\
        &MID(10000000+our_v,2,7)&MID(10000000+our_w,2,7)))))";
    const SPLIT: &str = "\
        our_o,IF((LEFT(our_c,2)=\"<=\")+(LEFT(our_c,2)=\">=\")+(LEFT(our_c,2)=\"<>\"),LEFT(our_c,2),\
        IF((LEFT(our_c)=\"<\")+(LEFT(our_c)=\">\")+(LEFT(our_c)=\"=\"),LEFT(our_c),\"\")),\
        our_x,MID(our_c,LEN(our_o)+1,LEN(our_c))";
    let when = format!(
        "LAMBDA(our_c,LET({SPLIT},our_v,ISNUMBER(VALUE(TRIM(our_x))),\
        our_h,ISNUMBER(FIND(\"-\",our_x,2))+ISNUMBER(FIND(\"/\",our_x))\
        +ISNUMBER(FIND(\".\",our_x,FIND(\".\",our_x)+1))>0,\
        IFERROR(IF(IF((our_o=\"\")+(our_o=\"=\")+(our_o=\"<>\")+NOT(our_v),FALSE,\
        (VALUE(TRIM(our_x))>366)*(TRIM(our_x)<\"A\")*ISERROR(FIND(\".\",our_x))),0,\
        IF(ISNUMBER(FIND(\":\",our_x))+(RIGHT(TRIM(our_x))=\"M\"),our_time(our_x),\
        IF(IF(our_v,our_h,ISNUMBER(VALUE(LEFT(TRIM(our_x))))+ISNUMBER(VALUE(RIGHT(TRIM(our_x))))),\
        LET(our_d,our_date(our_x),IF(our_d<>\"\",our_d,\
        IF(our_v,IF(REGEXTEST(our_x,\"[0-9][-/.][0-9]+[-/.][0-9]\"),\".\",0),0))),0))),0)))"
    );
    // After `<` or `>` IronCalc reads a whole date and a number well enough by itself, and faster.
    // `our_t` is what `canvas_calc_when` gave.
    let read = format!(
        "{SPLIT},\
        our_u,IF(ISTEXT(our_t),our_t=\"?\",FALSE),our_k,IF(ISTEXT(our_t),our_t=\".\",FALSE),\
        our_g,IF(ISTEXT(our_t),LEN(our_x)-LEN(SUBSTITUTE(SUBSTITUTE(our_x,\"-\",\"\"),\"/\",\"\"))=2,FALSE),\
        our_v,IF(ISTEXT(our_t),our_t,VALUE(TRIM(our_x))),\
        our_n,NOT(OR(our_u,our_k,ISERROR(our_v))),\
        our_s,ISTEXT(our_t)*our_n+our_n*(ISNUMBER(FIND(\"%\",our_x))+ISNUMBER(FIND(\"$\",our_x))\
        +ISNUMBER(FIND(\",\",our_x)))>0,\
        our_b,(our_x=\"TRUE\")+(our_x=\"FALSE\")>0"
    );
    let odd = format!(
        "LAMBDA(our_c,our_t,IF(ISTEXT(our_c),LET({read},IF(our_x=\"\",our_c=\"=\",\
        IF(OR(our_u,our_k),1,IF(our_n,our_s,(LEN(our_o)=2)+ISNUMBER(FIND(\"~~\",our_x))+our_b*((our_o=\"<\")+(our_o=\">\")))))+0),0))"
    );
    // Text that is compared with `<>` as it stands: no number, wildcard, error or TRUE.
    let text = "NOT(OR(our_n,our_b,ISNUMBER(FIND(\"*\",our_x)),ISNUMBER(FIND(\"?\",our_x)),\
        ISNUMBER(FIND(\"|\"&our_x&\"|\",\"|#REF!|#NAME?|#VALUE!|#DIV/0!|#N/A|#NUM!|#ERROR!|#N/IMPL!|\
        #SPILL!|#CALC!|#CIRC!|#NULL!|\"))))";
    let whole = "OR(ISNUMBER(FIND(\"*\",our_x)),ISNUMBER(FIND(\"?\",our_x)),LEFT(our_x)=\"=\",\
        LEFT(our_x)=\">\")";
    // `~~` is a tilde, which IronCalc knows only beside a wildcard.
    let tilde = "IF(ISNUMBER(FIND(\"*\",our_x))+ISNUMBER(FIND(\"?\",our_x)),our_c,\
        SUBSTITUTE(our_c,\"~~\",\"~\"))";
    let first = format!(
        "IF(our_x=\"\",our_c,IF(OR(our_u,AND(our_k,LEN(our_o)>0,our_o<>\"=\",\
        OR(our_o<>\"<>\",ISNUMBER(FIND(\".\",our_x))))),{UNSURE},\
        IF(AND(our_k,our_o<>\"<>\"),our_x&\"*\",\
        IF(our_o=\"<>\",IF(AND(OR(our_s,{text}),LEFT(our_x)=UNICHAR(10)),#VALUE!,\
        IF(our_g,\"<>\"&SUBSTITUTE(SUBSTITUTE(our_x,\"-\",\"?\",1),\"/\",\"?\",1),{tilde})),\
        IF(our_s,our_o&our_v,\
        IF(our_n+(LEN(our_o)=0)+(our_o=\"=\"),{tilde},\
        IF(our_b,IF(LEFT(our_o)=\"<\",IF(AND(our_o=\"<=\",our_x=\"TRUE\"),\"TRUE\",\
        IF(OR(our_o=\"<=\",our_x=\"TRUE\"),\"FALSE\",\"<\")),\
        IF(OR(our_o=\">=\",our_x=\"FALSE\"),\"TRUE\",\"<\")),\
        IF(LEN(our_o)=1,our_c,\
        IF({whole},IF(our_o=\"<=\",\">=\",\"<=\")&our_x,LEFT(our_o)&our_x)))))))))"
    );
    let second = format!(
        "IF(our_x=\"\",\"<\",\
        IF(our_o=\"<>\",IF(OR(our_s,{text}),\"<>*\",\"<\"),\
        IF((our_o=\"\")+(our_o=\"=\"),IF(our_s,IF(our_g,our_x&\"*\",\"=\"&our_x),\"<\"),\
        IF(OR(our_n,LEN(our_o)=1),\"<\",\
        IF(our_b,IF((our_o=\"<=\")=(our_x=\"TRUE\"),\"FALSE\",\"<\"),\
        IF({whole},\"<\",\"=\"&our_x))))))"
    );
    let besides = format!(
        "IF(our_c=\"=\",\"<>*\",\
        IF(AND(OR(our_g,our_k),OR(our_o=\"\",our_o=\"=\"),our_w=IF(our_k,3,4)),\"<>\"&our_x&\"?*\",\
        IF(AND(our_o=\"<>\",our_x<>\"\",OR(our_s,{text})),\
        IF(our_w=3,\"*\",IF(our_s,\"<>\"&our_v,\
        IF(ISNUMBER(FIND(UNICHAR(10),our_x)),\"<>?\"&MID(our_x,2,LEN(our_x)),{ANY}))),{ANY})))"
    );
    let part = format!(
        "LAMBDA(our_c,our_t,our_w,IF(ISTEXT(our_c),LET({read},\
        IF(our_w=1,{first},IF(our_w=2,{second},{besides}))),IF(our_w=1,our_c,IF(our_w=2,\"<\",{ANY}))))"
    );
    [("date", date), ("time", TIME.to_string()), ("when", when), ("odd", odd), ("part", part)]
        .map(|(name, text)| (format!("{OURS}{name}"), text.replace("our_", OURS)))
}

/// Gives `#UNSUPPORTED!`, as IronCalc has not written this function. `UNSURE_NOTE` is what it says.
const UNSURE: &str = "FORECAST.ETS.STAT()";
pub(crate) const UNSURE_NOTE: &str = "FORECAST.ETS.STAT not implemented";

/// Whether a criterion needs a closer look. Most are numbers, or begin with a letter. Of those only a
/// month or a day of the week matters, with a digit or `PM` at the end.
fn closer(criterion: &str) -> String {
    let c = criterion;
    format!(
        "IF(ISTEXT({c}),IF((LEFT({c})<\"A\")+ISNUMBER(FIND(\"~~\",{c})),TRUE,\
        IF(ISNUMBER(VALUE(RIGHT(TRIM({c}))))+(RIGHT(TRIM({c}))=\"M\"),\
        ISNUMBER(FIND(UPPER(LEFT({c},3)),\"JAN FEB MAR APR MAY JUN JUL AUG SEP OCT NOV DEC \
        MON TUE WED THU FRI SAT SUN\")),FALSE)),FALSE)"
    )
}

/// A criterion that any cell meets.
const ANY: &str = "\"<>\"&UNICHAR(1)&\"*\"";

/// Where a function with criteria has its values, and each range with its criterion.
fn criteria(kind: &str, given: usize) -> Option<(usize, Vec<(usize, usize)>)> {
    match kind {
        "countif" if given == 2 => Some((0, vec![(0, 1)])),
        "sumif" | "averageif" if given == 2 => Some((0, vec![(0, 1)])),
        "sumif" | "averageif" if given == 3 => Some((2, vec![(0, 1)])),
        "countifs" if given >= 2 && given.is_multiple_of(2) => {
            Some((0, (0..given).step_by(2).map(|at| (at, at + 1)).collect()))
        }
        "sumifs" | "averageifs" | "maxifs" | "minifs" if given >= 3 && !given.is_multiple_of(2) => {
            Some((0, (1..given).step_by(2).map(|at| (at, at + 1)).collect()))
        }
        _ => None,
    }
}

/// Whether a criterion is written in the formula, and one that IronCalc gets right.
fn plain(criterion: &Node) -> bool {
    match criterion {
        Node::NumberKind(_) | Node::BooleanKind(_) | Node::EmptyArgKind => true,
        Node::ArrayKind(rows) => rows.iter().flatten().all(|value| match value {
            ArrayNode::String(text) => plain_text(text),
            _ => true,
        }),
        Node::StringKind(text) => plain_text(text),
        _ => false,
    }
}

fn plain_text(text: &str) -> bool {
    let two = ["<=", ">=", "<>"].into_iter().find(|sign| text.starts_with(sign));
    let sign = two.or(["<", ">", "="].into_iter().find(|sign| text.starts_with(sign)));
    let sign = sign.unwrap_or_default();
    let rest = &text[sign.len()..];
    if rest.is_empty() {
        return sign != "=";
    }
    if rest.parse::<f64>().is_ok_and(f64::is_finite) {
        return true;
    }
    let time = rest.contains(char::is_numeric) && rest.trim_end().ends_with(['m', 'M'])
        || rest.match_indices(':').any(|(at, _)| {
            rest[..at].trim_end().ends_with(char::is_numeric)
                && rest[at + 1..].trim_start().starts_with(char::is_numeric)
        });
    if time || dated(rest) && !(sign.starts_with(['<', '>']) && sign != "<>" && whole_date(rest)) {
        return false;
    }
    if rest.contains(['%', '$', ',']) || rest.contains("~~") {
        return false;
    }
    match sign {
        "<" | ">" => !["true", "false"].contains(&&rest.to_lowercase()[..]),
        "<>" => rest.contains(['*', '?']),
        "<=" | ">=" => false,
        _ => true,
    }
}

/// Whether text could be a date: digits with a month or with a sign between them.
fn dated(text: &str) -> bool {
    const MONTHS: [&str; 12] =
        ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let lower = text.to_lowercase();
    text.contains(char::is_numeric)
        && (MONTHS.iter().any(|month| lower.contains(month))
            || text.match_indices(['-', '/', '.']).any(|(at, sign)| {
                text[..at].trim_end().ends_with(char::is_numeric)
                    && text[at + 1..].trim_start().starts_with(char::is_numeric)
                    && (sign != "." || text.matches('.').count() > 1)
            }))
}

/// Whether text is a date that IronCalc reads as Excel does: `7/31/2023` or `2023-07-31`.
fn whole_date(text: &str) -> bool {
    let sign = if text.contains('/') { '/' } else { '-' };
    let parts: Vec<&str> = text.split(sign).collect();
    let [first, second, third] = parts[..] else { return false };
    let (year, month, day) =
        if first.len() == 4 { (first, second, third) } else { (third, first, second) };
    let number = |part: &str, long: usize| {
        let digits = part.len() <= long && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse::<u32>().ok()).flatten().unwrap_or(0)
    };
    year.len() == 4
        && (1901..=9999).contains(&number(year, 4))
        && (1..=12).contains(&number(month, 2))
        && (1..=28).contains(&number(day, 2))
}

/// The text in a criterion such as `<>text`, when that is all it can mean.
fn other_text(criterion: &Node) -> Option<&str> {
    let Node::StringKind(text) = criterion else { return None };
    let rest = text.strip_prefix("<>")?;
    let simple =
        |c: char| c.is_alphabetic() || matches!(c, ' ' | '-' | '_' | '&' | '\'' | '(' | ')');
    let logical = ["true", "false"].contains(&&rest.to_lowercase()[..]);
    (rest.contains(char::is_alphabetic) && rest.chars().all(simple) && !logical).then_some(rest)
}

fn too_many(kind: &str) -> Problem {
    let name = kind.to_uppercase();
    let why = format!(
        "{name} is not supported with this many criteria that Excel reads in a way of its own."
    );
    Problem { uses: vec![name], ..Problem::unsupported(why) }
}

/// What a term with no cells comes to.
fn nothing(kind: &str) -> &'static str {
    match kind {
        "maxifs" => "-1E+308",
        "minifs" => "1E+308",
        _ => "0",
    }
}

/// Makes a term from its ranges and criteria (`,range,criterion` and so on).
type Term<'a> = &'a dyn Fn(&str) -> String;

/// A function with criteria from several terms, no cell being in two. `terms` lists them.
fn total(kind: &str, values: usize, terms: &dyn Fn(Term) -> String) -> String {
    let count = |asked: &str| format!("COUNTIFS({})", &asked[1..]);
    let sum = |asked: &str| format!("SUMIFS(in_{values}{asked})");
    // How many numbers there are.
    let numbers = |asked: &str| format!("COUNTIFS(in_{values},\">=-1E+308\"{asked})");
    match kind {
        "countif" | "countifs" => format!("SUM({})", terms(&count)),
        "sumif" | "sumifs" => format!("SUM({})", terms(&sum)),
        "averageif" | "averageifs" => format!("SUM({})/SUM({})", terms(&sum), terms(&numbers)),
        _ => {
            let (name, of) = (kind.to_uppercase(), &kind[..3]);
            let worst = nothing(kind);
            let best = |asked: &str| {
                format!(
                    "LET(our_b,{name}(in_{values}{asked}),\
                    IF(ISERROR(our_b),our_b,IF({}=0,{worst},our_b)))",
                    numbers(asked)
                )
            };
            format!("LET(our_t,{}({}),IF(our_t={worst},0,our_t))", of.to_uppercase(), terms(&best))
        }
    }
}

fn is_in(list: &str, name: &str) -> bool {
    list.contains(&format!(" {name} "))
}

fn single(kind: &str) -> Option<Single> {
    Some(match kind {
        "countif" | "sumif" | "averageif" | "large" | "small" | "percentilecompat"
        | "percentileexc" | "percentileinc" | "quartilecompat" | "quartileexc" | "quartileinc" => {
            Single::At(&[1])
        }
        "match" | "xmatch" | "rankavg" | "rankcompat" | "rankeq" => Single::At(&[0]),
        "countifs" => Single::EverySecond(1),
        "sumifs" | "averageifs" | "maxifs" | "minifs" => Single::EverySecond(2),
        kind if is_in(OF_ONE_VALUE, kind) => Single::All,
        _ => return None,
    })
}

/// What a variable of the formula holds.
#[derive(Clone)]
enum Holds {
    One,
    Many,
    /// The parameter of a LAMBDA whose calls are elsewhere.
    Unknown,
    /// A LAMBDA, which it is called by.
    Lambda(Node),
}

/// The rows of each sheet that do not show, in order.
#[derive(Default)]
pub(crate) struct Hidden {
    /// Those a person hid: `SUBTOTAL(109,…)` leaves them out and `SUBTOTAL(9,…)` does not.
    pub by_hand: Vec<Vec<u32>>,
    /// Those a filter hides, which both leave out.
    pub filtered: Vec<Vec<u32>>,
}

/// The conditions of each `IF` around a node, and whether it is where they are true.
type Taken = Vec<(Node, bool)>;

/// Changes a formula into the one to run.
pub(crate) struct Rewrite<'a> {
    /// One that knows no names or tables of the workbook, for formulas of our own.
    pub parser: &'a mut Parser<'static>,
    /// What it has read, by text: many cells need the same.
    pub templates: &'a mut HashMap<String, Node>,
    pub at: &'a CellReferenceRC,
    pub cell: Cell,
    /// Whole columns are cut to this many rows.
    pub rows: u32,
    /// The rows that do not show.
    pub hidden: &'a Hidden,
    /// Whether a whole column was cut.
    pub cut: bool,
    /// How many ranges went in for those of a `SUBTOTAL`.
    pub pieces: usize,
    pub changed: bool,
    /// Whether a function around the node may hide an error.
    muffled: bool,
    taken: Taken,
    /// The criteria that may turn out to be unsupported without a sign of it, whether each is many, and
    /// when it is used. Those in a `LET` or `LAMBDA` are not here, as they may need its variables.
    doubtful: Vec<(Node, bool, Taken)>,
    /// The variables around the node, in lower case.
    bound: Vec<(String, Holds)>,
    /// Whether a variable of a LAMBDA whose calls cannot be followed is used as one value, and whether
    /// such a LAMBDA is called with many.
    used_as_one: bool,
    called_with_many: bool,
}

impl<'a> Rewrite<'a> {
    pub fn new(
        parser: &'a mut Parser<'static>,
        templates: &'a mut HashMap<String, Node>,
        at: &'a CellReferenceRC,
        cell: Cell,
        rows: u32,
        hidden: &'a Hidden,
    ) -> Self {
        Self {
            parser,
            templates,
            at,
            cell,
            rows,
            hidden,
            cut: false,
            pieces: 0,
            changed: false,
            muffled: false,
            taken: Vec::new(),
            doubtful: Vec::new(),
            bound: Vec::new(),
            used_as_one: false,
            called_with_many: false,
        }
    }

    /// The formula to run, or `None` when it runs as it is. For a formula that is not too deep.
    pub fn run(&mut self, node: &Node) -> Result<Option<Node>, Problem> {
        if !concerns(node) {
            return Ok(None);
        }
        let mut copy = node.clone();
        self.go(&mut copy)?;
        if !self.doubtful.is_empty() {
            let (mut doubt, mut given) = (Vec::new(), Vec::new());
            for (at, (criterion, many, taken)) in
                std::mem::take(&mut self.doubtful).into_iter().enumerate()
            {
                let unread = |name: &str| {
                    let closer = closer(name);
                    format!("IF({closer},ISERROR(our_part({name},our_when({name}),1)),FALSE)")
                };
                let mut text = if many {
                    format!("OR(MAP(in_{at},LAMBDA(our_c,{})))", unread("our_c"))
                } else {
                    unread(&format!("in_{at}"))
                };
                given.push((format!("in_{at}"), criterion));
                for (place, (condition, when)) in taken.into_iter().enumerate().rev() {
                    let name = format!("in_{at}_{place}");
                    let (yes, no) = if when { (&text[..], "FALSE") } else { ("FALSE", &text[..]) };
                    text = format!("IF({name},{yes},{no})");
                    given.push((name, condition));
                }
                // An error in a condition is what the formula comes to anyway.
                doubt.push(format!("IFERROR({text},FALSE)"));
            }
            given.push(("in_all".into(), copy));
            copy = self.build(&format!("IF(OR({}),{UNSURE},in_all)", doubt.join(",")), given);
        }
        if self.used_as_one && self.called_with_many {
            return Err(Problem::unsupported(
                "A LAMBDA is given many values where it takes one. Use MAP to call it for each.",
            ));
        }
        Ok(self.changed.then_some(copy))
    }

    fn go(&mut self, node: &mut Node) -> Result<(), Problem> {
        let muffled = self.muffled;
        // Those with criteria are not on the list: they compare an error like any other value.
        self.muffled |= called(node).is_some_and(|kind| !PASS_ERRORS_ON.contains(&&kind[..]));
        self.inside(node)?;
        self.muffled = muffled;
        let kind = called(node).unwrap_or_default().to_lowercase();
        if matches!(kind.as_str(), "" | "let") { Ok(()) } else { self.function(node, &kind) }
    }

    /// Go through what is in a node.
    fn inside(&mut self, node: &mut Node) -> Result<(), Problem> {
        let outside = self.bound.len();
        let kind = called(node).unwrap_or_default().to_lowercase();
        match node {
            Node::FunctionKind { args, .. } if kind == "let" => {
                for at in 0..args.len() {
                    if at % 2 == 1 || at + 1 == args.len() {
                        self.go(&mut args[at])?;
                    }
                    if at % 2 == 1
                        && let Node::NamedVariableKind { name, .. } = &args[at - 1]
                    {
                        let holds = self.holds(&args[at]);
                        self.bound.push((name.to_lowercase(), holds));
                    }
                }
                self.bound.truncate(outside);
            }
            Node::LambdaCallKind { lambda, args } => {
                for arg in &mut *args {
                    self.go(arg)?;
                }
                let given: Vec<Holds> = args.iter().map(|arg| self.holds(arg)).collect();
                self.lambda(lambda, |at| given.get(at).cloned().unwrap_or(Holds::One))?;
            }
            Node::LambdaDefKind { .. } => {
                // Bound to a variable, to be called by it.
                self.lambda(node, |_| Holds::Unknown)?;
            }
            Node::NamedFunctionKind { args, .. } => {
                for arg in &mut *args {
                    self.go(arg)?;
                    self.called_with_many |= self.many(arg);
                }
            }
            Node::FunctionKind { args, .. } if kind == "if" => {
                for at in 0..args.len() {
                    // One value chooses between the two. An array may take both.
                    let chosen = at > 0 && self.bound.is_empty() && !self.many(&args[0]);
                    if chosen {
                        self.taken.push((args[0].clone(), at == 1));
                    }
                    self.go(&mut args[at])?;
                    if chosen {
                        self.taken.pop();
                    }
                }
            }
            Node::FunctionKind { args, .. } => {
                // The helpers that call a LAMBDA with a row or a column at a time.
                let rows = kind == "byrow" || kind == "bycol";
                for arg in &mut *args {
                    if let Node::LambdaDefKind { .. } = arg {
                        self.lambda(arg, |_| if rows { Holds::Many } else { Holds::One })?;
                    } else {
                        self.go(arg)?;
                    }
                }
            }
            _ => {
                for child in children_mut(node) {
                    self.go(child)?;
                }
            }
        }
        Ok(())
    }

    /// Go through a LAMBDA whose parameters hold these.
    fn lambda(&mut self, node: &mut Node, holds: impl Fn(usize) -> Holds) -> Result<(), Problem> {
        let outside = self.bound.len();
        let names = parameter_names(node);
        self.bound.extend(names.into_iter().enumerate().map(|(at, name)| (name, holds(at))));
        if let Node::LambdaDefKind { body, .. } = node {
            self.go(body)?;
        } else {
            self.go(node)?;
        }
        self.bound.truncate(outside);
        Ok(())
    }

    fn function(&mut self, node: &mut Node, kind: &str) -> Result<(), Problem> {
        let Node::FunctionKind { args, .. } = node else { return Ok(()) };
        // One cell is a range too, which IronCalc refuses here.
        let ranges: &[usize] = match kind {
            "countif" | "sumif" | "averageif" => &[0],
            "match" | "xmatch" | "vlookup" | "hlookup" | "lookup" => &[1],
            "xlookup" => &[1, 2],
            _ => &[],
        };
        for &at in ranges {
            if let Some(arg) = args.get_mut(at) {
                self.changed |= as_range(arg);
            }
        }
        if is_in(SKIP_BLANKS, kind) {
            // Not the results of a LOOKUP: it needs them only by position.
            let count = if kind == "lookup" { 2 } else { args.len() };
            for arg in args.iter_mut().take(count) {
                if cut_rows(arg, self.cell, self.rows) {
                    self.cut = true;
                    self.changed = true;
                }
            }
        }

        let many: Vec<bool> = args.iter().map(|arg| self.many(arg)).collect();
        let refused = match kind {
            // A list of holidays comes third.
            "networkdays" | "workday" => many.iter().take(2).any(|many| *many),
            // Excel used only the first value in some of these, and it is not known when.
            "vlookup" | "hlookup" | "xlookup" | "lookup" => many.first() == Some(&true),
            "index" => many.iter().skip(1).any(|many| *many),
            kind => is_in(NOT_MANY, kind) && many.contains(&true),
        };
        if refused {
            let name = kind.to_uppercase();
            let why = format!("{name} is not supported with many values where it takes one.");
            return Err(Problem { uses: vec![name], ..Problem::unsupported(why) });
        }
        if self.muffled
            && self.bound.is_empty()
            && let Some((_, pairs)) = criteria(kind, args.len())
        {
            let unsure = |at: &usize| !plain(&args[*at]) && other_text(&args[*at]).is_none();
            let unsure = pairs.iter().map(|(_, at)| *at).filter(unsure);
            self.doubtful.extend(unsure.map(|at| (args[at].clone(), many[at], self.taken.clone())));
        }
        let lift: Vec<usize> = match single(kind) {
            Some(which) => {
                let takes_one = |at: usize| match which {
                    Single::All => true,
                    Single::At(list) => list.contains(&at),
                    Single::EverySecond(first) => at >= first && (at - first).is_multiple_of(2),
                };
                for (at, arg) in args.iter().enumerate() {
                    self.used_as_one |= takes_one(at) && !many[at] && self.may_be_many(arg);
                }
                (0..args.len()).filter(|&at| many[at] && takes_one(at)).collect()
            }
            // The answers may be ranges when what chooses between them is one value.
            None if kind == "ifs" && many.iter().step_by(2).any(|m| *m)
                || kind == "switch" && many.first() == Some(&true) =>
            {
                (0..args.len()).filter(|&at| many[at]).collect()
            }
            None => Vec::new(),
        };
        if lift.is_empty() {
            return match kind {
                "subtotal" => self.subtotal(node),
                kind if criteria(kind, args.len()).is_some() => self.criteria(node, kind, &[]),
                "xlookup" | "xmatch" => self.xlookup(node, kind == "xlookup"),
                kind if is_in(NO_ARRAYS, kind) => self.aggregate(node, kind),
                kind => self.lookup(node, kind),
            };
        }

        // F(a, b) becomes MAP(a, LAMBDA(v, F(v, b))).
        let has_criteria = criteria(kind, args.len()).is_some();
        let plain: Vec<usize> = lift.iter().copied().filter(|&at| plain(&args[at])).collect();
        let mut arrays = Vec::new();
        for (count, &at) in lift.iter().enumerate() {
            let name = format!("{OURS}{count}");
            let variable = Node::NamedVariableKind { name, id: None };
            arrays.push(std::mem::replace(&mut args[at], variable));
        }
        let sizes: Vec<_> = arrays.iter().map(|array| size(array, self.cell)).collect();
        if kind == "xmatch" {
            self.xlookup(node, false)?;
        } else if has_criteria {
            self.criteria(node, kind, &plain)?;
        } else {
            self.lookup(node, kind)?;
        }
        let body = std::mem::replace(node, Node::EmptyArgKind);
        let list =
            |of: &dyn Fn(usize) -> String| (0..arrays.len()).map(of).collect::<Vec<_>>().join(",");
        let lambda = format!("LAMBDA({},in_body)", list(&|n| format!("our_{n}")));
        let text =
            if sizes.iter().all(|size| *size == sizes[0] && (size.is_some() || lift.len() == 1)) {
                format!("MAP({},{lambda})", list(&|n| format!("in_{n}")))
            } else {
                // MAP takes arrays of one size. Excel repeats a single row, column or value to fit.
                let first = "ROWS(our_a0)";
                let fits =
                    list(&|n| format!("ROWS(our_a{n})={first},COLUMNS(our_a{n})=COLUMNS(our_a0)"));
                let one = list(&|n| {
                    format!(
                        "IF(TYPE(our_a{n})=64,IF(OR(AND(ROWS(our_a{n})>1,our_r>ROWS(our_a{n})),\
                    AND(COLUMNS(our_a{n})>1,our_c>COLUMNS(our_a{n}))),NA(),\
                    INDEX(our_a{n},IF(ROWS(our_a{n})=1,1,our_r),\
                    IF(COLUMNS(our_a{n})=1,1,our_c))),our_a{n})"
                    )
                });
                format!(
                    "LET(our_f,{lambda},{},IF(AND({fits}),MAP({},our_f),\
                MAKEARRAY(MAX({}),MAX({}),LAMBDA(our_r,our_c,our_f({one})))))",
                    list(&|n| format!("our_a{n},in_{n}")),
                    list(&|n| format!("our_a{n}")),
                    list(&|n| format!("ROWS(our_a{n})")),
                    list(&|n| format!("COLUMNS(our_a{n})")),
                )
            };
        let mut given: Vec<(String, Node)> =
            arrays.into_iter().enumerate().map(|(n, array)| (format!("in_{n}"), array)).collect();
        given.push(("in_body".into(), body));
        *node = self.build(&text, given);
        Ok(())
    }

    /// Approximate lookups, by a search that skips what Excel skips.
    fn lookup(&mut self, node: &mut Node, kind: &str) -> Result<(), Problem> {
        let Node::FunctionKind { args, .. } = node else { return Ok(()) };
        // Every argument goes in once, by way of a variable: lookups within lookups would double in size
        // at each level.
        // The last value of the kind sought that is not past it, in a list that goes up and in one that
        // goes down. Text sorts after numbers, and logical values after text.
        const UP: &str = "(our_r>=IF(ISTEXT(our_v),\"\",IF(ISLOGICAL(our_v),FALSE,-1E+307)))\
            *(our_r<=our_v)";
        const DOWN: &str = "IF(ISLOGICAL(our_v),1,IF(ISTEXT(our_v),our_r<FALSE,our_r<\"\"))\
            *(our_r>=our_v)";
        // That goes through the list several times. IronCalc's own search is much faster, and right when
        // the list is sorted and what it finds is not a blank or of another kind. A list that is not
        // sorted is searched for something past all of it, to find its last value: for a constant.
        let fixed = matches!(args.get(1), Some(Node::RangeKind { .. }));
        let fast = fixed && args.first().is_some_and(varies);
        let one =
            args.get(1).and_then(|list| size(list, self.cell)).is_some_and(|(rows, columns)| {
                match kind {
                    "vlookup" => rows == 1,
                    "hlookup" => columns == 1,
                    _ => rows == 1 && columns == 1,
                }
            });
        let cell = args.get(1).and_then(|list| size(list, self.cell)) == Some((1, 1));
        let search = |up: bool| {
            let (test, near) = if up { (UP, -1) } else { (DOWN, 1) };
            if one {
                // Not a list but a value, in which IronCalc does not look.
                return format!("IF(ISERROR(our_v),our_v,IF((our_r<>\"\")*{test},1,NA()))");
            }
            let found = format!("XMATCH(1,(our_r<>\"\")*{test},0,-1)");
            if !fast {
                return format!("IF(ISERROR(our_v),our_v,{found})");
            }
            format!(
                "IF(ISERROR(our_v),our_v,LET(our_p,XMATCH(our_v,our_r,{near},-1),\
                IF(ISNA(our_p),our_p,IF(ISBLANK(INDEX(our_r,our_p))\
                +(TYPE(INDEX(our_r,our_p))<>TYPE(our_v)),{found},our_p))))"
            )
        };
        let (up, down) = (search(true), search(false));
        let name = kind.to_uppercase();
        let text = match (kind, args.len()) {
            ("match", 2 | 3) => {
                let near = match args.get(2).map_or(Some(1.0), constant) {
                    Some(0.0) => return Ok(()),
                    Some(n) if n > 0.0 => up,
                    Some(_) => down,
                    None => format!("IF(our_t>0,{up},IF(our_t<0,{down},MATCH(our_v,our_r,0)))"),
                };
                format!("LET(our_v,in_0,our_r,in_1,our_t,in_2,IF(ISBLANK(our_v),NA(),{near}))")
            }
            ("vlookup" | "hlookup", 3 | 4) => {
                let flag = args.get(3).map_or(Some(1.0), |flag| match flag {
                    // Written in the formula these are read as logical values, and in a cell they are not.
                    Node::StringKind(text) if text.eq_ignore_ascii_case("true") => Some(1.0),
                    Node::StringKind(text) if text.eq_ignore_ascii_case("false") => Some(0.0),
                    flag => constant(flag),
                });
                let (keys, place, last, lines) = if kind == "vlookup" {
                    ("INDEX(our_a,0,1)", "in_place,our_c", "COLUMNS(our_a)", "ROWS(our_a)")
                } else {
                    ("INDEX(our_a,1,0)", "our_c,in_place", "ROWS(our_a)", "COLUMNS(our_a)")
                };
                // The place asked for is checked before anything is sought.
                let answer = |found: &str| {
                    let place = place.replace("in_place", found);
                    format!("IF(our_c<1,#VALUE!,IF(our_c>={last}+1,#REF!,INDEX(our_a,{place})))")
                };
                let near = if cell {
                    format!(
                        "LET(our_r,our_a,\
                        IF(our_c<1,#VALUE!,IF(our_c<2,IF(ISERROR({up}),{up},our_a),#REF!)))"
                    )
                } else {
                    format!("LET(our_r,{},{})", if fixed { "in_edge" } else { keys }, answer(&up))
                };
                // IronCalc would find a blank cell for 0, which its MATCH does not, and takes far longer.
                let exact = if cell {
                    format!("IF(ISBLANK(our_a),NA(),{name}(our_v,in_1,our_c,FALSE))")
                } else {
                    // The list goes in without a variable, which would hold the value of a lone cell.
                    let found =
                        |list: &str| answer(&format!("MATCH(IF(ISBLANK(our_v),0,our_v),{list},0)"));
                    if fixed {
                        found("in_edge")
                    } else {
                        format!(
                            "IF({lines}=1,IF(ISBLANK(INDEX(our_a,1,1)),NA(),\
                            {name}(our_v,our_a,our_c,FALSE)),{})",
                            found(keys)
                        )
                    }
                };
                let either = match flag {
                    Some(0.0) => exact,
                    Some(_) => near,
                    None => format!("IF(ISTEXT(in_3),#VALUE!,IF(in_3,{near},{exact}))"),
                };
                // One value is no table, and IronCalc says so in its own way.
                let either = if fixed || cell {
                    either
                } else {
                    format!("IF(TYPE(our_a)=64,{either},{name}(our_v,our_a,our_c))")
                };
                // The column may be a whole number written as text, or TRUE.
                format!(
                    "LET(our_v,in_0,our_a,in_1,\
                    IF(ISERROR(our_v),our_v,\
                    LET(our_t,in_2,our_c,our_t+0,\
                    IF(IF(ISTEXT(our_t),IF(ISERROR(our_c),TRUE,INT(our_c)<>our_c),FALSE),#REF!,{either}))))"
                )
            }
            // Excel rounds to the nearest second, and IronCalc down.
            ("second", 1) => "LET(our_v,in_0,IF(ISTEXT(our_v),SECOND(our_v),\
                IF(our_v<0,#NUM!,SECOND(our_v+1/172800))))"
                .into(),
            ("lookup", 2) if cell => {
                format!("LET(our_v,in_0,our_r,in_1,IF(ISERROR({up}),{up},our_r))")
            }
            ("lookup", 3) if cell => {
                let one = size(&args[2], self.cell) == Some((1, 1));
                let answer = if one { "in_2" } else { "INDEX(in_2,1)" };
                format!("LET(our_v,in_0,our_r,in_1,IF(ISERROR({up}),{up},{answer}))")
            }
            ("lookup", 3) => format!("LET(our_v,in_0,our_r,in_1,INDEX(in_2,{up}))"),
            ("lookup", 2) => {
                let row = format!("LET(our_r,INDEX(our_a,1,0),INDEX(our_a,ROWS(our_a),{up}))");
                let column =
                    format!("LET(our_r,INDEX(our_a,0,1),INDEX(our_a,{up},COLUMNS(our_a)))");
                let either = match size(&args[1], self.cell) {
                    Some((rows, columns)) if columns > rows => row,
                    Some(_) => column,
                    None => format!("IF(COLUMNS(our_a)>ROWS(our_a),{row},{column})"),
                };
                format!("LET(our_v,in_0,our_a,in_1,{either})")
            }
            _ => return Ok(()),
        };
        let args = std::mem::take(args);
        let edge = args.get(1).and_then(|table| edge(table, kind == "vlookup"));
        let mut given: Vec<(String, Node)> =
            args.into_iter().enumerate().map(|(at, arg)| (format!("in_{at}"), arg)).collect();
        // The type of a MATCH may be left out.
        given.extend((given.len()..4).map(|at| (format!("in_{at}"), Node::EmptyArgKind)));
        given.extend(edge.map(|edge| ("in_edge".into(), edge)));
        *node = self.build(&text, given);
        Ok(())
    }

    /// Aggregates over a computed array, one value at a time.
    fn aggregate(&mut self, node: &mut Node, kind: &str) -> Result<(), Problem> {
        let Node::FunctionKind { args, .. } = node else { return Ok(()) };
        // What comes before the values.
        let first = match kind {
            "npv" => 1,
            "textjoin" => 2,
            _ => 0,
        };
        let arrays: Vec<bool> = args.iter().map(|arg| self.may_be_array(arg)).collect();
        if !arrays.iter().skip(first).any(|array| *array) || arrays.iter().take(first).any(|a| *a) {
            return Ok(());
        }
        // A blank cell alone would read as 0.
        for arg in args.iter_mut() {
            as_range(arg);
        }
        let values = || first..args.len();
        let list = |of: &dyn Fn(usize) -> String| values().map(of).collect::<Vec<_>>().join(",");
        // Text and logical values written as arguments count for more than in an array.
        let written = |arg: &Node| matches!(arg, Node::StringKind(_) | Node::BooleanKind(_));
        const SKIPPED: &str = "ISBLANK(our_x)+ISTEXT(our_x)+ISLOGICAL(our_x)";
        // Goes through the values of every argument in turn.
        let reduce = |step: &str| {
            values().fold("\"\"".to_string(), |so_far, n| {
                format!("REDUCE({so_far},in_{n},LAMBDA(our_t,our_x,{step}))")
            })
        };
        let text = match kind {
            "count" => {
                let count = |n: usize| {
                    if !arrays[n] {
                        return format!("COUNT(in_{n})");
                    }
                    format!(
                        "LET(our_v,in_{n},IF(ISREF(our_v)+(TYPE(our_v)<>64),COUNT(our_v),\
                        REDUCE(0,our_v,LAMBDA(our_t,our_x,our_t+ISNUMBER(our_x)))))"
                    )
                };
                format!("SUM({})", list(&count))
            }
            "concat" => {
                let join = |n: usize| {
                    if !arrays[n] {
                        return format!("in_{n}");
                    }
                    format!("REDUCE(\"\",in_{n},LAMBDA(our_t,our_x,our_t&our_x))")
                };
                format!("CONCAT({})", list(&join))
            }
            "textjoin" if !matches!(args[1], Node::EmptyArgKind) => {
                let all = reduce("IF(IF(our_i,our_x=\"\",FALSE),our_t,our_t&our_d&our_x)");
                format!("LET(our_d,in_0,our_i,in_1,MID({all},LEN(our_d)+1,1E+6))")
            }
            "product" if !args.iter().any(written) => {
                let all =
                    reduce(&format!("IF({SKIPPED},our_t,IF(ISTEXT(our_t),our_x,our_t*our_x))"));
                format!("LET(our_t,{all},IF(ISTEXT(our_t),0,our_t))")
            }
            "npv" if !args.iter().any(written) => format!(
                "LET(our_q,in_0,our_s,VSTACK({}),\
                our_n,SCAN(0,our_s,LAMBDA(our_t,our_x,our_t+ISNUMBER(our_x))),\
                SUM(MAP(our_s,our_n,LAMBDA(our_x,our_p,\
                IF({SKIPPED},0,our_x/(1+our_q)^our_p)))))",
                list(&|n| format!("TOCOL(in_{n})"))
            ),
            kind => {
                let name = kind.to_uppercase();
                let why = format!("{name} is not supported with these arguments and an array.");
                return Err(Problem { uses: vec![name], ..Problem::unsupported(why) });
            }
        };
        let args = std::mem::take(args);
        let given = args.into_iter().enumerate().map(|(at, arg)| (format!("in_{at}"), arg));
        *node = self.build(&text, given.collect());
        Ok(())
    }

    /// The criteria of `COUNTIF`, `SUMIFS` and the like. `plain` are arguments known to hold only
    /// criteria that IronCalc gets right.
    fn criteria(&mut self, node: &mut Node, kind: &str, plain: &[usize]) -> Result<(), Problem> {
        let Node::FunctionKind { args, .. } = node else { return Ok(()) };
        let Some((values, pairs)) = criteria(kind, args.len()) else { return Ok(()) };
        let several = kind.ends_with("ifs");
        let ranges: Vec<usize> =
            pairs.iter().map(|(range, _)| *range).chain(several.then_some(values)).collect();
        for at in &ranges {
            self.changed |= as_range(&mut args[*at]);
        }
        if !several && values != pairs[0].0 {
            self.same_size(args);
        }
        let mut sizes = ranges.iter().filter_map(|at| size(&args[*at], self.cell));
        if let Some(first) = sizes.next()
            && sizes.any(|size| size != first)
        {
            // IronCalc reads on past the end of the shorter ones.
            *node = self.build("#VALUE!", Vec::new());
            return Ok(());
        }
        if kind == "countifs" && self.across(node)? {
            return Ok(());
        }
        let Node::FunctionKind { args, .. } = node else { return Ok(()) };
        let unsure: Vec<usize> = pairs
            .iter()
            .map(|(_, at)| *at)
            .filter(|at| !plain.contains(at) && !self::plain(&args[*at]))
            .collect();
        if unsure.is_empty() {
            return Ok(());
        }
        let own: Vec<Node> = args.clone();
        let written: Vec<Option<&str>> = unsure.iter().map(|at| other_text(&own[*at])).collect();
        // The ranges and criteria that stay as they are.
        let mut kept = String::new();
        for (range, at) in pairs.iter().filter(|(_, at)| !unsure.contains(at)) {
            kept += &format!(",in_{range},in_{at}");
        }
        // Every `<>x` of one range is taken at once, when that is all there is.
        let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
        for (range, at) in pairs.iter().filter(|(_, at)| unsure.contains(at)) {
            match groups.iter_mut().find(|(known, _)| own[*known] == own[*range]) {
                Some((_, list)) => list.push(*at),
                None => groups.push((*range, vec![*at])),
            }
        }
        let text = if written.iter().all(Option::is_some) && groups.len() <= 6 {
            // Text on one line that is none of them, or anything else.
            let terms: Vec<String> = (0..1usize << groups.len())
                .map(|term| {
                    let mut asked = String::new();
                    for (place, (range, list)) in groups.iter().enumerate() {
                        if term >> place & 1 == 1 {
                            asked += &format!(",in_{range},\"<>*\"");
                            continue;
                        }
                        for at in list {
                            asked += &format!(",in_{range},in_{at}");
                        }
                        asked += &format!(",in_{range},\"*\"");
                    }
                    asked + &kept
                })
                .collect();
            total(kind, values, &|wrap| {
                terms.iter().map(|asked| wrap(asked)).collect::<Vec<_>>().join(",")
            })
        } else {
            let as_it_is: Vec<String> =
                (0..args.len())
                    .map(|at| {
                        if unsure.contains(&at) { format!("our_c{at}") } else { format!("in_{at}") }
                    })
                    .collect();
            let as_it_is = format!("{}({})", kind.to_uppercase(), as_it_is.join(","));
            let list = |of: &dyn Fn(usize) -> String| {
                unsure.iter().map(|at| of(*at)).collect::<Vec<_>>().join("+")
            };
            let mut given = String::new();
            for at in &unsure {
                let closer = closer(&format!("our_c{at}"));
                given +=
                    &format!("our_c{at},in_{at},our_t{at},IF({closer},our_when(our_c{at}),0),");
            }
            // An error of the formula itself would be hidden by an IFERROR around it.
            if unsure.len() > 10 {
                return Err(too_many(kind));
            }
            let split = {
                let mut asked = kept;
                for (range, at) in pairs.iter().filter(|(_, at)| unsure.contains(at)) {
                    asked += &format!(",in_{range},our_u{at},in_{range},our_v{at}");
                }
                let mut parts = String::new();
                for at in &unsure {
                    for w in 1..=4 {
                        parts += &format!("our_p{at}{w},our_part(our_c{at},our_t{at},{w}),");
                    }
                }
                let none = list(&|at| format!("(our_u{at}=\"<\")"));
                // One term for each way to take the first or the second of every criterion.
                let term = |second: &dyn Fn(usize) -> String, wrap: &dyn Fn(&str) -> String| {
                    let mut chosen = String::new();
                    for at in &unsure {
                        let second = second(*at);
                        chosen += &format!(
                            "our_u{at},IF({second},our_p{at}2,our_p{at}1),\
                            our_v{at},IF({second},our_p{at}4,our_p{at}3),"
                        );
                    }
                    format!("LET({chosen}IF({none},{},{}))", nothing(kind), wrap(&asked))
                };
                let all = total(kind, values, &|wrap| {
                    if unsure.len() == 1 {
                        let one = term(&|_| "FALSE".into(), wrap);
                        return format!("{one},{}", term(&|_| "TRUE".into(), wrap));
                    }
                    let place = |at| unsure.iter().position(|other| *other == at).unwrap_or(0);
                    let term = term(&|at| format!("BITAND(our_m-1,{})>0", 1 << place(at)), wrap);
                    format!("MAP(SEQUENCE({}),LAMBDA(our_m,{term}))", 1 << unsure.len())
                });
                format!("LET({parts}{all})")
            };
            let odd = list(&|at| {
                let criterion = format!("our_c{at}");
                format!("IF({},our_odd({criterion},our_t{at}),0)", closer(&criterion))
            });
            format!("LET({given}IF({odd}=0,{as_it_is},{split}))")
        };
        let given = own.into_iter().enumerate().map(|(at, arg)| (format!("in_{at}"), arg));
        *node = self.build(&text, given.collect());
        Ok(())
    }

    /// `COUNTIFS` over whole columns of more than one sheet. IronCalc stops at the last row in use on the
    /// first of them, so this counts the rows in use on any, and the blank ones below by the last of them.
    fn across(&mut self, node: &mut Node) -> Result<bool, Problem> {
        let Node::FunctionKind { args, .. } = &*node else { return Ok(false) };
        let whole = |arg: &Node| {
            range_of(arg, self.cell).filter(|r| r.top == 1 && r.bottom == LAST_ROW).map(|r| r.sheet)
        };
        let sheets: Vec<Option<u32>> = args.iter().step_by(2).map(whole).collect();
        let one = sheets.iter().all(|sheet| *sheet == sheets[0]);
        if one || sheets.contains(&None) || self.rows >= LAST_ROW {
            return Ok(false);
        }
        let part = |top: u32, bottom: u32| {
            let mut part = node.clone();
            if let Node::FunctionKind { args, .. } = &mut part {
                for arg in args.iter_mut().step_by(2) {
                    *arg = with_rows(arg, top, bottom);
                }
            }
            part
        };
        let (mut used, mut last) = (part(1, self.rows), part(LAST_ROW, LAST_ROW));
        self.criteria(&mut used, "countifs", &[])?;
        self.criteria(&mut last, "countifs", &[])?;
        self.cut = true;
        let below = LAST_ROW - self.rows;
        *node = self.build(
            &format!("in_used+{below}*in_last"),
            vec![("in_used".into(), used), ("in_last".into(), last)],
        );
        Ok(true)
    }

    /// The values of `SUMIF` and `AVERAGEIF` start where their range does, and are as many as the cells
    /// that are tested. IronCalc goes by the larger of the two, and wants a range.
    fn same_size(&mut self, args: &mut [Node]) {
        let [tested, _, values] = args else { return };
        self.changed |= as_range(values);
        match (size(tested, self.cell), range_of(values, self.cell)) {
            (Some((rows, columns)), Some(has)) => {
                // Past the edge of the sheet there is nothing to add up, so nothing to test either.
                let rows = rows.min(LAST_ROW - has.top + 1);
                let columns = columns.min(LAST_COLUMN - has.left + 1);
                self.changed |= resize(tested, self.cell, rows, columns);
                self.changed |= resize(values, self.cell, rows, columns);
            }
            _ => {
                // What is below the last row in use is blank, and would run off the sheet.
                if cut_rows(tested, self.cell, self.rows) {
                    (self.cut, self.changed) = (true, true);
                }
                let given = vec![("in_0".into(), tested.clone()), ("in_2".into(), values.clone())];
                *values = self.build("OFFSET(in_2,0,0,ROWS(in_0),COLUMNS(in_0))", given);
            }
        }
    }

    /// `XMATCH`, and `XLOOKUP` by way of it. IronCalc reads a blank cell in the list as 0, and answers an
    /// `XLOOKUP` only from one range of the sheet to another of the same size.
    fn xlookup(&mut self, node: &mut Node, answers: bool) -> Result<(), Problem> {
        let Node::FunctionKind { args, .. } = node else { return Ok(()) };
        let least = if answers { 3 } else { 2 };
        if !(least..=least + if answers { 3 } else { 2 }).contains(&args.len()) {
            return Ok(());
        }
        let size = |arg: &Node| match arg {
            Node::RangeKind { .. } => size(arg, self.cell),
            _ => None,
        };
        let mode = if answers { 4 } else { 2 };
        let given = |at: usize| args.get(at).is_some_and(|arg| !matches!(arg, Node::EmptyArgKind));
        let (list, table) = (size(&args[1]), if answers { size(&args[2]) } else { None });
        let or = |at: usize, other: &str| {
            if given(at) { format!("in_{at}") } else { other.to_string() }
        };
        let how = format!("our_m,{},our_s,{}", or(mode, "0"), or(mode + 1, "1"));
        let find = if list == Some((1, 1)) {
            // A variable would hold the value of the cell, in which IronCalc does not look.
            "LET(our_l,in_1,\
                IF(ISBLANK(our_l)*NOT(ISBLANK(our_v)),NA(),XMATCH(our_v,in_1,our_m,our_s)))"
                .to_string()
        } else {
            // Only when it ends on a blank cell, or on a value of another type, which can be because of a
            // blank, is the list gone through again without them. The next smaller or larger value may well
            // be of another type: numbers come before text, and text before FALSE and TRUE.
            let near = "LET(our_p,XMATCH(our_v,our_l,our_m,our_s),\
                IF(ISNUMBER(our_p)*NOT(ISBLANK(our_v)),\
                IF(ISBLANK(INDEX(our_l,our_p))+(TYPE(INDEX(our_l,our_p))<>TYPE(our_v)),\
                LET(our_k,MAP(our_l,LAMBDA(our_x,IF(ISBLANK(our_x),NA(),our_x))),\
                our_p,XMATCH(our_v,our_k,our_m,our_s),\
                IF(ISNUMBER(our_p),IF(ISERROR(INDEX(our_k,our_p)),NA(),our_p),our_p)),\
                our_p),our_p))";
            // What is blank, or left out, finds the first blank cell.
            let blank = if given(0) { "ISBLANK(our_v)" } else { "TRUE" };
            let search = format!(
                "IF({blank},LET(our_p,XMATCH(1,MAP(our_l,LAMBDA(our_x,ISBLANK(our_x)*1)),0,\
                IF(our_s<0,-1,1)),IF(ISNUMBER(our_p),our_p,XMATCH(our_v,our_l,our_m,our_s))),{near})"
            );
            let is = |at: usize, usual: f64| !given(at) || constant(&args[at]) == Some(usual);
            if is(mode, 0.0) && is(mode + 1, 1.0) {
                // The usual kind. MATCH skips blanks and is far faster, but it finds none for a blank,
                // and takes * and ? to stand for other characters.
                let simple = "IF(ISTEXT(our_v),\
                    ISERROR(FIND(\"*\",our_v))*ISERROR(FIND(\"?\",our_v))*ISERROR(FIND(\"~\",our_v)),\
                    NOT(ISBLANK(our_v)))";
                format!("IF({simple},MATCH(our_v,our_l,0),{search})")
            } else {
                search
            }
        };
        // A whole row or column of the answers. Written as a variable when they may have only one, or
        // the formula would be taken to give many values.
        let wide = table.is_some_and(|(rows, columns)| rows > 1 && columns > 1);
        let all = if wide { "0" } else { "our_w" };
        let across = format!(
            "IF(COLUMNS(our_a)<>COLUMNS(our_l),#VALUE!,\
            IF(ROWS(our_a)=1,INDEX(our_a,1,our_p),INDEX(our_a,{all},our_p)))"
        );
        let down = format!(
            "IF(ROWS(our_a)<>ROWS(our_l),#VALUE!,\
            IF(COLUMNS(our_a)=1,INDEX(our_a,our_p,1),INDEX(our_a,our_p,{all})))"
        );
        let answer = match (list, table) {
            (Some((1, 1)), Some((1, _))) => "in_2".to_string(),
            (Some((1, 1)), Some(_)) => "#VALUE!".to_string(),
            (Some((1, 1)), None) => "LET(our_a,in_2,IF(ROWS(our_a)=1,our_a,#VALUE!))".to_string(),
            (Some(list), Some(table)) if list == table => "INDEX(our_a,our_p)".to_string(),
            (Some((1, _)), _) => across,
            (Some(_), _) => down,
            _ => format!("IF((ROWS(our_l)=1)*(COLUMNS(our_l)>1),{across},{down})"),
        };
        let mut text = format!("LET(our_v,in_0,{how},our_w,0,");
        if list != Some((1, 1)) {
            text += "our_l,in_1,";
            if answers {
                text += "our_a,in_2,";
            }
        }
        text += &if answers {
            let none = or(3, "NA()");
            format!(
                "our_p,{find},IF(ISERROR(our_v),our_v,\
                IF(ISNA(our_p),{none},IF(ISERROR(our_p),our_p,{answer}))))"
            )
        } else {
            format!("IF(ISERROR(our_v),our_v,{find}))")
        };
        let args = std::mem::take(args);
        let given = args.into_iter().enumerate().map(|(at, arg)| (format!("in_{at}"), arg));
        *node = self.build(&text, given.collect());
        Ok(())
    }

    /// `SUBTOTAL` over the rows that show: each range is split around the others.
    fn subtotal(&mut self, node: &mut Node) -> Result<(), Problem> {
        let Hidden { by_hand, filtered } = self.hidden;
        let on = |rows: &[Vec<u32>], range: Range| {
            let rows = rows.get(range.sheet as usize).map_or(&[][..], |rows| rows);
            let from = rows.partition_point(|row| *row < range.top);
            let to = rows.partition_point(|row| *row <= range.bottom);
            rows[from..to].to_vec()
        };
        let Node::FunctionKind { args, .. } = node else { return Ok(()) };
        if args.len() < 2 {
            return Ok(());
        }
        let refused =
            |why: &str| Err(Problem { uses: vec!["SUBTOTAL".into()], ..Problem::unsupported(why) });
        for arg in &mut args[1..] {
            self.changed |= as_range(arg);
        }
        // The kinds from 1 to 11 take the rows that a person hid. A kind from a cell may be any.
        let kind = constant(&args[0]);
        let hand = kind.is_none_or(|kind| (101.0..112.0).contains(&kind));
        // What it could read that does not show.
        let mut written = true;
        let mut any = false;
        for arg in &args[1..] {
            match (arg, range_of(arg, self.cell)) {
                (Node::RangeKind { .. }, Some(range)) => {
                    any |= hand && !on(by_hand, range).is_empty();
                    any |= !on(filtered, range).is_empty();
                }
                _ => {
                    written = false;
                    let some = |rows: &[Vec<u32>]| rows.iter().any(|rows| !rows.is_empty());
                    any |= hand && some(by_hand) || some(filtered);
                }
            }
        }
        if !any {
            return Ok(());
        }
        if !written {
            return refused("SUBTOTAL needs its ranges written out when rows are hidden.");
        }
        let blank = with_rows(&args[1], LAST_ROW, LAST_ROW);
        let first = args[0].clone();
        let mut showing = vec![match kind {
            Some(kind) => Node::NumberKind(if hand { kind.trunc() - 100.0 } else { kind }),
            None => {
                self.build("IF(in_0+0>=101,in_0-100,in_0+0)", vec![("in_0".into(), first.clone())])
            }
        }];
        for arg in &args[1..] {
            let Some(range) = range_of(arg, self.cell) else { continue };
            // The rows to leave out, and whether that depends on the kind.
            let mut out: Vec<(u32, bool)> =
                on(filtered, range).into_iter().map(|row| (row, false)).collect();
            if hand {
                out.extend(on(by_hand, range).into_iter().map(|row| (row, kind.is_none())));
                out.sort_unstable();
                out.dedup_by_key(|(row, _)| *row);
            }
            if range.contains(self.cell) {
                // Kept, or nothing would show that the formula goes round in a circle.
                out.retain(|(row, _)| *row != self.cell.row);
            }
            let mut top = range.top;
            for (row, depends) in out.into_iter().chain([(range.bottom + 1, false)]) {
                if top < row {
                    showing.push(with_rows(arg, top, row - 1));
                }
                if depends {
                    let given = vec![
                        ("in_0".into(), first.clone()),
                        ("in_row".into(), with_rows(arg, row, row)),
                        ("in_blank".into(), blank.clone()),
                    ];
                    showing.push(self.build("IF(in_0+0>=101,in_blank,in_row)", given));
                }
                top = top.max(row + 1);
            }
        }
        if showing.len() == 1 {
            // Nothing shows. The answer is the one for a blank cell.
            showing.push(blank);
        }
        self.pieces += showing.len();
        *args = showing;
        self.changed = true;
        Ok(())
    }

    /// Parse a formula of our own, and put nodes in place of the variables of these names. Its other
    /// variables, `our_…`, get a longer name that nobody would give to theirs.
    fn build(&mut self, text: &str, given: Vec<(String, Node)>) -> Node {
        fn fill(node: &mut Node, given: &[(String, Node)]) {
            if let Node::NamedVariableKind { name, .. } = node {
                if let Some((_, with)) = given.iter().find(|(known, _)| known == name) {
                    *node = with.clone();
                }
                return;
            }
            for child in children_mut(node) {
                fill(child, given);
            }
        }
        self.changed = true;
        if !self.templates.contains_key(text) {
            // They name no cells, so where they are read makes no difference.
            let node = self.parser.parse(&text.replace("our_", OURS), self.at);
            debug_assert!(!matches!(node, Node::ParseErrorKind { .. }), "{text}: {node:?}");
            self.templates.insert(text.to_string(), node);
        }
        let mut node = self.templates[text].clone();
        fill(&mut node, &given);
        node
    }

    fn many(&self, node: &Node) -> bool {
        many(node, self.cell, &mut self.bound.clone())
    }

    /// Whether an argument may be a computed array. IronCalc has them of one value too.
    fn may_be_array(&self, node: &Node) -> bool {
        fn has_array(node: &Node) -> bool {
            matches!(node, Node::ArrayKind(_)) || children(node).into_iter().any(has_array)
        }
        !matches!(node, Node::RangeKind { .. })
            && (self.many(node) || self.may_be_many(node) || has_array(node))
    }

    /// Whether a node gives many values if the parameters nothing is known of do.
    fn may_be_many(&self, node: &Node) -> bool {
        let known =
            |holds: &Holds| if let Holds::Unknown = holds { Holds::Many } else { holds.clone() };
        let mut bound = self.bound.iter().map(|(name, h)| (name.clone(), known(h))).collect();
        many(node, self.cell, &mut bound)
    }

    fn holds(&self, node: &Node) -> Holds {
        match node {
            Node::LambdaDefKind { .. } => Holds::Lambda(node.clone()),
            node if self.many(node) => Holds::Many,
            node if self.may_be_many(node) => Holds::Unknown,
            _ => Holds::One,
        }
    }
}

/// Whether a node may give more than one value, with these variables around it. One that picks its
/// cells as it runs is taken to give one unless it shows otherwise.
fn many(node: &Node, at: Cell, bound: &mut Vec<(String, Holds)>) -> bool {
    let outside = bound.len();
    match node {
        Node::RangeKind { .. } => size(node, at) != Some((1, 1)),
        Node::ArrayKind(rows) => rows.len() != 1 || rows[0].len() != 1,
        Node::OpRangeKind { .. } | Node::SpillRangeOperator { .. } => true,
        Node::ImplicitIntersection { .. } => false,
        Node::NamedVariableKind { name, .. } => {
            let name = name.to_lowercase();
            let holds = bound.iter().rev().find(|(known, _)| *known == name);
            matches!(holds, Some((_, Holds::Many)))
        }
        Node::LambdaCallKind { lambda, args } => calls(lambda, args, at, bound),
        Node::NamedFunctionKind { name, args, .. } => {
            let name = name.to_lowercase();
            let place = bound.iter().rposition(|(known, _)| *known == name);
            match place.map(|place| (place, bound[place].1.clone())) {
                // It sees the variables there were when it was made.
                Some((place, Holds::Lambda(lambda))) => {
                    let given: Vec<Holds> = args
                        .iter()
                        .map(|arg| if many(arg, at, bound) { Holds::Many } else { Holds::One })
                        .collect();
                    let mut around = bound[..place].to_vec();
                    gives(&lambda, given, at, &mut around)
                }
                _ => any(args, at, bound),
            }
        }
        Node::FunctionKind { args, .. } => {
            let kind = called(node).unwrap_or_default().to_lowercase();
            match &kind[..] {
                kind if is_in(GIVE_ARRAYS, kind) => true,
                "row" | "column" => any(args, at, bound),
                "if" | "iferror" | "ifna" | "choose" | "ifs" | "switch" => any(args, at, bound),
                "let" => {
                    for [variable, value] in args.as_chunks::<2>().0 {
                        if let Node::NamedVariableKind { name, .. } = variable {
                            let holds = match value {
                                lambda @ Node::LambdaDefKind { .. } => {
                                    Holds::Lambda(lambda.clone())
                                }
                                value if many(value, at, bound) => Holds::Many,
                                _ => Holds::One,
                            };
                            bound.push((name.to_lowercase(), holds));
                        }
                    }
                    let body = args.last().is_some_and(|body| many(body, at, bound));
                    bound.truncate(outside);
                    body
                }
                // A row or a column of a wider range.
                "xlookup" => args
                    .get(2)
                    .and_then(|answers| size(answers, at))
                    .is_some_and(|(rows, columns)| rows > 1 && columns > 1),
                // A whole row or column, when the place in it is 0 or left out.
                "index" => args.iter().skip(1).any(|arg| constant(arg) == Some(0.0)),
                "offset" => {
                    let sized = |at: usize| {
                        args.get(at).is_some_and(|size| {
                            !matches!(size, Node::EmptyArgKind) && constant(size) != Some(1.0)
                        })
                    };
                    sized(3)
                        || sized(4)
                        || (args.len() < 4 && any(&args[..args.len().min(1)], at, bound))
                }
                "indirect" => args.first().is_some_and(names_a_range),
                _ => false,
            }
        }
        _ => children(node).into_iter().any(|node| many(node, at, bound)),
    }
}

fn any(nodes: &[Node], at: Cell, bound: &mut Vec<(String, Holds)>) -> bool {
    nodes.iter().any(|node| many(node, at, bound))
}

fn calls(lambda: &Node, args: &[Node], at: Cell, bound: &mut Vec<(String, Holds)>) -> bool {
    let given = args
        .iter()
        .map(|arg| if many(arg, at, bound) { Holds::Many } else { Holds::One })
        .collect();
    gives(lambda, given, at, bound)
}

/// Whether a LAMBDA may give many values when its parameters hold these.
fn gives(lambda: &Node, given: Vec<Holds>, at: Cell, bound: &mut Vec<(String, Holds)>) -> bool {
    let Node::LambdaDefKind { body, .. } = lambda else { return false };
    let outside = bound.len();
    let given = given.into_iter().chain(std::iter::repeat(Holds::One));
    bound.extend(parameter_names(lambda).into_iter().zip(given));
    let gives = many(body, at, bound);
    bound.truncate(outside);
    gives
}

/// Whether anything here could need changing. Most formulas have nothing.
fn concerns(node: &Node) -> bool {
    let mut left = vec![node];
    while let Some(node) = left.pop() {
        if let Some(kind) = called(node) {
            let kind = kind.to_lowercase();
            let looks_up =
                matches!(&kind[..], "vlookup" | "hlookup" | "xlookup" | "lookup" | "index");
            if looks_up
                || matches!(&kind[..], "ifs" | "switch")
                || single(&kind).is_some()
                || is_in(SKIP_BLANKS, &kind)
                || is_in(NOT_MANY, &kind)
                || is_in(NO_ARRAYS, &kind)
            {
                return true;
            }
        }
        left.extend(children(node));
    }
    false
}

/// Whether a node reads a cell or a variable.
fn varies(node: &Node) -> bool {
    matches!(
        node,
        Node::ReferenceKind { .. } | Node::RangeKind { .. } | Node::NamedVariableKind { .. }
    ) || children(node).into_iter().any(varies)
}

/// Whether text that names cells names more than one, as far as it can be read.
fn names_a_range(node: &Node) -> bool {
    match node {
        Node::StringKind(text) => text.contains(':'),
        node => children(node).into_iter().any(names_a_range),
    }
}

/// A number or a logical value written in the formula; an argument left empty is 0.
fn constant(node: &Node) -> Option<f64> {
    match node {
        Node::NumberKind(n) => Some(*n),
        Node::BooleanKind(b) => Some(f64::from(u8::from(*b))),
        Node::EmptyArgKind => Some(0.0),
        Node::UnaryKind { right, .. } => constant(right).map(|n| if n == 0.0 { 0.0 } else { -n }),
        _ => None,
    }
}

/// Rows and columns, when they can be told.
fn size(node: &Node, at: Cell) -> Option<(u32, u32)> {
    match node {
        Node::ArrayKind(rows) => Some((rows.len() as u32, rows.first()?.len() as u32)),
        node => {
            let Range { top, left, bottom, right, .. } = range_of(node, at)?;
            Some((bottom - top + 1, right - left + 1))
        }
    }
}

/// Make a reference to one cell a range of one cell.
fn as_range(node: &mut Node) -> bool {
    let Node::ReferenceKind { sheet_name, sheet_index, absolute_row, absolute_column, row, column } =
        node
    else {
        return false;
    };
    *node = Node::RangeKind {
        sheet_name: sheet_name.take(),
        sheet_index: *sheet_index,
        absolute_row1: *absolute_row,
        absolute_column1: *absolute_column,
        row1: *row,
        column1: *column,
        absolute_row2: *absolute_row,
        absolute_column2: *absolute_column,
        row2: *row,
        column2: *column,
    };
    true
}

/// Make a range that is written out this large, from where it starts.
fn resize(node: &mut Node, at: Cell, rows: u32, columns: u32) -> bool {
    let Some(has) = range_of(node, at) else { return false };
    let Node::RangeKind { absolute_row2, row2, absolute_column2, column2, .. } = node else {
        return false;
    };
    let (bottom, right) = (has.top + rows - 1, has.left + columns - 1);
    if has.bottom != bottom {
        (*absolute_row2, *row2) = (true, bottom as i32);
    }
    if has.right != right {
        (*absolute_column2, *column2) = (true, right as i32);
    }
    (has.bottom, has.right) != (bottom, right)
}

/// The part of a range in these rows.
fn with_rows(range: &Node, top: u32, bottom: u32) -> Node {
    let mut part = range.clone();
    if let Node::RangeKind { absolute_row1, row1, absolute_row2, row2, .. } = &mut part {
        (*absolute_row1, *row1) = (true, top as i32);
        (*absolute_row2, *row2) = (true, bottom as i32);
    }
    part
}

/// End a range that runs to the last row at `rows`, when it starts before that.
fn cut_rows(node: &mut Node, at: Cell, rows: u32) -> bool {
    let Some(range) = range_of(node, at) else { return false };
    let Node::RangeKind { absolute_row2, row2, .. } = node else { return false };
    if range.bottom != LAST_ROW || range.top > rows || rows >= LAST_ROW {
        return false;
    }
    *absolute_row2 = true;
    *row2 = rows as i32;
    true
}

/// The first column of a range, or its first row.
fn edge(node: &Node, column: bool) -> Option<Node> {
    let mut edge = node.clone();
    let Node::RangeKind {
        absolute_row1,
        absolute_column1,
        row1,
        column1,
        absolute_row2,
        absolute_column2,
        row2,
        column2,
        ..
    } = &mut edge
    else {
        return None;
    };
    if column {
        (*absolute_column2, *column2) = (*absolute_column1, *column1);
    } else {
        (*absolute_row2, *row2) = (*absolute_row1, *row1);
    }
    Some(edge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_listed_is_one_of_ironcalcs() {
        let mut parser = ironcalc_base::expressions::parser::new_parser_english(
            vec!["S".into()],
            Vec::new(),
            Default::default(),
        );
        let at = CellReferenceRC { sheet: "S".into(), row: 1, column: 1 };
        let known: Vec<String> = crate::functions::all()
            .filter_map(|name| called(&parser.parse(&format!("{name}(1)"), &at)))
            .map(|kind| kind.to_lowercase())
            .collect();
        for list in [OF_ONE_VALUE, GIVE_ARRAYS, NOT_MANY, SKIP_BLANKS, NO_ARRAYS] {
            for name in list.split_whitespace() {
                assert!(known.iter().any(|kind| kind == name), "{name}");
            }
        }
    }
}
