//! 3D models on the pages of a Word file: see [`crate::models`].

use wordcraft_engine::cmd::objects;
use wordcraft_engine::doc::para::{InlineObject, OBJ};

use super::*;
use crate::models;

/// How wide the camera's view of a new model is, in points.
const VIEW: f64 = 288.0;

impl Word {
    /// The picture that is picked: its file, width and height in points.
    fn picked_picture(&self) -> Option<(Arc<Vec<u8>>, f64, f64)> {
        let (pos, _) = objects::object_selection(&self.s)?;
        let object = self.s.doc.para_at(&pos)?.object_at(pos.off)?;
        let InlineObject::Image { media, w, h, .. } = object else {
            return None;
        };
        let data = self.s.doc.media.get(media.as_str())?;
        Some((data.clone(), f64::from(*w), f64::from(*h)))
    }

    pub(super) fn model_off(&self, id: &str) -> Option<String> {
        let picked = (id != models::INSERT).then(|| self.picked_picture());
        models::tool_off(id, picked.flatten().as_ref().map(|p| p.0.as_slice()))
    }

    pub(super) fn use_model(&mut self, tool: &Tool, given: &[(String, String)]) -> Result<String> {
        if tool.id == models::INSERT {
            let made = models::insert(tool, given)?;
            let told = json!({
                "data": base64(&made.png),
                "width": made.wide * VIEW,
                "alt": models::name(given),
            });
            self.run("insert.picture", told)?;
            // It is picked, to be turned: the caret stands right after it.
            let mut from = self.s.sel.focus.clone();
            if let Some(off) = from.off.checked_sub(OBJ.len_utf8()) {
                from.off = off;
                self.s.sel.anchor = from;
            }
            return Ok(String::new());
        }
        let picked = self.picked_picture();
        let made = models::turn(tool, given, picked.as_ref().map(|p| p.0.as_slice()))?;
        let (_, w, h) = picked.unwrap_or_default();
        let mark = self.s.undo_mark();
        self.run("picture.change", json!({ "data": base64(&made.png) }))?;
        let size = json!({
            "width": w * made.wide, "height": h * made.high, "lockAspect": false,
        });
        let sized = self.run("picture.size", size);
        self.s.merge_undo_since(mark);
        sized?;
        Ok(models::told(&made.png).unwrap_or_default())
    }
}
