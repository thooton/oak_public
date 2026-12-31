//! Command lines that aren't the app. Oak's binary used to start its whole
//! window for any arguments it didn't know, so an agent that ran it as a
//! command-line tool opened a second Oak on the user's data (taking up the
//! first one's tasks). Agents do: the command center's CLI on cloud workers
//! is also named `oak` (`oak git`, `oak gh`, `oak push`, ...), and
//! repositories written for those workers (Wave's AGENTS.md, its `ship`
//! tool) say to run `oak git push`; on the desktop an agent then finds this
//! binary (`$OAK`, `/proc/<pid>/exe`) and runs `oak git ...` with it. So:
//! `oak git`/`oak gh` run git and gh themselves (what the CLI's do, with the
//! user's own login here rather than a token kept on the command center),
//! `--help` says what the binary does, and any other word first is refused.
//! Flags (`--no-plugins`, a plugin's own such as `--add-fallback`) still
//! start the app.

/// The exit code, when the command line isn't one for the app (handled
/// here); none to start the app.
pub fn not_the_app(args: &[String]) -> Option<i32> {
    let first = args.get(1)?;
    match first.as_str() {
        "git" | "gh" => Some(pass_through(first, &args[2..])),
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Some(0)
        }
        word if !word.starts_with('-') => {
            eprintln!(
                "oak: \"{word}\" isn't a command of the Oak app, and Oak doesn't start its window for it.\n\
                 (`oak {word}` may be the command center's CLI, which cloud sessions have; this is the desktop app. \
                 `oak git` and `oak gh` work here: they run git and gh with your own login.)\n\n{}",
                usage()
            );
            Some(2)
        }
        _ => None,
    }
}

fn usage() -> String {
    "Usage: oak [--no-plugins]       start the app\n\
     \x20      oak --version           print the version\n\
     \x20      oak --plugins           list the plugins found and whether each runs\n\
     \x20      oak --mcp blender       serve Oak's Blender MCP server over stdio\n\
     \x20      oak --transcript [id]   print a conversation as text (debugging)\n\
     \x20      oak --size [opts] [path]  folder sizes, parallel (oak-size, oakdu; never a window)\n\
     \x20      oak --notify [opts] message  a notification on your phone (oak-notify; never a window)\n\
     \x20      oak git <args>          run git (as the command center's `oak git`)\n\
     \x20      oak gh <args>           run gh (as the command center's `oak gh`)\n\
     Only one Oak window runs per data folder; OAK_DIR=<folder> picks another."
        .into()
}

/// Runs `program` with `args` in this process's place (its exit code).
fn pass_through(program: &str, args: &[String]) -> i32 {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Only returns on failure.
        let e = cmd.exec();
        eprintln!("oak {program}: couldn't run {program}: {e}");
        127
    }
    #[cfg(not(unix))]
    match cmd.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("oak {program}: couldn't run {program}: {e}");
            127
        }
    }
}
