//! `oak --size`: fast, parallel directory sizes for agents (the `oak-size`
//! and `oakdu` wrappers in `toolbin`), and the scanner `scratch` uses for
//! scratchpads.
//!
//! One shared queue of directory nodes is worked through by a small thread
//! pool (`measure_many` measures many roots in one pool; `scan`/`scan_many`
//! keep the tree for listings). Each folder is read once; on Windows a
//! single batched `FindFirstFileExW`/`FindNextFileW` walk gives every
//! entry's size, attributes and time without opening each file, while other
//! systems use `read_dir` and `symlink_metadata`. Links are counted, never
//! followed. `bytes` is the length of non-folder entries (as `du` counts
//! it), `files` counts those entries, `dirs` counts the folders including
//! the root itself, and `newest_ms` is the newest modification time of the
//! root and everything in it. Unreadable folders and entries are skipped.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::UNIX_EPOCH;

/// The most worker threads a scan starts.
const MAX_WORKERS: usize = 16;
const DEFAULT_DEPTH: usize = 1;
const DEFAULT_TOP: usize = 20;

const USAGE: &str = "\
usage: oak --size [options] [path...]
       oak-size|oakdu [options] [path...]

Measures each path (default .) in parallel; links are counted, never followed.
Prints each path's total, then its entries, largest first.

  -d, --depth N   levels of children to list (default 1; 0: total only)
  -n, --top N     entries listed per folder (default 20; 0: all)
  -f, --files     list files too (folders only by default)
  -b, --bytes     raw byte counts instead of human sizes
  -j, --json      JSON: array of {path, bytes, files, dirs, newest_ms, children}
  -h, --help      show this help
  -V, --version   show Oak's version
";

/// What one root holds: bytes of non-folder entries, their count, folders
/// (including the root) and the newest modification time (ms since 1970).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measure {
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub newest_ms: i64,
}

/// A scanned folder (or file) for `oak --size`'s output: totals, plus the
/// listed entries (largest first, limited by depth and top).
#[derive(Clone, Debug)]
pub struct Tree {
    pub path: PathBuf,
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub newest_ms: i64,
    pub entries: Vec<TreeEntry>,
    /// Entries at this level hidden by the top limit.
    pub hidden: usize,
}

#[derive(Clone, Debug)]
pub struct TreeEntry {
    pub path: PathBuf,
    pub dir: bool,
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub newest_ms: i64,
    pub entries: Vec<TreeEntry>,
    pub hidden: usize,
}

struct RawEntry {
    path: PathBuf,
    is_dir: bool,
    node: Option<usize>,
    bytes: u64,
    newest_ms: i64,
}

struct Node {
    path: PathBuf,
    parent: Option<usize>,
    depth: usize,
    bytes: u64,
    files: u64,
    dirs: u64,
    newest_ms: i64,
    /// Direct entries, kept only for nodes above the listing depth.
    entries: Vec<RawEntry>,
}

struct Shared {
    nodes: Vec<Node>,
    queue: VecDeque<usize>,
    active: usize,
}

/// One entry found in a folder, as `read_dir` or the Windows finder sees it.
struct Found {
    name: OsString,
    /// Already built by the non-Windows walker (which needed it to stat).
    path: Option<PathBuf>,
    is_dir: bool,
    bytes: u64,
    newest_ms: i64,
}

fn ms_of(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Reads one folder into `found`, skipping `.` and `..` and unreadable
/// entries. Windows uses the find data directly, with no handle per entry.
#[cfg(windows)]
fn read_folder(dir: &Path, found: &mut Vec<Found>) {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::{FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch,
        FindFirstFileExW, FindNextFileW, WIN32_FIND_DATAW,
    };

    // FindFirstFileExW wants a wildcard and backslashes; verbatim paths are
    // needed only past the classic MAX_PATH.
    let mut wide: Vec<u16> = dir.as_os_str().encode_wide().map(|c| if c == '/' as u16 { '\\' as u16 } else { c }).collect();
    if dir.is_absolute() && wide.len() >= 240 {
        let mut verbatim = Vec::with_capacity(wide.len() + 8);
        let unc = wide.len() >= 2 && wide[0] == '\\' as u16 && wide[1] == '\\' as u16 && !(wide.len() >= 3 && wide[2] == '?' as u16);
        if unc {
            verbatim.extend("\\\\?\\UNC\\".encode_utf16());
            verbatim.extend_from_slice(&wide[2..]);
        } else {
            verbatim.extend("\\\\?\\".encode_utf16());
            verbatim.extend_from_slice(&wide);
        }
        wide = verbatim;
    }
    if !wide.last().is_some_and(|&c| c == '\\' as u16) {
        wide.push('\\' as u16);
    }
    wide.push('*' as u16);
    wide.push(0);

    let filetime_ms = |ft: &FILETIME| -> i64 {
        let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        const EPOCH: u64 = 116_444_736_000_000_000;
        if ticks < EPOCH { 0 } else { ((ticks - EPOCH) / 10_000) as i64 }
    };

    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe {
        FindFirstFileExW(
            wide.as_ptr(),
            FindExInfoBasic,
            &mut data as *mut WIN32_FIND_DATAW as *mut _,
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return;
    }
    loop {
        let n = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
        let name = OsString::from_wide(&data.cFileName[..n]);
        if name != "." && name != ".." {
            let attr = data.dwFileAttributes;
            let link = attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 && data.dwReserved0 & 0x2000_0000 != 0;
            let is_dir = attr & FILE_ATTRIBUTE_DIRECTORY != 0 && !link;
            let bytes = if is_dir { 0 } else { ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64 };
            found.push(Found { name, path: None, is_dir, bytes, newest_ms: filetime_ms(&data.ftLastWriteTime) });
        }
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            break;
        }
    }
    unsafe {
        FindClose(handle);
    }
}

#[cfg(not(windows))]
fn read_folder(dir: &Path, found: &mut Vec<Found>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(m) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        found.push(Found { name: e.file_name(), path: Some(p), is_dir: m.file_type().is_dir(), bytes: m.len(), newest_ms: ms_of(&m) });
    }
}

/// Measures `dirs` in one shared pool of workers, in the same order.
pub fn measure_many(dirs: &[PathBuf]) -> Vec<Measure> {
    if dirs.is_empty() {
        return Vec::new();
    }
    let (nodes, roots) = scan_nodes(dirs, 0);
    roots
        .iter()
        .map(|r| {
            r.map(|i| Measure {
                bytes: nodes[i].bytes,
                files: nodes[i].files,
                dirs: nodes[i].dirs,
                newest_ms: nodes[i].newest_ms,
            })
            .unwrap_or_default()
        })
        .collect()
}

/// Scans `root` for display: totals and up to `top` entries per folder
/// (all when `top` is 0), `depth` levels of children (0: totals only),
/// with files included when `files`.
pub fn scan(root: &Path, depth: usize, top: usize, files: bool) -> Tree {
    let roots = [root.to_path_buf()];
    scan_many(&roots, depth, top, files)
        .pop()
        .unwrap_or_else(|| Tree {
            path: root.to_path_buf(),
            bytes: 0,
            files: 0,
            dirs: 0,
            newest_ms: 0,
            entries: Vec::new(),
            hidden: 0,
        })
}

/// `scan` for several roots in one shared pool, in the same order.
pub fn scan_many(roots: &[PathBuf], depth: usize, top: usize, files: bool) -> Vec<Tree> {
    let (nodes, found) = scan_nodes(roots, depth);
    found
        .iter()
        .enumerate()
        .map(|(i, r)| match r {
            Some(idx) => tree_of(&nodes, *idx, top, files),
            None => Tree {
                path: roots[i].clone(),
                bytes: 0,
                files: 0,
                dirs: 0,
                newest_ms: 0,
                entries: Vec::new(),
                hidden: 0,
            },
        })
        .collect()
}

/// Builds the node arena from `roots` and runs the workers over it. Nodes
/// are created only by the worker processing their parent, so every child's
/// index is larger than its parent's and a reverse pass aggregates totals.
fn scan_nodes(roots: &[PathBuf], list_depth: usize) -> (Vec<Node>, Vec<Option<usize>>) {
    let mut nodes = Vec::new();
    let mut queue = VecDeque::new();
    let mut found = Vec::with_capacity(roots.len());
    for path in roots {
        let Ok(m) = std::fs::symlink_metadata(path) else {
            found.push(None);
            continue;
        };
        let ms = ms_of(&m);
        let is_dir = m.file_type().is_dir();
        let idx = nodes.len();
        nodes.push(Node {
            path: path.clone(),
            parent: None,
            depth: 0,
            bytes: if is_dir { 0 } else { m.len() },
            files: if is_dir { 0 } else { 1 },
            dirs: if is_dir { 1 } else { 0 },
            newest_ms: ms,
            entries: Vec::new(),
        });
        if is_dir {
            queue.push_back(idx);
        }
        found.push(Some(idx));
    }
    let shared = Mutex::new(Shared {
        nodes,
        queue,
        active: 0,
    });
    let cv = Condvar::new();
    let has_work = !shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .queue
        .is_empty();
    if has_work {
        let workers = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, MAX_WORKERS);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| worker(&shared, &cv, list_depth));
            }
        });
    }
    let mut shared = shared.into_inner().unwrap_or_else(|e| e.into_inner());
    for idx in (0..shared.nodes.len()).rev() {
        let Some(parent) = shared.nodes[idx].parent else {
            continue;
        };
        let n = &shared.nodes[idx];
        let (bytes, files, dirs, newest_ms) = (n.bytes, n.files, n.dirs, n.newest_ms);
        let p = &mut shared.nodes[parent];
        p.bytes += bytes;
        p.files += files;
        p.dirs += dirs;
        p.newest_ms = p.newest_ms.max(newest_ms);
    }
    (shared.nodes, found)
}

fn worker(shared: &Mutex<Shared>, cv: &Condvar, list_depth: usize) {
    loop {
        let (idx, depth) = {
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(idx) = s.queue.pop_front() {
                    s.active += 1;
                    break (idx, s.nodes[idx].depth);
                }
                if s.active == 0 {
                    cv.notify_all();
                    return;
                }
                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        let path = {
            let s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.nodes[idx].path.clone()
        };
        let mut found: Vec<Found> = Vec::new();
        read_folder(&path, &mut found);
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        let base = s.nodes.len();
        let record = depth < list_depth;
        let (mut add_bytes, mut add_files) = (0u64, 0u64);
        let mut newest = s.nodes[idx].newest_ms;
        let mut children: Vec<Node> = Vec::new();
        let mut entries: Vec<RawEntry> = Vec::new();
        for f in found {
            newest = newest.max(f.newest_ms);
            if f.is_dir {
                let p = f.path.unwrap_or_else(|| path.join(&f.name));
                let cidx = base + children.len();
                children.push(Node {
                    path: p.clone(),
                    parent: Some(idx),
                    depth: depth + 1,
                    bytes: 0,
                    files: 0,
                    dirs: 1,
                    newest_ms: f.newest_ms,
                    entries: Vec::new(),
                });
                if record {
                    entries.push(RawEntry {
                        path: p,
                        is_dir: true,
                        node: Some(cidx),
                        bytes: 0,
                        newest_ms: f.newest_ms,
                    });
                }
            } else {
                add_bytes += f.bytes;
                add_files += 1;
                if record {
                    entries.push(RawEntry {
                        path: f.path.unwrap_or_else(|| path.join(&f.name)),
                        is_dir: false,
                        node: None,
                        bytes: f.bytes,
                        newest_ms: f.newest_ms,
                    });
                }
            }
        }
        let pushed = !children.is_empty();
        for child in children {
            let cidx = s.nodes.len();
            s.nodes.push(child);
            s.queue.push_back(cidx);
        }
        {
            let n = &mut s.nodes[idx];
            n.bytes += add_bytes;
            n.files += add_files;
            n.newest_ms = newest;
            if record {
                n.entries = entries;
            }
        }
        s.active -= 1;
        if pushed || (s.queue.is_empty() && s.active == 0) {
            cv.notify_all();
        }
    }
}

fn tree_of(nodes: &[Node], idx: usize, top: usize, files: bool) -> Tree {
    let n = &nodes[idx];
    let mut entries: Vec<TreeEntry> = n
        .entries
        .iter()
        .filter(|e| files || e.is_dir)
        .map(|e| entry_of(nodes, e, top, files))
        .collect();
    entries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    let total = entries.len();
    if top > 0 && total > top {
        entries.truncate(top);
    }
    Tree {
        path: n.path.clone(),
        bytes: n.bytes,
        files: n.files,
        dirs: n.dirs,
        newest_ms: n.newest_ms,
        hidden: total - entries.len(),
        entries,
    }
}

fn entry_of(nodes: &[Node], e: &RawEntry, top: usize, files: bool) -> TreeEntry {
    match e.node {
        Some(ci) => {
            let t = tree_of(nodes, ci, top, files);
            TreeEntry {
                path: t.path,
                dir: true,
                bytes: t.bytes,
                files: t.files,
                dirs: t.dirs,
                newest_ms: t.newest_ms,
                entries: t.entries,
                hidden: t.hidden,
            }
        }
        None => TreeEntry {
            path: e.path.clone(),
            dir: false,
            bytes: e.bytes,
            files: 1,
            dirs: 0,
            newest_ms: e.newest_ms,
            entries: Vec::new(),
            hidden: 0,
        },
    }
}

/// Runs `oak --size <args>`; the exit code.
pub fn main(args: &[String]) -> i32 {
    let opts = match parse(args) {
        Ok(o) => o,
        Err(e) if e == "help" => {
            print!("{USAGE}");
            return 0;
        }
        Err(e) if e == "version" => {
            println!("oak {}", crate::update::VERSION);
            return 0;
        }
        Err(e) => {
            eprintln!("oak --size: {e}\n\n{USAGE}");
            return 2;
        }
    };
    let mut paths: Vec<PathBuf> = opts.paths.iter().map(PathBuf::from).collect();
    if paths.is_empty() {
        paths.push(PathBuf::from("."));
    }
    for p in &paths {
        if let Err(e) = std::fs::symlink_metadata(p) {
            eprintln!("oak --size: {}: {e}", p.display());
            return 1;
        }
    }
    let trees = if paths.len() == 1 {
        vec![scan(&paths[0], opts.depth, opts.top, opts.files)]
    } else {
        scan_many(&paths, opts.depth, opts.top, opts.files)
    };
    let mut out = String::new();
    if opts.json {
        let all: Vec<Value> = trees.iter().map(tree_json).collect();
        match serde_json::to_string_pretty(&Value::Array(all)) {
            Ok(text) => out.push_str(&text),
            Err(_) => out.push_str("[]"),
        }
        out.push('\n');
    } else {
        for t in &trees {
            print_tree(t, 0, &opts, &mut out);
        }
    }
    use std::io::Write;
    let _ = std::io::stdout().lock().write_all(out.as_bytes());
    0
}

#[derive(Debug)]
struct Opts {
    depth: usize,
    top: usize,
    files: bool,
    json: bool,
    bytes: bool,
    paths: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        depth: DEFAULT_DEPTH,
        top: DEFAULT_TOP,
        files: false,
        json: false,
        bytes: false,
        paths: Vec::new(),
    };
    let mut i = 0;
    let mut only_paths = false;
    while i < args.len() {
        let a = &args[i];
        if only_paths || a == "-" || !a.starts_with('-') {
            o.paths.push(a.clone());
            i += 1;
            continue;
        }
        if a == "--" {
            only_paths = true;
            i += 1;
            continue;
        }
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (a.as_str(), None),
        };
        match name {
            "-h" | "--help" => return Err("help".into()),
            "-V" | "--version" => return Err("version".into()),
            "-f" | "--files" => o.files = true,
            "-j" | "--json" => o.json = true,
            "-b" | "--bytes" => o.bytes = true,
            "-d" | "--depth" | "-n" | "--top" => {
                if inline == Some("") {
                    return Err(format!("{name} needs a number"));
                }
                let val = match inline {
                    Some(v) => v.to_string(),
                    None => {
                        i += 1;
                        args.get(i)
                            .cloned()
                            .ok_or_else(|| format!("{name} needs a number"))?
                    }
                };
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("{name}: \"{val}\" is not a number"))?;
                if name == "-d" || name == "--depth" {
                    o.depth = n;
                } else {
                    o.top = n;
                }
            }
            _ => return Err(format!("unknown option {a}")),
        }
        i += 1;
    }
    Ok(o)
}

/// A size in 1024-based units, as `oak --size` prints it: `0 B`, `512 B`,
/// `1.2 KB`, `3.4 MB`, `12.3 GB`, `1.0 TB`.
fn human(n: u64) -> String {
    const UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    if v >= 1023.95 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    format!("{:.1} {}", v, UNITS[u])
}

fn size_text(n: u64, raw: bool) -> String {
    if raw { n.to_string() } else { human(n) }
}

fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn counts(files: u64, dirs: u64) -> String {
    format!(
        "{} file{}, {} folder{}",
        commas(files),
        crate::plural(files),
        commas(dirs),
        crate::plural(dirs)
    )
}

fn print_tree(t: &Tree, indent: usize, opts: &Opts, out: &mut String) {
    let _ = writeln!(
        out,
        "{}{}  {}  ({})",
        " ".repeat(indent),
        size_text(t.bytes, opts.bytes),
        t.path.display(),
        counts(t.files, t.dirs)
    );
    print_children(&t.entries, t.hidden, indent, opts, out);
}

fn print_children(entries: &[TreeEntry], hidden: usize, indent: usize, opts: &Opts, out: &mut String) {
    let pad = " ".repeat(indent + 2);
    for e in entries {
        let _ = writeln!(
            out,
            "{pad}{}  {}  ({})",
            size_text(e.bytes, opts.bytes),
            e.path.display(),
            counts(e.files, e.dirs)
        );
        print_children(&e.entries, e.hidden, indent + 2, opts, out);
    }
    if hidden > 0 {
        let _ = writeln!(out, "{pad}… and {hidden} more (use --top 0)");
    }
}

fn tree_json(t: &Tree) -> Value {
    let mut v = json!({
        "path": t.path.to_string_lossy().into_owned(),
        "bytes": t.bytes,
        "files": t.files,
        "dirs": t.dirs,
        "newest_ms": t.newest_ms,
        "children": children_json(&t.entries),
    });
    if t.hidden > 0 {
        v["hidden"] = json!(t.hidden);
    }
    v
}

fn children_json(entries: &[TreeEntry]) -> Vec<Value> {
    entries
        .iter()
        .map(|e| {
            let mut v = json!({
                "path": e.path.to_string_lossy().into_owned(),
                "dir": e.dir,
                "bytes": e.bytes,
                "files": e.files,
                "dirs": e.dirs,
                "newest_ms": e.newest_ms,
                "children": children_json(&e.entries),
            });
            if e.hidden > 0 {
                v["hidden"] = json!(e.hidden);
            }
            v
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = crate::temp_dir().join(format!("oak-disksize-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn totals_match_the_tree_and_measure_many() {
        let root = scratch("totals");
        std::fs::write(root.join("a.txt"), b"abc").unwrap();
        std::fs::create_dir_all(root.join("sub/deep")).unwrap();
        std::fs::write(root.join("sub/b.txt"), b"hello").unwrap();
        std::fs::write(root.join("sub/deep/c.txt"), b"1234567").unwrap();
        let m = measure_many(std::slice::from_ref(&root)).remove(0);
        assert_eq!(m.bytes, 15);
        assert_eq!(m.files, 3);
        assert_eq!(m.dirs, 3, "root, sub and deep");
        assert!(m.newest_ms > 0);
        let t = scan(&root, 1, 20, false);
        assert_eq!((t.bytes, t.files, t.dirs, t.newest_ms), (15, 3, 3, m.newest_ms));
        assert_eq!(t.entries.len(), 1, "files are left out by default");
        assert_eq!(t.entries[0].path, root.join("sub"));
        assert_eq!(t.entries[0].bytes, 12);
        assert_eq!(t.entries[0].files, 2);
        assert_eq!(t.entries[0].dirs, 2);
        assert!(t.entries[0].entries.is_empty(), "depth 1 lists only children");
        let t = scan(&root, 2, 20, true);
        let names: Vec<PathBuf> = t.entries.iter().map(|e| e.path.clone()).collect();
        assert_eq!(names, [root.join("sub"), root.join("a.txt")], "largest first");
        let sub: Vec<(PathBuf, bool)> = t.entries[0].entries.iter().map(|e| (e.path.clone(), e.dir)).collect();
        assert_eq!(
            sub,
            [(root.join("sub/deep"), true), (root.join("sub/b.txt"), false)]
        );
        assert_eq!(t.entries[0].entries[1].bytes, 5);
        let t0 = scan(&root, 0, 20, true);
        assert!((t0.bytes, t0.entries.len()) == (15, 0), "depth 0: totals only");
        // Missing and file roots.
        let missing = root.join("nope");
        let file = root.join("a.txt");
        let many = measure_many(&[root.clone(), missing.clone(), file.clone()]);
        assert_eq!(many.len(), 3);
        assert_eq!(many[0], m);
        assert_eq!(many[1], Measure::default());
        assert_eq!((many[2].bytes, many[2].files, many[2].dirs), (3, 1, 0));
        let ft = scan(&file, 1, 20, false);
        assert_eq!((ft.bytes, ft.files, ft.dirs, ft.entries.len()), (3, 1, 0, 0));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn top_hides_the_smallest_and_ties_sort_by_path() {
        let root = scratch("top");
        for (dir, n) in [("a", 10usize), ("b", 30), ("c", 20)] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("f"), vec![b'x'; n]).unwrap();
        }
        std::fs::write(root.join("t2.txt"), b"12").unwrap();
        std::fs::write(root.join("t1.txt"), b"ab").unwrap();
        let t = scan(&root, 1, 2, false);
        let names: Vec<String> = t.entries.iter().map(|e| e.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["b", "c"]);
        assert_eq!(t.hidden, 1);
        let all = scan(&root, 1, 0, false);
        assert_eq!(all.entries.len(), 3);
        assert_eq!(all.hidden, 0);
        let files = scan(&root, 1, 0, true);
        let tail: Vec<String> = files
            .entries
            .iter()
            .filter(|e| !e.dir)
            .map(|e| e.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        // Largest first; equal sizes by path.
        assert_eq!(tail, ["t1.txt", "t2.txt"]);
        assert_eq!(files.entries.last().unwrap().bytes, 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_counted_not_followed() {
        use std::os::unix::fs::symlink;
        let base = scratch("links");
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("big"), vec![b'z'; 50_000]).unwrap();
        symlink(&outside, root.join("link")).unwrap();
        std::fs::write(root.join("small"), b"1234").unwrap();
        let m = measure_many(std::slice::from_ref(&root)).remove(0);
        assert!(m.bytes < 50_000, "the link's target was not followed: {m:?}");
        assert_eq!(m.files, 2, "the link counts as a non-folder entry");
        assert_eq!(m.dirs, 1);
        let t = scan(&root, 1, 20, true);
        let link = t.entries.iter().find(|e| e.path == root.join("link")).expect("link listed");
        assert!(!link.dir);
        assert!(link.bytes < 50_000);
        assert_eq!(t.bytes, m.bytes);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn listing_text_json_and_options() {
        let root = scratch("listing");
        std::fs::create_dir_all(root.join("big")).unwrap();
        std::fs::write(root.join("big/f"), vec![b'x'; 2048]).unwrap();
        std::fs::write(root.join("small.txt"), b"hello").unwrap();
        let t = scan(&root, 1, 20, true);
        let opts = Opts {
            depth: 1,
            top: 20,
            files: true,
            json: false,
            bytes: false,
            paths: Vec::new(),
        };
        let mut out = String::new();
        print_tree(&t, 0, &opts, &mut out);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 3, "{out}");
        assert!(lines[0].starts_with("2.0 KB  ") && lines[0].ends_with("(2 files, 2 folders)"), "{out}");
        assert!(lines[1].starts_with("  2.0 KB  ") && lines[1].ends_with("(1 file, 1 folder)"), "{out}");
        assert!(lines[2].starts_with("  5 B  ") && lines[2].ends_with("(1 file, 0 folders)"), "{out}");
        let raw = Opts {
            depth: 1,
            top: 20,
            files: true,
            json: false,
            bytes: true,
            paths: Vec::new(),
        };
        let mut out = String::new();
        print_tree(&t, 0, &raw, &mut out);
        assert!(out.lines().next().unwrap().starts_with("2053  "), "{out}");
        let cut = Opts {
            depth: 1,
            top: 1,
            files: true,
            json: false,
            bytes: false,
            paths: Vec::new(),
        };
        let cut_tree = scan(&root, 1, 1, true);
        let mut out = String::new();
        print_tree(&cut_tree, 0, &cut, &mut out);
        assert!(out.contains("  … and 1 more (use --top 0)"), "{out}");
        let j = tree_json(&t);
        assert_eq!(j["bytes"].as_u64(), Some(2053));
        assert_eq!(j["files"].as_u64(), Some(2));
        assert_eq!(j["dirs"].as_u64(), Some(2));
        assert!(j["newest_ms"].as_i64().unwrap() > 0);
        assert_eq!(j["children"].as_array().unwrap().len(), 2);
        assert_eq!(j["children"][0]["dir"].as_bool(), Some(true));
        assert_eq!(j["children"][1]["dir"].as_bool(), Some(false));
        let p = parse(&["-d", "2", "--top=5", "-f", "-j", "-b", "a", "--", "-x"].iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        assert_eq!((p.depth, p.top), (2, 5));
        assert!(p.files && p.json && p.bytes);
        assert_eq!(p.paths, ["a", "-x"]);
        assert_eq!(parse(&["--nope".to_string()]).unwrap_err(), "unknown option --nope");
        assert_eq!(parse(&["-d".to_string()]).unwrap_err(), "-d needs a number");
        assert_eq!(parse(&["-h".to_string()]).unwrap_err(), "help");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn human_sizes_and_counts() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1024), "1.0 KB");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(human(12 * 1024 * 1024 * 1024 / 2), "6.0 GB");
        assert_eq!(human(1 << 40), "1.0 TB");
        assert_eq!(commas(0), "0");
        assert_eq!(commas(1234567), "1,234,567");
        assert_eq!(counts(1, 1), "1 file, 1 folder");
        assert_eq!(counts(45678, 1234), "45,678 files, 1,234 folders");
    }
}
