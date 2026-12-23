# Contributing

1. For a problem, open a [bug report](https://github.com/omar-184/HYPERCUBE-APP/issues/new/choose).
   For a security problem, follow [SECURITY.md](SECURITY.md) instead.
2. For a new feature, open an issue first. A new part of the app needs a short spec that the owner
   approves before it is built.
3. Read [AGENTS.md](AGENTS.md): the rules every change follows (offline, no graphics card, tests and
   an `hc` command for each feature, ready for right-to-left).
4. Set up as in the README under [Development](README.md#development).
5. Before you push, run:

   ```bash
   cargo fmt --all
   cargo clippy --workspace --all-targets
   cargo test --workspace
   ```

Test files must be made up. Never commit a real document with someone's details in it.

Your contribution is published under the project's licence, AGPL-3.0-only.
