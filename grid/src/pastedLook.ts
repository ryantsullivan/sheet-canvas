// How cells look that are pasted from another program: what of it a person gave them, and not what every
// cell of that page has, as its text color.
import type { StyleChange } from './model';
import { isMarked, sliced, textOf, type Run, type WordLook } from './words';

type Rgb = readonly [number, number, number];

/** A color as a browser writes it. Null for none, and for one that can be seen through. */
function rgb(color: string): Rgb | null {
  const hex = /^#([\da-f]{2})([\da-f]{2})([\da-f]{2})$/i.exec(color);
  if (hex) return [1, 2, 3].map((i) => parseInt(hex[i]!, 16)) as unknown as Rgb;
  const all = /^rgba?\(([^)]*)\)$/i
    .exec(color)?.[1]!
    .split(/[\s,/]+/)
    .map(Number);
  if (!all || all.length < 3 || (all[3] ?? 1) < 0.5) return NAMED[color.toLowerCase()] ?? null;
  return [all[0]!, all[1]!, all[2]!];
}
/** What spreadsheets write by name. */
const NAMED: Record<string, Rgb> = {
  red: [255, 0, 0],
  yellow: [255, 255, 0],
  lime: [0, 255, 0],
  green: [0, 128, 0],
  blue: [0, 0, 255],
  navy: [0, 0, 128],
  purple: [128, 0, 128],
  orange: [255, 165, 0],
  gray: [128, 128, 128],
  silver: [192, 192, 192],
  white: [255, 255, 255],
  black: [0, 0, 0],
  grey: [128, 128, 128],
  maroon: [128, 0, 0],
  olive: [128, 128, 0],
  teal: [0, 128, 128],
  aqua: [0, 255, 255],
  cyan: [0, 255, 255],
  fuchsia: [255, 0, 255],
  magenta: [255, 0, 255],
};
const hex = (color: Rgb) =>
  '#' + color.map((n) => Math.round(n).toString(16).padStart(2, '0')).join('');
const light = ([r, g, b]: Rgb) => (0.299 * r + 0.587 * g + 0.114 * b) / 255;
/** Black, white and the grays that pages write all their text in. */
const isGray = (color: Rgb) => Math.max(...color) - Math.min(...color) < 24;

/** The rules of the page that name one class or a kind of cell, as Excel writes them. */
function rulesOf(page: Document): [selector: string, style: CSSStyleDeclaration][] {
  const out: [string, CSSStyleDeclaration][] = [];
  for (const { textContent } of page.querySelectorAll('style')) {
    const sheet = new CSSStyleSheet();
    // Older programs hide it from older browsers.
    sheet.replaceSync((textContent ?? '').replace(/<!--|-->/g, ''));
    for (const rule of sheet.cssRules)
      if (rule instanceof CSSStyleRule && /^(t[dh]|\.[\w-]+)$/i.test(rule.selectorText))
        out.push([rule.selectorText, rule.style]);
  }
  return out;
}

export interface PastedLooks {
  /** How a cell of the page looks. A link has its own look here. */
  cell(td: HTMLTableCellElement, isLink: boolean): StyleChange | null;
  /** Its text piece by piece, when some words look different than the rest. */
  words(
    td: HTMLTableCellElement,
    leadsTo: (link: HTMLAnchorElement) => string | null,
  ): Run[] | null;
}

export function looksOf(page: Document): PastedLooks {
  const rules = rulesOf(page);
  const stylesOf = (el: Element) => [
    ...rules.filter(([selector]) => el.matches(selector)).map(([, style]) => style),
    ...(el instanceof HTMLElement ? [el.style] : []),
  ];
  const cell: PastedLooks['cell'] = (td, isLink) => {
    const words = td.textContent?.trim();
    // All that is around the whole of its text counts, from the outside in.
    const around: HTMLElement[] = [td];
    for (let at: Element | null = td; at; at = at.firstElementChild)
      if (at !== td && at instanceof HTMLElement) around.push(at);
    const out: StyleChange = {};
    let [ink, fill]: [Rgb | null, Rgb | null] = [null, null];
    for (const el of around) {
      if (el !== td && el.textContent?.trim() !== words) break;
      if (/^(B|STRONG|TH)$/.test(el.tagName)) out.bold = true;
      if (/^(I|EM)$/.test(el.tagName)) out.italic = true;
      if (/^(S|STRIKE|DEL)$/.test(el.tagName)) out.strike = true;
      if (el.tagName === 'U') out.underline = true;
      for (const style of stylesOf(el)) {
        const { fontWeight: weight, fontStyle, textDecorationLine: line, textAlign } = style;
        if (weight) out.bold = weight === 'bold' || Number(weight) >= 600;
        if (fontStyle) out.italic = fontStyle === 'italic';
        if (/underline/.test(line)) out.underline = true;
        if (/line-through/.test(line)) out.strike = true;
        if (textAlign === 'center' && el === td) out.align = 'center';
        // Numbers are on the right anyway, and pages say so of each of them.
        if (textAlign === 'right' && el === td && !/\d/.test(words ?? '')) out.align = 'right';
        if (style.color) ink = rgb(style.color);
        if (style.backgroundColor) fill = rgb(style.backgroundColor) ?? fill;
      }
      const old = el.getAttribute('bgcolor');
      if (old) fill = rgb(old) ?? fill;
      if (el.tagName === 'FONT') ink = rgb(el.getAttribute('color') ?? '') ?? ink;
    }
    if (fill && light(fill) < 0.98) out.fill = hex(fill);
    // Light text without the fill behind it could not be read.
    if (
      ink &&
      !isLink &&
      (isGray(ink) ? !!out.fill && light(fill!) < 0.5 : light(ink) < 0.8 || !!out.fill)
    )
      out.color = hex(ink);
    if (isLink) delete out.underline;
    const given = Object.entries(out).filter(([, value]) => value !== false);
    return given.length ? Object.fromEntries(given) : null;
  };
  const words: PastedLooks['words'] = (td, leadsTo) => {
    if (![...td.children].some((el) => el.tagName !== 'BR')) return null;
    // Line breaks in the page's source are only spaces, as in the text of the cell.
    const copy = td.cloneNode(true) as HTMLTableCellElement;
    copy.innerHTML = copy.innerHTML.replace(/\s+/g, ' ').replace(/<br[^>]*>/gi, '\n');
    const all = copy.textContent.trim();
    const pieces: Run[] = [];
    const walk = (node: Node, look: WordLook): void => {
      if (node instanceof Text) pieces.push({ ...look, text: node.data.replace(/\u00a0/g, ' ') });
      if (!(node instanceof Element)) return;
      // What is around all of the text is the look of the cell.
      const own = node.textContent.trim() === all ? look : dressed(node, look, leadsTo);
      node.childNodes.forEach((child) => walk(child, own));
    };
    copy.childNodes.forEach((child) => walk(child, {}));
    const runs = trimmed(pieces);
    return isMarked(runs) ? runs : null;
  };
  const dressed = (el: Element, look: WordLook, leadsTo: (link: HTMLAnchorElement) => string | null) => {
    const out = { ...look };
    const to = el instanceof HTMLAnchorElement ? leadsTo(el) : null;
    if (to) out.link = to;
    if (/^(B|STRONG)$/.test(el.tagName)) out.bold = true;
    if (/^(I|EM)$/.test(el.tagName)) out.italic = true;
    if (/^(S|STRIKE|DEL)$/.test(el.tagName)) out.strike = true;
    if (el.tagName === 'U') out.underline = true;
    let ink = el.tagName === 'FONT' ? rgb(el.getAttribute('color') ?? '') : null;
    for (const { fontWeight: weight, fontStyle, textDecorationLine: line, color } of stylesOf(el)) {
      if (weight === 'bold' || Number(weight) >= 600) out.bold = true;
      else if (weight) delete out.bold;
      if (fontStyle === 'italic') out.italic = true;
      else if (fontStyle) delete out.italic;
      if (/underline/.test(line)) out.underline = true;
      if (/line-through/.test(line)) out.strike = true;
      if (color) ink = rgb(color);
    }
    if (ink) {
      if (!isGray(ink) && light(ink) < 0.8) out.color = hex(ink);
      else delete out.color;
    }
    // A link has its own look here.
    if (out.link) {
      delete out.underline;
      delete out.color;
    }
    return out;
  }; // prettier-ignore
  return { cell, words };
}

/** Without the spaces around each line, as they are cut from the text of a cell. */
function trimmed(runs: readonly Run[]): Run[] {
  const out: Run[] = [];
  let at = 0;
  for (const line of textOf(runs).split('\n')) {
    if (at) out.push(...sliced(runs, at - 1, at));
    const from = at + line.length - line.trimStart().length;
    out.push(...sliced(runs, from, Math.max(from, at + line.trimEnd().length)));
    at += line.length + 1;
  }
  return out;
}
