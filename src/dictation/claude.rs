//! Dictation written down by Anthropic, over the socket Claude Code's voice
//! mode uses, with the Claude login Oak has. It is not a public API: it can
//! change or stop any day, so it is only ever used when picked (`ID`).
//!
//! What is said goes out as it is said, 16-bit samples in binary frames. An
//! answer (`TranscriptText`) is the whole of what is being said, which the
//! next replaces, until `TranscriptEndpoint` ends it.

use super::*;
use base64::Engine;
use serde_json::Value;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::Instant;

/// `How::model` when this is picked in place of one of Hex's.
pub(crate) const ID: &str = "claude";
/// The languages it knows.
pub(crate) const LANGUAGES: [&str; 20] = ["en", "es", "fr", "ja", "de", "pt", "it", "ko", "hi", "id", "ru", "pl", "tr", "nl", "uk", "el", "cs", "da", "sv", "no"];

const PATH: &str = "/api/ws/speech_to_text/voice_stream";
/// The service hangs up on a quiet socket.
const ALIVE: Duration = Duration::from_secs(8);
/// After the last sample: how long to wait for words, with none coming and
/// at all.
const QUIET: Duration = Duration::from_millis(1500);
const LAST: Duration = Duration::from_secs(5);
const CONNECT: Duration = Duration::from_secs(15);

trait Stream: Read + Write + Send {
    fn tcp(&self) -> &TcpStream;
}

impl Stream for TcpStream {
    fn tcp(&self) -> &TcpStream {
        self
    }
}

impl Stream for rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    fn tcp(&self) -> &TcpStream {
        &self.sock
    }
}

/// The open socket.
pub(super) struct Socket {
    io: Box<dyn Stream>,
    /// Read, and not a whole message yet.
    rest: Vec<u8>,
    closed: bool,
}

/// What a refused connection was: a login to renew, or another reason.
enum Refused {
    Login,
    Other(String),
}

/// Opens the socket with the login in use, renewed once when it is refused.
pub(super) fn open(language: &str) -> Result<Socket, String> {
    let base = crate::bench::api_base();
    match connect(base, &crate::api::voice_login(false)?, language) {
        Ok(s) => return Ok(s),
        Err(Refused::Other(e)) => return Err(e),
        Err(Refused::Login) => {}
    }
    match connect(base, &crate::api::voice_login(true)?, language) {
        Ok(s) => Ok(s),
        Err(Refused::Other(e)) => Err(e),
        Err(Refused::Login) => Err("Claude refused the sign-in for speech. Sign in again on Home, or pick another speech model.".into()),
    }
}

/// `base` is the API's address (plain http only in tests).
fn connect(base: &str, token: &str, language: &str) -> Result<Socket, Refused> {
    let other = |e: String| Refused::Other(format!("Couldn't reach Claude's speech service: {e}"));
    let (secure, rest) = match base.split_once("://") {
        Some((scheme, rest)) => (scheme == "https", rest),
        None => (true, base),
    };
    let host = rest.split('/').next().unwrap_or(rest);
    let (name, port) = host.rsplit_once(':').and_then(|(n, p)| Some((n, p.parse().ok()?))).unwrap_or((host, if secure { 443 } else { 80 }));
    let tcp = if secure { crate::route::connect(name, port).map_err(other)? } else { TcpStream::connect((name, port)).map_err(|e| other(e.to_string()))? };
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(CONNECT));
    let _ = tcp.set_write_timeout(Some(CONNECT));
    let mut io: Box<dyn Stream> = if secure { Box::new(crate::route::tls(name, tcp).map_err(other)?) } else { Box::new(tcp) };
    let key = base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 16]>());
    let language = if LANGUAGES.contains(&language) { language } else { "en" };
    let hello = format!(
        "GET {PATH}?encoding=linear16&sample_rate={RATE}&channels=1&endpointing_ms=300&utterance_end_ms=1000&language={language}&use_conversation_engine=true HTTP/1.1\r\n\
         Host: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\
         Authorization: Bearer {token}\r\nUser-Agent: {}\r\nx-app: cli\r\n\r\n",
        crate::api::user_agent()
    );
    io.write_all(hello.as_bytes()).and_then(|()| io.flush()).map_err(|e| other(e.to_string()))?;
    // A byte at a time, so no frame is taken with the answer.
    let mut head = vec![];
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match io.read(&mut b) {
            Ok(1) if head.len() < 32_768 => head.push(b[0]),
            Ok(_) => return Err(other("it hung up".into())),
            Err(e) => return Err(other(e.to_string())),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let status = head.split_whitespace().nth(1).unwrap_or("?");
    match status {
        "101" => {}
        "401" => return Err(Refused::Login),
        "403" => return Err(Refused::Other("Claude's speech service isn't open to this login. Pick another speech model.".into())),
        s => return Err(Refused::Other(format!("Claude's speech service refused (HTTP {s})"))),
    }
    let _ = io.tcp().set_nonblocking(true);
    Ok(Socket { io, rest: vec![], closed: false })
}

impl Socket {
    fn send(&mut self, opcode: u8, data: &[u8]) -> Result<(), String> {
        let _ = self.io.tcp().set_nonblocking(false);
        let sent = self.io.write_all(&crate::cdp::frame(opcode, data, true)).and_then(|()| self.io.flush());
        let _ = self.io.tcp().set_nonblocking(true);
        sent.map_err(|e| format!("Lost Claude's speech service: {e}"))
    }

    fn say(&mut self, what: &str) -> Result<(), String> {
        self.send(0x1, format!("{{\"type\":\"{what}\"}}").as_bytes())
    }

    /// The messages that came since.
    fn read(&mut self) -> Vec<Value> {
        let mut buf = [0u8; 8192];
        while !self.closed {
            match self.io.read(&mut buf) {
                Ok(0) => self.closed = true,
                Ok(n) => self.rest.extend(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                Err(_) => self.closed = true,
            }
        }
        let mut out = vec![];
        loop {
            let mut from = std::io::Cursor::new(&self.rest[..]);
            let Ok((opcode, data)) = crate::cdp::ws_read(&mut from) else { break };
            let used = from.position() as usize;
            self.rest.drain(..used);
            match opcode {
                0x8 => self.closed = true,
                0x9 => drop(self.send(0xA, &data)),
                _ => out.extend(serde_json::from_slice::<Value>(&data)),
            }
        }
        out
    }
}

/// What a message says went wrong.
fn failure(v: &Value) -> String {
    let why = ["description", "message", "error_code"].iter().find_map(|k| v[*k].as_str()).or(v["error"]["message"].as_str()).unwrap_or("it gave no reason");
    format!("Claude's speech service: {}", crate::look::one_line(why))
}

/// Dictates through `open`'s socket: `hear` gives what was heard since,
/// and once told it is the last, stops the microphone.
pub(super) fn run(h: &Heard, how: &How, ctx: &eframe::egui::Context, mut hear: impl FnMut(bool) -> Vec<f32>, open: impl FnOnce() -> Result<Socket, String> + Send + 'static) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(open()));
    let clean = |s: &str| if how.no_fillers { listen::without_fillers(s) } else { s.trim().to_string() };
    // What is being said, ended: it stays as it is.
    let end = |l: &mut Live| {
        let s = std::mem::take(&mut l.saying);
        if !s.is_empty() {
            l.said.push(s);
        }
    };
    let mut socket: Option<Socket> = None;
    let mut waiting: Vec<u8> = vec![];
    let (since, mut alive) = (Instant::now(), Instant::now());
    // When everything had been sent, and when something last came after.
    let mut sent: Option<(Instant, Instant)> = None;
    loop {
        if h.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let last = h.stop.load(Ordering::Acquire);
        if sent.is_none() {
            waiting.extend(hear(last).iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
        }
        // (Said before it is open, it waits and is sent after.)
        let Some(s) = &mut socket else {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(r) => {
                    let mut s = r?;
                    s.say("KeepAlive")?;
                    alive = Instant::now();
                    socket = Some(s);
                }
                Err(mpsc::RecvTimeoutError::Timeout) if since.elapsed() < CONNECT * 2 => {}
                Err(_) => return Err("Claude's speech service didn't answer".into()),
            }
            continue;
        };
        if sent.is_none() {
            for piece in waiting.chunks(32_000) {
                s.send(0x2, piece)?;
            }
            waiting.clear();
            if last {
                s.say("CloseStream")?;
                sent = Some((Instant::now(), Instant::now()));
            } else if alive.elapsed() >= ALIVE {
                s.say("KeepAlive")?;
                alive = Instant::now();
            }
        }
        let mut done = false;
        for v in s.read() {
            if let Some((_, heard)) = &mut sent {
                *heard = Instant::now();
            }
            match v["type"].as_str().unwrap_or("") {
                "TranscriptText" | "TranscriptInterim" => {
                    let text = clean(v["data"].as_str().unwrap_or(""));
                    if !text.is_empty() {
                        h.change(ctx, |l| l.saying = text);
                    }
                }
                "TranscriptEndpoint" => {
                    h.change(ctx, end);
                    done = sent.is_some();
                }
                "TranscriptError" | "error" => {
                    h.change(ctx, end);
                    return Err(failure(&v));
                }
                _ => {}
            }
        }
        done |= s.closed || sent.is_some_and(|(at, heard)| at.elapsed() >= LAST || heard.elapsed() >= QUIET);
        if done {
            h.change(ctx, end);
            let _ = s.send(0x8, &1000u16.to_be_bytes());
            return if sent.is_some() { Ok(()) } else { Err("Claude's speech service ended the dictation".into()) };
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A stand-in for the service: writes a sentence once it hears
    /// something, and another after `CloseStream`. Gives what it was asked.
    fn service(listener: TcpListener) -> std::thread::JoinHandle<(String, usize, Vec<String>)> {
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut head = vec![];
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n").unwrap();
            let (mut bytes, mut said) = (0, vec![]);
            let tell = |s: &mut TcpStream, v: &str| s.write_all(&crate::cdp::frame(0x1, v.as_bytes(), false)).unwrap();
            while let Ok((op, data)) = crate::cdp::ws_read(&mut s) {
                match op {
                    0x2 => {
                        if bytes == 0 {
                            tell(&mut s, r#"{"type":"TranscriptText","data":"Fix the"}"#);
                            tell(&mut s, r#"{"type":"TranscriptText","data":"Fix the save race."}"#);
                            tell(&mut s, r#"{"type":"TranscriptEndpoint"}"#);
                        }
                        bytes += data.len();
                    }
                    0x1 => {
                        let what = serde_json::from_slice::<Value>(&data).unwrap()["type"].as_str().unwrap().to_string();
                        if what == "CloseStream" {
                            tell(&mut s, r#"{"type":"TranscriptText","data":"Then run the tests."}"#);
                            tell(&mut s, r#"{"type":"TranscriptEndpoint"}"#);
                        }
                        said.push(what);
                    }
                    _ => break,
                }
            }
            (String::from_utf8(head).unwrap(), bytes, said)
        })
    }

    #[test]
    fn what_is_said_comes_back_written() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let served = service(listener);
        let h = Heard::default();
        let mut heard = 0;
        let hear = |last: bool| {
            heard += 1;
            // (Stopped once some was heard.)
            if heard == 8 {
                h.stop.store(true, Ordering::Release);
            }
            if last { vec![] } else { vec![0.25; 1600] }
        };
        let open = move || connect(&base, "a-login", "xx").map_err(|_| "refused".to_string());
        run(&h, &How::default(), &Default::default(), hear, open).unwrap();
        assert_eq!(h.live().words(), "Fix the save race. Then run the tests.");
        let (head, bytes, said) = served.join().unwrap();
        assert!(head.starts_with(&format!("GET {PATH}?encoding=linear16&sample_rate=16000&channels=1")) && head.contains("language=en&"), "{head}");
        assert!(head.contains("Authorization: Bearer a-login\r\n"));
        assert_eq!(bytes, 8 * 1600 * 2, "all of it was sent");
        assert_eq!(said, ["KeepAlive", "CloseStream"]);
    }

    #[test]
    fn a_refusal_says_why() {
        for (answer, login) in [("401 Unauthorized", true), ("403 Forbidden", false), ("500 Oops", false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let served = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let _ = s.read(&mut [0u8; 4096]);
                let _ = s.write_all(format!("HTTP/1.1 {answer}\r\n\r\n").as_bytes());
                s
            });
            let got = connect(&base, "x", "en");
            assert!(matches!(got, Err(Refused::Login)) == login && got.is_err(), "{answer}");
            drop(served.join());
        }
    }
}
