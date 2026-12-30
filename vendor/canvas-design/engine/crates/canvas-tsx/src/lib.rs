//! TSX for the canvases that keep their work as React code.
//!
//! - [`compile`] turns one TSX file into the JavaScript module a page runs. Every element carries a
//!   stable `data-dc-id`, so a click on the page finds the JSX that drew it, and the answer lists
//!   those elements with what the source says about them.
//! - [`apply_edits`] writes direct edits (text, props, style, moves, removals) back into the source.
//!   The syntax tree says where a change goes, only those characters change, and the result is read
//!   again to prove that it says what was asked. An edit the code cannot take safely comes back as a
//!   [`Refusal`], for the canvas to turn into a suggestion.
//! - [`follow_ids`] finds the same elements after someone else changed the file, so comments and
//!   links anchored to an id can move with them.
//! - [`read`] lists the plain values a file writes, each with the names it is given under, so a canvas
//!   can hold the code to a design system.
//! - [`copy_elements`] takes elements out of one file so that they can be inserted in another.
//! - [`link`] turns any file of an app or a package into the body of a function that a page can call
//!   with `require`, and [`components`] lists the React components a file exports.
//! - [`timeless`] finds where the code of an animated scene reads the clock, random numbers or the network.
//! - Code that does not parse comes back as [`Diagnostic`]s with a line, a column and an excerpt.
//!
//! Nothing here reads files, runs the code or decides which imports are allowed: [`Compiled`] lists
//! the imports and exports, and the canvas checks them. `engine/ARCHITECTURE.md` explains the ids.

mod changed;
mod compile;
mod components;
mod copy;
mod data;
mod diagnostic;
mod edit;
mod follow;
mod link;
mod parse;
mod read;
mod timeless;
mod tree;

pub use compile::{CompileOptions, Compiled, Import, ImportedName, Tweak, compile};
pub use components::{Component, Prop, components};
pub use copy::{Copied, CopiedElement, copy_elements, own_props, write_out};
pub use data::Datum;
pub use diagnostic::{Diagnostic, Diagnostics, Severity};
pub use edit::{
    Around, Copy, Edit, EditError, Edited, GroupTag, Reason, Refusal, SomeWords, apply_edits,
};
pub use follow::follow_ids;
pub use link::{Linked, Require, link};
pub use parse::{MAX_LINKED_BYTES, MAX_SOURCE_BYTES};
pub use read::{Literal, Reading, read};
pub use timeless::timeless;
pub use tree::{Element, ID_ATTR, Items, Said, Setting, outline};
