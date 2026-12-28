//! Benchmark hooks, all off unless their environment variable is set:
//! - `OAK_API_BASE`
//! - `OAK_BENCH_LOG`
//! - `OAK_SHARED_CLIENT=0`

use serde_json::{Value, json};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

const DEFAULT_API: &str = "https://api.anthropic.com";

/// The API's base URL, without a trailing slash.
pub fn api_base() -> &'static str {
    static BASE: OnceLock<String> = OnceLock::new();
    BASE.get_or_init(|| {
        std::env::var("OAK_API_BASE")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_API.into())
    })
}

/// One client for every request, unless `OAK_SHARED_CLIENT=0`.
pub fn shared_client() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("OAK_SHARED_CLIENT").map_or(true, |v| v.trim() != "0"))
}

fn log_file() -> Option<&'static Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("OAK_BENCH_LOG").filter(|p| !p.is_empty())?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(Mutex::new)
    })
    .as_ref()
}

/// The timeline log is on.
pub fn on() -> bool {
    log_file().is_some()
}

/// Wall-clock time in Unix milliseconds, with the fraction.
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Appends an event for conversation `conv`; `extra`'s fields join it.
pub fn log(conv: &str, ev: &str, extra: Value) {
    let Some(file) = log_file() else { return };
    let mut line = json!({"t": now(), "ev": ev, "conv": conv});
    if let (Some(o), Value::Object(x)) = (line.as_object_mut(), extra) {
        o.extend(x);
    }
    let mut f = file.lock().unwrap();
    let _ = writeln!(f, "{line}");
}
