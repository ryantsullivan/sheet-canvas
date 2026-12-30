// How a DTCG token path becomes a CSS custom property: `color.accent` → `--color-accent`. The token
// generator (scripts/tokens.mjs) and the brand kit module both use this file, so a kit's tokens produce
// exactly the variables the neutral tokens do. It imports nothing, so Node can load it directly.

export type CssPair = [name: string, value: string];

/** Flattens a DTCG group into [name, value] pairs, in file order. Keys starting with `$` are metadata. */
export function flattenTokens(group: Record<string, unknown>, prefix: string[] = []): CssPair[] {
  const out: CssPair[] = [];
  for (const [key, node] of Object.entries(group)) {
    if (key.startsWith('$')) continue;
    if (node && typeof node === 'object' && !Array.isArray(node)) {
      if ('$value' in node) {
        out.push([
          `--${[...prefix, key].join('-')}`,
          cssValue((node as { $value: unknown }).$value),
        ]);
      } else {
        out.push(...flattenTokens(node as Record<string, unknown>, [...prefix, key]));
      }
    }
  }
  return out;
}

/** A token's `$value` as CSS: font stacks are quoted where needed, number lists become cubic-bezier(). */
export function cssValue(value: unknown): string {
  if (Array.isArray(value)) {
    if (value.every((v) => typeof v === 'number')) return `cubic-bezier(${value.join(', ')})`;
    return value.map((v) => (/\s/.test(String(v)) ? `'${String(v)}'` : String(v))).join(', ');
  }
  return String(value);
}

/** One rule: `selector { --name: value; }`, indented by `indent`. */
export function cssBlock(selector: string, pairs: readonly CssPair[], indent = ''): string {
  const body = pairs.map(([k, v]) => `${indent}  ${k}: ${v};`).join('\n');
  return `${indent}${selector} {\n${body}\n${indent}}\n`;
}

/**
 * How tokens.css picks a theme: light on `:root`, dark when `data-theme="dark"` is set on the root, and
 * dark from the system setting unless `data-theme="light"` is set.
 */
export const THEME_SELECTORS = {
  light: ':root',
  dark: ':root[data-theme="dark"]',
  systemDarkMedia: '(prefers-color-scheme: dark)',
  systemDark: ':root:not([data-theme="light"])',
} as const;

/**
 * The same three selectors scoped to one kit. `data-kit` may sit on the root element or on any element
 * inside it (a preview, a thumbnail), so each selector matches both.
 */
export function kitSelectors(id: string): { light: string; dark: string; systemDark: string } {
  const kit = `[data-kit="${id}"]`;
  const both = (root: string) => `${root}${kit},\n${root} ${kit}`;
  return {
    light: both(THEME_SELECTORS.light),
    dark: both(THEME_SELECTORS.dark),
    systemDark: both(THEME_SELECTORS.systemDark),
  };
}
