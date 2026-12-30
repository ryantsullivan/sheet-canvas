# @canvas/design

The look and feel shared by the canvas plugins (doc-canvas now; deck-canvas, sheet-canvas,
design-canvas and motion-canvas later): design tokens, fonts, icons, base components, the
Claude-collaboration patterns, a screenshot and accessibility harness, and the brand kit format. It
depends on no plugin's code (no editor, no Yjs), so every plugin vendors the same tagged copy and
looks and feels the same.

Read [docs/PRINCIPLES.md](docs/PRINCIPLES.md) before using or changing anything here,
[docs/UX-STANDARD.md](docs/UX-STANDARD.md) for what every canvas does on screen,
[docs/UX-REVIEW.md](docs/UX-REVIEW.md) for the review each one passes before it is done, and
[docs/KITS.md](docs/KITS.md) to make a brand kit.

It also holds the shared engine, in Rust, that every canvas links: the stdio MCP server, the page
server, live documents, rendering, the embed contract and one hub per project. See
[engine/ARCHITECTURE.md](engine/ARCHITECTURE.md).

## Install

The package is consumed from source: its `exports` point at TypeScript and CSS files, and the
plugin's own Vite build compiles them. There is no build step and nothing to publish. Each plugin
vendors a tagged release:

```sh
# In the plugin repository: copy tag vX.Y.Z into vendor/canvas-design.
rm -rf vendor/canvas-design && mkdir -p vendor/canvas-design
git -C ../canvas-design archive vX.Y.Z | tar -x -C vendor/canvas-design
```

```yaml
# pnpm-workspace.yaml
packages:
  - packages/*
  - vendor/canvas-design
```

```jsonc
// The plugin package's package.json
"dependencies": { "@canvas/design": "workspace:*" }
```

The vendored copy is never edited in place: change this repository, tag a release, and vendor the new
tag. The plugin keeps `react` and `react-dom` 19 as its own dependencies (they are peers here) and
installs the design package's dependencies through its own lockfile. Commit the vendored files so a
plugin build never fetches anything.

## Develop

```sh
pnpm install
pnpm check         # format:check, lint, typecheck and unit tests
pnpm gallery       # http://127.0.0.1:4760/
pnpm tokens        # rewrite src/styles/tokens.css from tokens/*.json
PW_CHROMIUM_PATH=/opt/pw-browsers/chromium pnpm test:e2e
```

Release: bump `version` in `package.json`, commit, and tag `vX.Y.Z`.

## Plugin icons

`plugin-icons/` holds the icon of each canvas plugin, as an SVG and as the 512 px PNG made from it. They
are one set: cream paper cut-outs of the plugin's own kind of file on a tile of its own colour. A plugin that
changes its icon changes it here in the same round.

| Plugin           | Tile      |
| ---------------- | --------- |
| doc-canvas       | `#3462c8` |
| deck-canvas      | `#dd5232` |
| sheet-canvas     | `#1f7b5a` |
| design-canvas    | `#6b48b2` |
| motion-canvas    | `#efa325` |
| dashboard-canvas | `#c43a6b` |

A plugin copies its two files to `assets/icon.svg` and `assets/icon.png`, names the PNG in
`.claude-plugin/plugin.json` as `"icon": "./assets/icon.png"`, and ships the `assets` folder.

## Use it

```ts
import '@canvas/design/styles.css'; // once, before the product's own CSS
import { Button, SuggestionCard, TooltipProvider } from '@canvas/design';
import { Check, Sparkles } from '@canvas/design/icons';
```

| Entry                       | What it is                                                             |
| --------------------------- | ---------------------------------------------------------------------- |
| `@canvas/design`            | React components and patterns (plain props, no product state)          |
| `@canvas/design/icons`      | The icon set: Lucide icons the canvases use, re-exported               |
| `@canvas/design/styles.css` | Fonts, tokens, base styles and every component and pattern style       |
| `@canvas/design/tokens.css` | The tokens alone, as CSS custom properties                             |
| `@canvas/design/tokens/*`   | The DTCG token JSON                                                    |
| `@canvas/design/kit`        | The brand kit format: validate, merge, CSS, contrast (no DOM, no Node) |
| `@canvas/design/calc`       | Spreadsheet calculation in the page: loads the engine's WebAssembly    |
| `@canvas/design/testing`    | The gallery screenshot and axe harness (Playwright), for any plugin    |

The package ships TypeScript and CSS sources; the plugin's Vite build compiles them. Peer
dependencies: React 19.

## What is in it

- **Tokens** (`tokens/*.json`, DTCG): colour roles for light and dark (same names in both), type
  sizes, leading, page measures (`--measure-page` 52rem, `--measure-wide` 72rem), space, radius,
  shadow and motion (`--duration-fast|base|slow`, `--easing-standard|exit`). `pnpm tokens` writes `src/styles/tokens.css`; a unit test fails if the CSS is stale or a
  text pair drops below WCAG AA in either theme. Under `prefers-reduced-motion` the duration tokens drop
  to 0.01ms and `base.css` stops all animation.
- **Fonts**, bundled from Fontsource and imported by `styles.css`, so nothing is fetched at run time:

  | Family                    | Package                               | Licence     |
  | ------------------------- | ------------------------------------- | ----------- |
  | Inter (sans, the chrome)  | `@fontsource-variable/inter`          | SIL OFL 1.1 |
  | Source Serif 4 (the page) | `@fontsource-variable/source-serif-4` | SIL OFL 1.1 |
  | JetBrains Mono (code)     | `@fontsource-variable/jetbrains-mono` | SIL OFL 1.1 |

  All three are under the SIL Open Font License 1.1 (each package's `LICENSE`), which allows bundling
  and redistribution with software. Icons are Lucide (ISC). `THIRD-PARTY-NOTICES.txt` has the licences of
  everything by other people that this repository holds itself.

- **Components**: `Button`, `IconButton`, `Tooltip`, `TooltipProvider`, `Kbd`, `formatKeys`, `Menu`
  (`MenuItem`, `MenuLabel`, `MenuRadioGroup`, `MenuRadioItem`, `MenuSeparator`), `Toolbar`,
  `ToolbarButton`, `ToolbarSeparator`.
- **Commands**: one list of `Command`s is what the menus show, what `useCommandKeys` runs by their keys
  and what `ShortcutSheet` lists, with what turns into something as it is typed (`typed`). `ContextMenu`
  puts a right-click menu on one element, `PageMenu` goes around the whole page for everywhere else, and
  `browserMenu` is spread on a field inside a `ContextMenu` so that it keeps the browser's own.
  `ContextMenu`'s `onOpen` tells what was pressed and may answer with a place for the menu. A command can
  have more keys (`alsoKeys`) and be on or off (`checked`, a tick in menus). An element with
  `data-own-keys` keeps its keys to itself. `CommandMenu` finds every one by typing.
  `gallery/commands.tsx` shows them together.
- **Controls** for a side panel: `PropertyGroup`, `PropertyRow`, `Select`, `Checkbox`, `Switch`, `Range`,
  `ColorField`, `Swatches`, `SplitButton`, and `TitleField` for the top bar. `CommandDropdown` is a button
  with a menu of commands, such as Insert, and `LabelButton` one whose word drops away. A text field takes
  the class `.dc-field`.
- **Claude-collaboration patterns as components**:
  - Presence: `Caret` and `caretElement()` (a DOM caret for editors), `caretColors()`,
    `RemoteSelection`, `ClaudeWorking` (the passage Claude is on), `ClaudeStatus` ("Claude · Reading
    the plan").
  - Suggestions: `SuggestionCard`, `ChangePreview`, `ReviewBar`.
  - Comments: `ThreadCard`, `ThreadKicker`, `ThreadQuote`, `ResolvedSummary`, `CommentList`,
    `CommentItem`, `CommentHeader`, `Avatar`, `CommentText`, `SentToClaude`, `Composer`.
  - Chrome: `CanvasShell`, `CanvasBody`, `Rail`, `RailLayer`, `SidePanel`, `PanelToggle`,
    `TopBarShell`, `Breadcrumb`, `ConnectionPill`, `StatusBarShell`, `StatusGroup`,
    `ConnectionNotice`, `ConnectionNoticeSlot`.
- **Patterns kept as a CSS class contract only** (the markup is entangled with product state, so
  products write it and use these classes):
  - Review controls in the top bar: `.dc-review-controls`, `.dc-review-state[data-state]` with
    `.dc-review-state-dot`, `.dc-claude-mode` with `.dc-claude-mode-dot`, the mode switch
    `.dc-mode-switch` / `.dc-mode-item` (a Radix ToggleGroup), `.dc-menu-option` / `.dc-menu-detail`
    for two-line menu items.
  - Status bar counts: `.dc-status-counts`, `.dc-status-scope`.
  - Dialogs and the command palette: `.dc-dialog-overlay`, `.dc-dialog`, `.dc-dialog-header`,
    `.dc-dialog-title`, `.dc-command` and its `-search`, `-input`, `-list`, `-item`, `-empty`,
    `-footer` parts (built for cmdk).
  - Claude's working passage inside an editor: put `.dc-claude-working` on a decoration.
  - The typing fade: `.dc-shell[data-typing]` dims the top bar, status bar and left rail.

All classes start with `dc-`; keep the names stable, since products and their tests select on them.

## Gallery and visual tests

```sh
pnpm gallery           # http://127.0.0.1:4760/ (light and dark side by side)
PW_CHROMIUM_PATH=/opt/pw-browsers/chromium pnpm test:e2e
```

`gallery/main.tsx` renders every component and pattern; `?theme=light` or `?theme=dark` shows one
theme. The suite (`e2e/gallery.spec.ts`) takes a screenshot of each `[data-pattern]` section in both
themes against the baselines in `e2e/__screenshots__/<platform>-local/` (or `<platform>-ci/` on CI), and runs axe (WCAG 2.2 A and AA)
over the whole gallery in both themes. After a deliberate visual change, add
`--update-snapshots` and review the new images before committing them. Browsers are never downloaded:
set `PW_CHROMIUM_PATH` to an installed Chromium. CI installs Playwright's own Chromium instead.

Fonts are bundled, so pictures are stable for one Chromium build, and the harness allows 0.2% of
pixels to differ. CI installs a newer Chromium than local machines carry, and text anti-aliases a
little differently between builds, so there are two sets of baselines: `linux-local/`, written on a
local machine, and `linux-ci/`, written by CI. After a visual change, update the local set with
`--update-snapshots`, then run the CI workflow by hand with `update-snapshots` ticked on the same
branch: it renders the CI set and commits it to the branch. Review both sets in the pull request.

### Reusing the harness in another plugin

Give the plugin a gallery page whose sections are `<section data-pattern="id">` and which reads
`?theme=light|dark`, then:

```ts
// playwright.config.ts
import { defineConfig } from '@playwright/test';
import { galleryConfig } from '@canvas/design/testing';
export default defineConfig(galleryConfig({ port: 4761, command: 'vite' }));

// e2e/gallery.spec.ts
import { test } from '@playwright/test';
import { defineAxeCheck, definePatternScreenshots } from '@canvas/design/testing';
definePatternScreenshots(test, { patterns: ['slide-thumbnail', 'cell-suggestion'] });
defineAxeCheck(test);
```

`galleryConfig` takes `maxDiffPixelRatio` to change the tolerance, and `openGallery(page, theme)` is
exported for one-off checks. The harness needs `@playwright/test` and `@axe-core/playwright` as dev
dependencies (pin the same versions as this repository), and Chromium from `PW_CHROMIUM_PATH`
locally or `playwright install chromium` on CI. Baselines go in the plugin's own
`e2e/__screenshots__/<platform>-local/` and `<platform>-ci/`, written the same way.

## License

MIT, in [LICENSE](LICENSE). [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) has the licences of the work of other
people that this repository holds, which stays under their own terms.
