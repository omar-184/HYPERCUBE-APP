//! Compiles the Slint interface and bundles its Arabic translation; on
//! Windows also puts the icon into the program.
//!
//! Strings are translated without a context, so one entry in
//! `translations/ar/LC_MESSAGES/hc-app.po` covers a text wherever it shows.

use slint_build::{CompilerConfiguration, DefaultTranslationContext};

fn main() {
    let config = CompilerConfiguration::new()
        .with_bundled_translations("translations")
        .with_default_translation_context(DefaultTranslationContext::None)
        // Names of the parts, for the tests that look for a button.
        .with_debug_info(std::env::var("PROFILE").as_deref() == Ok("debug"));
    slint_build::compile_with_config("ui/app.slint", config).expect("compile ui/app.slint");
    println!("cargo:rerun-if-changed=translations");
    println!("cargo:rerun-if-changed=icons");
    // Windows programs carry their icon and version inside the .exe.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/hypercube.ico")
            .set("ProductName", "Hypercube")
            .set("FileDescription", "Hypercube")
            .set("CompanyName", "Hypercube");
        res.compile().expect("add the icon to hypercube.exe");
    }
}
