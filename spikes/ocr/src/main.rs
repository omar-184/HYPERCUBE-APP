//! OCR spike: run OCRia-nano-1 through the `liteparse` crate from Rust.
//!
//! Usage: `ocr-spike <file>...` (PDF or image). Prints one JSON line per file
//! with wall time, peak memory and the recognised text. Models are pulled once
//! with `lit models pull ocria-nano` into the LiteParse cache.

use std::time::Instant;

use liteparse::config::OcrBackend;
use liteparse::{LiteParse, LiteParseConfig, OutputFormat};

fn peak_rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map_or(0.0, |kb| kb / 1024.0)
}

#[tokio::main]
async fn main() {
    let workers: usize = std::env::var("OCR_WORKERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let config = LiteParseConfig {
        ocr_enabled: true,
        ocr_backend: Some(OcrBackend::OcriaNano),
        ocr_language: "ara+eng".into(),
        num_workers: workers,
        quiet: true,
        output_format: OutputFormat::Markdown,
        ..LiteParseConfig::default()
    };
    let parser = LiteParse::new(config);
    for path in std::env::args().skip(1) {
        let t = Instant::now();
        match parser.parse(&path).await {
            Ok(r) => println!(
                "{}",
                serde_json::json!({
                    "file": path,
                    "pages": r.pages.len(),
                    "ms": t.elapsed().as_millis(),
                    "peak_rss_mb": peak_rss_mb(),
                    "text": r.text,
                })
            ),
            Err(e) => println!(
                "{}",
                serde_json::json!({"file": path, "error": e.to_string()})
            ),
        }
    }
}
