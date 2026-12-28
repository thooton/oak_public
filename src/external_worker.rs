//! Authenticated local control of External conversations in the running app.
//! A run owns its connection: EOF cancels it even if the CLI was force-killed.

use crate::{App, Conversation, Session, api, store};
use eframe::egui;
use ring::hmac;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

mod cli;
#[cfg(test)]
mod tests;
pub use cli::main as cli_main;

const TICK: Duration = Duration::from_millis(125);
const HANDSHAKE: Duration = Duration::from_secs(5);
const MAX_FRAME: usize = 32 << 20;
const PRESET: &str = "GOOD PROMPT SWARMNOTE";
const APP_UNAVAILABLE: &str = "Could not reach the running Oak External bridge. Start or restart the updated Oak app, and use the same OAK_DIR.";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    #[default]
    Idle,
    Running,
    Ok,
    Error,
    Timeout,
    Cancelled,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
        }
    }

    fn state(self) -> &'static str {
        match self {
            Self::Ok => "done",
            Self::Timeout | Self::Cancelled => "idle",
            _ => self.name(),
        }
    }
}

/// Only metadata, not the report (the transcript already has that).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct External {
    pub(crate) turns: u64,
    pub(crate) last: Status,
    pub(crate) elapsed: u64,
    pub(crate) last_tool: String,
}

#[derive(Clone, Deserialize, Serialize)]
struct Info {
    id: String,
    name: String,
    turns: u64,
    status: Status,
    elapsed: u64,
    last_tool: String,
}

#[derive(Deserialize, Serialize)]
struct Start {
    name: String,
    prompt: String,
    cwd: PathBuf,
    session: Option<String>,
    timeout: Option<u64>,
    model: Option<String>,
}

#[derive(Deserialize, Serialize)]
enum Request {
    Run(Start),
    Status(String),
    Stop(String),
    List,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Outcome {
    status: Status,
    elapsed: u64,
    pub(crate) text: String,
    error: Option<String>,
}

#[derive(Deserialize, Serialize)]
enum Frame {
    Error(String),
    Started(Info),
    Finished(Outcome),
    Info(Info),
    List(Vec<Info>),
}

/// Shared between the CLI connection and the conversation worker. The first
/// cancellation reason wins; completion and cancellation serialize here.
pub(crate) struct Run {
    started: Instant,
    timeout: Option<u64>,
    state: Mutex<RunState>,
}

#[derive(Default)]
struct RunState {
    cancel: Option<Status>,
    outcome: Option<Outcome>,
    finished: bool,
    last_tool: String,
    last_text: String,
}

impl Run {
    pub(crate) fn new(timeout: Option<u64>) -> Arc<Self> {
        Arc::new(Self {
            started: Instant::now(),
            timeout,
            state: Mutex::default(),
        })
    }

    pub(crate) fn cancel(&self, why: Status) {
        let mut s = self.state.lock().unwrap();
        if !s.finished && s.cancel.is_none() {
            s.cancel = Some(why);
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        if !s.finished
            && s.cancel.is_none()
            && self
                .timeout
                .is_some_and(|t| self.started.elapsed() >= Duration::from_secs(t))
        {
            s.cancel = Some(Status::Timeout);
        }
        s.cancel.is_some()
    }

    pub(crate) fn tool(&self, name: &str) {
        self.state.lock().unwrap().last_tool = name.into();
    }

    /// Retain the last nonempty reply even if Freebuff makes a tool-only
    /// follow-up (such as suggesting the next prompts) after its prose.
    pub(crate) fn reply(&self, blocks: &[serde_json::Value]) {
        let text = blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !text.trim().is_empty() {
            self.state.lock().unwrap().last_text = text;
        }
    }

    pub(crate) fn latest_text(&self) -> String {
        std::mem::take(&mut self.state.lock().unwrap().last_text)
    }

    pub(crate) fn finish(&self, meta: &mut External, text: String, error: Option<String>) {
        let mut s = self.state.lock().unwrap();
        let status = s.cancel.unwrap_or_else(|| {
            if error.is_some() {
                Status::Error
            } else {
                Status::Ok
            }
        });
        let elapsed = self.started.elapsed().as_secs();
        meta.last = status;
        meta.elapsed = elapsed;
        meta.last_tool.clone_from(&s.last_tool);
        s.finished = true;
        s.outcome = Some(Outcome {
            status,
            elapsed,
            text,
            error,
        });
    }
}

#[derive(Deserialize, Serialize)]
struct Endpoint {
    port: u16,
    secret: [u8; 32],
}

/// Keep the credential in the user's config directory even when OAK_DIR
/// points into a shared workspace. Only the profile path is hashed here.
fn endpoint_file() -> io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let profile = store::dir().canonicalize()?;
    #[cfg(windows)]
    let profile = profile.to_string_lossy().to_lowercase();
    #[cfg(not(windows))]
    let profile = profile.as_os_str().as_encoded_bytes();
    let key: String = Sha256::digest(profile)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let home = dirs::config_dir().ok_or_else(|| io::Error::other("No user config directory"))?;
    Ok(home
        .join("oak")
        .join("external-worker")
        .join(format!("{key}.json")))
}

fn key(ep: &Endpoint) -> hmac::Key {
    hmac::Key::new(hmac::HMAC_SHA256, &ep.secret)
}

/// A different domain for each direction, so it isn't possible to use Oak
/// as an oracle for the client half of the handshake. Neither sends the secret.
fn challenge(role: u8, nonce: [u8; 32]) -> [u8; 33] {
    let mut msg = [role; 33];
    msg[1..].copy_from_slice(&nonce);
    msg
}

fn authenticate_server(sock: &mut TcpStream, key: &hmac::Key) -> io::Result<()> {
    let mut nonce = [0; 32];
    sock.read_exact(&mut nonce)?;
    let ours: [u8; 32] = rand::random();
    let mut response = [0; 64];
    response[..32].copy_from_slice(hmac::sign(key, &challenge(b'S', nonce)).as_ref());
    response[32..].copy_from_slice(&ours);
    sock.write_all(&response)?;
    let mut proof = [0; 32];
    sock.read_exact(&mut proof)?;
    hmac::verify(key, &challenge(b'C', ours), &proof)
        .map_err(|_| io::ErrorKind::PermissionDenied.into())
}

fn connect() -> io::Result<TcpStream> {
    let ep: Endpoint = store::read_json(&endpoint_file()?).ok_or(io::ErrorKind::NotFound)?;
    connect_to(&ep)
}

fn connect_to(ep: &Endpoint) -> io::Result<TcpStream> {
    let mut sock = TcpStream::connect_timeout(&([127, 0, 0, 1], ep.port).into(), HANDSHAKE)?;
    sock.set_read_timeout(Some(HANDSHAKE))?;
    sock.set_write_timeout(Some(HANDSHAKE))?;
    sock.set_nodelay(true)?;
    let nonce: [u8; 32] = rand::random();
    sock.write_all(&nonce)?;
    let mut response = [0; 64];
    sock.read_exact(&mut response)?;
    let key = key(ep);
    hmac::verify(&key, &challenge(b'S', nonce), &response[..32])
        .map_err(|_| io::ErrorKind::PermissionDenied)?;
    sock.write_all(
        hmac::sign(&key, &challenge(b'C', response[32..].try_into().unwrap())).as_ref(),
    )?;
    Ok(sock)
}

fn write_frame(sock: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let data = serde_json::to_vec(value)?;
    if data.len() > MAX_FRAME {
        return Err(io::Error::other("External worker message is too large"));
    }
    sock.write_all(&(data.len() as u32).to_be_bytes())?;
    sock.write_all(&data)
}

fn read_frame<T: DeserializeOwned>(sock: &mut impl Read) -> io::Result<T> {
    let mut len = [0; 4];
    sock.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::other("External worker message is too large"));
    }
    let mut data = vec![0; len];
    sock.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

type Bound = (Session, Info);
pub(crate) struct Incoming {
    request: Request,
    reply: mpsc::SyncSender<Result<Bound, Frame>>,
    run: Option<Arc<Run>>,
}

pub(crate) struct Bridge {
    inbox: mpsc::Receiver<Incoming>,
    path: PathBuf,
}

impl Bridge {
    pub(crate) fn start(ctx: &egui::Context) -> io::Result<Self> {
        let path = endpoint_file()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let endpoint = Endpoint {
            port: listener.local_addr()?.port(),
            secret: rand::random(),
        };
        let key = Arc::new(key(&endpoint));
        let (tx, inbox) = mpsc::sync_channel(32);
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("oak:external".into())
            .spawn(move || {
                let connections = Arc::new(());
                for sock in listener.incoming().flatten() {
                    if Arc::strong_count(&connections) > 32 {
                        continue;
                    }
                    let (key, tx, ctx, slot) =
                        (key.clone(), tx.clone(), ctx.clone(), connections.clone());
                    std::thread::spawn(move || {
                        let _slot = slot;
                        let _ = serve(sock, &key, &tx, &ctx);
                    });
                }
            })?;
        store::write_private_json(&path, &endpoint)?;
        Ok(Self { inbox, path })
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// No data is expected from a CLI after its one request. A read times out
/// while it is alive and wakes immediately on a normal or forced process exit.
fn disconnected(sock: &mut TcpStream) -> bool {
    match sock.read(&mut [0; 1]) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            ) =>
        {
            false
        }
        _ => true,
    }
}

fn serve(
    mut sock: TcpStream,
    key: &hmac::Key,
    tx: &mpsc::SyncSender<Incoming>,
    ctx: &egui::Context,
) -> io::Result<()> {
    sock.set_read_timeout(Some(HANDSHAKE))?;
    sock.set_write_timeout(Some(HANDSHAKE))?;
    sock.set_nodelay(true)?;
    authenticate_server(&mut sock, key)?;
    let request = read_frame(&mut sock)?;
    sock.set_read_timeout(Some(TICK))?;
    let run = match &request {
        Request::Run(s) => Some(Run::new(s.timeout)),
        _ => None,
    };
    // The local server may serve another model since Oak last asked it.
    if let Request::Run(Start { session: None, model: Some(m), .. }) = &request
        && (m.eq_ignore_ascii_case("local") || crate::local::serves(m))
    {
        crate::local::refresh();
    }
    let (reply, rx) = mpsc::sync_channel(1);
    if tx
        .try_send(Incoming {
            request,
            reply,
            run: run.clone(),
        })
        .is_err()
    {
        return write_frame(
            &mut sock,
            &Frame::Error("Oak is busy accepting External requests. Try again.".into()),
        );
    }
    ctx.request_repaint();
    let (session, info) = loop {
        match rx.try_recv() {
            Ok(Ok(bound)) => break bound,
            Ok(Err(frame)) => return write_frame(&mut sock, &frame),
            Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            Err(mpsc::TryRecvError::Empty) if disconnected(&mut sock) => {
                if let Some(run) = &run {
                    run.cancel(Status::Cancelled);
                }
                return Ok(());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    };
    let run = run.unwrap();
    if let Err(e) = write_frame(&mut sock, &Frame::Started(info)) {
        run.cancel(Status::Cancelled);
        session.wake_external();
        return Err(e);
    }
    loop {
        let outcome = run.state.lock().unwrap().outcome.take();
        if let Some(outcome) = outcome {
            return write_frame(&mut sock, &Frame::Finished(outcome));
        }
        if run.cancelled() {
            session.wake_external();
        }
        if disconnected(&mut sock) {
            run.cancel(Status::Cancelled);
            session.wake_external();
            return Ok(());
        }
    }
}

fn allowed(provider: api::Provider) -> bool {
    matches!(
        provider,
        api::Provider::Codex | api::Provider::Claude | api::Provider::Freebuff | api::Provider::Local
    )
}

fn resolve_model(
    model: &str,
    settings: &store::Settings,
) -> Result<(api::Provider, String), String> {
    use api::Provider::*;
    let alias = match model.to_ascii_lowercase().as_str() {
        "codex" => Some(Codex),
        "claude" => Some(Claude),
        "freebuff" => Some(Freebuff),
        "local" => Some(Local),
        _ => None,
    };
    let provider = alias.unwrap_or_else(|| api::Provider::of(model));
    if !allowed(provider) {
        return Err("External workers support only Codex, Claude, Freebuff and local models.".into());
    }
    if provider == Local {
        return local_model(alias.is_some(), model, crate::local::model_id());
    }
    if !provider.on() {
        return Err(format!("Sign in to {} in Oak first.", provider.name()));
    }
    let known = api::known_models();
    let exact = |id: &str| match provider {
        Codex => crate::codex::model(id).is_some(),
        Freebuff => crate::freebuff::model(id).is_some(),
        Claude => known.iter().any(|m| m.provider == Claude && m.id == id),
        _ => false,
    };
    if alias.is_none() {
        return exact(model)
            .then(|| (provider, model.into()))
            .ok_or_else(|| format!("Unknown External worker model: {model}"));
    }
    if exact(&settings.model) && settings.provider.is_none_or(|p| p == provider) {
        return Ok((provider, settings.model.clone()));
    }
    known
        .into_iter()
        .find(|m| m.provider == provider)
        .map(|m| (provider, m.id))
        .ok_or_else(|| {
            format!(
                "No {} model is available yet; open Oak and wait for its model list.",
                provider.name()
            )
        })
}

/// The user's own server's model (`id`, when a server was added), for the
/// `local` alias or its exact ID. Another `local/` ID is refused, though
/// the one server would answer it: its results would go under a wrong name.
fn local_model(alias: bool, model: &str, id: Option<String>) -> Result<(api::Provider, String), String> {
    let id = id.ok_or("Add a local server in Oak first: Home, + Add account, Local llama.cpp server.")?;
    if alias || model == id {
        Ok((api::Provider::Local, id))
    } else {
        Err(format!("The local server serves {id}, not {model}."))
    }
}

fn same_workspace(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    return left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase();
    #[cfg(not(windows))]
    return left == right;
}

fn info(session: &Session) -> Option<(i64, Info)> {
    let c = session.conv.lock().unwrap();
    let meta = c.external.as_ref()?;
    let l = session.live.lock().unwrap();
    let mut i = Info {
        id: c.id.clone(),
        name: c.title.clone(),
        turns: meta.turns,
        status: meta.last,
        elapsed: meta.elapsed,
        last_tool: meta.last_tool.clone(),
    };
    if let Some(run) = &l.external {
        i.status = Status::Running;
        i.elapsed = run.started.elapsed().as_secs();
        i.last_tool.clone_from(&run.state.lock().unwrap().last_tool);
    } else if l.busy {
        i.status = Status::Running;
    } else if l.error.is_some() {
        i.status = Status::Error;
    }
    Some((c.last_message_at, i))
}

impl App {
    pub(crate) fn external_requests(&mut self, ctx: &egui::Context) {
        while let Some(msg) = self
            .external_bridge
            .as_ref()
            .and_then(|b| b.inbox.try_recv().ok())
        {
            let Incoming {
                request,
                reply,
                run,
            } = msg;
            let stop = matches!(&request, Request::Stop(_));
            let result = match request {
                Request::Run(start) => {
                    let run = run.unwrap();
                    self.start_external(start, run.clone(), ctx).map_err(|e| {
                        run.state.lock().unwrap().cancel.map_or_else(
                            || Frame::Error(e),
                            |status| {
                                Frame::Finished(Outcome {
                                    status,
                                    elapsed: run.started.elapsed().as_secs(),
                                    text: String::new(),
                                    error: None,
                                })
                            },
                        )
                    })
                }
                Request::Status(id) | Request::Stop(id) => Err(
                    if let Some(s) = self
                        .sessions
                        .get(&id)
                        .filter(|s| s.conv.lock().unwrap().external.is_some())
                    {
                        if stop {
                            s.interrupt();
                        }
                        Frame::Info(info(s).unwrap().1)
                    } else {
                        Frame::Error(format!("External session not found: {id}"))
                    },
                ),
                Request::List => {
                    let mut rows: Vec<_> = self.sessions.values().filter_map(info).collect();
                    rows.sort_by(|(a, _), (b, _)| b.cmp(a));
                    Err(Frame::List(
                        rows.into_iter().take(50).map(|(_, i)| i).collect(),
                    ))
                }
            };
            let _ = reply.send(result);
        }
    }

    fn start_external(
        &mut self,
        start: Start,
        run: Arc<Run>,
        ctx: &egui::Context,
    ) -> Result<Bound, String> {
        if self.closing.is_some() {
            return Err("Oak is closing. Start it again before submitting a turn.".into());
        }
        if start.name.trim().is_empty()
            || start.name.contains(['\n', '\r'])
            || start.name.chars().count() > 160
            || start.prompt.trim().is_empty()
        {
            return Err("Pass a nonempty task and a one-line name (up to 160 characters).".into());
        }
        if !start.cwd.is_absolute() || !start.cwd.is_dir() {
            return Err("--cwd must be an absolute path to an existing directory.".into());
        }
        // Keep ordinary tool paths (not Windows verbatim syntax) but compare canonical paths.
        if run.cancelled() {
            return Err("The External request ended before the turn started.".into());
        }
        let (s, new) = if let Some(id) = &start.session {
            let s = self
                .sessions
                .get(id)
                .ok_or_else(|| format!("External session not found: {id}"))?;
            let c = s.conv.lock().unwrap();
            if c.external.is_none() {
                return Err(format!("External session not found: {id}"));
            }
            if !same_workspace(
                &c.folder.canonicalize().map_err(|e| e.to_string())?,
                &start.cwd.canonicalize().map_err(|e| e.to_string())?,
            ) {
                return Err(
                    "--cwd must match the existing External session's working folder.".into(),
                );
            }
            if let Some(choice) = &start.model {
                let provider = c.provider();
                let alias = match provider {
                    api::Provider::Codex => "codex",
                    api::Provider::Claude => "claude",
                    api::Provider::Local => "local",
                    _ => "freebuff",
                };
                if !choice.eq_ignore_ascii_case(alias) && choice != &c.model {
                    return Err("An External session keeps its original model. Omit --model or pass the same provider or model.".into());
                }
            }
            if !allowed(c.provider()) || !c.provider().on() {
                return Err("Sign in to the session's original provider in Oak first (for a local model, add its server).".into());
            }
            drop(c);
            (s.clone(), false)
        } else {
            let (provider, model) =
                resolve_model(start.model.as_deref().unwrap_or("freebuff"), &self.settings)?;
            let native = provider == api::Provider::Freebuff;
            let preset = self
                .settings
                .custom_prompts
                .iter()
                .find(|p| p.name.trim() == PRESET && !p.text.trim().is_empty())
                .cloned();
            let custom_prompt = match provider {
                api::Provider::Freebuff => None,
                // (Without the preset, a local model gets the Normal prompt.)
                api::Provider::Local => preset,
                _ => Some(preset.ok_or_else(|| {
                    format!("Create the {PRESET} custom system prompt in Oak Settings first.")
                })?),
            };
            let now = api::now_ms();
            let conv = Conversation {
                id: api::new_uuid(),
                folder: start.cwd,
                title: start.name.clone(),
                titled: true,
                provider: Some(provider),
                effort: crate::agent::effort_for(&model, &self.settings.effort),
                model,
                role: custom_prompt
                    .as_ref()
                    .map(|p| p.id.clone())
                    .unwrap_or_default(),
                custom_prompt,
                external: Some(External::default()),
                freebuff_native_tools: native,
                last_message_at: now,
                tool_policy: crate::agent::external_policy(self.settings.tool_policy.clone()),
                rolling: crate::rolling::State {
                    off: !self.settings.rolling,
                    ..Default::default()
                },
                ..Default::default()
            };
            (Session::start(conv, ctx.clone()), true)
        };
        let id = s.start_external_turn(run, start.name, start.prompt)?;
        if new {
            self.sessions.insert(id, s.clone());
        }
        Ok((s.clone(), info(&s).unwrap().1))
    }
}
