//! Windows updates from the Git checkout containing the installed Oak.
//! Fetching never touches the worktree. Only choosing a specific version
//! fast-forwards the branch and builds it, leaving restart to the user.

use super::{CHECK_EVERY, COMMIT, Phase, RETRY_AFTER, STATUS, VERSION, newer, quiet};
use eframe::egui;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    root: PathBuf,
    branch: String,
    upstream: String,
    commit: String,
    pub(crate) version: String,
}

#[derive(Clone, Default)]
pub(crate) struct Status {
    pub(super) offer: Option<Candidate>,
    checking: bool,
    pub(crate) building: Option<String>,
    pub(crate) error: Option<String>,
}

impl Status {
    pub(super) const EMPTY: Self = Self {
        offer: None,
        checking: false,
        building: None,
        error: None,
    };
}

pub(super) fn start(ctx: &egui::Context, exe: &'static Path) {
    let ctx = ctx.clone();
    let watch = ctx.clone();
    std::thread::spawn(move || watch_executable(&watch, exe));
    if let Some(root) = checkout_root(exe) {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            loop {
                let ok = check(&ctx, root);
                std::thread::sleep(if ok { CHECK_EVERY } else { RETRY_AFTER });
            }
        });
    }
}

pub(super) fn check_soon(ctx: &egui::Context) {
    if let Some(root) = super::exe().and_then(|exe| checkout_root(exe)) {
        let ctx = ctx.clone();
        std::thread::spawn(move || check(&ctx, root));
    }
}

fn checkout_root(exe: &Path) -> Option<&Path> {
    exe.parent()?
        .ancestors()
        .find(|p| p.join(".git").exists() && p.join("Cargo.toml").is_file())
}

fn check(ctx: &egui::Context, root: &Path) -> bool {
    {
        let mut s = STATUS.lock().unwrap();
        if s.checkout.checking || s.checkout.building.is_some() {
            return true;
        }
        s.checkout.checking = true;
    }
    let result = look(root);
    let ok = result.is_ok();
    {
        let mut s = STATUS.lock().unwrap();
        s.checkout.checking = false;
        let offer = result.ok().flatten();
        if s.checkout.offer != offer {
            s.checkout.offer = offer;
            s.checkout.error = None;
        }
    }
    ctx.request_repaint();
    ok
}

fn look(root: &Path) -> Result<Option<Candidate>, String> {
    if package_line(&git(root, &["show", "HEAD:Cargo.toml"])?).is_none()
        || git(root, &["rev-parse", "--is-shallow-repository"])? != "false"
    {
        return Ok(None);
    }
    let Ok(branch) = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]) else {
        return Ok(None);
    };
    let Ok(remote) = git(
        root,
        &["config", "--get", &format!("branch.{branch}.remote")],
    ) else {
        return Ok(None);
    };
    if remote != "." {
        git(
            root,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--",
                &remote,
            ],
        )?;
    }
    let upstream = git(root, &["rev-parse", "--symbolic-full-name", "@{upstream}"])?;
    let commit = git(root, &["rev-parse", "--verify", "@{upstream}^{commit}"])?;
    if commit.starts_with(COMMIT)
        || git(root, &["merge-base", "--is-ancestor", "HEAD", &commit]).is_err()
    {
        return Ok(None);
    }
    let manifest = git(root, &["show", &format!("{commit}:Cargo.toml")])?;
    let Some(line) = package_line(&manifest) else {
        return Ok(None);
    };
    let count = git(root, &["rev-list", "--count", &commit])?;
    let version = format!("{line}.{count}");
    Ok(newer(&version, VERSION).then(|| Candidate {
        root: root.into(),
        branch,
        upstream,
        commit,
        version,
    }))
}

fn package_line(manifest: &str) -> Option<String> {
    let doc = toml_edit::Document::parse(manifest).ok()?;
    let package = doc.get("package")?;
    if package.get("name")?.as_str()? != "oak" {
        return None;
    }
    let mut parts = package.get("version")?.as_str()?.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    Some(format!("{major}.{minor}"))
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    run(
        Command::new("git")
            .current_dir(root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .args([
                "-c",
                "core.askPass=",
                "-c",
                "credential.interactive=false",
                "-c",
                "http.lowSpeedLimit=1",
                "-c",
                "http.lowSpeedTime=30",
            ])
            .args(args),
        &format!("git {}", args[0]),
    )
}

fn run(cmd: &mut Command, what: &str) -> Result<String, String> {
    let out = cmd
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run {what}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<_> = err.lines().rev().take(12).collect();
        return Err(format!(
            "{what} failed ({}).\n{}",
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub(crate) fn rebuild(ctx: &egui::Context, selected: &Candidate) {
    {
        let mut s = STATUS.lock().unwrap();
        if s.checkout.building.is_some() || s.checkout_offer() != Some(selected) {
            return;
        }
        s.checkout.building = Some(selected.version.clone());
        s.checkout.error = None;
    }
    let selected = selected.clone();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let result = super::exe()
            .ok_or("Couldn't locate Oak's executable.".to_string())
            .and_then(|exe| build(&selected, exe));
        let mut s = STATUS.lock().unwrap();
        s.checkout.building = None;
        match result {
            Ok(()) => s.phase = Phase::Ready(format!("{}-dev", selected.version)),
            Err(error) => s.checkout.error = Some(error),
        }
        ctx.request_repaint();
    });
}

fn require_clean(root: &Path) -> Result<(), String> {
    if !git(root, &["status", "--porcelain", "--untracked-files=normal"])?.is_empty() {
        return Err(
            "The Oak checkout has local changes. Commit or stash them before rebuilding.".into(),
        );
    }
    Ok(())
}

fn cargo(root: &Path) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root)
        .env("OAK_UPDATE_REPO", super::REPO)
        .env_remove("OAK_BUILD_VERSION")
        .env_remove("OAK_RELEASE");
    cmd
}

fn fast_forward(selected: &Candidate) -> Result<(), String> {
    let root = &selected.root;
    if git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])? != selected.branch
        || git(root, &["rev-parse", "--symbolic-full-name", "@{upstream}"])? != selected.upstream
        || git(root, &["rev-parse", "--verify", "@{upstream}^{commit}"])? != selected.commit
    {
        return Err(
            "The checkout's upstream changed. Check for updates again before rebuilding.".into(),
        );
    }
    require_clean(root)?;
    // Like pull --ff-only, but only to the exact commit the user chose from
    // the poll. Never merge or rebase the user's commits or fetch a different tip.
    git(root, &["merge", "--ff-only", "--", &selected.commit])?;
    require_selected_tree(selected)
}

fn require_selected_tree(selected: &Candidate) -> Result<(), String> {
    if git(&selected.root, &["rev-parse", "HEAD"])? != selected.commit {
        return Err("The checkout is no longer at the selected commit.".into());
    }
    require_clean(&selected.root)
}

fn build(selected: &Candidate, exe: &Path) -> Result<(), String> {
    fast_forward(selected)?;
    let root = &selected.root;
    let metadata = run(
        cargo(root).args(["metadata", "--no-deps", "--format-version=1", "--locked"]),
        "cargo metadata",
    )?;
    let metadata: serde_json::Value = serde_json::from_str(&metadata)
        .map_err(|e| format!("Couldn't read cargo metadata: {e}"))?;
    let output = Path::new(
        metadata["target_directory"]
            .as_str()
            .ok_or("Cargo didn't report its target directory.")?,
    )
    .join("release")
    .join("oak.exe");
    let install_here = same_path(exe, &output);
    // Cargo uses the ordinary target cache. If its output is this installer
    // (or is itself running), free the locked file name before starting Cargo.
    let backup = reserve_output(&output, install_here)?;
    let result = (|| {
        run(
            cargo(root).args(["build", "--release", "--locked", "--bin", "oak"]),
            "cargo build",
        )?;
        require_selected_tree(selected)?;
        let (version, commit) =
            exe_version(&output).ok_or("Couldn't verify the rebuilt Oak executable.")?;
        if version != format!("{}-dev", selected.version) || !selected.commit.starts_with(&commit) {
            return Err(
                "The rebuilt executable doesn't match the selected commit and version.".into(),
            );
        }
        if !install_here {
            let bytes =
                fs::read(&output).map_err(|e| format!("Couldn't read the rebuilt Oak: {e}"))?;
            super::replace_exe(exe, &bytes)
                .map_err(|e| format!("Couldn't install the rebuilt Oak: {e}"))?;
        }
        Ok(())
    })();
    if let Some(backup) = backup {
        if let Err(error) = result {
            return Err(match restore_output(&backup, &output) {
                Ok(()) => error,
                Err(e) => format!(
                    "{error}\nCouldn't restore the previous executable from {}: {e}",
                    backup.display()
                ),
            });
        }
        // Still running backups can only be removed on the next start.
        let _ = fs::remove_file(backup);
    }
    result
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || b.canonicalize().is_ok_and(|b| b == a)
}

fn reserve_output(output: &Path, keep_launchable: bool) -> Result<Option<PathBuf>, String> {
    if !output.is_file() {
        return Ok(None);
    }
    let backup = (0..100)
        .map(|n| output.with_file_name(format!("oak.exe.rebuild-{n}.old")))
        .find(|p| !p.exists() || fs::remove_file(p).is_ok())
        .ok_or("No free name for the previous release build.")?;
    fs::rename(output, &backup)
        .map_err(|e| format!("Couldn't set aside {}: {e}", output.display()))?;
    if keep_launchable && let Err(e) = fs::copy(&backup, output) {
        let error = format!("Couldn't keep the installed executable in place: {e}");
        return Err(match restore_output(&backup, output) {
            Ok(()) => error,
            Err(e) => format!(
                "{error}\nThe previous executable is at {}: {e}",
                backup.display()
            ),
        });
    }
    Ok(Some(backup))
}

fn restore_output(backup: &Path, output: &Path) -> std::io::Result<()> {
    match fs::remove_file(output) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    fs::rename(backup, output)
}

fn exe_version(exe: &Path) -> Option<(String, String)> {
    let text = quiet(Command::new(exe).arg("--version"), None)?;
    let (version, commit) = text.trim().strip_prefix("oak ")?.split_once(" (")?;
    let commit = commit.strip_suffix(')')?;
    if commit.len() < 7 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((version.into(), commit.into()))
}

fn watch_executable(ctx: &egui::Context, exe: &Path) {
    let mut seen = None;
    loop {
        std::thread::sleep(Duration::from_secs(5));
        let stamp = || {
            fs::metadata(exe)
                .ok()
                .map(|m| (m.len(), m.modified().ok(), m.created().ok()))
        };
        let Some(now) = stamp() else { continue };
        if seen == Some(now) {
            continue;
        }
        let phase = {
            let s = STATUS.lock().unwrap();
            if s.checkout.building.is_some() || matches!(s.phase, Phase::Downloading(..)) {
                continue;
            }
            s.phase.clone()
        };
        let Some((version, commit)) = exe_version(exe) else {
            continue;
        };
        let mut s = STATUS.lock().unwrap();
        if stamp() == Some(now) && s.checkout.building.is_none() && s.phase == phase {
            seen = Some(now);
            if !commit.starts_with(COMMIT)
                && !COMMIT.starts_with(&commit)
                && newer(&version, VERSION)
            {
                s.phase = Phase::Ready(version);
                ctx.request_repaint();
            } else if matches!(s.phase, Phase::Ready(_)) {
                s.phase = Phase::None;
                drop(s);
                super::check_soon(ctx);
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_ok(root: &Path, args: &[&str]) -> String {
        git(root, args).unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }

    fn commit(root: &Path, msg: &str) {
        git_ok(root, &["add", "."]);
        git_ok(
            root,
            &[
                "-c",
                "user.name=Oak Test",
                "-c",
                "user.email=oak@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                msg,
            ],
        );
    }

    #[test]
    fn fetch_offers_the_upstream_version_without_pulling_and_dirty_trees_are_not_changed() {
        let dir = crate::temp_dir().join(format!("oak-upstream-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let writer = dir.join("writer");
        fs::create_dir_all(&writer).unwrap();
        git_ok(&writer, &["init", "-b", "main"]);
        let manifest = "[package]\nname = 'oak'\nversion = '90.3.0'\n";
        fs::write(writer.join("Cargo.toml"), manifest).unwrap();
        commit(&writer, "initial");
        git_ok(&dir, &["clone", "--bare", "writer", "upstream.git"]);
        git_ok(&dir, &["clone", "upstream.git", "checkout"]);
        let checkout = dir.join("checkout");
        let before = git_ok(&checkout, &["rev-parse", "HEAD"]);
        fs::write(writer.join("Cargo.toml"), manifest.replace("90.3", "90.4")).unwrap();
        commit(&writer, "bump minor");
        git_ok(&writer, &["push", "../upstream.git", "main"]);

        let offer = look(&checkout).unwrap().unwrap();
        assert_eq!(offer.version, "90.4.2");
        assert_eq!(git_ok(&checkout, &["rev-parse", "HEAD"]), before);
        let dirty = checkout.join("notes");
        fs::write(&dirty, "keep this").unwrap();
        assert!(fast_forward(&offer).unwrap_err().contains("local changes"));
        assert_eq!(fs::read_to_string(&dirty).unwrap(), "keep this");
        assert_eq!(git_ok(&checkout, &["rev-parse", "HEAD"]), before);
        fs::remove_file(&dirty).unwrap();
        fast_forward(&offer).unwrap();
        assert_eq!(git_ok(&checkout, &["rev-parse", "HEAD"]), offer.commit);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_rebuild_can_restore_the_previous_executable() {
        let dir = crate::temp_dir().join(format!("oak-rebuild-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let output = dir.join("oak.exe");
        fs::write(&output, b"old build").unwrap();
        let backup = reserve_output(&output, true).unwrap().unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"old build");
        fs::write(&output, b"bad build").unwrap();
        restore_output(&backup, &output).unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"old build");
        let _ = fs::remove_dir_all(dir);
    }
}
