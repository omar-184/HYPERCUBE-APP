//! Queries: data brought in from CSV and Excel files, and cleaned in steps
//! that are kept, so that they can be done again when the file changes.
//!
//! They are Excel's Power Query: the same language (M), kept in the same
//! place of the workbook. Only a small part of the language is known here,
//! what [`run`] lists. A query of a file that uses more stays as it is and
//! says which step cannot be done.
//!
//! - [`m`] reads the language.
//! - [`run`] does the steps.
//! - [`steps`] writes them, and takes them out.
//! - [`mashup`] is the part of a workbook they are kept in.
//!
//! What goes on a sheet is in `book/queries.rs`.

pub(crate) mod m;
pub(crate) mod mashup;
pub(crate) mod run;
pub(crate) mod steps;

#[cfg(test)]
mod tests;
