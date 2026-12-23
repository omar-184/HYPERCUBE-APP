# Rules for anyone (human or agent) working in this repo

- Keep the app offline: no network calls except the update check (on by default,
  reads only the latest release's number and file list, can be switched off) and
  downloading an update from this repository's releases when the user presses Update.
- Three Office features the owner allowed on 2026-12-22 reach outside the app, each behind its own
  switch that starts off: Zotero (talks to that program on this computer only), dictionary
  and font downloads (the user's browser fetches the file; the app checks it against fixed checksums), and outside
  control (programs on this computer use the open file, through 127.0.0.1 and a secret).
- Links in a slide show open in the browser, only after the app shows the address and the user agrees
  (allowed by the owner on 2026-12-23).
- No GPU requirement anywhere in the default app, OCR included.
- Core crates (`hc-core`, `hc-pdf`, `hc-ocr`, `hc-imaging`, `hc-office`) hold no interface code.
- `unsafe` is denied workspace-wide; a crate that needs it must say why in its docs.
- Every user-facing feature also gets an `hc` command and tests.
- Write code and comments right-to-left ready: never assume left-to-right text.
- Before a module is built, its spec is reviewed and approved by the owner.
- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` before pushing.
