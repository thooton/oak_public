//! Quick's own compaction, as the app's `/compact` asks for it: a
//! `summarize_session` frame naming the thread, on a socket joined to it.
//! Quick summarizes the thread itself, on its server, and the same thread
//! carries on from its summary (`context_summarization` says how it went,
//! `context_summarized` gives the thread's new size).

use super::*;
use crate::quick::socket::{PollFrame, Socket};
use std::time::Instant;

/// How long a compaction may take before Oak gives up waiting on it.
const LIMIT: Duration = Duration::from_secs(900);

/// How many times a skipped compaction is asked for.
const RETRIES: u32 = 4;

/// How a compaction ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    /// Quick summarized the thread; its size after, when Quick said it
    /// (tokens).
    Compacted(Option<u64>),
    /// Quick didn't (nothing to summarize, one already running): why.
    Skipped(String),
}

/// The thread's size in a `context_summarized` (or `turn_usage`) payload:
/// its total, else its share of the window.
pub(crate) fn size_in(p: &Value) -> Option<u64> {
    if let Some(t) = p["total_tokens"].as_u64() {
        return Some(t.saturating_sub(p["output_tokens"].as_u64().unwrap_or(0)));
    }
    let pct = p["context_percent"].as_f64()?;
    let window = p["context_window"].as_u64()?;
    Some((pct / 100.0 * window as f64).round() as u64)
}

/// Whether frame `f` is about `thread`.
fn of(f: &Value, thread: &str) -> bool {
    let named = [&f["thread_id"], &f["session_id"], &f["payload"]["thread_id"], &f["payload"]["session_id"]];
    let ids: Vec<&str> = named.iter().filter_map(|v| v.as_str()).collect();
    ids.is_empty() || ids.contains(&thread)
}

/// Compacts Quick thread `thread` on login `account`, as `/compact` does,
/// and waits for it to finish. `status` hears what Quick says as it goes.
pub(crate) fn compact(thread: &str, account: &str, status: &dyn Fn(&str)) -> Result<Outcome, String> {
    login::set_using(Some(account.to_string()));
    let token = login::access_token_of(account, None)?;
    let host = login::host_of(account)?;
    let path = format!(
        "/streaming/quickwork-chat-bidirectional-stream?surfaceType={SURFACE}&token={}&workingSessionId={thread}&channel=prod",
        turn::urlencode(&token)
    );
    let mut sock = Socket::connect(&host, &path)?;
    let base = json!({"surfaceType": SURFACE, "appVersion": APP_VERSION});
    let mut connect = base.clone();
    connect["actor_id"] = json!("");
    let mut home = base.clone();
    home["session_id"] = json!("home");
    home["focus_only"] = json!(true);
    let mut focus = base.clone();
    focus["session_id"] = json!(thread);
    focus["focus_only"] = json!(true);
    if crate::quick::incognito_on(thread) {
        focus["incognito"] = json!(true);
    }
    for f in [
        json!({"type": "session_connect", "payload": connect}),
        json!({"type": "session_connect", "payload": home}),
        json!({"type": "session_connect", "payload": focus}),
    ] {
        sock.send(&f).map_err(|e| format!("Quick closed the socket while connecting: {e}"))?;
    }
    let _ = sock.drain_pending();
    let ask = |sock: &mut Socket| {
        sock.send(&json!({"type": "summarize_session", "payload": {"session_id": thread}}))
            .map_err(|e| format!("Quick closed the socket before the compaction started: {e}"))
    };
    ask(&mut sock)?;
    status("Compacting the conversation on Quick");
    let debug = std::env::var("OAK_QUICK_DEBUG").is_ok();
    let started = Instant::now();
    let mut done: Option<Instant> = None;
    let mut size = None;
    // A reply Oak just ended may still be winding down on Quick, which
    // then skips the compaction: it is asked again a few times.
    let mut tries = 1;
    let mut again: Option<Instant> = None;
    loop {
        if again.is_some_and(|at| Instant::now() >= at) {
            again = None;
            tries += 1;
            ask(&mut sock)?;
        }
        if started.elapsed() > LIMIT {
            return Err("Quick didn't finish the compaction in 15 minutes.".into());
        }
        // Once it's done, a moment for the new size to come.
        if done.is_some_and(|d| size.is_some() || d.elapsed() > Duration::from_secs(3)) {
            return Ok(Outcome::Compacted(size));
        }
        let f = match sock.poll_next(Duration::from_millis(100)) {
            PollFrame::Frame(f) => f,
            PollFrame::Idle => continue,
            PollFrame::Closed if done.is_some() => return Ok(Outcome::Compacted(size)),
            PollFrame::Closed => {
                let why = sock.close_reason().map(|r| format!(" ({r})")).unwrap_or_default();
                return Err(format!("Quick closed the connection during the compaction{why}."));
            }
        };
        let kind = f["type"].as_str().unwrap_or("");
        if debug {
            eprintln!("COMPACT FRAME {kind}: {}", f.to_string().chars().take(600).collect::<String>());
        }
        if !of(&f, thread) {
            continue;
        }
        let p = &f["payload"];
        match kind {
            "context_summarization" => match p["status"].as_str().unwrap_or("") {
                "started" => status("Quick is summarizing the conversation"),
                "completed" | "succeeded" | "done" => done = Some(Instant::now()),
                "skipped" if tries < RETRIES => again = Some(Instant::now() + Duration::from_secs(3)),
                "skipped" => {
                    let why = p["reason"].as_str().unwrap_or("nothing to summarize");
                    return Ok(Outcome::Skipped(why.to_string()));
                }
                "failed" => {
                    let why = p["reason"].as_str().or(p["error"].as_str()).unwrap_or("no reason given");
                    return Err(format!("Quick's compaction failed: {why}"));
                }
                _ => {}
            },
            // Quick's answer to the request itself.
            "summarize_result" if p["success"].as_bool() == Some(false) => {
                let why = p["reason"].as_str().or(p["error"].as_str()).or(p["status"].as_str()).unwrap_or("refused").to_string();
                if tries < RETRIES {
                    again = Some(Instant::now() + Duration::from_secs(3));
                } else {
                    return Ok(Outcome::Skipped(why));
                }
            }
            "summarize_result" if p["status"].as_str() == Some("skipped") => {
                let why = p["reason"].as_str().unwrap_or("nothing to summarize").to_string();
                if tries < RETRIES {
                    again = Some(Instant::now() + Duration::from_secs(3));
                } else {
                    return Ok(Outcome::Skipped(why));
                }
            }
            "context_summarized" => {
                size = size_in(p).or(size);
                done.get_or_insert_with(Instant::now);
            }
            "error" => {
                let why = p["message"].as_str().or(p["error"].as_str()).map(str::to_string).unwrap_or_else(|| p.to_string());
                return Err(format!("Quick refused the compaction: {why}"));
            }
            _ => {}
        }
    }
}
