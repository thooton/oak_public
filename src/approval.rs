//! The user's permission for the model to use something of theirs: one of
//! their own windows or desktop monitors (WINDOW action=attach) or one of
//! their browser's tabs (BROWSER action=attach). A tool call asks (`ask`,
//! blocking its thread) and the conversation's transcript shows a card at
//! its end (`view`, drawn by `chat_view.rs`) listing what the model may have,
//! the model's reason and its suggestion picked; the user picks one and
//! allows it (once, or for the rest of this session), or declines. A global
//! toggle in Settings (`auto_approve`) can also approve future attachments
//! automatically; for a conversation another computer started here, that
//! computer's toggle does too (`allow_from_peer`).

use crate::theme::Theme;
use eframe::egui::{self, Button, Margin, RichText, Stroke, Ui};
use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

switch!(AUTO_APPROVE, auto_approve, set_auto_approve, false);

/// Conversations where the user clicked "Always allow (this session)".
static SESSION_ALLOWED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// Conversations run here for a connected computer whose own Settings
/// auto-approve attachments (`agent::peer`).
static PEER_ALLOWED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// Whether `conv` automatically approves attachment requests (globally via
/// Settings, here or on the computer that started it, or for this session via
/// the approval card).
pub fn is_auto_approved(conv: &str) -> bool {
    auto_approve() || SESSION_ALLOWED.lock().unwrap().contains(conv) || PEER_ALLOWED.lock().unwrap().contains(conv)
}

/// Whether the computer that started `conv` here auto-approves attachments.
pub(crate) fn allow_from_peer(conv: &str, on: bool) {
    let mut all = PEER_ALLOWED.lock().unwrap();
    if !on {
        all.remove(conv);
    } else if !all.contains(conv) {
        all.insert(conv.to_string());
    }
}

/// Automatically approve future attachments for conversation `conv`.
pub fn allow_session(conv: &str) {
    SESSION_ALLOWED.lock().unwrap().insert(conv.to_string());
}

/// Cleans up per-session approval state when conversation `conv` ends.
pub fn end(conv: &str) {
    SESSION_ALLOWED.lock().unwrap().remove(conv);
    allow_from_peer(conv, false);
    cancel(conv);
}

/// One thing the user may let the model have.
#[derive(Clone)]
pub struct Choice {
    pub label: String,
    /// A second, dimmer line (a tab's address, a window's program).
    pub detail: String,
}

struct Request {
    id: u64,
    /// What is asked for ("one of your windows").
    what: String,
    /// The model's reason, in its words.
    why: String,
    choices: Vec<Choice>,
    picked: Option<usize>,
    /// Some(Some(i)): allowed choice i; Some(None): declined.
    answer: Option<Option<usize>>,
}

/// Each conversation's request waiting for the user (one at a time).
static PENDING: LazyLock<Mutex<HashMap<String, Request>>> = LazyLock::new(Mutex::default);
/// Told when a request is answered or withdrawn, so `ask` waits instead of polling.
static CHANGED: Condvar = Condvar::new();

/// How long a request waits for the user.
const WAIT: Duration = Duration::from_secs(15 * 60);

fn repaint() {
    if let Some(ctx) = crate::plugins::context() {
        ctx.request_repaint();
    }
}

/// Asks the user to let conversation `conv`'s model use one of `choices`
/// (`what`, for `why`; `suggested` picked first). The choice allowed, or
/// why not.
pub fn ask(conv: &str, what: &str, why: &str, choices: Vec<Choice>, suggested: Option<usize>) -> Result<usize, String> {
    if choices.is_empty() {
        return Err(format!("There is nothing to offer: the user has no {what} open."));
    }
    if is_auto_approved(conv) {
        if let Some(i) = suggested.filter(|&i| i < choices.len()) {
            return Ok(i);
        }
        if choices.len() == 1 {
            return Ok(0);
        }
    }
    let id = rand::random::<u64>();
    {
        let mut p = PENDING.lock().unwrap();
        if p.contains_key(conv) {
            return Err("Another request is waiting for the user's answer.".into());
        }
        let picked = suggested.filter(|&i| i < choices.len());
        p.insert(conv.to_string(), Request { id, what: what.to_string(), why: why.trim().to_string(), choices, picked, answer: None });
    }
    repaint();
    let deadline = Instant::now() + WAIT;
    let mut p = PENDING.lock().unwrap();
    loop {
        let Some(r) = p.get(conv).filter(|r| r.id == id) else {
            return Err("The request was withdrawn.".into());
        };
        if let Some(a) = r.answer {
            p.remove(conv);
            drop(p);
            repaint();
            return a.ok_or_else(|| "The user declined.".to_string());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            p.remove(conv);
            drop(p);
            repaint();
            return Err("The user didn't answer within 15 minutes.".into());
        }
        p = CHANGED.wait_timeout(p, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// Withdraws conversation `conv`'s waiting request (its call was abandoned).
pub fn cancel(conv: &str) {
    if PENDING.lock().unwrap().remove(conv).is_some() {
        CHANGED.notify_all();
        repaint();
    }
}

/// Whether conversation `conv` has a request waiting.
pub fn waiting(conv: &str) -> bool {
    PENDING.lock().unwrap().contains_key(conv)
}

/// Conversation `conv`'s waiting request, for a phone to show.
pub(crate) fn pending(conv: &str) -> Option<serde_json::Value> {
    let p = PENDING.lock().unwrap();
    let r = p.get(conv).filter(|r| r.answer.is_none())?;
    Some(serde_json::json!({"what": r.what, "why": r.why, "picked": r.picked, "choices": r.choices.iter().map(|c| [&c.label, &c.detail]).collect::<Vec<_>>()}))
}

/// Answers it from a phone: the choice allowed (None: declined), and from
/// now on for this conversation (`always`). False when nothing waits.
pub(crate) fn answer(conv: &str, choice: Option<usize>, always: bool) -> bool {
    let mut p = PENDING.lock().unwrap();
    let Some(r) = p.get_mut(conv).filter(|r| r.answer.is_none() && choice.is_none_or(|i| i < r.choices.len())) else { return false };
    r.answer = Some(choice);
    drop(p);
    CHANGED.notify_all();
    if always && choice.is_some() {
        allow_session(conv);
    }
    true
}

/// Conversation `conv`'s waiting request, as a card to answer.
pub(crate) fn view(ui: &mut Ui, t: &Theme, conv: &str) {
    let mut p = PENDING.lock().unwrap();
    let Some(r) = p.get_mut(conv) else { return };
    if r.answer.is_some() {
        return;
    }
    ui.add_space(6.0);
    egui::Frame::new().fill(t.panel).stroke(Stroke::new(1.0, t.accent)).inner_margin(Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Permission").size(11.5).color(t.accent));
        ui.add_space(4.0);
        ui.label(RichText::new(format!("The agent asks to use {}.", r.what)).strong().color(t.ink));
        if !r.why.is_empty() {
            ui.label(RichText::new(format!("\u{201c}{}\u{201d}", r.why)).color(t.ink2));
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(260.0).id_salt(("approval", r.id)).show(ui, |ui| {
            for (i, c) in r.choices.iter().enumerate() {
                let on = r.picked == Some(i);
                let text = if c.detail.is_empty() { c.label.clone() } else { format!("{}  ({})", c.label, c.detail) };
                if ui.radio(on, RichText::new(text).color(if on { t.ink } else { t.ink2 })).clicked() {
                    r.picked = Some(i);
                }
            }
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            let ready = r.picked.is_some();
            let allow = ui
                .add_enabled(ready, Button::new(RichText::new("Allow").color(if ready { t.accent } else { t.ink3 })))
                .on_hover_text("Let the agent see and use the one picked, until it lets go or the conversation ends");
            if allow.clicked() {
                r.answer = Some(r.picked);
            }
            let allow_session_btn = ui
                .add_enabled(ready, Button::new(RichText::new("Always allow (this session)").color(if ready { t.ink } else { t.ink3 })))
                .on_hover_text("Allow this and automatically approve future window, desktop, and browser tab attachments in this conversation");
            if allow_session_btn.clicked() {
                allow_session(conv);
                r.answer = Some(r.picked);
            }
            if ui.button(RichText::new("Decline").color(t.ink2)).clicked() {
                r.answer = Some(None);
            }
            ui.label(RichText::new("or enable globally in Settings").size(11.5).color(t.ink3));
        });
    });
    ui.add_space(6.0);
    if r.answer.is_some() {
        CHANGED.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_answers_a_request() {
        let choices = vec![Choice { label: "a".into(), detail: String::new() }, Choice { label: "b".into(), detail: "x".into() }];
        let c = choices.clone();
        let h = std::thread::spawn(move || ask("appr-test", "a thing", "because", c, Some(1)));
        while !waiting("appr-test") {
            std::thread::sleep(Duration::from_millis(10));
        }
        {
            let mut p = PENDING.lock().unwrap();
            let r = p.get_mut("appr-test").unwrap();
            assert_eq!(r.picked, Some(1));
        }
        assert!(answer("appr-test", Some(0), false));
        assert_eq!(h.join().unwrap(), Ok(0));
        let h = std::thread::spawn(move || ask("appr-test", "a thing", "", choices, None));
        while !waiting("appr-test") {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(answer("appr-test", None, false));
        assert_eq!(h.join().unwrap(), Err("The user declined.".into()));
        assert!(ask("appr-test", "a thing", "", vec![], None).is_err());

        // Session auto-approve skips prompting when a choice is suggested or lone.
        let choices = vec![Choice { label: "a".into(), detail: String::new() }, Choice { label: "b".into(), detail: "x".into() }];
        allow_session("appr-auto-test");
        assert!(is_auto_approved("appr-auto-test"));
        assert_eq!(ask("appr-auto-test", "a thing", "why", choices.clone(), Some(1)), Ok(1));
        assert_eq!(ask("appr-auto-test", "a thing", "why", vec![choices[0].clone()], None), Ok(0));
        end("appr-auto-test");
        assert!(!is_auto_approved("appr-auto-test"));
    }
}
