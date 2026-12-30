# README template for every canvas

The READMEs of doc-, deck-, sheet-, design- and motion-canvas share one format, so someone who has read
one can find their way in the next. Copy the template at the end, fill it in, and keep the order and the
words of the headings. deck-canvas has a finished one to compare with.

## Rules

- **It is for the person who installs the plugin**, not for someone who develops it. They may not be able
  to see the source, so link only to files that ship with the plugin.
- **Only what works in the current version.** Run the install commands and try each claim before you write
  it. Say what is missing under "Good to know".
- **Sections and their headings are fixed.** Leave a section out only when the plugin has nothing for it,
  such as brand packs. Never rename or reorder one.
- **What only one plugin does goes in one place**: features of its own under "What it does", between "Ask
  AI about anything" and "Export". Say each in a heading of two to six words.
- **Same words for the same thing** as the canvas and the other READMEs use: Ask AI, suggestion,
  command menu, brand pack.
- **The AI is called "AI"**, never "Claude": Ask AI, the AI, @ai. "Claude Code" keeps its name, since it is the app that
  the plugin is installed in and needs.
- **Plain, calm sentences**, in sentence case, with no exclamation marks. Lead with what the person can do.
- **No real names**: made-up companies in every example, and no people, employers, chat links or paths on
  someone's computer, in the text or in a picture.
- **One README for the source and the plugin.** What only developers need goes between
  `<!-- source-only -->` and `<!-- /source-only -->`, and the step that puts the plugin together takes it out.
- **It changes with the plugin.** A pull request that changes what a person sees or does updates the README
  too. Put that rule in the plugin's `CLAUDE.md`.

## Pictures

- Take them from the real canvas with a script that anyone can run again, on a sample file made for it.
  The sample tells one believable story and looks finished, since it is the first thing people see.
- The whole window at 1440 by 900, at twice the resolution, in the light theme. One picture at the end shows
  the dark theme. No browser frame, mouse pointer, arrows or captions drawn on top.
- One for the canvas, straight after the introduction, and one for each main feature: about six to nine.
- PNG files in `assets/readme/`, without text metadata. Every plugin uses the names `canvas`, `suggestion`,
  `ask-ai`, `export` and `dark`, and names its own after the feature.
- The alt text says in one sentence what the picture shows, for someone who cannot see it.
- Look at every picture before you commit it.

## Template

Replace what is in angle brackets. "Thing" is the plugin's word for its file: document, deck, workbook,
design or scene.

````md
# <name>-canvas

<What you can do with it, in one sentence.> <name>-canvas is a plugin for Claude Code. You and the AI work
on the same <thing> at the same time: you in the browser, the AI through its tools. <Where the thing is
kept, and what it exports as.>

<Who it is for, in one sentence.>

![<What the picture shows>](assets/readme/canvas.png)

## Install

```sh
claude plugin marketplace add ryantsullivan/canvas-suite
claude plugin install <name>-canvas@canvas-suite
```

<What it needs, and that it fetches nothing from the network when it runs.>

To update later, run these two, then restart Claude Code:

```sh
claude plugin marketplace update canvas-suite
claude plugin update <name>-canvas@canvas-suite
```

<How to install without GitHub: copy the plugin's folder to `.claude/skills/<name>-canvas` in the home folder.>

<Only for a plugin that people could install before canvas-suite: "If you installed it before", remove the old copy
first, or both are on. For one with a marketplace of its own that is `claude plugin marketplace remove
<name>-canvas`, which also uninstalls it. For one in the skills folder, delete its folder there.>

## Your first <thing>

<Four to six numbered steps, from the first request, with a real example of it, to an exported file.>

<What the AI can read to start from.>

<How to begin one from the canvas instead, and where all of them are listed.>

## What it does

### Work with the AI on the same <things>

<Editing by hand, seeing where the AI is, suggestions, and undo.>

![<What the picture shows>](assets/readme/suggestion.png)

### Ask AI about anything

<Ask AI, @ai in a comment, and when the AI hears of it.>

![<What the picture shows>](assets/readme/ask-claude.png)

### <A feature of this plugin>

<Two to five sentences, and a picture. Repeat for each of its main features.>

### Export

<A table: format, and what you get. Then where the files go.>

![<What the picture shows>](assets/readme/export.png)

### Your own brand

<Brand packs or kits: what they hold, and how to make one.>

### Light and dark

<What follows the system's setting, and what keeps its own colors.>

![<What the picture shows>](assets/readme/dark.png)

## Commands

<A table: command, and what it does.>

### Keys

<How to open the command menu, and a table of the ten keys or fewer to know first.>

## Where a <thing> is kept

<A table: file, and what it holds. Then how to keep a history and share it.>

## Good to know

<The limits, each starting with a bold sentence: where it runs, who can edit at once, what exports do not
do, and how the link is protected.>

## When something is wrong

<Each problem as the person would say it, in bold, then what to do. Start with "The link does not open."
Then the forwarded page, the port, offline, comments without an answer, and a plugin that cannot start.>

<!-- source-only -->

## Develop

<How to build and test it, and how to take the pictures again.>

<!-- /source-only -->

## License

<The license, and where the notices of what it includes are.>
````
