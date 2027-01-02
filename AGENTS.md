# Oak

Oak is a coding agent app for Windows and Linux, written in Rust. Its documentation is in
[docs/README.md](docs/README.md). [docs/guide/](docs/guide/getting-started.md) describes how Oak
behaves, [docs/development/](docs/development/build-and-test.md) how it is built, its invariants
and where to change things, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) is the overview.
[docs/PLUGINS.md](docs/PLUGINS.md) is the plugin author guide. Read the docs covering what your
change touches and keep them true with it: [docs/README.md](docs/README.md) lists the docs and
which ones each kind of change updates. Update the owning doc instead of adding a new one or
appending notes. Don't edit README.md.

```sh
cargo check
cargo check -p <crate>   # fast check when editing one workspace crate
```

The app is split into workspace crates under `crates/` (`oak-app`, `oak-macros`, `oak-version`, `oak-sys`, `oak-visuals`,
`oak-render`, `oak-browser`, `oak-protocols`, `oak-providers`, `oak-agent`, and `lspctl`, a fork) plus `sdk/`, `core/`,
and the UI/app library in `src/` (`oak`); `oak-app` holds only the binaries and the version stamp. Use `cargo check -p <crate>` while iterating on a single
crate and `cargo check` once before committing. **Fix every compiler warning** your change
introduces — leave zero warnings. Don't run `cargo clippy` or `cargo build` (debug) as part of
routine work, and don't run repeated builds: build and install ONCE at the end with
`../oak/scripts/install-app.sh`.

**Tests:** Do NOT write new tests or run `cargo test` for normal bug fixes, UI changes, small
features, or refactors. Only add or run tests when the user explicitly asks for them, or when
changing a core invariant (the plugin C ABI in `sdk/`, prefix cache pinning in `oak-agent::prefix`,
smart-context cuts in `oak-agent::rolling`, atomic storage in `oak-agent::store`, or command-safety
guards in `oak-sys::guard`). When tests are needed, run only the targeted test
(`cargo test -p <crate> <name>`), never the full workspace suite in a loop.

There is one target folder, `target/` (gitignored): `target/debug` serves check, tests and dev
runs, and `target/release` serves release builds: `install-app.sh`, or `tools/rustc/cargo.sh build --release`,
not plain `cargo build --release`, which shares no cache of Oak's crates with them. Never create
another target folder (`CARGO_TARGET_DIR`, `--target-dir`, a second `target/install`): the caches
are large and a cold dependency rebuild takes minutes. `target/install` is obsolete and can be
deleted. Keep `target/` warm; it is disposable, but rebuilding all dependencies is slow.

## When you're finished

1. **If you changed Oak** (this repository): **commit first**, then build and install once with
   `../oak/scripts/install-app.sh`. `crates/oak-app/build.rs` stamps the version from
   `git rev-list --count HEAD` and the commit hash of `HEAD` at build time: a build made before
   committing reports the previous commit, and CI's release of the new commit is then offered as
   an update to identical code. The script builds a release in `target/release` and installs it as
   `target/release/oak.exe` here, even while that Oak runs (the running exe is renamed aside to
   `oak-prev-*`); the new one takes over when Oak restarts. If you change anything after
   installing, commit the fix and run the script once more.
2. **If you changed a plugin** (`../oak/plugins/`): build and install it with
   `../oak/scripts/build.sh --release --install <plugin> ...`, which copies it into Oak's
   plugins folder; it loads when Oak next starts.
3. **Push.** Unless the user asks to keep changes local, push the committed work to the branch's
   upstream (`origin/master` here; `origin/main` in `../oak`). If the remote has advanced, rebase
   on it, resolve conflicts and rerun the affected checks before pushing. If that changes code you
   installed, rebuild once after the rebase. Never force-push or include unrelated edits. Confirm
   the push succeeded; if it's blocked, say what remains local and why.
