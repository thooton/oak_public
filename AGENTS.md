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
```

`cargo check` is the quick compile check; run `cargo clippy --all-targets` once when you want lint
coverage. Don't run `cargo build` (debug) unless you need `target/debug/oak`, and don't run repeated
builds: build and install ONCE at the end with `../oak/scripts/install-app.sh`.

Don't add or run tests unless the work is complex enough to need them (`cargo test`, or
`cargo test <name>` for the ones it touches).

There is one target folder, `target/` (gitignored): `target/debug` serves tests, clippy and dev
runs, and `target/release` is shared by `cargo build --release` and `install-app.sh`. Never create
another target folder (`CARGO_TARGET_DIR`, `--target-dir`, a second `target/install`): the caches
are large and a cold dependency rebuild takes minutes. `target/install` is obsolete and can be
deleted. Keep `target/` warm; it is disposable, but rebuilding all dependencies is slow.

## When you're finished

1. **If you changed Oak** (this repository): **commit first**, then build and install once with
   `../oak/scripts/install-app.sh`. `build.rs` stamps the version from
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
