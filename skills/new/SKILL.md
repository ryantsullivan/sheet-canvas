---
name: new
description: >-
  Create a new sheet-canvas workbook, blank or as a copy of another one, and draft the model with the
  person when they describe it. Use when the person types /sheet-canvas:new.
argument-hint: '"<name>" [what it should answer] | <path.sheet>'
disable-model-invocation: true
---

# New workbook

Arguments: `$ARGUMENTS`

The person wants a new workbook. Follow the core `sheet-canvas` skill for how to build in it.

## 1. Read the arguments

- A path ending in `.sheet`, such as `plans/fleet.sheet`: use that path. If it exists, say so and open
  it instead.
- A name: use it, and build the path from it.
- "Like" or "from" another workbook: copy that one with `from`. `list_workbooks` finds it.
- Nothing: ask in one line what the workbook should answer.

## 2. Choose the path

Lowercase words joined by hyphens, ending in `.sheet`: `Bike share plan` becomes
`bike-share-plan.sheet`. Put it where the project keeps such files, beside other workbooks when there
are any, or else in `sheets/`. Never write over a folder that exists.

## 3. Choose the kit

One installed brand kit is used without asking. When `list_kits` shows several, ask which one, unless
the project's other workbooks all use the same.

## 4. Create it

Call `new_workbook` with sheet names that fit the question, such as Inputs, Plan and Summary, or a single
sheet for a simple list. Say the path in one line, and give the person the canvas link when the answer
has one.

## 5. Draft the model

When the person said what it should answer, build it now: inputs first, then the calculations, then the
summary, and look at each sheet. Where a number is missing, put in a sensible one, mark its source as an
assumption, and list those at the end so the person can correct them. When they gave only a name, ask in one
sentence what the workbook should answer.
