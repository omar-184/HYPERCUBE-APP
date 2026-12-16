//! Compiles the Slint interface and bundles its Arabic translation.
//!
//! Strings are translated without a context, so one entry in
//! `translations/ar/LC_MESSAGES/hc-app.po` covers a text wherever it shows.

use slint_build::{CompilerConfiguration, DefaultTranslationContext};

fn main() {
    let config = CompilerConfiguration::new()
        .with_bundled_translations("translations")
        .with_default_translation_context(DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("compile ui/app.slint");
    println!("cargo:rerun-if-changed=translations");
}
