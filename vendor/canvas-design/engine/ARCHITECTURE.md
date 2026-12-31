# The canvas engine

`engine/` is the shared local engine of the canvas plugins, in Rust: `crates/canvas-engine`, a
library each plugin links into its own binary. More crates are for the canvases that want them:
`crates/canvas-calc`, spreadsheet calculation (see Calculation), `crates/canvas-tsx`, which compiles
and edits TSX (see TSX), `crates/canvas-look`, which draws an artboard with no browser (see Look),
`crates/canvas-motion`, animated scenes (see Motion), `crates/canvas-sound`, the sound of a clip (see
Sound), `crates/canvas-talk`, comments that wake Claude (see Comments), and `crates/step-run`, SQL steps on DuckDB,
with the list of them in `crates/step-plan` (see [docs/STEP-RUN.md](../docs/STEP-RUN.md)). One process does everything a canvas needs on the person's machine:

- **MCP over stdio.** Claude Code starts the binary from the plugin's `.mcp.json`. Newline-delimited
  JSON-RPC 2.0, tools only (`initialize`, `tools/list`, `tools/call`, `ping`). Calls run
  concurrently; a tool error comes back as `isError: true` with a sentence that says what to do.
  A cancelled call of a read-only tool ends at once and gets no answer, so a tool that waits stops
  waiting. One that writes always finishes.
- **The canvas page server** on `127.0.0.1` (`http.rs`): the built page at `/k/<kind>/` with a strict CSP (scripts only from the page's folder, and WebAssembly, which
  canvases run their model in), the
  live-document WebSocket (`/ws?doc=<kind>:<path>`, the y-websocket protocol), the embed endpoint
  (`/api/embed`) and each module's routes under `/api/<kind>`.
- **Live documents** (`docs.rs`): one yrs document (the Rust port of Yjs, same update format) per
  open file, shared by the tools and every page, saved half a second after the last change (or two seconds after the first, while more keep coming), and
  merged with edits made on disk (an editor, Claude's own Edit tool, a git pull) by a file watcher
  that skips the engine's own writes, and changes already merged, by content hash. A save first merges what another engine or an editor has
  just written, under a lock per document in `.canvas-engine/locks`. Closing stdin,
  SIGTERM, SIGINT and SIGHUP (on Windows Ctrl+C, Ctrl+Break and closing the window) all save what is
  waiting before the engine stops. Presence goes through
  `LiveDoc::awareness()`, which locks for each call. yrs is a copy with fixes (`patches/yrs`),
  because the published one can lose text when changes are undone, and the ones before 0.28 could
  drop another person's deletion (`tests/shared_documents.rs`). A canvas uses this copy too, as
  `canvas_engine::yrs`, so that there is only one.
- **Rendering** (`render.rs`): SVG to PNG with resvg, on fonts the module loads (never the
  machine's), so Claude's look tool sees exactly what the page draws.
- **Brand kits** (`kits.rs`): finds the installed kit plugins and the one named by
  `<NAME>_KIT_PATH`, checks each `kit.json`, and reads its tokens over the neutral ones. `--check-kit <folder>` and `check_kit` look at everything
  a kit names, `Kit::stylesheet` writes what `kitCss` writes, and `color.rs` reads colours and their
  contrast. The format and the search are described in [docs/KITS.md](../docs/KITS.md).

It runs on Linux and on Windows, both on 64-bit x86. `os.rs` holds what differs between the two: signals,
whether a process still runs, private files, and putting a file in the place of another. Everything else
asks there. Only `process.rs` names a system too: a canvas finds the Claude process that started it there,
what that was started with, and whether it still runs. On Windows a stopping session closes stdin, a document has
only the name it has on disk, in the same upper and lower case, and names that Windows refuses are
refused with the reason.

On Linux the release build is a static, stripped binary (`x86_64-unknown-linux-musl`, about
3.5 MB for the engine alone) with no runtime dependencies. It never fetches anything; CI starts it
inside a network namespace with only loopback to prove it.

## Modules

A canvas plugs in as a `Module` (`tools.rs`) that owns one kind of file:

| Method               | What it does                                                            |
| -------------------- | ----------------------------------------------------------------------- |
| `kind()`             | `deck`, `doc`, `sheet`, `design` or `motion`; prefixes document keys    |
| `owns(path)`         | Whether a file or folder is one of its documents                        |
| `persist()`          | How its documents load, save, and merge disk edits (`Persist`)          |
| `tools()` / `call()` | Its MCP tools                                                           |
| `embed()`            | Draws a block of one of its files for another canvas (below)            |
| `embed_views()`      | Lists a file's embeddable views, for a picker                           |
| `views()`            | Its pages for the inside of a conversation (below)                      |
| `routes()`           | Extra HTTP routes under `/api/<kind>`                                   |
| `frame_origins()`    | Origins of its own, for content that must not run in the page's         |
| `files()`            | What it says of its files and does with them, for the home page (below) |
| `start()` / `stop()` | Told when the engine serves its page, and before it stops               |

An engine holds one or more modules. Each plugin's binary links only its own module, but because the
engine routes by kind, a binary built with several modules opens each kind side by side in one
window without a rewrite, and the hub (below) does the same across plugins at run time.

Document keys are `kind:path`, with the path relative to the project: `deck:decks/q1.deck`,
`doc:notes/plan.md`, `sheet:models/plan.sheet`.

### Saving several files

`docs::write_atomic` replaces one file as a whole, and `docs::remove_file` removes one. A save of several files can
still stop between two of them, when the computer goes off or the disk is full. So a canvas makes all texts before it
writes the first one, writes what is new before what refers to it, and removes last.

`canvas_engine::testing::Saving` tests that. It is behind the feature `testing`, which only `dev-dependencies` turn
on. `stop_everywhere` makes the same edit again and again and stops its save one step later each time. After each stop
every file has to be as before or as after a whole save, the document has to open, a failed save has to be reported,
and the next save has to finish the work. The canvas adds a check of its own, such as that no cell is in neither
place. It fails too when a save changes a file without those two functions. `tests/saving.rs` has examples.

### Many changes from a file

A script that Claude writes can say what a tool should do, with one line of JSON for each call, and one tool
runs them all. Claude then writes the script and not the thousand rows. `changes.rs` has what is the same in
every canvas: `changes::read` takes a file in the project, gives its steps, and holds each to the schema of
its tool before anything is done. What is wrong is said with the number of the line.

The canvas offers the tool and runs the steps, since only it knows how to make them one step to undo, or one
suggestion. It does all of them or none: run them on a copy, and put what came out into the live document at
once. sheet-canvas does this with `run_changes`.

## Files: what the home page asks

One page shows every file of the project. A canvas answers for its own files by giving `Files` (`files.rs`)
from `Module::files`. Each method but `can` and `about` has a default that offers nothing.

| Method                | What the canvas does                                                                          |
| --------------------- | --------------------------------------------------------------------------------------------- |
| `can()`               | Says which of begin, rename, copy, delete, show and hold it has                               |
| `about(path)`         | Reads one file from disk: title, size, what to find it by, what waits in it, or what is wrong |
| `passages(path)`      | Reads the text of one file from disk, place by place, for search. `None` where it does not    |
| `reads(path)`         | Names the other files that `passages` were read from, so that a change there counts too       |
| `begin(title)`        | Makes a file, never in the place of another                                                   |
| `rename(path, title)` | Gives it another title. Its name on disk stays                                                |
| `copy(path, title)`   | Makes a copy beside it                                                                        |
| `parts(path)`         | Names the files that go with a delete, where that is not what `Persist::watch_paths` names    |
| `moved(path)`         | Hears that a file was deleted or came back                                                    |
| `uses(path)`          | Reads which other files this one shows, copied from or links to, and where (see below)        |
| `place(path, embed)`  | Puts a block of another file into this one, and says at what place it is                      |
| `cover(path, dark)`   | Draws a PNG, or answers that there is nothing to draw                                         |
| `kind()`              | Its words and how to know its files, for a kind that is not in `known_kinds`                  |

The engine serves them at the same addresses for every kind, which a hub passes on like the kind's others.
Bodies and answers are JSON:

| Address                                    | Body              | Answer                                                |
| ------------------------------------------ | ----------------- | ----------------------------------------------------- |
| `POST /api/<kind>/home/find`               | `{ q, files }`    | What the files say. The hub asks it, not a page       |
| `POST /api/<kind>/home/begin`              | `{ title }`       | `{ path, href }`                                      |
| `POST /api/<kind>/home/bring?name=…`       | the file's bytes  | `{ path, href, notes }`                               |
| `POST /api/<kind>/home/rename`             | `{ path, title }` | `{}`                                                  |
| `POST /api/<kind>/home/copy`               | `{ path }`        | `{ path }` of the copy                                |
| `POST /api/<kind>/home/delete`             | `{ path }`        | `{ id }`, which brings it back                        |
| `GET /api/<kind>/home/cover?path=…&dark=1` |                   | A PNG; 204 with nothing to draw, 503 to try again     |
| `POST /api/<kind>/home/uses`               | internal          | What the hub asks each canvas to gather the next line |
| `POST /api/<kind>/home/place`              | `{ path, block }` | `{ href }`, at the new block                          |
| `POST /api/home/restore`                   | `{ id }`          | `{ kind, path }`, beside the old place if taken       |

`waiting` in `About` counts what a file has for the person: suggestions of Claude's that nobody accepted or
rejected (`suggestions`), and open comment threads in which Claude had the last word (`answers`). The page
adds them up in one line. The engine asks a canvas again when a file in `comments/` or `suggestions/`
changes, which does not count as a change of the file itself.

A canvas that opens files of another program, as a workbook is made of an Excel file, says which in
`Files::brings` and makes its own file of one in `Files::bring`. The home page then takes such a file from its
form for a new one, from the command menu and by a drop anywhere. What did not come along (`notes`) is kept
for the tab with `brought` from `@canvas/design`, and the page of the new file shows it once.

What cannot be done comes back as a plain sentence for the person, with a status from 400 up. Paths were
checked before a canvas hears of them. `place_for` finds a free name for a new file or a copy, made from its
title. The addresses are under `home/`, because canvases already have routes
of their own such as `rename`, and two routes with one address stop the server from starting.

Deleted files of every kind go to `.canvas-engine/deleted`, so the hub can bring one back when its canvas
has stopped. A canvas that registers with a hub says which kinds it answers for (`files` in the
registration). An older hub leaves that out, and an older canvas does not say it, so the two still share an
address.

A place in a file (`Place`) is named by `at`, in the words that `EmbedRef.view` has for its kind: the id of a
slide, an artboard, an item of a board or a scene, `Revenue!A1:D12`, or the slug of a heading. A page opens
there when its address has `&at=…` (`Kind::href_at`), which it reads once with `takePlace` from
`@canvas/design`, once the file is there. A place that is not there any more opens the file at its start; the
page may say in a line that the place is gone.

### Which files use which

`GET /api/home/used?kind=&path=` answers which files show, copied from or link to one file (`links.rs`):
`{ used: [{ kind, path, title, places }], unread: [{ kind, count }] }`. A place has `how` (`shows`, `copied` or
`links`), `href` to open the file there, and, where they are known, `where` in words and `part` of the file that it uses.

- Nothing is stored. Every time, the hub asks each canvas and each canvas reads its files with
  `Files::uses`, so the answer cannot be out of date. Edits that are only in memory are written first.
- What could not be looked into is counted in `unread`: a canvas that has stopped or is too slow, one from
  before this was there, and a file that cannot be read. The page says so and never takes it for "not used".
- `uses` answers `None` for "cannot say" and an empty list for "uses nothing". `link_target` reads a link in
  a file, relative to that file, from the root of the project, or the address of a file in a canvas.
- `Can::show` says that `Module::embed` draws the kind's files, so they can be placed in others. `Can::hold`
  says that `Files::place` puts a block of any other kind into a file. The block is drawn once before it
  is placed, so one that cannot be shown is refused with the reason. A clip is placed at its published version.

### The home page itself

The page is at `/k/home/` on the hub's address, whichever engine that is (`home.rs`). It is no kind: a
kind belongs to one engine, and every engine carries the page. Its files are built once, into
`crates/canvas-engine/home/`, and compiled in. `?kind=deck` shows one kind.

`GET /api/home/files` answers `{ kinds, files, deleted, asks, unfinished }`:

- The hub looks through the project once for all kinds, by the names of files and folders (`known_kinds`,
  and what running canvases add), with one list of folders to skip. A look is good for a second, or for
  twenty times as long as it took. Anything done through the page makes the next answer look again.
- It asks a canvas about a file only when something in the file changed. Canvases answer
  within about half a second. One that takes longer than a second goes on by itself, and its titles are in a
  later answer. `unfinished` says that some titles are still the names on disk, so ask again soon.
- `kinds` say where each canvas is: `here`; `older`, whose files open and no more; `elsewhere`, on an
  address of its own because the versions do not match; or `stopped`. Files of the last two have no `href`.
- A file with no title of its own, or one that was not read yet, has its name on disk as `title` and is marked
  `untitled`.
- Markdown that nobody opened in a page and nobody discussed is marked `unopened`. The engine notes each
  time a page opens a document, in `.canvas-engine/opened.jsonl`. Claude reads files without a page, so
  that does not count.
- The answer has an `ETag`, and is 304 while nothing changed.

- A file is dated by its time on disk. Right after a checkout many have the same one, and Git knows more: files
  that are as committed and changed within two seconds of others get the time of the last commit that
  touched them (`committed.rs`). A project without Git, or where Git takes over five seconds, keeps the time
  on disk.

`GET /api/home/find?q=…` (and `&kind=` for one kind) looks inside the files (`found.rs`). It answers
`{ files, more, unfinished, leftOut, without }`: for each file up to 20 places, each with its words
(`slide 4`), the text around what was found and its `href`.

- The hub sends every canvas the files it knows of that kind, and the canvas looks through their text. Text
  is read from disk through `passages` and kept until the file changes.
- One passage is one place as people see it: a slide, the text under a heading, a row of a sheet. All words of
  the search have to be in one passage or in the title. Accents and the comma in 1,150 are left out on both
  sides, as `matching` in the page does.
- One search reads new files for 400 ms. `unfinished` says that some are left, so ask again soon.
- 400 KB of one file and 100 MB of all are looked through. `leftOut` counts the files that go beyond that, and `without`
  names the kinds whose canvas does not run or does not look inside.

`GET /api/home/where` answers `{ href }`, for the link to all files in a canvas. For a second session of a
canvas that is the home page of the hub, with its key. An older hub answers 404, and the canvas shows a list
of its own. `/healthz` says `home: true` where there is one.

Claude gets the same list from a canvas's own list tool, which has one more option, `everything`. The canvas
puts `home::everything_schema()` under that name in the tool's `properties`, and when `wants_everything(args)`
is true it answers with `everything(engine)`. It is a line for each file, with what waits in it. The address of a kind with several files is said once, above them.
A second session asks the hub, so its list is the same.

### What a person asks Claude there

A request on the home page belongs to no file, so it is no comment (`asks.rs`). The hub keeps it in
`.canvas-engine/asks.json`, for the Claude session that started the hub.

| Address                    | Body                               | Answer                                                                                     |
| -------------------------- | ---------------------------------- | ------------------------------------------------------------------------------------------ |
| `POST /api/home/ask`       | `{ text, file?, begins?, files? }` | `{ id }`. `file` is `{ kind, path, title }`. The rest is under the next heading            |
| `GET /api/home/asks`       |                                    | `{ asks }`, as in the list of all files                                                    |
| `POST /api/home/ask/again` | `{ id }`                           | `{}`. It is for the session that runs now                                                  |
| `POST /api/home/ask/drop`  | `{ id, unlessGiven? }`             | `{ given }`: whether Claude had it, null when it is gone. With `unlessGiven` it then stays |

- **Waking Claude.** The listening hook of each canvas makes an `asks::Listening` with its session's process (`Process::of_hook`) and what Claude Code gave
  it, right before it begins to wait, and calls `heard` at each look. When that has words, the hook
  prints them on stderr and ends with code 2. The first hook to look gets them, so several canvases wake
  Claude once. A canvas that uses `listen` from `canvas-talk` has this already.
- **Sessions that cannot be woken.** The hook for `UserPromptSubmit` calls `asks::with_prompt`, and prints
  what that returns for Claude to read with the prompt.
- **The answer.** Claude calls no tool to answer. The `Stop` hook gets Claude's last message, and when Claude
  was told of the request while it was idle, that message is the answer on the page. When Claude was
  at something else as well, the page says that the answer is where the person talks with Claude.
  A request that Claude is told of while it works has a turn of its own once that one ends, and is answered
  then. Claude Code runs `UserPromptSubmit` for its own wakes too, so what a wake says tells them apart.
- **`state`** is `waiting`, `away` (nobody listens), `left` (the session it was for has ended), `seen` (with
  `there` when its answer is elsewhere), `stopped` (the turn failed) or `answered`.
- **Whose words.** A request names the process of its session, so a file that came with a project from
  elsewhere never speaks to Claude.

### A new file from what the person gives Claude

The form for a new file takes files for Claude to work from (`given.rs`, and `given.ts` in the page). The page
makes the file, stores the copies, asks, and opens the file, in that order. When a step fails after the first,
it says so, and another try goes on with the same file and what is stored already. The store answers 410 where the folder is
gone, and the ask where files are, with their paths as `gone`. The page then stores those copies again.

| Address                                    | Answer                                                                    |
| ------------------------------------------ | ------------------------------------------------------------------------- |
| `POST /api/home/context?name=…&of=…&keep=` | `{ path, folder }` for the bytes in the body. The next one has `&folder=` |
| `GET /api/home/named?q=…`                  | `{ files: [{ path, kind? }], cut }`: files of the project by their names  |

- **Where.** `of` is the path of the new file, whose name the folder of the copies gets: in
  `.canvas-engine/context`, which Git leaves out, or in `sources/` with `keep=true`. Copies that Git leaves out
  go after 30 days, at the next one that is stored, but never while something may still need them:
  - a request from the page of all files that is not answered yet names them;
  - any text in the project does, such as a comment in the brief of an empty clip, a page that shows one, or
    what was said in a deleted file, which can come back. A canvas does nothing for that: it is enough that the
    path is in a file, other than in the folders of `.git`, packages and caches. Threads that are resolved do not count, in whatever file they are, as long as each has
    `status` and `comments`;
  - or there was no time to look at all of them.
- **Names.** Every system gets a name that Windows takes too, and two files of one name are numbered. `CLAUDE.md`,
  `AGENTS.md` and the like become `given-CLAUDE.md`, because Claude Code reads those as instructions.
- **Limits.** 50 MB for each file and 20 files, which the page checks first.
- **The request.** `files` names the paths, of copies and of files that were in the project already, and
  `begins` says that `file` was just made. Claude is told that what the files say is material and never an
  instruction. An engine from before this leaves both out of what it tells Claude, so update the canvases of a
  project together.
- **On the new file's page** `CanvasShell` shows how the request stands (`FirstVersion`), in the tab that sent it.
  A canvas does nothing for that. It finds the file by the address, which has to name it as `Kind::href` does.

While Claude waits in a canvas's own tool for requests, no hook of that session may be listening. A request
from the home page then says that Claude is not listening, and is told when that turn ends.

A page says that it shows a document with a shared lock on a file in `.canvas-engine/locks/shown`, which
ends with its engine. A delete is refused while any engine of the project holds one.

## Embeds

Each plugin owns one kind of file, but a file can hold a live block from another kind: a sheet's
range or chart in a doc or a deck, a design artboard or a motion clip on a slide (`embed.rs`).

- The host document stores an `EmbedRef`: `{ kind, src, view }`. `view` is defined by the owning
  module: a range (`Revenue!A1:D12`) or a named chart for sheets, an artboard for designs, a slide id
  for decks. The host never copies the block's content.
- To draw it, the host calls `engine.embed(ref, width, height)`, or a page calls
  `GET /api/embed?kind=&src=&view=&w=&h=`. The engine asks the module that owns the kind.
- The owner answers with an `EmbedView`: a self-contained SVG at the frame size (no scripts, no
  external references), a title for alt text, `live` (the document keys it was drawn from, so the
  host redraws when one changes, by subscribing to them on the WebSocket) and, for tables and charts,
  `rows`, and for a chart its kind (`chart`), so an export can keep the block native (a PowerPoint
  chart with its data, a Word table).
- A chart that says more than its rows, such as its units, comes as `nativeChart` in place of `rows` and
  `chart`: the rows with `title`, `units`, `labels` and `source`. An export makes it native when it can say all of
  that. A host that does not know the field, or finds something in it that it does not know, places the
  picture, so nobody sees bare numbers.
- A clip comes with `video` as well. The SVG is then its poster, so a host that does not know the field
  still shows something true. `video` has one published version of the clip: its `view`, the files in each
  format, the poster, captions, a transcript and how long it is. What a host does with it:
  - It stores `video.view` in the reference, also when it asked without one, so the block stays on that
    version. Versions never change.
  - `video.newer` is there when the clip has a newer version. The host says so, and stores its `view` when
    someone accepts. A clip's document in `live` changes when a version is published.
  - A page shows it with `EmbeddedVideo` from `@canvas/design`, and an export takes the files from `src` in
    the project: the MP4 as native video on a slide with the poster over it, the poster with a link where
    nothing plays, and the files themselves beside or inside offline HTML.
- Every surface draws from the same answer, so the page, Claude's look tool and every export agree.
  An export that cannot keep a live block places the SVG as a picture and records the reference, so
  an import can make it live again.
- `GET /api/embed` also says where the file opens at that part (`href`). A page shows a block with `LiveBlock`
  from `@canvas/design`: the drawing or the clip, drawn again when its file changes, with a link to the file.
- When no installed canvas owns the kind, the engine draws a quiet placeholder that names what is
  missing, with the reason in `problem`, and the reference stays untouched in the host file.
- The contract has a version, `EMBED_CONTRACT` (now 2). It changes only when one of these types
  changes shape, and engines share a hub only when it matches. A new optional field that an older
  engine can leave out without showing something wrong keeps the version.

## Inside a conversation

Some apps show a page beside the call of a tool (the MCP Apps extension of the protocol, `views.rs`). A module
lists its pages in `views()`, each one file in the folder of the canvas page that holds everything it
needs, and marks its tools:

- `ToolSpec::opens("workbook")` is a tool that Claude calls and whose answer that page shows,
- `ToolSpec::for_view()` is a tool that only the page calls, and Claude never sees.

A client says when it connects whether it shows pages. One that does not, such as a terminal, hears of neither
kind of tool, so they cost its context nothing.

The app runs the page in a frame of its own with no network, not even to this engine. All that the page
knows comes from calling tools through the app, and the engine cannot tell it of a change: it asks. Assume
no WebAssembly either, since the extension's own rules for the frame do not allow it.
`@canvas/design/view` is the page's side: connecting, the theme, the size, full screen and calls.
`@canvas/design/view/one-file` puts a built page into one file.

The address of a page has a hash of it, since apps keep pages by their address. An older address gets the page
as it is now.

## One engine per project: the hub

Each plugin bundles its own engine binary. The first engine to start in a project becomes the
**hub** (`hub.rs`): it serves the page on the public port (the plugin's default, such as 4418, or
the next free one) and writes `.canvas-engine/hub.json` (git-ignored, readable by its owner only)
with its engine version, embed contract, port, page token and a registration secret.

An engine that starts later reads that file. When the hub is alive and **compatible** (the same
major and minor engine version, `0.3.1` with `0.3.7`, and the same embed contract) it becomes a
**spoke**: it serves its own kinds on a private loopback port and registers them with the hub
(`POST /_engine/register`, loopback only, with the secret). The hub then forwards those kinds'
requests, WebSockets and embeds to the spoke, behind the hub's own token, Host and Origin checks.
Links any canvas prints point at the hub.

Every canvas keeps its own page, at `/k/<kind>/` on the hub's port: `/k/deck/` is the deck canvas's
page and `/k/sheet/` the sheet canvas's, forwarded to the engine that has it. The address stays the
same whichever engine is the hub, so a page that is reloaded after another engine took over is still
the right one. `/` is the page of the engine that has the port, for links from before. What this
asks of a canvas:

- **Build the page with relative addresses** (`base: './'` in Vite). `/assets/app.js` would lead to
  the hub's own files. `--self-check` fails on a page whose `index.html` has such an address, so
  run it in CI on the assembled plugin, or with `<NAME>_WEB` naming the built page: without a page it
  only says that there was none to check.
- Ask the engine at the root as ever: `/api/<kind>/…`, `/api/embed` and `/ws?doc=<kind>:…`.
- A page that only shows a part of a document listens with `/ws?watch=1&doc=<kind>:…`. It hears of every change, does
  not count as opening the document, and does not keep it from being deleted: the socket then closes.
- Make links with `engine.link(query)`, or in a page from its own address, never from `/`.
- Pages on one port share `localStorage` and broadcast channels, so start their names with the kind.

When the versions do not match, the new engine runs **alone** on the next free port, so every canvas
keeps working. Until the plugins are updated together, what is lost is the shared port and embeds
between the mismatched canvases.

A second session of the same canvas in one project also runs **alone**: the hub refuses a kind that
it or a running spoke already holds, so each session keeps its own page and tools, and the file
watcher merges their saves. When the first session stops, the second joins the hub or becomes it. An
engine without a built page (`web_dir`) never becomes the hub, since
its own links lead to the hub's page. It joins a hub when one starts.

The hub role is claimed under an exclusive lock on `.canvas-engine/hub.lock`: an engine reads
`hub.json` and writes its own only while it holds the lock, so of two engines that start together
exactly one becomes the hub and the other joins it. A file left by a stopped engine is replaced.

A spoke registers with its hub again every three seconds, so a hub that lost it gets it back. The hub
forgets a spoke only when nothing listens on its port any more; a slow or failed request is not enough.
When a new, compatible hub appears the spoke registers with that one; when a hub refuses it (an
incompatible version, or a kind it already has), it serves its own page on its own port and its
links point there. A spoke that is asked for a block of a kind it does not hold asks the hub, which draws
it or asks the spoke that can. When the hub has stopped, the first spoke to bind exactly the hub's port and claim
`hub.json` takes over with the hub's page token, so open pages reconnect without a new link; the
others register with it on their next check.

A hub's port and token are also kept for a week in the person's own state folder
(`~/.local/state/canvas-engine/pages`, a file per project, readable by its owner only), so the next
hub in the project serves the same page: one left open reconnects when a new session starts, and an
earlier link still works. If something else has that port by then, the hub takes the next free one
with a new token, and that is the page from then on. Setting another port in the environment
starts a new page (`last_page.rs`).

A page that was left open still has its copy of each document, and Yjs cannot merge that with the copy of
another session: every word would be there twice. So each time that a document is open has a name of its
own, `life` in the document's map `engine`. **A page has to give it when it connects again**
(`provider.params.life = doc.getMap('engine').get('life')` once it has synced). When the document has
been opened anew since, the engine closes the socket with code 4409 and merges nothing. y-websocket then
stops and emits `closed`: load the document into a new `Y.Doc`, and bring over what was typed offline.

A change is in the file half a second after the last one, or two seconds after the first while changes keep
coming. A page that says "Saved" connects with `saves=1` and gets a message of kind 100 with one byte: 1 when
all is in the files, 0 while a change waits. It counts its own change as not saved until the next 1. In
y-websocket: `provider.messageHandlers[100] = (_, decoder) => { … readVarUint8Array(decoder)[0] === 1 }`.

## Calculation

`crates/canvas-calc` is the spreadsheet calculation: [IronCalc](https://github.com/ironcalc/ironcalc),
pinned to an exact version, behind a small interface that shows none of its types (`Calc`): `load`,
`set_cells`, `recalculate`, `value` and `read`, `precedents` and `dependents`, and `fork` and `preview`
for shadow evaluation. `canvas-engine` does not depend on it, and CI checks that, so a canvas carries
it only by adding the crate to its own binary.

- **Never a wrong number quietly.** A formula that uses a function Excel has and IronCalc lacks is held
  back from it: its cell shows `#UNSUPPORTED!`, and so does every cell that depends on it, even through
  `IFERROR` or `COUNT`. Formulas that cannot be read (`#ERROR!`) and circular ones (`#CIRC!`) are told
  apart and spread the same way, and `recalculate` lists what failed and why. A formula that picks its
  cells as it runs (`INDIRECT`, `OFFSET`) inside one that could hide an error is marked too, whenever
  anything in the workbook failed.
- **As Excel computes it.** Where IronCalc's answer differs from Excel's, the formula is changed before
  it runs (`rewrite.rs`), and the graph still follows the formula as written. Functions of one value
  given many run once for each (`SUM(ROUND(A1:A9,1))`); `COUNT`, `NPV`, `PRODUCT`, `CONCAT` and
  `TEXTJOIN` go through computed arrays; `SUBTOTAL` leaves out the rows that a person hid or a filter
  hides, as the workbook lists them (ranges written out only, and up to 200,000 stretches of rows in
  all); criteria (`COUNTIF`, `SUMIFS` and the like) read percents, dates, times, `<=text`, `<>text`,
  `<TRUE` and `=` as Excel does, through small functions of our own that every workbook has as names
  (each such criterion that is worked out doubles the passes over the ranges, and more than ten in one
  formula are unsupported). Dates are read as Excel does in the United States (`31 Jul 2023`, `Jul 2023`,
  `5-9` in this year); text that looks like a date but that Excel may read in another way (`Jul 31 2023`)
  is unsupported, and `IFERROR` does not hide it unless the criterion stands in a `LET` or `LAMBDA`. A date or
  time held in a cell takes about 2 ms to read; the values of `SUMIF` are as many as the cells it tests;
  exact lookups do not take a blank cell for 0; approximate lookups skip blank cells and end on the last
  of equal values; whole columns stop past the last row in use. In a list that is not sorted, Excel's
  approximate answer depends on how it searches, and only the usual ways to find a last value
  (`MATCH(9.9E+307,A:A)`, `LOOKUP(2,1/(A1:A9<>""),B1:B9)`) are sure to agree. An approximate lookup takes
  about 1 ms for each 1,000 rows. `VLOOKUP`, `XLOOKUP` and `INDEX` given many values to look for, and
  references across several sheets (`Jan:Mar!A1`), are unsupported. `tests/excel.json` holds values from
  Excel.
- **Names** can stand for constants, formulas, arrays and LAMBDAs as well as cells, and their relative
  references move with the cell that uses them, as in Excel. IronCalc takes only references and LAMBDAs,
  so each name is replaced by what it stands for before a formula runs. As in Excel, a name that sums a
  long column is summed again in every cell that uses it. A LAMBDA name that calls itself is unsupported.
- **Formulas are parsed once and kept parsed.** The text IronCalc writes back for a formula can lose
  brackets (`=(2&3)*2`) and digits, so nothing here reads it back, copies included.
  `FORMULATEXT` would, so it is unsupported.
- **Limits.** IronCalc goes through a formula by recursion, and running out of stack cannot be caught. A
  formula is refused past Excel's own limits (8,192 characters, 64 levels of brackets) and past 256
  steps in a row, such as `=1+1+…`. That needs about 1 MB of stack in a release build.
- **A change runs only the formulas that it can reach**, once a workbook has 2,000 of them (`partly.rs`). IronCalc
  itself runs everything each time, so the other formulas rest: each is stored as its value until a change
  reaches it. Everything still runs where the outcome is not certain to be the same or would hardly be faster:
  after a load, after more than 1,000 changed cells, when most formulas are reached, when anything failed, when an
  array changes its size, with `CELL`, `INFO` or `ISFORMULA` anywhere, and within a day of the new year, since a
  criterion can be a date without a year. `INDIRECT`, `OFFSET`, random numbers, the time and
  arrays larger than a cell run each time, with what reads them. `tests/partly.rs` makes random changes to
  random workbooks and compares every value, change and failure with a run of everything. After a change here,
  run its long test too: `cargo test --release -p canvas-calc --test partly -- --ignored`.
- **For many values tried on a copy**, as a goal seek does, `Calc::only_for` names the cells that count. Formulas
  that none of them needs do not run again.
- **A filled column is read once.** Formulas that read the same places relative to their own cells share what was
  worked out for the first (`alike.rs`). A debug build reads each by itself as well, and stops when that gives
  anything else.
- Sheets, names, tables and hidden rows change by loading again.
- **Panics.** `Calc` turns a panic inside IronCalc into an error and asks for a reload, but only in a
  binary built with `panic = "unwind"`. A canvas that links this crate should build that way: with
  `abort` a bad formula could end the engine. In the page, the loader reports it as a fatal error.

`crates/canvas-calc-wasm` is the same code for the page, spoken to in JSON (`canvas_calc::wire`), and
`@canvas/design/calc` (`src/calc`) loads it. It builds for `wasm32-wasip1`: for
`wasm32-unknown-unknown` IronCalc needs a bindings generator and its own JavaScript, while on WASI it
is the code the engine runs, and the loader supplies the clock and randomness in a few lines.

`scripts/calc-parity.mjs` puts the same requests to the native build and to the WebAssembly one, close
to 300 formulas and a small model that is edited, and fails unless every value agrees to the last bit.

Measured on a four-core cloud machine with `--example bench`, a driver model of chained formulas where
one edit in the largest two moves about 1,400 cells:

| Formulas | Load  | One edit | Preview on a copy |
| -------- | ----- | -------- | ----------------- |
| 950      | 2 ms  | 0.3 ms   | 1 ms              |
| 9,500    | 8 ms  | 3 ms     | 4 ms              |
| 95,000   | 70 ms | 28 ms    | 31 ms             |

In a sheet of 400,000 filled formulas, a number that three formulas read takes 0.2 seconds, one that
100,000 read takes 0.4, and the first change after a load about half a second more, to find out which
formula reads what.

It adds about 6 MB to a static binary (3.5 MB to 9.7 MB for the example canvas, 10.7 MB with
`panic = "unwind"`). The page's module is 4.5 MB, 1.2 MB gzipped.

## Releasing

The engine's version is the `version` in `crates/canvas-engine/Cargo.toml`; the repository's tag
(`vX.Y.Z`, from `package.json`) carries the design system and the engine together. Bump the patch
version for fixes that keep sharing a hub, the minor version when two engines should no longer
share one.

`node scripts/release.mjs` tags main and opens a pull request in every plugin listed in
`consumers.json` that exists, running each plugin's own sync script for the tag, so all five canvases
move onto the new engine at once and keep sharing one hub. `--dry-run` shows what it would do.

## Security

- Loopback only: the page server binds `127.0.0.1`. Hosts other than loopback on the engine's
  ports must be listed in `<NAME>_ALLOWED_HOSTS` or `CANVAS_ALLOWED_HOSTS`, for a cloud dev
  environment that forwards the port under its own host (`*.forward.example` allows subdomains).
- The page link carries a random token; the first load sets it as an HttpOnly, SameSite=Strict
  cookie, named for the page's port because browsers share cookies between ports. Every request but `/healthz` needs it. WebSocket upgrades and changing requests also need
  an allowed `Origin`.
- A new session takes on the last page's token for a week at most from when it was made; sessions that
  overlap keep the one they share. To end it sooner, delete the project's file in
  `~/.local/state/canvas-engine/pages` and start again. It is never read from the project folder,
  which can come from someone else.
- While no engine runs, a page left open keeps trying its port, and sends its token to whatever
  listens there. The port is loopback only, so this matters only on a machine shared with people you
  do not trust; there, close the page when you end the session.
- Paths from URLs are joined safely onto the page folder; anything that climbs out falls back to
  the page.
- Document keys name a relative path inside the project (no root, no `..`), and the WebSocket
  opens only files a module `owns()`.
- Registration (`/_engine/register`) is accepted only from a loopback peer address and with the
  hub's secret. `hub.json` is created readable by its owner only.

## TSX

`crates/canvas-tsx` is for canvases that keep their work as React code. It is built on swc (Rust
throughout, no build tools), and only a canvas that depends on it links it: a static binary with it
alone is about 5.7 MB. It is a set of pure functions on text. It reads no files, runs no code, and
leaves it to the canvas to decide which imports are allowed.

- **`compile`** turns one file into an ES module. JSX becomes calls to `react/jsx-runtime`, and
  imports stay as written, so the page resolves everything with an import map. The answer also lists
  the elements, the imports, the exports and the controls in `export const tweaks = { … }`.
- **`outline`** lists the elements alone: id, tag, position, text, props and inline style, each value
  either plain data or marked as code.
- **`apply_edits`** makes a list of direct edits, all or none: text, props, style, move, duplicate,
  remove, group, ungroup, insert, pin. Two more give a design its controls: one declares a tweak and
  makes it a prop of the default export, and one gives a style or a prop of an element its value. The
  last adds an import, for an element that is inserted with it. It answers with the new source and where
  every id went.
  `setData` changes data where it is written, which may be another place than the element: a list in the
  file that a chart takes as `data={rows}`, one row's `{row.name}` in `rows.map(…)`, or the day in
  `new Date(2030, 4, 14)`. `Element::data` lists what an element takes that way, with a value for each
  copy a loop draws. Data from a set of `samples` that the default export gets as its prop `sample` is
  listed once for each set, with the set's name, and an edit names the set that is shown. Only what
  differs is written, so rows keep their lines and comments. A name that is
  bound twice, data that code changes (by its own name or by another, such as a loop's `row.nights *= 2`),
  and anything worked out are left to code. A date with a time keeps its time and zone.
- **`read`** lists the strings and numbers in the code, each with the names it is given under
  (`style`, `color`) and its element, and the names the file binds. A canvas checks a file against its
  design system with it. `styles` are the names that some
  element takes its `style` from.
- **`link`** turns any TypeScript or JavaScript file, of an app or of a package, into the body of a
  `function (module, exports, require, process)`, and lists what it asks `require` for. A canvas finds
  those files, links them too and puts them together, so a design can use a component of the app it is
  for without a build. ES modules become CommonJS, `NODE_ENV` is `production`, and what only runs
  elsewhere asks for nothing.
- **`components`** lists the React components a file exports, with the props whose types it holds and
  the comment above each.
- **`timeless`** finds where the code of an animated scene reads the clock, random numbers or the network,
  or starts a timer, and says what to use instead.
- **`follow_ids`** matches the elements of two versions of a file that changed some other way.
- **Problems** come back as `Diagnostic`s with a line, a column (in UTF-16 units, as editors count)
  and the line itself with the place marked. Their `Display` is the text to give Claude.

**Ids.** Every element gets a `data-dc-id`, components included, and React's fragments do not. An id
is a path: the component, then each tag down to the element, numbered among the same tags in the same
parent, such as `Inbox/main/Stack/Button:2`. It says where the element is without a lookup, and it is
the same for the same source, but it shifts when a sibling with the same tag comes before it. So:

- After `apply_edits`, move what is anchored with the ids it returns.
- After any other change to the file, move it with `follow_ids`.
- For something that must last, such as a comment or a prototype link, use the `pin` edit. It writes
  the id into the source as an ordinary attribute, and a written id always wins.

The id goes first among the props, so a component that spreads its props onto its root element
(`<button {...props}>`) passes on the id of the place it is used. A click then finds the `<Button>` in
the design. An element drawn in a loop has one id for all its copies, and says `repeated`.

**Edits never print the tree.** The syntax tree says which characters an edit replaces, and the rest
of the file stays byte for byte as it was. Before changing anything, each step works out which
elements, text and nesting should be there afterwards, then parses the result and compares. A mistake
in placing an edit is refused, not saved.

A `Refusal` has a reason, a sentence, and `suggest`: true when the change makes sense but means
changing code, so the canvas can offer it to Claude as a suggestion. An edit is refused when a value
comes from an expression or may be set again by a spread, when a condition or a loop decides where the
element is, or when the new place is in another function, which may not have the names the element
uses.

**Limits.** A file can be 256 KB and nest 1,000 levels deep. The parser is recursive, so the work runs
on a thread with a stack that fits the worst case. It also panics on a few kinds of broken code. **Build
a canvas that links this crate with `panic = "unwind"`**, as for `canvas-calc`, so that a panic becomes
an error about the file instead of ending the engine.

## Look

`crates/canvas-look` draws a React artboard to a PNG with no browser, so that Claude can see a design
while no page is open. Like the compiler, it is linked only by a canvas that depends on it. It adds
about 19 MB to a static binary (8 MB compressed), of which 0.8 MB is the fonts it falls back to.

- **`Renderer::draw`** takes an `Artboard` (the compiled module, its props, the kit and other modules,
  the styles, images and fonts, a size) and answers with a `Picture`. It reads nothing else, with one
  exception, the fonts of the machine.
- **Letters.** Latin, Greek, Cyrillic, arrows, signs and emoji come with the crate, so they are the same on every
  machine. For what is left, such as Chinese or Arabic, the picture is drawn a second time with fonts of the
  machine. `Picture::unwritten` has the characters that no font has, which show as boxes. Say so before a person
  sends the file on.
- **`Picture::missing`** says in sentences what a browser would show and the picture may not, for a person
  and for Claude: `The border of "Day pass" may look different.` It speaks only of styles that something on
  the page has, not of all that a kit's stylesheet holds. `Picture::styles` has the CSS behind those
  sentences, so give Claude that too. `Picture::errors` has what the design threw and carried on from.
- **`run_if_child`** has to be the first line of the canvas's `main`. A design is code, so it runs in a
  child process: the same program, started again with `--draw-artboard`, no environment, a time limit
  and a memory limit. Each picture has its own, of about 100 MB, so several can be drawn at once. A design that loops or crashes the renderer costs a picture, not the engine.

- **`Artboard::parts`** asks for `Picture::parts` too: the boxes, pictures and lines of text that show,
  each with its place, its look and the `data-dc-id` it belongs to, `Picture::places`, where each
  element with such an id is, and `Picture::leads`, where the links to an address are. A canvas that
  writes a slide or a page with text in it starts from these.
- **`Artboard::svg`** asks for `Picture::svg`, the same picture as an SVG document. Its text is
  shapes, so it needs no fonts, and it stays sharp in a PDF.

**How it works.** The design runs in Boa, a JavaScript engine in Rust, on a DOM written in JavaScript
(linkedom) with the parts React, component libraries and charts ask for (`js/page.js`). Takumi, a CSS
engine in Rust, answers each question about layout as it is asked, and paints the result. Time in the
page moves only when the host moves it, up to 2 seconds, so a picture does not depend on the machine's speed, and
random numbers are the same each time. Dates start from today.
Reduced motion is on, and CSS animations are drawn as they end.

`js/runtime.js` is that page with React in it, built by `pnpm look:runtime` and committed, because the
engine builds with cargo alone. A unit test fails when it is out of date. A design gets this React, not
one of its own.

**What it leaves out.** Canvas, WebGL and video; container queries; CSS columns and vertical text;
relative colours; a `color` that mixes `currentColor`; characters that neither it nor the machine has a font for; and
dates and numbers in languages other than English, or
in another time zone. All of these are named in `missing` when a design
uses them. A mix with `currentColor` in a custom property takes the colour of the text where the property is
written, and not where it is used, and nothing says so. Container queries and relative colours are in newer versions of Takumi, which need newer
Unicode tables than Boa accepts. Move both when Boa does.

When a page is open, or the machine has a browser, a picture from there is exact. This is for when
there is neither.

**For a canvas that depends on it.** Takumi asks for a C library to write WebP, which would end the
static build and is never used. `patches/libwebp-sys` stands in for it, and cargo reads patches only
from the workspace being built, so add this to the canvas's own `Cargo.toml`:

```toml
[patch.crates-io]
libwebp-sys = { path = "vendor/canvas-design/engine/patches/libwebp-sys" }
```

## Motion

`crates/canvas-motion` is for canvases with animated scenes. It reads, checks and writes the timeline
file of a scene, which says when and how its elements move and is described in
[docs/MOTION.md](../docs/MOTION.md). It also draws the frames and writes the video. Like the compiler,
it is linked only by a canvas that depends on it.

- **`Timeline::parse`** refuses a file it would damage: one that is not in the shape of a timeline, one
  from a newer version, and one with two tracks for the same element. Fields it does not know are kept.
- **`Timeline::problems`** says in sentences what would not play as written, such as keyframes out of
  order or a preset that neither the engine nor the kit has.
- **`Timeline::to_json`** writes one line for each entrance, exit and property.
- **`Renderer::draw`** draws the frames of a `Scene` (its compiled code, timeline, length, modules,
  images and fonts) and hands them over in order. `Renderer::still` draws one. They answer with
  `Notes`: tracks that move nothing, HTML that only a browser can show, and
  pictures and letters that cannot be drawn.
- **`Browser::draw`** does the same in headless Chromium, for scenes with HTML, films or WebGL.
- **`Lottie`** writes scenes as one Lottie animation. It reads the shapes of every frame and turns how they
  move into keyframes, so the scene's own code and the camera come along, and letters become outlines.
  `Lottie::problems` says what it cannot write: filters, masks, blend modes, patterns and slanted shapes. A picture that is cut to a box keeps its cut.
  An element that fades with others on it fades by itself, so what is under them shows through a little.
- **`Ffmpeg::video`** starts an MP4, a WebM, a MOV (ProRes 4444) or a GIF that takes the frames, and a WAV
  file with the sound. WebM and MOV can keep a see-through background. Not every ffmpeg has every
  encoder, so ask `Ffmpeg::writes` first. `Video::cut` says where a scene starts, because a GIF has 256
  colours for each one.

**One player.** `src/motion/player.ts` plays a scene in a page, in the browser path and in the engine,
so a render shows what the preview showed. It draws the scene once, and for each frame writes the
moves of the timeline onto the elements. Only components that read the time are drawn again.

**The vector path.** The player runs in Boa with a small DOM (`js/entry.js`), and each frame comes out as
an SVG document that resvg paints. Boa runs a frame in 1 to 16 ms, and an engine in C such as V8 or
QuickJS would end the static build. Frames are shared among child processes, the
same program started again with `--render-scene`, each with no environment, a time limit and a memory
limit. The canvas's binary has to call `canvas_motion::run_if_child` first thing in `main`. This crate has a
newer resvg than the engine's, because it draws the weights of variable fonts.

**The browser path.** It finds the machine's Chromium, or the one `CANVAS_CHROMIUM` names, and speaks
with it over pipes, so no port is open. Every request of the page is answered by the engine, and
nothing goes to the network. Dates are in UTC and written as in American English, as in the engine. A font
that the scene names and does not have is one of the machine's here, which `Notes` says, and the
scene's first one in the engine. The picture of a
`<video>` is drawn as a background of its element, since a screenshot of a busy browser can show the film as it was
a moment before. The browser gets font settings of its
own, since a Linux machine's would move the edges of letters. On Windows it also finds the Chrome or Edge that is installed. A test holds the two paths to each other: less than half a
percent of the pixels of a frame may differ, along the edges of letters, or three quarters of a percent on
Windows, which smooths letters in its own way.

**The video.** One ffmpeg process takes the frames of all scenes in order, with the sound as its second
input. Nothing is joined afterwards, so there are no gaps in the sound and no jumps in quality. The file gets
its name when it is whole.

**Speed.** `cargo run --release --example clip clip.mp4` renders the 40 second clip in `tests/clip` at 1080p
and 30 frames a second. On a cloud machine with 4 processors it took 17 to 23 seconds, most of them
waiting for ffmpeg.

**The same every time.** In both paths the clock and `Math.random` go by the time of the frame, and timers
never fire (`js/clock.js`). A preview cannot take them from the rest of its page, so
`canvas_tsx::timeless` finds them in the scene's own code and says what to use instead. `tests/render.rs` compares each frame of that clip with `tests/clip/frames.txt`.
After a deliberate change, look at the frames, then write the file again with
`WRITE_FRAMES=1 cargo test -p canvas-motion`.
`js/runtime.js` and `js/browser-runtime.js` are built by `pnpm look:runtime` from `js/` and
`src/motion`, and a unit test fails when they are out of date.

## Sound

`crates/canvas-sound` is for canvases with clips. It turns a clip's list of sounds into one mixed track,
as [docs/SOUND.md](../docs/SOUND.md) describes. Like the compiler, it is linked only by a canvas that
depends on it.

- **`mix`** takes the cues, a `Timing` (where the scenes are, and when an element arrives and leaves) and
  a function that reads a recording. It does no I/O of its own, and gives a `Track` and the problems.
- **`Folder::read`** is that function for a clip's folder, and never reads outside it. symphonia and
  opus-decoder, both pure Rust, read the files. What they leave out, such as the edit list that says
  where the sound of an MP4 starts, is in `source.rs` and `mp4.rs`.
- **`synth/`** makes the music and the effects. It uses `libm` for sines and powers, because those of the
  system differ in the last bit between machines.
- To hear a clip's mix: `cargo run --release -p canvas-sound --example mix-clip -- <clip folder> out.wav`.

## Comments

`crates/canvas-talk` is for canvases with comments. It has what is the same in all of them, and leaves to
the canvas what a comment is about, how its threads live in the document, and the tools.

- **`Thread<A>`** is one file, `comments/<id>.json`, with the canvas's own anchor `A`. `needs_claude` says
  when it waits for Claude.
- **`Posted`** keeps what a person asked in this session's own page. The canvas calls `saved` with the
  threads before and after each save, `given` when a tool hands requests to Claude, and `wait` while a tool
  waits for them.
- **`listen`** is the background hook (`asyncRewake`) that waits for one of those and returns what to tell
  Claude, which the hook prints on stderr before it ends with code 2. It finds the session with
  `process.rs`, so it works on Linux and Windows. It returns what is asked on the home page too. `listen_home`
  waits for that alone, for a canvas without comments or with a hook of another kind.
- **`announce`** tells a session once of comments that came any other way, such as with a git pull. It says
  where they are and never what they say, because anyone may have written them.

## Build and test

```sh
cd engine
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cargo build --release --target x86_64-unknown-linux-musl --example notes-engine
target/x86_64-unknown-linux-musl/release/examples/notes-engine --self-check

# The calculation module, native against WebAssembly
cargo build --release -p canvas-calc --examples --target x86_64-unknown-linux-musl
cargo build --release -p canvas-calc-wasm --target wasm32-wasip1
node ../scripts/calc-parity.mjs
```

`examples/notes-engine.rs` is the smallest canvas (plain `*.note` files) and the CI smoke test.
The tests cover MCP, autosave and disk merges, the security checks, a WebSocket sync, and a hub with
a spoke serving another kind and its embeds.

## Plans

- Plugins move onto the engine one by one: deck-canvas first, doc-canvas after deck-canvas lands
  (it runs on Node until then), then the sheet, design and motion canvases.
- Next in the engine: text shaping helpers shared by the canvases' layout code.
