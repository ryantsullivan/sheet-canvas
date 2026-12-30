# Experience principles

These hold for every canvas plugin: docs, decks, sheets, designs and motion. They are written once,
here; a plugin's own docs point to this file rather than restating it. What each part of the screen does
is in [UX-STANDARD.md](UX-STANDARD.md), and how a canvas is checked before it is done is in
[UX-REVIEW.md](UX-REVIEW.md). When a principle and a deadline disagree, the
principle wins and the deadline moves.

## 1. Calm

The person's work is the loudest thing on the screen. Chrome is quiet: muted text, hairline borders,
no colour without a meaning. The top bar, status bar and left rail lose their colour while the person
writes long text (`.dc-shell[data-typing]`) and get it back when the pointer moves. A part of them that shows the AI's name or mark keeps its color. Their words stay as easy to
read, since they still work. They stay as they are while the person fills in a cell, a label or another short
field, since a change for a few letters is only flicker. Nothing blinks, pulses, bounces or
counts up, and nothing is there only to decorate. When a view feels busy, take something out before
changing how it looks. Notices float, say what happened and leave on their own when they are good news.

## 2. Plain copy

Write the way a careful colleague talks: short, complete, calm sentences. No exclamation marks
anywhere in the UI, no jokes, no "Oops", no "Successfully". Say what happened and what the person can
do: "The canvas has stopped. Your deck stays here, and is saved once it is back." Name actions with a
verb ("Accept all", "Ask AI"), states with a word ("Saved", "Offline"). Sentence case
throughout. Screen-reader announcements follow the same rules.

## 3. The AI is visibly distinct, never louder than the person

The AI has one colour of its own (`--color-claude`, with `--color-claude-soft` and `--color-claude-text`),
and only the AI uses it. Everything the AI does is marked: its caret and name label, the soft wash on
the passage it is working on, its comments (an avatar in it and a tinted body), its suggestions (a coloured
dot and name), its line in the status bar, the "Ask AI" action. Its marks are small: a dot, a
label, a 14% wash, always with the word "AI", and they hold still. The sparkle stands
beside "Ask AI" and nowhere else. The AI never takes focus, never scrolls the page, never opens a dialog,
never moves the person's caret, and its activity is announced politely (at most once every few
seconds) rather than assertively.

## 4. Suggestions are never silently applied

When the AI, or a person in Suggesting mode, proposes a change, it arrives as a suggestion: the
removed text struck through in red, the added text underlined in green, and a card in the rail with
who, why and Accept / Reject. Nothing changes the document until someone accepts. Bulk actions
("Accept all", "The AI's only") say how many they will settle. Direct edits by the AI are only made
when the person has chosen that mode, and each one can be undone.

## 5. Keyboard first

Every action has a keyboard path, and the common ones have a key shown in their tooltip and menu
(`Kbd`, written for the platform: ⌘ on Mac, Ctrl elsewhere). Focus is always visible (a 2px
`--color-focus` ring), always lands somewhere sensible after an action (the next card, back to the
page), and Escape always backs out one step. Toolbars move with the arrow keys; menus are Radix menus,
never modal (the page is not hidden from assistive tech while one is open, and a click outside only
closes the menu); a skip link leads to the content.

## 6. AA contrast in both themes

Light and dark define the same colour roles. Text reaches 4.5:1 against every surface it sits on;
focus rings and other meaningful marks reach 3:1. `test/tokens.test.ts` checks the pairs, and the
gallery's axe check covers the components. Colour is never the only signal: suggestions also strike
through and underline, states also have a word.

## 7. Reduced motion

Motion only explains a change (a menu growing from its trigger, a card sliding level with its text)
and uses the motion tokens: `--duration-fast` (120ms) for hover and press, `--duration-base` (180ms)
for things appearing, `--duration-slow` (320ms) for the chrome fading; `--easing-standard` in,
`--easing-exit` out. Under `prefers-reduced-motion: reduce` the duration tokens drop to nothing,
and `base.css` stops every animation and transition. Scrolling is instant.

## 8. Density and type

The chrome uses Inter: 13px (`--size-sm`) for controls and cards, 12px (`--size-xs`) for meta, 14px
(`--size-md`) for menus. Controls are 32px tall (26–28px for small ones). Space comes from a 4px scale
(`--space-1` to `--space-8`). The content uses Source Serif 4 at 17px (`--size-body`) with 1.65
leading, headings from 16px to 38px; code uses JetBrains Mono. Three radii (4, 6, 10px) and three
shadows; raised surfaces use `--color-surface-raised`.

## 9. Page width

A standard page is `--measure-page`, 52rem including its padding: about 85 characters of 17px serif
body, close to a printed page, with a rail on each side for the outline and for comments and
suggestions. Wide is an option the person picks (View menu or command), never a default: it grows the
page towards `--measure-wide` (72rem) but never so far that the rails lose their room, and never
narrower than the standard page. Below 1240px the comment rail becomes a side panel opened from a
floating button. Decks and sheets keep the same rails and chrome; their canvas sets its own measure.

## Using the shared patterns

| Pattern                                         | Use it for                                    | Rules                                                                                                                                                                                                                                                                                   |
| ----------------------------------------------- | --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CanvasShell`, `CanvasBody`, `Rail`             | The frame of every canvas                     | One top bar, the content between two rails, one status bar. Pass `typing` so the chrome goes quiet.                                                                                                                                                                                     |
| `TopBarShell`, `Breadcrumb`                     | The top bar                                   | The way to all files and the title on the left, actions on the right, in the order [the standard](UX-STANDARD.md#top-bar-t) gives. No primary buttons in the top bar.                                                                                                                   |
| `ConnectionPill`                                | Whether work is saved                         | Saved, Saving, Connecting, Offline (with "edits kept here" when there are unsynced edits). Say Saved only once the server has acknowledged everything.                                                                                                                                  |
| `ConnectionNotice`                              | The link dropped or came back                 | Inside an always-rendered `ConnectionNoticeSlot`. The offline notice stays while offline; "Back online" leaves after a few seconds.                                                                                                                                                     |
| `StatusBarShell`, `ClaudeStatus`, `StatusGroup` | The status bar                                | The AI's current activity on the left in a few words ("Reading the plan"), counts on the right. Show nothing when the AI is idle.                                                                                                                                                       |
| `Caret`, `caretElement`, `RemoteSelection`      | Where others are                              | Every remote caret carries its owner's name. The AI's is in the AI's colour; people use their colour or the accent.                                                                                                                                                                     |
| `ClaudeWorking` / `.dc-claude-working`          | The passage the AI is reading or editing      | Only while the AI works; it follows the text as anyone edits.                                                                                                                                                                                                                           |
| `SuggestionCard`, `ChangePreview`               | One proposed change                           | Level with its text in the right rail. Accept and Reject on the card; Enter and Backspace on the focused card; focus moves to the next card after settling. `place`, `changes` and `blocked` are for a card that stands apart from its content, has several changes, or is out of date. |
| `ReviewBar`                                     | Many open suggestions                         | Floats at the bottom while any are open: count, previous / next, Accept all / Reject all menus. It moves aside for a `SidePanel` over the content, and for `--dc-beside-left` and `--dc-beside-right`.                                                                                  |
| `ThreadCard` and its parts                      | Comment threads                               | Level with the text in the rail (a `SidePanel` when narrow). A thread to the AI gets `claude` and `ThreadKicker`, which says so. Resolved threads fold to `ResolvedSummary`. `SentToClaude` under a comment that went to the AI.                                                        |
| `Composer`                                      | Writing a comment or reply                    | Mod-Enter posts, Escape leaves it with its words kept, Cancel throws them away. `compact` for replies, so the buttons appear only once the field is used.                                                                                                                               |
| `SidePanel`, `PanelToggle`                      | A rail on narrow screens                      | The panel has a heading and a close button; Escape closes it and returns focus to the content.                                                                                                                                                                                          |
| `Toolbar`, `ToolbarButton`                      | Formatting over a selection, a table, a chart | Arrow keys move along it; the AI's action comes last, in its colour (`tone="claude"`).                                                                                                                                                                                                  |
| `Menu`                                          | Choices behind a button                       | A heading (`MenuLabel`) for groups, radio items for one-of-many settings, keys on the right.                                                                                                                                                                                            |
| `Button`                                        | Actions                                       | Secondary by default, ghost in bars, at most one primary in a view, danger only for deleting.                                                                                                                                                                                           |
| `IconButton`, `Tooltip`, `Kbd`                  | Icon-only actions                             | Always with a label (it is the tooltip and the accessible name) and the key, if there is one.                                                                                                                                                                                           |
| Icons                                           | Every icon                                    | From `@canvas/design/icons` only, 16px in buttons, 14px beside small text, 12px in pills. Add new icons there, not in a plugin.                                                                                                                                                         |

The gallery (`pnpm gallery`) shows each of these in both themes; its
screenshot tests are the reference for how they look.
