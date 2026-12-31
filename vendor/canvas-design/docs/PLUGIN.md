# How a canvas plugin ships for Linux and Windows

One plugin installs on both systems and needs nothing else there: no WSL, no Git Bash and no runtime. This
page holds what the canvases found out, so that each does not find it out again. A canvas that finds a better
way changes it here.

## The shared parts

| Part                                                 | Where it is                                                    |
| ---------------------------------------------------- | -------------------------------------------------------------- |
| The file that the plugin starts                      | `plugin/engine.sh`, shipped as `scripts/<name>-engine`         |
| A check that Claude Code starts the assembled plugin | `node plugin/start-check.mjs <plugin folder> <claude program>` |
| The release and check scripts                        | `plugin/canvas.mjs`, below                                     |
| Starting an engine in a test or a script             | `Engine` in `plugin/engine-client.mjs`, below                  |
| Whether the top bar is the shared one                | `barProblems` in `plugin/bar-check.mjs`, below                 |
| Names that Windows refuses or takes for another      | `os::name_problem` and `os::spelled_otherwise` in the engine   |
| The Claude process that a hook belongs to            | `canvas_engine::process::Process`, on both systems             |
| Replacing a file that another program has open       | `docs::write_atomic` and `os::replace` in the engine           |
| DuckDB and its Excel reader, for each system         | `node plugin/duckdb.mjs <folder> <system>`, such as win32-x64  |
| Finding and starting ffmpeg and Chromium             | `canvas-motion`                                                |

## The release and check scripts

A canvas says what differs in one file, `scripts/plugin.mjs`, and runs all of these through it. They need Node and
no packages. The type `Canvas` in `plugin/canvas.mjs` says what the file can hold, and sheet-canvas's is an example.

| `node scripts/plugin.mjs …`             | What it does                                                                                      |
| --------------------------------------- | ------------------------------------------------------------------------------------------------- |
| `assemble --out <folder>`               | Puts the installable plugin together, and says what is wrong with it                              |
| `check <folder>`                        | Installs it with Claude Code as a person does, uses, updates and removes it. No model             |
| `notices [--check]`                     | Writes `THIRD-PARTY-NOTICES.txt`, with the parts of the compilers that are linked in              |
| `advisories`                            | Fails when a security notice is out for a crate or package that is built in                       |
| `names [--stdin]`                       | Finds names that must stay out of the repository                                                  |
| `evals [<plugin folder>]`               | The eval suite and what the skills name, with no model: every tool, command and file has to exist |
| `windows-tests build <folder>`, `run …` | Builds the tests for Windows on Linux, and runs them there                                        |
| `publish <folder> [--dry-run]`          | Makes it the next commit of the `release` branch. Only the release workflow runs it               |

- `advisories` belongs in the release workflow and not in the checks of every pull request, since a new notice can
  come on any day. A notice that does not matter goes into `accepted`, with the reason.
  [Security notices that were looked at](#security-notices-that-were-looked-at) has the reasons to use in every canvas.
- `notices` also takes what the crates of the engine carry, such as fonts and React, from the `THIRD-PARTY-NOTICES.txt`
  that this repository keeps of itself (`pnpm notices`).
- `names` reads the list from the secret `FORBIDDEN_TERMS`; [Names that must stay out](#names-that-must-stay-out) says how
  to set it. `findLines` takes `code` for minified files.
- `publish` refuses a version that is not newer than the published one.
- A release assembles with `--require-built --for-windows`. Files that must not be missing beyond the usual ones, such
  as `LICENSE`, go in `needs`.
- `evals` is for a suite with mocked tools in `evals/mocks`. What differs goes in `evals` of `scripts/plugin.mjs`: the name of
  the server when it is not `engine`, and `notTools`, words that skills put in code and that are no tools. deck-canvas and
  sheet-canvas play their cases against the real engine, and keep their own check.
- `scripts/design-sync.mjs` of a canvas calls `sync` in `plugin/design-sync.mjs`.

A canvas that moves over deletes its own copies, and keeps the tests of what is particular to it.

## Names that must stay out

Every repository needs the secret `FORBIDDEN_TERMS` of its own (Settings, Secrets and variables, Actions). A copy of a
repository does not take its secrets along, so set it before the first push.

- **What it holds**: one name on each line, or the SHA-256 of one: `printf %s 'made up name' | sha256sum`, with the words in
  lower case and one space between them, eight at most. A line that begins with `#` is a note.
- **Prefer hashes.** GitHub replaces each line of a secret with `***` wherever it turns up in a log, and in a log that
  anyone can read, a gap in a known text tells what the name is. With hashes there is nothing to replace.
- **Keep the list out of a public repository**, hashed or not, since a short name is easily guessed from its hash. In a
  private one `scripts/names.sha256` can hold the hashes.
- **What fails**: a line that is neither one name nor one hash, a list without a name, and on GitHub having no list at
  all. A pull request from a fork gets no secrets, so there it only warns: run the check on such a change
  yourself before you merge it.
- **What it says**: on your own machine, where each name is. On GitHub, only that there is one.
- A repository without `scripts/plugin.mjs` runs `node plugin/names.mjs [<repository>] [--stdin]` from a checkout of this one.

## Security notices that were looked at

Each reason holds only while what it says is still true. Look again when the package or its use changes.

| Notice                                                                | In                                                                                | Why it does not matter                                                                                                                                                                                                                                                                                                                         |
| --------------------------------------------------------------------- | --------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [RUSTSEC-2026-0235](https://rustsec.org/advisories/RUSTSEC-2026-0235) | `rkyv` 0.7.46, through `parcel_sourcemap` 2.1.2 and `lightningcss` 1.0.0-alpha.72 | It is about checking a stored archive that holds shared pointers. `parcel_sourcemap` alone uses `rkyv`, only in `SourceMap::from_buffer` and `to_buffer`, and its archive has no shared pointers. `lightningcss` calls neither, and reads the source maps in CSS as JSON. Do not call `from_buffer` on a file from outside: it checks nothing. |

There is no fixed `rkyv` 0.7, and `lightningcss` cannot bundle CSS without `parcel_sourcemap`. For `accepted`:

```js
'RUSTSEC-2026-0235':
  'It is about archives with shared pointers. rkyv is only here for the stored source maps of parcel_sourcemap, which have none and which nothing reads or writes.',
```

## One marketplace for every canvas

People install every canvas from one marketplace, [canvas-suite](https://github.com/ryantsullivan/canvas-suite). It holds
a list that leads to the `release` branch of each plugin's repository. A new release needs no change there: people get
it when the `version` in `plugin.json` goes up, which `assemble --build` sees to.

A plugin joins with its first release:

1. Its repository is public, and `publish` has made the `release` branch.
2. A pull request in canvas-suite adds an entry to `.claude-plugin/marketplace.json` and the plugin to the README. The
   entry has `"source": "url"` with the `https` address of the repository and `"ref": "release"`. With
   `"source": "github"`, an update from inside a session needs an SSH key. The entry has no `version`.
3. The checks there install every listed plugin on Linux and Windows. Merge when both pass.
4. The install steps in the plugin's README are those of [README-TEMPLATE.md](README-TEMPLATE.md).

**A new plugin has no `.claude-plugin/marketplace.json` of its own.** `assemble` and `check` work without one, and
`check` then installs it from a list like that of canvas-suite.

**A plugin that already has one keeps it.** Installed copies get their updates through it, so without it they stay
at the version they have. `assemble` and `check` treat it as before. A person who moves to canvas-suite removes the
old marketplace first, which uninstalls the old copy too. With both installed, both are on.

## An engine in a test

`Engine` in `plugin/engine-client.mjs` starts an engine on a project folder, as Claude Code does. Engines share a hub
only within one project, but their notes go to the person's own state folder unless `env` names another. It calls tools (`call`, `tools`, `ask`), and ends it as Claude Code does (`stop`) or
as a power cut does (`crash`).

## The same bar in every canvas

`barProblems` in `plugin/bar-check.mjs` opens the menus of the top bar on a page and says in words where it is not the
one that all canvases share: the order and names of its buttons, the keys for suggestions, accepting before rejecting,
the theme, and whether it fits from a wide window to a phone's. Each canvas has a browser test that calls it with the
buttons of its own, such as `barProblems(page, { own: ['Storyline'], presents: true })`.

`pnpm suite` does the same for all of them at once, with a file of each in one project. It needs every canvas checked
out and built beside this repository, and also says when they have different versions of it. With
`--pictures <folder>` it saves what each looks like.

## A save that stops halfway

`canvas_engine::testing::Saving` stops the save of one edit at each of its steps and looks at what is left. See
"Saving several files" in [ARCHITECTURE.md](../engine/ARCHITECTURE.md). Every canvas whose file is a folder, or that
keeps a second file beside it, has such a test.

## The documentation site

`node plugin/site.mjs <plugin's repository> --out <folder>` builds the site of a plugin: an overview, how to get
started, a guide, a reference and help. All sites share these pages and one look, with the ground of the plugin's
icon at the top. The README stays the source: its steps, features, commands, keys, files, limits and problems come
from there. `site/site.json` in the plugin's repository adds a short line for each feature, something to ask for,
and the part of each picture to show, wide and on a phone. A feature that is in only one of the two stops the build.
With `--one-page` all pages are in one file, for showing a draft in private.

`.github/workflows/site.yml` here builds the site for the plugin's GitHub Pages. A plugin's repository calls it from
`.github/workflows/site.yml` of its own, and publishes what it built. Only that last job may write, and a pull request
never runs it:

```yaml
name: Documentation site
on:
  pull_request:
    paths: [README.md, 'site/**', 'assets/**', LICENSE, .github/workflows/site.yml]
  push:
    branches: [main]
    paths: [README.md, 'site/**', 'assets/**', LICENSE, .github/workflows/site.yml]
  workflow_dispatch:
permissions:
  contents: read
jobs:
  site:
    uses: ryantsullivan/canvas-design-system/.github/workflows/site.yml@<full commit>
    with:
      builder: <the same full commit>
  publish:
    name: Publish the site
    if: github.event_name != 'pull_request' && github.ref == 'refs/heads/main'
    needs: site
    runs-on: ubuntu-latest
    timeout-minutes: 10
    permissions:
      pages: write
      id-token: write
    environment:
      name: github-pages
      url: ${{ steps.pages.outputs.page_url }}
    concurrency:
      group: pages
    steps:
      - id: pages
        uses: actions/deploy-pages@v5
```

The owner turns it on once per repository: Settings, Pages, and "GitHub Actions" as the source. The site is then at
`https://<owner>.github.io/<plugin>/`. The commit is written out, so nothing that changes here changes a site before
its repository takes the new commit.

`node plugin/suite.mjs <canvas-suite repository> <folder with the canvases> --out <folder>` builds the page of the whole
suite, for the repository of the marketplace. Each canvas shows the title and the main picture from its own
`site/site.json`, and one without that file is left out. One that `marketplace.json` does not list shows "Not released
yet". The install steps and the help come from the README of the marketplace.

## The engine

- `scripts/` holds three files: `<name>-engine`, a few lines of shell, `<name>-engine-linux` and
  `<name>-engine.exe`. A plugin's configuration cannot name a program for each system. It names
  `${CLAUDE_PLUGIN_ROOT}/scripts/<name>-engine` with no extension, and Claude Code on Windows starts the `.exe`.
- Hooks start the same file, with `args`: `"command": "${CLAUDE_PLUGIN_ROOT}/scripts/<name>-engine"` and
  `"args": ["hook", "session-start"]`. A hook with the command `sh` does not start on most Windows PCs, since
  Git for Windows leaves `sh` off the `PATH`.
- The program for Windows can be built on Linux, which costs less in CI than a Windows machine: install
  `gcc-mingw-w64-x86-64`, then build for `x86_64-pc-windows-gnu`. The tests can be built there too
  (`cargo test --no-run --message-format json` names them), so that the Windows machine only runs them. They
  then read `CARGO_MANIFEST_DIR` when they run, not with `env!`.

## The code

- A path that Claude, a page or a file sees is written with `/`. `strip_prefix` gives `\` on Windows, and the
  engine takes no such path.
- A tool that makes a new document asks for `os::name_problem` and `os::spelled_otherwise` before it writes.
- A program started with no window of its own, such as git, gets the flag `CREATE_NO_WINDOW`, or a console can
  open for a moment.
- Git for Windows turns line ends into CRLF unless a repository says otherwise, also in an installed plugin.
  Nothing that ships may break on it.

## Testing without a Windows machine

Wine runs the engine, most of its tests and Claude Code for Windows. In a sandboxed, ephemeral cloud dev
environment it may need to start with few variables: `env -i HOME="$HOME" PATH="$PATH" wine …`. Tests that wait for
a change on disk can hang there and need a real Windows machine.

## Who has what

Each canvas checks this list when it next vendors this repository: deck-canvas, design-canvas, doc-canvas,
motion-canvas and sheet-canvas.

- sheet-canvas brought the file that starts the engine, and what it says when none can run.
- motion-canvas brought the build on Linux, the tests that only run on Windows and the check
  that Claude Code starts the plugin.
- design-canvas has a check that goes further, `scripts/start-check.mjs`: a comment that comes while the
  session is idle wakes Claude Code, on both systems. Canvases with a hook that listens can take it over.
