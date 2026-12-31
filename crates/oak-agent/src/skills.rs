//! Oak skills directory discovery: `<oak-data>/skills/<name>/SKILL.md` and
//! `<folder>/.oak/skills/<name>/SKILL.md` (strictly Oak's own directories).
//! Rendered once into the session-start system prompt as a compact 1-line-per-
//! skill index so agents can `READ` a skill's `SKILL.md` on demand without
//! busting the prompt cache.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

/// Discovers Oak skills from `<oak-data>/skills/` and `<folder>/.oak/skills/`.
/// Project skills override global skills with the same name.
pub fn discover(folder: &Path) -> Vec<Skill> {
    let mut by_name: BTreeMap<String, Skill> = BTreeMap::new();
    let global_dir = crate::store::dir().join("skills");
    scan_dir(&global_dir, &mut by_name);
    if !folder.as_os_str().is_empty() {
        scan_dir(&folder.join(".oak").join("skills"), &mut by_name);
    }
    by_name.into_values().collect()
}

/// Compact Markdown index for `{{skills}}` in the system prompt. Empty when
/// no skills exist.
pub fn prompt_section(folder: &Path) -> String {
    let skills = discover(folder);
    if skills.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "# Skills\n\nAvailable Oak skills (call READ on a skill's SKILL.md when relevant to the task):\n",
    );
    for s in skills {
        let path = s.path.to_string_lossy().replace('\\', "/");
        if s.description.is_empty() {
            out.push_str(&format!("- {} ({path})\n", s.name));
        } else {
            out.push_str(&format!("- {} ({path}): {}\n", s.name, s.description));
        }
    }
    out.trim_end().to_string()
}

fn scan_dir(root: &Path, out: &mut BTreeMap<String, Skill>) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&skill_md) else { continue };
        let fallback_name = entry.file_name().to_string_lossy().trim().to_string();
        if fallback_name.is_empty() {
            continue;
        }
        let (name, description) = parse_header(&raw, &fallback_name);
        out.insert(name.to_ascii_lowercase(), Skill { name, description, path: skill_md });
    }
}

/// Reads optional YAML frontmatter (`name:` / `description:`), falling back to
/// the folder name and first non-empty prose line.
fn parse_header(raw: &str, fallback_name: &str) -> (String, String) {
    let mut name = fallback_name.to_string();
    let mut desc = String::new();
    let trimmed = raw.trim_start_matches('\u{feff}');
    let body = if let Some(rest) = trimmed.strip_prefix("---\n").or_else(|| trimmed.strip_prefix("---\r\n")) {
        if let Some(end) = rest.find("\n---").or_else(|| rest.find("\r\n---")) {
            let fm = &rest[..end];
            for line in fm.lines() {
                let line = line.trim();
                if let Some(v) = line.strip_prefix("name:") {
                    let v = unquote(v);
                    if !v.is_empty() {
                        name = v;
                    }
                } else if let Some(v) = line.strip_prefix("description:") {
                    let v = unquote(v);
                    if !v.is_empty() {
                        desc = v;
                    }
                }
            }
            let after = &rest[end + 4..];
            after.split_once('\n').map_or("", |(_, b)| b)
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    if desc.is_empty() {
        for line in body.lines() {
            let l = line.trim();
            if !l.is_empty() && !l.starts_with('#') && !l.starts_with("<!--") {
                desc = crate::tools::one_line(l);
                break;
            }
        }
    }
    if desc.chars().count() > 220 {
        desc = desc.chars().take(219).collect::<String>() + "…";
    }
    (name, desc)
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s[1..s.len() - 1].trim().to_string()
    } else {
        s.to_string()
    }
}
