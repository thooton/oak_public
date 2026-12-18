//! Sessions' scratchpads on disk (`.oak/tmp/tempN` in each working folder,
//! `agent::prompt::scratchpad`): how much they hold, clearing one, and
//! clearing those of sessions idle longer than a set age (Settings).
//!
//! A scratchpad's age is the later of its session's last message and the
//! newest file in it, so one a background task still writes to stays. A
//! `tempN` folder no conversation claims (its conversation was deleted) goes
//! by its files alone. Clearing empties the folder; the session makes it
//! again with its next request.
//!
//! Sizes are measured by the parallel scanner (`disksize::measure_many`,
//! one pool for every pad of a scan). Clearing deletes files in parallel and
//! publishes its progress through `clearing()` for Settings and Home.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// The ages Settings offers (seconds; 0: never).
pub const AGES: [(u64, &str); 6] = [
    (0, "Never"),
    (3_600, "1 hour"),
    (12 * 3_600, "12 hours"),
    (86_400, "1 day"),
    (7 * 86_400, "7 days"),
    (30 * 86_400, "1 month"),
];

/// A size as Settings and the conversation menu show it.
pub fn fmt_bytes(n: u64) -> String {
    match n {
        0 => "empty".into(),
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n => crate::transcript::size_text(n),
    }
}

/// A `tempN` folder: where it is, the conversations it belongs to (a side
/// chat shares its source's, `side_chat::fork`), what it holds, and when it
/// last changed (ms since 1970).
#[derive(Clone, Debug)]
pub struct Pad {
    pub dir: PathBuf,
    pub owners: Vec<String>,
    pub bytes: u64,
    pub last_ms: i64,
    /// One of its sessions is at work, or has a background task running: never
    /// cleared on its own.
    pub in_use: bool,
}

/// The last scan of every scratchpad.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub pads: Vec<Pad>,
    pub at: Option<Instant>,
}

impl Scan {
    pub fn bytes(&self) -> u64 {
        self.pads.iter().map(|p| p.bytes).sum()
    }

    /// Bytes in conversation `id`'s scratchpad, as last scanned.
    pub fn of(&self, id: &str) -> Option<u64> {
        self.pads.iter().find(|p| p.owners.iter().any(|o| o == id)).map(|p| p.bytes)
    }
}

/// How far a scratchpad clear running now has got. `current` is the folder
/// being emptied; `conversation` is set when one conversation's pad was
/// asked for (`clear_conversation`) and None for an automatic clear.
#[derive(Clone, Debug, Default)]
pub struct ClearStatus {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
    pub done_pads: usize,
    pub total_pads: usize,
    pub current: String,
    pub conversation: Option<String>,
}

impl ClearStatus {
    /// Whole percent done: by bytes when known, else files, else pads.
    pub fn percent(&self) -> Option<u64> {
        let pct = |done: u64, total: u64| done.min(total).saturating_mul(100).checked_div(total);
        pct(self.done_bytes, self.total_bytes)
            .or_else(|| pct(self.done_files, self.total_files))
            .or_else(|| pct(self.done_pads as u64, self.total_pads as u64))
    }
}

static SCAN: Mutex<Scan> = Mutex::new(Scan { pads: vec![], at: None });
static SCANNING: AtomicBool = AtomicBool::new(false);
/// The UI context of the last scan, so a rescan started off the window
/// (after clearing) repaints when its result is in.
static LAST_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);
/// The age past which scratchpads are cleared (seconds; 0: never).
static AUTO: AtomicU64 = AtomicU64::new(0);
/// The clear running now, if any (Settings and Home show it).
static CLEARING: Mutex<Option<ClearStatus>> = Mutex::new(None);
/// One clear at a time; another waits on its own thread.
static CLEAR_LOCK: Mutex<()> = Mutex::new(());

/// A session's scratchpad as the scan sees it: its conversation, folder,
/// `tempN`, last message, and whether it is in use.
pub struct Owner {
    pub id: String,
    pub folder: PathBuf,
    pub scratch: String,
    pub last_ms: i64,
    pub in_use: bool,
}

/// The clear running now, if any.
pub fn clearing() -> Option<ClearStatus> {
    CLEARING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Clears the published progress however the clear ends (also on panic).
struct ClearGuard;

impl Drop for ClearGuard {
    fn drop(&mut self) {
        *CLEARING.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// The last scan (scanning again in the background when it is older than
/// `stale`, or there is none).
pub fn scan(stale: Duration, ctx: &eframe::egui::Context) -> Scan {
    *LAST_CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
    let s = SCAN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if s.at.is_none_or(|at| at.elapsed() > stale) {
        rescan(Some(ctx.clone()));
    }
    s
}

/// Scans every scratchpad again in the background (one scan at a time).
pub fn rescan(ctx: Option<eframe::egui::Context>) {
    if SCANNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let ctx = ctx.or_else(|| LAST_CTX.lock().unwrap_or_else(|e| e.into_inner()).clone());
    std::thread::spawn(move || {
        let pads = pads(&crate::agent::scratch_owners());
        *SCAN.lock().unwrap_or_else(|e| e.into_inner()) = Scan { pads, at: Some(Instant::now()) };
        SCANNING.store(false, Ordering::SeqCst);
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    });
}

/// Every `tempN` folder in the working folders of `owners`, with what it
/// holds. The pads are measured together in one pool of workers.
pub fn pads(owners: &[Owner]) -> Vec<Pad> {
    let mut by_dir: HashMap<PathBuf, Vec<&Owner>> = HashMap::new();
    let mut roots: Vec<PathBuf> = vec![];
    for o in owners {
        let root = o.folder.join(crate::agent::SCRATCH_ROOT);
        if !o.scratch.is_empty() {
            // After a CD the name is the pad's full path, in the folder before.
            let dir = root.join(&o.scratch);
            if let Some(parent) = dir.parent().filter(|p| *p != root && !roots.iter().any(|r| r == p)) {
                roots.push(parent.to_path_buf());
            }
            by_dir.entry(dir).or_default().push(o);
        }
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    let mut out = vec![];
    let mut dirs = vec![];
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        for e in entries.flatten() {
            let name = e.file_name();
            let is_pad = name.to_str().and_then(|n| n.strip_prefix("temp")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            // Folders only, never through a link.
            if !is_pad || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let dir = e.path();
            let owners = by_dir.get(&dir).map_or(&[][..], |o| o.as_slice());
            dirs.push(dir.clone());
            out.push(Pad {
                dir,
                bytes: 0,
                last_ms: owners.iter().map(|o| o.last_ms).fold(0, i64::max),
                owners: owners.iter().map(|o| o.id.clone()).collect(),
                in_use: owners.iter().any(|o| o.in_use),
            });
        }
    }
    let measures = crate::disksize::measure_many(&dirs);
    for (pad, m) in out.iter_mut().zip(measures) {
        pad.bytes = m.bytes;
        pad.last_ms = pad.last_ms.max(m.newest_ms);
    }
    out
}

/// Empties a scratchpad (the folder itself stays). Returns the bytes freed;
/// what couldn't be removed (a file open in a running program) stays.
#[cfg_attr(not(test), allow(dead_code))]
pub fn clear(dir: &Path) -> u64 {
    let dir = dir.to_path_buf();
    let _lock = CLEAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_pads(&[dir], None)
}

/// Empties conversation `id`'s scratchpad. Returns the bytes freed.
pub fn clear_conversation(id: &str) -> u64 {
    let owners = crate::agent::scratch_owners();
    let Some(o) = owners.iter().find(|o| o.id == id && !o.scratch.is_empty()) else { return 0 };
    let dir = o.folder.join(crate::agent::SCRATCH_ROOT).join(&o.scratch);
    let freed = {
        let _lock = CLEAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_pads(&[dir], Some(id.to_string()))
    };
    rescan(None);
    freed
}

/// The scratchpads to clear at `now` (ms) for `age` (seconds): idle that
/// long, not in use.
pub fn due(pads: &[Pad], age: u64, now: i64) -> Vec<&Pad> {
    if age == 0 {
        return vec![];
    }
    pads.iter().filter(|p| !p.in_use && p.bytes > 0 && now - p.last_ms > age as i64 * 1000).collect()
}

/// Sets the age past which scratchpads are cleared (seconds; 0: never),
/// and starts the clearing (once): soon after Oak starts, then every ten
/// minutes.
pub fn set_auto(age: u64) {
    AUTO.store(age, Ordering::Relaxed);
    static STARTED: std::sync::Once = std::sync::Once::new();
    if cfg!(test) || age == 0 {
        return;
    }
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(30));
            loop {
                auto_clear();
                std::thread::sleep(Duration::from_secs(600));
            }
        });
    });
}

fn auto_clear() {
    let age = AUTO.load(Ordering::Relaxed);
    if age == 0 {
        return;
    }
    let now = crate::api::now_ms();
    let all = pads(&crate::agent::scratch_owners());
    let due_pads: Vec<&Pad> = due(&all, age, now);
    if due_pads.is_empty() {
        *SCAN.lock().unwrap_or_else(|e| e.into_inner()) = Scan { pads: all, at: Some(Instant::now()) };
        return;
    }
    let dirs: Vec<PathBuf> = due_pads.iter().map(|p| p.dir.clone()).collect();
    {
        let _lock = CLEAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_pads(&dirs, None);
    }
    rescan(None);
}

/// A pad being cleared: its folder's text, how many of its tasks are still
/// queued or running, and the subfolders to remove once its files are gone
/// (parents before children, so reversing removes them deepest first).
struct PadJob {
    dir_text: String,
    pending: AtomicUsize,
    dirs: Mutex<Vec<PathBuf>>,
}

struct Queue {
    items: VecDeque<(usize, PathBuf)>,
    active: usize,
}

/// Clears every folder in `dirs` with one pool of deleting workers and
/// publishes progress for the duration. The caller holds `CLEAR_LOCK`.
fn clear_pads(dirs: &[PathBuf], conversation: Option<String>) -> u64 {
    let _guard = ClearGuard;
    let measures = crate::disksize::measure_many(dirs);
    let total_bytes = measures.iter().map(|m| m.bytes).sum();
    let total_files = measures.iter().map(|m| m.files).sum();
    let jobs: Vec<PadJob> = dirs
        .iter()
        .map(|d| PadJob {
            dir_text: d.display().to_string(),
            pending: AtomicUsize::new(0),
            dirs: Mutex::new(Vec::new()),
        })
        .collect();
    let mut items: VecDeque<(usize, PathBuf)> = VecDeque::new();
    let mut done = 0usize;
    for (i, dir) in dirs.iter().enumerate() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            done += 1;
            continue;
        };
        let mut n = 0;
        for e in entries.flatten() {
            items.push_back((i, e.path()));
            n += 1;
        }
        jobs[i].pending.store(n, Ordering::SeqCst);
        if n == 0 {
            done += 1;
        }
    }
    let current = dirs.first().map(|d| d.display().to_string()).unwrap_or_default();
    *CLEARING.lock().unwrap_or_else(|e| e.into_inner()) = Some(ClearStatus {
        done_bytes: 0,
        total_bytes,
        done_files: 0,
        total_files,
        done_pads: done,
        total_pads: dirs.len(),
        current,
        conversation,
    });
    if !items.is_empty() {
        let queue = Mutex::new(Queue { items, active: 0 });
        let cv = Condvar::new();
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, 8);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| delete_worker(&jobs, &queue, &cv));
            }
        });
    }
    CLEARING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or(0, |s| s.done_bytes)
}

fn delete_worker(jobs: &[PadJob], queue: &Mutex<Queue>, cv: &Condvar) {
    loop {
        let (pi, path) = {
            let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(task) = q.items.pop_front() {
                    q.active += 1;
                    break task;
                }
                if q.active == 0 {
                    cv.notify_all();
                    return;
                }
                q = cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let job = &jobs[pi];
        let mut children: Vec<PathBuf> = Vec::new();
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_dir() => {
                if let Ok(entries) = std::fs::read_dir(&path) {
                    for e in entries.flatten() {
                        children.push(e.path());
                    }
                }
                // Recorded before its children are queued, so a reverse pass
                // removes subfolders before the folders holding them.
                job.dirs.lock().unwrap_or_else(|e| e.into_inner()).push(path);
            }
            Ok(m) => {
                let len = m.len();
                if delete_entry(&path, &m) {
                    let mut c = CLEARING.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(st) = c.as_mut() {
                        st.done_bytes = st.done_bytes.saturating_add(len);
                        st.done_files += 1;
                        if st.current != job.dir_text {
                            st.current = job.dir_text.clone();
                        }
                    }
                }
            }
            Err(_) => {}
        }
        if !children.is_empty() {
            job.pending.fetch_add(children.len(), Ordering::SeqCst);
            {
                let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                for c in children {
                    q.items.push_back((pi, c));
                }
            }
            cv.notify_all();
        }
        // This task is done; when a pad's last task finishes, its empty
        // folders go (deepest first) and the pad counts as cleared.
        if job.pending.fetch_sub(1, Ordering::SeqCst) == 1 {
            {
                let dirs = job.dirs.lock().unwrap_or_else(|e| e.into_inner());
                for d in dirs.iter().rev() {
                    let _ = std::fs::remove_dir(d);
                }
            }
            let mut c = CLEARING.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(st) = c.as_mut() {
                st.done_pads += 1;
                if st.current != job.dir_text {
                    st.current = job.dir_text.clone();
                }
            }
        }
        let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
        q.active -= 1;
        if q.items.is_empty() && q.active == 0 {
            cv.notify_all();
        }
    }
}

/// Removes one non-folder entry (a file or a link, never a link's target).
/// On Windows a read-only file gets the flag cleared and one more try.
#[cfg_attr(windows, allow(clippy::permissions_set_readonly_false))]
fn delete_entry(path: &Path, meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        if std::fs::remove_file(path).is_ok() {
            return true;
        }
        #[cfg(windows)]
        if std::fs::remove_dir(path).is_ok() {
            return true;
        }
        return false;
    }
    if std::fs::remove_file(path).is_ok() {
        return true;
    }
    #[cfg(windows)]
    if meta.permissions().readonly() {
        let mut perms = meta.permissions();
        perms.set_readonly(false);
        if std::fs::set_permissions(path, perms).is_ok() {
            return std::fs::remove_file(path).is_ok();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only `tempN` folders count, a session's last message keeps its own
    /// scratchpad young, and one in use or empty is never due.
    #[test]
    fn scratchpads_due_for_clearing() {
        let folder = crate::temp_dir().join(format!("oak-scratch-test-{}", std::process::id()));
        let root = folder.join(crate::agent::SCRATCH_ROOT);
        for (dir, file) in [("temp0", "a.txt"), ("temp1", "b.txt"), ("temp2", "c.txt"), ("other", "d.txt")] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(file), "12345").unwrap();
        }
        let now = crate::api::now_ms();
        let later = now + 3 * 3_600_000;
        let owner = |id: &str, scratch: &str, last_ms, in_use| Owner { id: id.into(), folder: folder.clone(), scratch: scratch.into(), last_ms, in_use };
        // ("side" is busy's side chat, sharing its scratchpad.)
        let owners = [owner("young", "temp0", later, false), owner("side", "temp1", 0, false), owner("busy", "temp1", 0, true)];
        let all = pads(&owners);
        assert_eq!(all.len(), 3, "{all:?}");
        let shared = all.iter().find(|p| p.dir == root.join("temp1")).unwrap();
        assert_eq!(shared.owners, ["side", "busy"]);
        assert_eq!(all.iter().map(|p| p.bytes).sum::<u64>(), 15);
        // Two hours on: temp0's session wrote later, temp1's is at work,
        // temp2 (no conversation) is idle.
        let due: Vec<&Path> = due(&all, 3_600, now + 2 * 3_600_000).into_iter().map(|p| p.dir.as_path()).collect();
        assert_eq!(due, [root.join("temp2").as_path()]);
        assert_eq!(clear(&root.join("temp2")), 5);
        assert!(root.join("temp2").is_dir() && std::fs::read_dir(root.join("temp2")).unwrap().next().is_none());
        assert!(root.join("other").join("d.txt").exists());
        assert!(clearing().is_none(), "progress clears when the clear ends");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Pads are measured across nested folders in parallel, clearing removes
    /// nested folders and read-only files, frees the measured bytes, keeps
    /// the pad folder and reports progress totals while it runs.
    #[test]
    fn pads_measure_nested_folders_and_clear_reports_progress() {
        let folder = crate::temp_dir().join(format!("oak-scratch-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let root = folder.join(crate::agent::SCRATCH_ROOT);
        let pad = root.join("temp0");
        std::fs::create_dir_all(pad.join("a/b")).unwrap();
        std::fs::create_dir_all(pad.join("c")).unwrap();
        std::fs::write(pad.join("top.txt"), b"1234").unwrap();
        std::fs::write(pad.join("a/b/deep.txt"), b"123456").unwrap();
        let loose = pad.join("c/readonly.txt");
        std::fs::write(&loose, b"12").unwrap();
        #[cfg(windows)]
        {
            let mut p = std::fs::metadata(&loose).unwrap().permissions();
            p.set_readonly(true);
            std::fs::set_permissions(&loose, p).unwrap();
        }
        let owners = [Owner { id: "one".into(), folder: folder.clone(), scratch: "temp0".into(), last_ms: 0, in_use: false }];
        let all = pads(&owners);
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0].bytes, 12);
        assert!(all[0].last_ms > 0);
        assert_eq!(clear(&all[0].dir), 12);
        assert!(pad.is_dir(), "the pad folder itself stays");
        assert!(std::fs::read_dir(&pad).unwrap().next().is_none(), "everything in it was removed");
        assert!(clearing().is_none());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
