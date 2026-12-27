//! Makes a linked Git checkout before a New tab starts its conversation.
//! The checkout lives outside the scratchpad and is never auto-removed.

use super::*;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(crate) struct Pending {
    result: Receiver<Result<PathBuf, String>>,
    conv: Conversation,
    text: String,
    images: Vec<Value>,
    cmd: Option<Command>,
    // The draft can be different from the message (e.g. /goal).
    composed: String,
}

impl App {
    pub(crate) fn preparing_worktree(&self) -> bool {
        matches!(self.screen, Screen::New) && self.bench.worktree_jobs.contains_key(&self.bench.new_tab)
    }

    pub(crate) fn start_in_worktree(&mut self, tab: String, mut conv: Conversation, text: String, images: Vec<Value>, cmd: Option<Command>, ctx: &egui::Context) {
        conv.id = format!("{}-{:08x}", conv.id, rand::random::<u32>());
        let dest = store::dir().join("worktrees").join(&conv.id);
        let branch = format!("oak/{}", conv.id);
        let source = conv.folder.clone();
        let (tx, result) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new().name("oak-worktree".into()).spawn(move || {
            let _ = tx.send(checkout(&source, &dest, &branch));
            ctx.request_repaint();
        }) {
            Ok(_) => {
                let composed = self.input.trim().to_string();
                self.bench.worktree_jobs.insert(tab, Pending { result, conv, text, images, cmd, composed });
            }
            Err(e) => self.hint = Some(format!("Couldn't start Git: {e}")),
        }
    }

    pub(crate) fn finish_worktrees(&mut self, ctx: &egui::Context) {
        let done: Vec<_> = self
            .bench
            .worktree_jobs
            .iter()
            .filter_map(|(tab, job)| {
                let result = match job.result.try_recv() {
                    Ok(r) => r,
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => Err("The Git worker stopped unexpectedly".into()),
                };
                Some((tab.clone(), result))
            })
            .collect();
        for (tab, result) in done {
            let Pending { mut conv, text, images, cmd, composed, .. } = self.bench.worktree_jobs.remove(&tab).unwrap();
            let shown = self.current_tab() == Some(tab.as_str());
            match result {
                Ok(folder) if self.settings.tabs.contains(&tab) => {
                    conv.folder = folder;
                    let draft =
                        if self.draft_key == tab { (std::mem::take(&mut self.input), std::mem::take(&mut self.attachments)) } else { self.drafts.remove(&tab).unwrap_or_default() };
                    let edited = draft.0.trim() != composed || draft.1 != images;
                    let id = self.launch_conversation(conv, text, images, cmd, ctx);
                    if edited && (!draft.0.is_empty() || !draft.1.is_empty()) {
                        self.drafts.insert(id.clone(), draft);
                    }
                    if !composed.is_empty() {
                        self.last_sent.insert(id.clone(), composed);
                    }
                    self.fill_new_tab(&tab, &id);
                    // If Home or another tab is up, don't take the user away.
                    if shown {
                        self.screen = Screen::Chat(id);
                    }
                }
                Ok(_) => {}
                Err(e) => view::toast(view::Tone::Bad, &format!("Couldn't create the worktree: {}", e.head(240))),
            }
        }
    }
}

fn checkout(source: &Path, dest: &Path, branch: &str) -> Result<PathBuf, String> {
    let dest = std::path::absolute(dest).map_err(|e| e.to_string())?;
    let head = run(git(source).args(["rev-parse", "--verify", "HEAD^{commit}"]))?;
    let prefix = run(git(source).args(["rev-parse", "--show-prefix"]))?;
    let subfolder = prefix.trim_end_matches('/');
    if !subfolder.is_empty() {
        // Keep a selected subfolder, but never fall back to the repo root
        // or to the original folder if it isn't in the committed tree.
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

fn git(source: &Path) -> Process {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let path = tasks::git_root().map(|root| root.join(r"cmd\git.exe")).filter(|p| p.is_file());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_out_only_committed_files_on_its_own_branch() {
        let root = crate::temp_dir().join(format!("oak-worktree-test-{:016x}", rand::random::<u64>()));
        let repo = root.join("original repo");
        let sub = repo.join("sub folder");
        std::fs::create_dir_all(&sub).unwrap();
        let git_ok = |args: &[&str]| run(git(&repo).args(args)).unwrap();
        git_ok(&["init"]);
        std::fs::write(sub.join("file"), "committed").unwrap();
        git_ok(&["add", "."]);
        git_ok(&["-c", "user.name=Oak", "-c", "user.email=oak@example.test", "-c", "commit.gpgsign=false", "commit", "-m", "Initial commit"]);
        let branch = git_ok(&["branch", "--show-current"]);
        std::fs::write(sub.join("file"), "staged").unwrap();
        git_ok(&["add", "sub folder/file"]);
        std::fs::write(sub.join("file"), "changed").unwrap();
        std::fs::write(sub.join("untracked"), "local").unwrap();
        let dest = root.join("other checkout");
        let working = checkout(&sub, &dest, "oak/test").unwrap();
        assert_eq!(working, dest.join("sub folder"));
        assert_eq!(run(git(&working).args(["branch", "--show-current"])).unwrap(), "oak/test");
        assert_eq!(std::fs::read_to_string(working.join("file")).unwrap(), "committed");
        assert!(!working.join("untracked").exists());
        assert_eq!(git_ok(&["branch", "--show-current"]), branch);
        assert_eq!(std::fs::read_to_string(sub.join("file")).unwrap(), "changed");
        let untracked_dir = repo.join("untracked dir");
        std::fs::create_dir(&untracked_dir).unwrap();
        let extra_dest = root.join("no checkout");
        assert!(checkout(&untracked_dir, &extra_dest, "oak/absent").is_err());
        assert!(checkout(&root, &extra_dest, "oak/non-repo").is_err());
        assert!(!extra_dest.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
