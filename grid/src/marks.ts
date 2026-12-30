import type { CellSpark, Hue, IconSet } from './model';
export type { CellSpark } from './model';
import type { Rect } from './viewport';

/** The pictures of the icon sets, on a square of 12. `crates/sheet-live/src/draw.rs` has the same. */
const SHAPES = {
  up: 'M6 1L11 6.5H8V11H4V6.5H1Z',
  rising: 'M11 1V8L8.6 5.6L4 10.2L1.8 8L6.4 3.4L4 1Z',
  level: 'M11 6L5.5 11V8H1V4H5.5V1Z',
  falling: 'M11 11H4L6.4 8.6L1.8 4L4 1.8L8.6 6.4L11 4Z',
  down: 'M6 11L1 5.5H4V1H8V5.5H11Z',
  circle: 'M6 1A5 5 0 0 1 6 11A5 5 0 0 1 6 1Z',
  triangle: 'M6 1L11.5 11H0.5Z',
  diamond: 'M6 0.5L11.5 6L6 11.5L0.5 6Z',
  flag: 'M2 1H3.2V1.6H11L8.8 4.6L11 7.6H3.2V11.5H2Z',
} as const;

type Look = [shape: keyof typeof SHAPES, color: string, words: string];

const ICONS: Record<Exclude<IconSet, 'ratings5'>, Look[]> = {
  arrows3: [
    ['down', 'danger', 'down arrow'],
    ['level', 'warning', 'level arrow'],
    ['up', 'success', 'up arrow'],
  ],
  arrows5: [
    ['down', 'danger', 'down arrow'],
    ['falling', 'warning', 'falling arrow'],
    ['level', 'warning', 'level arrow'],
    ['rising', 'warning', 'rising arrow'],
    ['up', 'success', 'up arrow'],
  ],
  lights3: [
    ['circle', 'danger', 'red light'],
    ['circle', 'warning', 'yellow light'],
    ['circle', 'success', 'green light'],
  ],
  signs3: [
    ['diamond', 'danger', 'red sign'],
    ['triangle', 'warning', 'yellow sign'],
    ['circle', 'success', 'green sign'],
  ],
  flags3: [
    ['flag', 'danger', 'red flag'],
    ['flag', 'warning', 'yellow flag'],
    ['flag', 'success', 'green flag'],
  ],
};

/** The side of an icon, and the room it takes from the text. */
export const ICON = 12;
export const ICON_ROOM = 18;

const paths = new Map<string, Path2D>();

/** What an icon is made of: paths on a square of 12, with the names of their colours. */
export function iconShapes({
  set,
  at,
}: {
  set: IconSet;
  at: number;
}): { d: string; color: string }[] {
  if (set === 'ratings5')
    return [0, 1, 2, 3].map((i) => ({
      d: `M${i * 3} ${8 - i * 2.5}h2V11.5h-2Z`,
      color: i < at ? 'accent' : 'border-strong',
    }));
  const [shape, color] = ICONS[set][at] ?? ICONS[set][0]!;
  return [{ d: SHAPES[shape], color }];
}

export function drawIcon(
  ctx: CanvasRenderingContext2D,
  icon: { set: IconSet; at: number },
  { x, y }: Pick<Rect, 'x' | 'y'>,
  color: (token: string) => string,
): void {
  ctx.save();
  ctx.translate(x, y);
  for (const { d, color: token } of iconShapes(icon)) {
    let path = paths.get(d);
    if (!path) paths.set(d, (path = new Path2D(d)));
    ctx.fillStyle = color(token);
    ctx.fill(path);
  }
  ctx.restore();
}

/** A part of a small chart: a path that is filled, or drawn as a line of some width. */
export interface SparkShape {
  d: string;
  color: string;
  line?: number;
  opacity?: number;
}

const near = (n: number) => Math.round(n * 10) / 10;
const dot = (x: number, y: number, r: number) =>
  `M${near(x - r)} ${near(y)}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0Z`;

/** The small chart of a cell of this size. `draw_spark` in `crates/sheet-live/src/draw.rs` draws the same. */
export function sparkShapes(spark: CellSpark, width: number, height: number): SparkShape[] {
  const [left, top, wide, high] = [4, 3, width - 9, height - 7];
  if (wide < 4 || high < 4) return [];
  const { kind, values, base, color } = spark;
  const y = (value: number) => top + high * (1 - value);
  const axis: SparkShape[] = spark.axis
    ? [{ d: `M${left} ${near(y(base))}h${wide}`, color: 'border-strong', line: 1 }]
    : [];
  if (kind === 'bar') {
    const thick = Math.min(high, 8);
    const [at, r] = [top + (high - thick) / 2, thick / 2];
    const full = wide * (values[0] ?? 0);
    const bar = (long: number) =>
      `M${left + r} ${at}h${near(long - thick)}a${r} ${r} 0 0 1 0 ${thick}h${-near(long - thick)}a${r} ${r} 0 0 1 0 ${-thick}Z`;
    const track = { d: bar(Math.max(wide, thick)), color, opacity: 0.16 };
    return full > 0 ? [track, { d: bar(Math.max(full, thick)), color }] : [track];
  }
  const marked = new Map(spark.marks);
  if (kind === 'columns') {
    const band = wide / values.length;
    const gap = band >= 4 ? 1 : band >= 2 ? 0.5 : 0;
    // A few columns do not fill a wide cell with blocks.
    const each = Math.min(band - gap, 14);
    // One path for each colour, as there can be many columns.
    const paths = new Map<string, string>();
    values.forEach((value, at) => {
      if (value === null || value === base) return;
      const x = left + band * (at + 0.5) - each / 2;
      const tall = Math.max(high * Math.abs(value - base), 1);
      const own = marked.get(at) ?? color;
      const from = value > base ? y(base) - tall : y(base);
      const d = `M${near(x)} ${near(from)}h${near(each)}v${near(tall)}h${-near(each)}Z`;
      paths.set(own, (paths.get(own) ?? '') + d);
    });
    return [...[...paths].map(([color, d]) => ({ d, color })), ...axis];
  }
  const x = (at: number) =>
    values.length === 1 ? left + wide / 2 : left + (wide * at) / (values.length - 1);
  let line = '';
  const dots: [at: number, color: string][] = [];
  values.forEach((value, at) => {
    if (value === null) return;
    const before = (values[at - 1] ?? null) !== null;
    line += `${before ? 'L' : 'M'}${near(x(at))} ${near(y(value))}`;
    // A number between two gaps has no line.
    if (!before && (values[at + 1] ?? null) === null && !marked.has(at)) dots.push([at, color]);
  });
  const size = Math.max(spark.width / 2 + 1.25, 1.5);
  return [
    ...axis,
    { d: line, color, line: spark.width },
    ...[...dots, ...marked].flatMap(([at, color]) => {
      const value = values[at] ?? null;
      return value === null ? [] : [{ d: dot(x(at), y(value), size), color }];
    }),
  ];
}

export function drawSpark(
  ctx: CanvasRenderingContext2D,
  spark: CellSpark,
  { x, y, width, height }: Rect,
  color: (token: string) => string,
): void {
  ctx.save();
  ctx.translate(x, y);
  ctx.lineJoin = ctx.lineCap = 'round';
  for (const shape of sparkShapes(spark, width, height)) {
    const path = new Path2D(shape.d);
    ctx.globalAlpha = shape.opacity ?? 1;
    if (shape.line) {
      ctx.lineWidth = shape.line;
      ctx.strokeStyle = color(shape.color);
      ctx.stroke(path);
    } else {
      ctx.fillStyle = color(shape.color);
      ctx.fill(path);
    }
  }
  ctx.restore();
}

/** An icon in words, for those who do not see it. */
export const describeIcon = ({ set, at }: { set: IconSet; at: number }): string =>
  set === 'ratings5' ? `rating ${at} of 4` : (ICONS[set][at]?.[2] ?? '');

type Channels = [number, number, number];

const channels = (color: string): Channels | null => {
  // A built stylesheet writes `#ffffff` as `#fff`.
  const hex = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i.test(color) && color.slice(1);
  if (!hex) return null;
  const step = hex.length / 3;
  return [0, 1, 2].map((i) => parseInt(hex.slice(i * step, (i + 1) * step).padEnd(2, hex[i]), 16)) as Channels; // prettier-ignore
};

/** The colour some way from one to another. */
export function blend(from: string, to: string, part: number): string {
  const [a, b] = [channels(from), channels(to)];
  if (!a || !b) return part < 0.5 ? from : to;
  return `#${a.map((v, i) => Math.round(v + (b[i]! - v) * part).toString(16).padStart(2, '0')).join('')}`; // prettier-ignore
}

/** How well one colour reads on another, from 1 to 21, as WCAG counts it. */
export function contrast(one: string, other: string): number {
  const light = (color: string) => {
    const parts = channels(color)?.map((v) => {
      const s = v / 255;
      return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    });
    return parts ? 0.2126 * parts[0]! + 0.7152 * parts[1]! + 0.0722 * parts[2]! : 0.5;
  };
  const [a, b] = [light(one), light(other)];
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

/** The colors that a choice of a list can show on. `Hue` in `crates/sheet-model/src/style.rs` has the same. */
export const HUES: Record<Hue, string> = {
  gray: '#6b7280',
  red: '#ef4444',
  orange: '#f97316',
  yellow: '#eab308',
  green: '#22a050',
  teal: '#0da0aa',
  blue: '#3b6ef6',
  purple: '#8b50f0',
  pink: '#ec4899',
};

/** How much of a color shows on the surface under it, so that the text's own color reads well on it. */
export const TINT = 0.28;

/** The look of a choice on its color, for a page. */
export const pillStyle = (hue: Hue): { backgroundColor: string } => ({
  backgroundColor: `color-mix(in srgb, var(--color-surface), ${HUES[hue]} ${TINT * 100}%)`,
});

/** How far the color goes on beside the words, and the side of a checkbox. */
export const PILL = 7;
export const CHECK = 14;

const TICK = 'M3.5 7.3L6 9.8L10.7 4.6';

/** Where the box of a checkbox is in its cell. */
export const checkRect = ({ x, y, width, height }: Rect): Rect => ({
  x: Math.round(x + (width - CHECK) / 2),
  y: Math.round(y + (height - CHECK) / 2),
  width: CHECK,
  height: CHECK,
});

/** A box to tick, in the middle of its cell. */
export function drawCheck(
  ctx: CanvasRenderingContext2D,
  on: boolean,
  cell: Rect,
  color: (token: string) => string,
): void {
  const { x, y } = checkRect(cell);
  ctx.save();
  ctx.translate(x, y);
  ctx.beginPath();
  if (on) {
    ctx.roundRect(0, 0, CHECK, CHECK, 3);
    ctx.fillStyle = color('accent');
    ctx.fill();
    ctx.strokeStyle = color('on-accent');
    ctx.lineWidth = 1.8;
    ctx.stroke(new Path2D(TICK));
  } else {
    ctx.roundRect(0.5, 0.5, CHECK - 1, CHECK - 1, 2.5);
    ctx.fillStyle = color('surface');
    ctx.fill();
    ctx.strokeStyle = color('text-muted');
    ctx.stroke();
  }
  ctx.restore();
}

/** What text needs to read well. */
const READS = 4.5;

/** The text's own colour on a fill that a rule gave, or the one of the others that reads best there. */
export const textOn = (fill: string, own: string, others: readonly string[]): string =>
  contrast(own, fill) >= READS
    ? own
    : [own, ...others].reduce((a, b) => (contrast(b, fill) > contrast(a, fill) ? b : a));

/**
 * A text colour that somebody chose, as light as it has to be on a dark surface. Dark blue words from an
 * Excel file would hardly show there. What reads well stays as it is.
 */
export function lighter(own: string, surface: string, text: string): string {
  for (let part = 0; part < 1; part += 0.1) {
    const mixed = blend(own, text, part);
    if (contrast(mixed, surface) >= READS) return mixed;
  }
  return text;
}

/** A bar's colour, as much of it as lets the text over it read well. */
export function barUnder(color: string, text: string, surface: string): string {
  for (const part of [0, 0.25, 0.5, 0.7]) {
    const mixed = blend(color, surface, part);
    if (contrast(mixed, text) >= READS) return mixed;
  }
  return blend(color, surface, 0.8);
}
