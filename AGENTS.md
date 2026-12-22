# Rules for anyone (human or agent) working in this repo

- Keep the app offline: no network calls except the update check (on by default,
  reads only the latest release's number and file list, can be switched off) and
  downloading an update from this repository's releases when the user presses Update.
- No GPU requirement anywhere in the default app, OCR included.
- Core crates (`hc-core`, `hc-pdf`, `hc-ocr`, `hc-imaging`, `hc-office`) hold no interface code.
- `unsafe` is denied workspace-wide; a crate that needs it must say why in its docs.
- Every user-facing feature also gets an `hc` command and tests.
- Write code and comments right-to-left ready: never assume left-to-right text.
- Before a module is built, its spec is reviewed and approved by the owner.
- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` before pushing.
