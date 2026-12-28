//! Stamps `OAK_VERSION`, `OAK_COMMIT`, and `OAK_UPDATE_REPO` from git HEAD.
//! Isolated in its own tiny crate so a new commit does not re-run build scripts
//! or recompile the rest of Oak.

use std::path::Path;

/// Where Oak's releases are (`.github/workflows/client.yml` publishes them).
const UPDATE_REPO: &str = "thooton/oak_public";

fn main() {
    for var in ["OAK_RELEASE", "OAK_BUILD_VERSION", "OAK_UPDATE_REPO"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let mut watch = vec!["HEAD".to_string(), "packed-refs".to_string()];
    if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watch.push(head_ref);
    }
    for w in watch {
        if let Some(p) = git(&["rev-parse", "--git-path", &w])
            && Path::new(&p).exists()
        {
            println!("cargo:rerun-if-changed={p}");
        }
    }
    let count = git(&["rev-list", "--count", "HEAD"]).unwrap_or_else(|| "0".into());
    let commit = git(&["rev-parse", "--short=10", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let release = std::env::var("OAK_RELEASE").is_ok_and(|v| v == "1");
    let version = match std::env::var("OAK_BUILD_VERSION") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => {
            let (major, minor) = (
                std::env::var("CARGO_PKG_VERSION_MAJOR").unwrap(),
                std::env::var("CARGO_PKG_VERSION_MINOR").unwrap(),
            );
            format!("{major}.{minor}.{count}{}", if release { "" } else { "-dev" })
        }
    };
    let repo = match std::env::var("OAK_UPDATE_REPO").map(|r| r.trim().to_string()) {
        Ok(r) if r == "none" => String::new(),
        Ok(r) if !r.is_empty() => r,
        _ => UPDATE_REPO.to_string(),
    };
    println!("cargo:rustc-env=OAK_VERSION={version}");
    println!("cargo:rustc-env=OAK_COMMIT={commit}");
    println!("cargo:rustc-env=OAK_UPDATE_REPO={repo}");
}
