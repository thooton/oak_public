//! What only the binaries need, so that neither a commit nor a new icon
//! rebuilds Oak's library crates:
//!
//! - `OAK_VERSION`, `OAK_COMMIT` and `OAK_UPDATE_REPO`, from git HEAD.
//! - On Windows (MSVC), the title bar's artwork (`assets/oak-icon.png`)
//!   rendered into an icon resource file, linked into `oak.exe` as icon
//!   resource 1.

use std::path::Path;

/// Where Oak's releases are (`.github/workflows/client.yml` publishes them).
const UPDATE_REPO: &str = "thooton/oak_public";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    version();
    icon();
}

fn version() {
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

fn icon() {
    const PNG: &str = "../../assets/oak-icon.png";
    const SIZES: &[i32] = &[16, 20, 24, 28, 32, 36, 40, 48, 64, 96, 128, 256];
    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;
    println!("cargo:rerun-if-changed={PNG}");
    let target = |var: &str, is: &str| std::env::var(var).is_ok_and(|v| v == is);
    if !target("CARGO_CFG_TARGET_OS", "windows") || !target("CARGO_CFG_TARGET_ENV", "msvc") {
        return;
    }
    fn resource(res: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
        res.extend((data.len() as u32).to_le_bytes());
        res.extend(32u32.to_le_bytes());
        for n in [0xffff, kind, 0xffff, id] {
            res.extend(n.to_le_bytes());
        }
        res.extend([0; 16]);
        res.extend(data);
        res.resize(res.len().next_multiple_of(4), 0);
    }
    let png = std::fs::read(PNG).unwrap();
    let logo = image::load_from_memory_with_format(&png, image::ImageFormat::Png).expect("Oak logo decodes");
    assert_eq!((logo.width(), logo.height()), (256, 256));
    let mut res = vec![];
    resource(&mut res, 0, 0, &[]);
    let mut group = vec![0, 0, 1, 0];
    group.extend((SIZES.len() as u16).to_le_bytes());
    for (i, &size) in SIZES.iter().enumerate() {
        let id = i as u16 + 1;
        let dib;
        let data = if size == 256 {
            &png
        } else {
            let pixels = logo.resize_exact(size as u32, size as u32, image::imageops::FilterType::Nearest).into_rgba8();
            let mut bitmap = Vec::new();
            bitmap.extend(40u32.to_le_bytes());
            bitmap.extend(size.to_le_bytes());
            bitmap.extend((size * 2).to_le_bytes());
            bitmap.extend([1, 0, 32, 0]);
            bitmap.extend([0; 24]);
            for row in pixels.rows().rev() {
                for image::Rgba([r, g, b, a]) in row.copied() {
                    assert_eq!(a, 255, "Oak's tile must be opaque");
                    bitmap.extend([b, g, r, a]);
                }
            }
            let mask_len = (size as usize).div_ceil(32) * 4 * size as usize;
            bitmap.resize(bitmap.len() + mask_len, 0);
            dib = bitmap;
            &dib
        };
        resource(&mut res, RT_ICON, id, data);
        group.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((data.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
    }
    resource(&mut res, RT_GROUP_ICON, 1, &group);
    let path = Path::new(&std::env::var("OUT_DIR").unwrap()).join("oak-icon.res");
    if std::fs::read(&path).ok().as_deref() != Some(res.as_slice()) {
        std::fs::write(&path, res).unwrap();
    }
    println!("cargo:rustc-link-arg-bin=oak={}", path.display());
}
