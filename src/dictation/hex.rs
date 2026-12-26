//! Hex (github.com/anomalyco/hex), the speech recognizer, through its
//! local API: on this machine only. The Hex app's own is used while it
//! runs (`local-api.json` in its folder says where it answers); otherwise
//! `hex service --embedded` is started and kept until `rest`: its first line says
//! where it answers, and it ends with its stdin, so with Oak.

use serde::Deserialize;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

/// The model used when Hex has none yet: quick, and made for writing
/// while one talks.
const FIRST_MODEL: &str = "parakeet_unified_en";

#[derive(Clone)]
pub(crate) struct Endpoint {
    url: String,
    token: String,
}

#[derive(Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Model {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) installed: bool,
    pub(crate) download_bytes: u64,
    pub(crate) languages: Vec<String>,
}

/// The service Oak started (its stdin is in the child).
static SERVICE: Mutex<Option<(Child, Endpoint)>> = Mutex::new(None);

fn folder() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("hex"))
}

/// Hex's program, if it is installed.
#[cfg(windows)]
pub(crate) fn exe() -> Option<PathBuf> {
    let dir = folder()?;
    let version = std::fs::read_to_string(dir.join("current-version")).ok()?;
    Some(dir.join("versions").join(version.trim()).join("hex.exe")).filter(|p| p.is_file())
}

/// Hex's program, if it is installed: by its own installer, else by a
/// package, on the PATH (where another program can have that name).
#[cfg(not(windows))]
pub(crate) fn exe() -> Option<PathBuf> {
    if let Some(p) = folder().map(|d| d.join("current/hex")).filter(|p| p.is_file()) {
        return Some(p);
    }
    static PACKAGED: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut packaged = PACKAGED.lock().unwrap();
    if packaged.as_ref().is_none_or(|p| !p.is_file()) {
        let dirs = std::env::var_os("PATH")?;
        *packaged = std::env::split_paths(&dirs).map(|d| d.join("hex")).filter(|p| p.is_file()).find(|p| {
            let said = Command::new(p).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output();
            said.is_ok_and(|o| o.status.success() && is_hex(&String::from_utf8_lossy(&o.stdout)))
        });
    }
    packaged.clone()
}

/// What `hex --version` says is Hex's: its name and a version.
#[cfg(not(windows))]
fn is_hex(said: &str) -> bool {
    let mut words = said.split_whitespace();
    words.next().is_some_and(|w| w.eq_ignore_ascii_case("hex")) && words.next().is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()) && v.contains('.')) && words.next().is_none()
}

fn client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    crate::api::client_builder().no_proxy().timeout(timeout).build().map_err(|e| e.to_string())
}

/// The answer's body, or why not: Hex's own word for it, if it has one.
fn body(r: reqwest::Result<reqwest::blocking::Response>) -> Result<Vec<u8>, String> {
    let r = r.map_err(|e| format!("Hex didn't answer: {}", e.without_url()))?;
    let status = r.status();
    let bytes = r.bytes().map_err(|e| e.without_url().to_string())?;
    if status.is_success() {
        return Ok(bytes.to_vec());
    }
    let code = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v["code"].as_str().map(String::from));
    Err(format!("Hex said {}", code.unwrap_or_else(|| status.to_string())))
}

/// Where Hex answers; its service is started if nothing does.
pub(super) fn endpoint() -> Result<Endpoint, String> {
    let app = || {
        let v: Value = serde_json::from_slice(&std::fs::read(folder()?.join("local-api.json")).ok()?).ok()?;
        let at = Endpoint { url: format!("http://127.0.0.1:{}", v["port"].as_u64()?), token: v["token"].as_str()?.to_string() };
        // (One that quit leaves the file.)
        body(client(Duration::from_secs(3)).ok()?.get(format!("{}/models", at.url)).bearer_auth(&at.token).send()).ok()?;
        Some(at)
    };
    if let Some(at) = app() {
        return Ok(at);
    }
    let mut service = SERVICE.lock().unwrap();
    if let Some((child, at)) = service.as_mut()
        && matches!(child.try_wait(), Ok(None))
    {
        return Ok(at.clone());
    }
    let (child, at) = begin()?;
    *service = Some((child, at.clone()));
    Ok(at)
}

fn begin() -> Result<(Child, Endpoint), String> {
    let mut cmd = Command::new(exe().ok_or("Hex isn't installed")?);
    cmd.args(["service", "--embedded"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    quiet(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("Hex didn't start: {e}"))?;
    let out = child.stdout.take().ok_or("Hex says nothing")?;
    let (tx, rx) = mpsc::channel();
    // (Read to its end, so it never waits for room to write.)
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.trim_start().starts_with('{') {
                let _ = tx.send(line);
            }
        }
    });
    let ready = rx.recv_timeout(Duration::from_secs(60)).ok().and_then(|l| serde_json::from_str::<Value>(&l).ok()).unwrap_or_default();
    let url = ready["url"].as_str().filter(|u| u.starts_with("http://127.0.0.1:") && ready["type"] == "ready");
    match (url, ready["token"].as_str()) {
        (Some(url), Some(token)) => Ok((child, Endpoint { url: url.into(), token: token.into() })),
        _ => {
            let _ = child.kill();
            Err("Hex started but didn't say where it answers".into())
        }
    }
}

fn quiet(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Ends the service Oak started, which frees its model's memory.
pub(super) fn rest() {
    let service = SERVICE.lock().unwrap().take();
    if let Some((mut child, _)) = service {
        drop(child.stdin.take());
        std::thread::sleep(Duration::from_secs(3));
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The models Hex has or can download, for a picker.
pub(crate) fn catalog() -> Result<Vec<Model>, String> {
    models(&endpoint()?)
}

pub(super) fn models(at: &Endpoint) -> Result<Vec<Model>, String> {
    let b = body(client(Duration::from_secs(10))?.get(format!("{}/models", at.url)).bearer_auth(&at.token).send())?;
    serde_json::from_slice(&b).map_err(|e| format!("Hex's list of models can't be read: {e}"))
}

/// The model to use: the one picked, else one Hex has, else its first.
pub(crate) fn pick(models: &[Model], picked: &str) -> String {
    let there = models.iter().find(|m| m.id == picked).or(models.iter().find(|m| m.installed));
    there.map_or(FIRST_MODEL, |m| m.id.as_str()).to_string()
}

/// The language to ask for: the one picked, else English, else the
/// model's own finding out, of those it knows.
pub(super) fn language(model: Option<&Model>, picked: &str) -> String {
    let knows = model.map(|m| m.languages.as_slice()).unwrap_or_default();
    [picked, "en", "auto"].into_iter().find(|l| knows.iter().any(|k| k == l)).map(String::from).or(knows.first().cloned()).unwrap_or_else(|| "en".into())
}

/// Has `model` loaded, downloading it first if need be; `tell` hears how
/// that goes.
pub(super) fn prepare(at: &Endpoint, model: &str, language: &str, mut tell: impl FnMut(String)) -> Result<(), String> {
    let r = client(Duration::from_secs(4 * 3600))?
        .post(format!("{}/models/{model}/prepare", at.url))
        .query(&[("language", language)])
        .header("content-type", "application/json")
        .bearer_auth(&at.token)
        .send();
    let r = match r {
        Ok(r) if r.status().is_success() => r,
        r => return body(r).map(|_| ()),
    };
    for line in BufReader::new(r).lines().map_while(Result::ok) {
        let Some(v) = line.strip_prefix("data:").and_then(|d| serde_json::from_str::<Value>(d.trim()).ok()) else { continue };
        match v["type"].as_str().unwrap_or_default() {
            "ok" => return Ok(()),
            "downloading" => {
                let (done, all) = (v["downloadedBytes"].as_f64().unwrap_or(0.0), v["totalBytes"].as_f64().unwrap_or(0.0));
                tell(format!("Downloading the speech model, {:.0}% of {:.0} MB. You can talk already.", 100.0 * done / all.max(1.0), all / 1e6));
            }
            "verifying" | "loading" => tell("Loading the speech model. You can talk already.".into()),
            "error" => return Err(v["message"].as_str().or(v["code"].as_str()).unwrap_or("the speech model couldn't be loaded").into()),
            _ => {}
        }
    }
    Err("Hex stopped before the speech model was ready".into())
}

/// The words in `wav` (at most 30 seconds).
pub(super) fn transcribe(at: &Endpoint, model: &str, language: &str, wav: Vec<u8>) -> Result<String, String> {
    let r = client(Duration::from_secs(180))?
        .post(format!("{}/transcriptions", at.url))
        .query(&[("model", model), ("language", language)])
        .header("content-type", "audio/wav")
        .bearer_auth(&at.token)
        .body(wav)
        .send();
    let v: Value = serde_json::from_slice(&body(r)?).map_err(|e| format!("Hex's words can't be read: {e}"))?;
    Ok(v["transcript"].as_str().unwrap_or_default().trim().to_string())
}

/// Hex's own installer, for this user.
#[cfg(windows)]
fn installer() -> Command {
    let script = "$ErrorActionPreference='Stop'; $f=Join-Path $env:TEMP 'oak-hex-install.ps1'; Invoke-WebRequest https://anoma.ly/hex/files/install-windows.ps1 -UseBasicParsing -OutFile $f; & $f; Remove-Item $f -ErrorAction SilentlyContinue";
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]);
    cmd
}

/// Hex's own installer, for this user (downloaded whole before it runs).
#[cfg(not(windows))]
fn installer() -> Command {
    let script = "set -e; f=$(mktemp); trap 'rm -f \"$f\"' EXIT; curl -fsSL https://anoma.ly/hex/files/install-linux.sh -o \"$f\"; sh \"$f\"";
    let mut cmd = Command::new("sh");
    cmd.args(["-c", script]);
    cmd
}

/// Installs Hex for this user with its own installer, waiting for it.
pub(crate) fn install() -> Result<(), String> {
    let mut cmd = installer();
    cmd.stdin(Stdio::null());
    quiet(&mut cmd);
    let out = cmd.output().map_err(|e| format!("Hex's installer didn't start: {e}"))?;
    if out.status.success() && exe().is_some() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("its installer failed").to_string();
    Err(format!("Hex wasn't installed: {why}"))
}

#[cfg(all(test, not(windows)))]
mod tests {
    #[test]
    fn another_program_named_hex_is_not_hex() {
        assert!(super::is_hex("hex 3.9.1\n"));
        assert!(!super::is_hex("hex from basez 1.6.2") && !super::is_hex("usage: hex file") && !super::is_hex(""));
    }
}
