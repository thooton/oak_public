//! One Oak window per data folder (`store::dir`). A second Oak on the same
//! folder would read every conversation, take up the first one's running
//! tasks by their process IDs, resume the same conversations, and on closing
//! stop those tasks (or detach them from the first Oak). So the window's Oak
//! holds a lock on `oak.lock` there for as long as it runs (`acquire`); one
//! started while it is held asks the running Oak to come to the front (by
//! touching `oak.raise`, which `watch` looks at) and leaves, unless it was
//! started from inside Oak (`INSIDE_VAR`: an agent's command running `oak`
//! or `cargo run`), which is only told why on stderr and leaves with code 1.
//! Another data folder (`OAK_DIR`) is another lock, so a scratch Oak runs
//! beside the user's. The lock goes with the process (the OS drops it even
//! on a crash), and is let go first (`release`) when Oak starts itself again
//! as it closes (an update, a lost GPU device).

use std::fs::File;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// The held lock (none when it couldn't be made, or once let go).
static LOCK: Mutex<Option<File>> = Mutex::new(None);

/// Set on the Oak holding the lock (its process ID), so what it starts has
/// it: an Oak started with it was started from inside Oak.
pub(crate) const INSIDE_VAR: &str = "OAK_INSTANCE";

fn lock_path() -> PathBuf {
    crate::store::dir().join("oak.lock")
}

fn raise_path() -> PathBuf {
    crate::store::dir().join("oak.raise")
}

/// Before anything of Oak's runs: takes the data folder's lock, or, when
/// another Oak has it, hands over to that one and exits. Should the lock
/// file not open (a read-only folder) or locks not work there (some network
/// file systems), Oak runs without one.
pub(crate) fn acquire() {
    let Ok(file) = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(lock_path()) else { return };
    match file.try_lock() {
        Ok(()) => {
            *LOCK.lock().unwrap() = Some(file);
            // Everything Oak starts (the agents' commands in every mode, MCP
            // servers, browsers) inherits it.
            // SAFETY: no other thread runs yet (`main` calls this first).
            unsafe { std::env::set_var(INSIDE_VAR, std::process::id().to_string()) };
        }
        Err(std::fs::TryLockError::WouldBlock) => already_running(),
        Err(std::fs::TryLockError::Error(_)) => {}
    }
}

/// Another Oak has this data folder: brings it to the front, or, for a
/// command Oak ran, says why not to start; then exits.
fn already_running() -> ! {
    let dir = crate::store::dir();
    if std::env::var_os(INSIDE_VAR).is_some() {
        eprintln!(
            "oak: Oak is already running on the data folder {} (this command was started by it), so this Oak doesn't start: it would take over that Oak's conversations and tasks. To run another Oak, give it a folder of its own: OAK_DIR=<a scratch folder> oak",
            dir.display()
        );
        std::process::exit(1);
    }
    let _ = std::fs::write(raise_path(), std::process::id().to_string());
    eprintln!("oak: Oak is already running on {}: brought it to the front.", dir.display());
    std::process::exit(0);
}

/// Lets go of the lock, for the Oak about to start in this one's place.
pub(crate) fn release() {
    if let Some(file) = LOCK.lock().unwrap().take() {
        let _ = file.unlock();
    }
}

/// While the window is up: comes to the front when another Oak started on
/// the same folder asks (`already_running`).
pub(crate) fn watch(ctx: &eframe::egui::Context) {
    let ctx = ctx.clone();
    let modified = || std::fs::metadata(raise_path()).and_then(|m| m.modified()).ok();
    let mut seen: Option<SystemTime> = modified();
    let _ = std::thread::Builder::new().name("oak:raise".into()).spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(400));
            let now = modified();
            if now.is_some() && now != seen {
                seen = now;
                use eframe::egui::{UserAttentionType, ViewportCommand};
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
                // Where focus can't be taken (Wayland), the taskbar says so.
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
                ctx.request_repaint();
            }
        }
    });
}
