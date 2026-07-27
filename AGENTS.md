## Agent skills

### Issue tracker

Issues live in this repo's GitHub Issues (via `gh`). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout — root `CONTEXT.md` + `docs/adr/`. See `docs/agents/domain.md`.

## Cursor Cloud specific instructions

Satty is a single Rust + GTK-4/libadwaita screenshot annotation GUI app (Wayland/X11). There is one service (the app itself); no backend/db.

- Toolchain: the crate is `edition = "2024"`, which needs Rust >= 1.85. The pre-baked toolchain is `rustup default stable` (system-wide at `/usr/local/cargo`); don't pin to the old 1.83.
- System libs already installed in the snapshot: `libgtk-4-dev libadwaita-1-dev libepoxy-dev libfontconfig-dev libgl1-mesa-dev pkg-config`. If a build fails with a missing `.pc`, reinstall these via apt.
- Standard commands (see `Makefile` / `CONTRIBUTING.md`): build = `make build` (debug) / `make build-release`; lint = `cargo fmt --all --check` and `cargo clippy --all-features --all-targets -- -D warnings`; tests = `cargo test --all-features` (a handful of unit tests in `src/sketch_board.rs`). `make fix` auto-applies fmt+clippy.
- Note: `make build` uses the `ci-release` feature, which writes generated shell `completions/` and `man/` into the repo tree (from `build.rs`); a plain `cargo build` does not. These generated dirs are gitignored.
- Running the GUI: it requires a display. In this environment an X11 display is available on `DISPLAY=:1`. Satty needs an input image, e.g. `satty --filename <img.png>`; it does not open without `-f`. Read from stdin with `-f -`. Save output with `-o <path>` (or configure `output-filename`).
