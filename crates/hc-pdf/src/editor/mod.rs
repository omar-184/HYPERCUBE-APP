//! Editing the text a page already has.
//!
//! [`Document::text_blocks`](crate::Document::text_blocks) finds the
//! paragraphs of a page. Each has a [`Content`]: its letters with their
//! looks, which can be changed like text in an editor. To show changes while
//! someone types, [`Document::edit_block`](crate::Document::edit_block)
//! opens a page and [`Editing::show`] puts the text on it each time; to keep
//! them, [`Document::write_block`](crate::Document::write_block) writes the
//! last text into the document and reads it back.
//!
//! [`Document::things`](crate::Document::things) finds the pictures and drawn
//! shapes, and [`change`] moves, sizes, turns, cuts, recolours, replaces and
//! orders them.
//!
//! Lines nobody touched keep their letters exactly where they were. Changed
//! lines are written with the font the page has, as far as the file holds the
//! letters needed; [`Outcome::replaced`] says when another font was used.
mod arrange;
mod blocks;
mod content;
pub(crate) mod drawing;
pub(crate) mod exact;
mod fonts;
mod lay;
mod page;
mod spacing;
pub(crate) mod things;
mod tokens;
mod write;
pub use arrange::{Line, around, line_up, middle, moved, sized, space_out, turned};
pub use content::{Align, Content, Look, Restyle};
pub use fonts::families;
pub use things::{
    Change, Drawn, Lifted, Thing, ThingKind, Things, add_picture, change, parse, read,
};
pub use write::{Editing, Outcome, SeenLine, TextBlock};
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod things_tests;
