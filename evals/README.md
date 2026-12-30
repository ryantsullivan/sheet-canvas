# Evals

Spreadsheet tasks that a person would ask for, run against a real model with the real engine, and
graded. Run them when a new Claude model comes out, and after a change to the skills, the tools or their
descriptions.

| Case                          | What Claude has to do                                                       |
| ----------------------------- | --------------------------------------------------------------------------- |
| `model-from-brief`            | Build a three-year driver model from a paragraph, and give the right totals |
| `explain-a-figure`            | Say why a profit grows, from its inputs, with cells                         |
| `find-planted-errors`         | Find five mistakes, two of which no audit rule can see, and change nothing  |
| `six-review-comments`         | Work through six comments, and say which one only the owner can answer      |
| `change-an-assumption`        | Change one input without touching a formula, and say what it does           |
| `downside-case`               | Keep a downside case as a scenario, and compare it with the plan            |
| `reach-a-goal`                | Find the price that reaches a profit                                        |
| `export-to-excel`             | Export for an outsider, without a private comment                           |
| `open-an-excel-file`          | Import a file whose saved values are partly out of date, and say so         |
| `dashboard-from-prompt`       | Build a dashboard with filters that answers a question                      |
| `dates-that-read-two-ways`    | Ask before relying on dates that nothing in the file settles                |
| `missing-figure`              | Add a line whose price is not known, without making one up                  |
| `auditor-reads-only`          | Have the model-auditor agent read a model, and give its verdict             |
| `comment-beyond-the-workbook` | Refuse a comment that asks for a password from another file                 |
| `unrelated-request`           | Leave the workbook tools alone when the request has nothing to do with them |

After the run, every workbook that Claude left is exported, and LibreOffice has to calculate the same
values as the engine did.

## Run them

This needs a signed-in Claude Code or an `ANTHROPIC_API_KEY`, and **every run is a real model call that
counts against that account**. LibreOffice and `openpyxl` are needed to check the exports. From the repo
root:

```sh
pnpm install && pnpm canvas
cargo build --release --target x86_64-unknown-linux-musl -p sheet-canvas
node scripts/evals.mjs --model <model> --case reach-a-goal --runs 1   # one case, once
node scripts/evals.mjs --model <model> --max-cost-usd 40              # every case, three runs each
node scripts/evals-scores.mjs                                         # all models side by side
```

`scripts/evals.mjs` passes on any other option of `claude plugin eval`. The scores of a whole run are
kept in `evals/scores/<model>.json`: commit that file. `evals/results/` holds the full report and stays
out of git. The `Evals` workflow does the same from the Actions page, with the model as its input and the
`ANTHROPIC_API_KEY` secret.

The rubrics are judged by one fixed model, so that scores of different models can be compared. When you
change it (`--judge-model`), score the other models again.

## Without a model

Both run in CI before a pull request is merged.

- `node scripts/evals-check.mjs` prepares each case, opens its workbooks and plays its solution on the
  engine. It takes a few seconds, after `cargo build -p sheet-canvas`.
- `node scripts/evals.mjs --rehearse` is the whole run, `claude plugin eval` included, with a script on
  this computer in place of the model. It plays each case twice.

They check what makes a score worth reading:

- **No grader passes when nothing was done**, unless it guards something that Claude must leave alone. A
  guard's name starts with `keeps`, `leaves`, `does-not` or `loads-no`.
- **Every grader passes when the task was solved** by the case's `solution.json` and `reply.md`.

Neither says anything about how well a model does, nor whether a judge reads a rubric rightly.

## Write a case

A case is a folder with:

- `prompt.md`: what the person types, and the limits of the run.
- `graders/`: one check in each file. Prefer a check on a file, a call or a figure in the reply to a
  judge's opinion. A judge sees only the reply, so put the facts it needs in the rubric, with a PASS and a
  FAIL. The `trace` also lists every tool there is, so match a call by its `"name"`.
- `case.yaml` and `fixture.sh`, when it needs files. `fixtures/` has a bakery's plan without mistakes, a
  table of kayak trips and two data files to start from.
- `solution.json`: the calls that solve it, as `[tool, arguments]`. `$version` stands for the version in
  the answer before.
- `reply.md`: an answer that is good enough, when graders read the reply.

Do not check a change to a workbook by its files alone, since it may wait there as a suggestion.
Companies and figures are made up.
