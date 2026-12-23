//! The licences of everything inside a copy of Hypercube.
//!
//! The words are part of the program itself, so every copy carries them on
//! every system, as the licences ask. `tools/make-licences.py` makes the
//! files in `licences/`; it must run again when a package changes, and a
//! test below fails until it did.

/// The licences of one part of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Licence {
    /// The short name `hc licences NAME` takes.
    pub name: &'static str,
    /// What it covers, in one line of English.
    pub covers: &'static str,
    /// The licences in full.
    pub text: &'static str,
}

/// What the licence of the OCR models asks everyone who uses them to know.
/// It is shown in Settings, by `hc licences` and in the README.
pub const OCR_LIMITS: &str = "\
The models that read text in pictures and scans (OCRia-nano, by LlamaIndex) have limits of their own.
You may use them for yourself and for research. You may not use them at work if your employer earned
more than 2 million US dollars in the last year, or raised more than that from investors, and nobody
may use them in a product that competes with LlamaIndex's own document tools.
Models and licence: https://huggingface.co/llamaindex/OCRia-nano
To ask for more: https://www.llamaindex.ai/contact";

/// Every part, in the order the app shows them.
pub const ALL: [Licence; 7] = [
    Licence {
        name: "hypercube",
        covers: "Hypercube itself (GNU Affero General Public License 3)",
        text: include_str!("../../../LICENSE"),
    },
    Licence {
        name: "ocr-models",
        covers: "The OCR models, with limits on use at work",
        text: include_str!("../../../licences/ocr-models.txt"),
    },
    Licence {
        name: "parts",
        covers: "Fonts, icons and code taken from other projects",
        text: include_str!("../../../THIRD-PARTY-NOTICES.md"),
    },
    Licence {
        name: "editors",
        covers: "The engines of the Word, Excel and PowerPoint editors",
        text: include_str!("../../../licences/editors.txt"),
    },
    Licence {
        name: "pdfium",
        covers: "PDFium, which reads and draws PDF files",
        text: include_str!("../../../licences/pdfium.txt"),
    },
    Licence {
        name: "onnxruntime",
        covers: "ONNX Runtime, which runs the OCR models",
        text: include_str!("../../../licences/onnxruntime.txt"),
    },
    Licence {
        name: "packages",
        covers: "The Rust packages inside the programs",
        text: include_str!("../../../licences/packages.txt"),
    },
];

/// The licences of the part called `name`.
pub fn find(name: &str) -> Option<&'static Licence> {
    ALL.iter().find(|l| l.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packages of Cargo.lock in one number, as tools/make-licences.py
    /// counts it (FNV-1a, 64 bits; our own packages left out).
    fn package_mark(lock: &str) -> String {
        let value = |block: &str, key: &str| -> String {
            let start = format!("{key} = \"");
            let line = block.lines().find(|l| l.starts_with(&start)).unwrap();
            line[start.len()..].trim_end_matches('"').to_string()
        };
        let mut mark = 0xcbf2_9ce4_8422_2325_u64;
        for block in lock.split("[[package]]").skip(1) {
            let name = value(block, "name");
            if name.starts_with("hc-") {
                continue;
            }
            for byte in format!("{name} {}\n", value(block, "version")).bytes() {
                mark = (mark ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        format!("{mark:016x}")
    }

    #[test]
    fn the_package_list_matches_the_packages() {
        let mark = package_mark(include_str!("../../../Cargo.lock"));
        let packages = find("packages").unwrap().text;
        assert!(
            packages.contains(&format!("Packages: {mark})")),
            "packages changed: run tools/make-licences.py and commit licences/ (now {mark})"
        );
    }

    #[test]
    fn the_downloaded_parts_match_what_is_pinned() {
        let pinned = |script: &str, start: &str| -> String {
            let line = script.lines().find(|l| l.starts_with(start)).unwrap();
            line[start.len()..].trim_matches('"').to_string()
        };
        let release = pinned(include_str!("../../../scripts/fetch-pdfium.sh"), "release=");
        assert!(
            find("pdfium")
                .unwrap()
                .text
                .contains(&format!("(release {release})"))
        );
        let ort = pinned(include_str!("../../../scripts/fetch-ocr-models.sh"), "ort=");
        let version = ort.rsplit("/v").next().unwrap();
        let text = find("onnxruntime").unwrap().text;
        assert!(text.contains(&format!("ONNX Runtime {version}\n")));
        let android = include_str!("../../../scripts/build-android.sh");
        assert_eq!(pinned(android, "ort_version="), version);
    }

    #[test]
    fn every_part_carries_its_licence() {
        for (name, words) in [
            ("hypercube", "GNU AFFERO GENERAL PUBLIC LICENSE"),
            ("ocr-models", "more than two million US Dollars"),
            ("parts", "SIL OPEN FONT LICENSE"),
            ("parts", "LiteParse"),
            ("editors", "Copyright 2000-2018 by Kevin Atkinson"),
            ("pdfium", "FreeType"),
            ("onnxruntime", "Copyright (c) Microsoft Corporation"),
            ("packages", "\nslint "),
        ] {
            let text = find(name).unwrap().text;
            assert!(text.contains(words), "{name} lacks {words:?}");
        }
        // the README says the same as the app
        let readme = include_str!("../../../README.md").replace(['\n', '\r'], " ");
        assert!(readme.contains("more than 2 million US dollars"));
    }
}
