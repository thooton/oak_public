//! Forks: a conversation copied into a new one of its own, with its own tab
//! and Home row. It carries the durable context with it (the transcript, the
//! summary in force, notes, the prefix as sent and the session memory), but
//! no running work: no tasks, subagents, goal, heartbeats, meters, inbox,
//! seat, swarm (nor the SWARM kit) or usage totals. Forking from a message copies the conversation up
//! to just before it (what Revert to before this goes back to), to take it
//! another way; the source keeps its own transcript, and the fork waits for
//! the user.
//!
//! The fork has a scratchpad of its own, and its prefix's pin is let go, so
//! its first request renders the system prompt for it (naming its own
//! scratchpad) rather than sending the one the source sent. Files in the
//! working folder are shared, as a side chat's are; the pictures in its
//! transcript are the same blobs, which are never deleted. Nothing links a
//! fork to its source: deleting either leaves the other.

use super::*;

use oak_agent::fork_conv::{copy_fork as copy, finish_fork as finish};

/// A fork or side chat made off the window thread, for it to open.
pub(crate) enum Made {
    Fork(Conversation),
    Side(Conversation),
}

static MADE: std::sync::Mutex<Vec<Made>> = std::sync::Mutex::new(vec![]);

/// The sources whose side chat is being made, so a second click makes none.
static MAKING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Runs `f` off the window thread: copying, mending and saving a long
/// conversation takes a while, and the window must keep drawing meanwhile.
/// (Tests run it at once, so what they open is there when the call returns.)
fn off_thread(f: impl FnOnce() + Send + 'static) {
    if cfg!(test) {
        f();
    } else {
        std::thread::spawn(f);
    }
}

/// Copies conversation `source` (`copy`, and its messages as a snapshot:
/// its lock is held for those alone, not to read its file), then, with no
/// lock held, reads the messages, finishes the copy (`finish`), copies the
/// source's REPL for Code Mode, saves it, and hands it to the window
/// (`App::open_made`). If any of that panics, the source's lock is taken
/// back, its side chat can be asked for again, and the user is told
/// (`what`: "fork" or "side chat") (`a_fork_that_panics_says_so_and_can_be_tried_again`).
pub(crate) fn make(
    conv: std::sync::Arc<store::Shared>,
    source: String,
    what: &'static str,
    ctx: &egui::Context,
    copy: impl FnOnce(&Conversation) -> Conversation + Send + 'static,
    finish: impl FnOnce(Conversation) -> Option<Made> + Send + 'static,
) {
    let ctx = ctx.clone();
    // (Its pictures stay if the source is deleted before the copy is saved.)
    let pictures = crate::blobs::hold();
    off_thread(move || {
        let _pictures = pictures;
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (mut copied, messages) = {
                let s = conv.lock().unwrap_or_else(|e| e.into_inner());
                (copy(&s), s.messages.snapshot())
            };
            copied.messages = messages.read();
            let made = finish(copied);
            if let Some(Made::Fork(c) | Made::Side(c)) = &made {
                if c.code_mode {
                    // Its REPL starts with the source's variables.
                    crate::code_mode::copy_snapshot(&source, &c.id);
                }
                c.save();
            }
            made
        }));
        let unmark = || {
            MAKING.lock().unwrap_or_else(|e| e.into_inner()).remove(&source);
        };
        match made {
            Ok(Some(m)) => MADE.lock().unwrap_or_else(|e| e.into_inner()).push(m),
            // (The source changed since the user asked: nothing is made.)
            Ok(None) => unmark(),
            Err(panic) => {
                conv.clear_poison();
                unmark();
                let why = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panic.downcast_ref::<&str>().copied())
                    .unwrap_or("it stopped unexpectedly");
                eprintln!("oak: making a {what} failed: {why}");
                crate::view::toast(crate::view::Tone::Bad, &format!("Couldn't make the {what}: {why}"));
            }
        }
        ctx.request_repaint();
    });
}

/// Whether `source`'s side chat is being made (`App::open_side_chat`); else
/// it is marked as being made, and false.
pub(crate) fn making_side_chat(source: &str) -> bool {
    !MAKING.lock().unwrap_or_else(|e| e.into_inner()).insert(source.to_string())
}

#[oak_macros::by_module]
impl App {
    /// Forks conversation `source` and shows the fork, once it is made (off
    /// the window thread, `make`): from just before `at`, or at its end. What
    /// the source is doing carries on there alone. Gives the fork's id; none
    /// is made when the source changed since.
    pub(crate) fn fork_conversation(
        &mut self,
        source: &str,
        at: Option<agent::RevertTo>,
        ctx: &egui::Context,
    ) -> Option<String> {
        let now = api::now_ms();
        let id = format!("fork-{now}-{:016x}", rand::random::<u64>());
        let conv = self.sessions.get(source)?.conv.clone();
        if let Some(why) = agent::peer::no_copy(&conv.lock().unwrap()) {
            crate::view::toast(crate::view::Tone::Bad, &why);
            return None;
        }
        let fork_id = id.clone();
        make(conv, source.to_string(), "fork", ctx, move |s| copy(s, fork_id, now), move |c| finish(c, at).map(Made::Fork));
        self.open_made(ctx);
        Some(id)
    }

    /// Opens the forks and side chats made since the last frame (`make`).
    pub(crate) fn open_made(&mut self, ctx: &egui::Context) {
        let made = std::mem::take(&mut *MADE.lock().unwrap_or_else(|e| e.into_inner()));
        for m in made {
            match m {
                Made::Fork(c) => {
                    let id = c.id.clone();
                    self.sessions.insert(id.clone(), Session::start(c, ctx.clone()));
                    self.open(id);
                }
                Made::Side(c) => {
                    let (id, source) = (c.id.clone(), c.side_chat_of.clone().unwrap_or_default());
                    MAKING.lock().unwrap_or_else(|e| e.into_inner()).remove(&source);
                    self.sessions.insert(id.clone(), Session::start(c, ctx.clone()));
                    self.show_side_chat(id);
                }
            }
        }
    }
}
