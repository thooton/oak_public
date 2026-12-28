//! The transcript: a conversation's messages, tool rows, marks and notices as
//! they are drawn, and the cards at its end (ASK, the queue).

use super::*;

pub(crate) mod phone;
pub(crate) use crate::look::{ROW_H, size_text};
use crate::theme::{hex, mix};
use crate::widgets::{chevron, clip_width, draw_pencil, draw_x, icon_button, paint_pause};

/// Every tool call's result, by call id (`items_at`), hashed with
/// `QuickHasher`: the map is built every frame.
pub(crate) type Results<'a> = HashMap<&'a str, ToolOut<'a>, QuickState>;

/// A tool result as the transcript shows it.
pub(crate) struct ToolOut<'a> {
    /// Borrowed from the conversation, unless its blocks had to be joined.
    text: std::borrow::Cow<'a, str>,
    images: Vec<&'a Value>,
    error: bool,
    /// The files a DISPLAY call shows (see `tools::display`).
    display: &'a [Value],
    /// The model sees it cleared (`rolling::CLEARED` in its place).
    pub(crate) cleared: bool,
    /// A REPL's: the calls its script made (`agent::repl::CALLS_KEY`).
    calls: &'a [Value],
}

/// Bytes that start like an image file (for a dropped file without an image extension).
fn image_like(b: &[u8]) -> bool {
    image::guess_format(b).is_ok()
}

/// The largest PDF sent as a document (the API takes requests up to 32 MB).
const MAX_PDF: usize = 20_000_000;
/// The largest text file sent as a document.
const MAX_TEXT_FILE: usize = 500_000;

/// An attached file as a content block: an image as an image, a PDF or a
/// text file as a document, anything else as a note with its path (the
/// model can't take the bytes, but can open the file with its tools). The
/// file's name goes in `_oak_file` (dropped before sending) for the UI.
pub(crate) fn file_block(path: &std::path::Path, bytes: &[u8]) -> Result<Value, String> {
    use base64::Engine;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    if images::is_image_path(path) || image_like(bytes) {
        return images::from_bytes(bytes).map(|i| i.block());
    }
    if bytes.starts_with(b"%PDF") && bytes.len() <= MAX_PDF {
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        return Ok(
            serde_json::json!({"type": "document", "media_type": "application/pdf", "data": data, "title": name, "_oak_file": name}),
        );
    }
    if bytes.len() <= MAX_TEXT_FILE
        && let Ok(text) = std::str::from_utf8(bytes)
        && !text.contains('\0')
    {
        let text = if text.trim().is_empty() {
            "(empty file)"
        } else {
            text
        };
        return Ok(
            serde_json::json!({"type": "document", "media_type": "text/plain", "data": text, "title": name, "_oak_file": name}),
        );
    }
    // (Never empty: an empty file is text.)
    let text = format!(
        "[Attached file: {} ({}). It isn't included here (too big, or not text, an image or a PDF); open it from disk if you need it.]",
        path.display(),
        size_text(bytes.len() as u64)
    );
    // (`_oak_path`, never sent to a model: a plugin's tab may upload the
    // file itself.)
    Ok(
        serde_json::json!({"type": "text", "text": text, "_oak_file": name, "_oak_path": path.display().to_string()}),
    )
}

/// An attachment as the UI shows it: an image as a thumbnail `h` tall,
/// any other file as a chip with its name.
pub(crate) fn attachment_view(
    ui: &mut Ui,
    t: &Theme,
    block: &Value,
    h: f32,
) -> Option<egui::Response> {
    if block["type"] == "image" {
        return images::show(ui, block, h);
    }
    Some(file_chip(ui, t, block))
}

/// A box with a file's name in it.
fn file_chip(ui: &mut Ui, t: &Theme, block: &Value) -> egui::Response {
    let name = block["_oak_file"]
        .as_str()
        .or(block["title"].as_str())
        .unwrap_or("file");
    let icons = markdown::icon_font(14.0);
    let what = match block["media_type"].as_str() {
        Some("application/pdf") => "PDF, sent as a document",
        Some(_) => "text, sent as a document",
        None => "sent as its path: the model can open it from disk",
    };
    egui::Frame::new()
        .fill(t.panel)
        .corner_radius(crate::gravity::radius(t, 10.0))
        .stroke(Stroke::new(1.0, t.line))
        .inner_margin(Margin {
            left: 8,
            right: 24,
            top: 6,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(FILE_ICON).font(icons).color(t.ink3));
                ui.add(egui::Label::new(RichText::new(name).small().color(t.ink2)).truncate());
            });
        })
        .response
        .on_hover_text(format!("{name}\n{what}"))
}

/// Nerd Font: a file.
const FILE_ICON: &str = "\u{ea7b}";

pub(crate) fn tool_summary(name: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
    match name {
        // The model's summary of the command, as it gave it (the tense
        // stays); the command itself for calls from before summaries
        // (and BASH, EXECUTE's old name).
        // Cloud sessions' Bash calls (Claude Code's names) give theirs as
        // the description.
        "EXECUTE" | "TASK_NEW" | "BASH" | "Bash" => {
            if name == "EXECUTE"
                && let Some(action) = input["action"].as_str().map(|a| a.trim().to_ascii_lowercase())
                && matches!(action.as_str(), "continue" | "stop")
            {
                return input["id"]
                    .as_u64()
                    .map_or(action.clone(), |id| format!("{action} task {id}"));
            }
            let summary = if name == "Bash" {
                s("description")
            } else {
                s("summary")
            };
            if summary.trim().is_empty() {
                s("command")
            } else {
                crate::tools::one_line(&summary)
            }
        }
        // Python a provider's agent runs (Quick's run_python tools): what it
        // says the code does, else the code's first line.
        _ if is_python(name) => {
            let explanation = s("explanation");
            if explanation.trim().is_empty() {
                python_line(&s("code"))
            } else {
                crate::tools::one_line(&explanation)
            }
        }
        "READ" | "WRITE" | "EDIT" | "CD" => s("path"),
        // A Code Mode script: its first line that isn't blank or a comment's start.
        "REPL" => {
            let code = s("code");
            let line = code
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with("//"))
                .or_else(|| code.lines().map(str::trim).find(|l| !l.is_empty()))
                .unwrap_or("");
            line.trim_start_matches("// ").to_string()
        }
        // Claude Code's tools, in cloud sessions.
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
            if input["file_path"].is_string() {
                s("file_path")
            } else {
                s("notebook_path")
            }
        }
        "Grep" | "Glob" => s("pattern"),
        "WebFetch" => s("url"),
        "WebSearch" => s("query"),
        "Agent" | "Task" => s("description"),
        "TodoWrite" => format!("{} to-dos", input["todos"].as_array().map_or(0, Vec::len)),
        // One image in full: its number on a sheet, or its link.
        "SEARCH" if input["image"].is_string() || input["image"].is_number() => {
            let image = input["image"]
                .as_str()
                .map_or_else(|| input["image"].to_string(), |i| i.trim().to_string());
            if image.starts_with("http") {
                image
            } else {
                format!("image {image}")
            }
        }
        "SEARCH" => {
            let about = if s("objective").is_empty() {
                input["queries"][0].as_str().unwrap_or("").to_string()
            } else {
                s("objective")
            };
            if input["images"] == true {
                format!("images: {about}")
            } else {
                let provider = input["provider"]
                    .as_str()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_else(|| "auto".to_string());
                format!("{provider}: {about}")
            }
        }
        // (Without an ID: the task started last in the same reply.)
        "TASK_GET_NEW_OUTPUT" if input["id"].is_null() => "the new task".into(),
        "TASK_WAIT" if input["id"].is_null() => format!("the new task, up to {}s", input["timeout"]),
        "TASK_GET_NEW_OUTPUT" | "TASK_DELETE" | "TASK_STOP" | "TASK_CONTINUE" => format!("task {}", input["id"]),
        "TASK_WAIT" => format!("task {}, up to {}s", input["id"], input["timeout"]),
        "NOTE_NEW" => s("text"),
        "NOTE_UPDATE" => format!("note {}: {}", input["id"], s("text")),
        "SET_TITLE" => s("title"),
        "NOTE_EDIT" => format!("note {}: {} → {}", input["id"], s("old_string"), s("new_string")),
        "NOTE_APPEND" => format!("note {}: + {}", input["id"], s("text")),
        "NOTE_DELETE" => match input["ids"].as_array().filter(|a| !a.is_empty()) {
            Some(ids) => {
                let mut ids: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
                if input["id"].is_u64() {
                    ids.push(input["id"].to_string());
                }
                format!("notes {}", ids.join(", "))
            }
            None => format!("note {}", input["id"]),
        },
        "HEARTBEAT_START" => format!(
            "every {}: {}",
            agent::every(input["interval_minutes"].as_u64().unwrap_or(0)),
            s("message")
        ),
        "HEARTBEAT_STOP" => format!("heartbeat {}", input["id"]),
        "TIMER_START" => format!("in {} min: {}", input["minutes"], s("message")),
        "SCHEDULE_ADD" | "TIME_SET" => {
            // (As the model wrote it: "in 20m" is another moment by now.)
            let said = |k: &str, word: &str| input[k].as_str().filter(|v| !v.is_empty()).map(|v| format!("{word}{v}"));
            let when = [said("in", "in "), said("every", "every "), said("at", "at "), said("time", "at "), said("cron", "by "), said("until", "until ")];
            let when: Vec<String> = when.into_iter().flatten().collect();
            let what = if s("name").is_empty() { s("message") } else { s("name") };
            if when.is_empty() { what } else { format!("{}: {what}", when.join(", ")) }
        }
        "SCHEDULE_REMOVE" | "TIME_CHANGE" | "TIME_STOP" | "TIME_RUN" => format!("schedule {}", input["id"]),
        "PROGRESS_SET" => format!(
            "{}, every {}",
            s("label"),
            agent::every(input["interval_minutes"].as_u64().unwrap_or(0))
        ),
        "OAK_DO" => format!("{} {} {}", s("plugin"), s("name"), input["with"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str()).collect::<Vec<_>>().join(" ")).trim().to_string(),
        "OAK_SET" => format!("{}: {}", s("name"), s("value")),
        _ if name.starts_with("OAK_") => ["what", "id", "about", "message", "percent"].iter().map(|k| s(k)).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(": "),
        "PROGRESS_REMOVE" => format!("meter {}", input["id"]),
        "FETCH" | "SCREENSHOT" | "BROWSER_GOTO" | "BROWSER_NEW_TAB" => s("url"),
        "BROWSER_SWITCH_TAB" => format!("tab {}", input["id"]),
        "BROWSER_CLOSE_TAB" => input["id"]
            .as_u64()
            .map(|id| format!("tab {id}"))
            .unwrap_or_default(),
        "BROWSER_OPEN" => {
            let mut parts: Vec<String> = vec![];
            if let Some(p) = input["profile"].as_str().filter(|p| !p.is_empty()) {
                parts.push(format!("profile {p}"));
            }
            if let Some(u) = input["url"].as_str().filter(|u| !u.is_empty()) {
                parts.push(u.to_string());
            }
            if let (Some(w), Some(h)) = (input["width"].as_u64(), input["height"].as_u64()) {
                parts.push(format!("{w}x{h}"));
            }
            parts.join(", ")
        }
        "BROWSER_COOKIES" => {
            let whose = if input["all"] == true {
                "all".to_string()
            } else {
                s("url")
            };
            match input["path"].as_str() {
                Some(p) => format!("{whose} → {p}").trim().to_string(),
                None => whose,
            }
        }
        "BROWSER_SET_COOKIES" => match input["cookies"].as_array() {
            Some(c) => c
                .iter()
                .filter_map(|c| c["name"].as_str())
                .collect::<Vec<_>>()
                .join(", "),
            None => format!("from {}", s("path")),
        },
        "BROWSER_DELETE_COOKIES" => {
            let scope = [s("name"), s("domain"), s("url")]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            if scope.is_empty() && input["all"] == true {
                "all".into()
            } else {
                scope
            }
        }
        "BROWSER_CLEAR_DATA" => [
            input["what"].as_str().unwrap_or("all").to_string(),
            s("origin"),
        ]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(", "),
        "BROWSER_EMULATE" => {
            let keys: Vec<&str> = input
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k.as_str())
                .collect();
            keys.join(", ")
        }
        "BROWSER_NETWORK" => match input["id"].as_u64() {
            Some(n) => format!(
                "#{n}{}",
                input["path"]
                    .as_str()
                    .map(|p| format!(" → {p}"))
                    .unwrap_or_default()
            ),
            None => s("filter"),
        },
        "BROWSER_PROFILES" => input["delete"]
            .as_str()
            .map(|d| format!("delete {d}"))
            .unwrap_or_default(),
        "BROWSER_RESIZE" => format!(
            "{}x{}{}",
            input["width"],
            input["height"],
            if input["mobile"] == true {
                ", mobile"
            } else {
                ""
            }
        ),
        "BROWSER_CLICK" | "BROWSER_HOVER" => {
            let at = match input["ref"].as_u64() {
                Some(n) => format!("[{n}]"),
                None => format!("{}, {}", input["x"], input["y"]),
            };
            match (
                input["button"].as_str().filter(|b| *b != "left"),
                input["clicks"].as_u64().filter(|c| *c > 1),
            ) {
                (None, None) => at,
                (b, c) => format!(
                    "{at} ({}{})",
                    b.map(|b| format!("{b} ")).unwrap_or_default(),
                    c.map_or("click".into(), |c| format!("x{c}"))
                ),
            }
        }
        "BROWSER_DRAG" => {
            let end = |r: &str, x: &str, y: &str| match input[r].as_u64() {
                Some(n) => format!("[{n}]"),
                None => format!("{}, {}", input[x], input[y]),
            };
            format!(
                "{} → {}",
                end("ref", "x", "y"),
                end("to_ref", "to_x", "to_y")
            )
        }
        "BROWSER_WAIT" => match input["text"].as_str() {
            Some(t) if input["gone"] == true => format!("until {t:?} is gone"),
            Some(t) => format!("for {t:?}"),
            None => "for the page to load".into(),
        },
        "BROWSER_TYPE" => match input["ref"].as_u64() {
            Some(n) => format!("[{n}] {}", s("text")),
            None => s("text"),
        },
        "BROWSER_KEY" => s("key"),
        "BROWSER_ACT" => {
            let commands = s("commands");
            let n = commands.lines().filter(|l| !l.trim().is_empty()).count();
            let first = crate::tools::one_line(commands.lines().find(|l| !l.trim().is_empty()).unwrap_or(""));
            if n > 1 { format!("{first} (+{} more)", n - 1) } else { first }
        }
        "BROWSER_EVAL" => crate::tools::one_line(&s("script")),
        "BROWSER_SCROLL" if input["ref"].is_u64() => format!("to [{}]", input["ref"]),
        "BROWSER_SCROLL" if input["dy"].is_number() || input["dx"].is_number() => {
            match (input["dx"].as_f64(), input["dy"].as_f64()) {
                (Some(dx), Some(dy)) => format!("{dx}, {dy} px"),
                (Some(dx), None) => format!("{dx} px across"),
                (None, dy) => format!("{} px", dy.unwrap_or(0.0)),
            }
        }
        "BROWSER_UPLOAD" => input["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        // A LOAD that loads a kit (one calling a kit's tool is shown as that
        // tool): the kit it loads.
        "LOAD" | "UNLOAD" => s("name").trim().to_string(),
        "AGENT_NEW" => s("name"),
        "AGENT_SEND" => {
            // A subagent's names it `id`; an Oak tab agent's names another `agent`.
            let to = match input["id"].as_u64().or_else(|| input["agent"].as_u64()) {
                Some(0) => agent::MAIN_LABEL.to_string(),
                Some(n) => format!("agent {n}"),
                None => "?".into(),
            };
            format!("to {to}: {}", crate::tools::one_line(&s("message")))
        }
        "AGENT_WAIT" => format!("up to {}s", input["timeout"]),
        "AGENT_STOP" | "AGENT_DELETE" => format!("agent {}", input["id"]),
        "REQUEST_ASK" => crate::tools::one_line(&s("about")),
        "ASK" => {
            let qs = input["questions"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let first = qs
                .first()
                .and_then(|q| q["question"].as_str())
                .unwrap_or("");
            if qs.len() > 1 {
                format!("{first} (+{} more)", qs.len() - 1)
            } else {
                first.to_string()
            }
        }
        // AWS Quick's agent's tools, whether Oak or Quick runs them.
        "file_read"
        | "file_read_pdf"
        | "file_read_docx"
        | "file_read_pptx"
        | "file_read_image"
        | "file_write"
        | "file_edit"
        | "file_delete"
        | "file_type"
        | "file_get_page_raster"
        | "folder_list"
        | "folder_create"
        | "file_matches"
        | "open_in_session_tab" => device_path(&s(if input["path"].is_string() {
            "path"
        } else {
            "file_path"
        })),
        "file_move" | "file_copy" => format!(
            "{} \u{2192} {}",
            device_path(&s("source")),
            device_path(&s("destination"))
        ),
        "fdfind" => s("args"),
        "ripgrep" => input["patterns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(" | "),
        "web_search"
        | "kg_search"
        | "file_rag_search"
        | "search_all"
        | "search_knowledge_bases"
        | "recall_memories"
        | "search_tools" => s("query"),
        "url_fetch" | "download_file" => s("url"),
        "load_skill" => s("skill_name"),
        "load_tools" => input["tool_names"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        "start_task" => {
            if s("name").is_empty() {
                crate::tools::one_line(&s("objective"))
            } else {
                s("name")
            }
        }
        "calendar_lookup" => format!(
            "{}-{:02}",
            input["year"],
            input["month"].as_u64().unwrap_or(0)
        ),
        "convert_timezone" => [s("time"), s("from_timezone"), s("to_timezone")]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" \u{2192} "),
        "message_react" | "ephemeral_react" => s("emoji"),
        // The WINDOW kit: the app or window, and what is done in it.
        "WINDOW_LAUNCH" => {
            let args = field_text(&input["args"]);
            if args.is_empty() || args == "null" { s("program") } else { format!("{} {args}", s("program")) }
        }
        "WINDOW_ATTACH" => {
            let desktop = matches!(s("target").as_str(), "desktop" | "monitor" | "screen");
            let what = match (desktop, s("title")) {
                (true, _) => format!("monitor {}", input["monitor"].as_u64().unwrap_or(0)),
                (false, title) if title.is_empty() => "a window the user picks".into(),
                (false, title) => title,
            };
            if s("why").is_empty() { what } else { format!("{what}: {}", crate::tools::one_line(&s("why"))) }
        }
        "WINDOW_ACT" => {
            let commands = s("commands");
            let mut lines = commands.lines().map(str::trim).filter(|l| !l.is_empty());
            let first = lines.next().unwrap_or("").to_string();
            let more = lines.count();
            let on = field_text(&input["window"]);
            let on = if on.is_empty() || on == "null" { String::new() } else { format!("{on}: ") };
            if more > 0 { format!("{on}{first} (+{more} more)") } else { format!("{on}{first}") }
        }
        "WINDOW_SHOT" | "WINDOW_CLOSE" | "WINDOW_DETACH" if input["window"].is_null() => "the current window".into(),
        // Any other tool (a protocol's, a plugin's, a new one): its input.
        _ => input_line(input),
    }
}

/// A "copy" button at the top right of a tool box (`inner`: its content),
/// shown while the pointer is over the box, that copies `text`. It reads
/// "copied" for a moment after. Drawn over the box, so selection stays.
fn copy_corner(ui: &mut Ui, t: &Theme, inner: Rect, text: &str) {
    // (Its own: a call's boxes share their `scope_id`, so one's button was the other's.)
    let id = ui.unique_id().with("box_copy");
    let at = ui.data(|d| d.get_temp::<f64>(id));
    let now = ui.input(|i| i.time);
    let copied = at.is_some_and(|a| now - a < 1.5);
    let area = inner.expand(10.0);
    let r = Rect::from_min_size(
        egui::pos2(area.right() - 52.0, area.top() + 4.0),
        vec2(48.0, 18.0),
    );
    let resp = ui.interact(r, id, Sense::click());
    if !copied && !ui.rect_contains_pointer(area) {
        return;
    }
    let p = ui.painter();
    p.rect_filled(r, 3.0, t.panel2);
    p.rect_stroke(r, 3.0, Stroke::new(1.0, t.line), egui::StrokeKind::Inside);
    let color = if copied {
        t.accent
    } else if resp.hovered() {
        t.ink
    } else {
        t.ink3
    };
    p.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        if copied { "copied" } else { "copy" },
        egui::FontId::proportional(11.0),
        color,
    );
    if resp.on_hover_text("Copy to clipboard").clicked() {
        ui.ctx().copy_text(text.trim_end().to_string());
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    if copied {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
    }
}

/// A tool's input or output, set into the tool block in the page color.
fn code_block(ui: &mut Ui, t: &Theme, text: &str, color: Color32) {
    crate::widgets::inset(ui, t, t.bg, 10, |ui| {
        let mut job = egui::text::LayoutJob::single_section(
            text.trim_end().to_string(),
            egui::TextFormat {
                font_id: markdown::code_font(12.5),
                color,
                ..Default::default()
            },
        );
        job.wrap.max_width = ui.available_width();
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let resp = ui.add(egui::Label::new(galley.clone()));
        markdown::note_path_in(ui, &resp, &galley, false);
        copy_corner(ui, t, ui.min_rect(), text);
    });
}

/// A SEARCH's results as a search engine page: each title a link, its
/// site under it, then its summary.
fn search_view(ui: &mut Ui, t: &Theme, hits: &[(String, String, String)]) {
    crate::widgets::inset(ui, t, t.bg, 10, |ui| {
        if hits.is_empty() {
            ui.label(RichText::new("No results").color(t.ink3));
        }
        for (i, (title, url, summary)) in hits.iter().enumerate() {
            if i > 0 {
                ui.add_space(8.0);
            }
            ui.hyperlink_to(RichText::new(title).strong(), url)
                .on_hover_text(url);
            let site = url
                .split_once("://")
                .map_or(url.as_str(), |(_, r)| r)
                .trim_end_matches('/');
            caption(ui, site, t.ink3);
            if !summary.is_empty() {
                ui.label(RichText::new(summary).color(t.ink2));
            }
        }
    });
}

/// Removed and added lines' backgrounds in a diff, and their signs.
const DIFF_RED: u32 = 0xe5534b;
const DIFF_GREEN: u32 = 0x57ab5a;

/// Past this many lines on a side, a change is compared by how it starts and
/// ends only (`diff_lines`).
const DIFF_LINES: usize = 400;

/// An edit's lines in order: those it keeps (None), removes (false) and adds
/// (true), a removed run before what replaces it. While its new text still
/// streams in, the old lines it hasn't come to yet read as removed, and turn
/// back as it writes them again.
fn diff_lines<'a>(old: &'a str, new: &'a str) -> Vec<(Option<bool>, &'a str)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - start;
    let end = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut out: Vec<(Option<bool>, &str)> = a[..start].iter().map(|l| (None, *l)).collect();
    if ma.len() > DIFF_LINES || mb.len() > DIFF_LINES {
        out.extend(ma.iter().map(|l| (Some(false), *l)));
        out.extend(mb.iter().map(|l| (Some(true), *l)));
    } else {
        // The longest run of lines both have, from each pair of places on.
        let w = mb.len() + 1;
        let mut long = vec![0u16; (ma.len() + 1) * w];
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                long[i * w + j] = if ma[i] == mb[j] { long[(i + 1) * w + j + 1] + 1 } else { long[(i + 1) * w + j].max(long[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() || j < mb.len() {
            if i < ma.len() && j < mb.len() && ma[i] == mb[j] {
                out.push((None, ma[i]));
                (i, j) = (i + 1, j + 1);
            } else if i < ma.len() && (j == mb.len() || long[(i + 1) * w + j] >= long[i * w + j + 1]) {
                out.push((Some(false), ma[i]));
                i += 1;
            } else {
                out.push((Some(true), mb[j]));
                j += 1;
            }
        }
    }
    out.extend(a[a.len() - end..].iter().map(|l| (None, *l)));
    out
}

/// `lines` (`diff_lines`) as `code_view` takes them: runs of a kind joined,
/// the kept ones indented as far as a sign takes.
fn diff_parts(lines: &[(Option<bool>, &str)]) -> Vec<(Option<bool>, String)> {
    let mut parts: Vec<(Option<bool>, String)> = vec![];
    for (kind, line) in lines {
        let line = if kind.is_none() { format!("  {line}") } else { line.to_string() };
        match parts.last_mut() {
            Some((k, text)) if k == kind => {
                text.push('\n');
                text.push_str(&line);
            }
            _ => parts.push((*kind, line)),
        }
    }
    parts
}

/// An edit's change, colored for `path`; `copy` is what its copy button
/// copies.
fn diff_view(ui: &mut Ui, t: &Theme, path: &str, lines: &[(Option<bool>, &str)], copy: &str) {
    let parts = diff_parts(lines);
    let parts: Vec<highlight::Part> = parts.iter().map(|(k, s)| (*k, s.as_str())).collect();
    // (Its copy button's id apart from the result's under it.)
    ui.push_id("diff", |ui| code_view(ui, t, highlight::for_path(path), &parts, Some(copy)));
}

/// The language of a command's output, when it is clearly code: a file
/// printed whole (`cat`, `head`, `tail`, `type`, `sed -n` of one file,
/// whose name tells), or output that reads as code.
fn output_syntax(command: &str, out: &str) -> Option<highlight::Syntax> {
    let simple = !command.contains(['|', ';', '>', '<']) && !command.contains("&&");
    let words: Vec<&str> = command.split_whitespace().collect();
    if simple
        && let (Some(first), Some(last)) = (words.first(), words.last())
        && matches!(
            *first,
            "cat" | "head" | "tail" | "type" | "sed" | "bat" | "less" | "more"
        )
        && words.len() >= 2
        && let Some(s) = highlight::for_path(last.trim_matches(['"', '\'']))
    {
        return Some(s);
    }
    highlight::detect(out)
}

/// READ's output: the line numbers in a faint gutter, the lines colored
/// as code when they are. False if the output isn't numbered lines (a
/// note, an image's description), to be shown as text instead.
fn read_view(ui: &mut Ui, t: &Theme, path: &str, out: &str) -> bool {
    let body = out.trim_end();
    // "[N more lines; use offset …]" goes under the code, as a note.
    let (body, note) = match body.rfind("\n\n[") {
        Some(i) if body.ends_with(']') => (&body[..i], Some(body[i + 2..].trim())),
        _ => (body, None),
    };
    let mut gutter = vec![];
    let mut code = String::new();
    let lines: Vec<&str> = body.split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        let numbered = line
            .split_once('\t')
            .map(|(n, rest)| (n.trim_start(), rest))
            .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let Some((n, rest)) = numbered else {
            // (The last line may be cut short by the length shown.)
            if i + 1 == lines.len() && i > 0 {
                break;
            }
            return false;
        };
        gutter.push(n);
        if gutter.len() > 1 {
            code.push('\n');
        }
        code.push_str(rest);
    }
    if gutter.is_empty() {
        return false;
    }
    let syntax = highlight::for_file(path, &code);
    let font = markdown::code_font(12.5);
    crate::widgets::inset(ui, t, t.bg, 10, |ui| {
        let mut job = highlight::numbered_job(
            &gutter,
            &code,
            syntax.as_ref(),
            &font,
            &highlight::Palette::for_theme(t),
            t.ink4,
        );
        job.wrap.max_width = ui.available_width();
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let resp = ui.add(egui::Label::new(galley.clone()).selectable(true));
        markdown::note_path_in(ui, &resp, &galley, false);
        if let Some(note) = note {
            caption(ui, note, t.ink3);
        }
        copy_corner(ui, t, ui.min_rect(), &code);
    });
    true
}

/// Code colored for `syntax` (None: plain), in a block like `code_block`;
/// its copy button copies `copy`, else the shown text. Diff parts (an
/// EDIT's old and new text) get a red or green background across the
/// block.
fn code_view(
    ui: &mut Ui,
    t: &Theme,
    syntax: Option<highlight::Syntax>,
    parts: &[highlight::Part],
    copy: Option<&str>,
) {
    let font = markdown::code_font(12.5);
    crate::widgets::inset(ui, t, t.bg, 10, |ui| {
        let (mut job, kinds) = highlight::job(
            parts,
            syntax.as_ref(),
            &font,
            &highlight::Palette::for_theme(t),
        );
        job.wrap.max_width = ui.available_width();
        let galley = ui.painter().layout_job(job);
        // The backgrounds go under the text, so their slot comes first.
        let bg = ui.painter().add(egui::Shape::Noop);
        let resp = ui.add(egui::Label::new(galley.clone()));
        markdown::note_path_in(ui, &resp, &galley, false);
        let (red, green) = (
            mix(t.bg, hex(DIFF_RED), 0.16),
            mix(t.bg, hex(DIFF_GREEN), 0.16),
        );
        let (left, right) = (ui.min_rect().left() - 10.0, ui.min_rect().right() + 10.0);
        let mut shapes = vec![];
        let mut line = 0;
        for row in &galley.rows {
            if let Some(Some(added)) = kinds.get(line) {
                let r = row.rect().translate(resp.rect.min.to_vec2());
                let r = Rect::from_x_y_ranges(left..=right, r.top()..=r.bottom());
                shapes.push(egui::Shape::rect_filled(
                    r,
                    0.0,
                    if *added { green } else { red },
                ));
            }
            if row.ends_with_newline {
                line += 1;
            }
        }
        ui.painter().set(bg, egui::Shape::Vec(shapes));
        let text: String = parts.iter().map(|(_, s)| *s).collect::<Vec<_>>().join("\n");
        copy_corner(ui, t, ui.min_rect(), copy.unwrap_or(&text));
    });
}

thread_local! {
    /// The conversation whose transcript is being drawn (hashed), set by
    /// `for_conversation`: ids made from a reply's place in it (`key_id`)
    /// include it, so a side chat, whose replies keep their source's
    /// places, never shares a widget with its source beside it.
    static SALT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Draws with ids keyed to the conversation `id` (see `SALT`).
pub(crate) fn for_conversation<R>(id: &str, f: impl FnOnce() -> R) -> R {
    let salt = Id::unique(id).value();
    let before = SALT.with(|c| c.replace(salt));
    let r = f();
    SALT.with(|c| c.set(before));
    r
}

/// The id named `what` for the item at `key` in this conversation.
fn key_id(what: &str, key: (usize, usize)) -> Id {
    Id::unique((what, key, SALT.with(|c| c.get())))
}

/// Draws a reply's text as markdown.
pub(crate) fn markdown(ui: &mut Ui, t: &Theme, text: &str, key: (usize, usize)) {
    let id = key_id("markdown", key);
    crate::select::message(
        ui,
        id,
        || markdown::plain_text(text),
        |ui| markdown::show(ui, t, text, id),
    );
}

/// Draws a reply's text as markdown, its code blocks colored for their
/// language (`oak_sdk::ui::markdown_highlighted`: plugins' replies).
pub(crate) fn markdown_highlighted(ui: &mut Ui, t: &Theme, text: &str, key: (usize, usize)) {
    let id = key_id("markdown", key);
    crate::select::message(
        ui,
        id,
        || markdown::plain_text(text),
        |ui| markdown::show_highlighted(ui, t, text, id),
    );
}

/// One thing the transcript shows, in order.
pub(crate) enum Item<'a> {
    /// Smart context summarized the conversation here: the summary, the
    /// message it stands in for everything before (the cut), and when it
    /// was made (which tells banners apart).
    Summary {
        text: &'a str,
        cut: usize,
        time: i64,
    },
    /// A task notification, and a heartbeat or a scheduled message, as sent to the model, and when
    /// (none from before OAK kept the time).
    Note(&'a str, Option<i64>),
    Beat(&'a str, Option<i64>),
    /// The user's answers to questions asked during a goal (or an older
    /// Oak's answer to a REQUEST_ASK), as sent to the model.
    AskReply(&'a str, Option<i64>),
    /// A message from another session (a subagent, or for a subagent the
    /// main session or another agent); `last` marks a final reply.
    AgentMessage {
        from: &'a str,
        last: bool,
        body: &'a str,
        key: (usize, usize),
        at: Option<i64>,
    },
    /// A /goal or /effort taking effect, or a usage limit; never sent.
    Mark(&'a Mark),
    /// What the user wrote; the last item of each message the user sent
    /// carries where a revert to before that message goes back to. True
    /// when it ends the user's turn (`mark_turn_ends`).
    UserText(&'a str, Option<RevertAt<'a>>, Option<i64>, bool),
    Image(&'a Value, Option<RevertAt<'a>>),
    /// An attached file that isn't an image.
    File(&'a Value, Option<RevertAt<'a>>),
    /// A reply's text, when it came (none while it streams in, or from
    /// before OAK kept the time), the reply's output speed in tokens per
    /// second (when the provider reported its output token count); true
    /// with Unslop, how its rewrite stands; true when it ends the model's
    /// turn.
    Text(
        &'a str,
        (usize, usize),
        Option<i64>,
        Option<f64>,
        Option<rewrites::State<'a>>,
        bool,
    ),
    /// A thinking block; true while it is still streaming; with Rewrite
    /// thinking, how its rewrite stands.
    Thinking(&'a Value, (usize, usize), bool, Option<rewrites::Thoughts>),
    /// A tool call, and its message and block.
    Tool(&'a Value, (usize, usize)),
    /// A DISPLAY call: the files it shows, in the chat itself.
    Display(&'a Value, (usize, usize)),
}

/// Where reverting to before a user's message goes back to: its first
/// block (message, block) and that block, which must still be there.
#[derive(Clone, Copy)]
pub(crate) struct RevertAt<'a> {
    pub(crate) msg: usize,
    pub(crate) block: usize,
    first: &'a Value,
}

/// `draft`: the reply streaming in will be rewritten (Unslop): its text
/// once done, its thinking (with Rewrite thinking) as it comes.
fn push_assistant<'a>(
    out: &mut Vec<Item<'a>>,
    b: &'a Value,
    key: (usize, usize),
    live: bool,
    draft: bool,
) {
    let (mut kind, mut text, mut name) = (None, None, None);
    let (mut at, mut tps, mut ms, mut rewrite) = (None, None, None, None);
    let rewrite_key = rewrites::key();
    if let Value::Object(o) = b {
        for (k, x) in o {
            match k.as_str() {
                "type" => kind = x.as_str(),
                "text" => text = x.as_str(),
                "name" => name = x.as_str(),
                "_oak_at" => at = Some(x),
                "_oak_tps" => tps = Some(x),
                "_oak_ms" => ms = Some(x),
                _ if k == rewrite_key => rewrite = Some(x),
                _ => {}
            }
        }
    }
    match kind.unwrap_or("") {
        "text" => {
            if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                let rewrite = rewrite.map(rewrites::state_of).or(if draft {
                    Some(rewrites::State::Drafting)
                } else {
                    None
                });
                out.push(Item::Text(
                    text,
                    key,
                    at.and_then(Value::as_i64),
                    tps.and_then(Value::as_f64),
                    rewrite,
                    false,
                ));
            }
        }
        "reasoning" => {
            // Thinking streaming in that will be rewritten shows none of
            // itself until its rewrite does.
            let rewrite = rewrite
                .and_then(|_| rewrites::thoughts(b, live))
                .or_else(|| {
                    (draft && rewrites::thinking() && text.is_some_and(|t| !t.trim().is_empty()))
                        .then(|| rewrites::Thoughts {
                            pending: true,
                            ..Default::default()
                        })
                });
            out.push(Item::Thinking(b, key, live && ms.is_none(), rewrite))
        }
        // Quick's device Python, run as Oak calls: those are shown instead.
        "tool_call" if b.get(crate::quick::QUIET_KEY).is_some() => {}
        "tool_call" if name.is_some_and(|n| n == "DISPLAY") => out.push(Item::Display(b, key)),
        "tool_call" => out.push(Item::Tool(b, key)),
        _ => {}
    }
}

/// What the transcript reads of a user-turn block, in one pass over it.
#[derive(Clone, Copy, Default)]
struct UserBlock<'a> {
    kind: Option<&'a str>,
    text: Option<&'a str>,
    /// Carries `_oak_file` (an attached text file).
    file: bool,
    /// Carries `images::COPY_KEY`: where the image before it was saved, for
    /// the model. Part of the user's message, but not shown.
    copy_note: bool,
    /// Carries `_oak_goal` or `_oak_context` (`agent::is_hidden_block`).
    hidden: bool,
    at: Option<i64>,
    call_id: Option<&'a Value>,
    content: Option<&'a Value>,
    is_error: Option<&'a Value>,
    display: Option<&'a Value>,
    calls: Option<&'a Value>,
}

impl<'a> UserBlock<'a> {
    fn of(b: &'a Value) -> Self {
        let mut f = UserBlock::default();
        if let Value::Object(o) = b {
            for (k, x) in o {
                match k.as_str() {
                    "type" => f.kind = x.as_str(),
                    "text" => f.text = x.as_str(),
                    "_oak_file" => f.file = true,
                    crate::images::COPY_KEY => f.copy_note = true,
                    "_oak_goal" | "_oak_context" => f.hidden = true,
                    "_oak_at" => f.at = x.as_i64(),
                    "call_id" => f.call_id = Some(x),
                    "content" => f.content = Some(x),
                    "is_error" => f.is_error = Some(x),
                    "_oak_display" => f.display = Some(x),
                    agent::repl::CALLS_KEY => f.calls = Some(x),
                    _ => {}
                }
            }
        }
        f
    }

    /// `agent::is_hidden_block`.
    fn hidden(&self) -> bool {
        self.hidden
            || self
                .text
                .is_some_and(|t| t.starts_with(agent::OLD_GOAL_TAG))
    }

    /// `user_authored`.
    fn authored(&self) -> bool {
        match self.kind {
            Some("image" | "document") => true,
            Some("text") => {
                let text = self.text.unwrap_or("");
                self.file
                    || self.copy_note
                    || !(self.hidden()
                        || text.starts_with(NOTE_TAG)
                        || text.starts_with(agent::ALERT_TAG)
                        || text.starts_with(BEAT_TAG)
                        || text.starts_with(agent::SCHEDULE_TAG)
                        || text.starts_with(agent::AGENT_TAG)
                        || text.starts_with(agent::ASK_TAG)
                        || text.starts_with(agent::ANSWERS_TAG))
            }
            _ => false,
        }
    }
}

/// Whether a user-turn block is something the user wrote or attached (not
/// a tool result, a notification or a note from OAK).
pub(crate) fn user_authored(b: &Value) -> bool {
    UserBlock::of(b).authored()
}

/// The messages the user sent in one user turn, as ranges of its blocks:
/// a run of blocks they wrote or attached, ending with their text (the
/// attachments of a message come before its text).
pub(crate) fn user_messages(content: &[Value]) -> Vec<std::ops::Range<usize>> {
    let blocks: Vec<_> = content.iter().map(UserBlock::of).collect();
    let mut out = vec![];
    user_messages_of_into(&blocks, &mut out);
    out
}

/// The user messages among `blocks`, into `out` (kept between messages).
fn user_messages_of_into(blocks: &[UserBlock], out: &mut Vec<std::ops::Range<usize>>) {
    let mut start = None;
    for (i, b) in blocks.iter().enumerate() {
        if !b.authored() {
            if let Some(s) = start.take() {
                out.push(s..i);
            }
            continue;
        }
        let s = *start.get_or_insert(i);
        if b.kind == Some("text") && !b.file && !b.copy_note {
            out.push(s..i + 1);
            start = None;
        }
    }
    if let Some(s) = start {
        out.push(s..blocks.len());
    }
}

/// The transcript as a flat list (tool results are shown with their calls,
/// so user turns that only carry results add nothing): the items, for each
/// the message it came from (or is shown before: a line OAK added; the
/// transcript's length for those after the last message, usize::MAX for
/// the reply streaming in), and every tool call's result by call id (found
/// in the same pass: this is built every frame).
pub(crate) fn items_at<'a>(
    conv: &'a Conversation,
    live: &'a Live,
) -> (Vec<Item<'a>>, Vec<usize>, Results<'a>) {
    let (mut out, mut msgs, results) = conv_items(conv);
    push_live(&mut out, &mut msgs, conv, live);
    mark_turn_ends(&mut out, 0, live.busy);
    (out, msgs, results)
}

/// `items_at` without the reply streaming in, and without the turns' ends
/// marked (`mark_turn_ends`).
pub(crate) fn conv_items<'a>(conv: &'a Conversation) -> (Vec<Item<'a>>, Vec<usize>, Results<'a>) {
    // Items: about one per message, plus marks and replies with a call.
    let cap = conv.messages.len() * 5 / 4 + 8;
    let mut out = Vec::with_capacity(cap);
    let mut msgs = Vec::with_capacity(cap);
    // A result for about every other message (rounding up a power of two
    // here saves a couple of rehashes of a long conversation's map).
    let mut results = Results::with_capacity_and_hasher(conv.messages.len() / 4 + 4, Default::default());
    let cleared = conv.rolling.cleared_calls(&conv.messages);
    // A summary from before summaries got their line: shown at its cut.
    let legacy = conv
        .rolling
        .active()
        .filter(|s| {
            !conv
                .marks
                .iter()
                .any(|m| m.kind == MarkKind::Summarized && m.done == s.cut as i64)
        })
        .map(|s| (s.cut, s.text.as_str(), s.made_at));
    // The marks by where they go (in the order they were added there), so
    // placing them takes one pass rather than a scan per message.
    let mut placed: Vec<&Mark> = conv.marks.iter().collect();
    if !placed.is_sorted_by_key(|m| m.at) {
        placed.sort_by_key(|m| m.at);
    }
    let mut next = 0;
    let mut marks = |out: &mut Vec<Item<'a>>, at: usize| {
        while let Some(m) = placed.get(next).filter(|m| m.at <= at) {
            next += 1;
            if m.at == at {
                out.push(match m.kind {
                    MarkKind::Summarized => Item::Summary {
                        text: &m.text,
                        cut: m.done.max(0) as usize,
                        time: m.time,
                    },
                    _ => Item::Mark(m),
                });
            }
        }
    };
    // The user turns' blocks, read once (kept between turns, so built
    // without a new allocation each).
    let mut blocks: Vec<UserBlock> = vec![];
    // The user messages just read, and where each one's revert goes (kept
    // between messages like `blocks`).
    let mut ranges: Vec<std::ops::Range<usize>> = vec![];
    let mut ends: Vec<(usize, RevertAt)> = vec![];
    // (From the first message held: those before it are read as the view
    // nears them, `chat_view::read_back`.)
    for (mi, m) in conv.messages.iter().enumerate().skip(conv.messages.base()) {
        if let Some((at, text, time)) = legacy
            && at == mi
        {
            out.push(Item::Summary {
                text,
                cut: at,
                time,
            });
        }
        marks(&mut out, mi);
        let (role, content) = match m {
            Value::Object(o) => (o.get("role"), o.get("content")),
            _ => (None, None),
        };
        let content = content
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if role.and_then(Value::as_str) != Some("user") {
            for (bi, b) in content.iter().enumerate() {
                if b["type"] == "tool_result" {
                    results.insert(b["call_id"].as_str().unwrap_or(""), tool_out(b, &cleared));
                    continue;
                }
                push_assistant(&mut out, b, (mi, bi), false, false);
            }
            msgs.resize(out.len(), mi);
            continue;
        }
        // One block (nearly every user message: a text, or a tool result):
        // read it without the lists below.
        if let [b] = content {
            let f = UserBlock::of(b);
            if f.kind == Some("tool_result") {
                add_result(&mut results, &f, &cleared);
            } else if let Some(item) = user_item(b, &f, (mi, 0), f.authored().then_some(RevertAt { msg: mi, block: 0, first: b })) {
                out.push(item);
            }
            msgs.resize(out.len(), mi);
            continue;
        }
        blocks.clear();
        blocks.extend(content.iter().map(UserBlock::of));
        // The last shown block of each message the user sent (not an
        // image's copy note), with where a revert to before that message
        // goes.
        // (A list, not a map: a turn holds a message or two, and most
        // hold none, only tool results.)
        ranges.clear();
        user_messages_of_into(&blocks, &mut ranges);
        ends.clear();
        ends.extend(ranges.iter().map(|r| {
            (
                (r.start..r.end).rev().find(|&i| !blocks[i].copy_note).unwrap_or(r.end - 1),
                RevertAt {
                    msg: mi,
                    block: r.start,
                    first: &content[r.start],
                },
            )
        }));
        for (bi, (b, f)) in content.iter().zip(&blocks).enumerate() {
            if f.kind == Some("tool_result") {
                add_result(&mut results, f, &cleared);
            }
            let revert = ends.iter().find(|e| e.0 == bi).map(|e| e.1);
            if let Some(item) = user_item(b, f, (mi, bi), revert) {
                out.push(item);
            }
        }
        msgs.resize(out.len(), mi);
    }
    marks(&mut out, conv.messages.len());
    msgs.resize(out.len(), conv.messages.len());
    (out, msgs, results)
}

/// The item (of `conv_items`' `items`, from messages `msgs`) where old tool
/// output stops being cleared (`rolling::State::cleared_until`), when the
/// output of a call shown before it is: the transcript starts a unit there
/// (`units_split`) and marks it with a line.
pub(crate) fn cleared_split(
    conv: &Conversation,
    items: &[Item],
    msgs: &[usize],
    results: &Results,
) -> Option<usize> {
    let until = conv.rolling.cleared_until(&conv.messages)?;
    let at = msgs.partition_point(|&m| m < until).min(items.len());
    let cleared = |x: &Item| matches!(x, Item::Tool(b, _) | Item::Display(b, _) if results.get(b["id"].as_str().unwrap_or("")).is_some_and(|r| r.cleared));
    (at > 0 && items[..at].iter().rev().any(cleared)).then_some(at)
}

/// The reply streaming in (`live`), added to the items and messages
/// `conv_items` gave.
pub(crate) fn push_live<'a>(
    out: &mut Vec<Item<'a>>,
    msgs: &mut Vec<usize>,
    conv: &Conversation,
    live: &'a Live,
) {
    let draft = rewrites::applies(conv);
    for (bi, b) in live.blocks.iter().enumerate() {
        push_assistant(out, b, (usize::MAX, bi), true, draft);
    }
    msgs.resize(out.len(), usize::MAX);
}

/// Whether an item shows what can change while the conversation doesn't: a
/// rewrite (Unslop), which comes in by itself, or a call with no result
/// yet, whose running command's output grows (`unit_sig`).
pub(crate) fn volatile(x: &Item, results: &Results) -> bool {
    match x {
        Item::Text(.., Some(_), _) | Item::Thinking(.., Some(_)) => true,
        Item::Tool(b, _) | Item::Display(b, _) => {
            !results.contains_key(b["id"].as_str().unwrap_or(""))
        }
        _ => false,
    }
}

/// A conversation's item with its rewrite as it stands now (`volatile`).
pub(crate) fn refresh<'a>(x: &mut Item<'a>, conv: &'a Conversation) {
    match x {
        Item::Text(_, (mi, bi), .., rewrite, _) => {
            if let Some(b) = conv.messages.get(*mi).and_then(|m| m["content"].get(*bi)) {
                *rewrite = b.get(rewrites::key()).map(rewrites::state_of);
            }
        }
        Item::Thinking(b, _, _, rewrite) => *rewrite = rewrites::thoughts(b, false),
        _ => {}
    }
}

/// Whether an item is the model's (its text, thinking or tool calls).
fn models(x: &Item) -> bool {
    matches!(
        x,
        Item::Text(..) | Item::Thinking(..) | Item::Tool(..) | Item::Display(..)
    )
}
/// Whether an item is something the user sent.
fn users(x: &Item) -> bool {
    matches!(x, Item::UserText(..) | Item::Image(..) | Item::File(..))
}

/// Marks the text that ends a turn: the model's last text before anything
/// that isn't the model's (not while it is still at it), and the user's
/// last message before anything they didn't send. Only those get a bar
/// (copy, time), the way a chat shows it once per reply.
/// Only the items from `from` on are marked: those before keep their marks.
pub(crate) fn mark_turn_ends(items: &mut [Item], from: usize, busy: bool) {
    for i in from..items.len() {
        // Only text and user messages end turns; skip the rest without a scan.
        let end = match &items[i] {
            Item::Text(..) => match items[i + 1..].iter().find(|x| !matches!(x, Item::Mark(_))) {
                None => !busy,
                Some(x) => !models(x),
            },
            Item::UserText(..) => !items[i + 1..].iter().find(|x| !matches!(x, Item::Mark(_))).is_some_and(users),
            _ => continue,
        };
        if let Item::Text(.., e) | Item::UserText(.., e) = &mut items[i] {
            *e = end;
        }
    }
}

/// What a turn's copy button copies, for its last text at `end`: all its
/// text (the model's, between its tool calls; or the user's messages).
fn turn_text(items: &[Item], end: usize) -> String {
    let model = models(&items[end]);
    let mut parts = vec![];
    for x in items[..=end].iter().rev() {
        match x {
            Item::Mark(_) => {}
            x if model && !models(x) => break,
            x if !model && !users(x) => break,
            Item::Text(s, .., Some(r), _) => parts.push(shown_text(s, r).trim()),
            Item::Text(s, ..) | Item::UserText(s, ..) => parts.push(s.trim()),
            _ => {}
        }
    }
    parts.reverse();
    parts.join("\n\n")
}

/// An angular check mark, drawn in a `size` square at `at` (its top left).
fn paint_check(p: &egui::Painter, at: egui::Pos2, size: f32, color: Color32) {
    let pt = |x: f32, y: f32| at + vec2(x * size, y * size);
    p.add(egui::Shape::line(
        vec![pt(0.06, 0.55), pt(0.38, 0.86), pt(0.96, 0.14)],
        Stroke::new(size * 0.17, color),
    ));
}

/// A mark's line and its icon (None: the check mark).
fn mark_words(m: &Mark) -> (String, Option<&'static str>) {
    match m.kind {
        MarkKind::GoalContinued => (
            "goal not finished yet: asked to continue".to_string(),
            Some(GOAL_ICON),
        ),
        MarkKind::GoalFinished => ("goal finished".to_string(), Some(GOAL_ICON)),
        MarkKind::Goal if m.text.is_empty() => ("goal cleared".to_string(), Some(GOAL_ICON)),
        MarkKind::Goal if m.sent.starts_with(crate::agent::ENDLESS_GOAL_TAG) => (
            format!("endless goal set to {}", crate::tools::one_line(&m.text)),
            Some(GOAL_ICON),
        ),
        MarkKind::Goal => (
            format!("goal set to {}", crate::tools::one_line(&m.text)),
            Some(GOAL_ICON),
        ),
        MarkKind::Effort => (format!("effort set to {}", m.text), Some(EFFORT_ICON)),
        MarkKind::Model => (
            format!("model set to {}", api::model_name(&m.text)),
            Some(MODEL_ICON),
        ),
        MarkKind::Rotated => (format!("account rotated to {}", m.text), Some(ROTATED_ICON)),
        MarkKind::FellBack => (format!("fell back to {}", m.text), Some(MODEL_ICON)),
        MarkKind::Switched => (format!("switched to {}", m.text), Some(MODEL_ICON)),
        MarkKind::Swarm => (
            format!("swarm started on {}", crate::tools::one_line(&m.text)),
            Some(AGENT_ICON),
        ),
        MarkKind::QuickHandoff => (m.text.clone(), Some(ROTATED_ICON)),
        MarkKind::Compacted => (m.text.clone(), None),
        MarkKind::FilesChanged => (
            format!("changed on disk, not by Oak: {}", m.text),
            Some(FILES_CHANGED_ICON),
        ),
        // Material Design's timer-sand paused / complete.
        MarkKind::FreebuffHour => (m.text.clone(), Some("\u{f051b}")),
        MarkKind::FreebuffGrace => (
            "Freebuff grace limit was reached.".to_string(),
            Some("\u{f0516}"),
        ),
        MarkKind::Heartbeat | MarkKind::Limit | MarkKind::Summarized | MarkKind::Failed => {
            (m.text.clone(), None)
        }
        MarkKind::Instructions => (m.text.clone(), Some(INSTRUCTIONS_ICON)),
        MarkKind::Identity => (m.text.clone(), Some(IDENTITY_ICON)),
        MarkKind::Tools => (m.text.clone(), Some(TOOLS_ICON)),
    }
}

/// A transcript line for the user only: what a command changed.
pub(crate) fn mark_row(ui: &mut Ui, t: &Theme, m: &Mark) {
    if m.kind == MarkKind::Limit {
        return limit_box(ui, t, m);
    }
    if m.kind == MarkKind::GoalFinished {
        return goal_finished_row(ui, t, m);
    }
    if m.kind == MarkKind::Failed {
        return crate::widgets::error_note(ui, t, &m.text);
    }
    let (text, icon) = mark_words(m);
    let hover = (matches!(
        m.kind,
        MarkKind::Goal | MarkKind::Swarm | MarkKind::Instructions | MarkKind::FilesChanged | MarkKind::FellBack
    ) && !m.text.is_empty())
    .then_some(m.text.as_str());
    let id = ui
        .scope_id()
        .with(("mark-open", m.at, m.time, m.kind as u8));
    notice_row(ui, t, id, &text, hover, &m.sent, |p, rect| {
        if let Some(icon) = icon {
            // Sized so the glyph's ink is about the checkmark's (11 px),
            // level with the text.
            glyph(p, rect, icon, t);
        } else {
            paint_check(
                p,
                egui::pos2(rect.left() + 2.0, rect.center().y - 6.0),
                12.0,
                t.accent,
            );
        }
    });
}

/// A Nerd Font glyph, centered in `rect`, in the transcript's icon size.
fn glyph(p: &egui::Painter, rect: Rect, g: &str, t: &Theme) {
    p.text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        Align2::CENTER_CENTER,
        g,
        markdown::icon_font(MARK_ICON_SIZE),
        t.accent,
    );
}

/// Where a text the conversation holds sits in memory: with its length, it
/// tells the transcript's lines apart (and keeps their state) frame to frame.
fn addr(s: &str) -> usize {
    s.as_ptr() as usize
}

/// A transcript line OAK added (`raw`): its tag stripped and its closing
/// tag trimmed, shown with `glyph`. `first`'s tag goes first; when it is
/// not there, `second`'s (a task notification, not an alert).
fn notice(
    ui: &mut Ui,
    t: &Theme,
    raw: &str,
    key: &str,
    g: &str,
    first: (&str, &str),
    second: Option<(&str, &str)>,
) {
    let (tag, end) = if raw.starts_with(first.0) {
        first
    } else {
        second.expect("a tagged line")
    };
    let body = raw
        .strip_prefix(tag)
        .unwrap_or(raw)
        .trim_end_matches(end)
        .trim();
    let id = Id::unique((key, addr(raw), raw.len()));
    notice_row(ui, t, id, body, None, raw, |p, r| glyph(p, r, g, t));
}

/// A transcript line that opens on click to a body below it: an icon in
/// the row's left, `label` (cut to `room(rect)`), and, when `active`, a
/// chevron, the pointing hand and the tooltip (`tip`, given the open
/// state) after it. `clickable` makes the row a click target; `active`
/// makes it expand (a click toggles it, and the open state starts at
/// `default_open`). `open_body` paints the body in the 22-of-left frame.
#[allow(clippy::too_many_arguments)]
fn collapse_row(
    ui: &mut Ui,
    t: &Theme,
    id: Id,
    label: &str,
    room: impl FnOnce(Rect) -> f32,
    clickable: bool,
    active: bool,
    default_open: bool,
    icon: impl FnOnce(&egui::Painter, Rect),
    tip: impl Fn(bool, bool) -> Option<String>,
    open_body: impl FnOnce(&mut Ui, &Theme),
) {
    let open = active && ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(default_open);
    ui.add_space(4.0);
    let (rect, mut resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), 20.0),
        if clickable {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let lit = clickable && resp.hovered();
    icon(ui.painter(), rect);
    let color = if lit { t.ink } else { t.ink2 };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let shown = clip_width(ui, label, &font, room(rect));
    let cut = shown != label || label.contains('\n');
    let g = ui.painter().text(
        egui::pos2(rect.left() + 22.0, mid_y(ui, rect)),
        Align2::LEFT_CENTER,
        shown,
        font,
        color,
    );
    if active {
        chevron(
            ui.painter(),
            egui::pos2(g.right() + 12.0, mid_y(ui, rect)),
            open,
            color,
        );
    }
    if lit && active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if let Some(tip) = tip(open, cut) {
        resp = resp.on_hover_text(tip);
    }
    if active && resp.clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
    if open {
        egui::Frame::new()
            .inner_margin(Margin {
                left: 22,
                right: 0,
                top: 2,
                bottom: 2,
            })
            .show(ui, |ui| open_body(ui, t));
    }
    ui.add_space(4.0);
}

/// A transcript line from OAK: an icon (`icon` paints it in the row's
/// rect) and `label`. When the model was told something with it
/// (`verbatim`), a click opens what it was sent, word for word.
fn notice_row(
    ui: &mut Ui,
    t: &Theme,
    id: Id,
    label: &str,
    hover: Option<&str>,
    verbatim: &str,
    icon: impl FnOnce(&egui::Painter, Rect),
) {
    let opens = !verbatim.trim().is_empty();
    collapse_row(
        ui,
        t,
        id,
        label,
        |r| r.width() - 22.0 - if opens { 24.0 } else { 0.0 },
        opens,
        opens,
        false,
        icon,
        |open, cut| {
            match (hover, opens) {
                (Some(h), true) => Some(format!("{h}\n\nClick for the model view")),
                (Some(h), false) => Some(h.to_string()),
                (None, true) if cut => Some(format!("{label}\n\nClick for the model view")),
                (None, true) => Some("Click for the model view".to_string()),
                (None, false) if cut => Some(label.to_string()),
                (None, false) => None,
            }
            .filter(|_| !open)
        },
        |ui, t| {
            caption(ui, "model view", t.ink3);
            ui.add_space(2.0);
            for (title, body) in store::split_sent(verbatim) {
                if !title.is_empty() {
                    ui.add_space(4.0);
                    caption(ui, title, t.ink2);
                    ui.add_space(2.0);
                }
                verbatim_block(ui, t, body);
            }
        },
    );
}

/// Text as the model got it: in the code font, unformatted, selectable.
pub(crate) fn verbatim_block(ui: &mut Ui, t: &Theme, text: &str) {
    let at = text
        .char_indices()
        .nth(20_000)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let (shown, more) = (&text[..at], at < text.len());
    crate::widgets::inset(ui, t, t.bg, 10, |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(shown.trim_end())
                    .font(markdown::code_font(12.0))
                    .color(t.ink2),
            )
            .wrap()
            .selectable(true),
        );
        if more {
            caption(ui, "… (truncated)", t.ink3);
        }
    });
}

/// Where the summary banner asks the transcript to go: the message the
/// summary stands in for everything before.
pub(crate) const JUMP_REQUEST: &str = "oak-transcript-jump";
/// The open summary banner: when its summary was made, and its cut (the
/// minimap marks the cut).
pub(crate) const SUMMARY_OPEN: &str = "oak-summary-open";

/// Smart context summarized the conversation here: a banner across the
/// transcript. Clicked, it opens to the summary (what the model sees in
/// place of the messages before `cut`), with a link to that point, which
/// the minimap marks meanwhile.
fn summary_banner(ui: &mut Ui, t: &Theme, text: &str, cut: usize, time: i64) {
    let open = ui
        .data(|d| d.get_temp::<(i64, usize)>(ui.scope_id().with(SUMMARY_OPEN)))
        .is_some_and(|o| o.0 == time);
    ui.add_space(8.0);
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    let lit = resp.hovered() || open;
    let color = if lit { t.accent } else { t.ink3 };
    let font = FontId::proportional(12.5);
    let label = "Context summarized";
    let p = ui.painter();
    let g = p.layout_no_wrap(label.into(), font, color);
    // The cube, the same mark the session box uses for a compacted session.
    let cube = p.layout_no_wrap(
        "\u{f1b2}".into(),
        markdown::icon_font(MARK_ICON_SIZE),
        color,
    );
    let total = cube.size().x + 4.0 + g.size().x;
    let (c, half) = (rect.center(), total / 2.0 + 22.0);
    let y = c.y.round() + 0.5;
    let line = Stroke::new(
        1.0,
        if lit {
            t.accent.gamma_multiply(0.7)
        } else {
            t.line
        },
    );
    p.hline(rect.left()..=c.x - half, y, line);
    p.hline(c.x + half..=rect.right(), y, line);
    let left = c.x - total / 2.0;
    let (cw, ch) = (cube.size().x, cube.size().y);
    p.galley(egui::pos2(left, c.y - ch / 2.0), cube, color);
    p.galley(
        egui::pos2(left + cw + 4.0, c.y - g.size().y / 2.0),
        g,
        color,
    );
    chevron(p, egui::pos2(c.x + half - 12.0, c.y), open, color);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let resp = if open {
        resp
    } else {
        resp.on_hover_text("Context summary")
    };
    if resp.clicked() {
        ui.data_mut(|d| {
            if open {
                d.remove_temp::<(i64, usize)>(ui.scope_id().with(SUMMARY_OPEN));
            } else {
                d.insert_temp(ui.scope_id().with(SUMMARY_OPEN), (time, cut));
            }
        });
    }
    if open {
        ui.add_space(2.0);
        egui::Frame::new().stroke(Stroke::new(1.0, t.accent.gamma_multiply(0.5))).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let link = ui
                .add(egui::Label::new(RichText::new("↑ Jump to summary boundary").small().color(t.accent)).sense(Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Earlier messages are replaced by this summary in model context; later messages remain verbatim.");
            if link.clicked() {
                ui.data_mut(|d| d.insert_temp(Id::unique(JUMP_REQUEST), cut));
            }
            ui.add_space(6.0);
            markdown::show(ui, t, text, ui.scope_id().with(("rolling-summary-text", time)));
        });
    }
    ui.add_space(8.0);
}

/// A message from another session: a line naming the sender (and whether
/// it is a subagent's final reply) that opens on click to the message.
/// Short ones start open.
fn agent_message_row(
    ui: &mut Ui,
    t: &Theme,
    from: &str,
    last: bool,
    body: &str,
    key: (usize, usize),
) {
    let id = key_id("agent-message", key);
    let short = body.lines().count() <= AGENT_MESSAGE_OPEN_LINES && body.len() <= 800;
    let head = if last {
        format!("final reply from {from}")
    } else if from.starts_with('@') {
        // (A swarm's board: `agent::swarm::board_message`.)
        format!("board post from {from}")
    } else {
        format!("message from {from}")
    };
    collapse_row(
        ui,
        t,
        id,
        &head,
        |r| r.right() - r.left() - 60.0,
        true,
        true,
        short,
        |p, rect| glyph(p, rect, AGENT_ICON, t),
        |open, _| {
            Some(
                if open {
                    "Hide the message"
                } else {
                    "Show the message"
                }
                .to_string(),
            )
        },
        |ui, t| {
            crate::widgets::inset(ui, t, Color32::TRANSPARENT, 10, |ui| {
                crate::select::message(
                    ui,
                    id.with("text"),
                    || markdown::plain_text(body),
                    |ui| markdown::show(ui, t, body, id.with("text")),
                );
            });
        },
    );
}

/// Agent messages up to this many lines start open in the transcript.
const AGENT_MESSAGE_OPEN_LINES: usize = 8;

/// The goal was finished: a line that opens on click to the model's
/// justification.
fn goal_finished_row(ui: &mut Ui, t: &Theme, m: &Mark) {
    let id = ui.scope_id().with(("goal-finished", m.at, m.time));
    let active = !m.text.is_empty();
    collapse_row(
        ui,
        t,
        id,
        "goal finished",
        |_| f32::INFINITY,
        true,
        active,
        false,
        |p, rect| {
            paint_check(
                p,
                egui::pos2(rect.left() + 2.0, rect.center().y - 6.0),
                12.0,
                t.accent,
            );
        },
        |open, _| {
            active.then(|| {
                (if open {
                    "Hide completion report"
                } else {
                    "Show completion report"
                })
                .to_string()
            })
        },
        |ui, t| {
            markdown::show(ui, t, &m.text, id.with("text"));
        },
    );
}

/// The Nerd Font icon of an account rotation line.
pub(crate) const ROTATED_ICON: &str = "\u{f0d53}";
/// The font size of a transcript line's icon.
const MARK_ICON_SIZE: f32 = 11.0;
/// Instructions (the system prompt, CLAUDE.md, AGENTS.md) loaded.
const INSTRUCTIONS_ICON: &str = "\u{f0477}";
/// The effort changed (nf-fa-dove).
const EFFORT_ICON: &str = "\u{ed99}";
/// The model changed (nf-md-swap_horizontal).
const MODEL_ICON: &str = "\u{f04e1}";
/// Files changed on disk, not by OAK (nf-md-file_edit).
pub(crate) const FILES_CHANGED_ICON: &str = "\u{f11e7}";
/// The Claude Code identity and billing header (nf-md-card_account_details_outline).
const IDENTITY_ICON: &str = "\u{f0dab}";
/// The tool definitions (nf-md-tools).
const TOOLS_ICON: &str = "\u{f1064}";
/// A heartbeat came due (nf-fa-heartbeat).
const HEARTBEAT_ICON: &str = "\u{f21e}";
/// A task notification: a background task finished (nf-md-rice).
const TASK_NOTE_ICON: &str = "\u{f07ea}";
/// The goal set, cleared or continued.
const GOAL_ICON: &str = "\u{f4de}";
/// A message from another session (nf-md-robot).
const AGENT_ICON: &str = "\u{f06a9}";
/// A swarm member that finished (nf-md-check).
const CHECK_ICON: &str = "\u{f012c}";

/// A usage limit stopped the conversation: when it resets, and whether OAK
/// carried on (it does so on its own; the model isn't told). With several
/// accounts signed in (and rotation on), it only stops once all of them are used up.
fn limit_box(ui: &mut Ui, t: &Theme, m: &Mark) {
    let waiting = m.text.is_empty();
    let all = api::rotation_on() && api::accounts().len() > 1;
    let detail = match (m.text.as_str(), all) {
        ("", false) => format!(
            "Resumes at reset: {} (in {}).",
            clock(m.time),
            until(m.time)
        ),
        ("", true) => format!(
            "Resumes at first account reset: {} (in {}).",
            clock(m.time),
            until(m.time)
        ),
        ("continued", false) => format!("Resumed after reset at {}.", clock(m.done)),
        ("continued", true) => format!("Resumed after account reset at {}.", clock(m.done)),
        (_, false) => format!(
            "Oak stopped waiting at {}. The limit resets at {}.",
            clock(m.done),
            clock(m.time)
        ),
        (_, true) => format!(
            "Oak stopped waiting at {}. The first account resets at {}.",
            clock(m.done),
            clock(m.time)
        ),
    };
    // Only the model's own quota (Fable's weekly allowance): say so, since
    // the plan's 5h and week bars still show room for the other models.
    let (title, detail) = match (m.scope.as_str(), all) {
        ("", true) => ("All accounts at usage limit".to_string(), detail),
        ("", false) => ("Usage limit reached".to_string(), detail),
        (s, all) => (
            if all {
                format!("All accounts at their {s} limit")
            } else {
                format!("{s} limit reached")
            },
            if waiting {
                format!("{detail} Other models have room.")
            } else {
                detail
            },
        ),
    };
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(t.panel)
        .corner_radius(crate::gravity::radius(t, 10.0))
        .stroke(Stroke::new(1.0, if waiting { t.accent } else { t.line }))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                paint_clock(ui.painter(), r, if waiting { t.accent } else { t.ink3 });
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(title).strong().color(if waiting {
                        t.ink
                    } else {
                        t.ink2
                    }));
                    caption(ui, &detail, t.ink3);
                });
            });
        });
    ui.add_space(6.0);
}

/// A clock face in `r`: a ring and two hands.
fn paint_clock(p: &egui::Painter, r: Rect, color: Color32) {
    let (c, rad) = (r.center(), r.width() * 0.45);
    let s = Stroke::new(1.5, color);
    p.circle_stroke(c, rad, s);
    p.line_segment([c, c + vec2(0.0, -rad * 0.62)], s);
    p.line_segment([c, c + vec2(rad * 0.48, rad * 0.2)], s);
}

/// A tool result block as the transcript shows it; `cleared`: the calls
/// the model sees cleared. Borrowed from the conversation (built every
/// frame) rather than copying each output.
fn tool_out<'a>(b: &'a Value, cleared: &rolling::Ids) -> ToolOut<'a> {
    tool_out_of(&UserBlock::of(b), cleared)
}

fn tool_out_of<'a>(b: &UserBlock<'a>, cleared: &rolling::Ids) -> ToolOut<'a> {
    let error = b.is_error.is_some_and(|e| e == true);
    let display = b
        .display
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let cleared = !cleared.is_empty()
        && b.call_id
            .and_then(Value::as_str)
            .is_some_and(|id| cleared.contains(id));
    let calls = b
        .calls
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    match b.content.unwrap_or(&Value::Null) {
        Value::Array(blocks) => ToolOut {
            text: match blocks
                .iter()
                .filter_map(|x| x["text"].as_str())
                .collect::<Vec<_>>()[..]
            {
                [] => "".into(),
                [one] => one.into(),
                ref many => many.join("\n").into(),
            },
            images: blocks.iter().filter(|x| x["type"] == "image").collect(),
            error,
            display,
            cleared,
            calls,
        },
        c => ToolOut {
            text: c.as_str().unwrap_or("").into(),
            images: vec![],
            error,
            display,
            cleared,
            calls,
        },
    }
}

/// The item a user-turn block `b` (`f`: `UserBlock::of(b)`) shows as, if
/// any; `key` is its message and block, `revert` where reverting to before
/// the message it belongs to goes.
fn user_item<'a>(b: &'a Value, f: &UserBlock<'a>, key: (usize, usize), revert: Option<RevertAt<'a>>) -> Option<Item<'a>> {
    Some(match f.kind {
        Some("image") => Item::Image(b, revert),
        Some("document") => Item::File(b, revert),
        Some("text") if f.copy_note => return None,
        Some("text") if f.file => Item::File(b, revert),
        Some("text") => {
            let text = f.text.unwrap_or("");
            if f.hidden() {
                return None; // shown as its mark
            }
            if text.starts_with(NOTE_TAG) || text.starts_with(agent::ALERT_TAG) {
                Item::Note(text, f.at)
            } else if text.starts_with(BEAT_TAG) || text.starts_with(agent::SCHEDULE_TAG) {
                Item::Beat(text, f.at)
            } else if text.starts_with(agent::ASK_TAG) || text.starts_with(agent::ANSWERS_TAG) {
                Item::AskReply(text, f.at)
            } else if let Some((from, last, body)) = agent::parse_agent_message(text) {
                Item::AgentMessage { from, last, body, key, at: f.at }
            } else {
                Item::UserText(text, revert, f.at, false)
            }
        }
        _ => return None,
    })
}

/// The result of a tool call block `f`, added to `results`.
fn add_result<'a>(results: &mut Results<'a>, f: &UserBlock<'a>, cleared: &rolling::Ids) {
    results.insert(f.call_id.and_then(Value::as_str).unwrap_or(""), tool_out_of(f, cleared));
}

/// The tool results among `blocks` (those of calls that ran while their
/// reply still streams in, none of them cleared), added to `results`.
pub(crate) fn add_results<'a>(results: &mut Results<'a>, blocks: &'a [Value]) {
    let none = rolling::Ids::default();
    for b in blocks.iter().filter(|b| b["type"] == "tool_result") {
        results.insert(b["call_id"].as_str().unwrap_or(""), tool_out(b, &none));
    }
}

// Tool and thinking rows: one height, and fixed columns for the chevron,
// the status dot and the name, so every row lines up with the others.
const CHEVRON_X: f32 = 14.0;
const DOT_X: f32 = 30.0;
const NAME_X: f32 = 42.0;
/// The widest the name column gets, in characters.
const NAME_COLUMN: usize = 11;

/// The middle of a row, on the pixel grid: texts of different heights
/// centered on it (a tool's name and its summary in the code font) then
/// keep their places as the row moves by fractions of a pixel (as rows
/// above open and close), rather than each rounding its own way.
pub(crate) fn mid_y(ui: &Ui, rect: Rect) -> f32 {
    use egui::emath::GuiRounding;
    rect.center().y.round_to_pixels(ui.pixels_per_point())
}

/// A row that opens and closes on click; returns whether it is open.
pub(crate) fn row(
    ui: &mut Ui,
    t: &Theme,
    id: Id,
    clickable: bool,
    in_block: bool,
) -> (Rect, bool, bool) {
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), sense);
    let hovered = clickable && resp.hovered();
    if hovered {
        ui.painter()
            .rect_filled(rect, crate::gravity::round(t, 7.0), if in_block { t.tool_hover } else { t.tool_bg });
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if clickable && resp.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    (rect, open, hovered)
}

/// What opens under a row, lined up with the names.
fn row_details(ui: &mut Ui, indent: f32, f: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - 10.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            f(ui);
        });
    });
    ui.add_space(6.0);
}

/// A tool block's name as the chat shows it: the name the call came with
/// from another agent (Freebuff's `read_files`), else OAK's own for it.
/// A call still streaming in is named from its input so far, so a kit's
/// tool called through LOAD reads as that tool from its first fields.
pub(crate) fn shown(b: &Value) -> String {
    if let Some(n) = b["_oak_shown"].as_str() {
        return n.to_string();
    }
    let partial = b["_oak_partial"]
        .as_str()
        .map(|raw| Value::Object(partial_input(raw)));
    let input = partial.as_ref().unwrap_or(&b["input"]);
    tools::shown_name(&tools::canonical_cow(b["name"].as_str().unwrap_or(""), input).0)
}

/// Each tool's color, for its dot, name and summary. One lightness and
/// one soft saturation for all (OKLCH L 0.78, chroma 0.05 to 0.09), so
/// no tool shouts; only the hue differs, by kind of tool: files in blue,
/// green and teal, commands and tasks in violets, the web in cyans, the
/// model's own memory in sage and rose. Oranges and yellows are left to
/// the accent, warnings and errors.
fn tool_color(name: &str) -> Color32 {
    hex(match name {
        // Cloud sessions' tools (Claude Code's names) take the colors of
        // OAK's that do the same.
        "READ" | "Read" => 0x8bbcef,
        "WRITE" | "Write" => 0x90c897,
        "EDIT" | "Edit" | "MultiEdit" | "NotebookEdit" => 0x7ac9bb,
        "EXECUTE" | "BASH" | "Bash" => 0xb8aded,
        "BashOutput" | "KillShell" | "KillBash" => 0xcea7db,
        "Grep" | "Glob" => 0xd8b38a,
        "WebSearch" => 0x77c4de,
        "WebFetch" => 0x76c7ce,
        "AskUserQuestion" => 0xe5a1b7,
        "TodoWrite" => 0xb8bc88,
        "Agent" | "Task" => 0xa9b2f1,
        "TASK_NEW" | "TASK_GET_NEW_OUTPUT" | "TASK_WAIT" | "TASK_LIST" => 0xcea7db,
        "TASK_DELETE" => 0xdba4c8,
        "SEARCH" => 0x77c4de,
        "FETCH" => 0x76c7ce,
        "SCREENSHOT" => 0xa3b6e8,
        n if n.starts_with("BROWSER") => 0x8fc3d9,
        "ASK" | "REQUEST_ASK" => 0xe5a1b7,
        "DISPLAY" => 0x99bdd3,
        "CD" => 0xd8c38a,
        n if n.starts_with("NOTE_") => 0xb8bc88,
        n if n.starts_with("HEARTBEAT_") || n.starts_with("SCHEDULE_") || n.starts_with("TIME_") || n == "TIMER_START" => 0xe6a3a7,
        n if n.starts_with("PROGRESS_") => 0x9dc8c0,
        n if n.starts_with("GOAL_") => 0xa3c38b,
        n if n.starts_with("AGENT_") => 0xa9b2f1,
        n => match like_oaks(n) {
            Some(oak) => return tool_color(oak),
            None => 0xb0b8c1,
        },
    })
}

/// The OAK tool another agent's tool does the work of, for its color: AWS
/// Quick's (its file tools, Python, web, knowledge and task tools), as
/// Freebuff's calls are shown as OAK's. A device's own tools carry its
/// name first (`DESKTOP-1_folder_list`).
fn like_oaks(name: &str) -> Option<&'static str> {
    let oak = match name {
        "file_read" | "read_file" | "file_read_pdf" | "file_read_docx" | "file_read_pptx"
        | "file_read_image" | "file_type" | "folder_list" | "list_dir" | "list_directory" => "READ",
        "file_write" | "write_file" | "folder_create" => "WRITE",
        "file_edit" | "file_move" | "file_copy" => "EDIT",
        "file_delete" => "TASK_DELETE",
        "fdfind" | "fd" | "ripgrep" | "rg" | "grep" | "file_matches" => "Grep",
        "run_javascript" | "bash" | "shell" | "run_shell" | "run_command" | "execute_command" => {
            "EXECUTE"
        }
        n if is_python(n) => "EXECUTE",
        "web_search" => "SEARCH",
        "url_fetch" | "download_file" | "download_file_from_connector" => "FETCH",
        "file_get_page_raster" => "SCREENSHOT",
        "open_in_session_tab" => "DISPLAY",
        "kg_search"
        | "file_rag_search"
        | "search_all"
        | "search_knowledge_bases"
        | "get_full_document"
        | "recall_memories"
        | "memory_get_detail"
        | "save_to_memory" => "NOTE_NEW",
        "start_task" | "steer_task" | "get_task_result" | "inspect_task" | "list_tasks"
        | "cancel_task" => "AGENT_NEW",
        "load_skill" | "load_tools" | "search_tools" => "CD",
        "get_current_time" | "calendar_lookup" | "convert_timezone" => "PROGRESS_SET",
        "message_react" | "ephemeral_react" | "send_notification" => "HEARTBEAT_START",
        "list_outposts" => "DISPLAY",
        n if n.starts_with("browser") => "BROWSER",
        n => {
            return n
                .split_once('_')
                .and_then(|(_, tool)| like_oaks(tool))
                .filter(|_| n.contains('-'));
        }
    };
    Some(oak)
}

/// A path as a device has it: Quick names a device's files under
/// `/outposts/<device>/` (and a Windows drive as the path's first part).
fn device_path(path: &str) -> String {
    match path
        .strip_prefix("/outposts/")
        .and_then(|rest| rest.split_once('/'))
    {
        Some((_, rest)) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        Some((_, rest)) => format!("/{rest}"),
        None => path.to_string(),
    }
}

/// The characters of a tool's output its row shows (the model gets it all).
pub(crate) const OUTPUT_SHOWN: usize = 6000;

/// A tool's output as its row shows it: up to `OUTPUT_SHOWN` characters,
/// ending with a whole line when there is one, and how many lines are left.
pub(crate) fn cut_output(text: &str) -> (String, usize) {
    let Some((i, _)) = text.char_indices().nth(OUTPUT_SHOWN) else {
        return (text.to_string(), 0);
    };
    let end = text[..i].rfind('\n').filter(|&n| n > 0).unwrap_or(i);
    let rest = &text[end..];
    (
        text[..end].to_string(),
        rest.strip_prefix('\n').unwrap_or(rest).lines().count(),
    )
}

/// Whether a call of `name` runs a shell command.
fn is_command(name: &str) -> bool {
    matches!(name, "EXECUTE" | "TASK_NEW" | "BASH" | "Bash")
}

/// Python run as a tool: Quick's agent's own coding tools.
fn is_python(name: &str) -> bool {
    matches!(
        name,
        "run_python"
            | "python"
            | "run_python_with_write"
            | "run_python_outpost_local"
            | "run_python_outpost_local_with_write"
            | "run_python_on_device"
            | "run_python_on_device_with_write"
    )
}

/// A Python snippet's first line that isn't blank or a comment (its first
/// line when every line is).
fn python_line(code: &str) -> String {
    let lines = || code.lines().map(str::trim).filter(|l| !l.is_empty());
    lines()
        .find(|l| !l.starts_with('#'))
        .or_else(|| lines().next())
        .unwrap_or("")
        .to_string()
}

fn tool_row(ui: &mut Ui, t: &Theme, b: &Value, results: &Results, name_w: f32) {
    let id = b["id"].as_str().unwrap_or("");
    // A call still streaming in: its input so far.
    let streaming = b["_oak_partial"].as_str();
    let partial = streaming.map(|raw| Value::Object(partial_input(raw)));
    let input = partial.as_ref().unwrap_or(&b["input"]);
    // A family's call (`TASK` with an action) is shown as its action's tool.
    let (name, input) = tools::canonical_cow(b["name"].as_str().unwrap_or(""), input);
    let (name, input) = (name.as_ref(), input.as_ref());
    let shown_name = shown(b);
    let result = results.get(id);
    let (rect, open, hovered) = row(ui, t, ui.scope_id().with(("tool-open", id)), true, true);
    let y = mid_y(ui, rect);
    let p = ui.painter();
    chevron(
        p,
        egui::pos2(rect.left() + CHEVRON_X, y),
        open,
        if hovered { t.ink } else { t.ink3 },
    );
    let dot = egui::pos2(rect.left() + DOT_X, y);
    // The tool's color: full on the dot, less on the name, less again on
    // the summary.
    let swatch = tool_color(name);
    match result {
        None => p.circle_stroke(dot, 3.5, Stroke::new(1.2, swatch)),
        Some(r) if r.error => p.circle_filled(dot, 3.5, t.error),
        Some(_) => p.circle_filled(dot, 3.5, swatch),
    };
    let (name_color, summary_color) = (mix(t.ink2, swatch, 0.75), mix(t.ink2, swatch, 0.40));
    let font = FontId::proportional(13.0);
    let shown = p.text(
        egui::pos2(rect.left() + NAME_X, y),
        Align2::LEFT_CENTER,
        &shown_name,
        font.clone(),
        name_color,
    );
    let x = rect.left() + NAME_X + name_w.max(shown.width()) + 18.0;
    // A command shown as it is (no summary) is code: the code font.
    let raw_command = (is_command(name)
        && input[if name == "Bash" {
            "description"
        } else {
            "summary"
        }]
        .as_str()
        .is_none_or(|s| s.trim().is_empty()))
        || (is_python(name)
            && input["explanation"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty()));
    let font = if raw_command {
        markdown::code_font(12.5)
    } else {
        font
    };
    // After the summary: an EDIT's lines added and removed and READ's lines
    // (the summary is cut short first when there is too little room).
    let lines = line_counts(ui, t, name, input, result);
    // At the right end: EXECUTE's timeout.
    let timeout = (name == "EXECUTE")
        .then(|| input["timeout"].as_u64())
        .flatten()
        .map(|s| {
            ui.painter()
                .layout_no_wrap(format!("timeout {s}s"), FontId::proportional(12.0), t.ink3)
        });
    let end = rect.right() - 10.0 - timeout.as_ref().map_or(0.0, |g| g.size().x + 12.0);
    let room = end - x - lines.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    // Quick catching up on a fresh thread (`quick::is_boot`): one closed row
    // saying so, its read in full when opened.
    let summary = if crate::quick::reads_handoff(b) {
        "the conversation so far (AWS Quick catching up)".to_string()
    } else {
        tool_summary(name, input)
    };
    let summary = clip_width(ui, &summary, &font, room.max(40.0));
    let drawn = ui.painter().text(
        egui::pos2(x, y),
        Align2::LEFT_CENTER,
        summary,
        font,
        summary_color,
    );
    if let Some(p) = crate::copy_menu::opening(ui.ctx())
        && drawn.contains(p)
        && let Some(path) = tool_path(name, input)
    {
        crate::copy_menu::note_path(ui.ctx(), markdown::resolve_for_copy(ui.ctx(), path));
    }
    if let Some(g) = lines
        && drawn.right() + 8.0 + g.size().x <= end
    {
        ui.painter().galley(
            egui::pos2(drawn.right() + 8.0, y - g.size().y / 2.0),
            g,
            t.ink3,
        );
    }
    if let Some(g) = timeout
        && drawn.right() + 12.0 <= rect.right() - 10.0 - g.size().x
    {
        ui.painter().galley(
            egui::pos2(rect.right() - 10.0 - g.size().x, y - g.size().y / 2.0),
            g,
            t.ink3,
        );
    }
    if !open {
        // A WRITE or EDIT coming in shows its progress under its row (a
        // running command's output shows only in its open row).
        if streaming.is_some() {
            write_progress(ui, t, name, input);
        }
        return;
    }
    row_details(ui, NAME_X, |ui| {
        if crate::workbench::on() && streaming.is_none() && model_view(ui, t, id, b, result) {
            return;
        }
        tool_input_view(ui, t, name, input);
        match result {
            Some(r) => tool_output_view(ui, t, name, input, r, ui.scope_id().with(id)),
            None if streaming.is_some() => {
                ui.label(RichText::new("writing…").color(t.ink3));
            }
            None if name == "EXECUTE" && crate::tasks::streaming_len(id).is_some() => {
                command_output(ui, t, id);
            }
            None => {
                ui.label(RichText::new("running…").color(t.ink3));
            }
        }
    });
}

/// The switch at the top right of an opened call: as Oak shows it, or as
/// the model wrote it and was answered, word for word. Draws the latter and
/// gives true while it is picked.
fn model_view(ui: &mut Ui, t: &Theme, id: &str, b: &Value, result: Option<&ToolOut>) -> bool {
    let key = Id::unique(("model-view", id));
    let on = crate::widgets::is_open(ui, key, false);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let mut x = r.right();
    for (label, model) in [("Model view", true), ("Readable", false)] {
        let font = FontId::proportional(12.5);
        let w = crate::widgets::text_width(ui, label, &font);
        let word = Rect::from_min_max(egui::pos2(x - w, r.top()), egui::pos2(x, r.bottom()));
        let resp = ui.interact(word.expand2(vec2(6.0, 0.0)), key.with(model), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().text(word.left_center(), Align2::LEFT_CENTER, label, font, if on == model || resp.hovered() { t.ink } else { t.ink4 });
        if on == model {
            ui.painter().hline(word.x_range(), word.bottom() - 2.0, Stroke::new(1.5, t.accent));
        }
        if resp.clicked() {
            crate::widgets::set_open(ui, key, model);
        }
        x -= w + 16.0;
    }
    if !on {
        return false;
    }
    caption(ui, "What the model sent", t.ink3);
    ui.add_space(2.0);
    let input = serde_json::to_string_pretty(&b["input"]).unwrap_or_default();
    ui.push_id("sent", |ui| verbatim_block(ui, t, &format!("{}\n{input}", b["name"].as_str().unwrap_or(""))));
    ui.add_space(6.0);
    caption(ui, "What it got back", t.ink3);
    ui.add_space(2.0);
    let Some(r) = result else {
        ui.label(RichText::new("Nothing yet").color(t.ink3));
        return true;
    };
    let text = if r.cleared { rolling::CLEARED } else { &r.text };
    ui.push_id("got", |ui| verbatim_block(ui, t, if text.trim().is_empty() && r.images.is_empty() { "(nothing)" } else { text }));
    if r.error {
        caption(ui, "Marked as an error", t.error);
    }
    if !r.images.is_empty() && !r.cleared {
        caption(ui, &format!("And {} image{}", r.images.len(), crate::plural(r.images.len())), t.ink3);
        for img in &r.images {
            images::show(ui, img, 240.0);
        }
    }
    true
}

/// The file path a tool row shows, for Copy path.
fn tool_path<'a>(name: &str, input: &'a Value) -> Option<&'a str> {
    match name {
        "READ" | "WRITE" | "EDIT" | "CD" => input["path"].as_str(),
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
            input["file_path"].as_str().or_else(|| input["notebook_path"].as_str())
        }
        _ => None,
    }
}

/// An EDIT's lines added and removed (in green and red) and READ's lines,
/// laid out for after a tool row's summary; None for other calls.
fn line_counts(
    ui: &Ui,
    t: &Theme,
    name: &str,
    input: &Value,
    result: Option<&ToolOut>,
) -> Option<Arc<egui::Galley>> {
    let mut parts: Vec<(String, Color32)> = vec![];
    if let Some((added, removed)) = edit_stats(name, input, result) {
        parts.push((format!("+{added}"), mix(t.ink2, hex(DIFF_GREEN), 0.85)));
        parts.push((format!("−{removed}"), mix(t.ink2, hex(DIFF_RED), 0.85)));
    }
    if let Some(l) = line_span(name, input, result) {
        parts.push((l, t.ink3));
    }
    if parts.is_empty() {
        return None;
    }
    let mut job = egui::text::LayoutJob::default();
    for (i, (s, color)) in parts.into_iter().enumerate() {
        job.append(
            &s,
            if i > 0 { 5.0 } else { 0.0 },
            egui::TextFormat {
                font_id: FontId::proportional(12.0),
                color,
                ..Default::default()
            },
        );
    }
    Some(ui.painter().layout_job(job))
}

/// An open tool row's input: a WRITE's new file, an EDIT's change, a
/// command (as shell code), SEARCH's queries, an agent's prompt or message,
/// ASK's questions.
fn tool_input_view(ui: &mut Ui, t: &Theme, name: &str, input: &Value) {
    let path = input["path"].as_str().or(input["file_path"].as_str()).unwrap_or("");
    let cut = |k: &str| -> String { input[k].as_str().unwrap_or("").head(6000) };
    match name {
        "WRITE" | "Write" => {
            // The new file as it is (no diff), colored as code when it is.
            let content: String = input["content"].as_str().unwrap_or("").head(4000);
            code_view(
                ui,
                t,
                highlight::for_file(path, &content),
                &[(None, content.trim_end())],
                None,
            );
        }
        "EDIT" | "Edit" => {
            let (old, new) = (cut("old_string"), cut("new_string"));
            diff_view(ui, t, path, &diff_lines(&old, &new), &new);
        }
        // Code Mode's script, as JavaScript.
        "REPL" => {
            let code = cut("code");
            ui.push_id("repl-code", |ui| {
                code_view(
                    ui,
                    t,
                    highlight::for_path("script.js"),
                    &[(None, code.trim_end())],
                    Some(input["code"].as_str().unwrap_or("")),
                )
            });
        }
        // Python a provider's agent runs: its code, as Python.
        _ if is_python(name) => {
            let code = cut("code");
            ui.push_id("python-code", |ui| {
                code_view(
                    ui,
                    t,
                    highlight::for_path("snippet.py"),
                    &[(None, code.trim_end())],
                    Some(input["code"].as_str().unwrap_or("")),
                )
            });
        }
        _ => {}
    }
    let command = is_command(name);
    let detail = match name {
        _ if command => format!("$ {}", input["command"].as_str().unwrap_or("")),
        "SEARCH" => input["queries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|q| q.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        "AGENT_NEW" => cut("prompt"),
        "AGENT_SEND" => cut("message"),
        "ASK" => input["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|q| {
                let opts: Vec<&str> = q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| o.as_str().or(o["label"].as_str()))
                    .collect();
                format!(
                    "{}\n  {}",
                    q["question"].as_str().unwrap_or(""),
                    opts.join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    if command && !detail.is_empty() {
        // The command is shell code.
        code_view(
            ui,
            t,
            Some(highlight::shell()),
            &[(None, &detail)],
            Some(input["command"].as_str().unwrap_or("")),
        );
    } else if !detail.is_empty() {
        code_block(ui, t, &detail, t.ink2);
    }
    // Then whatever else it was given, field by field.
    let rest = input_fields(input, said(name));
    if !rest.is_empty() {
        ui.push_id("input-fields", |ui| code_block(ui, t, &rest, t.ink2));
    }
}

/// The fields of `name`'s input its row and what opens under it already show
/// whole. The others are listed (`input_fields`): an open row leaves out
/// nothing the model gave.
fn said(name: &str) -> &'static [&'static str] {
    match name {
        "READ" => &["path", "offset", "limit"],
        "CD" | "LOAD" | "UNLOAD" => &["path", "name", "input"],
        "WRITE" | "Write" => &["path", "file_path", "content"],
        "EDIT" | "Edit" => &["path", "file_path", "old_string", "new_string"],
        "EXECUTE" => &["command", "summary", "timeout"],
        "TASK_NEW" | "BASH" | "Bash" => &["command", "summary", "description"],
        "SEARCH" => &["queries"],
        "AGENT_NEW" => &["name", "prompt"],
        "AGENT_SEND" => &["message"],
        "ASK" => &["questions"],
        "REPL" => &["code"],
        n if is_python(n) => &["code", "explanation"],
        _ => &[],
    }
}

/// A field's value as text: a string as it is, a list of plain values one
/// after another, anything nested as JSON.
fn field_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) if a.iter().all(|x| !x.is_array() && !x.is_object()) => a.iter().map(field_text).collect::<Vec<_>>().join(", "),
        v => v.to_string(),
    }
}

/// `input`'s fields but those in `skip`, a line each ("name: value", a text
/// of several lines under its name). Oak's own marks and empty fields are
/// left out.
fn input_fields(input: &Value, skip: &[&str]) -> String {
    let mut out = vec![];
    for (k, v) in input.as_object().into_iter().flatten() {
        if k.starts_with("_oak") || k == "action" || skip.contains(&k.as_str()) || v.is_null() || v.as_str() == Some("") {
            continue;
        }
        let text = field_text(v).trim_end().head(6000);
        out.push(if text.contains('\n') { format!("{k}:\n{text}") } else { format!("{k}: {text}") });
    }
    out.join("\n")
}

/// The row of a tool with no line of its own: what it was given, the value
/// alone when that is one field, else each with its name.
fn input_line(input: &Value) -> String {
    let fields: Vec<(&String, &Value)> = input
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| !k.starts_with("_oak") && *k != "action" && !v.is_null() && v.as_str() != Some(""))
        .collect();
    let one = |v: &Value| crate::tools::one_line(&field_text(v)).head(200);
    match fields.as_slice() {
        [(_, v)] => one(v),
        list => list.iter().map(|(k, v)| format!("{k}: {}", one(v))).collect::<Vec<_>>().join(", "),
    }
}

/// An open tool row's result `r`: SEARCH's hits, READ's lines, a command's
/// output colored when it is code, or the text; then how much was left out
/// and the images.
fn tool_output_view(ui: &mut Ui, t: &Theme, name: &str, input: &Value, r: &ToolOut, id: Id) {
    // Cleared from the model's context: what it sees in its place, then
    // the output itself.
    if r.cleared {
        caption(ui, "model view", t.ink3);
        verbatim_block(ui, t, rolling::CLEARED);
        caption(ui, "actual output", t.ink3);
    }
    if !r.calls.is_empty() {
        // A REPL script's calls, one line each.
        caption(
            ui,
            &format!("{} call{}", r.calls.len(), crate::plural(r.calls.len())),
            t.ink3,
        );
        let lines: Vec<String> = r
            .calls
            .iter()
            .take(200)
            .map(|c| {
                let name = c["name"].as_str().unwrap_or("");
                let what = if name == "$" {
                    c["input"]["command"].as_str().unwrap_or("").to_string()
                } else {
                    tool_summary(name, &c["input"])
                };
                let failed = if c["error"] == true { "  (failed)" } else { "" };
                format!(
                    "{} {}{failed}",
                    crate::tools::shown_name(name),
                    crate::tools::one_line(&what).head(160)
                )
            })
            .collect();
        let more = r.calls.len().saturating_sub(200);
        let text = if more > 0 {
            format!("{}\n… and {more} more", lines.join("\n"))
        } else {
            lines.join("\n")
        };
        ui.push_id("repl-calls", |ui| code_block(ui, t, &text, t.ink2));
        caption(ui, "output", t.ink3);
    }
    let (out, more) = cut_output(&r.text);
    let hits = (!r.error && name == "SEARCH")
        .then(|| crate::tools::search_results(&r.text))
        .flatten();
    if let Some(hits) = hits {
        search_view(ui, t, &hits);
    } else if !r.error
        && name == "READ"
        && read_view(ui, t, input["path"].as_str().unwrap_or(""), &out)
    {
        // Shown with its line numbers, colored as code when it is.
    } else if !r.error && name == "AGENT_LIST" && out.starts_with('|') {
        // Older AGENT_LIST results are tab-separated and stay verbatim.
        markdown::show(ui, t, &out, id.with("agent-list"));
    } else if !r.error
        && is_command(name)
        && let Some(syntax) = output_syntax(input["command"].as_str().unwrap_or(""), &out)
    {
        code_view(ui, t, Some(syntax), &[(None, out.trim_end())], None);
    } else {
        code_block(ui, t, &out, if r.error { t.error } else { t.ink });
    }
    if more > 0 {
        caption(
            ui,
            &format!("{more} more line{}", crate::plural(more)),
            t.ink3,
        );
    }
    for img in &r.images {
        images::show(ui, img, 240.0);
    }
}

/// An EDIT's lines added and removed, for its row: those its change shows
/// (`diff_lines`), times the replacements its result counts. None for a
/// failed edit.
pub(crate) fn edit_stats(
    name: &str,
    input: &Value,
    result: Option<&ToolOut>,
) -> Option<(usize, usize)> {
    if !matches!(name, "EDIT" | "Edit") || result.is_some_and(|r| r.error) {
        return None;
    }
    let lines = diff_lines(input["old_string"].as_str()?, input["new_string"].as_str().unwrap_or(""));
    let count = |added: bool| lines.iter().filter(|(k, _)| *k == Some(added)).count();
    // "(3 replacements; …)" with replace_all.
    let times = result
        .and_then(|r| r.text.split_once(" replacements;"))
        .and_then(|(before, _)| before.rsplit('(').next()?.parse::<usize>().ok())
        .unwrap_or(1);
    Some((count(true) * times, count(false) * times))
}

/// The lines a READ covers, for its row: from its result (the numbered
/// lines it returned), or before that the offset and limit asked for.
pub(crate) fn line_span(name: &str, input: &Value, result: Option<&ToolOut>) -> Option<String> {
    let ok = result.filter(|r| !r.error);
    match name {
        "READ" => {
            let number = |l: &str| {
                l.split_once('\t')
                    .and_then(|(n, _)| n.trim().parse::<u64>().ok())
            };
            if let Some(r) = ok {
                let first = r.text.lines().find_map(number)?;
                // The whole file read: nothing to add to its path.
                if first == 1 && !r.text.contains(" more lines; use offset ") {
                    return None;
                }
                let last = r.text.lines().rev().find_map(number)?;
                return Some(if first == last {
                    format!("line {first}")
                } else {
                    format!("lines {first}–{last}")
                });
            }
            let offset = input["offset"].as_u64();
            match (offset, input["limit"].as_u64()) {
                (_, Some(0)) => None,
                (o, Some(n)) => {
                    let a = o.unwrap_or(1).max(1);
                    Some(format!("lines {a}–{}", a + n - 1))
                }
                (Some(o), None) => Some(format!("from line {o}")),
                (None, None) => None,
            }
        }
        // How many results a SEARCH found.
        "SEARCH" => {
            let text = &ok?.text;
            if let Some(n) = crate::tools::image_count(text) {
                return Some(format!("{n} image{}", crate::plural(n)));
            }
            let n = crate::tools::search_results(text)?.len();
            Some(format!("{n} result{}", crate::plural(n)))
        }
        _ => None,
    }
}

/// Lines of a WRITE shown while it comes in, and of an EDIT's change.
const PROGRESS_LINES: usize = 8;
const PROGRESS_DIFF: usize = 14;
/// The most lines of a running command's output its open row shows.
const OPEN_COMMAND_LINES: usize = 200;

/// The lines of a change being written that are shown: `PROGRESS_DIFF` of
/// them, following where it is being written (its last new or kept line
/// before the old ones it hasn't come to yet).
fn diff_window<'l, 'a>(lines: &'l [(Option<bool>, &'a str)], writing: bool) -> &'l [(Option<bool>, &'a str)] {
    let at = if writing {
        lines.iter().rposition(|(k, _)| *k == Some(true)).or_else(|| lines.iter().position(|(k, _)| *k == Some(false))).unwrap_or(0)
    } else {
        lines.len()
    };
    let end = (at + PROGRESS_DIFF / 3).max(PROGRESS_DIFF).min(lines.len());
    &lines[end.saturating_sub(PROGRESS_DIFF)..end]
}

/// Under an EDIT that is still streaming in: its change so far, the lines
/// it removes in red and those it adds in green.
fn edit_progress(ui: &mut Ui, t: &Theme, input: &Value) {
    let Some(old) = input["old_string"].as_str() else { return };
    let new = input["new_string"].as_str();
    let lines = diff_lines(old, new.unwrap_or(""));
    if lines.is_empty() {
        return;
    }
    row_details(ui, NAME_X, |ui| {
        let path = input["path"].as_str().or(input["file_path"].as_str()).unwrap_or("");
        caption(ui, if new.is_some() { "Editing…" } else { "Selecting the lines to change…" }, t.ink3);
        diff_view(ui, t, path, diff_window(&lines, new.is_some()), new.unwrap_or(old));
    });
}

/// Under a WRITE or EDIT that is still streaming in: how much of a WRITE has
/// come (lines and size) with its last few lines, or an EDIT's change.
fn write_progress(ui: &mut Ui, t: &Theme, name: &str, input: &Value) {
    let (verb, text) = match name {
        "WRITE" => ("Writing", input["content"].as_str()),
        "EDIT" | "Edit" => return edit_progress(ui, t, input),
        _ => return,
    };
    let text = text.unwrap_or("");
    let lines = text.lines().count();
    row_details(ui, NAME_X, |ui| {
        caption(
            ui,
            &format!(
                "{verb}… {lines} line{}, {}",
                crate::plural(lines),
                size_text(text.len() as u64)
            ),
            t.ink3,
        );
        if !text.is_empty() {
            let all: Vec<&str> = text.lines().collect();
            let tail = all[all.len().saturating_sub(PROGRESS_LINES)..].join("\n");
            code_view(
                ui,
                t,
                highlight::for_path(input["path"].as_str().unwrap_or("")),
                &[(None, &tail)],
                None,
            );
        }
    });
}

/// A running EXECUTE's output so far, in its open row: how long it has run
/// and how many lines it printed, then its last lines.
fn command_output(ui: &mut Ui, t: &Theme, id: &str) {
    let Some((lines, total, ran)) = crate::tasks::streaming(id, OPEN_COMMAND_LINES) else {
        return;
    };
    let count = if total == 0 {
        "no output yet".to_string()
    } else {
        format!("{total} line{}", crate::plural(total))
    };
    caption(
        ui,
        &format!("Running… {}, {count}", crate::tasks::fmt_duration(ran)),
        t.ink3,
    );
    if !lines.is_empty() {
        let text = lines.join("\n");
        // The end of it, at most OUTPUT_SHOWN characters from a line start.
        let n = text.chars().count();
        let text = match text
            .char_indices()
            .nth(n.saturating_sub(OUTPUT_SHOWN))
            .map(|(i, _)| i)
            .filter(|&i| i > 0)
        {
            Some(i) => text[i..]
                .split_once('\n')
                .map_or(&text[i..], |(_, rest)| rest),
            None => text.as_str(),
        };
        code_block(ui, t, text.trim_end(), t.ink2);
    }
    // The time ticks on even while no output comes.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
}

/// The fields of a tool input still streaming in, from its JSON so far:
/// string values as far as they came (the last one cut off), numbers and
/// booleans once they ended, and objects (a call's `input` through LOAD)
/// the same way. Arrays (and nulls) are skipped.
pub(crate) fn partial_input(raw: &str) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    let mut it = raw.chars().peekable();
    skip_ws(&mut it);
    if it.next() == Some('{') {
        partial_object(&mut it, &mut out);
    }
    out
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

fn skip_ws(it: &mut Chars) {
    while it.peek().is_some_and(|c| c.is_whitespace()) {
        it.next();
    }
}

/// A JSON string after its opening quote; true when it ended.
fn partial_string(it: &mut Chars) -> (String, bool) {
    let mut s = String::new();
    while let Some(c) = it.next() {
        match c {
            '"' => return (s, true),
            '\\' => match it.next() {
                Some('n') => s.push('\n'),
                Some('t') => s.push('\t'),
                Some('r') => s.push('\r'),
                Some('b') => s.push('\u{8}'),
                Some('f') => s.push('\u{c}'),
                Some('u') => {
                    let hex: String = it.by_ref().take(4).collect();
                    let Ok(mut code) = u32::from_str_radix(&hex, 16) else {
                        return (s, false);
                    };
                    if hex.len() < 4 {
                        return (s, false);
                    }
                    if (0xD800..0xDC00).contains(&code) {
                        // A surrogate pair: the low half follows as \uXXXX.
                        let next: String = it.by_ref().take(6).collect();
                        match next
                            .strip_prefix("\\u")
                            .and_then(|h| u32::from_str_radix(h, 16).ok())
                            .filter(|_| next.len() == 6)
                        {
                            Some(low) => {
                                code = 0x10000
                                    + ((code - 0xD800) << 10)
                                    + (low.wrapping_sub(0xDC00) & 0x3FF)
                            }
                            None => return (s, false),
                        }
                    }
                    s.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                }
                Some(c) => s.push(c),
                None => return (s, false),
            },
            c => s.push(c),
        }
    }
    (s, false)
}

/// An object's fields after its opening brace, into `out`; true when it
/// ended.
fn partial_object(it: &mut Chars, out: &mut serde_json::Map<String, Value>) -> bool {
    loop {
        skip_ws(it);
        match it.next() {
            Some(',') => continue,
            Some('"') => {}
            Some('}') => return true,
            _ => return false,
        }
        let (key, done) = partial_string(it);
        if !done {
            return false;
        }
        skip_ws(it);
        if it.next() != Some(':') {
            return false;
        }
        skip_ws(it);
        match it.peek() {
            Some('"') => {
                it.next();
                let (value, done) = partial_string(it);
                out.insert(key, Value::String(value));
                if !done {
                    return false;
                }
                continue;
            }
            Some('{') => {
                it.next();
                let mut inner = serde_json::Map::new();
                let done = partial_object(it, &mut inner);
                out.insert(key, Value::Object(inner));
                if !done {
                    return false;
                }
                continue;
            }
            Some(c) if c.is_ascii_digit() || matches!(c, '-' | 't' | 'f' | 'n') => {
                // A number, true, false or null: kept once it has ended.
                let mut scalar = String::new();
                while let Some(&c) = it
                    .peek()
                    .filter(|c| !matches!(**c, ',' | '}') && !c.is_whitespace())
                {
                    scalar.push(c);
                    it.next();
                }
                if it.peek().is_none() {
                    return false;
                }
                if let Ok(v) = serde_json::from_str::<Value>(&scalar)
                    .map_err(drop)
                    .and_then(|v| if v.is_null() { Err(()) } else { Ok(v) })
                {
                    out.insert(key, v);
                }
                continue;
            }
            _ => {}
        }
        // An array: skipped to the next field.
        let (mut depth, mut quoted, mut escaped) = (0i32, false, false);
        loop {
            let Some(c) = it.peek().copied() else {
                return false;
            };
            if quoted {
                it.next();
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' => quoted = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => quoted = true,
                '[' | '{' => depth += 1,
                ']' | '}' if depth > 0 => depth -= 1,
                ',' | '}' if depth == 0 => break,
                _ => {}
            }
            it.next();
        }
    }
}

/// A thinking block's line: how much of it there was.
fn thinking_words(b: &Value, streaming: bool) -> String {
    if streaming {
        "Thinking…".to_string()
    } else if let Some(n) = b["_oak_tokens"].as_u64().filter(|&n| n > 0) {
        format!(
            "Thought for {} token{}",
            crate::agent::with_commas(n),
            crate::plural(n)
        )
    } else if let Some(ms) = b["_oak_ms"].as_u64() {
        format!("Thought for {}s", ms.div_ceil(1000).max(1))
    } else {
        "Thought".to_string()
    }
}

/// "Thinking…" while it streams, then "Thought for N tokens" (or, where the
/// API gave no count, "Thought for Ns"); clicking shows the (summarized)
/// thinking when there is any, or with Rewrite thinking its rewrite
/// (sections streaming in, "Rewriting…" while more is to come).
pub(crate) fn thinking_row(
    ui: &mut Ui,
    t: &Theme,
    b: &Value,
    key: (usize, usize),
    streaming: bool,
    rewrite: Option<&rewrites::Thoughts>,
    in_block: bool,
) {
    let label = thinking_words(b, streaming);
    let text = b["text"].as_str().unwrap_or("").trim();
    let x = if in_block { NAME_X } else { 2.0 };
    let (rect, open, hovered) = row(
        ui,
        t,
        key_id("thinking-open", key),
        !text.is_empty(),
        in_block,
    );
    let color = if hovered { t.ink2 } else { t.ink3 };
    let shown = ui.painter().text(
        egui::pos2(rect.left() + x, mid_y(ui, rect)),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        color,
    );
    // (Closed, the row shows its label: the room under it looks empty.)
    shown_end(shown.bottom(), rect.bottom());
    if open && !text.is_empty() {
        row_details(ui, x, |ui| match rewrite {
            None => {
                ui.label(RichText::new(text).color(t.ink3));
            }
            Some(r) => {
                if !r.text.is_empty() {
                    ui.label(RichText::new(&r.text).color(t.ink3));
                }
                if r.pending {
                    caption(ui, "Rewriting…", t.ink3);
                }
                for e in &r.errors {
                    caption(ui, &format!("Rewrite failed: {e}"), t.error);
                }
            }
        });
    }
}

/// Tool calls from outside a conversation (a plugin's chat,
/// `oak_sdk::ui::work_block`), drawn as a conversation's are: one block,
/// the thinking before them first.
/// `results` are the calls' outputs by id, as text (true: failed).
pub(crate) fn tool_block(
    ui: &mut Ui,
    t: &Theme,
    thinking: Option<(&Value, (usize, usize), bool)>,
    calls: &[Value],
    results: &HashMap<String, (String, bool)>,
) {
    let results: Results = results
        .iter()
        .map(|(id, (text, error))| {
            (
                id.as_str(),
                ToolOut {
                    text: text.as_str().into(),
                    images: vec![],
                    error: *error,
                    display: &[],
                    calls: &[],
                    cleared: false,
                },
            )
        })
        .collect();
    let mut items: Vec<Item> = vec![];
    if let Some((b, key, streaming)) = thinking {
        items.push(Item::Thinking(b, key, streaming, None));
    }
    items.extend(
        calls
            .iter()
            .enumerate()
            .map(|(i, b)| Item::Tool(b, (usize::MAX, i))),
    );
    work_block(ui, t, &items, &results, None);
}

/// A run of tool calls (and the thinking between them) on one shared
/// background, so consecutive calls read as one block. With the
/// conversation's messages (`revert`), each row has the revert menu.
fn work_block(ui: &mut Ui, t: &Theme, run: &[Item], results: &Results, revert: Option<&[Value]>) {
    let font = FontId::proportional(13.0);
    let width = |n: &str| {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(n.to_string(), font.clone(), Color32::WHITE)
                .size()
                .x
        })
    };
    let longest = run
        .iter()
        .filter_map(|x| {
            if let Item::Tool(b, _) = x {
                Some(shown(b))
            } else {
                None
            }
        })
        .map(|n| width(&n))
        .fold(0.0, f32::max)
        // The summaries line up after the names, but one long name (such as
        // TASK_GET_NEW_OUTPUT) shouldn't push them all far to the right.
        .min(width(&"M".repeat(NAME_COLUMN)) * 0.8);
    ui.add_space(2.0);
    let block = egui::Frame::new()
        .fill(t.tool_bg)
        .corner_radius(crate::gravity::radius(t, 10.0))
        .inner_margin(Margin::symmetric(0, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for x in run {
                let (rect, key) = match x {
                    Item::Tool(b, key) => (
                        ui.scope(|ui| tool_row(ui, t, b, results, longest))
                            .response
                            .rect,
                        *key,
                    ),
                    Item::Thinking(b, key, streaming, rewrite) => (
                        ui.scope(|ui| {
                            thinking_row(ui, t, b, *key, *streaming, rewrite.as_ref(), true)
                        })
                        .response
                        .rect,
                        *key,
                    ),
                    _ => continue,
                };
                item_menu(
                    ui,
                    rect,
                    key_id("item-menu", key),
                    None,
                    revert.map(|m| (m, key)),
                    None,
                );
                time_tip(ui, header(rect), key_id("item-time", key), item_at(x));
            }
        });
    ui.add_space(2.0);
    shown_end(block.response.rect.bottom(), ui.min_rect().bottom());
}

/// The whole transcript, laid out at once (tests; the app shows it as a
/// list, `vlist`).
#[cfg(test)]
pub(crate) fn transcript_view(ui: &mut Ui, t: &Theme, conv: &Conversation, live: &Live) {
    let (items, _, results) = items_at(conv, live);
    ui.add_space(20.0);
    for u in units(&items) {
        transcript_unit(ui, t, &items, u, &results, Some(&conv.messages));
    }
    transcript_status(ui, t, conv, live, false, &[], STATUS_ROOM);
}

/// The transcript in units: a run of tool calls and thinking (shown as one
/// block), or any other single item.
pub(crate) fn units(items: &[Item]) -> Vec<std::ops::Range<usize>> {
    units_split(items, None)
}

/// `units`, with one starting at item `split` (where old tool output stops
/// being cleared, `cleared_split`) even in the middle of a run.
pub(crate) fn units_split(items: &[Item], split: Option<usize>) -> Vec<std::ops::Range<usize>> {
    units_of(items, split, true)
}

/// `units_split`; with `groups`, Quick catching up and completed Workbench
/// steps are each one unit (`catch_up_end`, `steps_end`).
fn units_of(items: &[Item], split: Option<usize>, groups: bool) -> Vec<std::ops::Range<usize>> {
    let work = |x: &Item| matches!(x, Item::Thinking(..) | Item::Tool(..));
    // Whether each item is a handoff read, found once (`catch_up_memo`).
    let mut memo = if groups { vec![0u8; items.len()] } else { vec![] };
    let group = |i: usize, memo: &mut Vec<u8>| {
        if !groups {
            return None;
        }
        catch_up_memo(items, i, memo).or_else(|| steps_end(items, i)).filter(|&e| split.is_none_or(|s| s <= i || s >= e))
    };
    let mut out = Vec::with_capacity(items.len());
    let mut i = 0;
    while i < items.len() {
        if let Some(end) = group(i, &mut memo) {
            out.push(i..end);
            i = end;
            continue;
        }
        let end = if work(&items[i]) {
            (i + 1..items.len())
                .find(|&j| !work(&items[j]) || Some(j) == split || group(j, &mut memo).is_some())
                .unwrap_or(items.len())
        } else {
            i + 1
        };
        out.push(i..end);
        i = end;
    }
    out
}

/// The message and block of a model's item (text, thinking, a call).
fn model_key(x: &Item) -> Option<(usize, usize)> {
    match x {
        Item::Text(_, key, ..) | Item::Thinking(_, key, ..) | Item::Tool(_, key) => Some(*key),
        _ => None,
    }
}

/// Where Quick catching up on a fresh thread ends, when it starts at item
/// `i`: what it wrote first (text, thinking, in the same message) and its
/// reads of the files the conversation was sent in (`quick::reads_handoff`),
/// through the last of them. The transcript shows it as one closed line
/// (`catch_up_view`). None when none starts there.
pub(crate) fn catch_up_end(items: &[Item], i: usize) -> Option<usize> {
    catch_up_from(items, i, |j| boot(&items[j]))
}

/// `catch_up_end`, asking `is_boot` whether item `j` is a handoff read.
fn catch_up_from(items: &[Item], i: usize, mut is_boot: impl FnMut(usize) -> bool) -> Option<usize> {
    let lead = |x: &Item| matches!(x, Item::Text(..) | Item::Thinking(..));
    let first = match items.get(i)? {
        x if lead(x) => (i + 1..items.len()).find(|&j| !lead(&items[j]))?,
        _ => {
            if !is_boot(i) {
                return None;
            }
            i
        }
    };
    if first != i && !is_boot(first) {
        return None;
    }
    let msg = model_key(&items[first]).map(|k| k.0);
    if items[i..first].iter().any(|x| model_key(x).map(|k| k.0) != msg) {
        return None;
    }
    let mut end = first + 1;
    for (j, x) in items.iter().enumerate().skip(first + 1) {
        if is_boot(j) {
            end = j + 1;
        } else if !lead(x) {
            break;
        }
    }
    Some(end)
}

/// `catch_up_end`, with each item's answer kept in `memo` (0 unknown, 1
/// no, 2 yes).
fn catch_up_memo(items: &[Item], i: usize, memo: &mut [u8]) -> Option<usize> {
    catch_up_from(items, i, |j| {
        if memo[j] == 0 {
            memo[j] = if boot(&items[j]) { 2 } else { 1 };
        }
        memo[j] == 2
    })
}

/// Whether an item is a tool call that reads back a message too long to
/// send (`quick::reads_handoff`). Only a file read can be one, so the
/// other calls skip that check (which builds its tool names each time).
fn boot(x: &Item) -> bool {
    let Item::Tool(b, _) = x else { return false };
    if b.get("type").and_then(Value::as_str) != Some("tool_call") {
        return false;
    }
    if matches!(b.get(crate::quick::CATCH_UP_KEY), Some(Value::Bool(true))) {
        return true;
    }
    let name = b.get("name").and_then(Value::as_str).unwrap_or("");
    if name != "READ" && !name.ends_with("file_read") {
        return false;
    }
    crate::quick::reads_handoff(b)
}

/// Quick catching up on a fresh thread (`catch_up_end`, unit `u`): one line,
/// closed, saying it is rereading the conversation, or has once its reads are
/// back and it went on; opened, what it did meanwhile.
fn catch_up_view(
    ui: &mut Ui,
    t: &Theme,
    items: &[Item],
    u: std::ops::Range<usize>,
    results: &Results,
    revert: Option<&[Value]>,
) {
    let run = &items[u.clone()];
    let reads: Vec<&str> = run
        .iter()
        .filter_map(|x| match x {
            Item::Tool(b, _) if crate::quick::reads_handoff(b) => b["id"].as_str(),
            _ => None,
        })
        .collect();
    let back = reads.iter().all(|id| results.contains_key(id));
    let streaming = run.iter().any(|x| model_key(x).is_some_and(|k| k.0 == usize::MAX));
    let done = back && (u.end < items.len() || !streaming);
    // Why it reads it back (`quick::REREAD_KEY`), once a read says.
    let why = run.iter().find_map(|x| match x {
        Item::Tool(b, _) => b[crate::quick::REREAD_KEY].as_str(),
        _ => None,
    });
    let label = match (done, why) {
        (true, Some(w)) => format!("Reread context files ({w})"),
        (true, None) => "Reread context files".to_string(),
        (false, Some(w)) => format!("Rereading context files ({w})\u{2026}"),
        (false, None) => "Rereading context files\u{2026}".to_string(),
    };
    // (By its first read, which keeps its id once the reply is saved.)
    let id = Id::unique(("catch-up-open", reads.first().copied().unwrap_or(""), SALT.with(|c| c.get())));
    collapse_row(
        ui,
        t,
        id,
        &label,
        |r| r.width() - 46.0,
        true,
        true,
        false,
        |p, rect| glyph(p, rect, FILE_ICON, t),
        |open, _| (!open).then(|| "AWS Quick reading the conversation back on a fresh thread".to_string()),
        |ui, _| {
            for s in units_of(run, None, false) {
                unit_view(ui, t, items, s.start + u.start..s.end + u.start, results, revert);
            }
        },
    );
}

fn task_update(x: &Item) -> bool {
    matches!(x, Item::Note(note, _) if note.starts_with(NOTE_TAG))
}

/// A step that can start a work group. A task update can continue a group
/// but cannot start one: updates delivered on their own remain visible.
fn step(x: &Item, streaming: bool) -> bool {
    match x {
        Item::Tool(..) => !boot(x),
        Item::Thinking(_, _, live, _) => streaming || !live,
        _ => false,
    }
}

fn step_run_end(items: &[Item], i: usize, streaming: bool) -> usize {
    if !items.get(i).is_some_and(|x| step(x, streaming)) {
        return i;
    }
    (i + 1..items.len()).find(|&j| !step(&items[j], streaming) && !task_update(&items[j])).unwrap_or(items.len())
}

/// Where the final run might start, so the cached transcript can rebuild
/// the whole run when live text arrives, even with notices in between.
pub(crate) fn step_run_start(items: &[Item], last: usize) -> usize {
    if !crate::workbench::on() {
        return last;
    }
    let start = items[..=last].iter().rposition(|x| !step(x, true) && !task_update(x)).map_or(0, |i| i + 1);
    (start..=last).find(|&i| step(&items[i], true)).unwrap_or(last)
}

/// In the Workbench look, where a run of steps ends, when it starts at item
/// `i`: tool calls, thinking and task updates, up to what the model says
/// next (or a file it displayed). The transcript shows it as one closed
/// line (`steps_view`). None while they may still go on, and for thinking
/// alone, which is one line already.
pub(crate) fn steps_end(items: &[Item], i: usize) -> Option<usize> {
    if !crate::workbench::on() {
        return None;
    }
    let end = step_run_end(items, i, false);
    let worked = items[i..end].iter().any(|x| matches!(x, Item::Tool(..)));
    let ended = || items[end..].iter().any(|x| matches!(x, Item::Text(..) | Item::UserText(..)));
    (worked && ended()).then_some(end)
}

/// Steps still going on (or that nothing was said after), which can be
/// closed into one line as those before are (`steps_end`): open until the
/// user closes them.
pub(crate) struct Fold {
    at: std::ops::Range<usize>,
    id: Id,
    open: bool,
    /// They are still going on.
    going: bool,
}

thread_local! {
    /// The folds of the transcript being drawn (`with_folds`).
    static FOLDS: std::cell::RefCell<Vec<Fold>> = const { std::cell::RefCell::new(vec![]) };
}

/// Draws with these folds.
pub(crate) fn with_folds<R>(folds: Vec<Fold>, f: impl FnOnce() -> R) -> R {
    FOLDS.set(folds);
    let r = f();
    FOLDS.take();
    r
}

/// The folds of `items`, whose conversation is `conv` with `len` messages
/// (the reply streaming in will be the next).
pub(crate) fn folds(ctx: &egui::Context, conv: &str, items: &[Item], len: usize, busy: bool) -> Vec<Fold> {
    let mut out = vec![];
    if !crate::workbench::on() {
        return out;
    }
    let mut i = items.iter().rposition(|x| matches!(x, Item::UserText(..) | Item::Text(..))).map_or(0, |i| i + 1);
    while i < items.len() {
        if let Some(end) = catch_up_end(items, i) {
            i = end;
            continue;
        }
        let run = i..step_run_end(items, i, true);
        if run.is_empty() {
            i += 1;
            continue;
        }
        // (The reply streaming in gets its place once it is in.)
        let key = model_key(&items[run.start]).map(|(m, b)| (if m == usize::MAX { len } else { m }, b));
        let id = Id::unique(("steps-shut", conv, key));
        let open = crate::find::active() || !ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        i = run.end;
        out.push(Fold { going: busy && run.end == items.len(), at: run, id, open });
    }
    out
}

/// `units` and their signatures with the closed `folds` each one unit.
pub(crate) fn fold_units(folds: &[Fold], items: &[Item], results: &Results, units: &mut Vec<std::ops::Range<usize>>, sigs: &mut Vec<u64>) {
    for f in folds.iter().filter(|f| !f.open) {
        let a = units.iter().position(|u| u.start == f.at.start);
        let b = units.iter().position(|u| u.end == f.at.end);
        if let (Some(a), Some(b)) = (a, b)
            && a <= b
        {
            units.splice(a..=b, [f.at.clone()]);
            sigs.splice(a..=b, [unit_sig(&items[f.at.clone()], results) ^ 1]);
        }
    }
}

/// The tokens the model wrote for these steps, and whether any are an
/// estimate (from a streaming reply or one without a saved count).
fn written(run: &[Item]) -> (u64, bool) {
    let mut blocks = run.iter().filter_map(|x| match x {
        Item::Tool(b, (msg, _)) | Item::Thinking(b, (msg, _), ..) => Some((*msg, *b)),
        _ => None,
    }).peekable();
    let (mut total, mut rough) = (0, false);
    while let Some((msg, first)) = blocks.next() {
        let reply = std::iter::once(first).chain(std::iter::from_fn(|| {
            blocks.next_if(|(next, _)| *next == msg).map(|(_, b)| b)
        }));
        // A provider count on the first step covers the entire reply. Do
        // not add the estimates for its other steps to it.
        let (mut kept, mut estimates) = (0, 0);
        for b in reply {
            kept += b["_oak_out"].as_u64().unwrap_or(0);
            if kept == 0 {
                estimates += b["_oak_tokens"].as_u64().unwrap_or_else(|| {
                    let chars = b["text"].as_str().or_else(|| b["_oak_partial"].as_str())
                        .map_or_else(|| b["input"].to_string().len(), str::len);
                    crate::rolling::estimate(chars)
                });
            }
        }
        if kept > 0 {
            total += kept;
        } else {
            total += estimates;
            rough |= estimates > 0;
        }
    }
    (total, rough)
}

/// The heading for a work group: elapsed time, tokens written for these
/// steps, a chevron, and how many calls failed or task updates came in.
/// True when clicked.
fn steps_head(ui: &mut Ui, t: &Theme, label: &str, run: &[Item], results: &Results, open: bool) -> bool {
    ui.add_space(4.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let color = if resp.hovered() { t.ink } else { t.ink3 };
    let y = mid_y(ui, rect);
    let g = ui.painter().text(egui::pos2(rect.left(), y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), color);
    let mut right = g.right();
    let mut tip = None;
    let (n, rough) = written(run);
    if n > 0 {
        let r = crate::workbench_work::tokens_after(ui, t, egui::pos2(right, y), n);
        right = r.right();
        if ui.rect_contains_pointer(r.expand(3.0)) {
            tip = Some(if rough { "About what the model wrote for this, thinking and tool calls too" } else { "What the model wrote for this, thinking and tool calls too" });
        }
    }
    chevron(ui.painter(), egui::pos2(right + 13.0, y), open, color);
    let failed = failures(run, results);
    let updates = run.iter().filter(|x| task_update(x)).count();
    let note = match (failed, updates) {
        (0, 0) => String::new(),
        (n, 0) => format!("{n} failed"),
        (0, 1) => "1 task update".to_string(),
        (0, n) => format!("{n} task updates"),
        (f, 1) => format!("{f} failed · 1 task update"),
        (f, n) => format!("{f} failed · {n} task updates"),
    };
    if !note.is_empty() {
        let font = FontId::proportional(12.5);
        let note = clip_width(ui, &note, &font, (rect.right() - right - 28.0).max(0.0));
        ui.painter().text(egui::pos2(right + 28.0, y), Align2::LEFT_CENTER, note, font, t.ink3);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let clicked = resp.clicked();
    if let Some(tip) = tip {
        resp.on_hover_text(tip);
    }
    clicked
}

/// How far in steps are under their line.
const NESTED: f32 = 22.0;

/// Draws steps as what is under their line (`steps_head`): further in, by a
/// line down their left, and with quieter text than a reply's.
fn nested(ui: &mut Ui, t: &Theme, f: impl FnOnce(&mut Ui, &Theme)) {
    let t = &Theme { ink: t.ink2, ink2: t.ink2.lerp_to_gamma(t.ink3, 0.5), ..t.clone() };
    let r = ui.available_rect_before_wrap();
    let inner = Rect::from_min_max(r.min + vec2(NESTED, 0.0), r.max);
    let used = ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| f(ui, t)).response.rect;
    let gap = ui.spacing().item_spacing.y;
    ui.painter().vline(r.left() + 5.5, r.top() - gap..=used.bottom(), Stroke::new(1.0, t.line));
}

/// How many calls of `run` failed.
fn failures(run: &[Item], results: &Results) -> usize {
    run.iter().filter(|x| matches!(x, Item::Tool(b, _) if b["id"].as_str().and_then(|id| results.get(id)).is_some_and(|r| r.error))).count()
}

/// How long the steps `at` took: from the user's message (or the first of
/// them) to what came after, or to now while they go on.
fn steps_label(items: &[Item], at: &std::ops::Range<usize>, going: bool) -> String {
    let run = &items[at.clone()];
    let from = at.start.checked_sub(1).and_then(|i| item_at(&items[i])).or_else(|| run.iter().find_map(item_at));
    let to = if going { Some(api::now_ms()) } else { items.get(at.end).and_then(item_at).or_else(|| run.iter().rev().find_map(item_at)) };
    let word = if going { "Working" } else { "Worked" };
    match (from, to) {
        (Some(a), Some(b)) if b - a >= 1000 => format!("{word} for {}", crate::tasks::fmt_duration(std::time::Duration::from_millis((b - a) as u64))),
        _ => word.to_string(),
    }
}

/// Steps that are over (`steps_end`, unit `u`): "Worked for 5s", which
/// opens them in place, as rows. Open too while Ctrl+F searches.
fn steps_view(
    ui: &mut Ui,
    t: &Theme,
    items: &[Item],
    u: std::ops::Range<usize>,
    results: &Results,
    revert: Option<&[Value]>,
) {
    let run = &items[u.clone()];
    let id = Id::unique(("steps-open", SALT.with(|c| c.get()), run.iter().find_map(model_key)));
    let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if steps_head(ui, t, &steps_label(items, &u, false), run, results, open) {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
    if open || crate::find::active() {
        nested(ui, t, |ui, t| {
            for s in units_of(run, None, false) {
                unit_view(ui, t, items, s.start + u.start..s.end + u.start, results, revert);
            }
        });
    }
    ui.add_space(4.0);
}

/// What a unit's height depends on, hashed: when it changes, the unit is
/// laid out again (opened rows are on screen, so they are anyway).
pub(crate) fn unit_sig(run: &[Item], results: &Results) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = QuickHasher::default();
    for x in run {
        std::mem::discriminant(x).hash(&mut h);
        match x {
            Item::Summary { text, cut, time } => (text.len(), cut, time).hash(&mut h),
            Item::Note(s, _) | Item::Beat(s, _) | Item::AskReply(s, _) => {
                (addr(s), s.len()).hash(&mut h)
            }
            Item::AgentMessage {
                body, key, last, ..
            } => (body.len(), key, last).hash(&mut h),
            Item::Mark(m) => (
                m.at,
                m.kind as u8,
                m.text.len(),
                m.time,
                m.done,
                m.sent.len(),
            )
                .hash(&mut h),
            Item::UserText(s, r, _, end) => {
                (s.len(), r.map(|r| (r.msg, r.block)), end).hash(&mut h)
            }
            Item::Image(b, r) | Item::File(b, r) => {
                (*b as *const Value as usize, r.map(|r| (r.msg, r.block))).hash(&mut h)
            }
            Item::Text(s, key, _, tps, rewrite, end) => {
                (s.len(), key, tps.map(f64::to_bits), end).hash(&mut h);
                rewrite
                    .as_ref()
                    .map(|r| {
                        (
                            rewrites::no_drafts(),
                            match r {
                                rewrites::State::Drafting => (0, 0),
                                rewrites::State::Streaming(t) => (1, t.len()),
                                rewrites::State::Done(t) => (2, t.len()),
                                rewrites::State::Failed(e) => (3, e.len()),
                            },
                        )
                    })
                    .hash(&mut h);
            }
            Item::Thinking(b, key, streaming, rewrite) => {
                let [text, ms, tokens] = crate::fields(b, ["text", "_oak_ms", "_oak_tokens"]);
                (
                    key,
                    streaming,
                    text.and_then(Value::as_str).map_or(0, str::len),
                    ms.and_then(Value::as_u64),
                    tokens.and_then(Value::as_u64),
                )
                    .hash(&mut h);
                rewrite
                    .as_ref()
                    .map(|r| (r.text.len(), r.pending, r.errors.len()))
                    .hash(&mut h);
            }
            Item::Tool(b, key) | Item::Display(b, key) => {
                let [id, partial] = crate::fields(b, ["id", "_oak_partial"]);
                let id = id.and_then(Value::as_str).unwrap_or("");
                (id, key).hash(&mut h);
                partial.and_then(Value::as_str).map(str::len).hash(&mut h);
                let result = results.get(id);
                result
                    .map(|r| (r.error, r.text.len(), r.images.len(), r.display.len()))
                    .hash(&mut h);
                // A running command's output, in its open row, grows.
                if result.is_none() {
                    crate::tasks::streaming_len(id).hash(&mut h);
                }
            }
        }
    }
    h.finish()
}

/// The transcript's end: what OAK is doing, its questions and the queue.
pub(crate) fn tail_sig(conv: &Conversation, live: &Live, editing: &Option<Editing>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    (
        conv.paused,
        live.pause_queued,
        live.pause_settled(conv.paused),
        live.busy,
        &live.status,
        live.ask.as_ref().map(|a| a.background),
        live.queued.len(),
    )
        .hash(&mut h);
    for q in &live.queued {
        (q.id, q.text.len(), q.images.len()).hash(&mut h);
    }
    editing.as_ref().map(|e| (e.id, e.text.len())).hash(&mut h);
    h.finish()
}

/// Draws one unit (`units`). Its items' text has a right-click menu to copy
/// it (`item_menu`); with the conversation's messages (`revert`), the
/// model's items and the messages from other sessions also revert to
/// before them there.
pub(crate) fn transcript_unit(
    ui: &mut Ui,
    t: &Theme,
    items: &[Item],
    u: std::ops::Range<usize>,
    results: &Results,
    revert: Option<&[Value]>,
) {
    if catch_up_end(items, u.start) == Some(u.end) {
        return catch_up_view(ui, t, items, u, results, revert);
    }
    // Steps of a turn under way: their line over the first of them.
    let fold = FOLDS.with_borrow(|f| f.iter().find(|f| f.at.contains(&u.start)).map(|f| (f.at.clone(), f.id, f.open, f.going)));
    if let Some((at, id, open, going)) = fold {
        if u.start == at.start {
            let run = &items[at.clone()];
            if steps_head(ui, t, &steps_label(items, &at, going), run, results, open) {
                ui.data_mut(|d| d.insert_temp(id, open));
            }
        }
        if open {
            nested(ui, t, |ui, t| unit_view(ui, t, items, u, results, revert));
        }
        return;
    }
    if steps_end(items, u.start) == Some(u.end) {
        return steps_view(ui, t, items, u, results, revert);
    }
    unit_view(ui, t, items, u, results, revert);
}

/// `transcript_unit`, for a unit that isn't Quick catching up.
fn unit_view(
    ui: &mut Ui,
    t: &Theme,
    items: &[Item],
    u: std::ops::Range<usize>,
    results: &Results,
    revert: Option<&[Value]>,
) {
    let run = &items[u.clone()];
    let menu =
        |ui: &mut Ui, rect: Rect, key: (usize, usize), message: Option<&dyn Fn() -> String>| {
            item_menu(
                ui,
                rect,
                key_id("item-menu", key),
                message,
                revert.map(|m| (m, key)),
                None,
            );
        };
    if matches!(run[0], Item::Thinking(..) | Item::Tool(..)) {
        if run.iter().any(|x| matches!(x, Item::Tool(..))) {
            work_block(ui, t, run, results, revert);
        } else {
            for x in run {
                if let Item::Thinking(b, key, streaming, rewrite) = x {
                    let r = ui
                        .scope(|ui| {
                            thinking_row(ui, t, b, *key, *streaming, rewrite.as_ref(), false)
                        })
                        .response
                        .rect;
                    menu(ui, r, *key, None);
                    time_tip(ui, header(r), key_id("item-time", *key), item_at(x));
                }
            }
        }
        return;
    }
    let drawn = ui.scope(|ui| {
        match &run[0] {
            Item::Summary { text, cut, time } => summary_banner(ui, t, text, *cut, *time),
            Item::Note(note, _) => notice(
                ui,
                t,
                note,
                "note-open",
                TASK_NOTE_ICON,
                (agent::ALERT_TAG, "</usage-alert>"),
                Some((NOTE_TAG, "</task-notification>")),
            ),
            Item::Beat(beat, _) if beat.starts_with(agent::SCHEDULE_TAG) => notice(
                ui,
                t,
                beat,
                "schedule-open",
                "\u{f073}",
                (agent::SCHEDULE_TAG, "</schedule>"),
                None,
            ),
            Item::Beat(beat, _) => notice(
                ui,
                t,
                beat,
                "beat-open",
                HEARTBEAT_ICON,
                (BEAT_TAG, "</heartbeat>"),
                None,
            ),
            Item::AskReply(text, _) => {
                let body = match text.strip_prefix(agent::ANSWERS_TAG) {
                    Some(b) => b.trim_end_matches("</ask-answers>"),
                    None => text
                        .strip_prefix(agent::ASK_TAG)
                        .unwrap_or(text)
                        .trim_end_matches("</ask-request>"),
                }
                .trim();
                let label = match body {
                    b if b.starts_with("The user answered") => "your answers to Oak's questions",
                    b if b.starts_with("The user skipped") => "you skipped Oak's questions",
                    b if b.starts_with("The user accepted") => {
                        "you accepted Oak's request to ask you"
                    }
                    b if b.starts_with("The user declined") => {
                        "you declined Oak's request to ask you"
                    }
                    _ => "Oak's request to ask you is gone: it asks with ASK now",
                };
                let id = Id::unique(("ask-reply-open", addr(text), text.len()));
                notice_row(ui, t, id, label, Some(body), text, |p, r| {
                    p.circle_filled(
                        egui::pos2(r.left() + 8.0, r.center().y),
                        3.5,
                        tool_color("ASK"),
                    );
                });
            }
            Item::Mark(m) => mark_row(ui, t, m),
            Item::AgentMessage {
                from,
                last,
                body,
                key,
                ..
            } => {
                let r = ui
                    .scope(|ui| agent_message_row(ui, t, from, *last, body, *key))
                    .response
                    .rect;
                menu(ui, r, *key, Some(&|| body.to_string()));
            }
            Item::UserText(text, revert, at, end) => {
                ui.add_space(6.0);
                let right = if revert.is_some() { 36 } else { 12 };
                let select_id = Id::unique(("user-text", addr(text)));
                let frame = crate::select::message(
                    ui,
                    select_id,
                    || text.to_string(),
                    |ui| {
                        // (Workbench: at the right, as wide as its text, with
                        // no line round it.)
                        let bench = crate::workbench::is(t);
                        let pad = if bench {
                            let most = (ui.available_width() * 0.8).max(120.0);
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let w = ui.painter().layout(text.to_string(), font, t.ink, most - (12 + right) as f32).size().x;
                            ui.available_width() - (w.ceil() + 1.0 + (12 + right) as f32).min(most)
                        } else {
                            0.0
                        };
                        // (Not a margin of the frame's: those stop at 127.)
                        let mut at = ui.available_rect_before_wrap();
                        at.min.x += pad.max(0.0);
                        ui.scope_builder(UiBuilder::new().max_rect(at), |ui| egui::Frame::new()
                            .fill(t.panel)
                            .corner_radius(crate::gravity::radius(t, 10.0))
                            .stroke(if bench { Stroke::NONE } else { Stroke::new(1.0, t.line) })
                            .inner_margin(Margin {
                                left: 12,
                                right,
                                top: 12,
                                bottom: 12,
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if crate::find::active() {
                                    // Matches marked (Ctrl+F).
                                    let job = egui::text::LayoutJob::simple(
                                        text.to_string(),
                                        egui::TextStyle::Body.resolve(ui.style()),
                                        ui.visuals().text_color(),
                                        ui.available_width(),
                                    );
                                    markdown::marked_label(ui, job);
                                } else {
                                    ui.label(*text);
                                }
                            }))
                            .inner
                    },
                );
                let r = frame.response.rect;
                let id = Id::unique(("user-menu", addr(text)));
                // (From before the message: the same place Revert goes back to.)
                item_menu(
                    ui,
                    r,
                    id,
                    Some(&|| text.to_string()),
                    None,
                    revert.map(|at| agent::RevertTo::Block(at.msg, at.block, at.first.clone())),
                );
                if let Some(at) = revert {
                    revert_control(
                        ui,
                        t,
                        Rect::from_min_size(
                            egui::pos2(r.right() - 30.0, r.top() + 8.0),
                            vec2(22.0, 22.0),
                        ),
                        *at,
                    );
                }
                if *end {
                    message_bar(
                        ui,
                        t,
                        r,
                        Id::unique(("user-bar", addr(text))),
                        || turn_text(items, u.start),
                        *at,
                        None,
                    );
                }
            }
            Item::Image(b, revert) => {
                ui.add_space(4.0);
                if let Some(r) = images::show(ui, b, 240.0)
                    && let Some(at) = revert
                {
                    revert_control(
                        ui,
                        t,
                        Rect::from_min_size(
                            egui::pos2(r.rect.right() + 6.0, r.rect.top()),
                            vec2(22.0, 22.0),
                        ),
                        *at,
                    );
                }
            }
            Item::File(b, revert) => {
                ui.add_space(4.0);
                let r = file_chip(ui, t, b);
                if let Some(at) = revert {
                    revert_control(
                        ui,
                        t,
                        Rect::from_min_size(
                            egui::pos2(r.rect.right() + 6.0, r.rect.center().y - 11.0),
                            vec2(22.0, 22.0),
                        ),
                        *at,
                    );
                }
            }
            Item::Text(text, key, at, tps, rewrite, end) => {
                // (The menu takes the whole item: with Unslop, its draft's row too.)
                let shown = ui.scope(|ui| match rewrite {
                    Some(r) => unslop_view(ui, t, text, *key, r),
                    None => ui.scope(|ui| markdown(ui, t, text, *key)).response.rect,
                });
                let r = shown.inner;
                let message = || match rewrite {
                    Some(r) => shown_text(text, r).to_string(),
                    None => text.to_string(),
                };
                menu(ui, shown.response.rect, *key, Some(&message));
                if *end {
                    message_bar(
                        ui,
                        t,
                        r,
                        key_id("reply-bar", *key),
                        || turn_text(items, u.start),
                        *at,
                        *tps,
                    );
                }
            }
            Item::Display(b, key) => {
                let r = ui.scope(|ui| display_view(ui, t, b, results)).response.rect;
                menu(ui, r, *key, None);
            }
            Item::Thinking(..) | Item::Tool(..) => {}
        }
    });
    let id = Id::unique(("item-time", u.start, SALT.with(|c| c.get())));
    time_tip(ui, drawn.response.rect, id, item_at(&run[0]));
}

/// When an item went in (ms since 1970), when that was recorded: items
/// from before OAK kept the time, and the reply streaming in, have none.
fn item_at(x: &Item) -> Option<i64> {
    let at = match x {
        Item::Summary { time, .. } => Some(*time),
        Item::Mark(m) => Some(m.time),
        Item::Note(_, at)
        | Item::Beat(_, at)
        | Item::AskReply(_, at)
        | Item::AgentMessage { at, .. }
        | Item::UserText(_, _, at, _)
        | Item::Text(_, _, at, ..) => *at,
        Item::Image(b, _)
        | Item::File(b, _)
        | Item::Display(b, _)
        | Item::Tool(b, _)
        | Item::Thinking(b, ..) => b.get("_oak_at").and_then(Value::as_i64),
    };
    at.filter(|&at| at > 0)
}

/// A tool's or thinking's row without what it shows opened under it.
fn header(r: Rect) -> Rect {
    Rect::from_min_size(r.min, vec2(r.width(), r.height().min(ROW_H)))
}

/// The full date and time `at` (`item_at`) on hover over `rect`, where an
/// item is drawn; nothing for one without a time. Its own controls'
/// tooltips (drawn first) win over it.
pub(crate) fn time_tip(ui: &mut Ui, rect: Rect, id: Id, at: Option<i64>) {
    if let Some(at) = at.filter(|&at| at > 0)
        && ui.rect_contains_pointer(rect)
    {
        ui.interact(rect, id, Sense::hover())
            .on_hover_text(full_time(at, local_offset_ms()));
    }
}

/// What a text block shows with Unslop: the rewrite once there is one,
/// the model's own text if it failed (empty while either is coming).
pub(crate) fn shown_text<'a>(text: &'a str, r: &'a rewrites::State) -> &'a str {
    match r {
        rewrites::State::Drafting => "",
        rewrites::State::Streaming(s) => s,
        rewrites::State::Done(s) => s,
        rewrites::State::Failed(_) => text,
    }
}

/// A text block with Unslop: a "Drafted a message" row that opens on the
/// model's own text, then the rewrite as the reply (streaming in while it
/// comes). With No drafts, just the rewrite, after "Writing…" while the
/// model drafts and the rewrite starts. Returns the reply's rect, for its
/// message bar.
fn unslop_view(
    ui: &mut Ui,
    t: &Theme,
    text: &str,
    key: (usize, usize),
    r: &rewrites::State,
) -> Rect {
    let no_drafts = rewrites::no_drafts();
    if !no_drafts {
        let drafting = matches!(r, rewrites::State::Drafting);
        let (rect, open, hovered) = row(ui, t, key_id("unslop-open", key), true, false);
        let color = if hovered { t.ink2 } else { t.ink3 };
        let p = ui.painter();
        chevron(
            p,
            egui::pos2(rect.left() + 7.0, mid_y(ui, rect)),
            open,
            color,
        );
        let label = if drafting {
            "Drafting a message…"
        } else {
            "Drafted a message"
        };
        p.text(
            egui::pos2(rect.left() + 18.0, mid_y(ui, rect)),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.0),
            color,
        );
        if open {
            row_details(ui, 18.0, |ui| {
                crate::widgets::inset(ui, t, Color32::TRANSPARENT, 10, |ui| {
                    markdown::show(ui, t, text, key_id("unslop-original", key));
                });
            });
        }
        if drafting {
            return rect;
        }
    }
    match r {
        rewrites::State::Drafting | rewrites::State::Streaming(_)
            if shown_text(text, r).is_empty() =>
        {
            ui.label(
                RichText::new(if no_drafts {
                    "Writing…"
                } else {
                    "Rewriting…"
                })
                .color(t.ink3),
            )
            .rect
        }
        rewrites::State::Failed(e) => {
            let r = ui.scope(|ui| markdown(ui, t, text, key)).response.rect;
            caption(ui, &format!("Rewrite failed: {e}"), t.error);
            r
        }
        _ => {
            ui.scope(|ui| markdown(ui, t, shown_text(text, r), key))
                .response
                .rect
        }
    }
}

/// Where the transcript asks the app to revert: (message, block, that block).
pub(crate) const REVERT_REQUEST: &str = "oak-revert-request";

/// The revert button of a message the user sent, at `rect`. A click asks
/// first, under the message; confirming leaves the request for the app
/// (`REVERT_REQUEST`).
fn revert_control(ui: &mut Ui, t: &Theme, rect: Rect, at: RevertAt) {
    let id = ui.scope_id().with(("revert", at.msg, at.block));
    let mut asking = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let resp = ui.interact(rect, id.with("button"), Sense::click());
    let lit = resp.hovered() || asking;
    if resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, t.panel2);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    draw_revert(ui.painter(), rect, if lit { t.ink } else { t.ink3 });
    if resp
        .on_hover_text("Removes this message and all later messages; restores this message as a draft. Files are unchanged.")
        .clicked()
    {
        asking = !asking;
    }
    if asking {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            caption(
                ui,
                "Remove this message and all later messages? Files are unchanged.",
                t.ink2,
            );
            if ui
                .add(Button::new(RichText::new("Revert").color(t.accent)))
                .clicked()
            {
                ui.data_mut(|d| {
                    d.insert_temp(
                        Id::unique(REVERT_REQUEST),
                        (at.msg, at.block, at.first.clone()),
                    )
                });
                asking = false;
            }
            if ui.button("Cancel").clicked() {
                asking = false;
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(id, asking));
}

/// Where the transcript asks the app to revert to before one of the
/// model's items (or a message from another session): an `agent::RevertTo`
/// (in an `Option`, which egui can take out).
pub(crate) const REWIND_REQUEST: &str = "oak-rewind-request";

/// Where the transcript asks the app to fork the conversation from before
/// one of the user's messages or one of the model's items: an
/// `agent::RevertTo` (in an `Option`, which egui can take out), as
/// Rewind's is.
pub(crate) const FORK_REQUEST: &str = "oak-fork-request";

/// The right-click menu on one of the transcript's items (`rect`): copying
/// (the selection, the item's text with `message`, a link), and with the
/// conversation's messages (`revert`) and the item's `key`, Revert to
/// before this (`key`: its message and block, the message `usize::MAX` for
/// the reply streaming in; choosing it leaves the request for the app,
/// `REWIND_REQUEST`), and Fork from here (`fork`: where a fork goes back
/// to; it leaves `FORK_REQUEST`).
fn item_menu(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    message: Option<&dyn Fn() -> String>,
    revert: Option<(&[Value], (usize, usize))>,
    fork: Option<agent::RevertTo>,
) {
    let target = revert.and_then(|(messages, key)| revert_target(key, messages));
    // (Where a fork goes back to: the item's own place, or `fork`'s.)
    let has_fork = fork.is_some() || target.is_some();
    let fork = fork.or_else(|| target.clone());
    let entry = move |ui: &mut Ui| {
        if let Some(to) = target.clone() {
            let resp = ui
                .button("Revert to before this")
                .on_hover_text("Removes this and everything after it from the conversation; whatever Oak is doing stops. Files are unchanged.");
            if resp.clicked() {
                ui.data_mut(|d| d.insert_temp(Id::unique(REWIND_REQUEST), Some(to)));
            }
        }
        if let Some(to) = fork.clone() {
            let resp = ui
                .button("Fork from here")
                .on_hover_text("A new conversation with this one's transcript up to here and its notes; this one keeps going as it is. Files are shared.");
            if resp.clicked() {
                ui.data_mut(|d| d.insert_temp(Id::unique(FORK_REQUEST), Some(to)));
            }
        }
    };
    crate::copy_menu::show(
        ui,
        id,
        rect,
        message,
        (revert.is_some() || has_fork).then_some(&entry as &dyn Fn(&mut Ui)),
    );
}

/// Where reverting to before the item at `key` goes back to: before its
/// block, or for the reply streaming in, to the messages there are now.
fn revert_target(key: (usize, usize), messages: &[Value]) -> Option<agent::RevertTo> {
    if key.0 == usize::MAX {
        return Some(agent::RevertTo::End(messages.len()));
    }
    let block = messages.get(key.0)?["content"].get(key.1)?;
    Some(agent::RevertTo::Block(key.0, key.1, block.clone()))
}

/// The height of a message's bar (`message_bar`).
const BAR_H: f32 = 22.0;

/// Under the message that ends a turn (`msg`, its rect): buttons (copy,
/// for now; `copy_text` gives what it copies) and when it was sent, shown while the
/// pointer is over the message or the bar. The
/// room is kept either way, so nothing moves when it shows. The time is in
/// words ("3 days ago"); hovering it gives the full date and time. A
/// reply also shows its output speed (`tps`), only here, never pinned.
pub(crate) fn message_bar(
    ui: &mut Ui,
    t: &Theme,
    msg: Rect,
    id: Id,
    copy_text: impl FnOnce() -> String,
    at: Option<i64>,
    tps: Option<f64>,
) {
    // Tucked right under the message, not a full item gap below it.
    ui.add_space(2.0 - ui.spacing().item_spacing.y);
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), Sense::hover());
    shown_end(msg.bottom(), bar.bottom());
    let left = bar.left();
    let now = ui.input(|i| i.time);
    // A copy shows its check mark for a moment, pointer or not.
    let copied = ui
        .data(|d| d.get_temp::<f64>(id.with("copied")))
        .is_some_and(|c| now - c < COPIED_FOR);
    let over = ui.rect_contains_pointer(msg.union(bar));
    let shown = ui
        .ctx()
        .animate_bool_with_time(id.with("shown"), over || copied, 0.12);
    if shown <= 0.0 {
        return;
    }
    let fade = |c: Color32| c.gamma_multiply(shown);
    let p = ui.painter();
    let copy = Rect::from_min_size(
        egui::pos2(left, bar.center().y - 11.0),
        vec2(22.0, 22.0),
    );
    let resp = ui.interact(copy, id.with("copy"), Sense::click());
    if resp.hovered() {
        p.rect_filled(copy, 0.0, fade(t.panel2));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if copied {
        paint_check(p, copy.center() - vec2(5.0, 5.0), 10.0, fade(t.accent));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(COPIED_FOR));
    } else {
        draw_copy(p, copy, fade(if resp.hovered() { t.ink } else { t.ink3 }));
    }
    if resp
        .on_hover_text(if copied { "Copied" } else { "Copy" })
        .clicked()
    {
        ui.ctx().copy_text(copy_text().trim_end().to_string());
        ui.data_mut(|d| d.insert_temp(id.with("copied"), now));
    }
    let mut x = copy.right() + 8.0;
    let mut label = |text: String, key: &str, tip: String| {
        let galley = p.layout_no_wrap(text, FontId::proportional(12.0), fade(t.ink3));
        let pos = egui::pos2(x, bar.center().y - galley.size().y / 2.0);
        let r = Rect::from_min_size(pos, galley.size());
        x = r.right() + 12.0;
        p.galley(pos, galley, fade(t.ink3));
        ui.interact(r, id.with(key), Sense::hover())
            .on_hover_text(tip);
    };
    if let Some(at) = at {
        let (now_ms, off) = (api::now_ms(), local_offset_ms());
        label(time_ago(at, now_ms, off), "time", full_time(at, off));
    }
    if let Some(tps) = tps.filter(|_| !crate::workbench::on()) {
        label(
            format!("{tps:.1} tok/s"),
            "speed",
            "Provider-reported output tokens divided by output duration.".into(),
        );
    }
}

/// How long a message's copy button shows its check mark, in seconds.
const COPIED_FOR: f64 = 1.5;

/// Two sheets, one over the other: copy.
fn draw_copy(p: &egui::Painter, r: Rect, c: Color32) {
    let a = (r.width() * 0.36).round();
    let front = Rect::from_min_size(
        r.center() + vec2(-a / 2.0 + 1.5, -a / 2.0 + 1.5),
        vec2(a, a),
    );
    let back = front.translate(vec2(-3.0, -3.0));
    let stroke = Stroke::new(1.3, c);
    p.rect_stroke(front, 1.5, stroke, egui::StrokeKind::Middle);
    // Only what the front sheet leaves showing of the back one.
    let pts = vec![
        egui::pos2(front.left(), back.bottom()),
        back.left_bottom(),
        back.left_top(),
        back.right_top(),
        egui::pos2(back.right(), front.top()),
    ];
    p.add(egui::Shape::line(pts, stroke));
}

/// An arrow curving back over the top to the left: undo.
fn draw_revert(p: &egui::Painter, r: Rect, c: Color32) {
    let (m, rad) = (r.center() + vec2(0.5, 1.0), r.width() * 0.24);
    let n = 14;
    let (from, to) = (std::f32::consts::PI, -std::f32::consts::FRAC_PI_2);
    let pts: Vec<egui::Pos2> = (0..=n)
        .map(|i| {
            let a = from + (to - from) * i as f32 / n as f32;
            m + vec2(a.cos(), -a.sin()) * rad
        })
        .collect();
    let stroke = Stroke::new(1.4, c);
    p.add(egui::Shape::line(pts.clone(), stroke));
    // The head, at the left end, pointing down.
    let tip = pts[0] + vec2(0.0, 2.5);
    p.line_segment([tip, tip + vec2(-3.0, -3.0)], stroke);
    p.line_segment([tip, tip + vec2(3.0, -3.0)], stroke);
}

/// A DISPLAY call: the files it shows, right in the chat. Images as
/// pictures (those that move, moving), videos to play, text files as the start of their text, anything else as its
/// name; each name opens the file.
fn display_view(ui: &mut Ui, t: &Theme, b: &Value, results: &Results) {
    ui.add_space(4.0);
    let Some(out) = results.get(b["id"].as_str().unwrap_or("")) else {
        caption(ui, "Showing files…", t.ink3);
        return;
    };
    if out.error {
        caption(
            ui,
            &format!("Couldn't show the files: {}", out.text),
            t.error,
        );
        return;
    }
    for (i, f) in out.display.iter().enumerate() {
        let key = crate::hash_of(&(b["id"].as_str().unwrap_or(""), i));
        let path = f["path"].as_str().unwrap_or("");
        let name = f["name"].as_str().unwrap_or(path);
        if f.get("image").is_some() {
            images::show_file(ui, key, f, 420.0);
            file_link(ui, t, name, path, "");
        } else if f.get("video").is_some() {
            crate::video::show(ui, t, key, f, 420.0);
            file_link(ui, t, name, path, &size_text(f["bytes"].as_u64().unwrap_or(0)));
        } else if let Some(text) = f["text"].as_str() {
            let lines = f["lines"].as_u64().unwrap_or(0);
            crate::widgets::inset(ui, t, t.panel, 10, |ui| {
                file_link(
                    ui,
                    t,
                    name,
                    path,
                    &format!("{lines} line{}", crate::plural(lines)),
                );
                ui.add_space(2.0);
                let shown = text.lines().count() as u64;
                ui.label(
                    RichText::new(if text.trim().is_empty() {
                        "(empty file)"
                    } else {
                        text.trim_end()
                    })
                    .font(markdown::code_font(12.5))
                    .color(t.ink2),
                );
                if lines > shown {
                    caption(
                        ui,
                        &format!(
                            "… {} more line{}",
                            lines - shown,
                            crate::plural(lines - shown)
                        ),
                        t.ink3,
                    );
                }
            });
        } else {
            egui::Frame::new()
                .fill(t.panel)
                .corner_radius(crate::gravity::radius(t, 10.0))
                .stroke(Stroke::new(1.0, t.line))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    file_link(
                        ui,
                        t,
                        name,
                        path,
                        &size_text(f["bytes"].as_u64().unwrap_or(0)),
                    );
                });
        }
        ui.add_space(6.0);
    }
}

/// A file's name, which opens it with the system's default app; `note`
/// goes after it, faint.
fn file_link(ui: &mut Ui, t: &Theme, name: &str, path: &str, note: &str) {
    let icons = markdown::icon_font(13.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(FILE_ICON).font(icons).color(t.ink3));
        let resp = ui
            .add(egui::Label::new(RichText::new(name).small().color(t.ink2)).sense(Sense::click()));
        if let Some(p) = crate::copy_menu::opening(ui.ctx())
            && resp.rect.contains(p)
        {
            crate::copy_menu::note_path(ui.ctx(), markdown::resolve_for_copy(ui.ctx(), path));
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.on_hover_text(path).clicked() {
            let _ = open::that(path);
        }
        if !note.is_empty() {
            caption(ui, note, t.ink3);
        }
    });
}

/// A swarm member as the list under its coordinator's transcript shows it
/// (`App::swarm_running`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MemberRow {
    /// Its name on the board: its role ("parser", "verifier").
    pub(crate) name: String,
    /// Its conversation, which a click on its row opens (`OPEN_REQUEST`).
    pub(crate) conv: String,
    /// Its brief's first sentence.
    pub(crate) task: String,
    /// What OAK is doing in it, while it works.
    pub(crate) status: String,
    pub(crate) state: crate::agent::swarm::MemberState,
    /// It waits, and its last post was a [done] result.
    pub(crate) done: bool,
}

impl MemberRow {
    /// `rows` hashed, for the transcript's tail (`tail_sig`).
    pub(crate) fn sig(rows: &[MemberRow]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for r in rows {
            (&r.name, &r.conv, &r.task, &r.status, r.state.describe(), r.done).hash(&mut h);
        }
        h.finish()
    }
}

/// The room the status line (`status_line`) keeps above it, and below it
/// when it ends the transcript: at least this, more when what is above it
/// leaves more (the same below then), so it sits midway between the
/// transcript and the message box.
pub(crate) const STATUS_ROOM: f32 = 20.0;

/// Where the status line ended (`transcript_status`): its row's bottom,
/// and the room to leave under it when nothing comes after it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StatusEnd {
    pub(crate) bottom: f32,
    pub(crate) pad: f32,
}

thread_local! {
    /// The last `shown_end`.
    static SHOWN_END: std::cell::Cell<Option<(f32, f32)>> = const { std::cell::Cell::new(None) };
}

/// Marks that what a unit shows ends at `shown`, and the room from there
/// down to `to` (the unit's end, if nothing comes after) looks empty: the
/// spacing after a box, a message's bar (it shows only on hover).
fn shown_end(shown: f32, to: f32) {
    SHOWN_END.with(|s| s.set(Some((shown, to))));
}

/// The last `shown_end` since the last call: where what shows ended, and
/// where the empty room under it did.
pub(crate) fn take_shown_end() -> Option<(f32, f32)> {
    SHOWN_END.with(|s| s.take())
}

/// Under the transcript's end: paused, or what OAK is doing. "Paused" shows
/// once the pause has taken hold, and `agents_pausing` (its subagents still
/// pausing) holds it back too; until then the pause button spins and this
/// says what OAK is still doing. Then, for a swarm's coordinator, its
/// `members`, a row each (`member_row`). `room`: the empty room above it,
/// under what the transcript shows last. Returns where the status line
/// ended, when there is one.
pub(crate) fn transcript_status(
    ui: &mut Ui,
    t: &Theme,
    conv: &Conversation,
    live: &Live,
    agents_pausing: bool,
    members: &[MemberRow],
    room: f32,
) -> Option<StatusEnd> {
    let end = status_line(ui, t, conv, live, agents_pausing, room);
    if !members.is_empty() {
        ui.add_space(4.0);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = MEMBER_ROW_GAP;
            for m in members {
                member_row(ui, t, m, live.busy);
            }
        });
    }
    end
}

/// A click on a member's row in the list under a coordinator's transcript
/// leaves its conversation's id here; `App::chat_actions` opens it, as the
/// Graph tab's click does.
pub(crate) const OPEN_REQUEST: &str = "oak-open-member-request";

/// The members' list's rows: their height, the gap between them and their
/// bots' size.
const MEMBER_ROW_H: f32 = 34.0;
const MEMBER_ROW_GAP: f32 = 6.0;
const MEMBER_BOT: f32 = 20.0;

/// A row of the members' list: the member's bot (eyeless, in its color on
/// the board), its name, its task (faint, cut to fit) and, on the right,
/// its state. Hovering shows what it is doing; a click opens its
/// conversation (`OPEN_REQUEST`). A working member's spinner is a dot
/// while OAK's own status line spins (`busy`). Everything in it is painted
/// (no widget is added), so each row takes exactly its height.
fn member_row(ui: &mut Ui, t: &Theme, m: &MemberRow, busy: bool) {
    use crate::agent::swarm::MemberState;
    const PAD: f32 = 12.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), MEMBER_ROW_H), Sense::click());
    // (Whole pixels, so its border is crisp and the rows are evenly spaced.)
    let ppp = ui.ctx().pixels_per_point();
    let snap = |v: egui::Pos2| egui::pos2((v.x * ppp).round() / ppp, (v.y * ppp).round() / ppp);
    let rect = Rect::from_min_max(snap(rect.min), snap(rect.max));
    let p = ui.painter().clone();
    let r = crate::gravity::radius(t, 8.0);
    let hovered = resp.hovered();
    p.rect_filled(rect, r, if hovered { t.tool_hover } else { t.panel });
    p.rect_stroke(rect, r, Stroke::new(1.0, if hovered { t.ink4 } else { t.line }), egui::StrokeKind::Inside);
    let cy = rect.center().y;
    let bot_x = rect.left() + PAD + MEMBER_BOT / 2.0;
    crate::bot::paint(&p, egui::pos2(bot_x, cy), MEMBER_BOT, crate::swarm_view::name_color(t, &m.name), &m.name);
    let galley = |ui: &Ui, text: RichText, wrap: egui::TextWrapMode, width: f32| egui::WidgetText::from(text).into_galley(ui, Some(wrap), width, egui::TextStyle::Body);
    let name = galley(ui, RichText::new(&m.name).strong().color(t.ink), egui::TextWrapMode::Extend, f32::INFINITY);
    let name_x = rect.left() + PAD + MEMBER_BOT + 10.0;
    let name_w = name.size().x;
    p.galley(egui::pos2(name_x, cy - name.size().y / 2.0), name, t.ink);
    // The state, right-aligned, after its sign.
    let (word, color) = match &m.state {
        MemberState::Working => ("Working", t.ink2),
        MemberState::Waiting if m.done => ("Done", t.accent),
        MemberState::Waiting => ("Waiting", t.ink3),
        MemberState::Paused => ("Paused", t.ink3),
        MemberState::Failed(_) | MemberState::Gone => ("Stopped", t.error),
        MemberState::Killed => ("Killed", t.ink4),
    };
    let state = galley(ui, RichText::new(word).small().color(color), egui::TextWrapMode::Extend, f32::INFINITY);
    let state_x = rect.right() - PAD - state.size().x;
    p.galley(egui::pos2(state_x, cy - state.size().y / 2.0), state, color);
    let sign = Rect::from_center_size(egui::pos2(state_x - 6.0 - 6.0, cy), vec2(12.0, 12.0));
    match &m.state {
        // (Painted, not added: a widget here would move the next row up.)
        MemberState::Working if !busy => egui::Spinner::new().size(12.0).color(t.ink3).paint_at(ui, sign),
        MemberState::Working => crate::widgets::state_dot(&p, t, sign.center(), false),
        MemberState::Waiting if m.done => {
            p.text(sign.center(), egui::Align2::CENTER_CENTER, CHECK_ICON, crate::look::icon_font(13.0), color);
        }
        MemberState::Paused => paint_pause(&p, sign, color),
        MemberState::Failed(_) | MemberState::Gone => {
            p.circle_filled(sign.center(), 3.0, color);
        }
        _ => {
            p.circle_stroke(sign.center(), 3.0, Stroke::new(1.2, color));
        }
    }
    // The task, between the name and the state, cut to fit.
    let task_x = name_x + name_w + 10.0;
    let room = sign.left() - 12.0 - task_x;
    if room > 20.0 && !m.task.is_empty() {
        let task = galley(ui, RichText::new(&m.task).small().color(t.ink3), egui::TextWrapMode::Truncate, room);
        p.galley(egui::pos2(task_x, cy - task.size().y / 2.0), task, t.ink3);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        ui.data_mut(|d| d.insert_temp(Id::unique(OPEN_REQUEST), m.conv.clone()));
    }
    resp.on_hover_ui(|ui| {
        ui.label(RichText::new(format!("@{}: {}", m.name, m.state.describe())).color(t.ink));
        ui.label(RichText::new("Click to open its conversation").small().color(t.ink3));
        if !m.status.is_empty() && m.state == MemberState::Working {
            ui.label(RichText::new(&m.status).color(t.ink2));
        }
        if !m.task.is_empty() {
            ui.label(RichText::new(&m.task).small().color(t.ink3));
        }
    });
}

/// `transcript_status`'s first line: paused, or what OAK is doing, with
/// as much room above it as below it (`STATUS_ROOM`; `room` is above it
/// already).
fn status_line(ui: &mut Ui, t: &Theme, conv: &Conversation, live: &Live, agents_pausing: bool, room: f32) -> Option<StatusEnd> {
    let paused = live.pause_settled(conv.paused) && !agents_pausing;
    if !paused && !(live.busy || conv.paused || live.pause_queued) {
        return None;
    }
    let gap = room.max(STATUS_ROOM);
    ui.add_space(gap - room);
    // Under the row: an item's spacing after it, the pad, and the list's
    // spacing after the tail.
    let pad = (gap - 2.0 * ui.spacing().item_spacing.y).max(0.0);
    let row = if paused {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
            paint_pause(ui.painter(), r, t.accent);
            let what = if live.ultra {
                "Stopped"
            } else {
                "Paused"
            };
            ui.label(RichText::new(what).color(t.ink2));
        })
    } else {
        let status = if live.pause_settled(conv.paused) {
            "Pausing subagents"
        } else if live.status.is_empty() || live.status == "Paused" {
            "Pausing"
        } else {
            live.status.as_str()
        };
        if crate::workbench::on() {
            let r = crate::workbench_work::line(ui, t, status, live.tokens.0 + live.tokens.1);
            return Some(StatusEnd { bottom: r.bottom(), pad });
        }
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(status).color(t.ink3));
        })
    };
    Some(StatusEnd { bottom: row.response.rect.bottom(), pad })
}

/// ASK's questions: options to click and an Other field for each. True
/// when the user sends the answers.
pub(crate) fn ask_view(ui: &mut Ui, t: &Theme, a: &mut agent::Ask) -> bool {
    let mut send = false;
    let title = if a.background {
        "Questions (Oak keeps working on the goal meanwhile)"
    } else {
        "Questions"
    };
    ask_card(ui, t, title, |ui| {
        for i in 0..a.questions.len() {
            if i > 0 {
                ui.add_space(10.0);
            }
            let multiple = a.questions[i].multiple;
            ui.label(RichText::new(&a.questions[i].text).strong().color(t.ink));
            ui.add_space(2.0);
            let choice = |ui: &mut Ui, on: bool, text: &str| {
                if multiple {
                    let mut v = on;
                    ui.checkbox(&mut v, text).clicked()
                } else {
                    ui.radio(on, text).clicked()
                }
            };
            for o in 0..a.questions[i].options.len() {
                if choice(ui, a.picked[i][o], &a.questions[i].options[o].clone()) {
                    a.pick(i, Some(o));
                }
                let about = a.questions[i].descriptions.get(o).cloned().unwrap_or_default();
                if !about.is_empty() {
                    ui.indent(("ask-about", i, o), |ui| {
                        caption(ui, &about, t.ink3);
                    });
                }
            }
            ui.horizontal(|ui| {
                if choice(ui, a.other[i].1, "Other:") {
                    a.pick(i, None);
                }
                let edit = crate::text_menu::add(
                    ui,
                    TextEdit::singleline(&mut a.other[i].0)
                        .id(ui.scope_id().with(("ask-other", i)))
                        .hint_text("Answer")
                        .desired_width(ui.available_width().min(460.0)),
                );
                // Writing an answer chooses it.
                if edit.changed() && !a.other[i].0.trim().is_empty() && !a.other[i].1 {
                    a.pick(i, None);
                }
            });
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let ready = a.ready();
            if ui
                .add_enabled(
                    ready,
                    Button::new(RichText::new("Send answers").color(if ready {
                        t.accent
                    } else {
                        t.ink3
                    })),
                )
                .clicked()
            {
                send = true;
            }
            let skip = if a.background {
                "Dismiss the questions without answering; Oak is told."
            } else {
                "Continue without answers; queued messages are sent."
            };
            if ui
                .button(RichText::new("Skip").color(t.ink2))
                .on_hover_text(skip)
                .clicked()
            {
                a.skipped = true;
            }
            let left = (0..a.questions.len()).filter(|&i| !a.answered(i)).count();
            let wait = if a.background {
                "the answers go to Oak when sent"
            } else {
                "messages queued until answers are sent or skipped"
            };
            let hint = if left > 0 {
                format!("{left} unanswered, {wait}")
            } else {
                wait.into()
            };
            caption(ui, &hint, t.ink3);
        });
    });
    send
}

/// A card the model's questions wait in for the user: `title` over what
/// `f` adds.
fn ask_card(ui: &mut Ui, t: &Theme, title: &str, f: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(t.panel)
        .corner_radius(crate::gravity::radius(t, 10.0))
        .stroke(Stroke::new(1.0, t.accent))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            caption(ui, title, t.accent);
            ui.add_space(4.0);
            f(ui);
        });
    ui.add_space(6.0);
}

/// Queued messages, dimmed, below the transcript. Hovering one shows edit
/// and remove buttons; the one being edited becomes a text box.
pub(crate) fn queue_view(
    ui: &mut Ui,
    t: &Theme,
    conv: &str,
    queued: &[agent::Queued],
    editing: &mut Option<Editing>,
) -> Option<QueueAction> {
    let mut action = None;
    for q in queued {
        if let Some(e) = editing.as_mut().filter(|e| e.conv == conv && e.id == q.id) {
            egui::Frame::new()
                .fill(t.panel)
                .corner_radius(crate::gravity::radius(t, 10.0))
                .stroke(Stroke::new(1.0, t.accent))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let id = Id::unique(("queue-edit", conv, q.id));
                    let enter = ui.memory(|m| m.has_focus(id))
                        && ui.input_mut(|i| {
                            !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter)
                        });
                    let resp = crate::text_menu::add(
                        ui,
                        TextEdit::multiline(&mut e.text)
                            .id(id)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)),
                    );
                    if std::mem::take(&mut e.focus) {
                        resp.request_focus();
                    }
                    let esc = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() || enter {
                            action = Some(QueueAction::Save);
                        }
                        if ui.button("Cancel").clicked() || esc {
                            action = Some(QueueAction::Cancel);
                        }
                    });
                });
            ui.add_space(4.0);
            continue;
        }
        let card = egui::Frame::new()
            .stroke(Stroke::new(1.0, t.line))
            .inner_margin(Margin {
                left: 12,
                right: 72,
                top: 10,
                bottom: 10,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !q.images.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for img in &q.images {
                            attachment_view(ui, t, img, 48.0);
                        }
                    });
                }
                if !q.text.trim().is_empty() {
                    ui.label(RichText::new(&q.text).color(t.ink3));
                }
                // Handed to Quick's running turn: its agent reads it at its next step.
                let state = if q.steered {
                    "sent to Quick, read at its next step"
                } else {
                    "queued"
                };
                ui.label(
                    RichText::new(state)
                        .small()
                        .color(t.ink3.gamma_multiply(0.7)),
                );
            });
        let rect = card.response.rect;
        if ui.rect_contains_pointer(rect) {
            let size = vec2(24.0, 24.0);
            let remove = Rect::from_min_size(
                egui::pos2(rect.right() - 8.0 - size.x, rect.top() + 8.0),
                size,
            );
            let edit = remove.translate(vec2(-size.x - 4.0, 0.0));
            if icon_button(
                ui,
                t,
                edit,
                Id::unique(("queue-pencil", conv, q.id)),
                "Edit",
                draw_pencil,
            ) {
                action = Some(QueueAction::Edit(q.id, q.text.clone()));
            }
            if icon_button(
                ui,
                t,
                remove,
                Id::unique(("queue-x", conv, q.id)),
                "Remove from queue",
                draw_x,
            ) {
                action = Some(QueueAction::Remove(q.id));
            }
        }
        ui.add_space(4.0);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_lines_pairs_what_an_edit_keeps() {
        use serde_json::json;
        let of = |old, new| diff_lines(old, new).iter().map(|(k, l)| format!("{}{l}", match k { None => ' ', Some(true) => '+', Some(false) => '-' })).collect::<Vec<_>>();
        assert_eq!(of("a\nb\nc", "a\nB\nc\nd"), [" a", "-b", "+B", " c", "+d"]);
        // A line kept between two changes stays kept.
        assert_eq!(of("x\nkeep\ny", "1\nkeep\n2"), ["-x", "+1", " keep", "-y", "+2"]);
        // Nothing written yet: all of it reads as removed.
        assert_eq!(of("a\nb", ""), ["-a", "-b"]);
        assert_eq!(edit_stats("EDIT", &json!({"old_string": "a\nb\nc", "new_string": "a\nB\nc\nd"}), None), Some((2, 1)));
        // The window follows the line being written.
        let old = (0..60).map(|i| format!("old {i}")).collect::<Vec<_>>().join("\n");
        let lines = diff_lines(&old, "new 0\nnew 1");
        let w = diff_window(&lines, true);
        assert_eq!(w.len(), PROGRESS_DIFF);
        assert!(w.contains(&(Some(true), "new 1")));
    }

    #[test]
    fn rows_say_what_a_tool_was_given() {
        use serde_json::json;
        let of = |name: &str, input: Value| tool_summary(name, &input);
        assert_eq!(of("WINDOW_LAUNCH", json!({"action": "launch", "program": "a.exe", "args": ["-x", "1"]})), "a.exe -x, 1");
        assert_eq!(of("WINDOW_SHOT", json!({"action": "shot"})), "the current window");
        assert_eq!(of("SOMETHING_NEW", json!({"_oak_x": 1, "action": "go", "path": "p", "n": 2})), "n: 2, path: p");
        assert_eq!(input_fields(&json!({"a": "x", "b": "", "c": "l1\nl2"}), &["a"]), "c:\nl1\nl2");
    }
    use crate::app_hover_test::{click, painted, rect_of, run_frame, test_ctx};

    /// The members' list under a coordinator's transcript: each row its
    /// height apart, working ones (with their spinners) too, its bot whole
    /// inside its card, and a click on a row asks for its conversation.
    #[test]
    fn member_rows_are_evenly_spaced_and_open_their_member() {
        use crate::agent::swarm::MemberState;
        let (ctx, t) = test_ctx(true, true);
        let row = |name: &str, state: MemberState| MemberRow { name: name.into(), conv: format!("conv-{name}"), task: "Its task.".into(), status: String::new(), state, done: false };
        let rows = [row("parser", MemberState::Waiting), row("quick", MemberState::Working), row("theme", MemberState::Working), row("verifier", MemberState::Waiting)];
        let (conv, live) = (Conversation::default(), Live::default());
        let mut time = 0.0;
        let mut frame = |events| run_frame(&ctx, vec2(800.0, 600.0), &mut time, 0.1, events, |ui| {
            transcript_status(ui, &t, &conv, &live, false, &rows, STATUS_ROOM);
        });
        let out = frame(vec![]);
        let shown = painted(&out);
        // (By their tasks' tops: the same text, so the same glyphs.)
        let tops: Vec<f32> = shown.iter().filter(|(s, _)| s == "Its task.").map(|(_, r)| r.top()).collect();
        assert_eq!(tops.len(), rows.len());
        let step = MEMBER_ROW_H + MEMBER_ROW_GAP;
        for w in tops.windows(2) {
            assert!((w[1] - w[0] - step).abs() < 0.6, "rows {tops:?} aren't {step} apart");
        }
        // The bots: images, each inside its card (not cut at its left).
        let bots: Vec<Rect> = out.shapes.iter().filter_map(|s| if let egui::Shape::Mesh(m) = &s.shape { (m.texture_id != egui::TextureId::default()).then(|| m.calc_bounds()) } else { None }).collect();
        assert_eq!(bots.len(), rows.len(), "one bot a row");
        for b in &bots {
            assert!(b.left() >= 8.0 && (b.width() - MEMBER_BOT).abs() < 1.0, "bot {b:?}");
        }
        // A click on quick's row asks for its conversation.
        let at = rect_of(&shown, "quick").center();
        frame(click(at, egui::PointerButton::Primary));
        let asked = ctx.data_mut(|d| d.remove_temp::<String>(Id::unique(OPEN_REQUEST)));
        assert_eq!(asked.as_deref(), Some("conv-quick"));
    }

    /// A Python call shows its code: its row says what the agent says the
    /// code does, else the code's first line.
    #[test]
    fn a_python_call_shows_its_code() {
        let code =
            serde_json::json!({"code": "# list the folder\n\nimport os\nprint(os.listdir('.'))"});
        assert_eq!(tool_summary("run_python_outpost_local", &code), "import os");
        assert_eq!(
            tool_summary(
                "run_python",
                &serde_json::json!({"code": "print(1)", "explanation": "Counting files"})
            ),
            "Counting files"
        );
        assert_eq!(python_line("# only a comment"), "# only a comment");
        assert!(is_python("run_python_outpost_local_with_write") && !is_command("run_python"));
    }

    /// A Quick snippet's own call isn't a row: the Oak calls it ran are.
    #[test]
    fn a_quiet_call_is_not_shown() {
        let mut quiet = serde_json::json!({"type": "tool_call", "id": "c1", "name": "run_python_outpost_local", "input": {}});
        quiet[crate::quick::QUIET_KEY] = serde_json::json!(true);
        let read = serde_json::json!({"type": "tool_call", "id": "c1_oak0", "name": "READ", "input": {"path": "a"}});
        let mut out = vec![];
        push_assistant(&mut out, &quiet, (0, 0), false, false);
        assert!(out.is_empty());
        push_assistant(&mut out, &read, (0, 1), false, false);
        assert!(matches!(out[..], [Item::Tool(b, _)] if b["name"] == "READ"));
    }

    #[test]
    fn working_tokens_include_saved_counts_and_streaming_estimates() {
        use serde_json::json;
        let thinking = json!({"text": "Already counted.", "_oak_out": 42});
        let saved_call = json!({"input": {"path": "already counted"}});
        let partial_call = json!({"_oak_partial": "abcdefghijklmno"});
        let mut run = vec![Item::Thinking(&thinking, (1, 0), false, None), Item::Tool(&saved_call, (1, 1))];
        assert_eq!(written(&run), (42, false));
        run.push(Item::Tool(&partial_call, (usize::MAX, 0)));
        assert_eq!(written(&run), (46, true));
    }

    /// The steps of a turn under way fold into one unit when they are
    /// closed; what the model says ends them, closed by itself, and is
    /// never inside.
    #[test]
    #[ignore]
    fn whole_app_steps_under_way_can_be_closed() {
        use serde_json::json;
        crate::workbench::set_on(true);
        let user = |s: &str| json!({"role": "user", "content": [{"type": "text", "text": s}]});
        let call = |id: &str| json!({"type": "tool_call", "id": id, "name": "READ", "input": {"path": "a"}});
        let result = |id: &str| json!({"role": "user", "content": [{"type": "tool_result", "call_id": id, "content": "x"}]});
        let text = json!({"type": "text", "text": "Looking."});
        let messages = vec![user("go"), json!({"role": "assistant", "content": [call("a")]}), result("a"), json!({"role": "assistant", "content": [text, call("b")]}), result("b")];
        let conv = Conversation { id: "unit-folds".into(), messages: messages.into(), ..Default::default() };
        let ctx = egui::Context::default();
        let split = |items: &[Item], results: &Results| {
            let folds = folds(&ctx, &conv.id, items, conv.messages.len(), true);
            let mut us = units(items);
            let mut sigs = us.iter().map(|u| unit_sig(&items[u.clone()], results)).collect();
            fold_units(&folds, items, results, &mut us, &mut sigs);
            assert_eq!(us.len(), sigs.len());
            (us, folds.into_iter().map(|f| (f.id, f.at, f.open, f.going)).collect::<Vec<_>>())
        };
        // Another call is being written: "go", a, "Looking.", then b and c.
        let mut live = Live::default();
        (live.busy, live.blocks) = (true, vec![call("c")]);
        let (items, _, results) = items_at(&conv, &live);
        assert_eq!((steps_end(&items, 1), steps_end(&items, 3)), (Some(2), None), "what came before its words is over");
        let (us, folds) = split(&items, &results);
        assert_eq!(us, [0..1, 1..2, 2..3, 3..5]);
        assert_eq!(folds.iter().map(|f| (f.1.clone(), f.2, f.3)).collect::<Vec<_>>(), [(3..5, true, true)]);
        ctx.data_mut(|d| d.insert_temp(folds[0].0, true));
        assert!(!split(&items, &results).1[0].2, "closed by the user");
        // It says something: those are over too.
        live.blocks = vec![json!({"type": "text", "text": "So far"})];
        let (items, _, results) = items_at(&conv, &live);
        let (us, folds) = split(&items, &results);
        assert_eq!((us, folds.len(), steps_end(&items, 3)), (vec![0..1, 1..2, 2..3, 3..4, 4..5], 0, Some(4)));
        crate::workbench::set_on(false);
    }

    /// Quick catching up on a fresh thread (what it said first, then its
    /// reads of the conversation's files) is one unit; what it does after
    /// is not in it.
    #[test]
    fn quick_catching_up_is_one_unit() {
        let read = |id: &str, n: u32| serde_json::json!({"type": "tool_call", "id": id, "name": "file_read", "input": {"path": format!("workspace/attached_files/quick-conversation-th1-5-{n}.md")}});
        let (r1, r2) = (read("r1", 1), read("r2", 2));
        let after = serde_json::json!({"type": "tool_call", "id": "e1", "name": "EXECUTE", "input": {"command": "ls"}});
        let items = vec![
            Item::Text("Reading the files first.", (3, 0), None, None, None, false),
            Item::Tool(&r1, (3, 1)),
            Item::Tool(&r2, (3, 2)),
            Item::Tool(&after, (3, 3)),
        ];
        assert_eq!(units(&items), vec![0..3, 3..4]);
        // Text from another message before it isn't Quick's catching up.
        let items = vec![Item::Text("Done.", (1, 0), None, None, None, true), Item::Tool(&r1, (3, 1))];
        assert_eq!(units(&items), vec![0..1, 1..2]);
        assert_eq!(catch_up_end(&items, 1), Some(2));
    }

    /// AWS Quick's tools take the colors of OAK's that do the same work, and
    /// their rows say what they work on.
    #[test]
    fn quicks_tools_look_like_oaks() {
        assert_eq!(tool_color("file_read"), tool_color("READ"));
        assert_eq!(
            tool_color("run_python_outpost_local_with_write"),
            tool_color("EXECUTE")
        );
        assert_eq!(tool_color("web_search"), tool_color("SEARCH"));
        assert_eq!(tool_color("url_fetch"), tool_color("FETCH"));
        assert_eq!(tool_color("ripgrep"), tool_color("Grep"));
        assert_eq!(tool_color("kg_search"), tool_color("NOTE_NEW"));
        assert_eq!(
            tool_color("DESKTOP-VE88UPH_folder_list"),
            tool_color("READ")
        );
        assert_eq!(tool_color("no_such_tool"), hex(0xb0b8c1));
        assert_eq!(
            tool_summary(
                "file_read",
                &serde_json::json!({"path": "/outposts/DESKTOP-1/C:/Users/x/a.rs"})
            ),
            "C:/Users/x/a.rs"
        );
        assert_eq!(
            tool_summary(
                "folder_list",
                &serde_json::json!({"path": "/outposts/backend/app"})
            ),
            "/app"
        );
        assert_eq!(
            tool_summary("web_search", &serde_json::json!({"query": "egui"})),
            "egui"
        );
        assert_eq!(
            tool_summary("ripgrep", &serde_json::json!({"patterns": ["a", "b"]})),
            "a | b"
        );
    }

    /// A reply's widgets (its copy bar, text, menu) are its conversation's
    /// own: a side chat's copy of a reply never shares them with its source.
    #[test]
    fn reply_ids_belong_to_their_conversation() {
        let key = (3, 1);
        let source = for_conversation("source", || key_id("reply-bar", key));
        assert_ne!(
            source,
            for_conversation("side", || key_id("reply-bar", key))
        );
        assert_eq!(
            source,
            for_conversation("source", || key_id("reply-bar", key))
        );
        assert_ne!(
            source,
            key_id("reply-bar", key),
            "the conversation is let go after drawing"
        );
    }

    /// Long tool outputs are cut after a whole line, counting the lines left.
    #[test]
    fn long_outputs_cut_at_a_line() {
        let short = "a\nb";
        assert_eq!(cut_output(short), (short.to_string(), 0));
        let line = "x".repeat(99);
        let text: String = (0..100).map(|_| format!("{line}\n")).collect();
        let (out, more) = cut_output(&text);
        assert_eq!((out.lines().count(), more), (60, 40));
        assert!(out.lines().all(|l| l == line));
        // One huge line: cut where it must be, the rest counts as a line.
        let (out, more) = cut_output(&"y".repeat(OUTPUT_SHOWN + 5));
        assert_eq!((out.len(), more), (OUTPUT_SHOWN, 1));
    }

    /// A tool row's name and summary (in fonts of different heights) keep
    /// their places relative to each other wherever the row lands, to a
    /// fraction of a pixel: they don't jiggle as rows above open and close.
    #[test]
    fn tool_row_text_keeps_its_line() {
        let (ctx, t) = test_ctx(true, false);
        let b = serde_json::json!({"type": "tool_use", "id": "c1", "name": "EXECUTE", "input": {"command": "ls -la", "timeout": 5}});
        let results = Results::default();
        let mut gaps = std::collections::BTreeSet::new();
        let ppp = 1.25;
        ctx.set_pixels_per_point(ppp);
        let mut time = 0.0;
        for i in 0..12 {
            let out = run_frame(
                &ctx,
                vec2(700.0, 200.0),
                &mut time,
                1.0 / 60.0,
                vec![],
                |ui| {
                    ui.add_space(10.0 + i as f32 * 0.37);
                    tool_row(ui, &t, &b, &results, 60.0);
                },
            );
            // Where the tessellator puts each text: on whole pixels.
            let tops: Vec<f32> = out
                .shapes
                .iter()
                .filter_map(|s| {
                    if let egui::Shape::Text(x) = &s.shape {
                        Some((x.pos.y * ppp).round() / ppp + x.galley.rows[0].pos.y)
                    } else {
                        None
                    }
                })
                .collect();
            assert!(tops.len() >= 2, "{tops:?}");
            gaps.insert(((tops[1] - tops[0]) * 1000.0).round() as i32);
        }
        assert_eq!(gaps.len(), 1, "name and summary moved apart: {gaps:?}");
    }

    /// A WRITE streaming in: its fields as far as they came, the last one
    /// cut off, escapes decoded; other values skipped.
    #[test]
    fn partial_tool_input() {
        let p = partial_input(
            r#"{"path": "src/a.rs", "n": [1, {"x": "}"}], "content": "fn main() {\n    println!(\"h\u00e9"#,
        );
        assert_eq!(p["path"], "src/a.rs");
        assert_eq!(p["content"], "fn main() {\n    println!(\"hé");
        assert!(p.get("n").is_none());
        assert!(partial_input(r#"{"pa"#).is_empty());
        assert_eq!(
            partial_input(r#"{"content": "a\ud83d\ude00b"}"#)["content"],
            "a😀b"
        );
        assert_eq!(
            partial_input(r#"{"content": "half \u00"#)["content"],
            "half "
        );
    }

    /// A kit's tool streaming in through LOAD: its `input` read as far as
    /// it came, so the row is named as that tool from its action on, with
    /// its summary streaming; a LOAD that loads a kit stays LOAD.
    #[test]
    fn a_call_through_load_streams_as_its_tool() {
        let p = partial_input(
            r#"{"name": "AGENT", "input": {"action": "send", "id": 3, "message": "Work from 900e"#,
        );
        assert_eq!(
            Value::Object(p),
            serde_json::json!({"name": "AGENT", "input": {"action": "send", "id": 3, "message": "Work from 900e"}})
        );
        assert_eq!(
            Value::Object(partial_input(r#"{"id": 31"#)),
            serde_json::json!({}),
            "a number still coming"
        );
        assert_eq!(
            Value::Object(partial_input(
                r#"{"a": -1.5,"b":true , "c": null, "d": false}"#
            )),
            serde_json::json!({"a": -1.5, "b": true, "d": false})
        );
        let p =
            partial_input(r#"{"input": {"a": {"b": "c"}, "d": "e"}, "name": "BROWSER", "f": "g"}"#);
        assert_eq!(
            Value::Object(p),
            serde_json::json!({"input": {"a": {"b": "c"}, "d": "e"}, "name": "BROWSER", "f": "g"})
        );
        let streaming = |raw: &str| serde_json::json!({"type": "tool_call", "id": "a", "name": "LOAD", "input": {}, "_oak_partial": raw});
        assert_eq!(
            shown(&streaming(
                r#"{"name": "AGENT", "input": {"action": "send", "message": "Wo"#
            )),
            "AGENT send"
        );
        assert_eq!(shown(&streaming(r#"{"name": "AGENT"#)), "LOAD");
        assert_eq!(shown(&streaming(r#"{"name": "AGENT"}"#)), "LOAD");
        assert_eq!(
            tool_summary("LOAD", &serde_json::json!({"name": "BROWSER"})),
            "BROWSER",
            "a LOAD names the kit it loads"
        );
        let load = Value::Object(partial_input(
            r#"{"name": "AGENT", "input": {"action": "send", "message": "Work"#,
        ));
        let (name, input) = tools::canonical_cow("LOAD", &load);
        assert_eq!(
            tool_summary(&name, &input),
            tool_summary("AGENT_SEND", &serde_json::json!({"message": "Work"}))
        );
        assert!(tool_summary(&name, &input).contains("Work"));
    }
}
