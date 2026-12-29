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
//! Lines nobody touched keep their letters exactly where they were. Changed
//! lines are written with the font the page has, as far as the file holds the
//! letters needed; [`Outcome::replaced`] says when another font was used.
mod blocks;
mod content;
mod fonts;
mod lay;
mod page;
mod spacing;
mod write;
pub use content::{Align, Content, Look, Restyle};
pub use fonts::families;
pub use write::{Editing, Outcome, SeenLine, TextBlock};
#[cfg(test)]
mod tests;
