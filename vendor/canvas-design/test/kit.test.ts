import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { buildTokensCss } from '../scripts/tokens.mjs';
import {
  CONTRAST_PAIRS,
  checkKitPath,
  contrastRatio,
  contrastReport,
  kitCss,
  mergeTokens,
  neutralTokens,
  parseColor,
  resolveTokens,
  summarizeKit,
  tokensToCss,
  validateKit,
  validateTokens,
  type Kit,
  type TokenGroup,
} from '../src/kit';

const fixture = (path: string) =>
  JSON.parse(readFileSync(new URL(`./fixtures/kit/kit/${path}`, import.meta.url), 'utf8'));

const kitJson = fixture('kit.json');
const fixtureTokens = {
  light: fixture('tokens/light.json') as TokenGroup,
  dark: fixture('tokens/dark.json') as TokenGroup,
  base: fixture('tokens/base.json') as TokenGroup,
};

function validKit(): Kit {
  const result = validateKit(kitJson);
  if (!result.ok) throw new Error(result.errors.join('\n'));
  return result.kit;
}

const errorsFor = (patch: Record<string, unknown>): string[] => {
  const result = validateKit({ ...kitJson, ...patch });
  return result.ok ? [] : result.errors;
};

const warningsFor = (patch: Record<string, unknown>): string[] => {
  const result = validateKit({ ...kitJson, ...patch });
  if (!result.ok) throw new Error(result.errors.join('\n'));
  return result.warnings ?? [];
};

describe('validateKit', () => {
  it('reads the fixture kit and normalises its paths', () => {
    const kit = validKit();
    expect(kit).toMatchObject({
      canvasKit: 1,
      id: 'fixture-kit',
      label: 'Fixture kit',
      version: '1.2.0',
      tokens: { light: 'tokens/light.json', dark: 'tokens/dark.json', base: 'tokens/base.json' },
      logo: 'logo.svg',
      icons: 'icons',
      canvases: { doc: 'canvases/doc' },
    });
    expect(kit.fonts).toHaveLength(3);
    expect(kit.fonts[0]).toEqual({
      family: 'Fixture Sans',
      file: 'fonts/fixture-sans.woff2',
      weight: '100 900',
      style: 'normal',
    });
  });

  it('accepts the smallest kit: format, id, label, version and empty tokens', () => {
    const result = validateKit({ canvasKit: 1, id: 'a', label: 'A', version: '0.1.0', tokens: {} });
    expect(result).toEqual({
      ok: true,
      kit: {
        canvasKit: 1,
        id: 'a',
        label: 'A',
        version: '0.1.0',
        tokens: {},
        fonts: [],
        canvases: {},
      },
    });
  });

  const components = {
    import: '@kit',
    catalog: './components/catalog.json',
    module: 'dist/kit.js',
    styles: 'dist/kit.css',
  };

  it('reads what a kit with components adds', () => {
    const result = validateKit({
      ...kitJson,
      description: ' Calm and exact. ',
      components,
      importMap: { '@acme/charts': 'lib/charts.js' },
      rules: 'rules.json',
      guide: 'guide.md',
    });
    expect(result.ok && result.kit).toMatchObject({
      description: 'Calm and exact.',
      components: { ...components, catalog: 'components/catalog.json' },
      importMap: { '@acme/charts': 'lib/charts.js' },
      rules: 'rules.json',
      guide: 'guide.md',
    });
  });

  it('leaves out a broken extra part, says why, and keeps the rest of the kit', () => {
    expect(warningsFor({ description: 'a'.repeat(301) })[0]).toMatch(/up to 300 characters/);
    expect(warningsFor({ components: 'kit.js' })[0]).toMatch(/^components must be an object/);
    expect(
      warningsFor({ components: { import: 'https://kit.example', module: 'kit.ts' } }),
    ).toEqual([
      'components.import must be the name a design imports from, such as "@kit".',
      'components.catalog must be a path relative to kit.json.',
      'components.module should be a .js file.',
      'components.styles must be a path relative to kit.json.',
    ]);
    expect(warningsFor({ importMap: [] })[0]).toMatch(/^importMap must be an object/);
    expect(warningsFor({ importMap: { '../x': 'x.js', charts: '../charts.js' } })).toEqual([
      'importMap.../x is not a module name. Use lowercase names such as charts or @acme/charts.',
      'importMap.charts points outside the kit folder. Keep every file inside it.',
    ]);
    expect(warningsFor({ rules: 'rules.md', guide: '/guide.md' })).toHaveLength(2);
    expect(
      warningsFor({ components, importMap: { 'react-dom/client': 'r.js', '@kit': 'k.js' } }),
    ).toEqual([
      'importMap.react-dom/client is supplied by the page. Leave it out.',
      "importMap.@kit is already the name of the kit's components.",
    ]);
    // The name stays taken when something else in components is wrong.
    expect(
      warningsFor({ components: { ...components, catalog: 4 }, importMap: { '@kit': 'k.js' } }),
    ).toHaveLength(2);
    expect(warningsFor({ components: { ...components, import: 'react' } })).toHaveLength(1);
    const result = validateKit({ ...kitJson, components: [], rules: 4 });
    expect(result.ok && result.kit).toEqual(validKit());
  });

  it('rejects anything that is not an object', () => {
    for (const value of [null, 'kit', 3, []]) {
      expect(validateKit(value)).toEqual({
        ok: false,
        errors: ['kit.json must be a JSON object.'],
      });
    }
  });

  it('rejects a missing or unknown format version', () => {
    expect(errorsFor({ canvasKit: undefined })).toEqual(['canvasKit is missing. Set it to 1.']);
    expect(errorsFor({ canvasKit: 2 })[0]).toMatch(
      /^canvasKit 2 is not a format this canvas reads/,
    );
    expect(errorsFor({ canvasKit: '1' })).toHaveLength(1);
  });

  it('rejects ids that are not lowercase letters, digits and hyphens', () => {
    for (const id of [
      'Acme',
      'acme_brand',
      '-acme',
      'acme-',
      'acme brand',
      '',
      'a'.repeat(65),
      7,
    ]) {
      expect(errorsFor({ id }), String(id)).toHaveLength(1);
    }
    for (const id of ['acme', 'acme-brand-2', '9', 'a'.repeat(64)]) {
      expect(errorsFor({ id }), id).toEqual([]);
    }
  });

  it('needs a label and a version number', () => {
    expect(errorsFor({ label: ' ' })).toHaveLength(1);
    expect(errorsFor({ label: 'x'.repeat(81) })).toHaveLength(1);
    expect(errorsFor({ version: '1.2' })).toHaveLength(1);
    expect(errorsFor({ version: 'v1.2.0' })).toHaveLength(1);
    expect(errorsFor({ version: '1.2.0-beta.1+build.5' })).toEqual([]);
  });

  it('needs a tokens object with only light, dark and base', () => {
    expect(errorsFor({ tokens: undefined })).toHaveLength(1);
    expect(errorsFor({ tokens: { accent: 'a.json' } })[0]).toMatch(/tokens\.accent/);
    expect(errorsFor({ tokens: { light: 'light.css' } })).toEqual([
      'tokens.light should be a .json file.',
    ]);
  });

  it('rejects absolute, outside, hidden and non-relative paths', () => {
    const bad = [
      '/etc/tokens.json',
      'C:/tokens.json',
      'https://example.com/tokens.json',
      'file:tokens.json',
      '../tokens.json',
      'tokens/../../tokens.json',
      'tokens\\light.json',
      '.hidden/light.json',
      'tokens/.light.json',
      'tokens//light.json',
      '',
    ];
    for (const path of bad) {
      expect(errorsFor({ tokens: { light: path } }), path).toHaveLength(1);
    }
  });

  it('explains each path problem in a plain sentence', () => {
    expect(checkKitPath('/x.json', 'logo')).toEqual({
      error:
        'logo is an absolute path or a URL. Give a path relative to kit.json, such as "fonts/sans.woff2".',
    });
    expect(checkKitPath('../x', 'icons')).toEqual({
      error: 'icons points outside the kit folder. Keep every file inside it.',
    });
    expect(checkKitPath('.git', 'icons')).toEqual({
      error: 'icons points at a hidden file or folder. Use a name that does not start with a dot.',
    });
    expect(checkKitPath('./icons/', 'icons')).toEqual({ path: 'icons' });
  });

  it('checks every font face', () => {
    const font = { family: 'Brand Sans', file: 'fonts/a.woff2', weight: 400, style: 'normal' };
    expect(errorsFor({ fonts: [font] })).toEqual([]);
    expect(errorsFor({ fonts: [{ ...font, weight: '300 700' }] })).toEqual([]);
    expect(errorsFor({ fonts: {} })).toEqual(['fonts must be a list of font faces.']);
    expect(errorsFor({ fonts: ['a'] })).toHaveLength(1);
    expect(errorsFor({ fonts: [{ ...font, family: "Brand'; } body {" }] })).toHaveLength(1);
    expect(errorsFor({ fonts: [{ ...font, file: 'fonts/a.ttf' }] })).toEqual([
      'fonts[0].file should be a .woff2 file.',
    ]);
    for (const weight of [0, 1001, 450.5, '900 100', '400', 'bold', undefined]) {
      expect(errorsFor({ fonts: [{ ...font, weight }] }), String(weight)).toHaveLength(1);
    }
    expect(errorsFor({ fonts: [{ ...font, style: 'oblique' }] })).toEqual([
      'fonts[0].style must be "normal" or "italic".',
    ]);
  });

  it('checks the logo, icons and per-canvas folders', () => {
    expect(errorsFor({ logo: 'logo.png' })).toEqual(['logo should be a .svg file.']);
    expect(errorsFor({ icons: '../icons' })).toHaveLength(1);
    expect(errorsFor({ canvases: [] })).toHaveLength(1);
    expect(errorsFor({ canvases: { Deck: 'deck' } })).toHaveLength(1);
    expect(errorsFor({ canvases: { deck: '/deck' } })).toHaveLength(1);
    expect(errorsFor({ canvases: { deck: 'deck', motion: 'motion' } })).toEqual([]);
  });

  it('collects every error at once and never uses exclamation marks', () => {
    const result = validateKit({ canvasKit: 3, id: 'X', label: '', version: '1', tokens: 'no' });
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.errors).toHaveLength(5);
    for (const error of result.errors) {
      expect(error).toMatch(/\.$/);
      expect(error).not.toContain('!');
    }
  });

  it('summarises a kit for a picker', () => {
    expect(summarizeKit(validKit())).toEqual({
      id: 'fixture-kit',
      label: 'Fixture kit',
      version: '1.2.0',
      fonts: ['Fixture Sans', 'Fixture Serif'],
      hasLogo: true,
      hasIcons: true,
      canvases: ['doc'],
    });
  });
});

describe('mergeTokens', () => {
  const base: TokenGroup = {
    $description: 'Base',
    color: {
      $type: 'color',
      accent: { $value: '#111111', $description: 'Accent' },
      text: { $value: '#222222' },
    },
    space: { 1: { $value: '4px' } },
  };

  it('replaces tokens by path and keeps the rest', () => {
    const merged = mergeTokens(base, { color: { accent: { $value: '#333333' } } });
    expect(merged).toEqual({
      $description: 'Base',
      color: { $type: 'color', accent: { $value: '#333333' }, text: { $value: '#222222' } },
      space: { 1: { $value: '4px' } },
    });
  });

  it('adds new tokens and groups', () => {
    const merged = mergeTokens(base, {
      color: { brand: { $value: '#444444' } },
      z: { top: { $value: 9 } },
    });
    expect(merged.color).toMatchObject({ brand: { $value: '#444444' } });
    expect(merged.z).toEqual({ top: { $value: 9 } });
  });

  it('changes neither argument', () => {
    const before = JSON.stringify(base);
    const override = { color: { accent: { $value: '#333333' } } };
    const merged = mergeTokens(base, override);
    (merged.color as Record<string, { $value: string }>).text!.$value = 'changed';
    expect(JSON.stringify(base)).toBe(before);
    expect(override).toEqual({ color: { accent: { $value: '#333333' } } });
  });

  it('returns a copy of the base when there is nothing to merge', () => {
    expect(mergeTokens(base, undefined)).toEqual(base);
    expect(mergeTokens(base, undefined)).not.toBe(base);
  });

  it('resolves a kit over the neutral default, theme by theme', () => {
    const resolved = resolveTokens(fixtureTokens);
    expect(resolved.light).toMatchObject({ color: { accent: { $value: '#0b5d4b' } } });
    expect(resolved.dark).toMatchObject({ color: { accent: { $value: '#6fd0b4' } } });
    expect(resolved.light).toMatchObject({
      color: { text: (neutralTokens.light.color as TokenGroup).text },
    });
    expect(resolveTokens()).toEqual(neutralTokens);
  });
});

describe('tokensToCss', () => {
  it('names variables by token path, the same as tokens.css', () => {
    const css = tokensToCss(neutralTokens.light, ':root');
    const generated = buildTokensCss();
    for (const line of css.split('\n').filter((l) => l.startsWith('  --'))) {
      expect(generated).toContain(line);
    }
    expect(css).toContain('  --color-accent: #2b5a87;');
  });

  it('writes font stacks and easing curves as tokens.css does', () => {
    const css = tokensToCss(neutralTokens.base, '.x');
    expect(css).toContain("  --font-sans: 'Inter Variable', system-ui, sans-serif;");
    expect(css).toContain('  --easing-standard: cubic-bezier(0.2, 0, 0, 1);');
  });

  it('leaves out values that could escape their declaration or load a file', () => {
    const css = tokensToCss(
      {
        color: {
          ok: { $value: '#ffffff' },
          brace: { $value: 'red; } body { display: none' },
          url: { $value: 'url(https://example.com/x.png)' },
          set: { $value: "image-set('https://example.com/x.png' 1x)" },
          src: { $value: "src ('https://example.com/x.png')" },
          comment: { $value: 'red /* x */' },
        },
      },
      '.k',
    );
    expect(css).toBe('.k {\n  --color-ok: #ffffff;\n}\n');
  });
});

describe('validateTokens', () => {
  it('accepts the fixture and neutral token files', () => {
    for (const group of [...Object.values(fixtureTokens), ...Object.values(neutralTokens)]) {
      expect(validateTokens(group)).toEqual({ ok: true });
    }
  });

  it('reports unusable values in plain sentences', () => {
    const result = validateTokens(
      { color: { a: { $value: { r: 1 } }, b: { $value: 'x; y' }, c: 'red', 'd e': { $value: 1 } } },
      'tokens/light.json',
    );
    expect(result).toEqual({
      ok: false,
      errors: [
        'tokens/light.json: color.a needs a text, number or list value.',
        'tokens/light.json: color.b has a value that cannot be used in CSS. Leave out braces, semicolons, comments, url(), image-set(), src() and @import, and close every quote and bracket.',
        'tokens/light.json: color.c should be a group or a token with a $value.',
        'tokens/light.json: "color.d e" cannot be the name of a CSS variable. Use letters, digits, hyphens and underscores.',
      ],
    });
    expect(validateTokens([])).toEqual({
      ok: false,
      errors: ['The token file must be a JSON object.'],
    });
  });
});

describe('tokensToCss', () => {
  it('leaves out names and values that would reach past their own line', () => {
    const tokens = {
      'x:0} b{c': { $value: '1' },
      open: { $value: '0 1px rgb(0 0 0 / 20%' },
      quote: { $value: ["O'Brien Sans", 'serif'] },
      crossed: { $value: '(])' },
      fine: { $value: `rgb(0 0 0) "a)" 'b"'` },
    };
    expect(tokensToCss(tokens, 'a')).toBe(`a {\n  --fine: rgb(0 0 0) "a)" 'b"';\n}\n`);
  });
});

describe('kitCss', () => {
  const css = kitCss({
    kit: validKit(),
    tokens: fixtureTokens,
    fileUrl: (path) => `/kits/fixture-kit/${path}`,
  });

  it('declares each font face with font-display: swap', () => {
    expect(css).toContain(
      [
        '@font-face {',
        '  font-family: "Fixture Sans";',
        `  src: url("/kits/fixture-kit/fonts/fixture-sans.woff2") format('woff2');`,
        '  font-weight: 100 900;',
        '  font-style: normal;',
        '  font-display: swap;',
        '}',
      ].join('\n'),
    );
    expect(css.match(/@font-face/g)).toHaveLength(3);
    expect(css).toContain('  font-style: italic;');
    expect(css).toContain('  font-weight: 400;');
  });

  it('scopes light, dark and system-dark blocks to the kit, matching the theme selectors', () => {
    expect(css).toContain(':root[data-kit="fixture-kit"],\n:root [data-kit="fixture-kit"] {\n');
    expect(css).toContain(
      ':root[data-theme="dark"][data-kit="fixture-kit"],\n:root[data-theme="dark"] [data-kit="fixture-kit"] {\n',
    );
    expect(css).toContain(
      '@media (prefers-color-scheme: dark) {\n  :root:not([data-theme="light"])[data-kit="fixture-kit"],\n  :root:not([data-theme="light"]) [data-kit="fixture-kit"] {\n',
    );
  });

  it('writes the merged tokens: kit values where set, neutral values elsewhere', () => {
    const [light, dark] = css.split(':root[data-theme="dark"][data-kit');
    expect(light).toContain('  --color-accent: #0b5d4b;');
    expect(light).toContain('  --color-text: #1f1e1c;');
    expect(light).toContain("  --font-sans: 'Fixture Sans', system-ui, sans-serif;");
    expect(light).toContain('  --radius-md: 8px;');
    expect(light).toContain('  --space-4: 1rem;');
    expect(light).toContain('  color-scheme: light;');
    expect(dark).toContain('  --color-accent: #6fd0b4;');
    expect(dark).toContain('  color-scheme: dark;');
    expect(dark).not.toContain('--color-accent: #0b5d4b');
  });

  it('defines every variable tokens.css defines, so a kit never leaves a gap', () => {
    const names = (text: string) => new Set(text.match(/--[a-z0-9-]+(?=:)/g));
    for (const name of names(buildTokensCss())) expect(css).toContain(`${name}:`);
  });

  it('quotes the file URL safely', () => {
    const out = kitCss({
      kit: { ...validKit(), fonts: [validKit().fonts[0]!] },
      tokens: {},
      fileUrl: () => 'a"b\\c',
    });
    expect(out).toContain('src: url("a\\"b\\\\c") format(\'woff2\');');
  });

  it('works with no token files at all', () => {
    const out = kitCss({ kit: { ...validKit(), fonts: [] }, tokens: {}, fileUrl: (p) => p });
    expect(out).not.toContain('@font-face');
    expect(out).toContain('  --color-accent: #2b5a87;');
  });
});

describe('contrastReport', () => {
  it('passes the neutral default in both themes', () => {
    const report = contrastReport(neutralTokens);
    expect(report.failures).toEqual([]);
    expect(report).toMatchObject({ ok: true, checked: CONTRAST_PAIRS.length * 2 });
  });

  it('passes the fixture kit', () => {
    expect(contrastReport(fixtureTokens).failures).toEqual([]);
  });

  it('flags the pairs a kit breaks, with the measured ratio', () => {
    const report = contrastReport({
      light: { color: { accent: { $value: '#9ab' }, 'text-faint': { $value: '#b0b0b0' } } },
    });
    expect(report.ok).toBe(false);
    const pairs = report.failures.map((f) => `${f.theme} ${f.foreground}/${f.background}`);
    expect(pairs).toEqual([
      'light text-faint/surface',
      'light text-faint/surface-raised',
      'light accent/surface',
      'light accent-text/accent',
    ]);
    const first = report.failures[0]!;
    expect(first.ratio).toBeCloseTo(2.15, 1);
    expect(first.minimum).toBe(4.5);
    expect(first.message).toMatch(
      /^In the light theme, text-faint on surface reaches 2\.\d+:1; it needs 4\.5:1\.$/,
    );
  });

  it('flags a colour it cannot read', () => {
    const report = contrastReport({ dark: { color: { text: { $value: 'var(--x)' } } } });
    expect(report.failures[0]).toMatchObject({ theme: 'dark', foreground: 'text', ratio: null });
    expect(report.failures[0]!.message).toBe(
      'In the dark theme, text or surface could not be read as a colour.',
    );
  });
});

describe('colours', () => {
  it('reads hex and rgb() colours', () => {
    expect(parseColor('#fff')).toEqual([255, 255, 255, 1]);
    expect(parseColor('#000000')).toEqual([0, 0, 0, 1]);
    expect(parseColor('#00000080')![3]).toBeCloseTo(0.5, 2);
    expect(parseColor('rgb(10, 20, 30)')).toEqual([10, 20, 30, 1]);
    expect(parseColor('rgb(10 20 30 / 50%)')).toEqual([10, 20, 30, 0.5]);
    expect(parseColor('rgba(100%, 0%, 0%, 1)')).toEqual([255, 0, 0, 1]);
    expect(parseColor('red')).toBeUndefined();
    expect(parseColor('#ggg')).toBeUndefined();
  });

  it('measures contrast as WCAG does', () => {
    expect(contrastRatio('#000', '#fff')).toBeCloseTo(21, 5);
    expect(contrastRatio('#fff', '#fff')).toBeCloseTo(1, 5);
    expect(contrastRatio('#767676', '#ffffff')).toBeCloseTo(4.54, 2);
    // A translucent foreground is judged over its background.
    expect(contrastRatio('rgb(0 0 0 / 0)', '#ffffff')).toBeCloseTo(1, 5);
  });
});

// The engine writes the same stylesheet and report in Rust; engine/crates/canvas-engine/tests/kit_check.rs
// compares its own with these files. After a deliberate change, run `pnpm test -u`.
describe('what the engine must match', () => {
  it('is on disk: the stylesheet of the fixture kit', async () => {
    const css = kitCss({ kit: validKit(), tokens: fixtureTokens, fileUrl: (p) => `/kit/${p}` });
    await expect(css).toMatchFileSnapshot('./fixtures/kit/expected.css');
  });

  it('is on disk: the contrast pairs, and a report with something in it', async () => {
    const { accent } = fixtureTokens.dark.color as Record<string, unknown>;
    const light = { color: { accent, text: { $value: 'ink' } } };
    const { failures } = contrastReport({ light });
    const report = `${JSON.stringify({ pairs: CONTRAST_PAIRS, failures }, null, 2)}\n`;
    await expect(report).toMatchFileSnapshot('./fixtures/kit/expected-contrast.json');
  });
});
