//! The PDF thread's part of editing: finds the blocks of a page, and keeps a
//! page of its own on which the text is put each time it changes.

use std::path::{Path, PathBuf};

use hc_pdf::Document;
use hc_pdf::editor::{Content, Editing, Outcome, TextBlock};

use super::typing::What;

/// What the interface asks. Pages count from 0.
pub enum Ask {
    /// The blocks of a page.
    Blocks { page: usize },
    /// Opens a page of the file at `path` to change a block of it.
    Begin {
        path: PathBuf,
        page: usize,
        what: What,
        content: Content,
        locked: bool,
    },
    /// Draws the block with this text.
    Show {
        turn: u64,
        content: Content,
        width: u32,
    },
    /// The block is closed.
    End,
}

/// What comes back.
pub enum Told {
    Blocks(usize, Vec<TextBlock>),
    Drawn {
        turn: u64,
        page: usize,
        width: u32,
        pixels: Option<hc_pdf::Bitmap>,
        result: Result<Outcome, String>,
    },
    /// The page could not be opened to change it.
    Closed(String),
}

/// The page that is being changed. The page goes before its file.
struct Open {
    editing: Editing,
    doc: Document,
    page: usize,
    locked: bool,
    /// The block of a locked text was moved: it is no more as in the file.
    touched: bool,
    from: (PathBuf, What, Content),
}

#[derive(Default)]
pub struct Desk {
    open: Option<Open>,
}

fn open(
    path: &Path,
    page: usize,
    what: What,
    content: &Content,
    locked: bool,
) -> hc_pdf::Result<Open> {
    let mut doc = Document::open(path)?;
    // As when it is written.
    doc.hold_spacing(page + 1)?;
    let editing = match what {
        What::Block(i) => doc.edit_block(page + 1, i)?,
        What::New(at) => doc.new_block(page + 1, at, content)?,
    };
    Ok(Open {
        editing,
        doc,
        page,
        locked,
        touched: false,
        from: (path.to_path_buf(), what, content.clone()),
    })
}

impl Desk {
    /// Forgets the page.
    pub fn clear(&mut self) {
        self.open = None;
    }

    /// The page as it stands with the changes, when `page` is the one that
    /// is being changed.
    pub fn render(&self, page: usize, width: u32) -> Option<hc_pdf::Result<hc_pdf::Bitmap>> {
        let open = self.open.as_ref().filter(|o| o.page == page)?;
        Some(open.editing.render(width))
    }

    /// Does what was asked, in order; of several drawings only the last.
    pub fn work(&mut self, asks: Vec<Ask>, file: Option<&Document>, tell: impl Fn(Told)) {
        let last = asks.iter().rposition(|a| matches!(a, Ask::Show { .. }));
        for (i, ask) in asks.into_iter().enumerate() {
            match ask {
                Ask::Blocks { page } => {
                    let found = file.and_then(|d| d.text_blocks(page + 1).ok());
                    tell(Told::Blocks(page, found.unwrap_or_default()));
                }
                Ask::Begin {
                    path,
                    page,
                    what,
                    content,
                    locked,
                } => {
                    self.open = None;
                    match open(&path, page, what, &content, locked) {
                        Ok(o) => self.open = Some(o),
                        Err(e) => tell(Told::Closed(e.to_string())),
                    }
                }
                Ask::Show {
                    turn,
                    content,
                    width,
                } if Some(i) == last => {
                    let Some(o) = &mut self.open else { continue };
                    let result = o.show(&content).map_err(|e| e.to_string());
                    let pixels = o.editing.render(width).ok();
                    tell(Told::Drawn {
                        turn,
                        page: o.page,
                        width,
                        pixels,
                        result,
                    });
                }
                Ask::Show { .. } => {}
                Ask::End => self.open = None,
            }
        }
    }
}

impl Open {
    fn show(&mut self, content: &Content) -> hc_pdf::Result<Outcome> {
        // A text that cannot be written comes without letters: no letters
        // and no move is then a block that is deleted, which the interface
        // says with a width of nothing.
        if self.locked && content.moved == (0.0, 0.0) && content.width > 0.0 {
            if self.touched {
                let (path, what, content) = self.from.clone();
                *self = open(&path, self.page, what, &content, true)?;
            }
            return Ok(Outcome::default());
        }
        self.touched = true;
        self.editing.show(&mut self.doc, content)
    }
}
