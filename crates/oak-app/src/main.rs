//! The `oak` binary: everything is in the library (`src/lib.rs`), so plugins
//! can be built against the same crate graph (`docs/PLUGINS.md`).

#![cfg_attr(windows, windows_subsystem = "windows")]

mod stamp;

fn main() -> impl std::process::Termination {
    stamp::set();
    oak::main()
}
