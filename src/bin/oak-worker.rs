//! Console client of the External worker bridge in the running Oak app.

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(oak::external_worker::cli_main() as u8)
}
