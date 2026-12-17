//! The [`Recognizer`] trait and the OCRia-nano engine behind it.
//!
//! The app never downloads models. They ship next to the program (in an
//! `ocr-models` folder) or are named by `HC_OCR_MODELS`; ONNX Runtime ships
//! in `ocr-models/runtime` or is named by `HC_ORT_LIB`.

use std::path::{Path, PathBuf};

use crate::ocria::{OcrResult, OcriaEngine, OcriaOptions};

/// Why OCR could not run.
#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    /// The model files or ONNX Runtime were not found.
    #[error("OCR models not found: {0}")]
    Missing(String),
    /// The engine failed on load or on a page.
    #[error("OCR engine: {0}")]
    Engine(String),
    /// The picture could not be used.
    #[error("picture: {0}")]
    Picture(String),
}

/// One line of text the engine read, in picture pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The text in reading (logical) order.
    pub text: String,
    /// The line's four corners along its text: start-top, end-top,
    /// end-bottom, start-bottom (for a turned page these are turned too).
    pub quad: [[f32; 2]; 4],
    /// Upright box: [left, top, right, bottom].
    pub bbox: [f32; 4],
    /// The engine's score from 0 to 1. A good score alone never means a
    /// reading is right.
    pub score: f32,
    /// Word boxes in reading order, when the engine measured them.
    pub words: Vec<Word>,
}

/// One word inside a [`Line`].
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    /// The word.
    pub text: String,
    /// Box: [left, top, right, bottom].
    pub bbox: [f32; 4],
}

/// Anything that reads lines of text from an RGB picture. The app talks
/// only to this trait, so another engine can be added for one script later.
pub trait Recognizer: Send + Sync {
    /// A short name for logs and `hc doctor`.
    fn name(&self) -> &str;
    /// Read the lines of one RGB picture (`width * height * 3` bytes).
    fn read(&self, rgb: &[u8], width: u32, height: u32) -> Result<Vec<Line>, OcrError>;
}

/// Where the model files and ONNX Runtime are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Models {
    /// The folder with `det.onnx`, `router.onnx` and the readers.
    pub dir: PathBuf,
    /// The ONNX Runtime shared library.
    pub runtime: PathBuf,
}

/// ONNX Runtime's file name on this system.
pub const RUNTIME_FILE: &str = if cfg!(windows) {
    "onnxruntime.dll"
} else if cfg!(target_os = "macos") {
    "libonnxruntime.dylib"
} else {
    "libonnxruntime.so"
};

impl Models {
    /// Models in `dir`, with ONNX Runtime in `dir/runtime` unless
    /// `HC_ORT_LIB` names it.
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let runtime = std::env::var_os("HC_ORT_LIB")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("runtime").join(RUNTIME_FILE));
        Self { dir, runtime }
    }

    /// Find the bundled models: `HC_OCR_MODELS`, else `ocr-models` next to
    /// the program. Nothing is downloaded.
    pub fn find() -> Result<Self, OcrError> {
        let mut tried = Vec::new();
        if let Some(d) = std::env::var_os("HC_OCR_MODELS") {
            tried.push(PathBuf::from(d));
        }
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            tried.push(exe_dir.join("ocr-models"));
        }
        for d in &tried {
            let m = Self::in_dir(d);
            if m.ready() {
                return Ok(m);
            }
        }
        Err(OcrError::Missing(format!(
            "looked in {}",
            tried
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )))
    }

    /// Whether the detector, the router, the Latin reader and ONNX Runtime
    /// are all there.
    pub fn ready(&self) -> bool {
        ["det.onnx", "router.onnx", "rec_latin.onnx"]
            .iter()
            .all(|f| self.dir.join(f).is_file())
            && self.runtime.is_file()
    }
}

/// OCRia-nano-1 on ONNX Runtime, CPU only.
pub struct Ocria {
    engine: OcriaEngine,
}

impl Ocria {
    /// Load the models. `threads` 0 lets ONNX Runtime choose.
    pub fn load(models: &Models, threads: usize) -> Result<Self, OcrError> {
        if !models.ready() {
            return Err(OcrError::Missing(models.dir.display().to_string()));
        }
        let opts = OcriaOptions {
            threads,
            ..OcriaOptions::default()
        };
        let engine = OcriaEngine::load(&models.dir, Some(&models.runtime), opts)
            .map_err(|e| OcrError::Engine(e.to_string()))?;
        Ok(Self { engine })
    }
}

fn line_of(r: OcrResult) -> Line {
    let [x0, y0, x1, y1] = r.bbox;
    Line {
        text: r.text,
        quad: r
            .polygon
            .unwrap_or([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]),
        bbox: r.bbox,
        score: r.confidence,
        words: r
            .words
            .into_iter()
            .map(|w| Word {
                text: w.text,
                bbox: w.bbox,
            })
            .collect(),
    }
}

impl Recognizer for Ocria {
    fn name(&self) -> &str {
        "OCRia-nano-1"
    }

    fn read(&self, rgb: &[u8], width: u32, height: u32) -> Result<Vec<Line>, OcrError> {
        if rgb.len() != width as usize * height as usize * 3 {
            return Err(OcrError::Picture(format!(
                "{} bytes for {width}x{height}",
                rgb.len()
            )));
        }
        let lines = self
            .engine
            .run(rgb, width, height)
            .map_err(|e| OcrError::Engine(e.to_string()))?;
        Ok(lines
            .into_iter()
            .filter(|r| !r.text.trim().is_empty())
            .map(line_of)
            .collect())
    }
}
