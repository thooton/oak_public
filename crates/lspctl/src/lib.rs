//! Oak's fork of lspctl, a command line for language servers
//! (<https://github.com/spiritledsoftware/lspctl>, MIT OR Apache-2.0), from
//! 0.1.6 (commit `0db1ef4126bc`). Oak runs it as `oak --lspctl`, which the
//! `lspctl` wrapper in its `bin/` folder calls.
//!
//! Changed from the original:
//! - A library: `main` takes the arguments and returns the exit code, and the
//!   background process is started with `FLAG` before its own arguments.
//! - Language servers open no window on Windows (`process_supervision`).
//! - A request has 180 seconds by default, not 30: one that runs out ends the
//!   server, so a project that loads slowly never got loaded.
//! - It works without configuration or Trust for Rust, Go, Python, C/C++ and
//!   TypeScript: the servers are built in, and the project is found from the
//!   file (`configuration::built_in`). A project's own `.lspctl.toml` still
//!   needs Trust, as it can name any program to run.
//! - Answers are complete and current: a Query waits until rust-analyzer,
//!   pyright or clangd has loaded the project (`start_held`), and before each
//!   the server is told of files changed since the last (`outside_changes`),
//!   open Documents included.
//! - Edits apply to Windows files with inherited permissions: their backup
//!   failed its check (`copy_native_owner`).
//! - `references` includes the declaration unless told otherwise, and `help`
//!   for a command leaves out the exit codes and the enums it doesn't use.
//! - Rename and code actions may edit files besides the one asked about:
//!   versions are checked against every document the session has open, and
//!   version 0 is taken as "not open" (gopls), like null (`query`, `planner`).

mod canonical_value;
mod cli;
mod configuration;
mod contract;
mod mutation;
mod query;
mod session;
mod skill_install;
mod state_permissions;
mod workspace;

use std::ffi::OsString;

/// The argument that makes Oak's executable run this.
pub const FLAG: &str = "--lspctl";

/// Runs lspctl with `arguments` (those after `FLAG`); its exit code.
pub fn main(arguments: Vec<OsString>) -> i32 {
    if arguments.first().is_some_and(|argument| argument == "__owner") {
        session::run_hidden_owner(&arguments)
    } else {
        cli::run_cli(std::iter::once("lspctl".into()).chain(arguments).collect())
    }
}
