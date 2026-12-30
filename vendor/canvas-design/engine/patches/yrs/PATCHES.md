# What is changed here

This is [yrs](https://github.com/y-crdt/y-crdt) 0.28.2, the Rust port of Yjs, under its own license
(`LICENSE`), without its integration tests and benchmarks. Changed:

- `src/undo.rs`, `try_process`: undoing one change after another kept only a part of the text, at
  random. What comes back can be one block with what is next to it, so undoing the change before that
  took both away. Only the part that belongs to the change goes now. What comes back also does so in
  the order of the document, and no longer in that of a hash set.
- `src/undo.rs`, `Options::keep_others`: new. Undoing a change that made a paragraph can leave it where
  someone else has written in it since, with their words. Off unless it is asked for.
- `src/undo.rs`, `UndoManager::undo_open`: new. Undoes the last step that still counts, and passes over the others.
  What those put into its blocks goes with it. In blocks of others it can leave the places where the words are not
  as the step left them any more.
- `src/undo.rs`, `UndoManager::redo_last`: new. The same for a step that is redone.
- `src/undo.rs`, `UndoManager::count_copies`: new. Text that another peer deleted and brought back is a copy with
  other ids. Counted to the step that made the text, it goes with that step.
- `src/types/text.rs`, `insert_format`: a format that starts right after the changed text is left as it
  is, as in Yjs. Taking the change back could take that format with it.
- `src/types/text.rs`, `clean_format_gap`: the formats to clean up are those that Yjs cleans up.
- `src/types/mod.rs`, `Attrs`: a map that keeps its order (`indexmap`), as in Yjs, and no longer a hash map. Several
  formats were written in a random order, and undoing one of them then had one of two results.

With these, the unit tests of yrs give the same results as without. To move to a newer version, copy its
`src`, make these changes again where they are still needed, and run the tests of `canvas-engine`.
