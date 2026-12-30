import baseJson from '../../tokens/base.json' with { type: 'json' };
import darkJson from '../../tokens/color.dark.json' with { type: 'json' };
import lightJson from '../../tokens/color.light.json' with { type: 'json' };
import { cssBlock, flattenTokens, type CssPair } from './naming';

/** A DTCG group: nested groups, `$`-metadata, and tokens (objects with a `$value`). */
export type TokenGroup = Record<string, unknown>;

/** The three token files a theme is built from. */
export interface ThemeTokens {
  light: TokenGroup;
  dark: TokenGroup;
  base: TokenGroup;
}

/** Token files as a kit supplies them: any of the three, each merged over the neutral default. */
export type PartialThemeTokens = Partial<ThemeTokens>;

/** The neutral default: the tokens every canvas ships with. */
export const neutralTokens: Readonly<ThemeTokens> = Object.freeze({
  light: lightJson as TokenGroup,
  dark: darkJson as TokenGroup,
  base: baseJson as TokenGroup,
});

const isObject = (v: unknown): v is Record<string, unknown> =>
  v !== null && typeof v === 'object' && !Array.isArray(v);
const isToken = (v: unknown): v is Record<string, unknown> => isObject(v) && '$value' in v;

function clone<T>(value: T): T {
  if (Array.isArray(value)) return value.map(clone) as T;
  if (isObject(value)) {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, clone(v)])) as T;
  }
  return value;
}

/**
 * Deep-merges `override` over `base` by token path. A token (an object with `$value`) in the override
 * replaces the base token at the same path whole; groups merge key by key; everything else in the
 * override wins. Neither argument is changed.
 */
export function mergeTokens(base: TokenGroup, override: TokenGroup | undefined): TokenGroup {
  const out = clone(base);
  if (!override) return out;
  for (const [key, node] of Object.entries(override)) {
    const current = out[key];
    if (isObject(node) && !isToken(node) && isObject(current) && !isToken(current)) {
      out[key] = mergeTokens(current, node);
    } else {
      out[key] = clone(node);
    }
  }
  return out;
}

/** A kit's token files merged over the neutral default, theme by theme. */
export function resolveTokens(tokens: PartialThemeTokens = {}): ThemeTokens {
  return {
    light: mergeTokens(neutralTokens.light, tokens.light),
    dark: mergeTokens(neutralTokens.dark, tokens.dark),
    base: mergeTokens(neutralTokens.base, tokens.base),
  };
}

// A value that could leave its declaration, load something from the network or open a comment.
const UNSAFE_VALUE = /[{};<>\\\n\r]|\/\*|\*\/|(?:url|image-set|src)\s*\(|@import|expression\s*\(/i;

/** True when every quote and bracket in a value is closed, so that it cannot swallow what follows. */
function isClosed(value: string): boolean {
  const open: string[] = [];
  for (const c of value) {
    const last = open.at(-1);
    if (last === '"' || last === "'") {
      if (c === last) open.pop();
    } else if (c === '"' || c === "'") open.push(c);
    else if (c === '(') open.push(')');
    else if (c === '[') open.push(']');
    else if (c === ')' || c === ']') {
      if (last !== c) return false;
      open.pop();
    }
  }
  return open.length === 0;
}

/** True when a flattened value can go into a stylesheet as it is. */
export function isSafeCssValue(value: string): boolean {
  return !UNSAFE_VALUE.test(value) && isClosed(value);
}

/** True when a token's name can be part of a CSS variable's. */
const isSafeName = (name: string): boolean => /^[\w-]+$/.test(name);

/** The CSS variables a group defines, leaving out any that is not safe to write into CSS. */
export function tokenPairs(tokens: TokenGroup): CssPair[] {
  return flattenTokens(tokens).filter(([name, v]) => isSafeName(name) && isSafeCssValue(v));
}

/** The tokens as one rule of CSS variables: `selector { --color-accent: …; }`. */
export function tokensToCss(tokens: TokenGroup, selector: string): string {
  return cssBlock(selector, tokenPairs(tokens));
}

/**
 * Checks a parsed token file before it is used: it must be a JSON object of groups and tokens, and
 * every value must be plain CSS (no braces, semicolons, comments, `url()`, `image-set()`, `src()` or `@import`).
 */
export function validateTokens(
  json: unknown,
  file = 'The token file',
): { ok: true } | { ok: false; errors: string[] } {
  if (!isObject(json)) return { ok: false, errors: [`${file} must be a JSON object.`] };
  const errors: string[] = [];
  const walk = (group: Record<string, unknown>, path: string[]) => {
    for (const [key, node] of Object.entries(group)) {
      if (key.startsWith('$')) continue;
      const here = [...path, key];
      if (!isSafeName(key)) {
        errors.push(
          `${file}: ${JSON.stringify(here.join('.'))} cannot be the name of a CSS variable. Use letters, digits, hyphens and underscores.`,
        );
      } else if (isToken(node)) {
        const v = node.$value;
        const ok =
          typeof v === 'string' ||
          typeof v === 'number' ||
          (Array.isArray(v) && v.every((x) => typeof x === 'string' || typeof x === 'number'));
        if (!ok) {
          errors.push(`${file}: ${here.join('.')} needs a text, number or list value.`);
        } else if (!isSafeCssValue(flattenTokens({ [key]: node })[0]![1])) {
          errors.push(
            `${file}: ${here.join('.')} has a value that cannot be used in CSS. Leave out braces, semicolons, comments, url(), image-set(), src() and @import, and close every quote and bracket.`,
          );
        }
      } else if (isObject(node)) {
        walk(node, here);
      } else {
        errors.push(`${file}: ${here.join('.')} should be a group or a token with a $value.`);
      }
    }
  };
  walk(json, []);
  return errors.length ? { ok: false, errors } : { ok: true };
}
