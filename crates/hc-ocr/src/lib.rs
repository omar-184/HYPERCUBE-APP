//! OCR pipeline built on OCRia-nano-1 (ONNX, CPU only) through `ort`.
//!
//! The engine sits behind one interface so Tesseract or PP-OCR can replace
//! it per script. Large GPU models (such as OXR) are never the default.

use hc_core::{ComponentInfo, Readiness};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-ocr",
        purpose: "OCR for English and Arabic with layout, tables and figures",
        phase: 3,
        readiness: Readiness::Planned,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn info_names_this_crate() {
        assert_eq!(super::info().name, env!("CARGO_PKG_NAME"));
    }
}
