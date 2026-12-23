//! The name on comments and tracked changes, as other people see it in the
//! file: the person's own, once they have given it.

use std::sync::RwLock;

/// Signs for who gave no name.
const NOBODY: &str = "Hypercube";

static NAME: RwLock<String> = RwLock::new(String::new());

/// Signs with `name` from now on; empty takes the name away.
pub fn set(name: &str) {
    if let Ok(mut kept) = NAME.write() {
        *kept = name.trim().to_string();
    }
}

/// The name to sign with.
pub fn name() -> String {
    match NAME.read() {
        Ok(kept) if !kept.is_empty() => kept.clone(),
        _ => NOBODY.into(),
    }
}

/// The tools that write that name into the file.
const SIGNED: [&str; 8] = [
    "review.newComment",
    "review.reply",
    "review.editComment",
    "review.trackChanges",
    "review.newNote",
    "review.replyComment",
    "comment.add",
    "comment.reply",
];

/// Whether a tool writes that name into the file.
pub fn signs(tool: &str) -> bool {
    SIGNED.contains(&tool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_that_sign_are_real_ones() {
        let all: Vec<&str> = [
            crate::word::Word::tools(),
            crate::book::Book::tools(),
            crate::deck::Deck::tools(),
        ]
        .iter()
        .flat_map(|t| t.iter().map(|t| t.id))
        .collect();
        for id in SIGNED {
            assert!(all.contains(&id), "{id}");
        }
        assert!(!signs("review.nextComment"));
    }
}
