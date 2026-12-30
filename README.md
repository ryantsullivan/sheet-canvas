# sheet-canvas

Build spreadsheets and dashboards with AI in a live canvas. sheet-canvas is a plugin for Claude Code. You
and the AI work on the same workbook at the same time: you in the browser, the AI through its tools. The
workbook is a folder of small text files in your project, and it exports as a native Excel file with live
formulas, or as a dashboard in one web page.

It is for anyone who works with numbers in a project, such as a plan, a budget, a forecast or the summary of a
data file, and who wants help with the model without losing sight of how it works.

![A three-year plan in the canvas, with a chart beside its cells. An outline marked AI shows the row that the AI is writing](assets/readme/canvas.png)

## Install

```sh
claude plugin marketplace add ryantsullivan/canvas-suite
claude plugin install sheet-canvas@canvas-suite
```

It needs Claude Code and git on 64-bit x86 Linux or Windows, and a browser. There is nothing else to install,
and the plugin fetches nothing from the network when it runs. To check the installation, type `/mcp` in Claude
Code: `plugin:sheet-canvas:engine` should be connected.

canvas-suite lists other canvas plugins too. To update later, run these two, then restart Claude Code:

```sh
claude plugin marketplace update canvas-suite
claude plugin update sheet-canvas@canvas-suite
```

Or have it update by itself: type `/plugin`, open **Marketplaces**, choose canvas-suite and turn on
auto-update.

If you installed it before, with `sheet-canvas@sheet-canvas`, remove that copy first, or both are on. Your
workbooks stay as they are. Then install it as above:

```sh
claude plugin marketplace remove sheet-canvas
```

Where GitHub cannot be reached, copy the plugin's folder over, give its path to
`claude plugin marketplace add`, and install `sheet-canvas@sheet-canvas`.

## Your first workbook

1. Start Claude Code in your project and say what you need, or use the command:

   ```
   /sheet-canvas:new A three-year plan for a bike share with 400 bikes. Keep the assumptions on their own sheet.
   ```

2. The AI makes the workbook and gives you a link that starts with `http://127.0.0.1`. Open it in your browser,
   and leave it open.
3. Watch the sheets fill, and type in any cell while the AI works on the rest.
4. Select a number and choose Ask AI to question it, or change an assumption and see what follows.
5. Choose **Export** at the top of the canvas, then **Workbook as an Excel file**, or ask the AI for it.

The AI can start from an Excel, CSV, TSV or Parquet file in your project. When a value in a data file can be
read in two ways, such as `03/04/2027`, it asks you.

To see every file in your project, choose All files at the top left. Workbooks are there beside the files of
the other canvas plugins you have. You can make a new workbook from a title without asking the AI, and rename,
copy or delete the ones you have; Undo brings a deleted one back. To give an open workbook another title, click
the title beside it. An empty workbook offers first steps: ask the AI to build it, start with a small budget, or
open an Excel file. You can also just type.

**Ask AI to build it** asks what you need, and takes files to work from: drop them there or choose them, up to 20
of 50 MB each. The AI drafts the whole workbook, and the page says how that stands. Git leaves the copies of your files
out, and they are removed after about 30 days, unless something may still need them, such as a request without an
answer or a comment that names them. You can also choose to keep them in the project.

Drop an Excel file anywhere on that page to open it as a workbook, or choose Open an Excel file there. The search
also looks inside your files: a row of a workbook that has the words opens with its cells selected. **Ask AI**
on that page is for questions about no file in particular, and the answer comes back there.

When the canvas stops, go on working: the page keeps what you do and saves it once the canvas is back. Leave the
page open until then. Where the AI or a file changed the same cells meanwhile, theirs stay, and the page names yours.

<!-- source-only -->

To look around first, copy an example into your project and ask the AI to open it:

```sh
gh repo clone ryantsullivan/sheet-canvas ~/sheet-canvas
cp -r ~/sheet-canvas/examples/harbour-kayaks.sheet .
```

<!-- /source-only -->

## What it does

### Work with the AI on the same workbook

You both edit the same cells at the same time. An outline shows where the AI is working, and **Show me** takes
you there. The AI is told what changed since it last looked, and a write to a cell that you changed in between
is refused until the AI has read it again.

The AI edits a new sheet at once while it builds it. You can type there meanwhile: the draft goes on, and what you
typed, formatted or commented on stays, as a change to it waits for your answer. Once a sheet has content and the AI
is done with its draft, its changes there arrive as suggestions. The new values show in their cells, and each suggestion gives the old and the new value, the reason,
and what your watched results would come to. That goes for inserted, deleted and moved rows and columns too, for sorted
tables, and for sheets that the AI would rename or remove. When the AI fills a large sheet with a script, all of it lands
as one change or one suggestion, or none of it does.
Accept or reject one, all of them, or only the cells you selected. **Review** at the top counts what waits and opens
it, and the menu beside it goes from one suggestion to the next. In the **AI** menu you choose whether the AI
suggests where there is content already, always suggests or edits directly.

![A suggested change to an assumption, with the old and the new value and what it does to the profit and the margin](assets/readme/suggestion.png)

Your own undo leaves the AI's changes alone. **Undo the AI's last change** in the AI menu takes back the last one that
the AI made directly, then the one before it. What was changed since stays, and your own undo brings the AI's
change back. You can also ask the AI to take a change back. The menu covers what the AI did while the page was
open, and the AI what it did in this session. For older changes, use git.

### Ask AI about anything

Select cells and choose Ask AI, or write @ai in a comment. It hears of it at once, also when Claude
Code is waiting for you, and answers in the thread. The page says when nobody is listening. An address in the answer takes you to its cells. Reply there
to go on. Questions and comments stay with their cells when rows move.

You can also point instead of describing: select cells, or click a dashboard tile, and say "this" in Claude
Code.

![A question about the profit of three years, and the AI's answer in the side panel with a link to the cells it speaks of](assets/readme/ask-claude.png)

### A grid that works like Excel

![A formula being typed. The cells it reads are outlined in the colors of their references, and a named cell is offered](assets/readme/formula.png)

- Excel's keys, the fill handle, and copy and paste. Formulas show the cells they read in color, and offer
  functions and names as you type.
- Named cells and tables in formulas, 491 of Excel's 521 functions, frozen panes, merged cells, borders, grouped
  rows and columns, and find and replace in the selected cells, on one sheet or on all of them.
  Replacing never makes a date or a time into something else.
- Give cells a name: select them, type it in the box beside the formula bar and press Enter. **Names of cells** in
  their menu lists all names, and changes or deletes one without breaking the formulas that use it.
- **Copy formatting** in the toolbar gives the look of the selected cells to others. A double click keeps it on
  for several places. The menu of the cells also pastes only the formatting, or rows as columns. Conditional formats
  and validation come along when you copy or fill cells.
- Print a sheet, or save it as a PDF, with Ctrl+P. Wide sheets get smaller to fit the page, frozen rows come back
  on each page, and charts are not cut in two where they fit. **Print selected cells** in the command menu
  (Ctrl+K) prints a part.
- Cell styles that say what a cell is for. Inputs, formulas, links to other sheets, totals and checks look
  different from each other, so a reader can tell an assumption from a result.
- A formula takes the number format of the cells it adds up, so a total of dollar amounts is in dollars. A plain
  number is rounded to fit its column, and a column makes room for longer amounts and dates as you type them,
  until you size it yourself.
- A total takes in what you type right after its list, and a new row in a table gets the formulas of its columns.
  The first formula you type in an empty column of a table fills all of it.
  A row grows with text that wraps or breaks into lines, until you size it yourself.
- Bold, italic, underline, colors, borders in any color, alignment both ways and a sum are a click away. Beside the ready ones you can type a
  number format of Excel's, and choose any color by eye or by its code.
- A cell can lead to a web page, a mail address or other cells. Type an address, or choose **Add a link** from the
  menu of the cell. Ctrl+click or Alt+Enter opens it, and links come along to Excel and back.
- Some of the words in a cell can be bold, italic, underlined, struck through, in another color, or a link. Select
  them while you type and use the toolbar or its keys. Ctrl+K links them, and so does pasting an address over them.
- A sheet can be duplicated with its charts, tables and dashboard. Rows and columns stay in sight when you freeze
  them, from a right click or by name with Ctrl+K.
- The box beside the formula bar goes to a cell, a name or another sheet, such as `Plan!B4`. With many sheets, a
  list of them all stands beside the tabs.
- Dates, times and amounts in dollars, euros or pounds stay the way you type them. Where your browser writes `3,5`
  for three and a half, you can type that here too, and the cell shows it as 3.5. The number formats show what the selected cell would look like in each, and
  the color menus have your brand's colors first.
- Tables with a name, headers and a total row. Formulas read their columns by name, and follow when a table
  changes. The button on a header sorts the rows and chooses which of them show. A table grows when you type
  right under it or beside it. Plain cells can be sorted and filtered too, and become a table for it.
- Checkboxes in cells: select them and choose **Insert**, then **Checkboxes**. A click or Space ticks one. A list of
  choices can show each in its own color, such as green for Done. Both are the real thing in Excel, and come back from it.
- Tables, conditional formats and data validation each have a panel beside the sheet. What you change there shows
  in the cells at once.
- A right click, or Shift+F10, on cells, row and column headers, sheet tabs, comments and suggestions opens a
  menu of what can be done there, from pasting values only to sorting a table. Charts and dashboards have menus
  of their own, and anywhere else on the page it has undo, find and asking the AI.
- Charts that float over the cells and follow them. Select cells, press Insert and choose a chart by its picture.
  Its menu opens a panel to change the type, the title, the colors and the cells it draws, and to give a series its own scale on the right. You can copy and duplicate a chart. Tables, rows, columns and sheets are added there too.
- **Above and below zero**: a chart of one row of columns or bars can be green on the good side of zero and red on the
  other, such as for the gap to a target. Choose it in the chart's panel, or ask the AI. In Excel the colors follow the numbers too.
- **Waterfall charts** show how you get from one total to the next, such as from sales to profit. The totals are
  found by themselves, and the chart's panel changes them and says which way is good. When the steps do not come to a
  total, the chart says so.
- **Sparklines** are small charts in cells: lines, columns, or wins and losses. Select rows of numbers and
  choose one under Insert, and each row gets its own. `=SPARKLINE(B2:G2)` makes one by hand, and draws bars too.
- A table behind the drawing for screen readers, with each cell's value and formula.

### Dashboards

A dashboard is a sheet seen another way: every filter and figure on it is a cell, and **Show cells** takes you
there. It has filters for a choice or a period, figures with a comparison and a trend, charts, tables you can
sort, notes, and a sentence that sums it up. A formula writes that sentence, so it stays true when a filter
changes. A click on a bar or a table row filters too.

Each tile's menu explains it, shows its cells, copies a link to it or saves its rows as CSV. A right click, or
Shift+F10, offers what can be done with what is under it: filter by a mark or a row, sort by a column, copy a
value, clear a filter. A dashboard fits a phone, and prints whole.

It can have controls for its assumptions: sliders, number fields, choices and switches, each within its own
limits. Move one, and every figure, chart and sentence follows. A small mark on a slider shows where it began, and
**Reset** puts everything back. **Save as start** keeps what you found. Scenarios whose inputs all have a control
show as presets, one press each. A control writes its cell, so everyone who has the workbook open sees the change.

![A dashboard with sliders for the price and the share of boats, two presets, three figures and a chart of the profit by month](assets/readme/controls.png)

![A dashboard with two filters, a sentence that sums it up, four figures and two charts](assets/readme/dashboard.png)

### Explain any number

**Explain this** on a tile, or **Explain** in the menu of a cell, shows the formula, the same formula with its
values, and the cells and typed values behind it. Each one is a step further back. Ask the AI the same question,
and the answer comes with the addresses of the cells.

Point at a cell with an error, or select it, and a card says what the error means, which cell it began in and how
to fix it. When a function or a name is misspelled, one click puts it right. A value typed over a formula has a
small mark in its corner, and its card can put the formula back.

![The margin on a dashboard explained in a side panel: its formula, the same with its values, and the cells it rests on](assets/readme/explain.png)

### Be shown round

Ask "walk me through how profit comes about" or "show me where the costs are". The AI lights up the cells, charts
or dashboard tiles one stop at a time, and a card beside them says what they are. Step with **Next** and **Back** or
with the arrow keys, on as many sheets as it takes. The values on the card are the cells' own, so they stay true
while you change things. You can go on working while it is there, and **Ask about this** puts a question about the
stop to the AI.

Ask the AI to keep a walkthrough and it is saved with the workbook under a name. **Walkthroughs** in the View menu then
has it for anyone who opens the workbook, such as a colleague who sees it for the first time.

![A stop of a walkthrough: the revenue rows of the plan stand out, and a card beside them says how they are made](assets/readme/walkthrough.png)

### Data files and pivots

The AI links a CSV, TSV, Parquet or Excel file of your project and sums it up with a pivot. The rows stay in the
file, so it can have millions of them, and the numbers follow when it changes. The AI shows you how it read each
column first.

![A pivot of bike rides by month and type of rider, with a line chart of it, beside the summary of the plan](assets/readme/pivot.png)

### What if

Ask "what if the summer is wet?" or "what price do we need to break even?". The AI calculates on a copy, so
nothing in your workbook changes until you say so.

You can do this yourself under **What if** at the top of the page. **Scenarios** has them side by side, to
change, add, copy and delete. **Goals and drivers** finds what an input has to be for a result to reach a goal,
which you can keep as a scenario, and ranks the inputs by how far each moves the result. You choose which cells
count as outputs. Until you do, it shows the last totals. For a table of one or
two inputs over many values, ask the AI.

![The What if panel beside the inputs of the plan: the base and a wet summer side by side, with the operating profit in each](assets/readme/scenarios.png)

### Check a model

**Check the workbook**, in the menu beside Review, lists what is wrong, marks those cells and goes to them when you click. It looks for
errors and failed checks, loops, numbers typed inside formulas, cells that break the pattern of their row, totals
that leave out the number right after their range, and inputs that nobody uses or that have no source. Where a workbook has no marked inputs yet, one button marks them.
It keeps up with your changes. A large workbook is checked again
when you ask for it, as that takes a moment.

The AI runs the same check when you ask it to audit. For a second opinion, ask for the `model-auditor` agent. It
reads the workbook cold, reports, and never edits.

### Open Excel files

Ask the AI to open an `.xlsx` or `.xlsm`, and it becomes a workbook with its formulas, tables, charts, comments,
filters, sparklines and scenarios. The Excel file itself never changes. Every formula is compared with the value Excel saved,
and the AI names the cells that differ and what did not come along, such as macros and pictures.

A PivotTable becomes a pivot when the pivot shows the same groups and numbers in the same cells. From then on it
follows its data without a refresh, and so does a chart over it. Otherwise it keeps the values it showed, and
the AI says why. That happens when Excel lays it out in an outline, with subtotals, with dates in groups or with
calculated fields, when it was out of date, or when a formula looks up a label that a pivot words differently.

When somebody has worked on an export in Excel, give the AI the file. It compares it with what was exported, and
keeps the changed cells, formulas and formats, and new sheets and names, as one suggestion for you to review. It
also tells you what a suggestion cannot hold, such as added rows, comments and changed charts or scenarios.

### Show it in a deck

A slide of a deck-canvas deck can show a range, a table, a chart or a whole dashboard of a workbook in the same
project, and it follows the workbook. In the PowerPoint file, a plain range is a table and a plain chart is a
chart that you can edit. The rest are pictures, so nothing reads differently there.

For anything else that reads files, ask the AI to publish a range. Its values go to `publish/` in the workbook,
with where they come from. They are a copy, which changes only when you ask again.

### Show it inside a conversation

In an app that can show pages inside a conversation, the AI shows a dashboard or a sheet right there. It follows
the workbook, and you can set a dashboard's filters. The full screen has the other sheets, and Open in canvas
takes you to the canvas, where you type.

At the time of writing, the chats of the Claude desktop app show such pages, and Claude Code does not. The
desktop app does not read Claude Code's plugins, so there you add the engine by hand. Open **Settings >
Developer > Edit Config**, add this with the paths of your plugin and of your project, and start the app again:

```json
{
  "mcpServers": {
    "sheet-canvas": {
      "command": "C:\\path\\to\\sheet-canvas\\scripts\\sheet-canvas-engine.exe",
      "env": { "SHEET_CANVAS_ROOT": "C:\\path\\to\\your\\project" }
    }
  }
}
```

`claude plugin list --json` says where the plugin is, under `installPath`. That folder changes with an update, so
change the path then too.

### Export

| Format   | What you get                                                                                                                            |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| Excel    | Live formulas, names, tables, charts, conditional formats, data validation and scenarios, with open comments as threads to answer there |
| Web page | One dashboard as a file of about 5 MB that opens offline in any browser, with working filters and controls                              |

Files go to the `build` folder of your project, and the Export menu downloads them too. A card names what to
look at before you share a file, and the AI tells you what Excel cannot hold.

In the Excel file, a pivot becomes a PivotTable that Excel can refresh when a sheet shows every row that it sums
up. It becomes a table of formulas with the groups it has now when, for example, other cells read it or it groups
by month. Otherwise it holds its present numbers. A waterfall becomes a chart of stacked columns that every version of
Excel can edit. It follows its numbers through a hidden sheet, Chart steps, and has no lines between its bars.
A chart over a table with a filter leaves out the hidden rows there too. A waterfall keeps the rows it had when you exported.
Sparklines are Excel's own, and a bar in a cell is a data bar. A dashboard goes in as its sheet, with the charts beside the
cells.

For a web page, open the dashboard and choose "This dashboard as a web page" from the Export menu. A sheet can be saved as CSV there too. The page
shows the workbook as it was when you saved it, without comments and other sheets. Rows that a filter picks from
do go in, and a few formulas, such as `INDIRECT`, need the whole workbook. The canvas and the AI tell you what the
file holds, so you can decide before you send it.

![The Excel file is ready, and a card lists what to look at before it is shared](assets/readme/export.png)

### Your own brand

A brand kit holds the fonts, colors, cell styles, number formats and chart styles a workbook follows. A neutral
one is included. A kit of your organization is a plugin that you install beside this one, and the AI can list the
kits it finds. A kit changes how a workbook looks, never what it calculates.

<!-- source-only -->

[`docs/KITS.md`](docs/KITS.md) says how a kit is made.

<!-- /source-only -->

### Light and dark

The canvas, its sheets and its dashboards follow your system's light or dark setting. To choose one yourself, open
**View**, then **Theme**. The choice holds for the other canvas plugins too. In the dark theme, a text
color that would be hard to read there shows lighter. The file keeps the one you chose.

![A dashboard in the dark theme](assets/readme/dark.png)

## Commands

You can ask for any of these in your own words too.

| Command                   | What it does                                                        |
| ------------------------- | ------------------------------------------------------------------- |
| `/sheet-canvas:new`       | Makes a workbook, blank or like another, and drafts the model       |
| `/sheet-canvas:dashboard` | Builds or changes a dashboard                                       |
| `/sheet-canvas:data`      | Links a data file and sums it up with pivots                        |
| `/sheet-canvas:explain`   | Says where a number comes from                                      |
| `/sheet-canvas:scenario`  | Tries out "what if": cases, goals and which assumptions matter most |
| `/sheet-canvas:audit`     | Checks a workbook for mistakes                                      |
| `/sheet-canvas:import`    | Opens an Excel file, or brings back edits made to an export         |
| `/sheet-canvas:export`    | Writes the Excel file, or a dashboard as one web page to send       |
| `/sheet-canvas:watch`     | Keeps listening for your requests where hooks are off               |

### Keys

Most of Excel's keys work in the grid. These are the ones to know first; on a Mac keyboard, use Cmd for Ctrl and
Option for Alt.

| Keys               | Action                          |
| ------------------ | ------------------------------- |
| F2                 | Edit the cell                   |
| Alt+=              | Add up the cells above          |
| Ctrl+F, Ctrl+H     | Find, and replace               |
| Ctrl+K             | Every command, by name          |
| Alt+Enter          | Open the link of the cell       |
| Ctrl+B, Ctrl+I     | Bold, italic, also for a word   |
| Ctrl+/             | Every key                       |
| Alt+A              | Ask AI about the selection      |
| Alt+M              | Comment                         |
| Ctrl+Z             | Undo your last change           |
| Alt+Z              | Undo the AI's last change       |
| Ctrl+Alt+R         | Suggestions and comments        |
| Ctrl+Alt+. and ,   | Next and previous suggestion    |
| Ctrl+Alt+Enter     | Accept the suggestion           |
| Ctrl+Alt+Backspace | Reject the suggestion           |
| Shift+F10          | Menu of what is selected        |
| F6, Shift+F6       | Next part of the page, and back |
| Ctrl+Alt+Page Down | Next sheet                      |

## Where a workbook is kept

A workbook is a folder in your project, such as `bike-share.sheet/`:

| File                        | What it holds                                               |
| --------------------------- | ----------------------------------------------------------- |
| `workbook.json`             | The title, the order of the sheets, names and the brand kit |
| `sheets/`                   | The cells of each sheet, and its layout                     |
| `tables/`, `charts/`        | One file for each table and chart                           |
| `dashboards/`               | The filters, controls and tiles of each dashboard           |
| `data/`, `pivots/`          | Linked data files and the pivots over them                  |
| `scenarios/`                | One file for each scenario                                  |
| `comments/`, `suggestions/` | Comments with the AI's replies, and open suggestions        |

Each cell is a line, so a change to a model reads well in a pull request:

```
A4   "Revenue"  @label
B4   =B3*RevenuePerRide  @calc fmt:currency0 fill:B4:D4
```

Changes are saved as you make them. Commit the folder to keep a history, and share it as you share code. It never
holds calculated values, and edits on disk, such as a `git pull`, show in the open canvas.

<!-- source-only -->

[`docs/FORMAT.md`](docs/FORMAT.md) describes every file, and [`examples/`](examples) has a few workbooks.

<!-- /source-only -->

## Good to know

- **It runs on 64-bit x86 Linux and Windows.** There is no version for macOS or Arm.
- **It is for one person and the AI.** Several people cannot edit the same workbook live. Share the folder through
  git, or send a dashboard as a web page.
- **Everything stays on your machine**, apart from what the AI reads in your session. The canvas answers only on
  your own machine, and only to a link with its key, so do not share the link.
- **What cannot be calculated shows an error**, never a made-up number.
- **Calculation matches Excel** in 98% of 87,273 formula cells from test workbooks that Excel calculated. Many of
  the rest are odd cases, and most show an error, but 290 differ without a sign.
- **Some functions are not calculated**: `AGGREGATE`, `GETPIVOTDATA`, `GROUPBY`, `PIVOTBY`, `FORECAST.ETS`,
  functions that go online, and references across several sheets such as `Jan:Mar!A1`. Their cells show
  `#UNSUPPORTED!`.
- **Files with a password, `.xls` and `.xlsb` cannot be read.**
- **Some filters in an Excel file are left out of an import**, which says so: the first or last ten, colors,
  patterns such as `P*`, periods such as this month, months that are not next to each other, and filters on cells
  that are no table. The rows they hid stay hidden.
- **Cells pasted from desktop Excel come as values**, because Excel gives a browser no formulas. Bold text and colors
  come along. Import the file to keep everything.
- **A duplicated sheet leaves its comments and suggestions behind.** They stay on the first one.
- **A link to a file or a program does not open.** Links go to web pages, mail addresses and cells of the workbook.
- **Excel has one link for a cell.** When several words of a cell lead to different places, the Excel file keeps how
  they look but not where they lead, and the export says so.
- **A very large workbook takes its time.** An Excel file with 100,000 rows needs about 15 seconds to open.
- **A sheet prints up to 10,000 rows at once.** Select the rows after them to print more. When you export a sheet that has
  several print areas, Excel prints them as one, with the cells between them.
- **Copy formatting works on one sheet.** To take a look to another sheet, copy the cells and paste only the
  formatting there.
- **Removing duplicates and splitting a column are left to the AI.** Ctrl+K has a command that asks for each.
- **Pivots are not made in the canvas yet.** Ask the AI for one.
- **Walkthroughs are made by the AI.** You take them, keep them and remove them, but do not write one yourself in the canvas.
- **There is no SQL over linked files.** A pivot covers totals by group; a join needs a prepared file.
- **A dashboard with a filter on a pivot over a data file cannot be saved as a web page.** Show the linked rows on
  a sheet and use formulas over them for that.
- **A workbook of a million cells has some waits.** Opening it takes about 15 seconds, and adding or deleting a row
  close to 10. Typing and scrolling stay quick.
- **Very large workbooks have no marks for values typed over a formula.** The Check panel finds them when you ask.
- **Inside a conversation, a workbook is there to read.** You can set filters and controls there, but not type, download or
  print. Suggestions that wait for you show only in the canvas, and the app may use its own font.
- **On Windows, close an exported file in Excel before you export again**, because Excel lets nobody replace a file
  that it has open. `Plan.sheet` and `plan.sheet` are the same workbook there, and names cannot hold characters
  such as `:` or `?`.
- **On Windows, use Claude Code 2.1.296 or newer** (`claude update`). Older ones stop the engine at once when a
  session ends, and a change made in the last second may not be saved.
- **In WSL, keep the project in the Linux home folder**, and not under `/mnt/c`, where files are slow and the canvas
  does not notice changes.

<!-- source-only -->

[`conformance/REPORT.md`](conformance/REPORT.md) has the details of how calculation compares with Excel.

<!-- /source-only -->

## When something is wrong

**The link does not open.** The canvas runs while Claude Code is open in the project. Start it again and ask
the AI for the link. If Claude Code runs on another machine, such as a cloud dev environment, forward the port in
the link (4419 unless it is taken) to the same port on your computer.

**The forwarded page is refused.** By default the canvas answers only to addresses on its own machine. Set
`CANVAS_ALLOWED_HOSTS` to the host name your environment gives the page, such as `4419-preview.dev.example` or
`*.dev.example`, before you start Claude Code.

**Port 4419 is in use.** The canvas takes another free port, and the link shows which. To choose one, set
`SHEET_CANVAS_PORT` before you start Claude Code.

**The canvas says "Offline".** Claude Code has stopped. Leave the page open and start Claude Code in the same
project: the page connects again.

**The AI does not answer a comment.** Only Ask AI, or @ai in the comment, sends it. A question
that came with a file, such as after a `git pull`, waits for your next message in Claude Code. So may one that you
ask right after you interrupt the AI. If hooks are turned off in Claude Code, run `/sheet-canvas:watch`.

**Nothing changed after the AI's edit.** It waits as a suggestion. Open **Review** to accept it. To have changes
made at once, choose **Edit directly** at the foot of that panel.

**A cell shows an error, such as `#CIRC!`.** Select it, and the card beside it says why and what to do. For
`#UNSUPPORTED!`, ask the AI for another way, or export the workbook, since Excel will calculate it.

**A pivot or linked file shows an error.** The file was moved, or a column changed. Ask the AI what is wrong with
it.

**`/mcp` does not list the engine, or Claude Code says that it cannot start.** Run `claude plugin list`: it says
whether the plugin is installed and turned on. The machine is not 64-bit x86 Linux or Windows, a file is missing,
or security software blocked the engine. For a missing file, uninstall the plugin and install it again. For a
blocked one, ask whoever manages the computer to allow it.

<!-- source-only -->

## Develop

### Build the plugin yourself

You need [Rust](https://rustup.rs), Node 22.18 or newer, pnpm 10, and a C compiler such as `gcc`, which Rust links
with.

```sh
gh repo clone ryantsullivan/sheet-canvas
cd sheet-canvas
rustup target add x86_64-unknown-linux-musl wasm32-wasip1
pnpm install
pnpm plugin
```

The plugin is now in `out/plugin`. Start Claude Code with it, in the project where you want your workbooks:

```sh
claude --plugin-dir ~/path/to/sheet-canvas/out/plugin
```

`--plugin-dir` holds for that session, so give it each time. If the engine does not start, run
`out/plugin/scripts/sheet-canvas-engine --self-check`, which should answer `ok`.

### Test

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
pnpm install && pnpm check
```

`pnpm screenshots` takes the pictures on this page again, from the canvas running on the example workbooks; look
at each one before you commit it. Set `PW_CHROMIUM_PATH` to use a Chromium that is already installed. The parts of
this file between `source-only` marks are left out of the plugin people install.

### Release

Run the **Release** workflow on `main` with **Publish to the release branch** ticked. It builds the plugin,
installs it the way a person does, updates it, and then commits it to the `release` branch, where people get it
from. Without the tick it only builds and checks. `node scripts/plugin.mjs check out/plugin` runs the same check on
your own build.

### Read more

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md): how the parts fit, and the calculation interface
- [`docs/DECISIONS.md`](docs/DECISIONS.md): defaults chosen along the way
- [`docs/FORMAT.md`](docs/FORMAT.md): the workbook folder

<!-- /source-only -->

## License

[MIT](LICENSE). The fonts, icons and libraries it includes keep their own licenses, listed in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
