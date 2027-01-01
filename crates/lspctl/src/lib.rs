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
