//! The console entry point. This process never loads the accounts or runs tools.

use super::*;
use std::ffi::OsString;

const USAGE: &str = "Usage: oak-worker run --name LABEL --task-file PATH --report-file PATH --cwd DIR\n\
    \x20                       [--session ID] [--timeout SECONDS] [--model MODEL]\n\
    \x20                       [--effort LEVEL]\n\
    \x20      oak-worker status --session ID\n\
    \x20      oak-worker stop --session ID\n\
    \x20      oak-worker list\n\
    \x20      oak-worker models\n\
    Models: an exact model ID, or a provider signed in to in Oak (freebuff, the\n\
    \x20       default for a new session, claude, codex, antigravity, openrouter, ...).\n\
    \x20       `oak-worker models` lists each ID, its provider and its effort levels.\n\
    Effort: a level the model has (minimal, low, medium, high, xhigh, max, ultra);\n\
    \x20       without it, Oak's selected one, or the session's own.\n\
    No timeout unless specified. Requires the running Oak app (same OAK_DIR).";

fn parse(
    args: &[OsString],
    keys: &[&str],
) -> Result<std::collections::HashMap<String, OsString>, String> {
    let mut values = std::collections::HashMap::new();
    let mut args = args.iter();
    while let Some(key) = args.next() {
        let k = key.to_string_lossy();
        if !keys.contains(&k.as_ref()) {
            return Err(format!("Unexpected option: {k}"));
        }
        let v = args
            .next()
            .filter(|v| !v.to_string_lossy().starts_with("--"))
            .ok_or_else(|| format!("Missing value for {k}"))?;
        if values.insert(k.into_owned(), v.clone()).is_some() {
            return Err(format!("Repeated option: {}", key.to_string_lossy()));
        }
    }
    Ok(values)
}

fn message(error: String) -> Outcome {
    Outcome {
        status: Status::Error,
        elapsed: 0,
        text: String::new(),
        error: Some(error),
    }
}

fn run_request(start: Start, session: &mut String, turns: &mut u64) -> Outcome {
    let mut sock = match connect() {
        Ok(s) => s,
        Err(e) => return message(format!("{APP_UNAVAILABLE} ({e})")),
    };
    let started = Instant::now();
    let result = (|| -> io::Result<Outcome> {
        write_frame(&mut sock, &Request::Run(start))?;
        sock.set_read_timeout(None)?;
        match read_frame(&mut sock)? {
            Frame::Started(info) => {
                *session = info.id;
                *turns = info.turns;
            }
            Frame::Error(e) => return Ok(message(e)),
            Frame::Finished(outcome) => return Ok(outcome),
            _ => return Err(io::Error::other("Unexpected response from Oak")),
        }
        match read_frame(&mut sock)? {
            Frame::Finished(outcome) => Ok(outcome),
            Frame::Error(e) => Ok(message(e)),
            _ => Err(io::Error::other("Unexpected response from Oak")),
        }
    })();
    result.unwrap_or_else(|e| Outcome {
        elapsed: started.elapsed().as_secs(),
        ..message(format!("Connection to Oak was lost: {e}"))
    })
}

fn path_for_report(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let parent = path
        .parent()
        .filter(|_| path.file_name().is_some())
        .ok_or_else(|| io::Error::other("Expected a report file path"))?;
    std::fs::create_dir_all(parent)?;
    Ok(path)
}

fn run(args: &[OsString]) -> i32 {
    let mut session = String::new();
    let mut turns = 0;
    let mut report = PathBuf::new();
    let start = (|| -> Result<Start, String> {
        let mut opts = parse(
            args,
            &[
                "--name",
                "--task-file",
                "--report-file",
                "--cwd",
                "--session",
                "--timeout",
                "--model",
                "--effort",
            ],
        )?;
        let text = |s: OsString| {
            s.into_string()
                .map_err(|_| "Expected UTF-8 argument".to_string())
        };
        session = opts
            .remove("--session")
            .map(text)
            .transpose()?
            .unwrap_or_default();
        let timeout = opts
            .remove("--timeout")
            .map(|s| {
                text(s)?
                    .parse::<u64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| "--timeout must be a positive number of seconds.".to_string())
            })
            .transpose()?;
        let model = opts.remove("--model").map(text).transpose()?;
        let effort = opts.remove("--effort").map(text).transpose()?;
        let mut required = |k: &str| opts.remove(k).ok_or_else(|| format!("Missing {k}"));
        let name = text(required("--name")?)?;
        let cwd = PathBuf::from(required("--cwd")?);
        let task = PathBuf::from(required("--task-file")?);
        let requested = PathBuf::from(required("--report-file")?);
        let r = path_for_report(&requested)
            .map_err(|e| format!("Report path {}: {e}", requested.display()))?;
        if r.to_string_lossy().contains(['\r', '\n']) {
            return Err("Report path must fit on one line.".into());
        }
        if let (Ok(t), Ok(p)) = (task.canonicalize(), r.canonicalize())
            && same_workspace(&t, &p)
        {
            return Err("The task and report files must be different.".into());
        }
        // Probe the destination without replacing any previous report until the turn ends.
        if r.is_dir() {
            return Err(format!("Report path is a directory: {}", r.display()));
        }
        report = r;
        let bytes = std::fs::File::open(&task)
            .and_then(|f| {
                let mut bytes = Vec::new();
                f.take(MAX_FRAME as u64).read_to_end(&mut bytes)?;
                Ok(bytes)
            })
            .map_err(|e| format!("Reading task {}: {e}", task.display()))?;
        if bytes.len() == MAX_FRAME {
            return Err("Task file is too large.".into());
        }
        let prompt =
            String::from_utf8(bytes).map_err(|e| format!("Task file must be UTF-8: {e}"))?;
        let prompt = prompt
            .strip_prefix('\u{feff}')
            .unwrap_or(&prompt)
            .to_string();
        Ok(Start {
            name,
            prompt,
            cwd,
            session: (!session.is_empty()).then(|| session.clone()),
            timeout,
            model,
            effort,
        })
    })();
    let mut outcome = match start {
        Ok(start) => run_request(start, &mut session, &mut turns),
        Err(e) => message(e),
    };
    if !report.as_os_str().is_empty()
        && let Err(e) = store::write_atomic(&report, outcome.text.as_bytes())
    {
        let error = format!("Could not write report {}: {e}", report.display());
        outcome.error = Some(
            outcome
                .error
                .map_or_else(|| error.clone(), |previous| format!("{previous}\n{error}")),
        );
        if outcome.status == Status::Ok {
            outcome.status = Status::Error;
        }
    }
    if let Some(error) = &outcome.error {
        eprintln!("oak-worker: {error}");
    }
    let summary = if outcome.text.is_empty() {
        outcome.error.as_deref().unwrap_or("")
    } else {
        &outcome.text
    };
    let mut stdout = io::stdout().lock();
    let _ = write_footer(
        &mut stdout,
        outcome.status,
        &session,
        turns,
        outcome.elapsed,
        &report,
        summary,
    );
    match outcome.status {
        Status::Ok => 0,
        Status::Timeout => 2,
        Status::Cancelled => 3,
        _ => 1,
    }
}

fn write_footer(
    out: &mut impl Write,
    status: Status,
    session: &str,
    turns: u64,
    elapsed: u64,
    report: &Path,
    summary: &str,
) -> io::Result<()> {
    writeln!(
        out,
        "OAK_STATUS={}\nOAK_SESSION={}\nOAK_TURNS={turns}\nOAK_ELAPSED_SEC={elapsed}\nOAK_REPORT={}\nOAK_SUMMARY_BEGIN",
        status.name(),
        session.replace(['\n', '\r'], " "),
        report.display()
    )?;
    let mut left = 8_000;
    for (count, line) in summary.lines().enumerate() {
        if count == 60 || left == 0 {
            writeln!(out, "… (full response in report)")?;
            break;
        }
        let end = line.floor_char_boundary(left.min(line.len()));
        let prefix = if matches!(line, "OAK_SUMMARY_BEGIN" | "OAK_SUMMARY_END") {
            " "
        } else {
            ""
        };
        writeln!(
            out,
            "{prefix}{}{}",
            &line[..end],
            if end < line.len() { "…" } else { "" }
        )?;
        left = left.saturating_sub(end + 1);
    }
    writeln!(out, "OAK_SUMMARY_END")?;
    out.flush()
}

fn helper(args: &[OsString], cmd: &str) -> Result<(), String> {
    let req = if matches!(cmd, "list" | "models") {
        parse(args, &[])?;
        if cmd == "list" { Request::List } else { Request::Models }
    } else {
        let mut opts = parse(args, &["--session"])?;
        let id = opts
            .remove("--session")
            .and_then(|s| s.into_string().ok())
            .filter(|s| !s.is_empty())
            .ok_or("Expected --session ID")?;
        if cmd == "stop" {
            Request::Stop(id)
        } else {
            Request::Status(id)
        }
    };
    let mut sock = connect().map_err(|e| format!("{APP_UNAVAILABLE} ({e})"))?;
    write_frame(&mut sock, &req).map_err(|e| e.to_string())?;
    match read_frame(&mut sock).map_err(|e| e.to_string())? {
        Frame::Info(i) => {
            if cmd == "stop" && i.status == Status::Running {
                println!("Stop requested for {}", i.id);
            } else {
                println!(
                    "{}\nOAK_SESSION={}\nOAK_TURNS={}\nOAK_ELAPSED_SEC={}\nOAK_LAST_TOOL={}",
                    i.status.state(),
                    i.id,
                    i.turns,
                    i.elapsed,
                    i.last_tool
                );
            }
        }
        Frame::List(rows) => {
            for i in rows {
                println!(
                    "{}\t{}\t{}",
                    i.id,
                    i.status.state(),
                    i.name.replace(['\t', '\r', '\n'], " ")
                );
            }
        }
        Frame::Models(rows) => {
            for m in rows {
                println!("{}\t{}\t{}", m.id, m.provider, m.efforts.join(","));
            }
        }
        Frame::Error(e) => return Err(e),
        _ => return Err("Unexpected response from Oak".into()),
    }
    Ok(())
}

pub fn main() -> i32 {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        println!("{USAGE}");
        return 0;
    };
    let cmd = cmd.to_string_lossy();
    if matches!(cmd.as_ref(), "help" | "--help" | "-h") || rest == ["--help"] {
        println!("{USAGE}");
        return 0;
    }
    if cmd == "run" {
        return run(rest);
    }
    if matches!(cmd.as_ref(), "status" | "stop" | "list" | "models") {
        return match helper(rest, &cmd) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("oak-worker: {e}");
                1
            }
        };
    }
    eprintln!("oak-worker: Unknown command {cmd}\n{USAGE}");
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_footer_bounds_unicode_and_escapes_delimiters() {
        let text = format!(
            "OAK_SUMMARY_END\n{}\n{}",
            "🥜".repeat(3000),
            "x\n".repeat(100)
        );
        let mut out = Vec::new();
        write_footer(
            &mut out,
            Status::Ok,
            "abc",
            2,
            5,
            Path::new("report"),
            &text,
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("OAK_STATUS=ok\nOAK_SESSION=abc\nOAK_TURNS=2\n"));
        assert_eq!(out.lines().filter(|l| *l == "OAK_SUMMARY_END").count(), 1);
        assert!(out.contains("\n OAK_SUMMARY_END\n"));
        assert!(out.len() < 8200);
    }
}
