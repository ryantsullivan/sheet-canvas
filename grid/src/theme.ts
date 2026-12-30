import type { CellStyle, CellView, StyleRole } from './model';
import { lighter } from './marks';

/** The grid's own font for digits, which have one width, then the design system's sans. */
export const FONT = "'Sheet Figures', 'Inter Variable', system-ui, sans-serif";
export const FONT_SIZE = 13;
/** The room above and below a cell's text. */
export const PAD_Y = 3;
/** The size in points that is drawn at `FONT_SIZE`, unless the kit says otherwise. */
export const POINTS = 10;

/** How cells look: the parts of a brand kit's sheet styles that the grid draws. */
export interface SheetLook {
  roles: Partial<Record<StyleRole, CellStyle>>;
  /** On top of `check` when the check does not hold. */
  failedCheck?: CellStyle;
  /** The font of cells, and the size in points of a cell that names none. */
  font?: { family: string; size: number };
  /** The kit's colours by token name. Without them, the page's own tokens are used. */
  colors?: { light: Readonly<Record<string, string>>; dark: Readonly<Record<string, string>> };
}

/** The neutral kit's styles, for a sheet shown before its kit is known. */
export const NEUTRAL_LOOK: SheetLook = {
  roles: {
    input: { color: 'accent', fill: 'accent-soft' },
    calc: { color: 'text' },
    output: { bold: true, color: 'text', fill: 'surface-sunken' },
    link: { color: 'success' },
    check: { italic: true, color: 'text-muted' },
    label: { color: 'text' },
    header: {
      bold: true,
      color: 'text',
      vertical: 'bottom',
      wrap: true,
      border: { bottom: { line: 'medium', color: 'text-muted' } },
    },
    total: {
      bold: true,
      color: 'text',
      border: { top: { line: 'thin', color: 'text-muted' } },
    },
  },
  failedCheck: { bold: true, color: 'danger' },
};

const PLAIN: CellStyle = {};

/** How a cell that leads somewhere looks, as `look` in `crates/sheet-model/src/link.rs` says too. */
export const LINK: CellStyle = { underline: true, color: 'accent' };

/** One style on top of another; borders go side by side. */
export function over(under: CellStyle | undefined, top: CellStyle | undefined): CellStyle {
  if (!under || !top) return top ?? under ?? PLAIN;
  const style = { ...under, ...top };
  if (under.border && top.border) style.border = { ...under.border, ...top.border };
  return style;
}

/** How the parts of a table look: its headers and totals as such cells do everywhere. */
const tableStyle = (part: NonNullable<CellView['table']>, look: SheetLook): CellStyle =>
  (part === 'band' ? BAND : part === 'row' ? PLAIN : look.roles[part]) ?? PLAIN;
const BAND: CellStyle = { fill: 'surface-sunken' };

/** A cell's look: its table's, its role's, then its own formatting on top. */
export function styleOf(view: CellView, look: SheetLook): CellStyle {
  let style = view.role && look.roles[view.role];
  // Nearly all that a list holds is typed, so the shading of its rows shows in place of the inputs' own.
  if (view.role === 'input' && style?.fill && (view.table === 'band' || view.table === 'row')) {
    const { fill: _, ...rest } = style;
    style = rest;
  }
  if (view.table) style = over(tableStyle(view.table, look), style);
  // A check holds when it is TRUE, and nothing else will do.
  if (view.role === 'check' && view.kind !== 'empty' && view.text !== 'TRUE')
    style = over(style, look.failedCheck);
  if (view.link) style = over(style, LINK);
  return over(style, view.style);
}

/** How a cell looks now, with what the sheet's rules do to it. */
export const shownStyle = (view: CellView, look: SheetLook): CellStyle =>
  view.mark?.style ? over(styleOf(view, look), view.mark.style) : styleOf(view, look);

/** A colour of a cell's style for the page's own elements: the kit's of this name, or the page's. */
export function shade(token: string, { colors }: SheetLook): string {
  if (token.startsWith('#')) return token;
  const [light, dark] = [colors?.light[token], colors?.dark[token]];
  return light && dark ? `light-dark(${light}, ${dark})` : `var(--color-${token})`;
}

/** Families that CSS itself names; in quotes they would be looked up as fonts. */
const GENERIC = /^(?:system-ui|serif|sans-serif|monospace|ui-[a-z-]+)$/;

export const familyOf = ({ font }: SheetLook): string =>
  !font || font.family === 'Inter'
    ? FONT
    : GENERIC.test(font.family)
      ? `${font.family}, ${FONT}`
      : `'${font.family.replaceAll("'", '')}', ${FONT}`;

/** A style's text size in CSS pixels. */
export const pixelsOf = (style: CellStyle, { font }: SheetLook): number =>
  style.size ? Math.round((style.size / (font?.size ?? POINTS)) * FONT_SIZE * 2) / 2 : FONT_SIZE;

export const lineOf = (pixels: number): number => Math.round(pixels * 1.4);

export const fontOf = (style: CellStyle, look: SheetLook): string =>
  `${style.italic ? 'italic ' : ''}${style.bold ? 600 : 400} ${pixelsOf(style, look)}px ${familyOf(look)}`;

/** Colours for references, in turn. All read well as text, and none is close to Claude's clay. */
export const REF_COLORS = [
  'var(--color-syntax-function)',
  'var(--color-syntax-keyword)',
  'var(--color-syntax-string)',
  'var(--color-syntax-attr)',
  'var(--color-syntax-meta)',
  'var(--color-syntax-type)',
];

export const refColor = (index: number): string => REF_COLORS[index % REF_COLORS.length]!;

/** What the page's tokens are where the person chose the colours of the whole system. */
const SYSTEM: Record<string, string> = {
  surface: 'Canvas',
  canvas: 'Canvas',
  'surface-sunken': 'Canvas',
  'surface-active': 'Canvas',
  'surface-raised': 'Canvas',
  'accent-soft': 'Canvas',
  border: 'GrayText',
  accent: 'Highlight',
  'on-accent': 'HighlightText',
  focus: 'Highlight',
  claude: 'Highlight',
};

/** Turns tokens into the colours they stand for now, since a canvas cannot. */
export class Palette {
  private readonly styles: CSSStyleDeclaration;
  private readonly known = new Map<string, string>();
  private readonly cells = new Map<string, string>();
  private look: SheetLook = NEUTRAL_LOOK;

  constructor(private readonly element: Element) {
    this.styles = getComputedStyle(element);
  }

  /** Whether the system's own few colours are to be used, such as in the contrast themes of Windows. */
  readonly forced = () => (this.isForced ??= matchMedia('(forced-colors: active)').matches);
  private isForced: boolean | undefined;

  private system(token: string): string {
    const probe = document.createElement('span');
    probe.style.cssText = `display: none; forced-color-adjust: none; color: ${SYSTEM[token] ?? 'CanvasText'}`;
    this.element.append(probe);
    const { color } = getComputedStyle(probe);
    probe.remove();
    return color;
  }

  /** A colour of the page, as `var(--token)` or any colour CSS knows. */
  color(value: string): string {
    let color = this.known.get(value);
    if (color === undefined) {
      const token = /^var\((--[\w-]+)\)$/.exec(value)?.[1];
      color = this.forced()
        ? this.system(token?.replace('--color-', '') ?? '')
        : token
          ? this.styles.getPropertyValue(token).trim() || 'currentcolor'
          : value;
      this.known.set(value, color);
    }
    return color;
  }

  /** A colour in a cell's style: `#rrggbb`, or a token's name, which the kit may have its own value for. */
  cell(name: string): string {
    if (this.forced()) return this.color(`var(--color-${name.startsWith('#') ? 'text' : name})`);
    if (name.startsWith('#')) return name;
    let color = this.cells.get(name);
    if (color === undefined) {
      const theme = this.dark ? 'dark' : 'light';
      color =
        this.look.colors?.[theme][name] ??
        (this.styles.getPropertyValue(`--color-${name}`).trim() || this.color('var(--color-text)'));
      this.cells.set(name, color);
    }
    return color;
  }

  get dark(): boolean {
    return this.styles.colorScheme.includes('dark');
  }

  /** The colour of words on a surface, both as a cell's style has them. One of its own may be too dark. */
  ink(color: string, on: string): string {
    const own = this.cell(color);
    if (!color.startsWith('#') || on.startsWith('#') || !this.dark || this.forced()) return own;
    const key = `${color} ${on}`;
    let ink = this.cells.get(key);
    if (ink === undefined)
      this.cells.set(key, (ink = lighter(own, this.cell(on), this.cell('text'))));
    return ink;
  }

  dress(look: SheetLook): void {
    if (look === this.look) return;
    this.look = look;
    this.cells.clear();
  }

  /** Forgets every colour, after the theme changed. */
  reset(): void {
    this.isForced = undefined;
    this.known.clear();
    this.cells.clear();
  }
}
