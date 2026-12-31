//! Shared Git linked-worktree creation used by New tab worktrees (`src/worktree.rs`),
//! subagents (`AGENT action=new` with `worktree: true`), and swarm workers
//! (`SWARM action=add` with `worktree: true`).

use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};

/// Creates a linked Git worktree at `dest` on new branch `branch` starting at
/// `HEAD` of the repo containing `source`. Preserves `source`'s subdirectory
/// within the repository if it was committed.
pub fn checkout(source: &Path, dest: &Path, branch: &str) -> Result<PathBuf, String> {
    let dest = std::path::absolute(dest).map_err(|e| e.to_string())?;
    let head = run(git(source).args(["rev-parse", "--verify", "HEAD^{commit}"]))?;
    let prefix = run(git(source).args(["rev-parse", "--show-prefix"]))?;
    let subfolder = prefix.trim_end_matches('/');
    if !subfolder.is_empty() {
        let object = format!("{head}:{subfolder}");
        if !run(git(source).args(["cat-file", "-t", &object])).is_ok_and(|kind| kind == "tree") {
            return Err("The selected subfolder isn't in the current Git commit".into());
        }
    }
    std::fs::create_dir_all(dest.parent().ok_or("No worktree parent folder")?).map_err(|e| e.to_string())?;
    run(git(source).args(["worktree", "add", "--no-track", "-b", branch, "--"]).arg(&dest).arg(&head))?;
    let folder = if subfolder.is_empty() { dest } else { dest.join(subfolder) };
    if !folder.is_dir() {
        return Err(format!("The checkout does not contain {}", folder.display()));
    }
    Ok(folder)
}

/// Creates a worktree for conversation `conv_id` under `<oak-data>/worktrees/<conv_id>`
/// on branch `oak/<conv_id>`. Returns `(working_folder, branch_name)`.
pub fn for_conversation(source: &Path, conv_id: &str) -> Result<(PathBuf, String), String> {
    let dest = crate::store::dir().join("worktrees").join(conv_id);
    let branch = format!("oak/{conv_id}");
    let folder = checkout(source, &dest, &branch)?;
    Ok((folder, branch))
}

fn git(source: &Path) -> Process {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let path = crate::tasks::git_root().map(|root| root.join(r"cmd\git.exe")).filter(|p| p.is_file());
        let mut cmd = Process::new(path.as_deref().unwrap_or(Path::new("git")));
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = Process::new("git");
    cmd.current_dir(source)
        .stdin(Stdio::null())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never");
    cmd
}

fn run(cmd: &mut Process) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("Couldn't run Git: {e}"))?;
    if out.status.success() {
        return String::from_utf8(out.stdout).map(|s| s.trim_end_matches(['\r', '\n']).to_string()).map_err(|e| e.to_string());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    Err(stderr.lines().last().filter(|s| !s.is_empty()).map_or_else(|| format!("Git exited with {}", out.status), str::to_string))
}
