# Brand kits

A brand kit restyles every canvas (doc, deck, sheet, design, motion) at once: its colours, its fonts,
its logo and icons, and optional add-ons for single canvases. A kit is a Claude Code plugin with a
`kit/` folder. It changes a canvas's token values only; layout, components and the principles in
[PRINCIPLES.md](PRINCIPLES.md) stay the same, so a branded canvas still looks and behaves like a
canvas. A kit may also bring components of its own. Those are for what people design in a canvas,
never for the canvas around it.

The format lives in `@canvas/design/kit`, a pure TypeScript module that the studio (Node) and the
canvas (browser) both use, so they read a kit the same way.

## Folder layout

```text
acme-brand/                     the plugin
├── .claude-plugin/
│   └── plugin.json             name, version (the version is the kit's pin)
└── kit/
    ├── kit.json                the kit, described below
    ├── tokens/
    │   ├── light.json          colour roles for the light theme (DTCG)
    │   ├── dark.json           colour roles for the dark theme (DTCG)
    │   └── base.json           fonts, sizes, radii and the rest (DTCG)
    ├── fonts/
    │   ├── brand-sans.woff2
    │   └── brand-sans-italic.woff2
    ├── logo.svg
    ├── icons/                  extra icons, one SVG each
    ├── components/
    │   └── catalog.json        every component with its props, for a kit that has components
    ├── dist/                   those components, built: one module and one stylesheet
    ├── rules.json              what a checker enforces
    ├── guide.md                how to design with the kit
    └── canvases/
        ├── doc/                add-ons for the doc canvas (templates, for example)
        └── deck/               add-ons for the deck canvas
```

Only `kit/kit.json` is required. `test/fixtures/kit/` is a complete small example.

## kit.json

```json
{
  "canvasKit": 1,
  "id": "acme-brand",
  "label": "Acme",
  "version": "1.2.0",
  "tokens": {
    "light": "tokens/light.json",
    "dark": "tokens/dark.json",
    "base": "tokens/base.json"
  },
  "fonts": [
    {
      "family": "Brand Sans",
      "file": "fonts/brand-sans.woff2",
      "weight": "100 900",
      "style": "normal"
    },
    {
      "family": "Brand Sans",
      "file": "fonts/brand-sans-italic.woff2",
      "weight": "100 900",
      "style": "italic"
    }
  ],
  "logo": "logo.svg",
  "icons": "icons",
  "canvases": { "doc": "canvases/doc", "deck": "canvases/deck" }
}
```

| Field         | Required | What it is                                                                                                                                                 |
| ------------- | -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `canvasKit`   | yes      | The format version. Always `1` for now; a canvas refuses a version it does not know.                                                                       |
| `id`          | yes      | Lowercase letters, digits and hyphens, starting and ending with a letter or digit, up to 64 characters. It becomes the `data-kit` attribute.               |
| `label`       | yes      | The name shown in the kit picker, up to 80 characters.                                                                                                     |
| `version`     | yes      | A version number (`1.2.0`). Keep it equal to the plugin's `version`.                                                                                       |
| `tokens`      | yes      | Paths to up to three DTCG files: `light`, `dark` and `base`. Each is merged over the neutral default (see below). `{}` keeps the neutral tokens.           |
| `fonts`       | no       | Font faces: `family`, `file` (a `.woff2`), `weight` (a number, or a range such as `"100 900"` for a variable font) and `style` (`"normal"` or `"italic"`). |
| `logo`        | no       | An SVG shown in the canvas chrome.                                                                                                                         |
| `icons`       | no       | A folder of SVG icons.                                                                                                                                     |
| `canvases`    | no       | Folders of add-ons for single canvases, keyed by canvas name (`doc`, `deck`, `sheet`, `design`, `motion`).                                                 |
| `description` | no       | One or two sentences on the look, up to 300 characters, for choosing between kits.                                                                         |
| `components`  | no       | React components to design with: `import`, `catalog`, `module` and `styles` (see [Components](#components)).                                               |
| `importMap`   | no       | More modules a design may import, as `.js` files by module name.                                                                                           |
| `rules`       | no       | A `.json` file with what a checker enforces, such as the spacing scale and the contrast pairs.                                                             |
| `guide`       | no       | A `.md` file on how to design with the kit, written for Claude and for people.                                                                             |

Every path is relative to `kit.json` and must stay inside the kit folder: no absolute paths or URLs, no
`..`, no backslashes and no hidden files or folders (names starting with a dot). Other fields are
ignored. `validateKit(json)` checks all of this and returns every problem at once as plain sentences.
A mistake in `description`, `components`, `importMap`, `rules` or `guide` leaves that part out and comes
back as a warning, so the kit's look still works in every canvas.

### Tokens

Token files use the same [DTCG](https://www.designtokens.org/) shape as `tokens/` in this repository.
A kit only lists what it changes; everything else keeps the neutral value. Merging works by token
path, so this light file changes the accent and nothing else:

```json
{
  "color": {
    "$type": "color",
    "accent": { "$value": "#0b5d4b" },
    "accent-hover": { "$value": "#084a3c" },
    "focus": { "$value": "#0b5d4b" }
  }
}
```

Variable names come from the path, exactly as in `tokens.css`: `color.accent` is `--color-accent`,
`font.sans` is `--font-sans`. To use the kit's fonts, point `font.sans`, `font.serif` or `font.mono` in
`base.json` at the families named in `fonts`. Colours should be hex or `rgb()` so the contrast check
can read them. Values that could break out of CSS (braces, semicolons, comments, `url()`, `image-set()`, `src()`, `@import`)
are left out of the stylesheet, as are values with an open quote or bracket and names with anything but letters, digits, hyphens and underscores; `validateTokens(json)` reports them.

Keep the colour roles' meaning: the AI's colour (`color.claude`) belongs to the AI, and the insert and
delete colours mark suggestions. A kit may adjust their shade to sit with its palette, but should not
reuse them for other things.

### Components

```json
{
  "components": {
    "import": "@kit",
    "catalog": "components/catalog.json",
    "module": "dist/kit.js",
    "styles": "dist/kit.css"
  },
  "rules": "rules.json",
  "guide": "guide.md"
}
```

- `import` is the name a design imports the components from.
- `catalog` lists every component with its props, for Claude and for a properties panel.
- `module` is one ES module that a page loads as it is. It imports `react`, `react-dom` and
  `react/jsx-runtime` by name and bundles the rest, so the page gives it one copy of React.
- `styles` is the stylesheet that goes with it: the kit's fonts and tokens, then the component styles.
- `package` is optional: the package that products install the same components from, such as `@acme/ui`.
  A canvas that hands a design off as code imports them from there. Nothing is loaded from it.

`importMap` may add modules, but not React, which the page supplies, or a second module under the name
in `import`.

A canvas that does not draw with components ignores all of this and still uses the tokens, fonts and
logo. The checks here cover the names and paths; what is inside the catalog and the rules is up to the
canvas that reads them.

### Contrast

`contrastReport(tokens)` runs the same WCAG 2.2 AA checks as the neutral tokens' unit test, after
merging the kit over the default, and returns the pairs that fall short. A canvas shows these as a
warning in the kit picker and still lets the person use the kit.

### Checking a kit

Every canvas engine can check a kit from a terminal or CI:

```sh
scripts/<name>-engine --check-kit path/to/acme-brand
```

It looks at each file the kit names: that it is there, that fonts are WOFF2,
that drawings hold no scripts or links, that every token is a value CSS can take, and that the catalog
lists its components once. Those are errors, and the command fails on them. Pairs of colours that are
hard to read, a theme without
colours, fonts without a licence beside them and fonts the kit does not bundle are warnings. A canvas gets the
same from `canvas_engine::kits::check_kit`.

### Fonts and licences

Bundle the font files in the kit; nothing is fetched at run time. Only bundle fonts whose licence
allows redistribution with software, such as the SIL Open Font License, and put each font's licence
file next to it in `fonts/`. Many commercial fonts are licensed per seat or per website and may not be
shipped inside a plugin; check before adding one. Faces are declared with `font-display: swap`, so
text shows in the fallback face until the font has loaded.

## How a canvas finds and applies kits

A canvas looks for kits in these places:

1. **Installed kit plugins**: every installed plugin with a `kit/kit.json`. The plugin's version is
   the pin: to move to a new kit, update the plugin.
2. **A local kit folder** (optional): a setting that points at a kit folder on disk, for building a
   kit or for a kit that is not installed as a plugin. It is `<NAME>_KIT_PATH` for one canvas, such as
   `SHEET_CANVAS_KIT_PATH`, or `CANVAS_KIT_PATH` for all of them, and it may name the kit folder or the
   plugin's folder. It wins over an installed kit with the same id, and it is read again each time, so
   token edits show up without a restart.

A project can also say which kits it uses, in `.canvas/config.json`, which every canvas reads:

```json
{ "kit": "acme-brand", "kitVersions": "^1.2.0", "locked": true, "kitDev": "kits/acme-brand" }
```

| Field         | What it is                                                                                                                                            |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `kit`         | The kit new work starts with, by id.                                                                                                                  |
| `kitVersions` | The versions of it the project accepts: `1.2.0`, `1.x`, `^1.2.0` or `~1.2.0`. A canvas says so when another one is installed.                         |
| `locked`      | `true` keeps the project to `kit`. No other kit is offered, and kits are not changed here.                                                            |
| `kitDev`      | A kit folder in the project that is being made, or a list of them. It wins over an installed kit with the same id. A locked project does not read it. |

`canvas_engine::kits::KitSettings` reads the file, and `choose` says which kit to use.

Canvases on the shared engine do all of this with `canvas_engine::kits::discover`. Where Claude Code keeps
plugins is not a public contract, so the engine reads what an install leaves on disk and treats each
part as optional: the install list, the plugins synced from an account, and, when there is no list, the
plugin cache and the folders beside the canvas's own plugin. A plugin that is switched off, or that is
installed only for another project, is left out. `engine/scripts/check-kit-install.sh` checks all of
this against the real `claude plugin` commands; run it when moving to a new Claude Code version.
A plugin loaded for one session with `--plugin-dir` is on none of those lists once other plugins are
installed, so name its folder with the setting.

For each kit the studio reads `kit.json` with `validateKit`, reads the token files, and serves the
kit's files. The canvas then builds one stylesheet with `kitCss`:

```ts
import { contrastReport, kitCss, validateKit } from '@canvas/design/kit';

const result = validateKit(JSON.parse(kitJsonText));
if (!result.ok) return showProblems(result.errors);
const css = kitCss({
  kit: result.kit,
  tokens: { light, dark, base }, // the parsed token files the kit names
  fileUrl: (path) => `/kits/${result.kit.id}/${path}`,
});
const { failures } = contrastReport({ light, dark });
```

The stylesheet has the kit's `@font-face` rules and its full set of variables (kit values merged over
the neutral ones) for light and dark, scoped to `[data-kit="<id>"]` and combined with the same theme
selectors `tokens.css` uses: `data-theme="dark"` on the root, or the system setting unless
`data-theme="light"` is set. Put `data-kit` on the root element to brand the whole canvas, or on any
element inside it (a preview, a thumbnail) to brand just that part. Without a `data-kit` attribute the
neutral tokens apply.

## API

| Export                                 | What it does                                                                                      |
| -------------------------------------- | ------------------------------------------------------------------------------------------------- |
| `validateKit(json)`                    | `{ ok: true, kit, warnings? }` or `{ ok: false, errors }`; paths come back normalised             |
| `summarizeKit(kit)`                    | `KitSummary`: id, label, version, font families, logo, icons, canvases                            |
| `validateTokens(json, file?)`          | Checks one parsed token file                                                                      |
| `mergeTokens(base, override)`          | Deep merge by token path; neither argument changes                                                |
| `resolveTokens({ light, dark, base })` | Each file merged over `neutralTokens`                                                             |
| `tokensToCss(tokens, selector)`        | One rule of CSS variables, named as in `tokens.css`                                               |
| `kitCss({ kit, tokens, fileUrl })`     | The kit's whole stylesheet                                                                        |
| `contrastReport({ light, dark })`      | `{ ok, checked, failures }` from the AA pairs in `CONTRAST_PAIRS`                                 |
| `contrastRatio(a, b)`, `parseColor(v)` | The colour maths behind the report                                                                |
| `kitSelectors(id)`, `THEME_SELECTORS`  | The selectors used for themes and kits                                                            |
| Types                                  | `Kit`, `KitFont`, `KitComponents`, `KitSummary`, `KitValidation`, `TokenGroup`, `ContrastFailure` |
