//! 3D models on sheets: see [`crate::models`].

use super::*;
use crate::models;

/// How wide the camera's view of a new model is, in the sheet's dots.
const VIEW: f64 = 384.0;

impl Book {
    /// The model that is chosen, or the only one on the sheet: its number,
    /// its picture's file, and its size.
    fn model(&self) -> Option<(u32, Arc<Vec<u8>>, f64, f64)> {
        let mut all = (self.sheet().images.iter())
            .filter(|i| self.chosen.is_none_or(|id| id == i.id))
            .filter(|i| models::is_model(&i.data));
        let i = all.next().filter(|_| all.next().is_none())?;
        let (w, h) = (f64::from(i.anchor.width), f64::from(i.anchor.height));
        Some((i.id, i.data.clone(), w, h))
    }

    pub(super) fn model_off(&self, id: &str) -> Option<String> {
        let here = (id != models::INSERT).then(|| self.model());
        models::tool_off(id, here.flatten().as_ref().map(|p| p.1.as_slice()))
    }

    pub(super) fn use_model(&mut self, tool: &Tool, given: &[(String, String)]) -> Result<String> {
        if tool.id == models::INSERT {
            let made = models::insert(tool, given)?;
            let told = json!({
                "base64": crate::word::base64(&made.png),
                "width": made.wide * VIEW,
                "height": made.high * VIEW,
                "alt": models::name(given),
            });
            let done = (self.run("insert.picture", told)).map_err(tools::plainly)?;
            self.chosen = done["image"].as_u64().and_then(|id| id.try_into().ok());
            return Ok(String::new());
        }
        if self.sheet().protection.is_some() {
            return Err(OfficeError(
                "The sheet is protected. Unprotect it first".into(),
            ));
        }
        let here = self.model();
        let made = models::turn(tool, given, here.as_ref().map(|p| p.1.as_slice()))?;
        let Some((id, _, w, h)) = here else {
            return Ok(String::new());
        };
        let told = models::told(&made.png).unwrap_or_default();
        let (si, data) = (self.at(), Arc::new(made.png));
        let (w, h) = ((w * made.wide) as f32, (h * made.high) as f32);
        self.s
            .grouped("Turn 3D Model", |s| {
                let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
                let sheet = wb.sheets.get_mut(si).map(Arc::make_mut);
                let image = sheet.and_then(|s| s.images.iter_mut().find(|i| i.id == id));
                if let Some(image) = image {
                    image.data = data;
                    image.mime = "image/png".into();
                    (image.anchor.width, image.anchor.height) = (w, h);
                }
                Ok(())
            })
            .map_err(fail)?;
        Ok(told)
    }
}
