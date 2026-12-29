//! Console client of the External worker bridge in the running Oak app.

#[path = "../stamp.rs"]
mod stamp;

fn main() -> std::process::ExitCode {
    stamp::set();
    std::process::ExitCode::from(oak::external_worker::cli_main() as u8)
}
