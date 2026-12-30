# How a canvas is reviewed

Every canvas goes through this review before it is called done, and again after a large change to what
people see. It checks the canvas against [the UX standard](UX-STANDARD.md), and against the best apps
people already use. All canvases run it the same way, so that a pass means the same thing.

The bar is a consumer product that people choose, not a tool that they put up with.

## Who does it

- The **builder** made the canvas or its polish. They do the first round and fix what is found.
- The **fresh reviewer** did not build any of it, and does the round that counts. They use the built
  plugin before they read its code, its docs or the builder's findings.

## The rounds

### 1. Use it as a first-time user

Build the plugin as it ships, and start from an empty project. Do these tasks with only what is on the
screen. Write down every pause, wrong guess, surprise and ugly moment as it happens, before looking up why.

1. Install it from its README, and make a first file by asking the AI.
2. Make a second one from the home page, with no help from the AI.
3. Make something real of the canvas's kind, about 15 minutes of work: a two-page memo, a six-slide deck, a
   budget with a chart, a landing page, a ten-second scene.
4. Change how it looks: text, colour, size, order.
5. Do five of those things again with only the keyboard, then five from the right-click menu.
6. Ask the AI for a change to one part. Watch it work, then accept one suggestion and reject another.
7. Comment, reply, resolve, and find the comment again.
8. Make mistakes: delete the wrong thing, paste something odd, close the tab in the middle of a word, stop
   the engine. Get everything back.
9. Export it, and open the result in the app it is meant for.
10. Do tasks 2 and 4 again in the dark theme, in a window 720 pixels wide, and at 200% zoom.

### 2. Compare it with the best

Pick the two or three apps that people would otherwise use for this kind of work. Do the same tasks in
them, or go by their public guides where they cannot be used, and say which you did. For each task, say
whether the canvas is **better**, **as good** or **worse**, and what makes the difference. Name the apps
in the review notes, not in the repository.

Then ask the two questions a checklist cannot:

- Which part would a person show to a friend?
- Which part would make them go back to the app they had?

### 3. Go through the standard

Go through every rule of the standard and mark it **holds**, **falls short** or **does not apply**, with
why. "Holds" needs something seen: a picture, a test or a step that was done. Look at every state, not only
the usual one: empty, one, many, long, loading, failed, offline, read-only, selected, several selected, and
the AI at work.

Then look at each view once more only to take things away. Cover every line of text, border, badge, icon and color in
turn, and ask whether someone could still do what they came for. What nobody would miss is a finding (L8 to L12, X10,
X11, C10).

Look at pictures at full size, in both themes and at 1440, 1024 and 720 pixels wide. Reading code does
not count as looking.

### 4. List and rank

One list, worst first. Each finding says what a person sees, how to see it again, which rule or comparison
it falls short of, and has a picture.

| Rank        | What it means                                                                                                      |
| ----------- | ------------------------------------------------------------------------------------------------------------------ |
| **Blocker** | Work is lost or wrong, a task cannot be finished, or someone using a keyboard or screen reader is shut out         |
| **Major**   | A first-time user would stop, guess wrong or think less of it; a Must rule falls short; or worse than the best app |
| **Minor**   | Only someone looking closely would notice                                                                          |

When in doubt between two ranks, take the higher one.

### 5. Fix

Fix blockers and majors first, then minors. Fix the cause: if a fault could be in every canvas, fix it in the
shared part here. Each fix that a test can hold gets a test. Take the same picture again after it.

### 6. Check again

The fresh reviewer does rounds 1 to 4 on the fixed build, all of them, since fixes break other things. This
goes on until it passes. After three rounds by the same reviewer, a new one takes over, because they are no
longer fresh.

## What counts as passing

All of these, on one build of the main branch:

- [ ] A fresh reviewer finished every task of round 1 without help.
- [ ] No blocker and no major is open.
- [ ] Every Must rule holds or does not apply. Every Should rule that does not hold has a written reason.
- [ ] No task is worse than in the best app, and at least one is better. Where an app does something this
      canvas has decided not to do, the plan says so.
- [ ] Every minor is fixed, or listed with why it can wait. Ten or more open minors is not a pass.
- [ ] The automated checks pass: the tests, axe on every view and state in both themes, and pictures at the
      three widths.
- [ ] The README and its pictures show the canvas as it is now.

The reviewer says "passes" or "does not pass yet". There is no "passes with remarks".

## What is kept

In the plugin's repository, `docs/UX-REVIEW.md` holds the latest review only, in this form:

```md
# UX review

Standard: canvas-design at <commit>. Build: <commit>. Round <n>, <date>. Result: passes | does not pass yet.

## Tasks

| Task | Finished without help | Against the best apps | Notes |

## Rules

Only those that fall short or do not apply, each with why. All others hold.

## Findings

| Id | Rank | What a person sees | Rule | Fixed in |

## Can wait

| What | Why |
```

Before and after pictures are kept with the project, outside the repository, in one folder for each round.
They have the same name in both, start with the finding's id, and are taken at twice the pixel density:
`round-1/before/03-side-panel-dark.png` and `round-1/after/03-side-panel-dark.png`. The pull request that
fixes a finding shows the pair or says where it is.
