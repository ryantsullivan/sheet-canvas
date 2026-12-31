# Running steps

`engine/crates/step-run` takes a plan, runs it on DuckDB, keeps the rows of each step, and runs again
only what changed. It knows steps, files and results, and nothing of where the steps come from.

```rust
let duckdb = DuckDb::find().ok_or("…")?;                    // `None` where a program came without it
let runner = Runner::open(Options::new(&root, &store, &results, duckdb))?;
runner.ask(&plan, "late", 0, 100, Duration::from_secs(1))?; // the first rows of a step, brought up to date
runner.states(&plan)?;                                      // where every step stands, without running anything
runner.columns(&plan, "late")?;                             // names and types, without running the step
runner.run(&plan);                                          // all results and checks, and then the hand-over
runner.results(&plan)?;                                     // what was handed over, and whether it is out of date
runner.missing(&plan, "late");                              // why a step has no result
runner.stop();
```

## The plan

`engine/crates/step-plan` has it as Rust types, which are the same thing in JSON. One query is a plan with one step
(`Plan::single`).

```json
{
  "version": 1,
  "settings": [{ "name": "month", "sql": "'2026-10'" }],
  "steps": [
    {
      "name": "loans",
      "sql": "select * from read_csv('data/' || getvariable('month') || '/loans.csv', all_varchar = true)",
      "needs": [],
      "reads": ["data/2026-10/loans.csv"],
      "settings": ["month"]
    },
    {
      "name": "late",
      "sql": "select * from loans where returned::date > due::date",
      "needs": ["loans"],
      "reads": [],
      "settings": [],
      "result": true
    },
    {
      "name": "loans_without_member",
      "sql": "select * from loans where member is null",
      "needs": ["loans"],
      "reads": [],
      "settings": [],
      "must_be_empty": true
    }
  ]
}
```

A step with `result` can also have `"save": "reports/net-{month}.xlsx"`, a file that its rows are saved to as well.

What whoever makes a plan promises:

- `steps` are in run order, `needs` names only earlier steps, and there is no circle.
- `name` is the plain name, without quotes. Quote it when you write SQL with it.
- `sql` is exactly one query, byte for byte as it was written, without the closing semicolon. It can end in a line
  comment, so put a line break after it before you add anything.
- `reads` are the files as the query names them, with settings filled in, relative to the project folder. They can
  be patterns. `reads_unclear` is true when a path could not be worked out, so ask DuckDB which files were read.

What `step-run` promises:

- It sets every setting as a DuckDB variable before the first step.
- It runs `sql` unchanged and makes its rows available to later steps under `name`. How it keeps them is its own
  matter, but a plain view of the query does not work for every pivot.
- An error names the step, and the column and row where DuckDB gives them.
- When a step with `must_be_empty` returns a row, the run has failed. It hands over nothing, and the last good
  results stay. The rows are kept to be shown.
- Steps with `result` are what a run hands over, all together or none.
- Whether a step is out of date follows from its `sql`, the values of its `settings`, the content of its `reads`,
  and the steps it `needs`.
- It refuses a `version` it does not know.

## DuckDB

- `node plugin/duckdb.mjs` puts DuckDB and its Excel reader into `.duckdb`. The version is in `plugin/duckdb.json`
  and in `DUCKDB` in `duck.rs`, and another one is refused. `DuckDb::find` looks in `duckdb` beside the program, where
  a plugin ships it in a folder such as `windows_amd64`, and then in a `.duckdb` above it. `DuckDb::at` takes any folder.
- It runs as a program of its own. This crate stays pure Rust, a plugin that runs no SQL has no DuckDB in it, and work
  that nobody waits for is stopped by ending the program. Each `Runner` has up to two open: one makes rows, and one
  answers short questions meanwhile. Both close after two minutes without a question.
- It reads files in the project folder only, also through links, and has no network. A step is one query, so it
  cannot write a file.
- For the same rows on every computer: the time zone is UTC, the order of rows is kept, and no extension is loaded
  but the Excel reader. Another program that has to give the same rows sets the same.
- What does not fit in memory goes to the disk, in the store. A step that still runs out is tried once more on one
  thread, which needs the least.

## Rows of steps

- The rows of a step are kept under a print of everything they follow from: its query, the values of its settings,
  the content of its files and the prints of the steps it needs. So undoing an edit finds the earlier rows again, and
  a file that is saved without a change runs nothing.
- Rows of steps on the way are held in memory first and written to their files once the answer is there. If the
  program ends before that, they are made again.
- A file is read again for its print only when its size or time changed. A path that could not be worked out from the
  query (`reads_unclear`) is learned from DuckDB, and a run always looks again whether it leads to other files.
- A step that gives other rows each time, such as one with `random()` or `current_date`, does not run again by itself.
- When a file changes while a step reads it, the step runs again.
- The store can be deleted at any time. Rows that no step has now are kept up to 2 GB, the newest ones.

## Results

`run` brings the steps with `result` and `must_be_empty` up to date, and what they need. Only if no step failed and no
check returned a row does it hand over, and then all results together. If the program ends in the middle of that, the
next one finishes it.

A result is a Parquet file with a note beside it. Both are named after the step, in small letters and with `-` between
the words: `clean_orders` gives `clean-orders.parquet` and `clean-orders.json`. Other programs find a result by that
rule, so a name is never changed to fit. A run is refused before any work when two results would share a file, or when
no file can have the name: without a letter or digit, too long, or one that Windows keeps for itself, such as `nul`.
Rows still show meanwhile, and `states` has the reason in `refused` for each step it is about.

The note is a `table-result.v1`:

| In the note         | What it says                                                                       |
| ------------------- | ---------------------------------------------------------------------------------- |
| `id`                | The print of the rows. The Parquet file has it too, in its metadata under `result` |
| `columns`           | The `name`, `kind` and `type` of each                                              |
| `rows`              | How many                                                                           |
| `made`              | When, as `2026-12-30T09:05:00Z`, the same for all results of one run               |
| `from`              | Every file it was made from, with the SHA-256 of its content as `fingerprint`      |
| `by`                | The exact queries in the order in which they ran, the step itself last             |
| `checks`, `checked` | `passed`, and the names of the checks. Both are left out when there are none       |
| `settings`          | The values of the settings, as text                                                |
| `saved`             | The file for people, if there is one: its path and `fingerprint`                   |
| `bytes`, `duckdb`   | The size of the Parquet file, and the version of DuckDB                            |

- **Rows and note belong together when their `id` is the same.** The note takes its place right after its rows, so for a
  moment a reader can meet new rows and an old note, and reads both again. When a run finds the rows unchanged, it writes
  only the note, and the `id` stays.
- **`kind`** is `whole`, `decimal`, `number`, `text`, `bool`, `date`, `datetime` or `other`. Everything else is `other`,
  such as times of day, intervals and lists, and stands in the file as text, because programs read those types from
  Parquet in different ways. `type` then says what it was. So a query that reads such a result has to turn it back:
  `opens::time`. For all other kinds, `type` is the type in the file.
- Decimals stay exact. Parquet has no type for the very large whole numbers that `sum` gives (`HUGEINT`), and DuckDB
  would write them as `DOUBLE` without a word, so they are handed over as `BIGINT`.
- With the option `only_these`, a good run takes away results that no step gives any more. It goes by the notes: a file
  with no note of this package, or with other rows than its note says, is left alone. Without the option a folder can be
  shared, for example by queries that run one at a time. Those have to share the store too, which holds the lock.
- `missing` says why a step has no result: there is no such step, it is not a result, or nothing was handed over yet.

## Files for people

A result with `save` in its step is also written as a file that people open: `.xlsx`, `.csv` or `.parquet`, at a path
from the project folder. `{month}` in it stands for the value of that setting. It takes its place together with the
results or not at all, and the answer of `run` has it in `saved`, as the note does with its fingerprint.

- **Nobody's work is written over.** When the file there is not what the last run wrote, it is moved aside to a free
  name such as `net-2026-10 (2).xlsx`, and `moved` says so. A file is never taken away, also not that of another month.
- A path is refused before any work when it leads out of the project, when a step reads that file, when two steps save
  there, or when some computer does not take the name. `states` has the reason in `refused`.
- In a workbook, numbers are numbers and text such as `0042` stays text. Dates follow the format of the person's
  computer. Excel keeps 15 digits, so a column with longer whole numbers is written as text, as is one with dates before
  March 1900. A number that is infinite or not a number leaves its cell empty. Every column is as wide as its longest
  value or its name, up to 60 characters, and exact decimals show all their digits, so `1.50` is not `1.5`.
- A sheet takes 1,048,575 rows below its header, and a cell 32,767 characters. More than that stops the run.
- The option `files` is the folder that these paths start from, where that is not the project folder.

## What a change would move

`compare` runs a changed plan beside the current one and says which rows and totals differ, for every step that a change
reaches. A DuckDB of its own does that on the same store, so nobody waits for it, no result is handed over, and rows
that both plans share are made once. If the change is taken, its rows are there already.

- Rows are matched by the first column, or the first few, that no two rows share, before and after. `matched_by` names
  them, and `changed` then counts the rows that have other values. Without such columns whole rows are compared, and a
  row that changed counts once in `removed` and once in `added`.
- A step with a new name is compared with its old self when it is in `renamed`. A column with a new name is one that
  went and one that came.
- Decimals are compared exactly, and `DOUBLE` to 12 digits, since a sum of those is not the same each time.
- `totals` has the columns that can be added up, before and after.

## Following one row

`trace` takes one row of one step. It gives the rows it came from, step by step back to the lines of the files, and the
rows it became part of. DuckDB gives the query of each step as a tree. From that comes another query, which has the
numbers of the rows that came together beside the values they led to, before anything is grouped or left out. Those
values say which rows of the step they belong to.

- `sure` is false when it was not possible to work that out from the query. Then rows count as the same when they have
  the same values in the columns with the same names, and there can be too many. Without such a column, `untraced` says
  that the row could not be followed to that step. A `pivot` is one of these.
- Two rows with the same values in a step are followed one by one while nothing is added up. Where two rows that differ
  could have been mixed up, `sure` is false.
- Where a row ends, `left_out` has the reason: a `filter` with its `condition` as it is in the query, a `join` that found
  no partner, or `other`, such as a limit.
- A step that is only asked in a condition, such as `where shop in (select shop from shops)`, is not where a row comes
  from, and is left out.
- The lines of a file are known when a step reads one file of up to 200 MB. Otherwise only its name is given.

## Errors

An error names the `step`. Where it can be known, it also has the `column`, the `value` that is wrong, and its `row`,
counted from 1: in the rows of the step `within`, or in the data rows of `file`. DuckDB does not say in which row a
value could not be converted, so that row is looked for in what the step read. `at` is the place in the query, in
bytes. Both are missing where they are not known, for example when a value was changed before it was converted.

## Speed

Measured on 4 cores, on nine steps that read a million rows, join them and add
them up. The time is from an edit until the last step shows:

| Edited step                      | Time         |
| -------------------------------- | ------------ |
| The total                        | 0.1 to 0.6 s |
| The join, in the middle          | 0.1 to 0.5 s |
| Removing repeats, near the start | 0.4 to 0.7 s |
| Reading the file                 | 0.5 to 0.7 s |

Here each edit follows the one before it at once, while rows of the earlier edit are still being written.

On the same steps, comparing with a version that keeps every repeated row took 2.8 seconds. Following a row took 0.7
seconds, and 3.1 for the total, which comes from a million rows. Neither holds up the rows that a person looks at.

A file of 17.6 GB with 177.8 million rows, on a computer with 16.9 GB of memory: five steps, of which one removes
repeats, took 1 minute 42 seconds, 8 GB of memory and 3.3 GB of disk for the rows that are kept. An edit of the last
step then took 0.6 seconds. The totals were right to the cent. The test
`works_on_more_than_fits_in_memory` does the same in small.
