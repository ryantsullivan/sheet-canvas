// Turns the DTCG token files in ../tokens into CSS custom properties. Shared by the build script and
// the unit test that keeps src/styles/tokens.css in step with the JSON. The naming rules live in
// src/kit/naming.ts (loaded through Node's type stripping), so brand kits produce the same variables.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { THEME_SELECTORS, cssBlock, flattenTokens } from '../src/kit/naming.ts';

const dir = fileURLToPath(new URL('../tokens/', import.meta.url));
const read = (name) => JSON.parse(readFileSync(dir + name, 'utf8'));

/** Flattens a DTCG group into [name, value] pairs: `color.text` → `--color-text`. */
export const flatten = flattenTokens;

export function tokens() {
  return {
    light: read('color.light.json'),
    dark: read('color.dark.json'),
    base: read('base.json'),
  };
}

export function buildTokensCss() {
  const { light, dark, base } = tokens();
  const lightPairs = flatten(light);
  const darkPairs = flatten(dark);
  return [
    '/* Generated from the DTCG files in tokens/ by `pnpm tokens`. Do not edit. */\n',
    cssBlock(THEME_SELECTORS.light, [...flatten(base), ...lightPairs, ['color-scheme', 'light']]),
    cssBlock(THEME_SELECTORS.dark, [...darkPairs, ['color-scheme', 'dark']]),
    `@media ${THEME_SELECTORS.systemDarkMedia} {\n` +
      cssBlock(THEME_SELECTORS.systemDark, [...darkPairs, ['color-scheme', 'dark']], '  ') +
      '}\n',
  ].join('\n');
}
