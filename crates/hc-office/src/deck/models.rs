//! 3D models on slides: see [`crate::models`].

use super::*;
use crate::models;

impl Deck {
    /// The model that is picked, or the only one on the slide: its number,
    /// its picture's file, and its place.
    fn model(&self) -> Option<(u32, Arc<Vec<u8>>, [f64; 4])> {
        let doc = &self.state().doc;
        let of = |id: u32| {
            let shape = self.state().shape(ShapeId(id))?;
            let (ShapeKind::Picture { fill }, Some(at)) = (&shape.kind, shape.xfrm) else {
                return None;
            };
            let data = &doc.media.iter().find(|m| m.id == fill.media)?.data;
            models::is_model(data).then(|| (id, data.clone(), [at.x, at.y, at.w, at.h]))
        };
        let picked = self.picked();
        if !picked.is_empty() {
            return picked.into_iter().find_map(of);
        }
        let things = self.things(self.current());
        let mut all = things.iter().filter_map(|t| of(t.id));
        all.next().filter(|_| all.next().is_none())
    }

    pub(super) fn model_off(&self, id: &str) -> Option<String> {
        let picked = (id != models::INSERT).then(|| self.model());
        models::tool_off(id, picked.flatten().as_ref().map(|p| p.1.as_slice()))
    }

    pub(super) fn use_model(&mut self, tool: &Tool, given: &[(String, String)]) -> Result<String> {
        if tool.id == models::INSERT {
            let made = models::insert(tool, given)?;
            let (w, h) = self.size();
            let (w, h) = (f64::from(w), f64::from(h));
            // As large as PowerPoint makes one, and in the middle.
            let view = (w * 4.0 / 9.0).min(h);
            let (wide, high) = (made.wide * view, made.high * view);
            let name = models::name(given);
            let told = json!({
                "data": base64(&made.png),
                "name": name,
                "alt": name,
                "rect": [(w - wide) / 2.0, (h - high) / 2.0, wide, high],
            });
            return self.run("insert.picture", told).map(|_| String::new());
        }
        let here = self.model();
        let made = models::turn(tool, given, here.as_ref().map(|p| p.1.as_slice()))?;
        let Some((id, _, [x, y, w, h])) = here else {
            return Ok(String::new());
        };
        let (wide, high) = (w * made.wide, h * made.high);
        self.in_one("Turn 3D Model", |d| {
            let told = json!({ "ids": [id], "data": base64(&made.png), "name": "model.png" });
            d.run("picture.change", told)?;
            // It turns around its middle.
            let place = json!({
                "id": id,
                "x": x + (w - wide) / 2.0,
                "y": y + (h - high) / 2.0,
                "w": wide,
                "h": high,
            });
            d.run("shape.setBounds", place).map(|_| ())
        })?;
        Ok(models::told(&made.png).unwrap_or_default())
    }
}
