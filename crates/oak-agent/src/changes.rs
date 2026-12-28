// Files changed on disk by someone else: OAK remembers the files the model
// read, wrote or edited, and before the next request tells it which of
// them changed since (the user saved over one, a formatter ran, ...), with
// the changed lines, so it doesn't work from a stale copy or undo them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Files bigger than this are watched by size and time only (no diff).
const MAX_TEXT: u64 = 1_000_000;
/// Lines of context around a change.
const CONTEXT: usize = 3;
/// Changed lines shown per file at most.
const MAX_LINES: usize = 45;

#[derive(Clone, Debug, PartialEq)]
struct Snap {
    path: PathBuf,
    mtime: Option<SystemTime>,
    len: u64,
    /// The content as OAK last saw it, for a diff (text files only).
    text: Option<String>,
}

impl Snap {
    fn from_meta(path: &Path, meta: std::fs::Metadata) -> Snap {
        let text = (meta.len() <= MAX_TEXT).then(|| std::fs::read(path).ok().and_then(|b| String::from_utf8(b).ok())).flatten();
        Snap { path: path.to_path_buf(), mtime: meta.modified().ok(), len: meta.len(), text }
    }

    fn take(path: &Path) -> Option<Snap> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Snap::from_meta(path, meta))
    }
}

/// A file that changed on disk.
#[derive(Debug, PartialEq)]
pub enum Change {
    /// With the changed lines (numbered as in the file now), when OAK
    /// knew the old text.
    Modified(PathBuf, Option<String>),
    Deleted(PathBuf),
}

impl Change {
    pub fn path(&self) -> &Path {
        match self {
            Change::Modified(p, _) | Change::Deleted(p) => p,
        }
    }
}

/// The files the model has seen, as it last saw them.
#[derive(Default)]
pub struct Tracked {
    files: HashMap<String, Snap>,
}

fn key(path: &Path) -> String {
    crate::tools::path_key(path)
}

impl Tracked {
    /// After READ, WRITE or EDIT: the file as the model now knows it.
    pub fn record(&mut self, path: &Path) {
        match Snap::take(path) {
            Some(s) => self.files.insert(key(path), s),
            None => self.files.remove(&key(path)),
        };
    }

    /// Takes in whatever changed without reporting it: OAK's own commands
    /// did it. Files whose size and time are as recorded are not read
    /// again: nothing changed them (as in `check`).
    pub fn refresh(&mut self) {
        self.files.retain(|_, snap| {
            let Ok(meta) = std::fs::metadata(&snap.path) else {
                return false;
            };
            if meta.modified().ok() == snap.mtime && meta.len() == snap.len {
                return true;
            }
            let path = snap.path.clone();
            match Snap::take(&path) {
                Some(new) => {
                    *snap = new;
                    true
                }
                None => false,
            }
        });
    }

    /// The files that changed since, which then count as seen.
    pub fn check(&mut self) -> Vec<Change> {
        let mut out = vec![];
        let mut keys: Vec<String> = self.files.keys().cloned().collect();
        keys.sort();
        for k in keys {
            let old = &self.files[&k];
            let Ok(meta) = std::fs::metadata(&old.path) else {
                out.push(Change::Deleted(old.path.clone()));
                self.files.remove(&k);
                continue;
            };
            if meta.modified().ok() == old.mtime && meta.len() == old.len {
                continue;
            }
            let Some(new) = Snap::take(&old.path) else { continue };
            let change = match (&old.text, &new.text) {
                (Some(a), Some(b)) if a == b => None, // touched, not changed
                (Some(a), Some(b)) => Some(Change::Modified(new.path.clone(), Some(diff(a, b)))),
                _ => Some(Change::Modified(new.path.clone(), None)),
            };
            out.extend(change);
            self.files.insert(k, new);
        }
        out
    }
}

/// The changed part of `new`, numbered like READ's output, with a few lines
/// around it; lines only removed are said so.
pub fn diff(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let max_suf = a.len().min(b.len()) - pre;
    let suf = a.iter().rev().zip(b.iter().rev()).take(max_suf).take_while(|(x, y)| x == y).count();
    let (gone, added) = (a.len() - pre - suf, b.len() - pre - suf);
    let from = pre.saturating_sub(CONTEXT);
    let to = (b.len() - suf + CONTEXT).min(b.len());
    let mut out = String::new();
    if added == 0 && gone > 0 {
        out += &format!("({gone} line{} removed after line {pre})\n", crate::plural(gone));
    }
    for (i, line) in b.iter().enumerate().take(to).skip(from) {
        if i - from >= MAX_LINES {
            out += &format!("[{} more changed lines; READ the file to see them]\n", to - i);
            break;
        }
        out += &format!("{:>6}\t{line}\n", i + 1);
    }
    if gone > 0 && added > 0 {
        out += &format!("({gone} old line{} replaced)\n", if gone == 1 { " was" } else { "s were" });
    }
    out
}

/// `p` with `.` and `..` resolved lexically, as notices show it.
fn flat(p: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// The message to the model about changed files.
pub fn message(changes: &[Change]) -> String {
    let mut s = String::from("<system-reminder>\n");
    for c in changes {
        match c {
            Change::Modified(p, Some(d)) => s += &format!(
                "Note: {} was modified, either by the user or by a linter. This change was intentional, so make sure to take it \
                 into account as you proceed (ie. don't revert it unless the user asks you to). Don't tell the user this, since \
                 they are already aware. Here are the relevant changes (shown with line numbers):\n{d}\n",
                flat(p).display()
            ),
            Change::Modified(p, None) => s += &format!(
                "Note: {} was modified, either by the user or by a linter, since you last read or wrote it. This change was \
                 intentional, so don't revert it unless the user asks you to. READ it again before you rely on its contents or edit it.\n\n",
                flat(p).display()
            ),
            Change::Deleted(p) => s += &format!(
                "Note: {} was deleted, either by the user or by another program, since you last read or wrote it. Don't recreate \
                 it unless the user asks you to.\n\n",
                flat(p).display()
            ),
        }
    }
    s.trim_end().to_string() + "\n</system-reminder>"
}
