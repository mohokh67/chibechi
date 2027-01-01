# Dependencies, build profiles and CI setup

- gpui comes from `zed-industries/gpui` and gpui-component from `longbridge/gpui-kit` (the renamed gpui-component repo; the crate is still `gpui-component`), each pinned to one `rev` in the root `Cargo.toml` (ADR 0003).
- gpui-component asks for gpui `=0.3.0` from crates.io. The root `[patch.crates-io]` points every gpui crate at our pinned git rev, so there is one copy. Bump all the revs together, then check `cargo tree -d | grep gpui` prints nothing.
- `gpui_platform` must keep the `runtime_shaders` feature. This Mac has Xcode Command Line Tools only, with no `metal` compiler, so gpui's offline shader build fails without it. The shaders compile when the app starts.
- The dev profile builds our three crates at `opt-level = 1` (root `Cargo.toml`), and dependencies at 0. A debug Sample then costs closer to a release one (the Process reader about 6.5 ms, not 8). A clean build of our crates and tests takes about 8 s, not 5; a one-line edit still rebuilds in 1 to 2 s. A debugger can show fewer local variables.
- CI (`.github/workflows/ci.yml`) pins Rust in `RUST_TOOLCHAIN`, so a new release's clippy lints never break CI unasked. Bump it on purpose, together with the same line in `release.yml`, and write the license notices anew (`release.md`).
- The required check `ci` runs on Linux, so `chibechi-core` and its tests must build and pass there too. It links the SQLite of the runner (`libsqlite3-dev`). `scripts/setup-release.sh` has the name of the check, so a rename of the job must change both.
- A new or updated dependency also needs new license notices: `release.md` has the command.
- `.github/workflows/audit.yml` runs `cargo audit` each month, with the settings in `.cargo/audit.toml`. `README.md`, "Dependency check", says what to do when it fails.
