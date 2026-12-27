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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_flatten_paths() {
        let m = message(&[Change::Deleted("/home/sam/wave/../oak/./README.md".into())]);
        let sep = std::path::MAIN_SEPARATOR;
        assert!(m.contains(&format!("Note: {sep}home{sep}sam{sep}oak{sep}README.md was deleted")), "{m}");
    }

    #[test]
    fn diffs_show_the_changed_lines() {
        let old = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let new = old.replace("line 10", "LINE TEN\nand more");
        assert_eq!(diff(&old, &new), "     7\tline 7\n     8\tline 8\n     9\tline 9\n    10\tLINE TEN\n    11\tand more\n    12\tline 11\n    13\tline 12\n    14\tline 13\n(1 old line was replaced)\n");
        let new = old.replace("line 2\n", "").replace("line 3\n", "");
        assert_eq!(diff(&old, &new), "(2 lines removed after line 1)\n     1\tline 1\n     2\tline 4\n     3\tline 5\n     4\tline 6\n");
        assert_eq!(diff("a", "a\nb"), "     1\ta\n     2\tb\n");
        assert_eq!(diff("", "x"), "     1\tx\n");
    }

    #[test]
    fn refresh_takes_in_changes_and_deletions() {
        let folder = crate::temp_dir().join(format!("oak-refresh-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (a, b) = (folder.join("a.txt"), folder.join("b.txt"));
        std::fs::write(&a, "one\n").unwrap();
        std::fs::write(&b, "two\n").unwrap();
        let mut t = Tracked::default();
        t.record(&a);
        t.record(&b);
        // A change taken in by refresh is not reported, and is what later diffs use.
        std::fs::write(&a, "one\ntwo\n").unwrap();
        t.refresh();
        assert!(t.check().is_empty());
        std::fs::write(&a, "one\nTWO\n").unwrap();
        let changes = t.check();
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(matches!(&changes[0], Change::Modified(p, Some(d)) if p == &a && d.contains("TWO")));
        // A file deleted and then refreshed is no longer tracked (as record did).
        std::fs::remove_file(&b).unwrap();
        t.refresh();
        assert!(t.check().is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }
}

#[cfg(test)]
mod l09_bench {
    use super::*;

    #[test]
    #[ignore]
    fn bench_refresh() {
        use std::time::Instant;
        let folder = crate::temp_dir().join(format!("oak-l09-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut tracked = Tracked::default();
        for i in 0..200 {
            let p = folder.join(format!("f{i}.rs"));
            std::fs::write(&p, "fn main() {}\n".repeat(400)).unwrap();
            tracked.record(&p);
        }
        let mut times = vec![];
        for _ in 0..21 {
            let t = Instant::now();
            tracked.refresh();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        println!("Tracked::refresh 200 files (5 kB each): median {:.3} ms, min {:.3} ms", times[10], times[0]);
        let t = Instant::now();
        let changed = tracked.check().len();
        println!("Tracked::check after refresh: {:.3} ms ({changed} changed)", t.elapsed().as_secs_f64() * 1000.0);
        // One file changed: refresh must take it in without reporting it.
        std::fs::write(folder.join("f7.rs"), "fn main() { let x = 1; }\n".repeat(400)).unwrap();
        let t = Instant::now();
        tracked.refresh();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let changed = tracked.check();
        println!("Tracked::refresh with 1 of 200 changed: {ms:.3} ms; check then reports {} changed", changed.len());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
