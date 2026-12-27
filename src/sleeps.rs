// Long sleeps in EXECUTE commands: refused before they start, with what to
// do instead (`oak_core::sleep` has the check).

pub(crate) use oak_core::sleep::simple_commands;

/// How to wait with OAK's tools.
const ADVICE: &str = "). To wait for a command you started, run it with TASK action=new (or EXECUTE with timeout 0): \
     you are told when it finishes, so keep working or end your turn.";

/// Err with the message for the model when the command sleeps too long.
pub fn check(command: &str) -> Result<(), String> {
    oak_core::sleep::check(command, ADVICE)
}

#[cfg(test)]
mod tests {
    #[test]
    fn says_how_to_wait() {
        assert_eq!(
            super::check("sleep 30").unwrap_err(),
            "Blocked: sleep 30. To wait for a condition, use an until-loop (e.g. `until <check>; do sleep 2; done`). \
             To wait for a command you started, run it with TASK action=new (or EXECUTE with timeout 0): \
             you are told when it finishes, so keep working or end your turn. Do not chain shorter sleeps to work around this block."
        );
    }
}
