# Reviewer checklist

Read the workbook as someone who did not build it, from the outputs back to the inputs. Report what
you find with cell addresses. Do not change anything.

## The answer

- The workbook says which question it answers, and the watched outputs answer it.
- Every output can be explained back to inputs. Name any number that cannot.
- The same figure shown in two places is the same number, for the same period and in the same unit.

## Inputs and assumptions

- Every assumption is an input cell, used by name or address, and never typed inside a formula.
- Every assumption has a source or a comment that says it needs one.
- Units and periods are stated where a reader would look for them: in the label or the header.
- Nothing that looks like an input is left unused.

## Calculations

- A row or column uses one formula all the way across. Explain each cell that breaks the pattern.
- Totals include every line they should, and only those. Check the first and last rows of each range.
- Growth, discounting and averages start in the right period and are not applied twice.
- Rounding happens for display, not inside a chain of calculations.

## Checks and stress

- There is a check for each total that must tie, and all of them pass.
- On a copy, set the main drivers to zero, to half and to double. The outputs move in the direction
  you expect, and nothing turns into an error.

## Presentation

- Inputs, calculations, links and outputs use their style roles, so the structure reads at a glance.
- Number formats suit the figures: no more decimals than the inputs support, and one style per row.
- Each chart has a title that says what it shows, and it draws from the cells it claims to.
