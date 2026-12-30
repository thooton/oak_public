//! The transcript as a phone shows it (`crate::remote`): the same items,
//! names, summaries and lines the window draws, as JSON. What a row opens on
//! (a call's input and output, a thought's text) is asked for when it is
//! opened (`step`), so a long conversation is a small message.

use super::*;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Where an item goes: its message (`LIVE` for the reply streaming in) and
/// its place among that message's.
pub(crate) type Key = (usize, usize);
pub(crate) const LIVE: usize = 1 << 40;

fn rgb(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// A picture, named so it can be asked for (`image`).
fn picture(b: &Value) -> Value {
    match b["blob"].as_str() {
        Some(name) => json!(name),
        None => json!(format!("h{:016x}", crate::hash_of(&b["data"].as_str().unwrap_or("")))),
    }
}

fn status(r: Option<&ToolOut>) -> u8 {
    match r {
        None => 0,
        Some(r) if r.error => 2,
        Some(_) => 1,
    }
}

/// What the model wrote for a step: the provider's count (for the whole
/// reply, on its first step) or an estimate (`written`).
fn tokens(b: &Value) -> (u64, u64) {
    let kept = b["_oak_out"].as_u64().unwrap_or(0);
    let rough = b["_oak_tokens"].as_u64().unwrap_or_else(|| {
        crate::rolling::estimate(b["text"].as_str().or_else(|| b["_oak_partial"].as_str()).map_or_else(|| b["input"].to_string().len(), str::len))
    });
    (kept, rough)
}

/// A line Oak added, without its tags.
fn bare(raw: &str) -> &str {
    let body = raw.strip_prefix('<').and_then(|r| r.split_once('>')).map_or(raw, |(_, r)| r);
    body.rsplit_once("</").map_or(body, |(b, _)| b).trim()
}

fn revert(r: &Option<RevertAt>) -> Value {
    r.map_or(Value::Null, |r| json!([r.msg, r.block]))
}

fn item(x: &Item, results: &Results) -> Value {
    match x {
        Item::Summary { text, time, .. } => json!({"t": "s", "x": text, "at": time}),
        Item::Note(s, at) => json!({"t": "n", "x": bare(s), "i": if s.starts_with(agent::ALERT_TAG) { "\u{f0026}" } else { TASK_NOTE_ICON }, "up": s.starts_with(NOTE_TAG), "at": at}),
        Item::Beat(s, at) => json!({"t": "n", "x": bare(s), "i": HEARTBEAT_ICON, "at": at}),
        Item::Checker(s, at) => json!({"t": "n", "x": bare(s), "i": CHECKER_ICON, "at": at}),
        Item::AskReply(s, at) => json!({"t": "n", "x": bare(s), "i": CHECK_ICON, "at": at}),
        Item::AgentMessage { from, last, body, at, .. } => json!({"t": "g", "from": from, "last": last, "x": body, "at": at}),
        Item::Mark(m) => {
            let (text, icon) = mark_words(m);
            let kind = match m.kind {
                MarkKind::Failed => "bad",
                MarkKind::Limit => "limit",
                MarkKind::GoalFinished => "goal",
                _ => "",
            };
            json!({"t": "m", "x": text, "i": icon.unwrap_or(CHECK_ICON), "k": kind, "more": if m.kind == MarkKind::GoalFinished { &m.text } else { "" }, "at": m.time, "done": m.done})
        }
        Item::UserText(s, r, at, _) => json!({"t": "u", "x": s, "r": revert(r), "at": at}),
        Item::Image(b, r) => json!({"t": "i", "p": picture(b), "r": revert(r)}),
        Item::File(b, r) => json!({"t": "f", "x": b["_oak_file"].as_str().or_else(|| b["title"].as_str()).unwrap_or("File"), "r": revert(r)}),
        Item::Text(s, _, at, tps, rewrite, end) => {
            let shown = rewrite.as_ref().map_or(*s, |r| shown_text(s, r));
            json!({"t": "a", "x": shown, "at": at, "tps": tps, "end": end})
        }
        Item::Thinking(b, key, streaming, _) => {
            let (kept, rough) = tokens(b);
            let has = !b["text"].as_str().unwrap_or("").trim().is_empty();
            json!({"t": "th", "x": thinking_words(b, *streaming), "k": [key.0.min(LIVE), key.1], "open": has, "live": streaming, "o": kept, "e": rough, "at": b["_oak_at"]})
        }
        Item::Tool(b, key) => {
            let partial = b["_oak_partial"].as_str().map(|raw| Value::Object(partial_input(raw)));
            let input = partial.as_ref().unwrap_or(&b["input"]);
            let (name, input) = tools::canonical_cow(b["name"].as_str().unwrap_or(""), input);
            let (name, input) = (name.as_ref(), input.as_ref());
            let result = results.get(b["id"].as_str().unwrap_or(""));
            let stats = edit_stats(name, input, result);
            let summary = if crate::quick::reads_handoff(b) { "the conversation so far (AWS Quick catching up)".to_string() } else { tool_summary(name, input) };
            let (kept, rough) = tokens(b);
            json!({
                "t": "w", "n": shown(b), "x": summary.head(300), "c": rgb(tool_color(name)), "s": status(result),
                "k": [key.0.min(LIVE), key.1], "d": stats.map(|(a, r)| [a, r]), "l": line_span(name, input, result),
                "w": partial.is_some(), "o": kept, "e": rough, "at": b["_oak_at"],
            })
        }
        Item::Display(b, _) => match results.get(b["id"].as_str().unwrap_or("")) {
            None => json!({"t": "d", "wait": true}),
            Some(r) if r.error => json!({"t": "d", "bad": r.text}),
            Some(r) => json!({"t": "d", "f": r.display.iter().map(|f| {
                let path = f["path"].as_str().unwrap_or("");
                json!({
                    "n": f["name"].as_str().unwrap_or(path),
                    "path": path,
                    "p": f.get("image").map(picture),
                    "x": f["text"], "lines": f["lines"],
                    "size": f["bytes"].as_u64().map(size_text),
                })
            }).collect::<Vec<_>>()}),
        },
    }
}

/// The items of `conv` from message `from` on, with the reply streaming in.
pub(crate) fn items(conv: &Conversation, live: &Live, from: usize) -> Vec<(Key, Value)> {
    let (items, msgs, results) = items_at(conv, live);
    let mut out: Vec<(Key, Value)> = vec![];
    for (x, m) in items.iter().zip(msgs) {
        if m < from {
            continue;
        }
        let m = m.min(LIVE);
        let n = out.last().filter(|(k, _)| k.0 == m).map_or(0, |(k, _)| k.1 + 1);
        out.push(((m, n), item(x, &results)));
    }
    out
}

/// What a step (a call or a thought, at block `key`) opens on.
pub(crate) fn step(conv: &Conversation, live: &Live, key: Key) -> Result<Value, String> {
    let gone = || "That step isn't there any more.".to_string();
    let (all, _, results) = items_at(conv, live);
    let x = all
        .iter()
        .find(|x| matches!(x, Item::Tool(_, k) | Item::Thinking(_, k, ..) if (k.0.min(LIVE), k.1) == key))
        .ok_or_else(gone)?;
    match x {
        Item::Thinking(b, _, _, rewrite) => {
            let text = rewrite.as_ref().map(|r| r.text.as_str()).filter(|t| !t.is_empty());
            Ok(json!({"x": text.unwrap_or_else(|| b["text"].as_str().unwrap_or("").trim())}))
        }
        Item::Tool(b, _) => {
            let partial = b["_oak_partial"].as_str().map(|raw| Value::Object(partial_input(raw)));
            let input = partial.as_ref().unwrap_or(&b["input"]);
            let (name, input) = tools::canonical_cow(b["name"].as_str().unwrap_or(""), input);
            let (name, input) = (name.as_ref(), input.as_ref());
            let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
            let mut out = json!({});
            match name {
                "EDIT" | "Edit" if input["old_string"].is_string() => {
                    let (old, new) = (s("old_string"), s("new_string"));
                    let lines = diff_lines(&old, &new);
                    out["diff"] = lines.iter().take(1500).map(|(k, l)| json!([k.map_or(0, |a| if a { 1 } else { -1 }), l])).collect();
                }
                "WRITE" | "Write" => {
                    let (text, more) = cut_output(&s("content"));
                    out["in"] = json!(text);
                    out["in_more"] = json!(more);
                }
                _ if is_command(name) && input["command"].is_string() => out["in"] = json!(s("command")),
                _ if is_python(name) || name == "REPL" => out["in"] = json!(s("code")),
                "READ" | "Read" => {}
                _ => out["in"] = json!(input_fields(input, &[]).head(OUTPUT_SHOWN)),
            }
            let id = b["id"].as_str().unwrap_or("");
            match results.get(id) {
                Some(r) => {
                    let (text, more) = cut_output(&r.text);
                    out["out"] = json!(text);
                    out["more"] = json!(more);
                    out["bad"] = json!(r.error);
                    out["images"] = r.images.iter().map(|b| picture(b)).collect();
                }
                None => out["running"] = json!(if partial.is_some() { "writing…" } else { "running…" }),
            }
            Ok(out)
        }
        _ => Err(gone()),
    }
}

/// The picture `name` (as `picture` named it), no longer than `edge` on its
/// long side: its type and its bytes.
pub(crate) fn image(conv: &Conversation, live: &Live, name: &str, edge: u32) -> Option<(String, Vec<u8>)> {
    let bytes = match name.strip_prefix('h') {
        Some(_) if !name.contains('.') => {
            let (all, _, results) = items_at(conv, live);
            let is = |b: &&Value| picture(b) == name;
            let block = all
                .iter()
                .find_map(|x| match x {
                    Item::Image(b, _) => Some(*b).filter(is),
                    _ => None,
                })
                .or_else(|| results.values().find_map(|r| r.images.iter().copied().find(is).or_else(|| r.display.iter().filter_map(|f| f.get("image")).find(is))))?;
            crate::blobs::bytes_of(block)?
        }
        _ => std::fs::read(crate::blobs::path(name)?).ok()?,
    };
    shrink(bytes, edge)
}

/// The largest file sent to a phone (whole, in one answer).
const FILE_MAX: u64 = 25 << 20;

/// What a file is, by its name, for a browser to show: only what one does.
fn web_type(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "md" | "markdown" => "text/markdown",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

/// A file to open on the phone: where it is, its type and its bytes.
/// `link` is as a reply or a page writes it, against `folder` or, when a
/// file opened there leads to it, that file's own (`by`).
///
/// `part`: a stylesheet, script, picture or font the page `by` is made of,
/// which goes into the page. The page may be anyone's and can reach the
/// network, so it gets nothing but those, and only from its own folder or
/// the conversation's (never `<script src="…/.ssh/id_rsa">`).
pub(crate) fn file(folder: &Path, by: &str, link: &str, part: bool) -> Result<(PathBuf, &'static str, Vec<u8>), String> {
    let beside = Path::new(by).parent().filter(|_| !by.is_empty());
    let path = PathBuf::from(markdown::link_target(link, Some(beside.unwrap_or(folder))));
    let name = path.file_name().map_or_else(|| link.to_string(), |n| n.to_string_lossy().into_owned());
    if !path.is_absolute() {
        return Err(format!("{link} isn't a file on your computer."));
    }
    let gone = |_| format!("{name} isn't there any more, or can't be read.");
    let kind = web_type(&path);
    if part {
        // (With links and `..` followed, so neither leads out.)
        let real = path.canonicalize().map_err(gone)?;
        let within = [beside, Some(folder)].into_iter().flatten().filter_map(|f| f.canonicalize().ok()).any(|f| real.starts_with(f));
        let shows = web_type(&real).is_some_and(|k| ["text/css", "text/javascript"].contains(&k) || ["image/", "font/", "audio/", "video/"].iter().any(|p| k.starts_with(p)));
        if !within || !shows {
            return Err(format!("{name} can't be used by this page."));
        }
    }
    let meta = std::fs::metadata(&path).map_err(gone)?;
    if !meta.is_file() {
        return Err(format!("{name} isn't a file."));
    }
    if meta.len() > FILE_MAX {
        return Err(format!("{name} is too big to open here ({}).", size_text(meta.len())));
    }
    let bytes = std::fs::read(&path).map_err(gone)?;
    let kind = kind.unwrap_or_else(|| {
        let text = !bytes[..bytes.len().min(8192)].contains(&0) && std::str::from_utf8(&bytes).is_ok();
        if text { "text/plain" } else { "application/octet-stream" }
    });
    Ok((path, kind, bytes))
}

/// `bytes` (a picture) as they are when small, else smaller, as a JPEG.
pub(crate) fn shrink(bytes: Vec<u8>, edge: u32) -> Option<(String, Vec<u8>)> {
    let format = image::guess_format(&bytes).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    if img.width().max(img.height()) <= edge && bytes.len() <= 400 << 10 {
        return Some((format.to_mime_type().into(), bytes));
    }
    let small = if img.width().max(img.height()) > edge { img.resize(edge, edge, image::imageops::FilterType::Triangle) } else { img };
    let mut out = std::io::Cursor::new(vec![]);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&small.to_rgb8()).ok()?;
    Some(("image/jpeg".into(), out.into_inner()))
}
