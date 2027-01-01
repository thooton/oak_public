// Conversations and settings, as JSON files under %APPDATA%\oak on Windows,
// ~/.config/oak on Linux (or under OAK_DIR when set).

mod saved;
pub use saved::{AgentRef, ChatFolder, Checked, Checker, Conversation, Earlier, Fallback, Format, Heartbeat, Mark, MarkKind, Memory, Meter, Mix, MixModel, Note, Rewrite, Seat, Settings, SplitColumn, SplitPane, SplitView, TaskWait, Tokens, Violation};

use crate::tools::{Head, one_line};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

pub use oak_sys::paths::{
    dir, read_json, write_atomic, write_atomic_unsynced, write_json, write_private,
    write_private_json,
};

/// The files in `dir()` that hold logins, tokens or keys.
#[cfg(unix)]
pub const PRIVATE_FILES: [&str; 14] = [
    "accounts.json",
    "codex.json",
    "antigravity.json",
    "openrouter.json",
    "nodeclub.json",
    "refuseless.json",
    "musecode.json",
    "aistudio.json",
    "freebuff.json",
    "freebuff-device.json",
    "freebuff-device-key.json",
    "local.json",
    "peers.json",
    "notify.json",
];

/// Makes the login files from before `write_private` private too.
pub fn make_private() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let d = dir();
        for name in PRIVATE_FILES {
            let p = d.join(name);
            if std::fs::metadata(&p).is_ok_and(|m| m.permissions().mode() & 0o077 != 0) {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

/// Where conversations are kept: `conversations` in `dir()`. Under test, a
/// folder of the test run's own instead, so the sessions tests make never
/// show up in the user's list (accounts and settings still come from
/// `dir()`, for the live tests).
pub fn conversations_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if !oak_sys::under_test() {
            return dir().join("conversations");
        }
        let d = crate::temp_dir().join(format!("oak-test-conversations-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    })
    .clone()
}

/// A conversation shared by its tab and its worker: a mutex that tells
/// when the conversation may have changed. Each time its guard hands out
/// `&mut Conversation` (every change goes through that), the conversation
/// gets a new revision, unique across all conversations and never reused,
/// so what was worked out from one revision (the transcript's items,
/// `chat_view`) is still right while the revision is the same.
pub struct Shared {
    conv: std::sync::Mutex<Conversation>,
    rev: std::sync::atomic::AtomicU64,
}

/// The next revision (`Shared`).
fn next_rev() -> u64 {
    static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Shared {
    pub fn new(conv: Conversation) -> Shared {
        Shared {
            conv: std::sync::Mutex::new(conv),
            rev: next_rev().into(),
        }
    }

    /// Locks the conversation, as `Mutex::lock` does.
    /// Takes back a lock a thread panicked holding, so the rest of Oak can
    /// lock it as before (what it guards was only read there).
    pub fn clear_poison(&self) {
        self.conv.clear_poison();
    }

    pub fn lock(&self) -> std::sync::LockResult<SharedGuard<'_>> {
        let guard = |g| SharedGuard { g, rev: &self.rev };
        match self.conv.lock() {
            Ok(g) => Ok(guard(g)),
            Err(e) => Err(std::sync::PoisonError::new(guard(e.into_inner()))),
        }
    }
}

/// A locked conversation (`Shared::lock`).
pub struct SharedGuard<'a> {
    g: std::sync::MutexGuard<'a, Conversation>,
    rev: &'a std::sync::atomic::AtomicU64,
}

impl Shared {
    /// Locks the conversation if no one holds it.
    pub fn try_lock(&self) -> Option<SharedGuard<'_>> {
        self.conv
            .try_lock()
            .ok()
            .map(|g| SharedGuard { g, rev: &self.rev })
    }
}

impl SharedGuard<'_> {
    /// The conversation's revision: the same until it is next changed.
    pub fn rev(&self) -> u64 {
        // Written only by the lock's holder, so the mutex orders it.
        self.rev.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl std::ops::Deref for SharedGuard<'_> {
    type Target = Conversation;
    fn deref(&self) -> &Conversation {
        &self.g
    }
}

impl std::ops::DerefMut for SharedGuard<'_> {
    fn deref_mut(&mut self) -> &mut Conversation {
        self.rev
            .store(next_rev(), std::sync::atomic::Ordering::Relaxed);
        &mut self.g
    }
}

/// Where a conversation's messages are on disk: its file and each
/// message's bytes in it (`start..end`), as the writer last wrote it (or
/// as it was loaded). Shared with the writer, which updates it as it
/// renames a new file into place; readers hold it while they read.
#[derive(Default)]
pub struct Disk {
    path: Option<PathBuf>,
    ranges: Vec<(u64, u64)>,
    /// The last save (`Messages::queued`) that is on disk.
    written: u64,
    /// Another copy of the conversation wrote its file since: these ranges
    /// are no longer what it holds.
    lost: bool,
}

impl Disk {
    /// The bytes of messages `from..to` as the file has them (with what
    /// separates them), and where they start.
    fn read(&self, from: usize, to: usize) -> std::io::Result<(Vec<u8>, u64)> {
        use std::io::{Read, Seek};
        let bad = || std::io::Error::other("no such messages on disk");
        if self.lost || from >= to || to > self.ranges.len() {
            return Err(bad());
        }
        let (start, end) = (self.ranges[from].0, self.ranges[to - 1].1);
        let mut f = std::fs::File::open(self.path.as_ref().ok_or_else(bad)?)?;
        f.seek(std::io::SeekFrom::Start(start))?;
        let mut buf = vec![0; (end - start) as usize];
        f.read_exact(&mut buf)?;
        Ok((buf, start))
    }

    /// Messages `from..to`, parsed (`Null` for any that can't be read).
    fn messages(&self, from: usize, to: usize) -> Vec<Value> {
        if from >= to {
            return vec![];
        }
        #[cfg(any(test, feature = "test-support"))]
        PARSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        match self.read(from, to) {
            Ok((buf, start)) => self.ranges[from..to]
                .iter()
                .map(|&(a, b)| {
                    serde_json::from_slice(&buf[(a - start) as usize..(b - start) as usize])
                        .unwrap_or_default()
                })
                .collect(),
            Err(e) => {
                crate::startup::note(format!(
                    "Couldn't read messages {from}..{to} of {:?}: {e}",
                    self.path
                ));
                vec![Value::Null; to - from]
            }
        }
    }
}

/// How many messages, at least, are read when a conversation is opened
/// (and each time earlier ones are needed); then more, while they come to
/// less than `WINDOW_BYTES` and `WINDOW_MAX` messages.
pub const WINDOW_MIN: usize = 60;
const WINDOW_BYTES: u64 = 1_500_000;
const WINDOW_MAX: usize = 400;

/// Where a window of messages ending at `end` starts, by their sizes.
fn window_start(ranges: &[(u64, u64)], end: usize) -> usize {
    let mut start = end;
    let mut bytes = 0;
    while start > 0 {
        let n = end - start;
        bytes += ranges[start - 1].1 - ranges[start - 1].0;
        if n >= WINDOW_MIN && (bytes > WINDOW_BYTES || n >= WINDOW_MAX) {
            break;
        }
        start -= 1;
    }
    start
}

/// A user message of tool results only: it reads with the call before it.
fn results_only(m: &Value) -> bool {
    m["role"] == "user"
        && m["content"]
            .as_array()
            .is_some_and(|c| !c.is_empty() && c.iter().all(|b| b["type"] == "tool_result"))
}

/// The messages held: `list` has every message, those before `base` as
/// `Null` (on disk only).
struct Window {
    base: usize,
    list: Vec<Value>,
}

/// A conversation's messages. Only its file's metadata is read at start:
/// the messages are read from it when first looked at, and then only the
/// last ones (a window: `WINDOW_MIN`); earlier ones as they are needed
/// (`load_from`, `load_earlier`: scrolling up, a request that sends them).
/// Through `Deref` they read as a `Vec<Value>` of every message, with
/// `Null` in place of those not read. Changing a message goes through the
/// methods here, which keep track of what is as last saved: a save writes
/// only the messages changed since, and copies the rest from the file
/// (`Conversation::save`). Messages before `base` that are on disk as they
/// are can be let go again (`forget_before`).
///
/// Pictures are kept as files of their own (`crate::blobs`): a message
/// added or changed has its pictures' data moved out at the next change
/// or save.
pub struct Messages {
    win: std::sync::OnceLock<Window>,
    disk: std::sync::Arc<std::sync::Mutex<Disk>>,
    /// How many messages there are, while none is read.
    stored: usize,
    /// The last message, read alone while the window isn't (`last`).
    tail: std::sync::OnceLock<Value>,
    /// The first `saved` messages are as the last save (or the file) has
    /// them.
    saved: std::sync::atomic::AtomicUsize,
    /// Saves made (the writer puts the last one written in `Disk::written`).
    queued: std::sync::atomic::AtomicU64,
    /// Messages from here may hold picture data (`blobs::externalize`).
    norm_from: usize,
    /// Looked at in the file (`load_conversations_then`): the first message
    /// with a call left without a result (`agent::answer_lost_calls`), and
    /// the first with a rewrite marker (`rewrites::start`). `Some(0)` when not
    /// looked at.
    pub lost_from: Option<usize>,
    pub rewrites_from: Option<usize>,
    /// What the messages before a `base` say of kits loaded
    /// (`prefix::loads_of`), kept while nothing before it changes.
    pub loads_memo: std::sync::Mutex<Option<(usize, crate::prefix::Loads)>>,
}

/// How many times messages were read from disk (the frame benchmark).
#[cfg(any(test, feature = "test-support"))]
pub static PARSED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Default for Messages {
    fn default() -> Messages {
        Vec::new().into()
    }
}

fn lock_disk(d: &std::sync::Mutex<Disk>) -> std::sync::MutexGuard<'_, Disk> {
    d.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where a field not read yet is in the conversation's file.
struct Deferred {
    disk: Option<std::sync::Arc<std::sync::Mutex<Disk>>>,
    /// Its byte range in the file; None when the field is not in the file.
    range: Option<(u64, u64)>,
    /// Its top-level key, to find it again if the range is stale.
    field: &'static str,
}

/// A conversation field read from its file only when first looked at: the
/// large parts of a conversation's metadata (`marks`, `earlier`, `prefix`)
/// that the conversation list never shows and most sessions never open. The
/// file is the source of truth, as it is for messages: the value is parsed
/// on first access and kept from then on. `Default` is the empty value.
pub struct Lazy<T> {
    value: std::sync::OnceLock<Box<T>>,
    deferred: std::sync::Mutex<Option<Deferred>>,
    failed: std::sync::atomic::AtomicBool,
}

impl<T> Default for Lazy<T> {
    fn default() -> Self {
        Lazy {
            value: Default::default(),
            deferred: Default::default(),
            failed: Default::default(),
        }
    }
}

impl<T> Lazy<T> {
    /// A value already in memory.
    pub fn loaded(v: T) -> Lazy<T> {
        let l = Lazy::default();
        let _ = l.value.set(Box::new(v));
        l
    }

    fn with_deferred(range: (u64, u64)) -> Lazy<T> {
        Lazy {
            value: Default::default(),
            deferred: std::sync::Mutex::new(Some(Deferred { disk: None, range: Some(range), field: "" })),
            failed: Default::default(),
        }
    }

    fn deferred_range(&self) -> Option<(u64, u64)> {
        self.deferred.lock().unwrap().as_ref().and_then(|d| d.range)
    }

    /// Gives the field its file (and range, when not known yet).
    fn bind(&self, disk: &std::sync::Arc<std::sync::Mutex<Disk>>, range: Option<(u64, u64)>, field: &'static str) {
        if self.value.get().is_some() {
            return;
        }
        let mut d = self.deferred.lock().unwrap();
        match d.as_mut() {
            Some(d) => {
                if d.disk.is_none() {
                    d.disk = Some(disk.clone());
                }
                if d.field.is_empty() {
                    d.field = field;
                }
                if d.range.is_none() {
                    d.range = range;
                }
            }
            // (Not in the index's metadata: read it from the file by name.)
            None => {
                if let Some(range) = range {
                    *d = Some(Deferred { disk: Some(disk.clone()), range: Some(range), field });
                }
            }
        }
    }

    /// Whether the value is held in memory.
    #[allow(dead_code)]
    pub fn is_loaded(&self) -> bool {
        self.value.get().is_some()
    }
}

impl<T: serde::de::DeserializeOwned + Default> Lazy<T> {
    /// The value from the file. Err only when it should be there and can't
    /// be read or parsed (kept so that saving doesn't write an empty field).
    fn load(&self) -> Result<T, String> {
        let (disk, range, field) = {
            let d = self.deferred.lock().unwrap();
            match &*d {
                None => return Ok(T::default()),
                Some(d) => (d.disk.clone(), d.range, d.field),
            }
        };
        let Some(disk) = disk else { return Ok(T::default()) };
        let (path, lost) = {
            let d = lock_disk(&disk);
            (d.path.clone(), d.lost)
        };
        let Some(path) = path else { return Ok(T::default()) };
        let range = if lost { None } else { range };
        if let Some((a, b)) = range
            && let Some(v) = read_field::<T>(&path, a, b)
        {
            return Ok(v);
        }
        if !field.is_empty()
            && let Some(v) = find_field_range(&path, field).and_then(|(a, b)| read_field::<T>(&path, a, b))
        {
            return Ok(v);
        }
        match range {
            None if field.is_empty() => Ok(T::default()),
            _ => Err(format!("couldn't read {field:?} from {}", path.display())),
        }
    }

    fn ensure(&self) -> &T {
        if let Some(v) = self.value.get() {
            return v;
        }
        let v = match self.load() {
            Ok(v) => v,
            Err(e) => {
                self.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                eprintln!("oak: {e}");
                T::default()
            }
        };
        let _ = self.value.set(Box::new(v));
        self.value.get().unwrap()
    }
}

/// Parses the JSON of `field` at `a..b` in `path`.
fn read_field<T: serde::de::DeserializeOwned>(path: &std::path::Path, a: u64, b: u64) -> Option<T> {
    use std::io::{Read, Seek};
    if b <= a || b - a > (1 << 31) {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(std::io::SeekFrom::Start(a)).ok()?;
    let mut buf = vec![0; (b - a) as usize];
    f.read_exact(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

impl<T> std::ops::Deref for Lazy<T>
where
    T: serde::de::DeserializeOwned + Default,
{
    type Target = T;
    fn deref(&self) -> &T {
        self.ensure()
    }
}

impl<T> std::ops::DerefMut for Lazy<T>
where
    T: serde::de::DeserializeOwned + Default,
{
    fn deref_mut(&mut self) -> &mut T {
        let _ = self.ensure();
        self.value.get_mut().unwrap()
    }
}

impl<T: serde::ser::Serialize + serde::de::DeserializeOwned + Default> Serialize for Lazy<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let v = &**self;
        if self.failed.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(serde::ser::Error::custom("a field of the conversation couldn't be read from its file"));
        }
        v.serialize(s)
    }
}

impl<'de, T: serde::de::DeserializeOwned + Default> Deserialize<'de> for Lazy<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if LAZY_READ.with(|f| f.get()) {
            // Taken from the file's bytes by position, without parsing the value.
            let raw: &'de serde_json::value::RawValue = serde::Deserialize::deserialize(d)?;
            let bytes = raw.get().as_bytes();
            let (base, len) = READING
                .with(|r| r.get())
                .ok_or_else(|| serde::de::Error::custom("a conversation field read without its file"))?;
            let start = (bytes.as_ptr() as usize)
                .checked_sub(base)
                .filter(|&s| s + bytes.len() <= len)
                .ok_or_else(|| serde::de::Error::custom("a conversation field outside its file"))?;
            Ok(Lazy::with_deferred((start as u64, (start + bytes.len()) as u64)))
        } else {
            T::deserialize(d).map(Lazy::loaded)
        }
    }
}

impl<T: Clone + serde::de::DeserializeOwned + Default> Clone for Lazy<T> {
    fn clone(&self) -> Self {
        Lazy::loaded((**self).clone())
    }
}

impl<T: PartialEq + serde::de::DeserializeOwned + Default> PartialEq for Lazy<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: std::fmt::Debug + serde::de::DeserializeOwned + Default> std::fmt::Debug for Lazy<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl<T> From<T> for Lazy<T> {
    fn from(v: T) -> Lazy<T> {
        Lazy::loaded(v)
    }
}

/// The range of the value of top-level `field` in a JSON object.
fn top_field_range(buf: &[u8], field: &str) -> Option<(usize, usize)> {
    let ws = |mut i: usize| {
        while i < buf.len() && buf[i].is_ascii_whitespace() {
            i += 1;
        }
        i
    };
    let string = |i: usize| -> Option<usize> {
        let mut j = i + 1;
        while j < buf.len() {
            match buf[j] {
                b'\\' => j += 2,
                b'"' => return Some(j + 1),
                _ => j += 1,
            }
        }
        None
    };
    let value = |i: usize| -> Option<usize> {
        match *buf.get(i)? {
            b'"' => string(i),
            b'{' | b'[' => {
                let mut depth = 0i32;
                let mut j = i;
                while j < buf.len() {
                    match buf[j] {
                        b'"' => {
                            j = string(j)?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(j + 1);
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                None
            }
            _ => {
                let mut j = i;
                while j < buf.len() && !matches!(buf[j], b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                    j += 1;
                }
                Some(j)
            }
        }
    };
    let mut i = ws(0);
    if buf.get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    loop {
        i = ws(i);
        if buf.get(i) == Some(&b'}') {
            return None;
        }
        if buf.get(i) != Some(&b'"') {
            return None;
        }
        let ke = string(i)?;
        let name = &buf[i + 1..ke - 1];
        i = ws(ke);
        if buf.get(i) != Some(&b':') {
            return None;
        }
        let vs = ws(i + 1);
        let ve = value(vs)?;
        if name == field.as_bytes() {
            return Some((vs, ve));
        }
        i = ws(ve);
        if buf.get(i) == Some(&b',') {
            i += 1;
            continue;
        }
        if buf.get(i) == Some(&b'}') {
            return None;
        }
        return None;
    }
}

/// Finds `field`'s value range in the file at `path`.
fn find_field_range(path: &std::path::Path, field: &str) -> Option<(u64, u64)> {
    let buf = std::fs::read(path).ok()?;
    let (a, b) = top_field_range(&buf, field)?;
    Some((a as u64, b as u64))
}

/// The span to cut out for a top-level field whose value is `a..b`: its key
/// and value, and the comma beside it.
fn field_span(buf: &[u8], a: usize, b: usize) -> Option<(usize, usize)> {
    let ws = |c: u8| c.is_ascii_whitespace();
    let mut i = a;
    while i > 0 && ws(buf[i - 1]) {
        i -= 1;
    }
    if i == 0 || buf[i - 1] != b':' {
        return None;
    }
    i -= 1;
    while i > 0 && ws(buf[i - 1]) {
        i -= 1;
    }
    if i == 0 || buf[i - 1] != b'"' {
        return None;
    }
    // The key's opening quote.
    let mut j = i - 1;
    loop {
        if j == 0 {
            return None;
        }
        j -= 1;
        if buf[j] == b'"' {
            let mut k = j;
            let mut slashes = 0;
            while k > 0 && buf[k - 1] == b'\\' {
                slashes += 1;
                k -= 1;
            }
            if slashes % 2 == 0 {
                break;
            }
        }
    }
    let mut start = j;
    let mut end = b;
    let mut k = end;
    while k < buf.len() && ws(buf[k]) {
        k += 1;
    }
    if k < buf.len() && buf[k] == b',' {
        end = k + 1;
    } else {
        let mut m = start;
        while m > 0 && ws(buf[m - 1]) {
            m -= 1;
        }
        if m > 0 && buf[m - 1] == b',' {
            start = m - 1;
        }
    }
    Some((start, end))
}

/// `buf[k..]`'s fields at `remove` values taken out (ranges in `buf`).
fn strip_fields(buf: &[u8], keep: &[(usize, usize)], remove: &[(u64, u64)]) -> Vec<u8> {
    let mut spans: Vec<(usize, usize)> = remove.iter().filter_map(|&(a, b)| field_span(buf, a as usize, b as usize)).collect();
    spans.sort();
    let mut merged: Vec<(usize, usize)> = vec![];
    for (a, b) in spans {
        match merged.last_mut() {
            Some((_, e)) if a <= *e => *e = (*e).max(b),
            _ => merged.push((a, b)),
        }
    }
    let mut out = Vec::with_capacity(keep.iter().map(|&(a, b)| b - a).sum());
    for &(s, e) in keep {
        let mut at = s;
        for &(a, b) in &merged {
            let (a, b) = (a.max(at).min(e), b.min(e));
            if a >= b {
                continue;
            }
            out.extend_from_slice(&buf[at..a]);
            at = b;
        }
        if at < e {
            out.extend_from_slice(&buf[at..e]);
        }
    }
    out
}

impl Messages {
    /// Messages kept in a file, at `ranges` in it (none read yet).
    fn stored(ranges: Vec<(u64, u64)>) -> Messages {
        let n = ranges.len();
        Messages {
            win: std::sync::OnceLock::new(),
            disk: std::sync::Arc::new(std::sync::Mutex::new(Disk {
                ranges,
                ..Default::default()
            })),
            stored: n,
            tail: std::sync::OnceLock::new(),
            saved: n.into(),
            queued: 0.into(),
            norm_from: n,
            lost_from: Some(0),
            rewrites_from: Some(0),
            loads_memo: Default::default(),
        }
    }

    /// The window, read when first needed: the last messages.
    fn win(&self) -> &Window {
        self.win.get_or_init(|| {
            let disk = lock_disk(&self.disk);
            let mut base = window_start(&disk.ranges, self.stored);
            let mut tail = disk.messages(base, self.stored);
            // (Not starting at results without their calls.)
            while base > 0 && tail.first().is_some_and(results_only) {
                base -= 1;
                tail.insert(0, disk.messages(base, base + 1).pop().unwrap_or_default());
            }
            let mut list = vec![Value::Null; base];
            list.append(&mut tail);
            Window { base, list }
        })
    }

    /// The names of the pictures in the messages held (the others are on
    /// disk as they are).
    pub fn pictures_held(&self, mut f: impl FnMut(&str)) {
        if let Some(w) = self.win.get() {
            w.list[w.base.min(w.list.len())..].iter().for_each(|m| crate::blobs::names_in(&m["content"], &mut f));
        }
    }

    /// Whether any message has been read (or made here).
    pub fn loaded(&self) -> bool {
        self.win.get().is_some()
    }

    /// The first message held (the ones before it are on disk only); the
    /// message count when none is read.
    pub fn base(&self) -> usize {
        self.win.get().map_or(self.stored, |w| w.base)
    }

    pub fn len(&self) -> usize {
        self.win.get().map_or(self.stored, |w| w.list.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The last message, reading only it when none is read yet.
    pub fn last(&self) -> Option<&Value> {
        if let Some(w) = self.win.get() {
            return w.list.last();
        }
        let n = self.stored.checked_sub(1)?;
        Some(self.tail.get_or_init(|| {
            lock_disk(&self.disk)
                .messages(n, n + 1)
                .pop()
                .unwrap_or_default()
        }))
    }

    /// Reads the messages from `i` on that aren't held yet.
    pub fn load_from(&mut self, i: usize) {
        let base = self.win().base;
        if i >= base {
            return;
        }
        let got = lock_disk(&self.disk).messages(i, base);
        let w = self.win.get_mut().unwrap();
        for (slot, m) in w.list[i..base].iter_mut().zip(got) {
            *slot = m;
        }
        w.base = i;
    }

    /// Every message, read.
    pub fn load_all(&mut self) {
        self.load_from(0);
    }

    /// Reads the next earlier part (`window_start`), not starting at
    /// results without their calls. False when everything is read.
    pub fn load_earlier(&mut self) -> bool {
        let base = self.win().base;
        if base == 0 {
            return false;
        }
        let mut from = window_start(&lock_disk(&self.disk).ranges, base).min(base - 1);
        self.load_from(from);
        while from > 0 && results_only(&self.win().list[from]) {
            from -= 1;
            self.load_from(from);
        }
        true
    }

    /// Up to where (`k` at most) messages could be let go: the file has
    /// them as they are (every save is written, and none of them changed
    /// since). Not between a call and its results.
    pub fn forgettable(&self, k: usize) -> Option<usize> {
        let w = self.win.get()?;
        let mut k = k
            .min(self.saved.load(std::sync::atomic::Ordering::SeqCst))
            .min(w.list.len());
        while k > w.base && k < w.list.len() && results_only(&w.list[k]) {
            k -= 1;
        }
        if k <= w.base || !self.on_disk(k) {
            return None;
        }
        Some(k)
    }

    /// Whether the file holds the first `k` messages as they are now.
    fn on_disk(&self, k: usize) -> bool {
        let d = lock_disk(&self.disk);
        !d.lost
            && d.path.is_some()
            && d.ranges.len() >= k
            && k <= self.saved.load(std::sync::atomic::Ordering::SeqCst)
            && d.written == self.queued.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Lets the messages before `k` go when they can be (`forgettable`).
    /// True when it did.
    pub fn forget_before(&mut self, k: usize) -> bool {
        let Some(k) = self.forgettable(k) else {
            return false;
        };
        let w = self.win.get_mut().unwrap();
        // A rewrite still to do in what goes is found again (`rewrites::start`).
        if let Some(i) = (w.base..k).find(|&i| crate::rewrites::has_marker(&w.list[i])) {
            self.rewrites_from = Some(self.rewrites_from.map_or(i, |r| r.min(i)));
        }
        for m in &mut w.list[w.base..k] {
            *m = Value::Null;
        }
        w.base = k;
        true
    }

    /// Whether every message could be let go (`unload`).
    pub fn unloadable(&self) -> bool {
        self.loaded() && self.on_disk(self.len())
    }

    /// Lets every message go, as when the conversation was read at start,
    /// when the file has them as they are. True when it did.
    pub fn unload(&mut self) -> bool {
        if !self.unloadable() {
            return false;
        }
        let n = self.len();
        let w = self.win.take().unwrap();
        if let Some(i) = (w.base..n).find(|&i| crate::rewrites::has_marker(&w.list[i])) {
            self.rewrites_from = Some(self.rewrites_from.map_or(i, |r| r.min(i)));
        }
        self.stored = n;
        self.tail = std::sync::OnceLock::new();
        self.norm_from = n;
        true
    }

    /// Where the window of the last messages starts (as they are on disk).
    pub fn tail_start(&self) -> usize {
        let d = lock_disk(&self.disk);
        let n = self.len().min(d.ranges.len());
        window_start(&d.ranges, n)
    }

    /// Messages `from..to` without holding them: those held are copied,
    /// the rest read from disk.
    pub fn read_range(&self, from: usize, to: usize) -> Vec<Value> {
        let to = to.min(self.len());
        if from >= to {
            return vec![];
        }
        let base = self.base();
        let mut out = if from < base {
            lock_disk(&self.disk).messages(from, base.min(to))
        } else {
            vec![]
        };
        if let Some(held) = self
            .win
            .get()
            .and_then(|w| w.list.get(base.max(from).min(to)..to))
        {
            out.extend(held.iter().cloned());
        }
        out
    }

    /// Goes through messages `0..to` that aren't held a part at a time,
    /// read from disk, with the index of each part's first.
    pub fn each_on_disk(&self, to: usize, mut f: impl FnMut(usize, &[Value])) {
        const PART: usize = 200;
        let to = to.min(self.base());
        for from in (0..to).step_by(PART) {
            let part = lock_disk(&self.disk).messages(from, (from + PART).min(to));
            f(from, &part);
        }
    }

    /// The message at `i` and those after it are to change: they are read,
    /// pictures added since the last change are moved to files, and what
    /// is as saved ends before `i`.
    fn changed(&mut self, i: usize) -> &mut Vec<Value> {
        self.load_from(i);
        self.forget_memos(i);
        let from = self.norm_from;
        let w = self.win.get_mut().unwrap();
        for m in w.list.iter_mut().skip(from) {
            crate::blobs::externalize(m);
        }
        let n = w.list.len();
        self.norm_from = i.min(n);
        self.saved
            .fetch_min(i.min(n), std::sync::atomic::Ordering::SeqCst);
        &mut self.win.get_mut().unwrap().list
    }

    /// What is kept of the messages before a base goes if message `i` is
    /// among them.
    fn forget_memos(&mut self, i: usize) {
        let memo = self.loads_memo.get_mut().unwrap_or_else(|e| e.into_inner());
        if memo.as_ref().is_some_and(|(at, _)| *at > i) {
            *memo = None;
        }
    }

    pub fn push(&mut self, mut m: Value) {
        crate::blobs::externalize(&mut m);
        let n = self.len();
        self.changed(n).push(m);
        self.norm_from = n + 1;
    }

    pub fn truncate(&mut self, n: usize) {
        let base = self.win().base;
        if n < base {
            // (Read back to a window's worth before the cut.)
            let w = self.win.get_mut().unwrap();
            w.list.truncate(n);
            w.base = n;
            self.forget_memos(n);
            self.saved.fetch_min(n, std::sync::atomic::Ordering::SeqCst);
            self.norm_from = self.norm_from.min(n);
            let from = window_start(&lock_disk(&self.disk).ranges, n);
            self.load_from(from);
            return;
        }
        self.changed(n).truncate(n);
    }

    pub fn last_mut(&mut self) -> Option<&mut Value> {
        let n = self.len();
        self.changed(n.saturating_sub(1)).last_mut()
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut Value> {
        self.changed(i).get_mut(i)
    }

    /// Every message (all read), to change any of them.
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Value> {
        self.changed(0).iter_mut()
    }

    /// What a save writes for each message: the JSON of those changed since
    /// the last, the rest copied from the file. The next save counts them
    /// as saved.
    fn entries(&self) -> (Vec<Entry>, u64) {
        use std::sync::atomic::Ordering::SeqCst;
        let saved = self.saved.load(SeqCst);
        let entries = match self.win.get() {
            None => (0..self.stored).map(Entry::Disk).collect(),
            Some(w) => {
                let mut buf = vec![];
                (0..w.list.len())
                    .map(|i| {
                        if i < saved {
                            return Entry::Disk(i);
                        }
                        buf.clear();
                        let m = &w.list[i];
                        if crate::blobs::has_inline(m) {
                            let mut m = m.clone();
                            crate::blobs::externalize(&mut m);
                            serde_json::to_writer(&mut buf, &m).unwrap();
                        } else {
                            serde_json::to_writer(&mut buf, m).unwrap();
                        }
                        Entry::Bytes(buf.as_slice().into())
                    })
                    .collect()
            }
        };
        self.saved.store(self.len(), SeqCst);
        (entries, self.queued.fetch_add(1, SeqCst) + 1)
    }

    /// Every message, read (those not held, from disk).
    fn all(&self) -> Vec<Value> {
        self.read_range(0, self.len())
    }

    /// A copy of the messages to finish later (`Snapshot::read`), taken
    /// without reading the file: those held are copied, and the file is only
    /// opened (where the ones not held are, which only a save changes, by
    /// writing a new file into place: the one opened keeps what it held). So
    /// a conversation's lock is held for the copy alone, not the read.
    pub fn snapshot(&self) -> Snapshot {
        let (base, n) = (self.base(), self.len());
        let held = self.win.get().map(|w| w.list[base.min(w.list.len())..].to_vec()).unwrap_or_default();
        let head = if base == 0 {
            Unheld::Read(vec![])
        } else {
            let d = lock_disk(&self.disk);
            let file = (!d.lost && base <= d.ranges.len())
                .then(|| d.path.as_ref().and_then(|p| std::fs::File::open(p).ok()))
                .flatten();
            match file {
                Some(f) => Unheld::File(f, d.ranges[..base].to_vec()),
                // (Not on disk as it should be: read now, as a clone does.)
                None => Unheld::Read(d.messages(0, base)),
            }
        };
        Snapshot { head, held, n, from: (self.lost_from, self.rewrites_from) }
    }
}

/// Messages copied for later (`Messages::snapshot`).
pub struct Snapshot {
    head: Unheld,
    held: Vec<Value>,
    n: usize,
    from: (Option<usize>, Option<usize>),
}

/// The messages a snapshot didn't hold: read already, or where in a file.
enum Unheld {
    Read(Vec<Value>),
    File(std::fs::File, Vec<(u64, u64)>),
}

impl Snapshot {
    /// The messages, all read: as `Messages::clone` gives them.
    pub fn read(self) -> Messages {
        let mut list = match self.head {
            Unheld::Read(v) => v,
            Unheld::File(mut f, ranges) => {
                use std::io::{Read, Seek};
                let (start, end) = (ranges[0].0, ranges[ranges.len() - 1].1);
                let mut buf = vec![0; (end - start) as usize];
                let read = f.seek(std::io::SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut buf));
                match read {
                    Ok(()) => ranges
                        .iter()
                        .map(|&(a, b)| serde_json::from_slice(&buf[(a - start) as usize..(b - start) as usize]).unwrap_or_default())
                        .collect(),
                    Err(e) => {
                        crate::startup::note(format!("Couldn't read a conversation's messages for a copy: {e}"));
                        vec![Value::Null; ranges.len()]
                    }
                }
            }
        };
        list.extend(self.held);
        debug_assert_eq!(list.len(), self.n);
        let mut m: Messages = list.into();
        (m.lost_from, m.rewrites_from) = self.from;
        m
    }
}

impl From<Vec<Value>> for Messages {
    fn from(list: Vec<Value>) -> Messages {
        Messages {
            win: Window { base: 0, list }.into(),
            disk: Default::default(),
            stored: 0,
            tail: std::sync::OnceLock::new(),
            saved: 0.into(),
            queued: 0.into(),
            norm_from: 0,
            lost_from: Some(0),
            rewrites_from: Some(0),
            loads_memo: Default::default(),
        }
    }
}

impl std::ops::Deref for Messages {
    type Target = Vec<Value>;
    fn deref(&self) -> &Vec<Value> {
        &self.win().list
    }
}

impl std::ops::IndexMut<usize> for Messages {
    fn index_mut(&mut self, i: usize) -> &mut Value {
        &mut self.changed(i)[i]
    }
}

impl<I: std::slice::SliceIndex<[Value]>> std::ops::Index<I> for Messages {
    type Output = I::Output;
    fn index(&self, i: I) -> &I::Output {
        &self.win().list[i]
    }
}

/// A copy holds every message (read from disk as needed) and has no file
/// of its own until saved.
impl Clone for Messages {
    fn clone(&self) -> Messages {
        let mut m: Messages = self.all().into();
        (m.lost_from, m.rewrites_from) = (self.lost_from, self.rewrites_from);
        m
    }
}

impl<'a> IntoIterator for &'a Messages {
    type Item = &'a Value;
    type IntoIter = std::slice::Iter<'a, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.win().list.iter()
    }
}

impl PartialEq for Messages {
    fn eq(&self, other: &Messages) -> bool {
        self.len() == other.len() && self.all() == other.all()
    }
}

impl PartialEq<Vec<Value>> for Messages {
    fn eq(&self, other: &Vec<Value>) -> bool {
        self.len() == other.len() && self.all() == *other
    }
}

impl PartialEq<Messages> for [Value] {
    fn eq(&self, other: &Messages) -> bool {
        other.len() == self.len() && other.all() == self
    }
}

impl std::fmt::Debug for Messages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.all().fmt(f)
    }
}

thread_local! {
    /// `Conversation::save` is serializing everything but the messages,
    /// which it adds from their saved JSON.
    static WITHOUT_MESSAGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A conversation file is being read (`read_conversation`): where its
    /// bytes are, so the messages are only located, not parsed.
    static READING: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
    /// A conversation file is being read into a `Conversation`: its `Lazy`
    /// fields (marks, earlier, prefix) keep their byte ranges instead of
    /// being parsed.
    static LAZY_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Serialize for Messages {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        if WITHOUT_MESSAGES.get() {
            return [(); 0].serialize(s);
        }
        let mut seq = s.serialize_seq(Some(self.len()))?;
        for m in &self.all() {
            seq.serialize_element(m)?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for Messages {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Messages, D::Error> {
        let Some((at, len)) = READING.get() else {
            return Ok(Vec::<Value>::deserialize(d)?.into());
        };
        let raw = Vec::<&'de serde_json::value::RawValue>::deserialize(d)?;
        let mut ranges = Vec::with_capacity(raw.len());
        for m in raw {
            let start = (m.get().as_ptr() as usize).wrapping_sub(at);
            if start + m.get().len() > len {
                return Err(serde::de::Error::custom("a message outside the file"));
            }
            ranges.push((start as u64, (start + m.get().len()) as u64));
        }
        Ok(Messages::stored(ranges))
    }
}

/// A message in a save: its JSON, or the file's copy of it as the save
/// before had it (`Messages::entries`).
#[derive(Clone)]
enum Entry {
    Bytes(std::sync::Arc<[u8]>),
    Disk(usize),
}

impl Mix {
    /// The model the conversation is on now.
    pub fn current(&self) -> &MixModel {
        if self.executing {
            &self.executor
        } else {
            &self.planner
        }
    }

    pub fn current_mut(&mut self) -> &mut MixModel {
        if self.executing {
            &mut self.executor
        } else {
            &mut self.planner
        }
    }
}

impl Tokens {
    pub fn add(&mut self, o: &Tokens) {
        self.requests += o.requests;
        self.input += o.input;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
        self.output += o.output;
        self.usd += o.usd;
    }

    /// "212 requests, 31.2M read from cache, 0.4M written, 0.1M fresh, 170k out".
    pub fn describe(&self) -> String {
        let m = |n: u64| {
            if n >= 1_000_000 {
                format!("{:.1}M", n as f64 / 1e6)
            } else {
                format!("{}k", (n + 500) / 1000)
            }
        };
        let mut s = format!(
            "{} requests, {} read from cache, {} written, {} fresh input, {} output",
            self.requests,
            m(self.cache_read),
            m(self.cache_write),
            m(self.input),
            m(self.output)
        );
        if self.usd > 0.0 {
            s += &format!(", ${:.2} through OpenRouter", self.usd);
        }
        s
    }
}

impl Format {
    /// The Anthropic Messages format, which transcripts were kept in before.
    fn old() -> Format {
        Format(0)
    }
}

impl Default for Format {
    fn default() -> Format {
        Format(crate::oak::FORMAT)
    }
}

impl Conversation {
    /// Brings a transcript kept in an older format to the current one;
    /// true when it changed. Thinking that doesn't say which model wrote it
    /// counts as the conversation's model's provider's.
    pub fn upgrade(&mut self) -> bool {
        if self.format.0 >= crate::oak::FORMAT {
            return false;
        }
        let provider = crate::providers::Kind::of(&self.model);
        if self.format.0 == 0 {
            self.messages.load_all();
            self.messages = crate::oak::from_anthropic(&self.messages, provider.id()).into();
        }
        self.provider = Some(provider);
        self.format = Format::default();
        true
    }

    /// Whether this request uses Freebuff without Oak’s setup briefing or extra tools.
    pub fn freebuff_native(&self) -> bool {
        self.freebuff_native_tools && self.provider() == crate::providers::Kind::Freebuff
    }

    /// Who serves the conversation.
    pub fn provider(&self) -> crate::providers::Kind {
        self.provider
            .unwrap_or_else(|| crate::providers::Kind::of(&self.model))
    }
}

/// Where conversations are copied, as they were, before their first
/// upgrade to the Oak format.
pub fn backup_dir() -> PathBuf {
    let d = conversations_dir();
    let name = d
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    d.with_file_name(format!("{name}-backup-anthropic"))
}

impl Heartbeat {
    /// "every hour", or "once" for a timer.
    pub fn words(&self) -> String {
        if self.once { "once".into() } else { format!("every {}", crate::agent::every(self.every_min)) }
    }
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A mark's `sent` in parts, each shown in a box of its own under its
/// title (say, the system prompt and the start of the first message).
const PART: char = '\u{1e}';
const TITLE: char = '\u{1f}';

pub fn sent_parts(parts: &[(&str, &str)]) -> String {
    parts
        .iter()
        .map(|(title, body)| format!("{PART}{title}{TITLE}{body}"))
        .collect()
}

/// The parts of a mark's `sent` (one untitled part for plain text).
pub fn split_sent(sent: &str) -> Vec<(&str, &str)> {
    if !sent.starts_with(PART) {
        return vec![("", sent)];
    }
    sent.split(PART)
        .skip(1)
        .map(|p| p.split_once(TITLE).unwrap_or(("", p)))
        .collect()
}

impl Mark {
    /// A line at `at`, not done, sent with nothing.
    pub fn new(at: usize, kind: MarkKind, text: impl Into<String>, time: i64) -> Self {
        Mark {
            at,
            kind,
            text: text.into(),
            time,
            done: 0,
            sent: String::new(),
            scope: String::new(),
        }
    }
}

impl Conversation {
    /// The lazy fields' names in the file, in the order their ranges are kept.
    const LAZY_FIELDS: [&'static str; 3] = ["marks", "earlier", "prefix"];

    /// Gives the lazy fields (marks, earlier, prefix) their file's `Disk`;
    /// their ranges were found while the file was read.
    fn bind_lazy(&mut self) {
        let ranges = [
            self.marks.deferred_range(),
            self.earlier.deferred_range(),
            self.prefix.deferred_range(),
        ];
        self.bind_lazy_with(ranges);
    }

    /// `bind_lazy`, with the fields' ranges from the index (None: the field
    /// isn't in the file).
    fn bind_lazy_with(&mut self, ranges: [Option<(u64, u64)>; 3]) {
        let disk = self.messages.disk.clone();
        if lock_disk(&disk).path.is_none() {
            return;
        }
        self.marks.bind(&disk, ranges[0], Self::LAZY_FIELDS[0]);
        self.earlier.bind(&disk, ranges[1], Self::LAZY_FIELDS[1]);
        self.prefix.bind(&disk, ranges[2], Self::LAZY_FIELDS[2]);
    }

    /// The transcript's file name: the working folder's name, the title (if
    /// there is one, shortened) and the id, which keeps names unique, e.g.
    /// `oak - Fix the parser - 1767000000000.json`.
    pub fn file_name(&self) -> String {
        let folder = self
            .folder
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title: String = self.title.head(50);
        let parts: Vec<String> = [folder, title]
            .iter()
            .map(|p| clean_name(p))
            .filter(|p| !p.is_empty())
            .collect();
        if parts.is_empty() {
            format!("{}.json", self.id)
        } else {
            format!("{} - {}.json", parts.join(" - "), self.id)
        }
    }

    /// Saves the conversation. When its name changed (it got a title), the
    /// file under the old name is removed once the new one is written.
    ///
    /// Serialized here, written to disk by the writer thread (in order), so
    /// a long conversation's lock isn't held for the write. `flush` waits.
    #[track_caller]
    pub fn save(&self) {
        if self.deleted {
            return;
        }
        let started = std::time::Instant::now();
        let from = std::panic::Location::caller();
        let data = self.data();
        let (lock, wake) = &*QUEUE;
        lock.lock().unwrap().writes.push(Write {
            id: self.id.clone(),
            name: self.file_name(),
            data,
            started,
            from,
        });
        wake.notify_all();
        static WRITER: std::sync::Once = std::sync::Once::new();
        WRITER.call_once(|| {
            drop(
                std::thread::Builder::new()
                    .name("conversation writer".into())
                    .spawn(write_conversations),
            )
        });
    }
}

impl Conversation {
    /// What its file holds: `serde_json::to_vec(self)`, with only the
    /// messages changed since the last save serialized (the rest copied
    /// from the file as it is written).
    fn data(&self) -> Data {
        // Everything but the messages, with `"messages":[]` where they go.
        // (Its first match is the field: inside a JSON string a quote is
        // always escaped.)
        WITHOUT_MESSAGES.set(true);
        let rest = serde_json::to_vec(self);
        WITHOUT_MESSAGES.set(false);
        let mut rest = rest.unwrap();
        const FIELD: &[u8] = b"\"messages\":[";
        let at = rest
            .windows(FIELD.len())
            .position(|w| w == FIELD)
            .expect("a messages field")
            + FIELD.len();
        let after = rest.split_off(at);
        let (messages, seq) = self.messages.entries();
        Data {
            before: rest,
            messages,
            after,
            disk: self.messages.disk.clone(),
            seq,
        }
    }
}

/// A conversation's file: its messages' JSON, comma separated, between
/// `before` and `after`; `disk` is where the messages it copies are, and
/// it is the conversation's save `seq`.
struct Data {
    before: Vec<u8>,
    messages: Vec<Entry>,
    after: Vec<u8>,
    disk: std::sync::Arc<std::sync::Mutex<Disk>>,
    seq: u64,
}

impl Data {
    fn len(&self) -> usize {
        self.before.len()
            + self
                .messages
                .iter()
                .map(|m| {
                    if let Entry::Bytes(b) = m {
                        b.len() + 1
                    } else {
                        1
                    }
                })
                .sum::<usize>()
            + self.after.len()
    }

    /// Takes the messages that a save made before this one (`earlier`, of
    /// the same conversation, never written) has changed, where this one
    /// would copy them from the file.
    fn carry(&mut self, earlier: &Data) {
        if !std::sync::Arc::ptr_eq(&self.disk, &earlier.disk) {
            return;
        }
        for e in &mut self.messages {
            if let Entry::Disk(i) = *e
                && let Some(was) = earlier.messages.get(i)
            {
                *e = was.clone();
            }
        }
    }

    /// Writes the file to `out`, copying from `old` (the file as `ranges`
    /// has it) what isn't new. Each message's place in what is written.
    fn write_to(
        &self,
        out: &mut impl std::io::Write,
        mut old: Option<(&mut std::fs::File, &[(u64, u64)])>,
    ) -> std::io::Result<Vec<(u64, u64)>> {
        use std::io::{Read, Seek};
        let mut at = self.before.len() as u64;
        out.write_all(&self.before)?;
        let mut ranges = Vec::with_capacity(self.messages.len());
        let mut i = 0;
        while i < self.messages.len() {
            if i > 0 {
                out.write_all(b",")?;
                at += 1;
            }
            match &self.messages[i] {
                Entry::Bytes(b) => {
                    out.write_all(b)?;
                    ranges.push((at, at + b.len() as u64));
                    at += b.len() as u64;
                    i += 1;
                }
                // A run of the file's messages in order: copied in one go.
                Entry::Disk(first) => {
                    let mut last = *first;
                    while matches!(self.messages.get(i + 1 + last - first), Some(Entry::Disk(n)) if *n == last + 1)
                    {
                        last += 1;
                    }
                    let Some((f, old)) = old.as_mut().filter(|(_, r)| last < r.len()) else {
                        return Err(std::io::Error::other("a message that isn't on disk"));
                    };
                    let (start, end) = (old[*first].0, old[last].1);
                    f.seek(std::io::SeekFrom::Start(start))?;
                    let copied = std::io::copy(&mut (&mut **f).take(end - start), out)?;
                    if copied != end - start {
                        return Err(std::io::Error::other("the file is shorter than it was"));
                    }
                    ranges.extend(
                        old[*first..=last]
                            .iter()
                            .map(|&(a, b)| (a - start + at, b - start + at)),
                    );
                    at += end - start;
                    i += last - first + 1;
                }
            }
        }
        out.write_all(&self.after)?;
        Ok(ranges)
    }
}

/// A conversation's file, waiting to be written.
struct Write {
    id: String,
    name: String,
    data: Data,
    started: std::time::Instant,
    /// Where it was saved from (for the benchmark timeline).
    from: &'static std::panic::Location<'static>,
}

#[derive(Default)]
struct Queue {
    writes: Vec<Write>,
    /// The writer is writing what it took from `writes`.
    busy: bool,
}

/// The saves not yet written, and the writer's (and `flush`'s) wake-up.
static QUEUE: std::sync::LazyLock<(std::sync::Mutex<Queue>, std::sync::Condvar)> =
    std::sync::LazyLock::new(Default::default);

/// The copies of each conversation (by id) whose messages its file holds:
/// one that writes it leaves the others with nothing on disk
/// (`Disk::lost`), as their places in it are no longer right.
static OWNERS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, Vec<DiskRef>>>,
> = std::sync::LazyLock::new(Default::default);

type DiskRef = std::sync::Weak<std::sync::Mutex<Disk>>;

/// `disk` wrote conversation `id`'s file: the other copies lose theirs.
fn own(id: &str, disk: &std::sync::Arc<std::sync::Mutex<Disk>>) {
    let others = OWNERS
        .lock()
        .unwrap()
        .insert(id.to_string(), vec![std::sync::Arc::downgrade(disk)]);
    for other in others.into_iter().flatten().filter_map(|w| w.upgrade()) {
        if !std::sync::Arc::ptr_eq(&other, disk) {
            lock_disk(&other).lost = true;
        }
    }
}

/// `disk` was read from conversation `id`'s file, as it is now.
fn read_from(id: &str, disk: &std::sync::Arc<std::sync::Mutex<Disk>>) {
    let mut owners = OWNERS.lock().unwrap();
    let copies = owners.entry(id.to_string()).or_default();
    copies.retain(|w| w.strong_count() > 0);
    copies.push(std::sync::Arc::downgrade(disk));
}

/// The writer thread: writes the saves in the order they were made, only
/// the newest of a conversation's when several wait (with what those
/// before it changed). A save that couldn't be written is carried into the
/// conversation's next one the same way.
fn write_conversations() {
    let (lock, wake) = &*QUEUE;
    let mut failed: std::collections::HashMap<String, Data> = Default::default();
    loop {
        let mut writes: Vec<Option<Write>> = {
            let mut q = wake
                .wait_while(lock.lock().unwrap(), |q| q.writes.is_empty())
                .unwrap();
            q.busy = true;
            std::mem::take(&mut q.writes)
                .into_iter()
                .map(Some)
                .collect()
        };
        for i in 0..writes.len() {
            let Some(mut w) = writes[i].take() else {
                continue;
            };
            if let Some(earlier) = failed.remove(&w.id) {
                w.data.carry(&earlier);
            }
            if let Some(later) = writes[i + 1..].iter_mut().flatten().find(|l| l.id == w.id) {
                later.data.carry(&w.data);
                crate::bench::log(
                    &w.id,
                    "save_superseded",
                    serde_json::json!({"from": format!("{}:{}", w.from.file(), w.from.line())}),
                );
                continue;
            }
            if let Err(e) = write_conversation(&w) {
                eprintln!("Couldn't save conversation {}: {e}", w.id);
                failed.insert(w.id, w.data);
            }
        }
        lock.lock().unwrap().busy = false;
        wake.notify_all();
    }
}

fn write_conversation(w: &Write) -> std::io::Result<()> {
    let conversations = conversations_dir();
    let path = conversations.join(&w.name);
    let tmp = conversations.join(format!("{}.tmp", w.id));
    let copies = w.data.messages.iter().any(|e| matches!(e, Entry::Disk(_)));
    let (old_path, old_ranges, lost) = {
        let d = lock_disk(&w.data.disk);
        (
            d.path.clone(),
            if copies { d.ranges.clone() } else { vec![] },
            d.lost,
        )
    };
    if copies && lost {
        return Err(std::io::Error::other(
            "another copy of the conversation wrote its file",
        ));
    }
    // (Only the writer changes the file: it is read without the lock.)
    let mut old = match (copies, old_path) {
        (false, _) => None,
        (true, Some(p)) => Some(std::fs::File::open(p)?),
        (true, None) => return Err(std::io::Error::other("no file to copy messages from")),
    };
    let written = std::fs::File::create(&tmp).and_then(|f| {
        let mut out = std::io::BufWriter::with_capacity(1 << 16, f);
        let ranges = w
            .data
            .write_to(&mut out, old.as_mut().map(|f| (f, old_ranges.as_slice())))?;
        std::io::Write::flush(&mut out)?;
        Ok(ranges)
    });
    drop(old);
    let renamed = written.and_then(|ranges| {
        let mut d = lock_disk(&w.data.disk);
        std::fs::rename(&tmp, &path)?;
        (d.path, d.ranges, d.written) = (Some(path), ranges, w.data.seq);
        Ok(())
    });
    if let Err(e) = renamed {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    own(&w.id, &w.data.disk);
    let old = FILES.lock().unwrap().insert(w.id.clone(), w.name.clone());
    let old = old.unwrap_or_else(|| format!("{}.json", w.id));
    if old != w.name {
        let _ = std::fs::remove_file(conversations.join(old));
    }
    crate::bench::log(
        &w.id,
        "save",
        serde_json::json!({"ms": w.started.elapsed().as_secs_f64() * 1000.0, "bytes": w.data.len(), "from": format!("{}:{}", w.from.file(), w.from.line())}),
    );
    Ok(())
}

/// Waits until every save made so far is on disk.
pub fn flush() {
    let (lock, wake) = &*QUEUE;
    drop(
        wake.wait_while(lock.lock().unwrap(), |q| !q.writes.is_empty() || q.busy)
            .unwrap(),
    );
}

/// Each conversation's file name as last loaded or saved, by id.
static FILES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);

/// Text fit for a Windows file name: characters it can't hold become
/// spaces, runs of spaces one, no leading or trailing dots or spaces.
fn clean_name(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    one_line(&s).trim_matches(['.', ' ']).to_string()
}

/// Deletes a conversation's file (AGENT_DELETE, and tests), and then its
/// pictures no other conversation names (`blobs::forget`). Gives the names
/// of the pictures it had.
pub fn remove_conversation(id: &str) -> std::collections::HashSet<String> {
    // (A save still waiting would write it again.)
    flush();
    let conversations = conversations_dir();
    let name = FILES.lock().unwrap().remove(id);
    // Closing a Freebuff conversation gives its hourly session back.
    let file = name.as_ref().and_then(|name| std::fs::read(conversations.join(name)).ok());
    let mut pictures = std::collections::HashSet::new();
    crate::blobs::names_in_json(file.as_deref().unwrap_or_default(), |n| {
        pictures.insert(n.to_string());
    });
    let freebuff = file
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|v| v["model"].as_str().map(crate::freebuff::serves))
        .unwrap_or(false);
    if freebuff {
        crate::freebuff::release();
    }
    if let Some(name) = name {
        let _ = std::fs::remove_file(conversations.join(name));
    }
    let _ = std::fs::remove_file(conversations.join(format!("{id}.json")));
    // Its REPL context, if it was in Code Mode.
    crate::code_mode::forget(id);
    // What its checker was sent and said.
    crate::agent::checker::forget(id);
    // Its swarm's board and roster, if it coordinated one.
    crate::swarm::remove(id);
    crate::blobs::forget(pictures.clone());
    pictures
}

/// Adds to `used` the pictures of `names` that a conversation's file names.
/// False when a file couldn't be read, or was renamed meanwhile: then others
/// may be in use too.
pub fn pictures_on_disk(names: &std::collections::HashSet<String>, used: &mut std::collections::HashSet<String>) -> bool {
    flush();
    let conversations = conversations_dir();
    let Ok(entries) = std::fs::read_dir(&conversations) else { return false };
    let mut files = std::collections::HashSet::new();
    for e in entries {
        let Ok(e) = e else { return false };
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".json") {
            files.insert(name);
        }
    }
    for name in &files {
        let Ok(text) = std::fs::read(conversations.join(name)) else { return false };
        crate::blobs::names_in_json(&text, |n| {
            if names.contains(n) {
                used.insert(n.to_string());
            }
        });
    }
    // (One saved under a new name while the folder was listed can be missing
    // from the list under both. One not there at all was removed by hand.)
    FILES.lock().unwrap().values().all(|name| files.contains(name) || !conversations.join(name).exists())
}

/// What `look` is given of a conversation as it is read: each message's
/// JSON, as the file has it.
pub type Look = dyn Fn(&mut Conversation, &[&[u8]]) + Sync;

/// Reads a conversation file: everything but its messages, which are only
/// located (`Messages::stored`), and `look` done to it while its bytes
/// are at hand. Pictures still in it as data are moved to their files
/// first (`blobs`), and the file written again without them, once.
#[cfg(test)]
pub fn read_conversation(path: &std::path::Path, look: &Look) -> Option<Conversation> {
    read_file(path, look).map(|r| r.0)
}

// A test that wants `read_file` to keep the heavy fields in the file, as
// the app does.
#[cfg(test)]
thread_local! {
    static FORCE_LAZY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `read_file`, and what the index keeps of it.
fn read_file(path: &std::path::Path, look: &Look) -> Option<(Conversation, Indexed)> {
    let buf = std::fs::read(path).ok()?;
    READING.set(Some((buf.as_ptr() as usize, buf.len())));
    // (Tests share one conversations folder and remove files from under each
    // other, so they read the fields eagerly unless a test asks for this.)
    #[cfg(test)]
    let lazy = FORCE_LAZY.with(|f| f.get());
    #[cfg(not(test))]
    let lazy = true;
    if lazy {
        LAZY_READ.set(true);
    }
    let c = serde_json::from_slice::<Conversation>(&buf);
    if lazy {
        LAZY_READ.set(false);
    }
    READING.set(None);
    let mut c = c.ok()?;
    let ranges = lock_disk(&c.messages.disk).ranges.clone();
    let raw: Vec<&[u8]> = ranges
        .iter()
        .map(|&(a, b)| &buf[a as usize..b as usize])
        .collect();
    if c.format.0 > 0 && raw.iter().any(|m| may_hold_picture(m)) {
        let moved: Vec<Option<Vec<u8>>> = raw
            .iter()
            .map(|m| {
                if !may_hold_picture(m) {
                    return None;
                }
                let mut v: Value = serde_json::from_slice(m).ok()?;
                crate::blobs::externalize(&mut v).then(|| serde_json::to_vec(&v).unwrap())
            })
            .collect();
        if moved.iter().any(Option::is_some) {
            let mut out = Vec::with_capacity(buf.len() / 4);
            let mut at = 0;
            for (&(a, b), m) in ranges.iter().zip(&moved) {
                if let Some(m) = m {
                    out.extend_from_slice(&buf[at..a as usize]);
                    out.extend_from_slice(m);
                    at = b as usize;
                }
            }
            out.extend_from_slice(&buf[at..]);
            // (Its time kept: of two files of one conversation, the one
            // saved last is the one kept.)
            let modified = std::fs::metadata(path).and_then(|m| m.modified());
            if write_atomic(path, &out).is_ok() {
                if let Ok(t) = modified {
                    let _ = std::fs::File::options()
                        .write(true)
                        .open(path)
                        .and_then(|f| f.set_modified(t));
                }
                drop(out);
                drop(raw);
                drop(buf);
                return read_file(path, look);
            }
        }
    }
    lock_disk(&c.messages.disk).path = Some(path.to_path_buf());
    c.bind_lazy();
    look(&mut c, &raw);
    // The heavy fields (marks, earlier, prefix) stay in the file; the index
    // keeps only their ranges.
    let field_ranges = [
        c.marks.deferred_range(),
        c.earlier.deferred_range(),
        c.prefix.deferred_range(),
    ];
    // The file without its messages' JSON or its heavy fields.
    let keep: Vec<(usize, usize)> = match (ranges.first(), ranges.last()) {
        (Some(&(first, _)), Some(&(_, last))) => vec![(0, first as usize), (last as usize, buf.len())],
        _ => vec![(0, buf.len())],
    };
    let removed: Vec<(u64, u64)> = field_ranges.iter().flatten().copied().collect();
    let meta = strip_fields(&buf, &keep, &removed);
    let indexed = Indexed {
        meta,
        ranges,
        lost_from: c.messages.lost_from,
        rewrites_from: c.messages.rewrites_from,
        fields: field_ranges,
    };
    Some((c, indexed))
}

/// What the index (`INDEX`) keeps of a conversation file, to start without
/// reading it again while it is unchanged: the file without its messages or
/// its lazy fields, where each message is in it, where its lazy fields are
/// in it, and what `look` found in them.
struct Indexed {
    meta: Vec<u8>,
    ranges: Vec<(u64, u64)>,
    lost_from: Option<usize>,
    rewrites_from: Option<usize>,
    /// Ranges in the file of marks, earlier and prefix (`Conversation::LAZY_FIELDS`).
    fields: [Option<(u64, u64)>; 3],
}

impl Indexed {
    /// The conversation it was made from (at `path`), its messages and lazy
    /// fields left on disk.
    fn conversation(&self, path: &std::path::Path) -> Option<Conversation> {
        READING.set(Some((self.meta.as_ptr() as usize, self.meta.len())));
        let c = serde_json::from_slice::<Conversation>(&self.meta);
        READING.set(None);
        let mut c = c.ok().filter(|c| c.messages.is_empty())?;
        c.messages = Messages::stored(self.ranges.clone());
        lock_disk(&c.messages.disk).path = Some(path.to_path_buf());
        (c.messages.lost_from, c.messages.rewrites_from) = (self.lost_from, self.rewrites_from);
        c.bind_lazy_with(self.fields);
        Some(c)
    }
}

/// The index of the conversation files, in their folder: for each file
/// (by name, size and time) what `Indexed` keeps, so that a start reads
/// only the files changed since the last. Written after each start, in
/// the background; a cache only (any file it doesn't match is read). What
/// `look` found depends on the rewriter (`rewrites::key`), which it is
/// kept under: an index made under another is no index.
const INDEX: &str = "index.bin";
const INDEX_MAGIC: &[u8] = b"OAKINDEX3\n";

/// A file's size and time, as the index tells them apart.
fn stamp(e: &std::fs::DirEntry) -> Option<(u64, u64)> {
    let m = e.metadata().ok()?;
    let t = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some((m.len(), t.as_nanos() as u64))
}

type Index = std::collections::HashMap<String, ((u64, u64), std::sync::Arc<Indexed>)>;

fn read_index() -> Index {
    std::fs::read(conversations_dir().join(INDEX))
        .map(|b| parse_index(&b, crate::rewrites::key()))
        .unwrap_or_default()
}

/// The index from its bytes (`index_bytes`), made under the rewriter's key
/// `key`; empty if they don't read or it was made under another.
fn parse_index(buf: &[u8], key: &str) -> Index {
    let mut out = std::collections::HashMap::new();
    let Some(mut r) = buf.strip_prefix(INDEX_MAGIC) else {
        return out;
    };
    let Some(r2) = r
        .strip_prefix(&(key.len() as u32).to_le_bytes()[..])
        .and_then(|r| r.strip_prefix(key.as_bytes()))
    else {
        return out;
    };
    r = r2;
    fn take<'a>(r: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, b) = r.split_at_checked(n)?;
        *r = b;
        Some(a)
    }
    let u64_ = |r: &mut &[u8]| take(r, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    let u32_ = |r: &mut &[u8]| take(r, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let opt = |v: u64| (v != u64::MAX).then_some(v as usize);
    let pair = |r: &mut &[u8]| -> Option<Option<(u64, u64)>> {
        let (a, b) = (u64_(r)?, u64_(r)?);
        Some((a != u64::MAX && b > a).then_some((a, b)))
    };
    let entry = |r: &mut &[u8]| -> Option<(String, (u64, u64), Indexed)> {
        let n = u32_(r)? as usize;
        let name = String::from_utf8(take(r, n)?.to_vec()).ok()?;
        let stamp = (u64_(r)?, u64_(r)?);
        let (lost_from, rewrites_from) = (opt(u64_(r)?), opt(u64_(r)?));
        let fields = [pair(r)?, pair(r)?, pair(r)?];
        let n = u32_(r)? as usize;
        let meta = take(r, n)?.to_vec();
        let n = u32_(r)? as usize;
        let mut ranges = Vec::with_capacity(n);
        let mut at = u64_(r)?;
        for _ in 0..n {
            let (gap, len) = (u32_(r)? as u64, u32_(r)? as u64);
            ranges.push((at + gap, at + gap + len));
            at += gap + len;
        }
        Some((
            name,
            stamp,
            Indexed {
                meta,
                ranges,
                lost_from,
                rewrites_from,
                fields,
            },
        ))
    };
    while !r.is_empty() {
        let Some((name, stamp, i)) = entry(&mut r) else {
            return Default::default();
        };
        out.insert(name, (stamp, std::sync::Arc::new(i)));
    }
    out
}

fn write_index(entries: &[(String, (u64, u64), std::sync::Arc<Indexed>)], key: &str) {
    let _ = write_atomic_unsynced(&conversations_dir().join(INDEX), index_bytes(entries, key));
}

fn index_bytes(entries: &[(String, (u64, u64), std::sync::Arc<Indexed>)], key: &str) -> Vec<u8> {
    let mut out = INDEX_MAGIC.to_vec();
    out.extend((key.len() as u32).to_le_bytes());
    out.extend(key.as_bytes());
    let opt = |v: Option<usize>| v.map_or(u64::MAX, |v| v as u64);
    for (name, (size, time), i) in entries {
        out.extend((name.len() as u32).to_le_bytes());
        out.extend(name.as_bytes());
        out.extend(size.to_le_bytes());
        out.extend(time.to_le_bytes());
        out.extend(opt(i.lost_from).to_le_bytes());
        out.extend(opt(i.rewrites_from).to_le_bytes());
        for f in &i.fields {
            let (a, b) = match f {
                Some((a, b)) => (*a, *b),
                None => (u64::MAX, u64::MAX),
            };
            out.extend(a.to_le_bytes());
            out.extend(b.to_le_bytes());
        }
        out.extend((i.meta.len() as u32).to_le_bytes());
        out.extend(&i.meta);
        out.extend((i.ranges.len() as u32).to_le_bytes());
        out.extend(0u64.to_le_bytes());
        let mut at = 0;
        for &(a, b) in &i.ranges {
            out.extend(((a - at) as u32).to_le_bytes());
            out.extend(((b - a) as u32).to_le_bytes());
            at = b;
        }
    }
    out
}

/// Whether a message's JSON may hold a picture's data.
fn may_hold_picture(m: &[u8]) -> bool {
    use memchr::memmem::find;
    find(m, br#""type":"image""#).is_some() && find(m, br#""data":""#).is_some()
}

/// Reads conversation files on every core, the biggest first; in `files`'
/// order. Those unchanged since the index was written aren't read: the
/// index has what is needed of them (`Indexed`). The index is then written
/// again, in the background, when anything changed.
fn read_all(files: &[std::fs::DirEntry], look: &Look) -> Vec<Option<Conversation>> {
    let index = read_index();
    let stamps: Vec<Option<(u64, u64)>> = files.iter().map(stamp).collect();
    let names: Vec<String> = files
        .iter()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .collect();
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(stamps[i].map_or(0, |s| s.0)));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let read = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(files.len())
        .max(1);
    let bytes: u64 = stamps.iter().flatten().map(|s| s.0).sum();
    type Got = (usize, Option<(Conversation, std::sync::Arc<Indexed>)>);
    let mut parsed: Vec<Got> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut out = vec![];
                    while let Some(&i) =
                        order.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        let path = files[i].path();
                        let known = index
                            .get(&names[i])
                            .filter(|(st, _)| Some(*st) == stamps[i])
                            .map(|(_, x)| x.clone())
                            .and_then(|x| Some((x.conversation(&path)?, x)));
                        let got = match known {
                            Some((c, x)) => Some((c, x)),
                            None => {
                                read.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                read_file(&path, look).map(|(c, x)| (c, std::sync::Arc::new(x)))
                            }
                        };
                        out.push((i, got));
                    }
                    out
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    let read = read.into_inner();
    crate::startup::note(format!(
        "Conversation files: {} ({:.1} MB), {read} read (the rest as indexed) on {threads} threads",
        files.len(),
        bytes as f64 / 1e6
    ));
    parsed.sort_by_key(|p| p.0);
    // (Restamped: a file moved out of its pictures was written again.)
    let entries: Vec<(String, (u64, u64), std::sync::Arc<Indexed>)> = parsed
        .iter()
        .filter_map(|(i, got)| {
            Some((
                names[*i].clone(),
                stamp(&files[*i]).or(stamps[*i])?,
                got.as_ref()?.1.clone(),
            ))
        })
        .collect();
    if read > 0 || entries.len() != index.len() {
        let key = crate::rewrites::key();
        std::thread::spawn(move || write_index(&entries, key));
    }
    parsed.into_iter().map(|p| p.1.map(|g| g.0)).collect()
}

/// `load_conversations_then`, looking at nothing.
#[cfg(any(test, feature = "test-support"))]
pub fn load_conversations() -> Vec<Conversation> {
    load_conversations_then(&|_, _| {})
}

/// Every saved conversation (its messages left on disk until looked at),
/// with `look` done to each as soon as it is read, on the thread that
/// read it (while its file's JSON is at hand). A conversation found under
/// two names (OAK stopped between writing the new file and removing the
/// old one) is loaded from the one saved last.
pub fn load_conversations_then(look: &Look) -> Vec<Conversation> {
    flush();
    let mut found: std::collections::HashMap<
        String,
        (std::time::SystemTime, String, Conversation),
    > = Default::default();
    let mut stale = vec![];
    if let Ok(entries) = std::fs::read_dir(conversations_dir()) {
        let files: Vec<_> = entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .collect();
        for (e, c) in files.iter().zip(read_all(&files, look)) {
            let Some(c) = c else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let meta = e.metadata();
            let at = meta
                .as_ref()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            match found.get(&c.id) {
                Some((t, _, _)) if *t >= at => stale.push(name),
                earlier => {
                    stale.extend(earlier.map(|e| e.1.clone()));
                    found.insert(c.id.clone(), (at, name, c));
                }
            }
        }
    }
    let conversations = conversations_dir();
    for name in stale {
        let _ = std::fs::remove_file(conversations.join(name));
    }
    let mut out = vec![];
    for (id, (_, name, mut c)) in found {
        // A transcript in an older format is upgraded, a copy of the file as
        // it was kept first (once: an earlier copy is the original). Without
        // its copy, it is written only when it changes anyway.
        let upgraded = c.upgrade() && {
            let backup = backup_dir().join(&name);
            backup.exists()
                || std::fs::create_dir_all(backup_dir())
                    .and_then(|_| std::fs::copy(conversations.join(&name), &backup))
                    .is_ok()
        };
        // Files from before transcripts were named after their sessions
        // get their name now.
        let renamed = name != c.file_name();
        read_from(&id, &c.messages.disk);
        FILES.lock().unwrap().insert(id, name);
        if renamed || upgraded {
            c.save();
        }
        out.push(c);
    }
    // The files renamed above are on disk by the time this returns.
    flush();
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    Sidebar,
    TopBar,
    TopBarMax,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SplitSide {
    Left,
    Right,
    Up,
    Down,
}

fn make_split_room(shares: &mut [&mut f32]) -> f32 {
    let n = shares.len() as f32;
    shares.iter_mut().for_each(|s| **s *= n / (n + 1.0));
    1.0 / (n + 1.0)
}

impl SplitView {
    pub fn has(&self, id: &str) -> bool {
        self.ids().any(|c| c == id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().flat_map(|c| c.panes.iter().map(|p| p.conv.as_str()))
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        for c in &mut self.columns {
            c.panes.retain(|p| keep(&p.conv));
            let all: f32 = c.panes.iter().map(|p| p.share).sum();
            c.panes.iter_mut().for_each(|p| p.share /= all);
        }
        self.columns.retain(|c| !c.panes.is_empty());
        let all: f32 = self.columns.iter().map(|c| c.share).sum();
        self.columns.iter_mut().for_each(|c| c.share /= all);
    }

    pub fn put(&mut self, id: &str, beside: &str, side: SplitSide) {
        if id == beside || !self.has(beside) {
            return;
        }
        self.retain(|c| c != id);
        let Some((c, r)) = self.columns.iter().enumerate().find_map(|(c, col)| {
            Some((c, col.panes.iter().position(|p| p.conv == beside)?))
        }) else {
            return;
        };
        let after = matches!(side, SplitSide::Right | SplitSide::Down) as usize;
        if matches!(side, SplitSide::Left | SplitSide::Right) {
            let share = make_split_room(&mut self.columns.iter_mut().map(|c| &mut c.share).collect::<Vec<_>>());
            self.columns.insert(c + after, SplitColumn { share, panes: vec![SplitPane { conv: id.into(), share: 1.0 }] });
        } else {
            let panes = &mut self.columns[c].panes;
            let share = make_split_room(&mut panes.iter_mut().map(|p| &mut p.share).collect::<Vec<_>>());
            panes.insert(r + after, SplitPane { conv: id.into(), share });
        }
    }

    pub fn rects(&self, area: eframe::egui::Rect) -> Vec<(String, eframe::egui::Rect)> {
        let mut out = vec![];
        let mut x = area.left();
        for (i, c) in self.columns.iter().enumerate() {
            let right = if i + 1 == self.columns.len() { area.right() } else { (x + c.share * area.width()).round() };
            let mut y = area.top();
            for (j, p) in c.panes.iter().enumerate() {
                let bottom = if j + 1 == c.panes.len() { area.bottom() } else { (y + p.share * area.height()).round() };
                out.push((p.conv.clone(), eframe::egui::Rect::from_min_max(eframe::egui::pos2(x, y), eframe::egui::pos2(right, bottom))));
                y = bottom;
            }
            x = right;
        }
        out
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "oak".into(),
            oak: None,
            font: "plex".into(),
            folder: String::new(),
            provider: None,
            model: String::new(),
            effort: "medium".into(),
            role: String::new(),
            custom_prompts: vec![],
            extra_instructions: String::new(),
            extra_instructions_on: false,
            load_instructions: false,
            checker: Default::default(),
            tool_policy: Default::default(),
            freebuff_native_tools: false,
            rolling: true,
            roll_trigger: crate::rolling::DEFAULT.trigger,
            roll_keep: crate::rolling::DEFAULT.keep,
            roll_recent: crate::rolling::DEFAULT_RECENT,
            quick_trigger: 0,
            local_summarizer: "local".into(),
            cache: "auto".into(),
            threads: false,
            keep_alive: true,
            cache_diagnostics: true,
            auto_approve_attachments: false,
            rotation: true,
            zoom: 1.0,
            click_zoom: false,
            touchpad_speed: 3.0,
            tabs: vec![],
            notes_alert: true,
            notes_limit: crate::agent::DEFAULT_NOTES_LIMIT,
            title_model: crate::openrouter::TITLE_CHOICES[0].0.into(),
            or_routing: "balanced".into(),
            model_route: String::new(),
            or_models: vec![],
            paused_on_close: vec![],
            scratch_clear: 0,
            chat_sort: String::new(),
            wallpaper: String::new(),
            mix_provider: None,
            mix_model: String::new(),
            mix_effort: "medium".into(),
            mix_max_help: 3,
            look: 0,
            pins: Default::default(),
            split_views: vec![],
            chat_icons: Default::default(),
            plugin_icons: Default::default(),
            side_width: 240.0,
            side_shut: false,
            side_folders: false,
            top_bar: false,
            top_bar_max: false,
            title_spot: "right".into(),
            dictation_model: String::new(),
            dictation_language: String::new(),
            dictation_no_fillers: false,
            spinner: String::new(),
            snow: true,
            festive: true,
            chat_folders: vec![],
            temporary: vec![],
            session_info: false,
            info_width: crate::workbench_info::WIDTH,
            normal_compaction: false,
            remote: false,
            remote_id: String::new(),
            remote_apart: true,
            peers: true,
        }
    }
}

pub fn load_settings() -> Settings {
    let path = dir().join("settings.json");
    let Ok(data) = std::fs::read(&path) else {
        let mut s = Settings::default();
        s.take_look();
        return s;
    };
    let mut s: Settings = serde_json::from_slice(&data).unwrap_or_else(|_| {
        // Keep what was unreadable, instead of the next save overwriting it.
        let _ = std::fs::rename(&path, dir().join("settings.json.unreadable"));
        Settings::default()
    });
    s.name_theme();
    s.take_look();
    s
}

/// The wallpaper the Workbench look starts with, when the folder has it.
const LOOK_WALLPAPER: &str = "sunset-lake-2.webp";

impl Settings {
    /// Moves a file from before the Workbench look to it, once: from
    /// Oak's own theme and font (another theme or font picked stays), with
    /// its wallpaper when that file is in the wallpapers folder. Picking
    /// Oak Classic in Settings afterwards sticks.
    fn take_look(&mut self) {
        if self.look > 0 {
            return;
        }
        self.look = 1;
        if self.theme != "oak" {
            return;
        }
        self.theme = crate::workbench::ID.into();
        if self.font == "plex" {
            self.font = crate::workbench::FONT.into();
        }
        if dir().join("wallpapers").join(LOOK_WALLPAPER).is_file() {
            self.wallpaper = LOOK_WALLPAPER.into();
        }
    }

    pub fn navigation(&self) -> Navigation {
        // (A phone's has the sidebar, as a drawer: `workbench_phone.rs`.)
        if crate::look::narrow() {
            return Navigation::Sidebar;
        }
        match (self.top_bar, self.top_bar_max) {
            (true, true) => Navigation::TopBarMax,
            (true, false) => Navigation::TopBar,
            (false, _) => Navigation::Sidebar,
        }
    }

    pub fn set_navigation(&mut self, mode: Navigation) {
        self.top_bar = mode != Navigation::Sidebar;
        self.top_bar_max = mode == Navigation::TopBarMax;
    }

    /// The Workbench look's sidebar is there, and not shut.
    pub fn side_shown(&self) -> bool {
        !self.top_bar && !self.side_shut && !crate::look::narrow()
    }

    /// A file from before themes had ids says only whether the theme is
    /// Oak's: the other was Claude's (which a plugin brings now).
    fn name_theme(&mut self) {
        if self.theme.is_empty() {
            self.theme = if self.oak == Some(false) {
                "claude"
            } else {
                "oak"
            }
            .into();
        }
        self.oak = None;
    }
}

pub fn save_settings(s: &Settings) {
    let _ = write_json(&dir().join("settings.json"), s);
}

#[cfg(test)]
mod tests {
    /// A snapshot holds the messages as they were when it was taken, though
    /// the file is written again before it is read (a save renames a new file
    /// into place, which an open snapshot mustn't stop), and reads nothing
    /// while it is taken.
    #[test]
    fn a_snapshot_reads_the_messages_as_they_were() {
        let file = conversations_dir().join(format!("unit-test-snapshot-{}.json", crate::api::now_ms()));
        use serde_json::json;
        let messages: Vec<Value> = (0..800)
            .map(|i| json!({"role": if i % 2 == 0 { "user" } else { "assistant" }, "content": [{"type": "text", "text": format!("m{i}")}]}))
            .collect();
        let mem = Conversation { messages: messages.clone().into(), ..Default::default() };
        std::fs::write(&file, serde_json::to_vec(&mem).unwrap()).unwrap();
        let mut read = read_conversation(&file, &|_, _| {}).unwrap();
        // The newest messages held, as an open conversation has them.
        read.messages.load_from(700);
        let snap = read.messages.snapshot();
        assert!(matches!(snap.head, Unheld::File(..)), "taking it read nothing");
        let other = Conversation { messages: vec![json!({"role": "user", "content": "changed"})].into(), ..Default::default() };
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&other).unwrap()).unwrap();
        std::fs::rename(&tmp, &file).expect("a save goes ahead while a snapshot is open");
        assert_eq!(snap.read(), messages);
        let _ = std::fs::remove_file(&file);
    }


    /// A save writes what serializing the whole conversation would, however
    /// its messages changed since the last one (only those are redone, the
    /// rest copied from the file).
    #[test]
    fn save_writes_the_whole_conversation() {
        use serde_json::json;
        let mut c = super::Conversation {
            id: format!("unit-test-whole-{}", crate::api::now_ms()),
            title: "\"messages\":[] in a title".into(),
            messages: vec![
                json!({"role": "user", "content": [{"type": "text", "text": "\"messages\":[1]"}]}),
            ]
            .into(),
            ..Default::default()
        };
        let same = |c: &super::Conversation| {
            c.save();
            flush();
            let on_disk = std::fs::read_to_string(conversations_dir().join(c.file_name())).unwrap();
            assert_eq!(on_disk, serde_json::to_string(c).unwrap());
        };
        same(&c);
        c.messages
            .push(json!({"role": "assistant", "content": [{"type": "text", "text": "two"}]}));
        c.messages
            .push(json!({"role": "user", "content": [{"type": "text", "text": "three"}]}));
        same(&c);
        c.messages.last_mut().unwrap()["content"][0]["text"] = json!("three, changed");
        same(&c);
        c.messages[0]["content"][0]["text"] = json!("one, changed");
        same(&c);
        if let Some(m) = c.messages.get_mut(1) {
            m["content"][0]["text"] = json!("two, changed");
        }
        same(&c);
        c.messages.truncate(2);
        c.notes.push(super::Note {
            id: 1,
            text: "a note".into(),
            rewrite: None,
        });
        same(&c);
        c.messages.iter_mut().for_each(|m| m["seen"] = json!(true));
        same(&c);
        // Saves made faster than they are written: each carries what the
        // one before changed.
        for i in 0..5 {
            c.messages.push(json!({"role": "assistant", "content": [{"type": "text", "text": format!("quick {i}")}]}));
            c.save();
        }
        same(&c);
        let loaded = load_conversations()
            .into_iter()
            .find(|l| l.id == c.id)
            .unwrap();
        assert!(
            !loaded.messages.loaded(),
            "only the metadata is read at start"
        );
        assert_eq!(loaded.messages.len(), c.messages.len());
        assert_eq!(loaded.messages.last(), c.messages.last());
        assert_eq!(loaded.messages, c.messages);
        same(&loaded);
        remove_conversation(&c.id);
    }


    /// An opened conversation holds its last messages; earlier ones are
    /// read as they are needed, and let go again once on disk as they are.
    #[test]
    fn messages_are_held_from_the_end() {
        use serde_json::json;
        let big = "x".repeat(10_000);
        let msg = |i: usize| match i % 2 {
            0 => {
                json!({"role": "user", "content": [{"type": "text", "text": format!("{i} {big}")}]})
            }
            _ => {
                json!({"role": "assistant", "content": [{"type": "text", "text": format!("{i}")}]})
            }
        };
        let all: Vec<Value> = (0..1000).map(msg).collect();
        let c = Conversation {
            id: format!("unit-test-window-{}", crate::api::now_ms()),
            messages: all.clone().into(),
            ..Default::default()
        };
        c.save();
        flush();
        let mut l = load_conversations()
            .into_iter()
            .find(|l| l.id == c.id)
            .unwrap();
        assert_eq!((l.messages.len(), l.messages.base()), (1000, 1000));
        let base = l.messages.iter().count() - l.messages.iter().filter(|m| !m.is_null()).count();
        assert_eq!(base, l.messages.base());
        assert!(
            (600..=1000 - WINDOW_MIN).contains(&base),
            "a window's worth: {base}"
        );
        assert_eq!(l.messages[999], all[999]);
        assert!(l.messages[base - 1].is_null());
        assert!(l.messages.load_earlier());
        let earlier = l.messages.base();
        assert!(earlier < base && l.messages[earlier..] == all[earlier..]);
        assert_eq!(l.messages.read_range(0, 3), all[..3].to_vec());
        // A change to a message on disk only reads it first.
        l.messages[5]["content"][0]["text"] = json!("five");
        assert_eq!(l.messages.base(), 5);
        assert!(!l.messages.forget_before(900), "not on disk as it is yet");
        l.save();
        flush();
        assert!(l.messages.forget_before(900));
        assert_eq!(l.messages.base(), 900);
        assert!(l.messages[899].is_null());
        l.messages.push(msg(1000));
        l.save();
        flush();
        let mut want = all.clone();
        want[5]["content"][0]["text"] = json!("five");
        want.push(msg(1000));
        assert_eq!(l.messages, want);
        // Cut back before what is held: a window before the cut is read.
        l.messages.truncate(300);
        assert!(l.messages.base() < 300 && l.messages[299] == want[299]);
        l.save();
        flush();
        let again = load_conversations()
            .into_iter()
            .find(|a| a.id == c.id)
            .unwrap();
        assert_eq!(again.messages, want[..300].to_vec());
        remove_conversation(&c.id);
    }

    /// Pictures saved in a transcript as data move to their files at the
    /// next start; what a request sends of them is as it was.
    #[test]
    fn pictures_move_out_of_transcripts() {
        use base64::Engine;
        use serde_json::json;
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([1, 2, 3, 255]),
        ));
        let mut png = std::io::Cursor::new(vec![]);
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
        let id = format!("unit-test-pictures-{}", crate::api::now_ms());
        let msgs = vec![
            json!({"role": "user", "content": [{"type": "text", "text": "look"}, {"type": "image", "media_type": "image/png", "data": data}]}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "seen"}]}),
        ];
        let mut v = serde_json::to_value(Conversation {
            id: id.clone(),
            ..Default::default()
        })
        .unwrap();
        v["messages"] = json!(msgs);
        let path = conversations_dir().join(format!("{id}.json"));
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        let c = load_conversations()
            .into_iter()
            .find(|c| c.id == id)
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&data) && text.contains("\"blob\""), "{text}");
        let b = &c.messages[0]["content"][1];
        assert_eq!(crate::blobs::data_of(b).unwrap(), data);
        let mut sent = c.messages.to_vec();
        crate::blobs::inline(&mut sent);
        assert_eq!(sent, msgs);
        remove_conversation(&id);
    }


    #[test]
    fn atomic_writes_replace_whole_and_leave_nothing_behind() {
        let d = crate::temp_dir().join(format!("oak-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("settings.json");
        write_atomic(&p, b"old").unwrap();
        write_atomic(&p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        write_private(&p, b"secret").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"secret");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    use super::*;


    /// Of two files with one id, the one saved last is kept, on disk too,
    /// whichever of them the folder lists first.
    #[test]
    fn two_names_keep_the_newer_file() {
        for newer_first in [false, true] {
            let id = format!("unit-test-twice-{}-{newer_first}", crate::api::now_ms());
            let old = Conversation {
                id: id.clone(),
                title: "Old".into(),
                ..Default::default()
            };
            let new = Conversation {
                id: id.clone(),
                title: "New".into(),
                ..Default::default()
            };
            let (a, b) = (
                conversations_dir().join(format!("a - {id}.json")),
                conversations_dir().join(format!("b - {id}.json")),
            );
            let (newer, older) = if newer_first { (&a, &b) } else { (&b, &a) };
            std::fs::write(older, serde_json::to_vec(&old).unwrap()).unwrap();
            std::fs::write(newer, serde_json::to_vec(&new).unwrap()).unwrap();
            let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
            std::fs::File::options()
                .write(true)
                .open(older)
                .unwrap()
                .set_modified(past)
                .unwrap();
            let loaded = load_conversations()
                .into_iter()
                .find(|c| c.id == id)
                .unwrap();
            assert_eq!(loaded.title, "New");
            assert!(!older.exists(), "the older file goes");
            let kept = conversations_dir().join(loaded.file_name());
            let on_disk: Conversation =
                serde_json::from_slice(&std::fs::read(&kept).unwrap()).unwrap();
            assert_eq!(on_disk.title, "New", "the newer content stays on disk");
            remove_conversation(&id);
        }
    }

}
