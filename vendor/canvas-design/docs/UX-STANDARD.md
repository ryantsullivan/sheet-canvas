# The UX standard for every canvas

What a person should find in every canvas plugin: docs, decks, sheets, dashboards, designs and motion. Someone who
knows one canvas should know the next one, and none of them should feel like a developer's tool.

[PRINCIPLES.md](PRINCIPLES.md) says how a canvas feels, and wins where the two disagree. This file says
what each part of the screen does. [UX-REVIEW.md](UX-REVIEW.md) says how a canvas is checked against it
before it is called done. A plugin's own docs point here and add only what is special to its content.

Each rule has an id, so that a review can name it. **Must** rules have to hold for a canvas to pass.
**Should** rules hold unless the review writes down why not. "The file" means the document, deck,
workbook, design or scene. "The content" means what is in it. Keys are written as in `Kbd`: `Mod` is
Command on a Mac and Control elsewhere.

## The five tests

When a case is not covered below, these decide it.

1. **Would someone who has never seen a canvas know what to do next?** Without a guide, a tour or a
   command to learn.
2. **Does it work the way the best-known editor of its kind works?** People bring habits with them. Use
   the same gesture, key and place unless there is a reason a person would thank us for.
3. **Is the thing they need beside the thing they are looking at?** Not in a far corner, and not only
   in a menu.
4. **Can they always get back?** Undo, Escape, and nothing lost.
5. **Is anything on the screen the browser's own, unfinished, or explained in our words instead of
   theirs?** Then it is not done.

## Home: all files (H)

- **H1 Must.** The link before the file's title in the top bar says "All files" and opens one page of every
  file in the project, of every kind, last changed first. The kind of the canvas it was opened from is one
  press away, and an address can show one kind alone. Each file has a picture of its content, its title, its
  kind, its size in the content's own words ("7 slides") and when it changed.
- **H2 Must.** A new file starts there from its title and its kind, and opens at once. Only kinds that can be
  made now are offered. A new file never takes the place of another.
- **H3 Must.** An empty project says so in one sentence and offers both ways to begin: a title, or asking
  the AI.
- **H4 Must.** A file that cannot be read is listed, and says why in plain words. It never breaks the page.
- **H5 Must.** The browser tab has the file's title and the plugin's icon.
- **H7 Must.** A file is renamed, duplicated and deleted there, from its menu and with the keys, wherever it
  is listed. Undo brings a deleted one back, and the title that a renamed one had, and
  takes a copy back. Redo does them again. A deleted one is also in
  the Deleted list, which says when the file was never committed.
- **H8 Must.** A file whose canvas is not running is still listed by name, with what it takes to open it. It
  never has a link that leads nowhere, and with the whole page cut off a press on a file says so.
- **H9 Must.** Files that people did not make to be read here, such as Markdown that was never opened in its
  canvas, are behind one quiet line. Search finds them too. Where there is nothing else to show, the line is open.
  Where they cannot be opened either, as their canvas is not here, the project counts as empty (H3).
- **H11 Must.** Search looks for the title, and for the words inside the files of every kind. What it finds
  inside is under the files found by title, with the place ("slide 4", "Costs, row 12"), the words around it,
  and the words that were typed in bold. A press opens the file at that place, Enter the first that was found,
  and Down goes to it. Accents make no difference, and neither does the comma in 1,150. It says when it is
  still looking and when a kind cannot be looked into.
- **H12 Must.** Search that has the focus and no words yet offers the files that this person opened last, and
  so does the command menu of every canvas, before its commands. The AI reading a file does not count as
  opening it.
- **H13 Must.** A file's menu says where it is used: each file that has a live block of it, has a copy from it or
  links to it, with the place, which opens there. It is read from the files each time. What could not be
  looked into is said, and never counts as "not used".
- **H14 Must.** Deleting a file that others use asks first, names them, and says what they lose. The button
  that keeps the file has the focus. A file that nothing uses goes at once, with undo.
- **H15 Should.** A file is placed in another from its menu, as a live block: what to show, with its picture, and
  which file. That file then opens at the new block. Only files that can hold it are offered.
- **H16 Must.** "Ask AI" is in the header there, in a file's menu and on Alt+A, which asks
  about the file that has the focus. A request shows where it
  stands and then its answer in the same place, under the header, as C2 says. When the AI is not listening, the
  request is kept, can be copied, and can be taken back with its words. Words that were not sent are never lost.
- **H17 Must.** What waits for the person is one line at the top, "Waiting for you: 3 suggestions and 1 answer",
  over every file. It opens on the files, each with its own count, and a file opens from there. With
  nothing waiting there is no line.
- **H18 Must.** The form for a new file takes files for the AI to work from: dropped in it, chosen, or named
  where they are in the project. The button then starts the file and asks the AI for a first version. It says
  beforehand where the copies go and which types Claude Code cannot read. A drop elsewhere on the page keeps its
  own meaning, and the page says which is which. After a failure everything that was given is still there, and
  the new file's page says how the AI stands.
- **H6 Should.** The list keeps itself up to date while it is open, since the AI may be making files.
- **H10 Should.** The page shows within a second with 5,000 files.

## First versions (D)

Everything a canvas can make is first drafted by the AI, and that draft is 90%
of the way there. A person can still make all of it from nothing, with every tool the canvas has.

D2 to D6 and D8 hold from now on. D1 and D7 are not built yet, and a review marks them "does not apply" until then.

- **D1 Must.** New asks first what the person needs, and takes the files to work from beside it. Its main button has
  the AI draft the file. Starting blank is beside it, always in sight, and one press.
- **D2 Must.** The first version is a finished piece of work: complete, in the brand's look, checked by the AI as it
  will be seen, and ready to use but for what only the person can know. It is never an outline or a layout with
  sample words, unless that was asked for.
- **D3 Must.** What the AI does not know, it does not make up. It leaves a marked gap that says what goes there, and
  names the gaps in its answer. Few gaps are better than many questions before it starts.
- **D4 Must.** The AI can make everything that a person can make by hand in that canvas. What it cannot make is a gap
  in the canvas, and is written in its plan.
- **D5 Must.** Making by hand keeps its full depth. No tool is taken away, hidden or made worse because the AI can do
  the same.
- **D6 Must.** The small changes that finish a draft are the quickest ones in the canvas: words, a number, a color, the
  order, taking a thing out. Each is made where the thing stands, in at most two steps.
- **D8 Must.** A draft does not look or read as if a machine had filled it in. The plain look (L8 to L11) and the short
  words (X10 and X11) hold for what the AI makes too: no small line in capitals over each heading, no dots between words,
  no "01" and "02", no stripe along a card, no glow, and no tile for a number that nobody acts on. The brand's own look
  and what the person asked for come first.
- **D7 Must.** Each canvas counts what was kept of its first versions, as below. The goal is 90%.

### How to count what was kept

**Kept** is the share of the first version that is still there, unchanged, when the file is put to use. Every canvas
counts it like this:

1. **The first version** is the file as it stood when the AI had answered the request that began it.
2. **Put to use** is the first of these that happens after it: the file is exported, presented or marked Approved.
   Without any of them, it is the file as it stands seven days after its last change.
3. **Cut the first version into its pieces**, as the table says. Each piece counts the same, 1 at most.
4. **Words** count for the share of them that are still there in the same order.
5. **What the table names beside the words** counts 1 when it is as it was, and 0 when it is not. A piece that has both
   counts the lower of the two, and one that is gone counts 0. A change that the table does not name, such as the
   typeface of a paragraph, is no change.
6. **Kept** is the sum over the pieces, divided by how many the first version had.
7. **Added** is said beside it: the share of the pieces in the file put to use that were not in the first version. A
   draft of three slides out of ten can be kept whole, and only this number shows that it was not nearly done.

| Kind      | Its pieces                                                                                             | What has to stay the same, beside the words                             |
| --------- | ------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------- |
| Document  | Paragraphs, headings, list items, table rows, pictures, diagrams, live blocks                          | The picture, the diagram's source, or what the live block shows         |
| Deck      | Everything placed on a slide, and the speaker notes of each slide                                      | Its data or picture, its place on the slide, its size and its color     |
| Workbook  | Cells with a formula or something typed, charts, tables, rules. A formula filled down or across is one | The formula, the value, or what a chart shows and of which cells        |
| Dashboard | Tiles, charts, tables, filters, and text on it                                                         | What it measures, how it is drawn, its filters, its place and size      |
| Design    | The elements of each artboard that show something or can be pressed, and the cards of a board          | Its component, place, size, color and state                             |
| Clip      | Everything in each scene, each movement, and each sound or spoken line                                 | Its look and place, and when it starts and ends, to a tenth of a second |

What counts, and what does not:

- **It does not matter who made the change.** A change that the person asked the AI for says as much about the draft as
  one made by hand.
- **Filling in a marked gap (D3) is no change.** Neither is a value that only follows from another one, a new number
  from a source that was refreshed, or a piece that moved because something before it was added or taken out.
- **A new order** of slides, sections, sheets or scenes is one change, however many things moved with it. The same goes
  for a new kit, theme or color that changes the whole file. One change counts as one piece that was not kept.
- **A nudge** that ends within 1% of the slide's, artboard's or frame's width from where the piece was is no change.
- **A draft that was thrown away** counts 0: deleted, taken back, or asked for again from the start.
- **A file nobody has opened** since the draft is not counted. Kept is about work that was used.
- **A file begun blank, or from a template or another file, is not counted.** Neither is one of fewer than five pieces.

The number for a canvas is the median of its last 20 counted files, and the goal is met when both hold: kept is 90% or
more, and added is 10% or less. Fewer than 20 is said with how many there were. The numbers are kept on the person's own
machine, with no words of the file, and nothing is sent anywhere. They are for making the canvas better: the page never
shows them as a grade.

## First minutes (F)

- **F1 Must.** A new file never opens on a blank page with nothing to do. It shows two to four ways to go
  on, beside the content, as buttons that do the thing. One of them asks the AI. Where there is nothing
  yet to attach a question to, a sentence says how to ask the AI in the chat instead.
- **F2 Must.** The offer leaves by itself once the person has started, and can be closed. It never comes
  back for that file.
- **F3 Must.** The first useful change takes one press or typing where the cursor already is.
- **F4 Must.** No tour, no welcome dialog, and nothing between the person and their file.
- **F5 Should.** The things people meet first teach the rest: tooltips and menus show keys, and empty
  places say what goes there.

## Top bar (T)

- **T1 Must.** The bar is `CanvasBar`, so the order, looks and names are the same in every canvas. On the left:
  the way to all files, the title, and where the file stands once it is no draft. On the right: Insert, undo, redo,
  one place that is the canvas's own, AI, Review, View, Present (where the file is presented), Export, and
  last whether work is saved.
  Each canvas calls `barProblems` in a browser test, and `pnpm suite` compares all of them (`docs/PLUGIN.md`).
- **T2 Must.** The title is renamed where it stands: press it, type, Enter. Escape or an empty title leaves
  it as it was, and undo takes a new title back.
- **T3 Must.** Buttons have an icon. The two or three used most also have a word, the rest a tooltip with
  their name and key.
- **T4 Must.** A button does its most likely thing at once. Other ways are in a menu beside it, as one
  split button, never in front of it. Export has no likely one, since people come for different formats, so it
  opens its menu.
- **T5 Must.** Insert shows what things look like: icons, and shapes or layouts as a grid of pictures.
- **T6 Must.** Export names formats in people's words, says what became of the file, and says how to get
  to it.
- **T7 Must.** "Saved" is only said when it is true.
- **T8 Must.** The bar stays short: at most about eight controls. Settings for how the canvas is shown (theme,
  width, guides, rulers) are in one View menu, where a canvas has more than one, and never buttons of
  their own. The View menu of every canvas ends with the theme, the command menu and the keyboard shortcuts. The
  theme is one choice for all canvases and the page of all files.
- **T10 Must.** The AI menu has asking the AI, undoing its last change, how its changes land (Auto, Always
  suggest, Edit directly), and whether it is listening. How it stands is never only a color.
- **T11 Must.** Review shows how many suggestions and comments are open, and a press opens them. The menu beside it
  goes through them, settles them, and says where the file stands (Draft, In review, Approved) where the canvas
  keeps that.
- **T9 Must.** Insert is the first control on the right. A file from another app that becomes a file of its own
  is brought in on the home page. One whose content goes into the open file is brought in from Insert.
  Export is a button of its own, and never hidden in Insert or a More menu while there is room for it.

## Selection and the floating toolbar (S)

- **S1 Must.** Hover shows an outline of what a press would select. A press selects it, and Shift with a
  press adds to it. The selection is drawn in `--selection-mark` in both themes, since the content
  may be light or dark in either, with white handles where it can be resized. Selected text and cells may
  follow the best-known editor of their kind.
- **S2 Must.** What is selected has a toolbar beside it with the few changes people make most, at most
  about eight, then a separator, Comment, and Ask AI last in the AI's color. A More button holds the rest.
- **S3 Must.** The toolbar sits above the selection, below it when there is no room, and inside the view
  when neither fits. It never covers what is selected, nor words beside it, if it can help it, never leaves the
  window, and hides while the selection is out of sight or being dragged.
- **S4 Must.** Pressing a button on it keeps the selection and the keys with the content, so that Delete
  and the arrow keys go on working.
- **S5 Must.** It shows how the selection is now: bold is pressed, the size is the size, the colour is the
  colour. Mixed values say so.
- **S6 Must.** Double-click, Enter, or simply typing edits what is selected, whichever the best-known
  editor of that kind does. Text is typed in place, looking exactly as it will look. A press
  on something else while typing keeps the words and goes to that thing at once.
- **S7 Must.** Escape backs out one step: from typing to the selection, from the selection to nothing. In
  the content it keeps the words typed so far, and undo takes them back. In a small field beside the
  content, such as a title or a number, it leaves the value as it was. In a comment or a reply it leaves the
  field and the words wait there: only Cancel throws them away.
- **S8 Must.** Copy, cut, paste, duplicate, undo and redo work on everything that can be selected, with the
  usual keys. Pasting from other apps gives clean content.
- **S9 Should.** Dragging snaps to what is nearby with quiet guides, and a key held down turns it off.

## Right-click (R)

- **R1 Must.** A right-click works everywhere. It selects what is under the pointer, unless that is already
  part of the selection, and opens a menu of what can be done to it.
- **R2 Must.** Each of these has its own menu: one thing, several things, the empty content, each item in
  the left rail, cells and rows, a comment, a suggestion. Anywhere else has the page's menu: undo, redo,
  new, comment, Ask AI, command menu, keyboard shortcuts.
- **R3 Must.** Menus hold the same commands as the rest of the canvas, with the same names, icons and keys.
  The order is: cut, copy, paste, duplicate; edit; what is special to the thing; comment and Ask AI;
  delete last.
- **R4 Must.** Where words are being typed or picked, and on links, the browser's own menu stays, because
  it has spelling and paste. A document is words throughout, so there the canvas's menu opens in the text
  too, with cut, copy and paste in it, and Shift with a right-click opens the browser's.
- **R5 Must.** Shift with F10 and the Menu key open the same menu, and a long press does on touch. Closing
  it gives the keys back to where they were.

## Menus, lists and controls (M)

- **M1 Must.** Nothing a person sees is the browser's own drawing: no plain select, checkbox, radio, range,
  colour field, file field, `alert`, `confirm`, `prompt` or `title` tooltip. The element underneath may
  be native, and often should be.
- **M2 Must.** Menus have an icon beside each action where most have one, a tick on the chosen value, keys on
  the right, and headings or hairlines between groups. More than about twelve items is too many: group them
  in a submenu. Submenus go one level deep. What would need a second level, or a list that grows with the data, is a
  list with a search field (`matching`) or belongs in the right panel.
- **M3 Must.** What cannot be done now is dimmed where people would look for it, and left out of a
  right-click menu when it makes no sense for that thing.
- **M4 Must.** A click outside closes a menu and does nothing else. Opening one never moves the page.
- **M5 Must.** A colour is a swatch with its name. The brand's own colours come first, and one that has two
  names shows once.
- **M6 Must.** A number can be typed, stepped with the arrow keys, and shows its unit.
- **M7 Must.** In a list that opens things, the whole row takes the press, and it looks as if it does before the pointer
  is on it: a picture, a title in the strong color, or a chevron. Buttons inside a row keep their own press.
- **M8 Must.** Nothing moves or changes size because the pointer is on it. What appears on hover has its room already,
  and appears with the keys too.
- **M9 Must.** A list that stands beside other things shows its first few and then "Show 12 more", with the number. A
  page or rail that is the list itself goes on as it is scrolled.
- **M10 Must.** No dialog opens another one. A dialog that needs a second step takes that step in its own place.

## Side panel and rails (P)

- **P1 Must.** The left rail is for finding the way: outline, slides, sheets, layers. The right one is for
  what is selected, and for comments and suggestions. A file made from a source of its own, such as a dashboard from metrics and
  fields, lists that source on the left too, under the pages: people find things there and drag them in. It can be
  folded away, each thing in it can also be placed from Insert or with the keys, and its settings open on the right.
- **P2 Must.** The panel follows the selection, and says something useful when nothing is selected.
- **P3 Must.** Controls are grouped under short headings, with labels lined up, one row for each property,
  and things that belong together on the same row. The toolbar has the common few, the panel has them all.
- **P4 Must.** A value that comes from the layout or the brand says so ("Set by the layout") with what it
  comes to, and can be put back to that.
- **P5 Must.** Changes show in the content as they are made. There is no Apply button. One drag is one undo.
- **P6 Must.** Adding the next thing (slide, sheet, artboard) is always in reach in the left rail, and it
  comes after the open one.
- **P7 Must.** Items in the left rail are reordered by dragging and by keys, and renamed in place where they
  have names.
- **P8 Must.** The right side is one place that shows one thing at a time. A view that needs it (review, a
  check, an explanation, a what-if) takes the place of what is there, at the same width, with the same
  heading and close button, and closing it brings back what was there before. Two panels never stand side
  by side.
- **P9 Should.** The address holds what is open: the file, the slide or sheet, the tab and the filter. Reload, Back and
  a link in a comment come back to it. Words being searched for, and what is selected, are not part of it.

## Commands and keys (K)

- **K1 Must.** `Mod-K` opens the command menu. It holds every action, finds it by other words people use,
  puts the best match first, and shows its key. It also finds every file of the project, of every kind, by
  its title and by the words inside, and offers the ones opened last.
- **K2 Must.** `Mod-/` opens a sheet of every key, made from the same list that runs them.
- **K3 Must.** Every action works from the keyboard, including moving, resizing, reordering, and going
  between the content, the toolbar and the panel.
- **K4 Must.** These keys mean the same in every canvas:

  | Keys                      | Action                        |
  | ------------------------- | ----------------------------- |
  | `Mod-Z`, `Mod-Shift-Z`    | Undo, redo                    |
  | `Mod-X`, `Mod-C`, `Mod-V` | Cut, copy, paste              |
  | `Mod-K`                   | Command menu                  |
  | `Mod-/`                   | Keyboard shortcuts            |
  | `Alt-M`                   | Comment on what is selected   |
  | `Alt-A`                   | Ask AI about what is selected |
  | `Alt-Z`                   | Undo the AI's last change     |
  | `Mod-Alt-R`               | Suggestions and comments      |
  | `Mod-Alt-.`, `Mod-Alt-,`  | Next, previous suggestion     |
  | `Mod-Alt-Enter`           | Accept the suggestion         |
  | `Mod-Alt-Backspace`       | Reject the suggestion         |
  | `Mod-Enter`               | Post, while writing a comment |
  | `Shift-F10`               | The right-click menu          |
  | `Escape`                  | Back one step                 |

  Where the best-known editor of a kind uses one of them for something its users could not do without,
  the canvas follows that editor and its review says so. A text editor, for one, adds a link with `Mod-K`
  while words are picked. In a
  design canvas `Alt-A` lines things up on the left, and Ask AI takes `Alt-Shift-A`. Wherever an
  editor's own key wins, the tooltip, the menus and the keyboard shortcuts show the key that works there.

- **K5 Must.** Keys work on every keyboard layout, and never stop a letter from being typed.

## The AI in the canvas (C)

- **C1 Must.** The AI is asked from where the person is: the toolbar, the right-click menu, a comment, the
  command menu, an empty file. The question takes along what is selected, and shows that it does.
- **C2 Must.** After asking, the person sees at once that it was sent, then that the AI is working, then the
  answer, in the same place. If the AI is not listening, it says so, and what to do.
- **C3 Must.** While the AI works, what it is on has an outline in the AI's color or wash, and the status bar says what
  it is doing in a few words. Both hold still: the words change as the work goes on, and nothing pulses. The page never scrolls, opens or takes the keys because of the AI.
- **C4 Must.** New content arrives as it is made, piece by piece. Changes to finished content arrive as
  suggestions.
- **C5 Must.** A suggestion shows before and after in the content itself, with one plain reason, and Accept
  and Reject, in that order in every canvas. With several, the review bar counts them, goes through them, and settles them all,
  and it stands in the middle of the room that an open panel leaves. A suggestion that can no longer be accepted says why
  and turns Accept off, and Reject still works.
- **C6 Must.** The AI's direct changes have their own undo, which takes back one request, and never mixes
  with the person's.
- **C7 Must.** Comments look and work the same in every canvas: the shared thread card, replies, resolve and
  reopen. A mark on the content shows where each belongs, and pressing one shows the other.
- **C8 Must.** The AI has one color of its own, plum (`--color-claude`), which nothing else has, and it is always there with
  the word "AI", since some people cannot tell plum from blue. No canvas types that color as a number, or gives the
  AI a mark of its own.
- **C10 Must.** The sparkle belongs to asking the AI, and stands beside "Ask AI" wherever that is offered: on buttons, with
  or without the words, in menus, over a new question, and on the AI's button in the top bar. The button that sends what
  was typed goes without, since the box it is in was opened from one. The sparkle means nothing else: it is never on
  the AI's comments or name, a tag, a status or a setting, where the word "AI" is enough.
- **C9 Must.** The AI's status is on the left of the status bar in every canvas, and only while the AI is at
  work. Its name tag on the content stays inside the view: at an edge it moves to the other side of what it
  marks, and it never covers the words the AI is changing.

## Empty, loading and error states (E)

- **E1 Must.** Every list, panel and view has a designed empty state: what goes here and how to add the
  first one, in one or two sentences.
- **E2 Must.** Loading shows the shape of what is coming, and only if it takes longer than about a third of
  a second. Nothing jumps when it arrives, and nothing flashes in the wrong font or theme.
- **E3 Must.** An error says what happened, what is safe, and what to do, beside the thing it is about. It
  has no codes, ids, paths of the program or stack traces.
- **E4 Must.** When the engine stops, the work stays on the page, says so, and syncs when it is back.
  Nothing typed is ever lost, also not when the page is closed or reloaded in the middle of a word.
  While the engine is away, the browser asks before it closes the page on them. Never say Saved while there
  are words that are not.
- **E5 Must.** Deleting needs no question when undo brings it back. A question is only for what cannot be
  undone, and its buttons name the action.
- **E6 Must.** Long titles, huge files, no content, odd characters and right-to-left text do not break
  anything.
- **E7 Must.** Nothing shows in the browser's console in normal use.
- **E8 Must.** An old or wrong link opens a designed page that says the file is not there, and leads to all
  files. It is never a bare line of text or the browser's own error.

## Look (L)

- **L1 Must.** Every colour, size, space, radius, shadow and duration is a token. Light and dark both look
  designed, not inverted. The content keeps its own colours in both.
- **L2 Must.** Things line up: one left edge in a panel, one height in a row, icons centred with their words. Space says
  what belongs together: things of one group stand close, groups stand further apart, evenly, and a control stands right
  beside what it changes.
- **L3 Must.** Every control has a rest, hover, pressed, focused, chosen and disabled look, and they can be
  told apart in both themes.
- **L4 Must.** The content is the brightest and largest thing on the screen. It opens fitted to the window.
- **L5 Must.** All icons are from `@canvas/design/icons`. The same icon always means the same thing.
- **L6 Should.** At first sight it could be a product people pay for. If a part looks like a form or a
  settings page, it is not finished.
- **L7 Must.** The colours a canvas offers by default for content, such as those of charts, shapes and tags,
  stay clear of the AI's color, so that nothing in the content looks like the AI's mark. A brand's own
  colours are left as they are.
- **L8 Must.** Nothing is there only to decorate: no glow, no gradient, no pulsing dot, no ornament. A gradient is for a
  color picker, for what fades at the edge of a scrolled area, for controls over a picture, and for the person's own
  content.
- **L9 Must.** Color and badges mark what someone should notice. How things usually are has neither: "Saved" is plain
  words, and a draft has no label (T1). If most rows of a list would have the same badge, none has it.
- **L10 Must.** Space separates before a line does. A box with a border has no other box with a border in it, except a
  field or a control, and no card has a colored stripe along one side.
- **L11 Must.** A view has at most one main button, and it is the filled one. The bars have none, since the content is the
  main thing there (L4). An open menu or dialog counts as a view of its own.
- **L12 Must.** The monospace typeface is for what a machine reads: code, formulas, addresses and ids. No words are set in
  capitals only, or with their letters spaced out.

## Windows and touch (W)

- **W1 Must.** It works in a desktop window from 1440 down to 720 pixels wide, as beside a terminal. Phones
  and tablets are not a goal: no canvas adds a layout for them or is checked on one. Nothing is cut off or overlaps, and the page
  never scrolls sideways (the content may, inside its own area).
- **W2 Must.** As the window narrows, words leave the buttons before buttons leave the bar, then the right
  rail becomes a panel over the content, then the left one. What leaves the bar is still in a menu.
  Only one panel is open at a time, and Escape or a press beside it closes it. The press also does what it
  is for, and in a field the first Escape leaves the field.
- **W3 Must.** At 200% zoom everything still works, and at 400% it can still be read and commented on.
- **W4 Should.** On a laptop with a touch screen, press, long press, drag and pinch do what people expect,
  and targets are at least 24 pixels.
- **W5 Must.** The bar folds in this order: the words on buttons, then the canvas's own views and redo into a
  More menu, then the title gets shorter and "Saved" becomes a dot with its words in a tooltip, and last Export
  into the More menu. The title, Insert, undo, AI, Review and what the file is for never leave the bar.
  `CanvasBar` does this by what fits, not by the width of the window.

## Motion and speed (V)

- **V1 Must.** Motion follows [the principles](PRINCIPLES.md#7-reduced-motion): short, from the tokens, only
  to explain a change, and gone under reduced motion.
- **V2 Must.** A press shows something within 100 ms. Typing and dragging keep up with the hand in a file of
  realistic size.
- **V3 Should.** A file of realistic size can be read within a second of opening its link and edited within
  two, on a normal laptop.

## Accessibility (A)

- **A1 Must.** WCAG 2.2 AA. The axe check runs over every view, menu, dialog and state, in both themes, and
  finds nothing.
- **A2 Must.** Focus is always visible, never lost and never trapped. After an action it goes where the
  person would go on.
- **A3 Must.** The content can be read by a screen reader in a sensible order, each thing with a name in the
  person's words. Changes that matter are announced once, politely.
- **A4 Must.** Colour is never the only sign, and forced colours keep outlines, ticks and the selection.

## Words (X)

- **X1 Must.** Copy follows [the principles](PRINCIPLES.md#2-plain-copy): plain, calm, sentence case, no
  exclamation marks.
- **X2 Must.** People's words, not ours. Never on the page: engine, MCP, tool, sync conflict, element id,
  schema, token, null. Say "The canvas has stopped" and not "The engine is not answering".
- **X3 Must.** One thing has one name, everywhere: in the canvas, the README, the commands and what the AI
  says. The shared names are Comment, Ask AI, Suggestion, Accept, Reject, Resolve, Insert, Export,
  Command menu, Keyboard shortcuts.
- **X8 Must.** The assistant is called "AI": **AI** as a name (the menu, the author of a comment or a suggestion),
  **Ask AI** on a button, and **the AI** in a sentence. "Claude" is never on the page, in a file that is exported or in
  the README. "Claude Code" keeps its name wherever the app is meant: "Send Claude Code any message", "Paste it in Claude
  Code". The words come from `src/ai.ts` (`AI`, `THE_AI`, `AI_COMMANDS`) and `ai.rs`, never typed anew, so that they
  can change again in one place.
- **X9 Must.** A comment asks the AI with `@ai` (`asksAi`). `@claude` goes on working without being offered anywhere,
  and what is stored keeps its form: `kind: "claude"`, `toClaude`, and authors named "Claude" in older files, which the
  page shows as "AI" (`authorName`). Names in code, such as `ClaudeStatus` and `dc-claude-working`, stay too.
- **X4 Must.** Buttons say what they do. "OK", "Submit" and "Confirm" say nothing.
- **X10 Must.** Words that a person can do without are left out. A button or a heading that is clear has no line of
  explanation under it. What only some people want to know goes in a tooltip. What stays on the page is what could not be
  guessed: why something is off or went wrong (E3), what cannot be undone, and what goes where with their files.
- **X11 Must.** Headings are literal and say what is below them, with no wordplay. Things are counted 1, 2, 3, never 01, 02.
  Words are not strung together with dots: "Resolved, with Ada", "5 min ago, edited", or space between two values. Only
  in words quoted from a file does a dot stand where a line or a cell ended.
- **X5 Must.** The README follows [the shared template](README-TEMPLATE.md): the same sections, order, headings
  and pictures in every canvas.
- **X6 Must.** The same moment has the same words in every canvas. Only the word for the file changes
  ("deck", "workbook"):

  | Moment                 | Words                                                                                                                  |
  | ---------------------- | ---------------------------------------------------------------------------------------------------------------------- |
  | The engine stopped     | The canvas has stopped. Your deck stays here, and is saved once it is back.                                            |
  | A wrong or old link    | This deck is not here. It may have been renamed, moved or deleted.                                                     |
  | The way on from there  | All decks                                                                                                              |
  | A project with none    | There are no decks in this project yet. Give one a title to begin, or ask the AI to make one.                          |
  | A question was sent    | Waiting for the AI.                                                                                                    |
  | The box for a question | Ask a question or describe a change (`ASK_CLAUDE`), and the button says Ask AI                                         |
  | The AI has it          | The AI has seen this.                                                                                                  |
  | The AI not listening   | The AI is not listening now. Your question is kept until it is. Send Claude Code any message, and it reads this first. |
  | Its session ended      | The Claude Code session that this was for has ended. Ask again to send it to the one that runs now.                    |
  | The AI's turn failed   | The AI stopped before it was done. Ask again, or look in Claude Code.                                                  |
  | A file was deleted     | “Quarterly review” was deleted.                                                                                        |

- **X7 Must.** What people read on the page and in the README has US spelling: color, center, gray. Comments
  in the code and documents for developers may have either.

## The shared parts

Use the shared part where there is one, so that a fix reaches every canvas.

| Part                                             | Where it is                                                                                                   |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------- |
| The frame, top bar, rails, status bar            | `CanvasShell`, which takes the words of a field when the page closes; `TopBarShell`, `Rail`, `StatusBarShell` |
| Buttons, tooltips, keys, dropdown menus          | `Button`, `IconButton`, `Tooltip`, `Kbd`, `Menu`                                                              |
| Toolbar buttons, and placing it over a selection | `Toolbar`, `ToolbarButton`, `useToolbarPlace`                                                                 |
| Comments, suggestions, presence                  | `ThreadCard` with `data-thread`, `QuestionStatus`, `SuggestionCard`, `ReviewBar`, `ClaudeStatus`              |
| Saved and offline                                | `ConnectionPill`, `ConnectionNotice`                                                                          |
| Right-click menus                                | `ContextMenu`, `PageMenu` around the page, `browserMenu` on fields inside                                     |
| Commands, their keys, the shortcut sheet         | `Command`, `useCommandKeys`, `CommandItems`, `ShortcutSheet`                                                  |
| An editable that only waits for typing           | `data-canvas-keys` on it: its keys and right-clicks stay the canvas's                                         |
| Command menu                                     | `CommandMenu` with `files={projectFiles}`, and `matching` for any other list found by typing                  |
| Lists, ticks, switches, sliders, colours         | `Select`, `Checkbox`, `Radio`, `Switch`, `Range`, `ColorField`, `Swatches`; `.dc-field` on a text field       |
| A rail that becomes a panel                      | `SidePanel` in `panel` mode closes as W2 says, keeps a field's words, and stays open where it covers nothing  |
| Rows and groups of a side panel                  | `PropertyRow`, `PropertyGroup`                                                                                |
| Dropdown of commands                             | `CommandDropdown`, with ticks and submenus; `Menu` for anything else                                          |
| A button whose word drops away                   | `LabelButton` with `iconOnly`                                                                                 |
| Things to choose by their looks, in a menu       | `MenuPictures`, before or after the entries of a `CommandDropdown`                                            |
| Split button                                     | `SplitButton`                                                                                                 |
| The top bar                                      | `CanvasBar`, with `BarOwn` for its own place, `BarInsert` for an Insert menu with pictures, `reviewCommands`  |
| Light or dark                                    | `keepTheme` as the page starts, `useThemeCommands` for the command menu, `theme-first.js` before it paints    |
| The way to all files and the title               | `TitleField`                                                                                                  |
| Export: the file, its download and its card      | `useExport`, `readExport`, `ExportCard`, and `LiveDoc::arrive` in the engine                                  |
| A clip that plays in a doc, a slide or a design  | `EmbeddedVideo`, with `video` of the engine's answer to `/api/embed`                                          |
| A live block of another file                     | `LiveBlock`, and `EmbeddedVideo` inside it for a clip                                                         |
| Home                                             | Served by the engine at `/k/home/` for every kind. A canvas gives `Module::files`, and no page of its own     |
| Opening a file at a place in it                  | `takePlace`, read once the file is there. The engine asks for the text of a file with `Files::passages`       |
| Where "All files" leads                          | `useAllFiles`, given to `TitleField` as `homeHref`                                                            |
| How a first version by the AI stands             | `FirstVersion`, which `CanvasShell` has already                                                               |
| First steps                                      | `FirstSteps`, under a new file or instead of content that is not there                                        |

What the plugins share outside the page, such as how one plugin starts on Linux and on Windows, is in
[PLUGIN.md](PLUGIN.md).

The engine has shared parts too, which a canvas links only when it uses them:

| Part                                                                                       | Where it is                                                           | Who should look at it              |
| ------------------------------------------------------------------------------------------ | --------------------------------------------------------------------- | ---------------------------------- |
| Frames of anything animated, and an MP4, GIF, WebM, see-through MOV or Lottie file of them | `canvas-motion`: `Renderer`, `Ffmpeg`, `Lottie` (#57)                 | design-canvas, deck-canvas         |
| A page drawn in Chromium, with no port open                                                | `canvas-motion`: `Browser` (#61)                                      | Any canvas that exports a picture  |
| Finding ffmpeg, and Chrome or Edge on Windows too                                          | `Ffmpeg::find`, `Browser::find` (#61)                                 | Any canvas that starts one of them |
| The sound of a clip                                                                        | `canvas-sound` (#50)                                                  | deck-canvas, design-canvas         |
| Code that reads the clock, chance or the network                                           | `canvas_tsx::timeless` (#61)                                          | design-canvas, for animated boards |
| A page beside a call of the AI's, inside a conversation                                    | `views.rs` in `canvas-engine`, and `@canvas/design/view` for the page | Every canvas: show the file there  |

## Changing this file

A canvas that finds a better answer changes it here, in a pull request to this repository, and the others
follow at their next review. A canvas never quietly differs.
