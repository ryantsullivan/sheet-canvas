// Numbers and dates in English. The JavaScript engine can carry every language, but the tables are
// about 15 MB, so other locales are written as English and reported.
const G = globalThis;
export const foreign = new Set();
// Time zones other than UTC and the machine's own, for which there is no table either.
export const zones = new Set();
const HERE = globalThis.__setup?.zone || 'UTC';
const note = (locales) => {
  const first = [].concat(locales ?? [])[0];
  if (first && !/^en\b/i.test(String(first))) foreign.add(String(first));
};
const british = (locales) => /^en-(GB|IE|AU|NZ|IN|ZA)$/i.test(String([].concat(locales ?? [])[0]));
const BRITISH = { K: 'k', M: 'm', B: 'bn', T: 'tn' };
const SYMBOLS = {
  USD: '$',
  EUR: '€',
  GBP: '£',
  JPY: '¥',
  INR: '₹',
  CAD: 'CA$',
  AUD: 'A$',
  CNY: 'CN¥',
  KRW: '₩',
  BRL: 'R$',
  MXN: 'MX$',
  NZD: 'NZ$',
  ILS: '₪',
  VND: '₫',
};
// Short names, with the plural where it differs.
const UNITS = {
  percent: ['%'],
  celsius: ['°C'],
  fahrenheit: ['°F'],
  degree: [' deg'],
  bit: [' bit'],
  byte: [' byte'],
  kilobyte: [' kB'],
  megabyte: [' MB'],
  gigabyte: [' GB'],
  terabyte: [' TB'],
  millisecond: [' ms'],
  second: [' sec'],
  minute: [' min'],
  hour: [' hr'],
  day: [' day', ' days'],
  week: [' wk', ' wks'],
  month: [' mth', ' mths'],
  year: [' yr', ' yrs'],
  millimeter: [' mm'],
  centimeter: [' cm'],
  meter: [' m'],
  kilometer: [' km'],
  inch: [' in'],
  foot: [' ft'],
  yard: [' yd'],
  mile: [' mi'],
  gram: [' g'],
  kilogram: [' kg'],
  ounce: [' oz'],
  pound: [' lb'],
  stone: [' st'],
  milliliter: [' mL'],
  liter: [' L'],
  gallon: [' gal'],
  acre: [' ac'],
  hectare: [' ha'],
};
const PER = { second: 's', hour: 'h', minute: 'min', day: 'd', month: 'm', year: 'y', week: 'w' };
const LONG = {
  foot: 'feet',
  inch: 'inches',
  celsius: 'degrees Celsius',
  fahrenheit: 'degrees Fahrenheit',
  percent: 'percent',
};
const ONE = { celsius: 'degree Celsius', fahrenheit: 'degree Fahrenheit' };
function unit(id, one, how) {
  const [of, per] = String(id).split('-per-');
  if (how === 'long') {
    const name = one ? (ONE[of] ?? of) : (LONG[of] ?? `${of}s`);
    return ` ${name}${per ? ` per ${per}` : ''}`;
  }
  if (per) {
    if (id === 'mile-per-hour') return how === 'narrow' ? 'mph' : ' mph';
    const text = `${UNITS[of]?.[0] ?? ` ${of}`}/${PER[per] ?? (UNITS[per]?.[0] ?? per).trim()}`;
    return how === 'narrow' ? text.trim() : text;
  }
  const [single, many = single] = UNITS[of] ?? [` ${of}`];
  if (how !== 'narrow') return one ? single : many;
  return (
    {
      minute: 'm',
      hour: 'h',
      second: 's',
      day: 'd',
      week: 'w',
      month: 'm',
      year: 'y',
      celsius: '°C',
      fahrenheit: '°',
    }[of] ?? single.trim()
  );
}

const group = (digits) => digits.replace(/\B(?=(\d{3})+$)/g, ',');
// Half away from zero, on the shortest decimal the number prints as.
function fixed(n, places) {
  const [digits, exponent = '0'] = String(n).split('e');
  const shifted = Math.round(Number(`${digits}e${Number(exponent) + places}`));
  return Number.isFinite(shifted) && Math.abs(shifted) < 1e15
    ? (shifted / 10 ** places).toFixed(places)
    : n.toFixed(places);
}

class NumberFormat {
  constructor(locales, options = {}) {
    note(locales);
    this.british = british(locales);
    const o = { style: 'decimal', notation: 'standard', useGrouping: true, ...options };
    const currency = o.currency && String(o.currency).toUpperCase();
    const money =
      o.style === 'currency' ? (['JPY', 'KRW', 'VND'].includes(currency) ? 0 : 2) : null;
    const compact = o.notation === 'compact';
    if (['scientific', 'engineering'].includes(o.notation)) foreign.add(`${o.notation} notation`);
    o.minimumFractionDigits =
      options.minimumFractionDigits ??
      Math.min(compact ? 0 : (money ?? 0), options.maximumFractionDigits ?? 20);
    o.maximumFractionDigits =
      options.maximumFractionDigits ??
      Math.max(o.minimumFractionDigits, money ?? (o.style === 'percent' ? 0 : 3));
    this.o = Object.assign(o, {
      currency,
      compact,
      free:
        options.minimumFractionDigits === undefined &&
        options.maximumFractionDigits === undefined &&
        options.maximumSignificantDigits === undefined,
    });
    this.format = (value) =>
      this.formatToParts(value)
        .map((p) => p.value)
        .join('');
  }
  formatToParts(value) {
    const o = this.o;
    let n = Number(value);
    const parts = [];
    const add = (type, text) => text && parts.push({ type, value: text });
    const negative = n < 0 || Object.is(n, -0);
    n = Math.abs(n);
    if (o.style === 'percent') n *= 100;
    let suffix = '';
    let max = o.maximumFractionDigits;
    if (o.compact) {
      const at = [
        [1e12, 'T'],
        [1e9, 'B'],
        [1e6, 'M'],
        [1e3, 'K'],
      ].find(([size]) => n >= size * 0.9995);
      if (at) [n, suffix] = [n / at[0], this.british ? BRITISH[at[1]] : at[1]];
      if (o.free) max = n >= 10 ? 0 : n >= 1 || n === 0 ? 1 : 1 - Math.floor(Math.log10(n));
    }
    let text;
    if (!Number.isFinite(n)) text = Number.isNaN(n) ? 'NaN' : '∞';
    else if (o.maximumSignificantDigits || o.minimumSignificantDigits) {
      text = String(Number(n.toPrecision(o.maximumSignificantDigits ?? 21)));
      const digits = text.replace('.', '').replace(/^0+/, '').length;
      const more = Math.max(0, (o.minimumSignificantDigits ?? 1) - Math.max(1, digits));
      if (more) text = `${text}${text.includes('.') ? '' : '.'}${'0'.repeat(more)}`;
    } else {
      text = fixed(n, max);
      if (max > o.minimumFractionDigits) {
        let [whole, rest = ''] = text.split('.');
        while (rest.length > o.minimumFractionDigits && rest.endsWith('0'))
          rest = rest.slice(0, -1);
        text = rest ? `${whole}.${rest}` : whole;
      }
    }
    let [whole, fraction] = text.split('.');
    whole = whole.padStart(o.minimumIntegerDigits ?? 1, '0');
    const zero = !/[1-9∞N]/.test(text);
    const brackets = negative && !zero && o.style === 'currency' && o.currencySign === 'accounting';
    if (brackets) add('literal', '(');
    else if (negative && !(zero && o.signDisplay === 'exceptZero') && o.signDisplay !== 'never')
      add('minusSign', '-');
    else if (o.signDisplay === 'always' || (o.signDisplay === 'exceptZero' && !zero))
      add('plusSign', '+');
    if (o.style === 'currency') {
      const symbol = o.currencyDisplay === 'code' ? null : SYMBOLS[o.currency];
      const abroad = this.british && o.currency === 'USD' && o.currencyDisplay !== 'narrowSymbol';
      add('currency', symbol ? (abroad ? 'US$' : symbol) : o.currency);
      if (!symbol) add('literal', '\u00a0');
    }
    add('integer', o.useGrouping === false || o.useGrouping === 'false' ? whole : group(whole));
    if (fraction)
      parts.push({ type: 'decimal', value: '.' }, { type: 'fraction', value: fraction });
    add('compact', suffix);
    if (o.style === 'percent') add('percentSign', '%');
    if (o.style === 'unit') add('unit', unit(o.unit, text === '1', o.unitDisplay));
    if (brackets) add('literal', ')');
    return parts;
  }
  formatRange(a, b) {
    return `${this.format(a)} – ${this.format(b)}`;
  }
  resolvedOptions() {
    return { locale: 'en-US', numberingSystem: 'latn', ...this.o };
  }
}

const MONTHS = [
  'January',
  'February',
  'March',
  'April',
  'May',
  'June',
  'July',
  'August',
  'September',
  'October',
  'November',
  'December',
];
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const DATE_STYLES = {
  full: { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' },
  long: { year: 'numeric', month: 'long', day: 'numeric' },
  medium: { year: 'numeric', month: 'short', day: 'numeric' },
  short: { year: '2-digit', month: 'numeric', day: 'numeric' },
};
const DATE = ['weekday', 'year', 'month', 'day'];
const TIME = ['hour', 'minute', 'second', 'dayPeriod', 'fractionalSecondDigits'];
class DateTimeFormat {
  constructor(locales, options = {}, defaults = 'date') {
    note(locales);
    this.british = british(locales);
    let o = { ...options };
    if (o.dateStyle) o = { ...o, ...DATE_STYLES[o.dateStyle] };
    if (o.timeStyle)
      o = {
        ...o,
        hour: 'numeric',
        minute: '2-digit',
        ...(o.timeStyle === 'short' ? {} : { second: '2-digit' }),
      };
    if (![...DATE, ...TIME].some((k) => o[k])) {
      if (defaults !== 'time')
        Object.assign(o, { year: 'numeric', month: 'numeric', day: 'numeric' });
      if (defaults !== 'date')
        Object.assign(o, { hour: 'numeric', minute: '2-digit', second: '2-digit' });
    }
    this.o = o;
    this.format = (value) =>
      this.formatToParts(value)
        .map((p) => p.value)
        .join('');
  }
  formatToParts(value) {
    const o = this.o;
    const d = value === undefined ? new Date() : new Date(value);
    if (Number.isNaN(d.getTime())) throw new RangeError('Invalid time value');
    const utc = /^(UTC|GMT|Etc\/UTC)$/i.test(o.timeZone ?? '') ? 'UTC' : '';
    if (o.timeZone && !utc && o.timeZone !== HERE) zones.add(String(o.timeZone));
    const get = (name) => d[`get${utc}${name}`]();
    const two = (n) => String(n).padStart(2, '0');
    const number = (n, how) => (how === '2-digit' ? two(n % 100) : String(n));
    const name = (list, i, how) =>
      how === 'long' ? list[i] : how === 'narrow' ? list[i][0] : list[i].slice(0, 3);
    const parts = [];
    const add = (type, text) => parts.push({ type, value: text });
    const between = (text) => parts.length && add('literal', text);
    // 05/03/2026, where the United States writes 3/5/2026.
    const pad = this.british && o.year ? '2-digit' : undefined;
    const words = o.month && !['numeric', '2-digit'].includes(o.month);
    const month = () =>
      o.month &&
      add(
        'month',
        words ? name(MONTHS, get('Month'), o.month) : number(get('Month') + 1, pad ?? o.month),
      );
    const day = () => o.day && add('day', number(get('Date'), words ? o.day : (pad ?? o.day)));
    if (o.weekday) add('weekday', name(DAYS, get('Day'), o.weekday));
    if (o.month || o.day) between(this.british && words && !o.year ? ' ' : ', ');
    const first = this.british ? day : month;
    const second = this.british ? month : day;
    first();
    if (o.month && o.day) add('literal', words ? ' ' : '/');
    second();
    if (o.year) {
      between(words ? (o.day && !this.british ? ', ' : ' ') : '/');
      add(
        'year',
        number(get('FullYear'), this.british && o.dateStyle === 'short' ? 'numeric' : o.year),
      );
    }
    if (o.hour || o.minute || o.second) {
      between(o.dateStyle === 'full' || o.dateStyle === 'long' ? ' at ' : ', ');
      const h24 =
        o.hour12 === false || o.hourCycle === 'h23' || (this.british && o.hour12 === undefined);
      const h = get('Hours');
      let any = false;
      const piece = (type, text) => {
        if (any) add('literal', ':');
        add(type, text);
        any = true;
      };
      if (o.hour) piece('hour', h24 ? two(h) : number(h % 12 || 12, o.hour));
      if (o.minute)
        piece(
          'minute',
          o.hour || o.second ? two(get('Minutes')) : number(get('Minutes'), o.minute),
        );
      if (o.second)
        piece('second', o.minute ? two(get('Seconds')) : number(get('Seconds'), o.second));
      if (o.hour && !h24) {
        add('literal', ' ');
        add('dayPeriod', h < 12 ? 'AM' : 'PM');
      }
    }
    return parts;
  }
  formatRange(a, b) {
    return `${this.format(a)} – ${this.format(b)}`;
  }
  resolvedOptions() {
    return {
      locale: 'en-US',
      calendar: 'gregory',
      numberingSystem: 'latn',
      timeZone: this.o.timeZone ?? HERE,
      ...this.o,
    };
  }
}

class PluralRules {
  constructor(locales, options = {}) {
    note(locales);
    this.ordinal = options.type === 'ordinal';
  }
  select(n) {
    if (!this.ordinal) return n === 1 ? 'one' : 'other';
    if (n % 100 >= 11 && n % 100 <= 13) return 'other';
    return { 1: 'one', 2: 'two', 3: 'few' }[n % 10] ?? 'other';
  }
}
class RelativeTimeFormat {
  constructor(locales, options = {}) {
    note(locales);
    this.auto = options.numeric === 'auto';
  }
  format(value, unit) {
    const one = String(unit).replace(/s$/, '');
    if (this.auto) {
      const near =
        { day: ['yesterday', 'today', 'tomorrow'] }[one] ??
        (['year', 'quarter', 'month', 'week'].includes(one)
          ? [`last ${one}`, `this ${one}`, `next ${one}`]
          : one === 'second' && value === 0
            ? ['', 'now']
            : []);
      if (near[value + 1]) return near[value + 1];
    }
    const n = Math.abs(value);
    const text = `${new NumberFormat('en').format(n)} ${one}${n === 1 ? '' : 's'}`;
    return value < 0 || Object.is(value, -0) ? `${text} ago` : `in ${text}`;
  }
}
class ListFormat {
  constructor(locales, options = {}) {
    note(locales);
    this.word = options.type === 'disjunction' ? 'or' : 'and';
  }
  format(items) {
    const all = [...items];
    if (all.length < 3) return all.join(` ${this.word} `);
    return `${all.slice(0, -1).join(', ')}, ${this.word} ${all.at(-1)}`;
  }
}
class Collator {
  constructor(locales, options = {}) {
    note(locales);
    const key = (s) => {
      const t = String(s);
      return options.sensitivity === 'base' || options.sensitivity === 'accent'
        ? t.toLowerCase()
        : t;
    };
    this.compare = (a, b) => {
      const [x, y] = [key(a), key(b)];
      if (options.numeric) {
        const [p, q] = [x.split(/(\d+)/), y.split(/(\d+)/)];
        for (let i = 0; i < Math.min(p.length, q.length); i++) {
          const by = i % 2 ? Number(p[i]) - Number(q[i]) : plain(p[i], q[i]);
          if (by) return Math.sign(by);
        }
        return Math.sign(p.length - q.length);
      }
      return plain(x, y);
    };
  }
  resolvedOptions() {
    return { locale: 'en-US' };
  }
}
const plain = (a, b) => {
  // Letters first, then accents, then capitals, as a dictionary sorts.
  const letters = (s) =>
    s
      .normalize('NFD')
      .replace(/[\u0300-\u036f]/g, '')
      .toLowerCase();
  const order = (x, y) => (x < y ? -1 : x > y ? 1 : 0);
  return order(letters(a), letters(b)) || order(a.toLowerCase(), b.toLowerCase()) || order(b, a);
};

class Segmenter {
  constructor(locales, options = {}) {
    note(locales);
    this.by = options.granularity ?? 'grapheme';
  }
  segment(text) {
    const pattern = {
      // A letter with its marks, or emoji joined into one.
      grapheme: /\r\n|\p{RI}\p{RI}|.(?:\p{M}|\p{EMod}|\u200d.)*/gsu,
      word: /[\p{L}\p{N}_'’\p{M}]+|[^\p{L}\p{N}_'’\p{M}]/gu,
      sentence: /[^.!?]+(?:[.!?]+\s*|$)|[.!?]+\s*/gu,
    }[this.by];
    return [...String(text).matchAll(pattern)].map((m) => ({
      segment: m[0],
      index: m.index,
      input: text,
      isWordLike: this.by === 'word' ? /[\p{L}\p{N}]/u.test(m[0]) : undefined,
    }));
  }
}
class DisplayNames {
  constructor(locales) {
    note(locales);
  }
  of(code) {
    foreign.add(`the name of ${code}`);
    return code;
  }
}

// Callable without `new`, as the real ones are.
const callable = (C) => new Proxy(C, { apply: (_, __, args) => new C(...args) });
for (const C of [
  NumberFormat,
  DateTimeFormat,
  PluralRules,
  RelativeTimeFormat,
  ListFormat,
  Collator,
])
  C.supportedLocalesOf = (l) => [].concat(l ?? []);
G.Intl = {
  NumberFormat: callable(NumberFormat),
  DateTimeFormat: callable(DateTimeFormat),
  PluralRules,
  RelativeTimeFormat,
  ListFormat,
  Collator: callable(Collator),
  Segmenter,
  DisplayNames,
  getCanonicalLocales: (l) => [].concat(l ?? []),
  supportedValuesOf: () => [],
};
const method = (proto, name, value) =>
  Object.defineProperty(proto, name, { value, writable: true, configurable: true });
// A date that is not one is written as such here, where `Intl.DateTimeFormat` throws.
const dated = (date, l, o, parts) =>
  Number.isNaN(date.getTime()) ? 'Invalid Date' : new DateTimeFormat(l, o, parts).format(date);
method(Number.prototype, 'toLocaleString', function (l, o) {
  return new NumberFormat(l, o).format(this);
});
method(BigInt.prototype, 'toLocaleString', function (l, o) {
  return new NumberFormat(l, o).format(this);
});
method(Date.prototype, 'toLocaleString', function (l, o) {
  return dated(this, l, o, 'both');
});
method(Date.prototype, 'toLocaleDateString', function (l, o) {
  return dated(this, l, o, 'date');
});
method(Date.prototype, 'toLocaleTimeString', function (l, o) {
  return dated(this, l, o, 'time');
});
method(String.prototype, 'localeCompare', function (b, l, o) {
  return new Collator(l, o).compare(String(this), String(b));
});
