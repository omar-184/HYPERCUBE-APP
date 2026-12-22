//! Equations typed in place: a press in one puts the caret in its parts,
//! and keys go to it until the caret leaves.

use serde_json::json;
use wordcraft_engine::Selection;

use super::things::{Frame, near};
use super::{Edit, Move, Rect, Word};
use crate::Result;

impl Word {
    /// Whether the caret is inside an equation.
    pub fn in_equation(&self) -> bool {
        self.s.math.is_some()
    }

    /// A press on an equation goes into it. False when there is none.
    pub(super) fn enter_equation(&mut self, page: usize, x: f32, y: f32) -> bool {
        let layout = self.layout();
        let story = self.s.sel.focus.story;
        let Some((at, inside)) = layout.equation_hit(page, x, y, story) else {
            return false;
        };
        let Ok(inside) = serde_json::to_value(&inside) else {
            return false;
        };
        self.s.close_typing();
        self.s.set_selection(Selection::caret(at));
        self.s.set_page_hint(page);
        self.run("equation.edit", json!({ "pos": inside })).is_ok()
    }

    /// The caret among the parts of the equation, and its place.
    pub(super) fn equation_caret(&mut self) -> Option<Rect> {
        let m = self.s.math.clone()?;
        let layout = self.layout();
        let around = layout.equation_box(&m.at, self.s.page_hint)?;
        let slot = around.math.slot(&m.pos.path, m.pos.off)?;
        Some(Rect {
            page: around.page,
            x: around.x + slot.x,
            y: around.base - slot.y - slot.a,
            w: 1.0,
            h: slot.a + slot.d,
        })
    }

    /// The frame that shows which equation is being written.
    pub(super) fn equation_frame(&mut self) -> Option<Frame> {
        let at = self.s.math.as_ref()?.at.clone();
        let b = self.layout().equation_box(&at, self.s.page_hint)?;
        let (left, right) = (b.x - 3.0, b.x + b.math.width.max(8.0) + 3.0);
        Some(Frame {
            page: b.page,
            corners: vec![
                (left, b.top),
                (right, b.top),
                (right, b.bottom),
                (left, b.bottom),
            ],
            writing: true,
            ..Frame::default()
        })
    }

    /// Moves the caret in the equation; past its ends it leaves it. False
    /// when the move is not one inside an equation.
    pub(super) fn go_in_equation(&mut self, to: Move) -> bool {
        let dir = match to {
            Move::Left => "left",
            Move::Right => "right",
            Move::Up => "up",
            Move::Down => "down",
            Move::LineStart => "home",
            Move::LineEnd => "end",
            _ => {
                self.leave_equation();
                return false;
            }
        };
        let before = self.equation_caret();
        self.run("equation.move", json!({ "dir": dir })).ok();
        // Up from its top line, or down from its last, leaves it too.
        if matches!(to, Move::Up | Move::Down)
            && let (Some(a), Some(b)) = (before, self.equation_caret())
            && near((a.x, a.y), (b.x, b.y), 0.1)
        {
            self.leave_equation();
            return false;
        }
        true
    }

    /// Puts the caret after the equation.
    pub fn leave_equation(&mut self) {
        if self.in_equation() {
            self.run("equation.exit", json!({})).ok();
        }
    }

    /// A key pressed in an equation. None when it is for the text.
    pub(super) fn edit_equation(&mut self, edit: &Edit) -> Option<Result<()>> {
        if !self.in_equation() {
            return None;
        }
        let (id, params) = match edit {
            Edit::Type(t) => ("equation.type", json!({ "text": t })),
            Edit::Backspace | Edit::BackspaceWord => ("equation.backspace", json!({})),
            Edit::Delete | Edit::DeleteWord => ("equation.delete", json!({})),
            Edit::Paragraph | Edit::Line => ("equation.enter", json!({})),
            Edit::Tab => ("equation.move", json!({ "dir": "next" })),
            Edit::BackTab => ("equation.move", json!({ "dir": "prev" })),
            _ => return None,
        };
        Some(self.run(id, params).map(|_| ()))
    }
}
