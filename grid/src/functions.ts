// The functions the formula field offers: Excel's, less the few that sheet-canvas cannot calculate, such
// as those that read a pivot table or the web. One line each: the name, its arguments and what it does.
// An argument in square brackets can be left out, and `...2` means that the two
// before it can be given again and again. A star marks
// the everyday ones, which are offered first.

export interface FunctionArg {
  name: string;
  optional: boolean;
}

export interface FunctionInfo {
  name: string;
  args: FunctionArg[];
  /** How many arguments may be given again and again; 0 for none. */
  repeats: number;
  /** How many arguments come after the ones that repeat, such as the calculation of a LET. */
  last: number;
  about: string;
  common: boolean;
}

const LINES = `
*ABS(number) The size of a number, without its sign
ACCRINT(issue, first_interest, settlement, rate, par, frequency, [basis], [calc_method]) Interest accrued on a security that pays at intervals
ACCRINTM(issue, settlement, rate, par, [basis]) Interest accrued on a security that pays at maturity
ACOS(number) The angle with this cosine, in radians
ACOSH(number) The inverse hyperbolic cosine
ACOT(number) The angle with this cotangent, in radians
ACOTH(number) The inverse hyperbolic cotangent
ADDRESS(row_num, column_num, [abs_num], [a1], [sheet_text]) A cell's address, as text
AMORDEGRC(cost, date_purchased, first_period, salvage, period, rate, [basis]) Depreciation for a period, with a coefficient for the asset's life
AMORLINC(cost, date_purchased, first_period, salvage, period, rate, [basis]) Linear depreciation for a period
*AND(logical, ...1) TRUE when every condition is true
ARABIC(text) The number a Roman numeral stands for
AREAS(reference) How many areas a reference has
ARRAYTOTEXT(array, [format]) A range written out as text
ASC(text) Full-width letters as half-width ones
ASIN(number) The angle with this sine, in radians
ASINH(number) The inverse hyperbolic sine
ATAN(number) The angle with this tangent, in radians
ATAN2(x_num, y_num) The angle to a point, in radians
ATANH(number) The inverse hyperbolic tangent
AVEDEV(number, ...1) How far values are from their average, on average
*AVERAGE(number, ...1) The average of numbers
AVERAGEA(value, ...1) The average, counting text as 0 and TRUE as 1
*AVERAGEIF(range, criteria, [average_range]) The average of the cells that meet a condition
*AVERAGEIFS(average_range, criteria_range, criteria, ...2) The average of the cells that meet every condition
BASE(number, radix, [min_length]) A number written in another base
BESSELI(x, n) The modified Bessel function In(x)
BESSELJ(x, n) The Bessel function Jn(x)
BESSELK(x, n) The modified Bessel function Kn(x)
BESSELY(x, n) The Bessel function Yn(x)
BETA.DIST(x, alpha, beta, cumulative, [A], [B]) The beta distribution
BETA.INV(probability, alpha, beta, [A], [B]) The value at a probability of the beta distribution
BETADIST(x, alpha, beta, [A], [B]) The beta distribution; an older form of BETA.DIST
BETAINV(probability, alpha, beta, [A], [B]) An older form of BETA.INV
BIN2DEC(number) A binary number as a decimal
BIN2HEX(number, [places]) A binary number as hexadecimal
BIN2OCT(number, [places]) A binary number as octal
BINOM.DIST(number_s, trials, probability_s, cumulative) The chance of a number of successes in trials
BINOM.DIST.RANGE(trials, probability_s, number_s, [number_s2]) The chance of a range of successes in trials
BINOM.INV(trials, probability_s, alpha) The fewest successes that reach a probability
BINOMDIST(number_s, trials, probability_s, cumulative) An older form of BINOM.DIST
BITAND(number1, number2) The bits that both numbers have
BITLSHIFT(number, shift_amount) A number with its bits moved left
BITOR(number1, number2) The bits that either number has
BITRSHIFT(number, shift_amount) A number with its bits moved right
BITXOR(number1, number2) The bits that only one of the numbers has
BYCOL(array, lambda) Runs a LAMBDA on each column
BYROW(array, lambda) Runs a LAMBDA on each row
CEILING(number, significance) Rounds up to a multiple
CEILING.MATH(number, [significance], [mode]) Rounds up to a multiple, with a choice for negative numbers
CEILING.PRECISE(number, [significance]) Rounds up to a multiple, whatever the sign
CELL(info_type, [reference]) A fact about a cell, such as its address
CHAR(number) The character with this code
CHIDIST(x, deg_freedom) An older form of CHISQ.DIST.RT
CHIINV(probability, deg_freedom) An older form of CHISQ.INV.RT
CHISQ.DIST(x, deg_freedom, cumulative) The chi-squared distribution
CHISQ.DIST.RT(x, deg_freedom) The right tail of the chi-squared distribution
CHISQ.INV(probability, deg_freedom) The value at a left-tail probability of the chi-squared distribution
CHISQ.INV.RT(probability, deg_freedom) The value at a right-tail probability of the chi-squared distribution
CHISQ.TEST(actual_range, expected_range) The chi-squared test for independence
CHITEST(actual_range, expected_range) An older form of CHISQ.TEST
*CHOOSE(index_num, value, ...1) Picks a value from a list by its position
CHOOSECOLS(array, col_num, ...1) Picks columns from a range
CHOOSEROWS(array, row_num, ...1) Picks rows from a range
CLEAN(text) Text without characters that do not print
CODE(text) The code of the first character
COLUMN([reference]) A cell's column number
COLUMNS(array) How many columns a range has
COMBIN(number, number_chosen) How many ways there are to choose from a set
COMBINA(number, number_chosen) How many ways there are to choose, with repeats
COMPLEX(real_num, i_num, [suffix]) A complex number from its two parts
*CONCAT(text, ...1) Joins text from cells and ranges
CONCATENATE(text, ...1) An older form of CONCAT
CONFIDENCE(alpha, standard_dev, size) An older form of CONFIDENCE.NORM
CONFIDENCE.NORM(alpha, standard_dev, size) The confidence interval for an average, by the normal distribution
CONFIDENCE.T(alpha, standard_dev, size) The confidence interval for an average, by the t distribution
CONVERT(number, from_unit, to_unit) Turns a measurement into another unit
CORREL(array1, array2) How closely two sets of values move together
COS(number) The cosine of an angle in radians
COSH(number) The hyperbolic cosine
COT(number) The cotangent of an angle in radians
COTH(number) The hyperbolic cotangent
*COUNT(value, ...1) How many cells hold numbers
*COUNTA(value, ...1) How many cells are not empty
COUNTBLANK(range) How many cells are empty
*COUNTIF(range, criteria) How many cells meet a condition
*COUNTIFS(criteria_range, criteria, ...2) How many cells meet every condition
COUPDAYBS(settlement, maturity, frequency, [basis]) Days from the start of the coupon period to settlement
COUPDAYS(settlement, maturity, frequency, [basis]) Days in the coupon period that holds settlement
COUPDAYSNC(settlement, maturity, frequency, [basis]) Days from settlement to the next coupon
COUPNCD(settlement, maturity, frequency, [basis]) The next coupon date after settlement
COUPNUM(settlement, maturity, frequency, [basis]) How many coupons are left until maturity
COUPPCD(settlement, maturity, frequency, [basis]) The last coupon date before settlement
COVAR(array1, array2) An older form of COVARIANCE.P
COVARIANCE.P(array1, array2) The covariance of a whole population
COVARIANCE.S(array1, array2) The covariance of a sample
CRITBINOM(trials, probability_s, alpha) An older form of BINOM.INV
CSC(number) The cosecant of an angle in radians
CSCH(number) The hyperbolic cosecant
CUMIPMT(rate, nper, pv, start_period, end_period, type) Interest paid on a loan between two periods
CUMPRINC(rate, nper, pv, start_period, end_period, type) Principal paid on a loan between two periods
*DATE(year, month, day) A date from its year, month and day
DATEDIF(start_date, end_date, unit) Whole years, months or days between two dates
DATEVALUE(date_text) The date that text stands for
DAVERAGE(database, field, criteria) The average of a column's rows that match
*DAY(serial_number) The day of the month
*DAYS(end_date, start_date) How many days there are between two dates
DAYS360(start_date, end_date, [method]) Days between two dates in a year of 360 days
DB(cost, salvage, life, period, [month]) Fixed declining balance depreciation
DCOUNT(database, field, criteria) How many matching rows hold a number
DCOUNTA(database, field, criteria) How many matching rows are not empty
DDB(cost, salvage, life, period, [factor]) Double declining balance depreciation
DEC2BIN(number, [places]) A decimal number as binary
DEC2HEX(number, [places]) A decimal number as hexadecimal
DEC2OCT(number, [places]) A decimal number as octal
DECIMAL(text, radix) A number in another base as a decimal
DEGREES(angle) Radians as degrees
DELTA(number1, [number2]) 1 when two numbers are equal, and 0 when not
DEVSQ(number, ...1) The sum of squared distances from the average
DGET(database, field, criteria) The one value from a row that matches
DISC(settlement, maturity, pr, redemption, [basis]) A security's discount rate
DMAX(database, field, criteria) The largest value in the rows that match
DMIN(database, field, criteria) The smallest value in the rows that match
DOLLAR(number, [decimals]) A number as text in a currency format
DOLLARDE(fractional_dollar, fraction) A price in fractions as a decimal
DOLLARFR(decimal_dollar, fraction) A decimal price in fractions
DPRODUCT(database, field, criteria) The product of a column's rows that match
DROP(array, rows, [columns]) A range without its first or last rows or columns
DSTDEV(database, field, criteria) The standard deviation of a sample of rows that match
DSTDEVP(database, field, criteria) The standard deviation of all the rows that match
DSUM(database, field, criteria) The sum of a column's rows that match
DURATION(settlement, maturity, coupon, yld, frequency, [basis]) A security's Macaulay duration in years
DVAR(database, field, criteria) The variance of a sample of rows that match
DVARP(database, field, criteria) The variance of all the rows that match
*EDATE(start_date, months) The same day a number of months later
EFFECT(nominal_rate, npery) The effective yearly interest rate
ENCODEURL(text) Text made safe for a web address
*EOMONTH(start_date, months) The last day of a month, some months away
ERF(lower_limit, [upper_limit]) The error function
ERF.PRECISE(x) The error function from 0
ERFC(x) The complementary error function
ERFC.PRECISE(x) The complementary error function
ERROR.TYPE(error_val) A number for the kind of error
EVEN(number) Rounds away from zero to an even number
EXACT(text1, text2) TRUE when two texts are the same, capitals included
*EXP(number) e to the power of a number
EXPAND(array, rows, [columns], [pad_with]) A range made larger
EXPON.DIST(x, lambda, cumulative) The exponential distribution
EXPONDIST(x, lambda, cumulative) An older form of EXPON.DIST
F.DIST(x, deg_freedom1, deg_freedom2, cumulative) The F distribution
F.DIST.RT(x, deg_freedom1, deg_freedom2) The right tail of the F distribution
F.INV(probability, deg_freedom1, deg_freedom2) The value at a left-tail probability of the F distribution
F.INV.RT(probability, deg_freedom1, deg_freedom2) The value at a right-tail probability of the F distribution
F.TEST(array1, array2) The F-test for equal variances
FACT(number) The factorial of a number
FACTDOUBLE(number) The double factorial of a number
FALSE() The value FALSE
FDIST(x, deg_freedom1, deg_freedom2) An older form of F.DIST.RT
*FILTER(array, include, [if_empty]) The rows or columns that meet a condition
*FIND(find_text, within_text, [start_num]) Where text starts in other text, minding capitals
FINDB(find_text, within_text, [start_num]) Where text starts in other text, in bytes
FINV(probability, deg_freedom1, deg_freedom2) An older form of F.INV.RT
FISHER(x) The Fisher transformation
FISHERINV(y) The inverse of the Fisher transformation
FIXED(number, [decimals], [no_commas]) A number as text with set decimals
FLOOR(number, significance) Rounds down to a multiple
FLOOR.MATH(number, [significance], [mode]) Rounds down to a multiple, with a choice for negative numbers
FLOOR.PRECISE(number, [significance]) Rounds down to a multiple, whatever the sign
FORECAST(x, known_ys, known_xs) An older form of FORECAST.LINEAR
FORECAST.LINEAR(x, known_ys, known_xs) A forecast along a straight line
FREQUENCY(data_array, bins_array) How many values fall in each band
FTEST(array1, array2) An older form of F.TEST
*FV(rate, nper, pmt, [pv], [type]) What an investment will be worth
FVSCHEDULE(principal, schedule) What principal grows to at a series of rates
GAMMA(x) The gamma function
GAMMA.DIST(x, alpha, beta, cumulative) The gamma distribution
GAMMA.INV(probability, alpha, beta) The value at a probability of the gamma distribution
GAMMADIST(x, alpha, beta, cumulative) An older form of GAMMA.DIST
GAMMAINV(probability, alpha, beta) An older form of GAMMA.INV
GAMMALN(x) The natural logarithm of the gamma function
GAMMALN.PRECISE(x) The natural logarithm of the gamma function
GAUSS(z) The chance of a value between the average and z standard deviations
GCD(number, ...1) The greatest common divisor
GEOMEAN(number, ...1) The geometric mean
GESTEP(number, [step]) 1 when a number reaches a step, and 0 when not
GROWTH(known_ys, [known_xs], [new_xs], [const]) Values along an exponential curve
HARMEAN(number, ...1) The harmonic mean
HEX2BIN(number, [places]) A hexadecimal number as binary
HEX2DEC(number) A hexadecimal number as a decimal
HEX2OCT(number, [places]) A hexadecimal number as octal
*HLOOKUP(lookup_value, table_array, row_index_num, [range_lookup]) Finds a value in the first row and returns one below it
HOUR(serial_number) The hour of a time
HSTACK(array, ...1) Ranges side by side
HYPERLINK(link_location, [friendly_name]) A link to a page or a place
HYPGEOM.DIST(sample_s, number_sample, population_s, number_pop, cumulative) The hypergeometric distribution
HYPGEOMDIST(sample_s, number_sample, population_s, number_pop) An older form of HYPGEOM.DIST
*IF(logical_test, value_if_true, [value_if_false]) One value when a condition is true, and another when it is not
*IFERROR(value, value_if_error) A value, or another in place of an error
*IFNA(value, value_if_na) A value, or another in place of #N/A
*IFS(logical_test, value_if_true, ...2) The value of the first condition that is true
IMABS(inumber) The size of a complex number
IMAGINARY(inumber) The imaginary part of a complex number
IMARGUMENT(inumber) The angle of a complex number
IMCONJUGATE(inumber) The conjugate of a complex number
IMCOS(inumber) The cosine of a complex number
IMCOSH(inumber) The hyperbolic cosine of a complex number
IMCOT(inumber) The cotangent of a complex number
IMCSC(inumber) The cosecant of a complex number
IMCSCH(inumber) The hyperbolic cosecant of a complex number
IMDIV(inumber1, inumber2) One complex number divided by another
IMEXP(inumber) e to the power of a complex number
IMLN(inumber) The natural logarithm of a complex number
IMLOG10(inumber) The base 10 logarithm of a complex number
IMLOG2(inumber) The base 2 logarithm of a complex number
IMPOWER(inumber, number) A complex number to a power
IMPRODUCT(inumber, ...1) The product of complex numbers
IMREAL(inumber) The real part of a complex number
IMSEC(inumber) The secant of a complex number
IMSECH(inumber) The hyperbolic secant of a complex number
IMSIN(inumber) The sine of a complex number
IMSINH(inumber) The hyperbolic sine of a complex number
IMSQRT(inumber) The square root of a complex number
IMSUB(inumber1, inumber2) One complex number less another
IMSUM(inumber, ...1) The sum of complex numbers
IMTAN(inumber) The tangent of a complex number
*INDEX(array, row_num, [column_num], [area_num]) The value at a row and column of a range
*INDIRECT(ref_text, [a1]) The cell or range that text names
INFO(type_text) A fact about the program
*INT(number) Rounds down to a whole number
INTERCEPT(known_ys, known_xs) Where the line of best fit crosses the axis
INTRATE(settlement, maturity, investment, redemption, [basis]) The interest rate of a fully invested security
*IPMT(rate, per, nper, pv, [fv], [type]) The interest in one payment of a loan
*IRR(values, [guess]) The rate of return of regular cash flows
*ISBLANK(value) TRUE for an empty cell
ISERR(value) TRUE for any error but #N/A
*ISERROR(value) TRUE for any error
ISEVEN(number) TRUE for an even number
ISFORMULA(reference) TRUE for a cell that holds a formula
ISLOGICAL(value) TRUE for TRUE or FALSE
ISNA(value) TRUE for #N/A
ISNONTEXT(value) TRUE for anything but text
*ISNUMBER(value) TRUE for a number
ISO.CEILING(number, [significance]) Rounds up to a multiple, whatever the sign
ISODD(number) TRUE for an odd number
ISOMITTED(argument) TRUE when a LAMBDA was not given this argument
ISOWEEKNUM(date) The ISO week of the year
ISPMT(rate, per, nper, pv) Interest in a period, with equal payments of principal
ISREF(value) TRUE for a reference
ISTEXT(value) TRUE for text
KURT(number, ...1) How heavy the tails of a set of values are
LAMBDA([parameter], ...1, calculation) A function of your own
*LARGE(array, k) The largest value, or the second, third and so on
LCM(number, ...1) The least common multiple
*LEFT(text, [num_chars]) The first characters of text
LEFTB(text, [num_bytes]) The first bytes of text
*LEN(text) How many characters text has
LENB(text) How many bytes text has
*LET(name, name_value, ...2, calculation) Names a value to use in a calculation
LINEST(known_ys, [known_xs], [const], [stats]) The statistics of a line of best fit
*LN(number) The natural logarithm
LOG(number, [base]) The logarithm in any base
LOG10(number) The base 10 logarithm
LOGEST(known_ys, [known_xs], [const], [stats]) The statistics of an exponential curve of best fit
LOGINV(probability, mean, standard_dev) An older form of LOGNORM.INV
LOGNORM.DIST(x, mean, standard_dev, cumulative) The lognormal distribution
LOGNORM.INV(probability, mean, standard_dev) The value at a probability of the lognormal distribution
LOGNORMDIST(x, mean, standard_dev) An older form of LOGNORM.DIST
LOOKUP(lookup_value, lookup_vector, [result_vector]) Finds a value in a sorted row or column
*LOWER(text) Text in small letters
MAKEARRAY(rows, columns, lambda) A range filled by a LAMBDA
MAP(array, ...1, lambda) Runs a LAMBDA on each value
*MATCH(lookup_value, lookup_array, [match_type]) The position of a value in a row or column
*MAX(number, ...1) The largest number
MAXA(value, ...1) The largest value, counting text as 0 and TRUE as 1
*MAXIFS(max_range, criteria_range, criteria, ...2) The largest of the cells that meet every condition
MDETERM(array) The determinant of a matrix
MDURATION(settlement, maturity, coupon, yld, frequency, [basis]) A security's modified duration
*MEDIAN(number, ...1) The middle value
*MID(text, start_num, num_chars) Characters from the middle of text
MIDB(text, start_num, num_bytes) Bytes from the middle of text
*MIN(number, ...1) The smallest number
MINA(value, ...1) The smallest value, counting text as 0 and TRUE as 1
*MINIFS(min_range, criteria_range, criteria, ...2) The smallest of the cells that meet every condition
MINUTE(serial_number) The minute of a time
MINVERSE(array) The inverse of a matrix
MIRR(values, finance_rate, reinvest_rate) The rate of return with separate borrowing and reinvestment rates
MMULT(array1, array2) The product of two matrices
*MOD(number, divisor) What is left after a division
MODE(number, ...1) An older form of MODE.SNGL
MODE.MULT(number, ...1) The values that occur most often
MODE.SNGL(number, ...1) The value that occurs most often
*MONTH(serial_number) The month of a date, from 1 to 12
*MROUND(number, multiple) Rounds to the nearest multiple
MULTINOMIAL(number, ...1) The multinomial of a set of numbers
MUNIT(dimension) The unit matrix of a size
N(value) A value as a number
NA() The error #N/A
NEGBINOM.DIST(number_f, number_s, probability_s, cumulative) The negative binomial distribution
NEGBINOMDIST(number_f, number_s, probability_s) An older form of NEGBINOM.DIST
*NETWORKDAYS(start_date, end_date, [holidays]) How many working days there are between two dates
NETWORKDAYS.INTL(start_date, end_date, [weekend], [holidays]) Working days between two dates, with weekends you choose
NOMINAL(effect_rate, npery) The nominal yearly interest rate
NORM.DIST(x, mean, standard_dev, cumulative) The normal distribution
NORM.INV(probability, mean, standard_dev) The value at a probability of the normal distribution
NORM.S.DIST(z, cumulative) The standard normal distribution
NORM.S.INV(probability) The value at a probability of the standard normal distribution
NORMDIST(x, mean, standard_dev, cumulative) An older form of NORM.DIST
NORMINV(probability, mean, standard_dev) An older form of NORM.INV
NORMSDIST(z) An older form of NORM.S.DIST
NORMSINV(probability) An older form of NORM.S.INV
*NOT(logical) TRUE becomes FALSE, and FALSE becomes TRUE
NOW() The date and time now
*NPER(rate, pmt, pv, [fv], [type]) How many payments a loan or investment takes
*NPV(rate, value, ...1) What future cash flows are worth one period before the first
NUMBERVALUE(text, [decimal_separator], [group_separator]) Text as a number, with separators you choose
OCT2BIN(number, [places]) An octal number as binary
OCT2DEC(number) An octal number as a decimal
OCT2HEX(number, [places]) An octal number as hexadecimal
ODD(number) Rounds away from zero to an odd number
ODDFPRICE(settlement, maturity, issue, first_coupon, rate, yld, redemption, frequency, [basis]) The price of a security with an odd first period
ODDFYIELD(settlement, maturity, issue, first_coupon, rate, pr, redemption, frequency, [basis]) The yield of a security with an odd first period
ODDLPRICE(settlement, maturity, last_interest, rate, yld, redemption, frequency, [basis]) The price of a security with an odd last period
ODDLYIELD(settlement, maturity, last_interest, rate, pr, redemption, frequency, [basis]) The yield of a security with an odd last period
*OFFSET(reference, rows, cols, [height], [width]) A range some rows and columns away from another
*OR(logical, ...1) TRUE when any condition is true
PDURATION(rate, pv, fv) How many periods an investment takes to reach a value
PEARSON(array1, array2) The Pearson correlation of two sets of values
PERCENTILE(array, k) An older form of PERCENTILE.INC
PERCENTILE.EXC(array, k) The value at a percentile, leaving out 0 and 1
PERCENTILE.INC(array, k) The value at a percentile, from 0 to 1
PERCENTOF(data_subset, data_all) The share a part has of the whole
PERCENTRANK(array, x, [significance]) An older form of PERCENTRANK.INC
PERCENTRANK.EXC(array, x, [significance]) A value's rank as a share, leaving out 0 and 1
PERCENTRANK.INC(array, x, [significance]) A value's rank as a share, from 0 to 1
PERMUT(number, number_chosen) How many ordered ways there are to choose from a set
PERMUTATIONA(number, number_chosen) How many ordered ways there are to choose, with repeats
PHI(x) The density of the standard normal distribution
PI() The number pi
*PMT(rate, nper, pv, [fv], [type]) The regular payment on a loan
POISSON(x, mean, cumulative) An older form of POISSON.DIST
POISSON.DIST(x, mean, cumulative) The Poisson distribution
*POWER(number, power) A number raised to a power
*PPMT(rate, per, nper, pv, [fv], [type]) The principal in one payment of a loan
PRICE(settlement, maturity, rate, yld, redemption, frequency, [basis]) The price of a security that pays at intervals
PRICEDISC(settlement, maturity, discount, redemption, [basis]) The price of a discounted security
PRICEMAT(settlement, maturity, issue, rate, yld, [basis]) The price of a security that pays at maturity
PROB(x_range, prob_range, lower_limit, [upper_limit]) The chance of a value between two limits
*PRODUCT(number, ...1) Multiplies numbers
*PROPER(text) Text with a capital at the start of each word
*PV(rate, nper, pmt, [fv], [type]) What an investment is worth now
QUARTILE(array, quart) An older form of QUARTILE.INC
QUARTILE.EXC(array, quart) A quartile, leaving out 0 and 1
QUARTILE.INC(array, quart) A quartile, from the smallest value to the largest
QUOTIENT(numerator, denominator) The whole part of a division
RADIANS(angle) Degrees as radians
RAND() A random number from 0 to 1
RANDARRAY([rows], [columns], [min], [max], [whole_number]) A range of random numbers
RANDBETWEEN(bottom, top) A random whole number between two others
RANK(number, ref, [order]) An older form of RANK.EQ
RANK.AVG(number, ref, [order]) A number's place in a list; ties share the average place
RANK.EQ(number, ref, [order]) A number's place in a list; ties share the top place
*RATE(nper, pmt, pv, [fv], [type], [guess]) The interest rate per period of a loan
RECEIVED(settlement, maturity, investment, discount, [basis]) What a fully invested security pays at maturity
REDUCE([initial_value], array, lambda) One result from a range, by a LAMBDA
REGEXEXTRACT(text, pattern, [return_mode], [case_sensitivity]) The part of text that matches a pattern
REGEXREPLACE(text, pattern, replacement, [occurrence], [case_sensitivity]) Replaces what matches a pattern
REGEXTEST(text, pattern, [case_sensitivity]) TRUE when text matches a pattern
REPLACE(old_text, start_num, num_chars, new_text) Replaces characters by their position
REPLACEB(old_text, start_num, num_bytes, new_text) Replaces bytes by their position
REPT(text, number_times) Text repeated
*RIGHT(text, [num_chars]) The last characters of text
RIGHTB(text, [num_bytes]) The last bytes of text
ROMAN(number, [form]) A number as a Roman numeral
*ROUND(number, num_digits) Rounds to a number of digits
*ROUNDDOWN(number, num_digits) Rounds towards zero
*ROUNDUP(number, num_digits) Rounds away from zero
*ROW([reference]) A cell's row number
*ROWS(array) How many rows a range has
RRI(nper, pv, fv) The growth rate that takes one value to another
RSQ(known_ys, known_xs) How well a line fits, from 0 to 1
SCAN([initial_value], array, lambda) Each step of a running result, by a LAMBDA
*SEARCH(find_text, within_text, [start_num]) Where text starts in other text, whatever the capitals
SEARCHB(find_text, within_text, [start_num]) Where text starts in other text, in bytes
SEC(number) The secant of an angle in radians
SECH(number) The hyperbolic secant
SECOND(serial_number) The second of a time
*SEQUENCE(rows, [columns], [start], [step]) A run of numbers
SERIESSUM(x, n, m, coefficients) The sum of a power series
SHEET([value]) A sheet's number
SHEETS([reference]) How many sheets there are
SIGN(number) 1, 0 or -1 for the sign of a number
SIN(number) The sine of an angle in radians
SINH(number) The hyperbolic sine
SKEW(number, ...1) How lopsided a sample is
SKEW.P(number, ...1) How lopsided a whole population is
*SLN(cost, salvage, life) Straight-line depreciation for one period
SLOPE(known_ys, known_xs) The slope of the line of best fit
*SMALL(array, k) The smallest value, or the second, third and so on
*SORT(array, [sort_index], [sort_order], [by_col]) A range in order
SORTBY(array, by_array, [sort_order], ...2) A range in the order of another
SPARKLINE(data, [options], [scale]) A small chart in the cell, such as {"charttype","column"}. Cells in scale set its ends
*SQRT(number) The square root
SQRTPI(number) The square root of a number times pi
STANDARDIZE(x, mean, standard_dev) How many standard deviations a value is from the average
STDEV(number, ...1) An older form of STDEV.S
STDEV.P(number, ...1) The standard deviation of a whole population
STDEV.S(number, ...1) The standard deviation of a sample
STDEVA(value, ...1) The standard deviation of a sample, counting text as 0
STDEVP(number, ...1) An older form of STDEV.P
STDEVPA(value, ...1) The standard deviation of a population, counting text as 0
STEYX(known_ys, known_xs) The standard error of a line of best fit
*SUBSTITUTE(text, old_text, new_text, [instance_num]) Replaces text with other text
*SUBTOTAL(function_num, ref, ...1) A total that leaves out other subtotals and hidden rows
*SUM(number, ...1) Adds numbers
*SUMIF(range, criteria, [sum_range]) Adds the cells that meet a condition
*SUMIFS(sum_range, criteria_range, criteria, ...2) Adds the cells that meet every condition
*SUMPRODUCT(array, ...1) Multiplies ranges cell by cell and adds the results
SUMSQ(number, ...1) The sum of squares
SUMX2MY2(array_x, array_y) The sum of the differences of squares
SUMX2PY2(array_x, array_y) The sum of the sums of squares
SUMXMY2(array_x, array_y) The sum of squared differences
*SWITCH(expression, value, result, ...2, [default]) The result beside the first value that matches
SYD(cost, salvage, life, per) Sum-of-years' digits depreciation
T(value) A value if it is text, and nothing if not
T.DIST(x, deg_freedom, cumulative) The t distribution
T.DIST.2T(x, deg_freedom) Both tails of the t distribution
T.DIST.RT(x, deg_freedom) The right tail of the t distribution
T.INV(probability, deg_freedom) The value at a left-tail probability of the t distribution
T.INV.2T(probability, deg_freedom) The value at a two-tailed probability of the t distribution
T.TEST(array1, array2, tails, type) The t-test for equal averages
TAKE(array, rows, [columns]) The first or last rows or columns of a range
TAN(number) The tangent of an angle in radians
TANH(number) The hyperbolic tangent
TBILLEQ(settlement, maturity, discount) The yield of a Treasury bill, as a bond's
TBILLPRICE(settlement, maturity, discount) The price of a Treasury bill
TBILLYIELD(settlement, maturity, pr) The yield of a Treasury bill
TDIST(x, deg_freedom, tails) An older form of T.DIST.2T and T.DIST.RT
*TEXT(value, format_text) A number as text in a format you choose
TEXTAFTER(text, delimiter, [instance_num], [match_mode], [match_end], [if_not_found]) The text after a character or word
TEXTBEFORE(text, delimiter, [instance_num], [match_mode], [match_end], [if_not_found]) The text before a character or word
*TEXTJOIN(delimiter, ignore_empty, text, ...1) Joins text with something between
TEXTSPLIT(text, col_delimiter, [row_delimiter], [ignore_empty], [match_mode], [pad_with]) Splits text into cells
TIME(hour, minute, second) A time from its hour, minute and second
TIMEVALUE(time_text) The time that text stands for
TINV(probability, deg_freedom) An older form of T.INV.2T
TOCOL(array, [ignore], [scan_by_column]) A range as one column
*TODAY() Today's date
TOROW(array, [ignore], [scan_by_column]) A range as one row
*TRANSPOSE(array) Rows become columns, and columns rows
TREND(known_ys, [known_xs], [new_xs], [const]) Values along a line of best fit
*TRIM(text) Text without extra spaces
TRIMMEAN(array, percent) The average without the highest and lowest values
TRIMRANGE(range, [trim_rows], [trim_cols]) A range without empty rows and columns at its edges
TRUE() The value TRUE
TRUNC(number, [num_digits]) Cuts a number off, without rounding
TTEST(array1, array2, tails, type) An older form of T.TEST
TYPE(value) A number for the kind of value
UNICHAR(number) The character with this Unicode number
UNICODE(text) The Unicode number of the first character
*UNIQUE(array, [by_col], [exactly_once]) A range without repeats
*UPPER(text) Text in capitals
*VALUE(text) Text as a number
VALUETOTEXT(value, [format]) A value as text
VAR(number, ...1) An older form of VAR.S
VAR.P(number, ...1) The variance of a whole population
VAR.S(number, ...1) The variance of a sample
VARA(value, ...1) The variance of a sample, counting text as 0
VARP(number, ...1) An older form of VAR.P
VARPA(value, ...1) The variance of a population, counting text as 0
VDB(cost, salvage, life, start_period, end_period, [factor], [no_switch]) Declining balance depreciation between two periods
*VLOOKUP(lookup_value, table_array, col_index_num, [range_lookup]) Finds a value in the first column and returns one beside it
VSTACK(array, ...1) Ranges one under another
*WEEKDAY(serial_number, [return_type]) The day of the week, as a number
WEEKNUM(serial_number, [return_type]) The week of the year
WEIBULL(x, alpha, beta, cumulative) An older form of WEIBULL.DIST
WEIBULL.DIST(x, alpha, beta, cumulative) The Weibull distribution
*WORKDAY(start_date, days, [holidays]) The date a number of working days away
WORKDAY.INTL(start_date, days, [weekend], [holidays]) The date some working days away, with weekends you choose
WRAPCOLS(vector, wrap_count, [pad_with]) A row or column wrapped into columns
WRAPROWS(vector, wrap_count, [pad_with]) A row or column wrapped into rows
*XIRR(values, dates, [guess]) The rate of return of cash flows on given dates
*XLOOKUP(lookup_value, lookup_array, return_array, [if_not_found], [match_mode], [search_mode]) Finds a value and returns the one in the same place of another range
XMATCH(lookup_value, lookup_array, [match_mode], [search_mode]) The position of a value, with more ways to match
*XNPV(rate, values, dates) What cash flows on given dates are worth now
XOR(logical, ...1) TRUE when an odd number of conditions are true
*YEAR(serial_number) The year of a date
*YEARFRAC(start_date, end_date, [basis]) The part of a year between two dates
YIELD(settlement, maturity, rate, pr, redemption, frequency, [basis]) The yield of a security that pays at intervals
YIELDDISC(settlement, maturity, pr, redemption, [basis]) The yearly yield of a discounted security
YIELDMAT(settlement, maturity, issue, rate, pr, [basis]) The yearly yield of a security that pays at maturity
Z.TEST(array, x, [sigma]) The chance of an average this high or higher
ZTEST(array, x, [sigma]) An older form of Z.TEST
`;

function read(line: string): FunctionInfo {
  const [, star, name, inside, about] = /^(\*?)([A-Z0-9.]+)\((.*?)\) (.+)$/.exec(line)!;
  const parts = inside ? inside!.split(', ') : [];
  const dots = parts.findIndex((p) => p.startsWith('...'));
  return {
    name: name!,
    args: parts
      .filter((_, i) => i !== dots)
      .map((p) => ({
        name: p.replace(/[[\]]/g, ''),
        optional: p.startsWith('['),
      })),
    repeats: dots < 0 ? 0 : Number(parts[dots]!.slice(3)),
    last: dots < 0 ? 0 : parts.length - dots - 1,
    about: about!,
    common: !!star,
  };
}

/** Every function on offer, by name and in alphabetical order. */
export const FUNCTIONS: ReadonlyMap<string, FunctionInfo> = new Map(
  LINES.trim()
    .split('\n')
    .map((line) => [read(line).name, read(line)]),
);
