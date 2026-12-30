# sheet-canvas

A live spreadsheet editor packaged as a Claude Code plugin. One local process, the shared canvas
engine (Rust, from canvas-design) linked with the sheet module, is both the stdio MCP server and the
web canvas on 127.0.0.1. Every workbook stays a folder of small text files in the repo, and every
export is a native `.xlsx`.

## Layout

- `crates/sheet-model`: addresses, values, the workbook files and the calculation engine interface
  (`calc`). Pure Rust with no I/O or async, so it also builds to WebAssembly for the page.
- `crates/sheet-kit` and `kits/neutral`: brand kits for sheets and the neutral kit. Pure Rust with no
  I/O as well. `docs/KITS.md` is the contract for a kit's sheet add-on.
- `crates/sheet-chart`: draws a chart spec and its values as SVG, for the page and for pictures. Pure
  Rust with no I/O. `cargo run -p sheet-chart --example gallery -- out/charts.html` shows every kind.
- `crates/sheet-trace`: reads formulas, knows which cells read which, and has explain, trace, find
  and the audit rules on top. Pure Rust with no I/O.
- `crates/sheet-live`: the live workbook: one yrs document, its versions, edits and values. Pure Rust
  with no I/O; the tools and the page both run it.
- `crates/sheet-whatif`: scenarios side by side, goal seek and sensitivity, on shadow copies of the live
  workbook. Pure Rust with no I/O.
- `crates/sheet-wasm`: `sheet-live`'s page and the calculation as WebAssembly (`wasm32-wasip1`).
- `crates/sheet-calc`: the calculation interface over the shared engine's `canvas-calc`.
- `crates/sheet-data`: what the columns of a data file hold, and pivots. Pure Rust with no I/O.
  `crates/sheet-source` reads the files themselves (CSV, TSV, Parquet, .xlsx), one row at a time.
  `crates/zstd` stands in for the C library of that name, so the binary stays pure Rust.
- `crates/sheet-canvas`: the sheet module for the engine and the plugin's binary.
- `crates/sheet-export`: the `.xlsx` writer, on rust_xlsxwriter, and the mapping from a calculated
  workbook and its kit (`workbook`), which says what Excel cannot hold.
  `scripts/fidelity.py` and `scripts/validate-xlsx` check its files in CI.
- `crates/sheet-import`: reads an Excel file into a workbook, on its own OOXML reader. Pure Rust with no
  I/O. `cargo run --release -p sheet-import --example read_xlsx -- file.xlsx` says what did not come
  along and which cells calculate differently than in Excel. It also finds what was changed in an export
  in Excel (`edits`, `suggest`); `--example read_edits -- exported.xlsx edited.xlsx` prints that.
- Plugin files at the root: `.claude-plugin/`, `.mcp.json`, `assets/` (the icon, copied from
  `plugin-icons/` in canvas-design, and the README's pictures). `scripts/plugin.mjs` says what is
  particular to this plugin for the release and check scripts that all canvases share, which are in
  `vendor/canvas-design/plugin`: `assemble` puts the installable tree together, and `check` installs and
  updates it as a person does. `docs/PLUGIN.md` in canvas-design lists the others.
  `.github/workflows/release.yml` publishes it to the `release` branch, only by hand; the build and the
  checks on Linux and Windows are in `package.yml`, which CI uses too.
- `scripts/checks.mjs`: which checks CI runs for a change, and what each of them reads.
- `grid/`: the spreadsheet grid (`@sheet-canvas/grid`); start with `grid/README.md`. `canvas/`: the
  page around it (`Page` over a `WorkbookSource`, with a demo on a mock workbook), and in
  `canvas/offline` the page of a dashboard that is saved as one HTML file. `canvas/view` is the page for
  the inside of a conversation (`conversation.html`), which asks the engine through the app around it. `pnpm canvas` builds
  the WebAssembly and the page into `canvas/dist`; `pnpm test:live` drives it against a real engine
  (`cargo build -p sheet-canvas --bins --example notes-engine` first; the example is another canvas to
  run beside).
- `dashboard/`: a sheet as a dashboard (`@sheet-canvas/dashboard`): filters, tiles and charts over a
  `DashboardSource`. Its demo and tests run the workbook's own WebAssembly on an example
  (`pnpm --filter @sheet-canvas/dashboard workbook` builds it first).
- `site/site.json`: the short lines and picture crops of the documentation site. The rest of the site comes from
  `README.md`, so a feature that is added, renamed or dropped there changes here too. `docs/PLUGIN.md` in
  canvas-design explains it.
- `schemas/` and `examples/`: JSON schemas for the workbook files, and made-up workbooks that follow
  them.
- `vendor/canvas-design`: the shared design system and engine, vendored from the canvas-design repo
  with `node scripts/design-sync.mjs <tag-or-commit>`. Never edit it here; change canvas-design and
  sync again. The calculation library (IronCalc) is linked there, never here.
- `conformance/`: checks the calculation library against workbooks that Excel calculated. It stands
  alone, with its own `Cargo.lock`; `REPORT.md` there says where the two differ.
- `evals/`: spreadsheet tasks to test Claude on; start with `evals/README.md`. After a change to a tool's
  name or arguments, or to a skill, run `node scripts/evals-check.mjs` (it needs no model).
- `docs/FORMAT.md` is the contract for the workbook files, `docs/ARCHITECTURE.md` explains how the
  parts fit, and `docs/DECISIONS.md` logs defaults chosen without asking.

## Rules

- Linux and Windows, on 64-bit x86. The release binaries need nothing installed and ship in `scripts/`,
  never in a top-level `bin/` and never through Git LFS. Nothing is fetched at run time.
- Pure Rust dependencies for the engine; pure JavaScript or WebAssembly for the page. Pin exact
  versions of JavaScript packages.
- After a change to `Cargo.lock` or `pnpm-lock.yaml`, run `node scripts/plugin.mjs notices` and commit
  `THIRD-PARTY-NOTICES.txt`; CI fails when it is out of date.
- Run `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` and `pnpm check`
  before pushing.
- A change to the workbook files changes `docs/FORMAT.md`, the schema and an example in the same PR.
  `sheet-range.v1` is a contract with other canvases: never change it, add a new version.
- A number that cannot be calculated shows an error. Never show a guess in its place.
- A change to what a person sees or does updates `README.md` in the same PR, limits included. When it
  shows in a picture there, run `pnpm screenshots`, look at the new pictures and commit those that
  changed; `canvas/screenshots/readme.spec.ts` takes them. CI takes them too, so it fails when one can't
  be, but it does not compare them. Keep the headings and their order: every canvas follows
  `docs/README-TEMPLATE.md` in canvas-design. What only developers need goes between `source-only` marks.
- Test locally, and push once. A PR first gets only the quick checks. When its review
  has no open findings, bring main in once, push, and add the label `ready to merge`: that runs the slow ones,
  such as Rust, browsers, Excel files and Windows. Do not bring main in before that. In a stack, only the PR on
  top gets the label. Merge only when the check `Ready to merge` is green. It is red until then on purpose.
- When a check begins to read a folder it did not read before, look at its line in `scripts/checks.mjs`.
- Keep PRs small. Squash-merge your own PR once CI is green and a `/code-review` pass has no open
  findings.
- Write user-facing copy in plain, calm sentences, in sentence case; no exclamation marks in the UI.
- What a person sees says AI: **AI** as a name, **Ask AI** on a button, **the AI** in a sentence. On the page the words
  come from `ai.ts` in `@canvas/design`. Say Claude only for Claude Code, the app. The files and the code keep `claude` (`docs/FORMAT.md`).
- Use made-up companies, people and figures everywhere: in code, comments, docs, tests, fixtures, evals,
  commit messages, branch names and PR text. Say "your organization" for whoever uses the plugin, and use
  `*.example` hosts in tests. CI's `names` job checks this.
