// Oak's own programs for the agent's commands: `bin/` in Oak's folder,
// first on the PATH of every command (`tasks::bash`). It holds ripgrep
// (`rg`, `rg.exe` on Windows), the latest release when Oak was built,
// bundled into the binary by build.rs; the prompt tells the model to use it
// instead of grep. It also holds `oak-size` and `oakdu`, shell wrappers that
// run the current Oak executable with `--size` (a parallel folder-size scan,
// `disksize.rs`), so agents measure sizes without the slow `du`, and
// `oak-notify`, one with `--notify` (a notification on the user's phone,
// `src/remote/notify.rs`), `oak-bin` (`--bin`) and `lspctl` (`--lspctl`, Oak's
// fork of it in `crates/lspctl`). They are
// written there on the first command of each run that finds them missing or
// different (another version of Oak wrote them, or none has yet): to a
// temporary file, then renamed over it, so a command running the old one
// keeps it. On Windows a running rg.exe can't be replaced; the old one then
// stays until a later run. A self-update keeps the executable's path, so the
// wrappers keep working.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use oak_sys::ripgrep::{RG, RG_VERSION};

/// The wrappers written into `bin/` beside `rg`, and the flag each runs Oak
/// with.
const WRAPPERS: &[(&str, &str)] = &[
    ("oak-size", "--size"),
    ("oakdu", "--size"),
    ("oak-notify", "--notify"),
    ("oak-bin", "--bin"),
    #[cfg(not(target_os = "android"))]
    ("lspctl", "--lspctl"),
];

/// The folder to put first on commands' PATH, with rg and the wrappers
/// in it (written the first time it is asked for). None when it can't be
/// made.
pub fn dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = crate::store::dir().join("bin");
        let rg = install_bin(&dir, exe_name("rg"), RG);
        // Wrappers never stop rg from installing, and rg errors don't stop them.
        // (Not under test: the test binary isn't Oak.)
        if !oak_sys::under_test() {
            match oak_exe() {
                Some(exe) => {
                    remove_bundled_lspctl(&dir);
                    install_wrappers(&dir, &exe);
                }
                None => eprintln!("oak: couldn't find this executable's path for the oak-size and oak-notify wrappers"),
            }
        }
        match rg {
            Ok(()) => Some(dir),
            Err(e) => {
                eprintln!("oak: couldn't put ripgrep {RG_VERSION} in {}: {e}", dir.display());
                // An rg written by an earlier run still serves.
                dir.join(exe_name("rg")).is_file().then_some(dir)
            }
        }
    })
    .as_deref()
}

/// Oaks before the fork put lspctl's own executable here, which Windows
/// would still run before the wrapper. (While it runs it can't be deleted,
/// only renamed; the next run deletes it.)
fn remove_bundled_lspctl(dir: &Path) {
    if cfg!(windows) {
        let (exe, old) = (dir.join("lspctl.exe"), dir.join(".lspctl-old.exe"));
        let _ = std::fs::remove_file(&old);
        if exe.is_file() && std::fs::remove_file(&exe).is_err() {
            let _ = std::fs::rename(&exe, &old);
        }
    }
}

fn exe_name(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.exe") } else { stem.to_string() }
}

/// Makes `dir` and puts `bytes` in it as `name`, unless it is there
/// already, byte for byte. Empty `bytes` (a build without it) writes nothing.
fn install_bin(dir: &Path, name: String, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if bytes.is_empty() {
        return Ok(());
    }
    put(dir, &name, bytes)
}

/// Writes `bytes` to `dir/name` (0755 on Unix) unless the file there is
/// already the same, through a temporary file renamed into place.
fn put(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let path = dir.join(name);
    if std::fs::read(&path).is_ok_and(|have| have == bytes) {
        return Ok(());
    }
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let written = (|| {
        std::fs::write(&tmp, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        }
        std::fs::rename(&tmp, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// The running Oak executable as a path a POSIX shell can run: forward
/// slashes on Windows (MSYS bash takes `C:/...`), and no `\\?\` prefix.
fn oak_exe() -> Option<String> {
    let exe = oak_sys::desk::exe().ok()?;
    #[cfg(windows)]
    {
        let exe = if exe.is_file() { exe } else { std::fs::canonicalize(&exe).unwrap_or(exe) };
        let s = exe.to_string_lossy().replace('\\', "/");
        Some(s.strip_prefix("//?/").map(str::to_string).unwrap_or(s))
    }
    #[cfg(not(windows))]
    {
        let exe = if exe.is_file() { exe } else { std::fs::canonicalize(&exe).unwrap_or(exe) };
        Some(exe.to_string_lossy().into_owned())
    }
}

/// `s` as one single-quoted shell word (`'` becomes `'\''`).
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// What a wrapper runs: the current Oak executable with its flag.
fn wrapper_script(exe: &str, flag: &str) -> String {
    let sh = if cfg!(target_os = "android") { "/system/bin/sh" } else { "/bin/sh" };
    format!("#!{sh}\nexec {} {flag} \"$@\"\n", sh_quote(exe))
}

/// Writes the wrappers into `dir` pointing at `exe`; an error is logged and
/// leaves the others (and rg) alone. On Windows, `.cmd` wrappers are written
/// alongside the POSIX shell scripts so PowerShell and cmd can run them too.
fn install_wrappers(dir: &Path, exe: &str) {
    for &(name, flag) in WRAPPERS {
        if let Err(e) = put(dir, name, wrapper_script(exe, flag).as_bytes()) {
            eprintln!("oak: couldn't put {name} in {}: {e}", dir.display());
        }
        #[cfg(windows)]
        {
            let win_exe = exe.replace('/', "\\");
            let cmd = format!("@echo off\r\n\"{win_exe}\" {flag} %*\r\n");
            let cmd_name = format!("{name}.cmd");
            if let Err(e) = put(dir, &cmd_name, cmd.as_bytes()) {
                eprintln!("oak: couldn't put {cmd_name} in {}: {e}", dir.display());
            }
        }
    }
}

/// `PATH` with Oak's bin folder in front, as `std::env::join_paths` makes it.
#[cfg_attr(windows, allow(dead_code))]
pub fn path_with_bin() -> Option<std::ffi::OsString> {
    let bin = dir()?;
    let rest = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&rest))).ok()
}
