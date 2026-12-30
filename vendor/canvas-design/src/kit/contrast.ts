import { flattenTokens } from './naming';
import { resolveTokens, type PartialThemeTokens } from './tokens';

/** A colour role drawn on another, and the WCAG 2.2 AA ratio it must reach. */
export interface ContrastPair {
  foreground: string;
  background: string;
  minimum: number;
}

const pair = (foreground: string, background: string, minimum: number): ContrastPair => ({
  foreground,
  background,
  minimum,
});

/**
 * The pairs every theme must pass: 4.5:1 for text, 3:1 for focus rings and other non-text marks.
 * The neutral tokens' unit test and `contrastReport` both run exactly this list.
 */
export const CONTRAST_PAIRS: readonly ContrastPair[] = Object.freeze([
  pair('text', 'surface', 4.5),
  pair('text', 'canvas', 4.5),
  pair('text', 'surface-sunken', 4.5),
  pair('text-muted', 'surface', 4.5),
  pair('text-muted', 'surface-raised', 4.5),
  pair('text-muted', 'canvas', 4.5),
  pair('text-faint', 'surface', 4.5),
  pair('text-faint', 'surface-raised', 4.5),
  pair('accent', 'surface', 4.5),
  pair('accent-text', 'accent', 4.5),
  pair('claude', 'surface', 4.5),
  pair('claude-text', 'claude', 4.5),
  pair('insert', 'insert-soft', 4.5),
  pair('delete', 'delete-soft', 4.5),
  pair('text', 'comment', 4.5),
  pair('text', 'comment-active', 4.5),
  pair('text', 'highlight', 4.5),
  pair('text', 'selection', 4.5),
  pair('danger', 'surface', 4.5),
  pair('warning', 'surface', 4.5),
  pair('callout-note', 'surface', 4.5),
  pair('callout-tip', 'surface', 4.5),
  pair('callout-important', 'surface', 4.5),
  pair('callout-warning', 'surface', 4.5),
  pair('callout-caution', 'surface', 4.5),
  pair('focus', 'surface', 3),
  pair('focus', 'canvas', 3),
  pair('border-strong', 'surface', 1.5),
  ...[
    'comment',
    'keyword',
    'string',
    'number',
    'function',
    'type',
    'attr',
    'tag',
    'meta',
    'inserted',
    'deleted',
  ].map((s) => pair(`syntax-${s}`, 'surface-sunken', 4.5)),
]);

type Rgba = [r: number, g: number, b: number, a: number];

/** Reads `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()` and `rgba()`; anything else is undefined. */
export function parseColor(value: string): Rgba | undefined {
  const v = value.trim().toLowerCase();
  const hex = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(v);
  if (hex) {
    let h = hex[1]!;
    if (h.length <= 4) h = [...h].map((c) => c + c).join('');
    const n = (i: number) => parseInt(h.slice(i, i + 2), 16);
    return [n(0), n(2), n(4), h.length === 8 ? n(6) / 255 : 1];
  }
  const fn = /^rgba?\(\s*([^)]*)\)$/.exec(v);
  if (fn) {
    const parts = fn[1]!.split(/[\s,/]+/).filter(Boolean);
    if (parts.length !== 3 && parts.length !== 4) return undefined;
    const channel = (p: string, max: number) =>
      p.endsWith('%') ? (Number(p.slice(0, -1)) / 100) * max : Number(p);
    const [r, g, b] = parts.slice(0, 3).map((p) => channel(p, 255));
    const a = parts[3] === undefined ? 1 : channel(parts[3], 1);
    const all = [r!, g!, b!, a];
    if (all.some((x) => !Number.isFinite(x))) return undefined;
    return [r!, g!, b!, Math.min(1, Math.max(0, a))];
  }
  return undefined;
}

function luminance([r, g, b]: Rgba): number {
  const [lr, lg, lb] = [r, g, b].map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
}

/** A translucent foreground is judged as it looks over the background. */
function over(fg: Rgba, bg: Rgba): Rgba {
  const a = fg[3];
  return [0, 1, 2].map((i) => fg[i]! * a + bg[i]! * (1 - a)).concat(1) as Rgba;
}

/** The WCAG contrast ratio of two colours, from 1 to 21; undefined when either cannot be read. */
export function contrastRatio(foreground: string, background: string): number | undefined {
  const fg = parseColor(foreground);
  const bg = parseColor(background);
  if (!fg || !bg) return undefined;
  const opaqueBg: Rgba = [bg[0], bg[1], bg[2], 1];
  const [hi, lo] = [luminance(over(fg, opaqueBg)), luminance(opaqueBg)].sort((x, y) => y - x) as [
    number,
    number,
  ];
  return (hi + 0.05) / (lo + 0.05);
}

export interface ContrastFailure {
  theme: 'light' | 'dark';
  foreground: string;
  background: string;
  /** The measured ratio, rounded to two places; null when a colour could not be read. */
  ratio: number | null;
  minimum: number;
  message: string;
}

export interface ContrastReport {
  ok: boolean;
  /** How many pairs were checked across both themes. */
  checked: number;
  failures: ContrastFailure[];
}

/**
 * Runs the AA checks over a kit's colours, merged over the neutral default (so a kit that sets only a
 * few roles is checked against the rest). A canvas shows the failures as a warning and still lets the
 * person use the kit.
 */
export function contrastReport(tokens: PartialThemeTokens): ContrastReport {
  const resolved = resolveTokens(tokens);
  const failures: ContrastFailure[] = [];
  let checked = 0;
  for (const theme of ['light', 'dark'] as const) {
    const colors = new Map(flattenTokens(resolved[theme]));
    for (const { foreground, background, minimum } of CONTRAST_PAIRS) {
      checked++;
      const fg = colors.get(`--color-${foreground}`);
      const bg = colors.get(`--color-${background}`);
      const ratio = fg !== undefined && bg !== undefined ? contrastRatio(fg, bg) : undefined;
      if (ratio === undefined) {
        failures.push({
          theme,
          foreground,
          background,
          ratio: null,
          minimum,
          message: `In the ${theme} theme, ${foreground} or ${background} could not be read as a colour.`,
        });
      } else if (ratio < minimum) {
        const shown = Math.floor(ratio * 100) / 100;
        failures.push({
          theme,
          foreground,
          background,
          ratio: shown,
          minimum,
          message: `In the ${theme} theme, ${foreground} on ${background} reaches ${shown}:1; it needs ${minimum}:1.`,
        });
      }
    }
  }
  return { ok: failures.length === 0, checked, failures };
}
