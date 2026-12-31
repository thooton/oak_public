//! Bundles the latest ripgrep release into `OUT_DIR/ripgrep.rs`.
//!
//! Isolated in `oak-sys` so edits in upper crates (and git commits) do not
//! re-run ripgrep checks or re-embed the ripgrep executable.

use std::io::Read;
use std::path::{Path, PathBuf};

const RG_REPO: &str = "https://github.com/BurntSushi/ripgrep";
const LSPCTL_REPO: &str = "https://github.com/spiritledsoftware/lspctl";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=OAK_RIPGREP");
    println!("cargo:rerun-if-env-changed=OAK_LSPCTL");
    println!("cargo:rerun-if-env-changed=OAK_RELEASE");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    let release = std::env::var("OAK_RELEASE").is_ok_and(|v| v == "1");
    bundle_ripgrep(&out, windows, release);
    bundle_lspctl(&out, windows, release);
}

fn bundle_ripgrep(out: &Path, windows: bool, release: bool) {
    let found = match std::env::var_os("OAK_RIPGREP").filter(|p| !p.is_empty()) {
        Some(p) => {
            let p = PathBuf::from(p);
            println!("cargo:rerun-if-changed={}", p.display());
            assert!(p.is_file(), "OAK_RIPGREP: {} isn't a file", p.display());
            Ok(("custom".to_string(), p))
        }
        None => download_ripgrep(&out.join("ripgrep"), windows, release),
    };
    let code = match found {
        Ok((version, exe)) => {
            let exe = exe.canonicalize().unwrap_or(exe);
            let exe = exe.to_str().expect("ripgrep's path isn't UTF-8");
            format!("pub static RG_VERSION: &str = {version:?};\npub static RG: &[u8] = include_bytes!({exe:?});\n")
        }
        Err(e) => {
            if release {
                panic!("Couldn't bundle ripgrep: {e} (OAK_RIPGREP can name an rg executable)");
            }
            println!("cargo:warning=Built without ripgrep: {e} (OAK_RIPGREP can name an rg executable)");
            "pub static RG_VERSION: &str = \"\";\npub static RG: &[u8] = &[];\n".to_string()
        }
    };
    let target_file = out.join("ripgrep.rs");
    if std::fs::read_to_string(&target_file).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(target_file, code).unwrap();
    }
}

fn bundle_lspctl(out: &Path, windows: bool, release: bool) {
    let found = match std::env::var_os("OAK_LSPCTL").filter(|p| !p.is_empty()) {
        Some(p) => {
            let p = PathBuf::from(p);
            println!("cargo:rerun-if-changed={}", p.display());
            assert!(p.is_file(), "OAK_LSPCTL: {} isn't a file", p.display());
            Ok(("custom".to_string(), p))
        }
        None => download_lspctl(&out.join("lspctl"), windows, release),
    };
    let code = match found {
        Ok((version, exe)) => {
            let exe = exe.canonicalize().unwrap_or(exe);
            let exe = exe.to_str().expect("lspctl's path isn't UTF-8");
            format!("pub static LSPCTL_VERSION: &str = {version:?};\npub static LSPCTL: &[u8] = include_bytes!({exe:?});\n")
        }
        Err(e) => {
            println!("cargo:warning=Built without lspctl: {e} (OAK_LSPCTL can name an lspctl executable)");
            "pub static LSPCTL_VERSION: &str = \"\";\npub static LSPCTL: &[u8] = &[];\n".to_string()
        }
    };
    let target_file = out.join("lspctl.rs");
    if std::fs::read_to_string(&target_file).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(target_file, code).unwrap();
    }
}

fn newest_cached(cache: &Path, exe_name: &str) -> Option<(String, PathBuf)> {
    let kept = |version: &str| Some(cache.join(version).join(exe_name)).filter(|p| p.is_file());
    let mut versions: Vec<String> = std::fs::read_dir(cache)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|v| kept(v).is_some())
        .collect();
    versions.sort_by_key(|v| v.split('.').map(|n| n.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>());
    let v = versions.pop()?;
    let p = kept(&v)?;
    Some((v, p))
}

fn download_ripgrep(cache: &Path, windows: bool, release: bool) -> Result<(String, PathBuf), String> {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let triple = match (os.as_str(), arch.as_str()) {
        ("linux" | "android", "x86_64" | "aarch64") => format!("{arch}-unknown-linux-musl"),
        ("windows", "x86_64" | "aarch64") => format!("{arch}-pc-windows-msvc"),
        ("macos", "x86_64" | "aarch64") => format!("{arch}-apple-darwin"),
        _ => return Err(format!("ripgrep publishes no build for {arch} {os}")),
    };
    let exe_name = if windows { "rg.exe" } else { "rg" };
    // Dev builds reuse an already-cached rg without hitting the network.
    if !release && let Some(cached) = newest_cached(cache, exe_name) {
        return Ok(cached);
    }
    let kept = |version: &str| Some(cache.join(version).join(exe_name)).filter(|p| p.is_file());
    let version = match latest_ripgrep() {
        Ok(v) => v,
        Err(e) => {
            let (v, _) = newest_cached(cache, exe_name).ok_or(e)?;
            println!("cargo:warning=Couldn't look for the latest ripgrep; bundling {v}, built before");
            v
        }
    };
    if let Some(p) = kept(&version) {
        return Ok((version, p));
    }
    let asset = format!("ripgrep-{version}-{triple}.{}", if windows { "zip" } else { "tar.gz" });
    let url = format!("{RG_REPO}/releases/download/{version}/{asset}");
    let archive = curl(&url)?;
    let sums = String::from_utf8_lossy(&curl(&format!("{url}.sha256"))?).to_lowercase();
    let want = sums
        .split(|c: char| !c.is_ascii_hexdigit())
        .find(|w| w.len() == 64)
        .ok_or_else(|| format!("{asset}.sha256 has no SHA-256"))?
        .to_string();
    let got: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&archive).iter().map(|b| format!("{b:02x}")).collect()
    };
    if got != want {
        return Err(format!("{asset} has SHA-256 {got}, its .sha256 says {want}"));
    }
    let bytes = if windows { from_zip(&archive, exe_name) } else { from_tar_gz(&archive, exe_name) }
        .ok_or_else(|| format!("{asset} has no {exe_name}"))?;
    let dir = cache.join(&version);
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let path = dir.join(exe_name);
    let tmp = dir.join(format!("{exe_name}.tmp"));
    std::fs::write(&tmp, &bytes)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("writing {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    if std::env::var("HOST") == std::env::var("TARGET") {
        let ok = std::process::Command::new(&path).arg("--version").output().is_ok_and(|o| o.status.success());
        if !ok {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("the rg from {asset} doesn't run"));
        }
    }
    Ok((version, path))
}

fn latest_release(repo: &str, name: &str) -> Result<String, String> {
    let head = std::process::Command::new("curl")
        .args(["-sSI", "--max-time", "20", &format!("{repo}/releases/latest")])
        .output()
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    let head = String::from_utf8_lossy(&head.stdout);
    head.lines()
        .find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.trim().eq_ignore_ascii_case("location").then(|| value.trim().rsplit('/').next().unwrap_or("").to_string())
        })
        .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .ok_or_else(|| format!("couldn't find {name}'s latest release (offline?)"))
}

fn latest_ripgrep() -> Result<String, String> {
    latest_release(RG_REPO, "ripgrep")
}

fn download_lspctl(cache: &Path, windows: bool, release: bool) -> Result<(String, PathBuf), String> {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let triple = match (os.as_str(), arch.as_str()) {
        ("linux", "x86_64" | "aarch64") => format!("{arch}-unknown-linux-gnu"),
        ("windows", "x86_64") => "x86_64-pc-windows-msvc".to_string(),
        ("macos", "x86_64" | "aarch64") => format!("{arch}-apple-darwin"),
        _ => return Err(format!("lspctl publishes no build for {arch} {os}")),
    };
    let exe_name = if windows { "lspctl.exe" } else { "lspctl" };
    if !release && let Some(cached) = newest_cached(cache, exe_name) {
        return Ok(cached);
    }
    let kept = |version: &str| Some(cache.join(version).join(exe_name)).filter(|p| p.is_file());
    let version = match latest_release(LSPCTL_REPO, "lspctl") {
        Ok(v) => v,
        Err(e) => {
            let (v, _) = newest_cached(cache, exe_name).ok_or(e)?;
            println!("cargo:warning=Couldn't look for the latest lspctl; bundling {v}, built before");
            v
        }
    };
    if let Some(p) = kept(&version) {
        return Ok((version, p));
    }
    let asset = format!("lspctl-{version}-{triple}.{}", if windows { "zip" } else { "tar.gz" });
    let url = format!("{LSPCTL_REPO}/releases/download/{version}/{asset}");
    let archive = curl(&url)?;
    let sums = String::from_utf8_lossy(&curl(&format!("{url}.sha256"))?).to_lowercase();
    let want = sums
        .split(|c: char| !c.is_ascii_hexdigit())
        .find(|w| w.len() == 64)
        .ok_or_else(|| format!("{asset}.sha256 has no SHA-256"))?
        .to_string();
    let got: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&archive).iter().map(|b| format!("{b:02x}")).collect()
    };
    if got != want {
        return Err(format!("{asset} has SHA-256 {got}, its .sha256 says {want}"));
    }
    let bytes = if windows { from_zip(&archive, exe_name) } else { from_tar_gz(&archive, exe_name) }
        .ok_or_else(|| format!("{asset} has no {exe_name}"))?;
    let dir = cache.join(&version);
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let path = dir.join(exe_name);
    let tmp = dir.join(format!("{exe_name}.tmp"));
    std::fs::write(&tmp, &bytes)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("writing {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    if std::env::var("HOST") == std::env::var("TARGET") {
        let ok = std::process::Command::new(&path).arg("--version").output().is_ok_and(|o| o.status.success());
        if !ok {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("the lspctl from {asset} doesn't run"));
        }
    }
    Ok((version, path))
}

fn curl(url: &str) -> Result<Vec<u8>, String> {
    let out = std::process::Command::new("curl")
        .args(["-sSfL", "--retry", "2", "--max-time", "120", url])
        .output()
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("downloading {url}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

fn from_tar_gz(archive: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut tar = vec![];
    flate2::read::GzDecoder::new(archive).read_to_end(&mut tar).ok()?;
    let field = |b: &[u8]| String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or(b)).into_owned();
    let mut at = 0;
    while at + 512 <= tar.len() {
        let h = &tar[at..at + 512];
        if h.iter().all(|&b| b == 0) {
            break;
        }
        let size = usize::from_str_radix(field(&h[124..136]).trim(), 8).ok()?;
        let path = if &h[257..262] == b"ustar" && h[345] != 0 {
            format!("{}/{}", field(&h[345..500]), field(&h[..100]))
        } else {
            field(&h[..100])
        };
        let data = at + 512;
        if matches!(h[156], b'0' | 0) && path.rsplit('/').next() == Some(name) {
            return tar.get(data..data + size).map(<[u8]>::to_vec);
        }
        at = data + size.div_ceil(512) * 512;
    }
    None
}

fn from_zip(zip: &[u8], name: &str) -> Option<Vec<u8>> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(zip.get(i..i + 2)?.try_into().ok()?) as usize);
    let u32_at = |i: usize| Some(u32::from_le_bytes(zip.get(i..i + 4)?.try_into().ok()?) as usize);
    let end = (0..zip.len().saturating_sub(21)).rev().find(|&i| zip[i..].starts_with(b"PK\x05\x06"))?;
    let (count, mut at) = (u16_at(end + 10)?, u32_at(end + 16)?);
    for _ in 0..count {
        if !zip.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (method, packed, size) = (u16_at(at + 10)?, u32_at(at + 20)?, u32_at(at + 24)?);
        let (name_len, extra_len, comment_len, local) = (u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?, u32_at(at + 42)?);
        let path = String::from_utf8_lossy(zip.get(at + 46..at + 46 + name_len)?);
        if path.rsplit(['/', '\\']).next() == Some(name) {
            let data = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let packed = zip.get(data..data + packed)?;
            return match method {
                0 => Some(packed.to_vec()),
                8 => {
                    let mut out = Vec::with_capacity(size);
                    flate2::read::DeflateDecoder::new(packed).read_to_end(&mut out).ok()?;
                    (out.len() == size).then_some(out)
                }
                _ => None,
            };
        }
        at += 46 + name_len + extra_len + comment_len;
    }
    None
}
