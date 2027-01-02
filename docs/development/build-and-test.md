# Build and test

How to build, run and test Oak, including the workspace crates, build scripts, command-line modes, test layout and environment variables. Source files: `Cargo.toml`, `.cargo/config.toml`, `crates/oak-app/build.rs`, `crates/oak-sys/build.rs`, `clippy.toml`, `crates/oak-sys/src/cli.rs`, `src/lib.rs`, `src/bench.rs`, `crates/oak-agent/src/startup.rs`, `src/window.rs`, `crates/oak-agent/src/measure.rs`, `crates/oak-agent/src/gateway.rs`, `crates/oak-sys/src/winctl.rs`, `src/tray.rs`, `crates/oak-agent/src/agent/prompt.rs`, and the test modules under `crates/`, `src/` and `sdk/`.

## Requirements

- Rust stable with edition 2024 support. `Cargo.toml` sets `edition = "2024"` and the workspace includes `crates/*` (`oak-app`, `oak-macros`, `oak-version`, `oak-sys`, `oak-visuals`, `oak-render`, `oak-browser`, `oak-protocols`, `oak-providers`, `oak-agent`, `lspctl`), `sdk`, `core`, `core/ffi` and `plugins/hello`.
- For Android, see [Android](#android).
- Windows 10 or 11 with [Git for Windows](https://gitforwindows.org/). Agent commands run in the MSYS bash installed by Git, with Oak's `bin` folder first on `PATH`.
- Linux with X11 or Wayland and `bash`. The release workflow installs `build-essential`, `pkg-config`, `libudev-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libegl1-mesa-dev`, `libgl1-mesa-dev`, `libx11-dev`, `libxi-dev`, `libxcursor-dev`, `libxrandr-dev` and `libxinerama-dev`.
- Optional, for agent tools: Chrome, Chromium, Brave or Edge for FETCH render, SCREENSHOT and the BROWSER kit; `curl` on `PATH` for SEARCH and for the build script's ripgrep download; Blender for the BLENDER kit.
- Optional, for tests: Xvfb, xdotool and ImageMagick on Linux for GUI runs and screenshots; Python with Tk on Windows for `closes_tk_apps_and_cmd_wrappers`; Node.js 18 or later for Code Mode (`OAK_NODE` overrides the executable); `git` and `gh` for `oak git`, `oak gh` and the updater's login fallback.

## Build commands

```sh
cargo check
cargo check -p <crate>
cargo test -p <crate> <name>
cargo run --release
cargo build --release --locked
```

`crates/oak-app/` holds the binaries: `src/main.rs` stamps the version and calls `oak::main` in the root `src/lib.rs`. It is one of the workspace's `default-members`, so plain `cargo build` and `cargo run` in the root include it. The app is split across workspace crates under `crates/` plus `sdk/`, `core/` and root `src/`, so focused edits can type-check a single crate quickly (`cargo check -p oak-providers`, `cargo check -p oak-agent`, etc.). `plugins/hello` is the Rust example plugin; `plugins/hello-c/hello.c` is the C example, compiled by its test.

`cargo check` (or `cargo check -p <crate>`) is the quick compile check: it type-checks without linking or writing an executable. Fix every compiler warning introduced by a change. Run `cargo build` (debug) only when `target/debug/oak` itself is needed. Build and install once at the end with `../oak/scripts/install-app.sh`, after committing so the version and commit match the commit; see [`install-app.sh`](#install-appsh) below.

There is one target folder, `target/` (gitignored): `target/debug` holds checks, tests and dev runs, and `target/release` release builds. Make those with `tools/rustc/cargo.sh build --release`, as `install-app.sh` does ([Oak's own rustc](#oaks-own-rustc)): a plain `cargo build --release` shares only the dependencies with them, and compiles all of Oak's crates. Do not create another target folder (`CARGO_TARGET_DIR`, `--target-dir`, a second `target/install`): each duplicates all dependencies and incremental caches. `target/install` is obsolete and can be deleted. `target/` is disposable, but a cold build of all dependencies takes minutes, so prefer keeping it warm.

The release workflow runs `cargo build --release --locked` on Windows and Linux and does not run the test suite or clippy; see [releases.md](releases.md). `AGENTS.md` asks for `cargo check` with zero compiler warnings while working and one `install-app.sh` build after committing.

### `install-app.sh`

`../oak/scripts/install-app.sh [destination exe]` builds this checkout in release and installs `target/release/oak` (`oak.exe` on Windows) unless another destination is given. The build uses the shared target folder, `${CARGO_TARGET_DIR:-target}` inside this checkout, and [Oak's own rustc](#oaks-own-rustc).

With the default destination the built exe is the installed one. An existing exe there (usually the running Oak, which Cargo cannot overwrite on Windows) is renamed aside to `oak-prev-<date-time>` before the build; older `oak-prev-*` files are removed first, but ones still running stay. If the build fails the old exe is moved back. After the build the script checks `--version`, and another destination gets a copy. The same build also produces the `oak-worker` console binary (`oak-worker.exe` on Windows) in `target/release/`. The new exe takes over when Oak restarts.

Last, the script prunes `target/debug/incremental` and `target/release/incremental`, keeping the most recently used cache of each crate in release and 6 in debug, where check, build and test each have their own. (In release it keeps two named `oak`, which is both the library and the program, and 6 of build scripts, which all share a name.) Cargo keeps one for every mix of build kind, features, profile and dependencies a crate was ever built with and never removes any, so they came to tens of GB in days. One that a running build has open is left alone on Windows. Old files in `target/*/deps` stay; `cargo clean` is what removes those.

Commit before running it: `crates/oak-app/build.rs` stamps the version from `git rev-list --count HEAD` and the commit hash of `HEAD`, so a build of uncommitted changes reports the previous commit, and the release later published by CI for the new commit is then offered as an update to identical code.

### Android

`android/build.sh` builds `target/android/oak.apk`: `crates/oak-android` for `aarch64-linux-android`, the few Java files with `javac` and `d8`, and the resources with `aapt2`. There is no Gradle. It needs the Android SDK (`ANDROID_HOME`, else Android Studio's place for it) with build-tools, a platform and an NDK, a JDK, and `rustup target add aarch64-linux-android`.

- `--install` installs it with adb, on `--serial DEVICE` when several are connected. Google Play Protect warns about the app's old target version; **More details** has **Install anyway**.
- `--plugins DIR` also builds the plugins of a checkout whose `scripts/build.sh` takes `--android` (`../oak`) and packs them in.
- `--emulator` builds `oak-emulator.apk` for a PC's emulator (needs the `x86_64-linux-android` target).
- It is signed with `OAK_KEYSTORE` (password `OAK_KEYSTORE_PASS`), else Android's debug key. Android refuses an update signed with another key than the installed app's.

`cargo check -p oak-android --target aarch64-linux-android` is the quick check, with `CC_aarch64_linux_android` and `AR_aarch64_linux_android` naming the NDK's compilers as the script does. The release workflow builds the app and signs it ([releases.md](releases.md#android-job)), and the app [updates itself](releases.md#on-android) from there.

### Profiles and dependencies

`Cargo.toml` is set up for fast local rebuilds:

- One shared target tree serves every build: `target/debug` for tests, clippy and debug runs, `target/release` for release builds and `install-app.sh`, so release dependencies are built once.
- `[profile.dev]` keeps line tables only (`debug = "line-tables-only"`), and `[profile.dev.package."*"]` sets `debug = false` for dependencies. On Windows a full PDB reached 510 MB and was rewritten at every link.
- `[profile.release]` sets `incremental = true` and `lto = "off"`. Cargo's default, `lto = false`, still runs ThinLTO across a crate's own codegen units, which optimized most of the crate again after any edit (14 of the 17 seconds for a line in the UI). What a change takes is under [Oak's own rustc](#oaks-own-rustc).
- `[profile.release.package]` sets `codegen-units = 1` for all dependencies, `oak-visuals` and `oak-render`. Without LTO nothing is inlined across codegen units, which made frames 19% slower; with these as one unit each, `bench_frames` is within a few percent of a ThinLTO build. Keep Oak's large crates split up, and rerun `bench_frames` when changing this.
- CI sets `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_RELEASE_LTO=false`, so published binaries are full builds with Cargo's default ThinLTO.
- `.cargo/config.toml` links with the `rust-lld` that comes with Rust on Windows (MSVC), which rebuilt `oak`'s test binary two to three times faster than MSVC's `link.exe`.
- Builds in one profile wait for each other ("Blocking waiting for file lock"), and a second session building in the same checkout is the usual reason a quick check seems to take a minute.
- `[profile.dev.package.image]` sets `opt-level = 3` for image decoding and scaling, keeping debug builds and tests quick without optimizing the rest of the crate.
- `reqwest` is built with `rustls-no-provider`, and `rustls` uses the `ring` provider. `api::tls_provider` installs it; every HTTP client must be made through `api::client_builder`. `clippy.toml` sets `disallowed-methods` for `reqwest::Client::builder`, `reqwest::Client::new`, `reqwest::blocking::Client::builder` and `reqwest::blocking::Client::new` so the plain constructors are rejected.

### Oak's own rustc

`tools/rustc/cargo.sh <cargo arguments>` runs Cargo with a driver of rustc's own library (`tools/rustc/main.rs`, `rdr.rs`) in place of `rustc` for Oak's crates, which rebuilds less after an edit. It needs `rustup component add rustc-dev` once (0.7 GB); without that, or if a newer compiler no longer builds it, it says so and runs plain Cargo. CI, `cargo check`, tests and `cargo build` don't use it.

It changes three things about an incremental release build, and not what the code does:

- **Generic code is in the unit of the module it was made for.** rustc puts every copy of `Vec::from_iter` or `egui::Frame::show` of a crate in one unit, which any edit then compiles again. Large units are also cut in parts.
- **A line number is kept only where a panic can tell it**, so moving a function down the file doesn't make it a changed one. Panics say the same places as before (`may_tell` in `main.rs` has the one exception known).
- **A library is not compiled again when nothing it can see of the crates it uses changed** (`rdr.rs`). An edit in a function's body in `oak-agent` compiles `oak-agent` and links; `oak` is skipped. What other crates do see (a signature, a type, a constant, the body of a generic or inlined function, a new function or closure, which renumbers the ones after it) compiles them as always, as does a line that moves a panic in a generic function: keep those out of the large files (below).

Skipping depends on a list of all that rustc writes into a library, so it is on only for the compiler version that list was compared with (`compared` in `cargo.sh`). After a Rust update, compare `rustc_metadata/src/rmeta/encoder.rs` with `api` in `rdr.rs`, then change the version. `OAK_RUSTC_LOG=<file>` has it write what it compiled, what it skipped, and which part of a crate others can see changed.

A whole `build --release` after adding lines to one function (Ryzen 7 3700X, little else running; seconds, median of 3 to 6):

| Edited | rustc | Oak's |
| --- | --- | --- |
| `src/home.rs` | 14.0 | 9.8 |
| `oak-agent`, `agent.rs` | 15.2 | 11.1 |
| `oak-agent`, `store.rs` | 21.2 | 10.2 |
| `oak-providers`, `api.rs` | 16.5 | 8.6 |
| `oak-render` | 18.4 | 17.3 |
| `sdk` | 19.5 | 18.2 |

`oak-render` and `oak-visuals` are one unit each on purpose (above), so those are as long as they are. `bench_frames` is the same overall (six runs each); only `items_at` is consistently slower, by 0.02 ms.

### Types and rebuild times

rustc optimizes a crate in units, about one per module, and an incremental build redoes the units whose code changed. Two things decide how much that is after an edit:

- **A method counts to the module of its type, not of its file.** All of `App`'s screens were one unit that way, and so was most of `Worker`, so a line in any of them took 13 seconds to optimize. `#[oak_macros::by_module]` on an `impl` block moves the methods' bodies into functions of the file they are written in (`crates/oak-macros`). Put it on every `impl App`, `impl Worker` or `impl Session` outside the file of the type. It showed no cost in `bench_frames`.
- **Adding or removing a line changes every closure and derive below it in the file**, since code records its line numbers. Generic code is compiled in units shared by the whole crate, so those are redone wherever it is used. The largest one is serde's: a file with a single `#[derive(Deserialize)]` type low in it took 25 to 30 seconds to rebuild after an edit above the type. So saved types are in files of their own (`saved.rs` beside `store.rs`, `tasks.rs`, `rolling.rs` and others in `oak-agent`), as are the types of `agent.rs` that the UI clones (`agent/types.rs`). Add new ones there.
- **A `pub` generic function that can panic is best in a small file too, or not generic.** Other crates compile copies of it, which tell the line it panicked at, so a line added above it compiles every crate that uses its crate. `store/lazy.rs` has those of `store.rs`; callbacks of large functions are `&dyn Fn` or `&mut dyn FnMut`.

A lower `opt-level` for Oak's own crates did not make rebuilds faster.

## Build scripts

Build-time work is split into two small build scripts so a new git commit does not re-download ripgrep or re-render the icon, and prompt edits do not rerun any build script:

### Roles

`crates/oak-agent/src/agent/prompt.rs` embeds `prompts/normal.md`, `prompts/normal-codex.md`, `prompts/super.md`, `prompts/oak.md`, `prompts/tools.md` and `prompts/chat.md` directly via `include_str!`.

### Icon

`assets/oak-icon.png` is the single source for the Oak logo: `workbench::paint_logo` draws it in the title bar, and Linux installs it as its desktop icon. On Windows (MSVC), `crates/oak-app/build.rs` renders that PNG at the native icon sizes with nearest-neighbor sampling, writes a compiled resource file to `OUT_DIR/oak-icon.res` without a resource compiler, and links it into `oak.exe` as icon 1. This supplies Explorer, shortcuts and the taskbar, even when Windows uses the executable's icon instead of the window's.

### Ripgrep

`crates/oak-sys/build.rs` downloads the latest [ripgrep](https://github.com/BurntSushi/ripgrep/releases) release for the target with `curl`, checks the archive against the release's `.sha256`, extracts the executable and writes `OUT_DIR/ripgrep.rs` with `RG_VERSION` and the bytes as `RG`.

- The latest tag comes from the `Location` header of `releases/latest` (`curl -sSI --max-time 20`), so no GitHub API rate limit applies. Archives are `ripgrep-<version>-<triple>.zip` on Windows and `.tar.gz` elsewhere.
- Triples are `<arch>-unknown-linux-musl` for Linux x86_64 and aarch64, `<arch>-pc-windows-msvc` for Windows x86_64 and aarch64, and `<arch>-apple-darwin` for macOS x86_64 and aarch64. Other targets fail with "ripgrep publishes no build for <arch> <os>".
- Each version is kept in `OUT_DIR/ripgrep/<version>/rg` (or `rg.exe`), so rebuilds download nothing. Offline, the newest kept version is used with a warning. A downloaded executable is run with `--version` when host and target match; a bad download is removed.
- `OAK_RIPGREP=<path>` bundles that executable instead and labels its version `"custom"`. The path must be a file.
- With neither a download nor `OAK_RIPGREP`, a release build (`OAK_RELEASE=1`) panics and fails; any other build emits a warning and bundles no ripgrep.

`crates/oak-agent/src/toolbin.rs` writes the bundled `rg` (`rg.exe` on Windows) to `bin/` in the data folder and puts `bin` first on the `PATH` of every agent command. It also writes `oak-size`, `oakdu`, `oak-notify`, `oak-bin` and (except on Android) `lspctl` shell wrappers there (0755 and LF endings) that exec the current Oak executable with `--size`, `--notify`, `--bin` or `--lspctl`, and deletes the `lspctl.exe` earlier versions put there; they point at the running executable's path, so a self-update that keeps the path leaves them working. Files are written once, to a temporary file and renamed into place; an existing identical file is left alone so its time is untouched, a different one is replaced, and a build without ripgrep leaves any existing rg. `bin` is the folder `toolbin.rs` manages; see [storage.md](storage.md).

### lspctl

`crates/lspctl` is Oak's fork of [lspctl](https://github.com/spiritledsoftware/lspctl) (MIT OR Apache-2.0), a library that `oak --lspctl` runs. `src/lib.rs` names the version it was forked from and lists every change; keep that list true when changing it or taking over upstream's changes. The process it leaves in the background with a language server is Oak's executable with `--lspctl __owner`. That process has no console, so it starts servers with `CREATE_NO_WINDOW`; without it each one opens a terminal window on Windows. Its command line, including the JSON help, is upstream's contract (`assets/contract/`): a changed default is changed there too.

### Version and update repository

`crates/oak-app/build.rs` sets these compile-time values. The binaries pass them to `oak_version::set` as they start, and the rest of Oak reads them with `oak_version::version()`, `commit()` and `update_repo()`. Cargo rebuilds everything that depends on a changed crate, so no library crate may contain them: a commit then rebuilds only the binaries. Tests have no stamp and see `0.0.0-dev` and `unknown`.

- `OAK_VERSION`: `MAJOR.MINOR` from `Cargo.toml` and the patch equal to `git rev-list --count HEAD`, with a `-dev` suffix unless `OAK_RELEASE=1`. `OAK_BUILD_VERSION` overrides the whole string when non-empty.
- `OAK_COMMIT`: the short (10 character) commit hash, or `unknown` when git fails.
- `OAK_UPDATE_REPO`: `thooton/oak_public` by default; `OAK_UPDATE_REPO=owner/name` at build time names another repository; `OAK_UPDATE_REPO=none` builds with no update source.

The script watches `.git/HEAD`, `packed-refs` and the branch HEAD points to (`cargo:rerun-if-changed`), so a new commit, checkout or fetch reruns it and updates the version. It reruns when `OAK_RELEASE`, `OAK_BUILD_VERSION`, `OAK_UPDATE_REPO` or `OAK_RIPGREP` changes. The version and commit are those of `HEAD` at build time: a build of uncommitted changes reports the previous commit's `-dev` version and hash, so commit before building and installing (or rebuild after committing). Versioning, the updater's same-commit guard and the release process are described in [releases.md](releases.md).

## CLI flags and modes

`src/lib.rs` dispatches the binary before the window starts; `src/cli.rs` handles the pass-through commands. Flags (arguments starting with `-`) start the app unless handled below. Unknown first words do not start a window.

| Command | Behavior |
| --- | --- |
| `oak` | Starts the window on the data folder (`OAK_DIR` or the default). |
| `oak --no-plugins` | Starts without loading or reloading plugins. `OAK_PLUGINS=off` or `OAK_PLUGINS=0` has the same effect. |
| `oak --version` | Prints `oak <VERSION> (<COMMIT>)` and exits. |
| `oak --plugins` | Lists the plugins found and whether each runs, then exits. Does not take the data folder lock. |
| `oak --mcp blender` | Serves Oak's Blender MCP server over stdio and exits when stdin closes. Other names print the supported list and exit with code 2. |
| `oak --bin <subcommand>` | Runs Oak's custom binary analysis CLI (`oak-bin`: `info`, `symbols`, `imports`, `exports`, `strings`, `disasm`, `read`, `tools`, `ghidra`). |
| `oak --lspctl ...` | Runs Oak's fork of lspctl (`crates/lspctl`), the command line for language servers. The `lspctl` wrapper in `bin/` runs it. |
| `oak --transcript ...` | Reads conversation files without writing them. With no target it lists the newest conversations; `--all` lists every one. With an id, file or unique file-name part it prints the stored transcript; `--sent` rebuilds what the latest request sent using the agent's own code; `--tools` prints whole tool definitions; `--json` prints JSON; `--from` and `--to` select a range; `--full` disables the 3000-character block cut. |
| `oak --size [options] [path...]` | Measures each path (default `.`) with the parallel scanner in `src/disksize.rs`, never opening a window: each path's total and its largest entries, folders only by default. `-d`/`--depth N` levels of children listed (default 1; 0 totals only), `-n`/`--top N` entries per folder (default 20; 0 all), `-f`/`--files` include files, `-b`/`--bytes` raw byte counts, `-j`/`--json` JSON (an array of `{path, bytes, files, dirs, newest_ms, children}`), `-h`/`--help`, `-V`/`--version`. Links are counted, never followed. The `oak-size` and `oakdu` wrappers in `bin/` run it for agents. |
| `oak --notify [options] message` | Shows a notification on the user's phones, never opening a window (`src/remote/notify.rs`; see [remote.md](remote.md#notifications)). `-t`/`--title`, `-o`/`--open` an address or conversation id, `--tag`, `--expires SECONDS`, `-` to read the message from stdin. Exits with 0 when a phone's push service took it, 1 when not, 2 for wrong arguments. The `oak-notify` wrapper in `bin/` runs it. |
| `oak git <args>` | Runs `git` with the given arguments in Oak's place, passing its exit code (127 if it cannot run). `src/cli.rs` replaces the process on Unix. |
| `oak gh <args>` | Runs `gh` the same way. |
| `oak -h`, `oak --help`, `oak help` | Prints usage and exits with code 0. |
| Any other first word | Prints a refusal and the usage, and exits with code 2. Cloud-worker CLI words such as `push`, `resume` and `maintenance` are refused. |
| `oak --window ...` | Windows hidden-desktop driver (`src/winctl.rs`). Other systems print a message and exit with code 1. The WINDOW kit uses the same desktop; see [protocols.md](protocols.md). |
| `oak --measure-thinking [ids]` | Lists Claude conversations that keep earlier thinking, with the thinking tokens in their current view. `--probe [model] [--tool]` and `--probe-prefix [codex [model]]` make real API calls to measure thinking and prefix cache behavior (`src/measure.rs`). |
| `oak --gateway` | Runs the headless model gateway on `127.0.0.1` (`src/gateway.rs`). It reads `gateway.json` in the data folder, serves `GET /v1/status` and `POST /v1/reply` with a bearer token, and exits with code 1 if the port is taken. The app also starts it when `gateway.json` has `"in_app": true`. |
| `oak --model-relay <data folder>` | Linux: the relay for model requests outside Mullvad (`src/route.rs`), started by the user from the Mullvad app. Exits with code 1 when Mullvad does not exclude it. |
| `oak --ctrl-c <pid>...` | Windows helper that sends Ctrl+Break to the given process groups for command interrupts (`src/tasks.rs`). |
| `oak --hold-jobs` | Windows legacy helper for old job holders (`src/lib.rs`, `src/tasks.rs`); exits immediately. |
| `oak --tasks-tray` | Windows taskbar widget for tasks left running after Oak closes (`src/tray.rs`). |

Window modes and the `--plugins` report do not take the data folder lock (`oak.lock`). The main app takes it before plugins load; `OAK_INSTANCE` is set on the Oak that holds it and inherited by everything Oak starts. See [storage.md](storage.md) for the lock behavior.

`--transcript` accepts `--all`, `--sent`, `--tools`, `--json`, `--from <n>`, `--to <n>`, `--full` and `-h`/`--help`. Its output shows the stored transcript separately from `--sent`, because the request omits cleared tool output, other providers' reasoning, transcript lines and the summarized prefix. On Windows, output appears when piped or redirected, since the app has no console of its own.

The separate `oak-worker` console binary (`crates/oak-app/src/bin/oak-worker.rs`) never opens a window or takes `oak.lock`. It locates the app using the canonical path of the profile selected by `OAK_DIR`; the app binds an ephemeral loopback port and publishes a per-launch authentication credential in the default user config folder. The connection itself owns the turn. See [the External worker CLI](../guide/conversations.md#external-workers) and [agent runtime](agent-runtime.md#external-worker-turns).

## Tests

```sh
cargo test -p <crate> <name>
cargo test --workspace
cargo test --release -p <crate> <name> -- --ignored --nocapture
```

Tests live beside the code in each workspace crate (`crates/*`, `src/`, `sdk/`, `core/`). Keep the suite focused on core invariants (plugin ABI, prefix cache pinning, smart-context cuts, atomic storage, destructive-command guards, wire translation, and tool execution) rather than UI layout or one-off bug micro-tests. Dedicated test files include `crates/oak-agent/src/agent/tests.rs`, `crates/oak-agent/src/agent/switch_tests.rs`, `crates/oak-providers/src/antigravity/tests.rs`, `crates/oak-providers/src/api/limits/tests.rs`, `crates/oak-providers/src/wire_anthropic_switch_test.rs`, `crates/oak-providers/src/quick/live_test.rs`, `crates/oak-providers/src/quick/models_test.rs`, `crates/oak-providers/src/quick/outpost_test.rs`, `src/center_move_tests.rs` and `src/app_hover_test.rs`.

Tests use `crate::temp_dir()` (a per-process folder under the system temp folder) and give test conversations, images and task output their own folders, so they do not touch the user's conversations. Without `OAK_DIR`, `store::dir()` is in there too, so a live test that needs the real profile has to name it in `OAK_DIR`. Guard anything else that must not run under test with `oak_sys::under_test()`, not `cfg(test)`: `cfg(test)` is only set in the crate whose tests are being built, not in the crates it uses. `under_test` is true in any program that has not called `oak_version::set`, as Oak's binaries do first. Live tests use `OAK_DIR` pointed at a scratch folder or a real profile as noted below.

The plugin interface tests are in `sdk/src/abi.rs` and `src/plugins/api.rs`. `sdk/src/abi.rs` checks that `sdk/include/oak_plugin.h` and the version records in `sdk/abi/` match `sdk/src/abi.rs`, and that no version breaks an earlier one. After changing the interface, regenerate the header and record with `OAK_WRITE_HEADER=1 OAK_WRITE_ABI=1 cargo test -p oak-sdk`. `src/plugins/api.rs` checks the SDK against Oak's table in process. `docs/PLUGINS.md` explains the interface rules.

`cargo test -p oak-core -p oak-core-ffi` runs the shared library's tests. `cargo build --release -p oak-core-ffi` builds it for a C program (`liboak_core_ffi.a` in `target/release/`; `oak_core_ffi.lib` with MSVC). `core/ffi/include/oak_core.h` is written by hand: change it with the exports in `core/ffi/src/lib.rs`, and update `docs/ARCHITECTURE.md` when a module is added.

### Benchmarks (no cost)

Run with `cargo test --release <name> -- --ignored --nocapture`:

- `bench_frames`: frames idle, scrolling and with a reply streaming in, startup time and picture memory. `BENCH_TURNS` sets the long conversation's length.
- `bench_between_turns`: saving a ~1 MB and ~20 MB conversation, and refreshing and checking 200 tracked files.
- `bench_streaming_reply`: a 40 kB reply streaming in at the end of a long conversation.
- `bench_transcript_steps`: transcript rendering steps.
- `bench_request_messages`: request message construction.
- `bench_tool_turnaround`: what a conversation adds around EXECUTE, READ and WRITE calls. It talks to a fake model server supplied outside this repository through `OAK_API_BASE`; use a scratch `OAK_DIR`. Its protocol is not part of this repository.

### Live provider and platform tests

These use real services or the desktop and are ignored by default:

- `live_rolling`, `live_images`, `live_agents`, `live_rewrite` and `live_cloud_list` (read only) run against signed-in Claude, OpenRouter and cloud accounts.
- `live_openrouter` needs `OAK_DIR` pointing at a scratch folder with a copy of `openrouter.json`; `OAK_TEST_MODELS` selects models, `OAK_TEST_RUNS` sets runs per model (default 3), and `OAK_TEST_DUMP` writes request dumps.
- `live_freebuff` uses `OAK_TEST_PROMPT` and `OAK_TEST_FOLDER`.
- `live_page_text` fetches GitHub and docs.rs pages for real and prints their cleaned text.
- `live_hidden_desktop` (Windows, after `cargo build`) opens Oak on a hidden desktop.
- `live_videos_are_read` generates clips with FFmpeg (on `PATH`), exercises both video decoders, and checks playback and seeking.
- `closes_tk_apps_and_cmd_wrappers` (Windows, after `cargo build`, Python with Tk required) checks literal argument passing, quoted `cmd.exe /c` assignments, normal close and the five-second forced-close fallback. `OAK_TEST_PYTHON` overrides the Python path; `OAK_WINDOW_TEST_DIR` sets fixture and log folders.
- `quick_live_turn` drives one real AWS Quick turn end to end (`OAK_DIR` with `quick.json`; `OAK_QUICK_PROMPT` sets the prompt, `OAK_QUICK_PROMPT_FILE` reads it from a file). Other `quick_live_*` tests cover file reads, folder listing, interrupt and carry-on, pause, large-message upload, switching conversations, editing, swarm members, clearing memories, incognito and compaction. Their variables include `OAK_QUICK_THREAD`, `OAK_QUICK_MODEL`, `OAK_QUICK_REPEAT`, `OAK_QUICK_CONV`, `OAK_QUICK_ASK`, `OAK_QUICK_EFFORT`, `OAK_QUICK_BIG`, `OAK_QUICK_UPLOAD_LINES` and `OAK_QUICK_ACCOUNT`.
- `quick_models_are_listed` (`OAK_DIR` pointing at a real profile, read only) prints the picker's model list and checks Quick's models are present.
- `quick_outpost_status`, `quick_outpost_stay_online`, `quick_outpost_ws_online`, `quick_outpost_shared_sockets`, `quick_outpost_keeper_holds` and `quick_outpost_calls_reach_the_turn` check the Quick outpost (`OAK_DIR`, `OAK_QUICK_LOGIN_A`, optional `OAK_QUICK_LOGIN_B`, `OAK_QUICK_KEEPER`, `OAK_QUICK_KEEP_MINUTES`).
- `agy_prompt_matches_capture`, `agy_roles_match_captures`, `agy_contents_match_captures` and `agy_user_turns_match_captures` compare Antigravity requests with recorded captures (`AGY_CAPTURE`, `AGY_SYSTEM`, `AGY_FOLDER`, `AGY_MANIFEST`, `AGY_RT`).
- `oak_over_stdio` (after `cargo build`) runs `oak --mcp blender` over stdio and calls it as an MCP client. `reference_server` needs `npx` and network access and uses `@modelcontextprotocol/server-everything`.
- `installs_into_a_real_blender`, `with_blender_running` and `polyhaven_with_blender` need a real Blender installation; the last also needs network access. `private_instances_are_isolated_and_clean_up` and `a_fresh_instance_answers_its_next_call` need Windows, a desktop and Blender; `OAK_BLENDER_TEST_DIR` supplies fixtures.
- `rolling_capture` runs against a local fake API: `OAK_API_BASE` must point at localhost, `OAK_CAPTURE_LOG` sets the fake's log, and `OAK_DIR` names a scratch folder with a throwaway account.
- `drives_an_app` (Windows hidden desktop) and `snapshot` (taskbar widget rendering; `OAK_TRAY_SNAPSHOT` sets the output folder) cover platform-specific code.

### Whole-app tests

These open the app off-screen and some start real processes:

- `whole_app_close_with_a_task` checks the close dialog when a background task runs.
- `whole_app_tab_shortcuts` and `whole_app_close_inactive_tabs` check tab keyboard shortcuts and closing tabs.
- `whole_app_preview_expands_and_fades` starts a real browser and checks the preview fade and expansion.
- `upgrade_real_conversations` loads a copy of real conversations from `OAK_UPGRADE_FROM` and checks the format upgrade and backups.

### Plugin tests

Plugins load once per process, so run each plugin test alone:

- `the_example_plugins_draw_in_the_window`: build `cargo build -p oak-hello`, set `OAK_PLUGINS=target/debug`; the test compiles the C example itself with `OAK_TEST_CC`, then `CC`, or `gcc` on Windows and `cc` elsewhere.
- `reloading_picks_up_what_changed`: builds variants of the C example and reloads them.
- `every_plugin_draws`: loads whatever `OAK_PLUGINS` holds and opens every registered screen. `OAK_PLUGIN_WAIT_MS`, `OAK_PLUGIN_SHOW`, `OAK_PLUGIN_TABS`, `OAK_PLUGIN_SEED` and `OAK_TEST_CC` adjust the run.
- `handoff_in_a_whole_app`: runs a plugin from outside this repository against fake endpoints (also external) and needs `REFUSELESS_API_KEY`, `OAK_API_BASE`, `REFUSELESS_BASE_URL` and `OAK_PLUGINS`.

## Virtual display on Linux

For a GUI run or screenshot with a scratch data folder:

```sh
sudo apt-get install -y pkg-config build-essential xvfb xdotool imagemagick libgl1 libegl1 \
  libgl1-mesa-dri libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2
export OAK_DIR=$(mktemp -d)
xvfb-run -a -s "-screen 0 1280x800x24" ./target/debug/oak &
```

Drive the app with `xdotool` and capture the screen with `import -window root shot.png`, inside xvfb-run's `DISPLAY` and `XAUTHORITY`. Alternatively start `Xvfb :99` yourself and export `DISPLAY=:99`.

`OAK_API_BASE` (`src/bench.rs`) redirects Claude API requests to a fake or recording proxy. `OAK_BENCH_LOG` appends one JSON line per benchmark timeline event (requests, tools, saves, summaries, turns) with Unix-millisecond times. `OAK_SHARED_CLIENT=0` makes a new HTTP client, with a new connection and TLS handshake, for every request instead of reusing Oak's client.

On Windows, `oak --window` runs a GUI app on the hidden desktop `oak-apps`; `OAK_HIDDEN_DESKTOP` is set for Oak running there and filters synthetic pointer-leave events that Windows reports after posted moves. `OAK_FRAME_LOG` appends per-resize window geometry lines to `frame.log` in the data folder.

## Environment variables

Runtime and test variables in the binary:

| Variable | Effect |
| --- | --- |
| `OAK_DIR` | Data folder to use instead of the default (which under test is a temporary one). |
| `OAK_INSTANCE` | Set on the Oak holding the data folder lock; an Oak started with it reports the conflict on stderr and exits 1. |
| `OAK_VERSION`, `OAK_COMMIT`, `OAK_UPDATE_REPO` | Set by `crates/oak-app/build.rs` for the binaries, not read at runtime. |
| `OAK_RELEASE` | Build-time: `1` marks a release and makes a missing ripgrep fatal. |
| `OAK_BUILD_VERSION` | Build-time: overrides the version string. |
| `OAK_UPDATE_REPO` | Build-time: overrides the update repository (`none` disables updates). |
| `OAK_RIPGREP` | Build-time: path to an `rg` executable to bundle. |
| `OAK_NO_UPDATE` | Turns off update checks when present. |
| `OAK_UPDATE_API` | Base URL for the updater's GitHub API requests (a fake or relay); no login is sent there. |
| `OAK_PLUGINS` | Extra plugin folders separated by the OS path separator; `off` or `0` loads no plugins and reloads none. |
| `OAK_PLUGIN_WAIT_MS`, `OAK_PLUGIN_SHOW`, `OAK_PLUGIN_TABS`, `OAK_PLUGIN_SEED` | Test knobs for the plugin drawing tests. |
| `OAK_TEST_CC`, `CC` | C compiler used by the C example plugin test. |
| `OAK_BROWSER` | Browser executable used by the BROWSER kit and browser helpers. |
| `OAK_BLENDER` | Blender executable used by the BLENDER kit. |
| `OAK_NODE` | Node.js executable used by Code Mode. |
| `OAK_API_BASE` | Base URL for Claude API requests; used by benchmarks, capture tests and fakes. |
| `OAK_BENCH_LOG` | File receiving benchmark timeline JSON lines. |
| `OAK_SHARED_CLIENT` | `0` disables the shared HTTP client. |
| `OAK_TEST_GPU_LOSS` | Debug builds: destroys the GPU device after this many seconds, to try recovery. |
| `OAK_FRAME_LOG` | Appends window frame geometry lines to `frame.log`. |
| `OAK_HIDDEN_DESKTOP` | Set on `oak --window` hidden desktop; filters synthetic pointer-leave events. |
| `OAK_UPGRADE_FROM` | Folder with real conversations for `upgrade_real_conversations`. |
| `OAK_TRAY_SNAPSHOT` | Output folder for the taskbar widget snapshot test. |
| `WGPU_BACKEND` | Backend override for eframe/wgpu. |

The live and Quick tests use the `OAK_QUICK_*`, `OAK_TEST_*` and `AGY_*` variables listed under Tests above. Provider-specific environment variables such as `REFUSELESS_BASE_URL`, `NODECLUB_BASE_URL`, `MUSECODE_BASE_URL`, `OAK_CODEX_URL`, `OAK_ANTIGRAVITY_*` and `OAK_QUICK_HOST` belong to their providers; see [providers.md](providers.md).

## Where to look

- Getting started and installing a release: [../guide/getting-started.md](../guide/getting-started.md)
- Releases, versioning and the updater: [releases.md](releases.md)
- Data folder and persisted files: [storage.md](storage.md)
- Agent runtime and tests that cover it: [agent-runtime.md](agent-runtime.md)
- Plugin interface and its tests: [../PLUGINS.md](../PLUGINS.md), [plugins.md](plugins.md)
- System overview: [../ARCHITECTURE.md](../ARCHITECTURE.md)
