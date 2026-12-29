//! A phone on the computer's own network, reached without the command
//! center between: a WebRTC data channel, the one way a page from the web
//! may open to a computer beside it. The command center only introduces them
//! (the call "direct" brings the phone's offer and takes the answer back),
//! so whoever gets here has a phone's token, and each end knows the other's
//! key from there. It carries calls and what happens in an open
//! conversation; when it falls silent, either side goes back to the command
//! center.
//!
//! A message is JSON in pieces: a byte, 1 while more follows, then text.

use super::*;
use std::collections::VecDeque;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::AtomicU64;
use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

const PIECE: usize = 16_000;
/// The largest message taken: a phone sends larger ones the other way.
const LARGEST: usize = 4 << 20;
/// How long it may take to open, and how long the phone, which says
/// something every second, may be silent.
const OPENING: Duration = Duration::from_secs(15);
const SILENT: Duration = Duration::from_secs(6);

enum Got {
    Packet { at: SocketAddr, from: SocketAddr, bytes: Vec<u8> },
    /// An address of the phone's, found out.
    Phone(Candidate),
    Say(String),
}

/// The open ones, by phone.
static OPEN: LazyLock<Mutex<HashMap<String, (u64, mpsc::Sender<Got>)>>> = LazyLock::new(Mutex::default);
static COUNT: AtomicU64 = AtomicU64::new(0);

/// Tells a phone something; false when there is no direct way to it.
pub(super) fn say(client: &str, what: &Value) -> bool {
    OPEN.lock().unwrap().get(client).is_some_and(|(_, to)| to.send(Got::Say(what.to_string())).is_ok())
}

/// The phone lost its way here: what happens goes by the command center.
pub(super) fn close(client: &str) {
    OPEN.lock().unwrap().remove(client);
}

/// Answers a phone's offer, and waits for it from then on.
pub(super) fn answer(client: &str, offer: &str) -> Result<String, String> {
    let bad = |e: &dyn std::fmt::Display| format!("No direct connection: {e}");
    // A page doesn't learn its phone's address: it offers a name that the
    // phone answers to on its network.
    let (named, offer): (Vec<&str>, Vec<&str>) = offer.lines().partition(|l| l.starts_with("a=candidate:") && l.contains(".local "));
    let offer = SdpOffer::from_sdp_string(&(offer.join("\r\n") + "\r\n")).map_err(|e| bad(&e))?;
    let mut rtc = Rtc::builder().set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags())).build(Instant::now());
    let mut sockets = HashMap::new();
    for a in if_addrs::get_if_addrs().map_err(|e| bad(&e))? {
        // (One each: a packet leaves by the network it came from.)
        if a.is_loopback() || a.is_link_local() || !a.ip().is_ipv4() {
            continue;
        }
        let Ok(socket) = UdpSocket::bind((a.ip(), 0)) else { continue };
        let at = socket.local_addr().map_err(|e| bad(&e))?;
        rtc.add_local_candidate(Candidate::host(at, "udp").map_err(|e| bad(&e))?);
        sockets.insert(at, Arc::new(socket));
    }
    if sockets.is_empty() {
        return Err(bad(&"this computer has no network"));
    }
    let answer = rtc.sdp_api().accept_offer(offer).map_err(|e| bad(&e))?.to_sdp_string();
    let (to, got) = mpsc::channel();
    for (&at, socket) in &sockets {
        let (socket, to) = (socket.clone(), to.clone());
        std::thread::spawn(move || listen(at, &socket, &to));
    }
    for l in named {
        let (l, to) = (l.to_string(), to.clone());
        std::thread::spawn(move || {
            if let Some(c) = find(&l) {
                let _ = to.send(Got::Phone(c));
            }
        });
    }
    let client = client.to_string();
    std::thread::spawn(move || {
        let n = COUNT.fetch_add(1, Ordering::SeqCst) + 1;
        if let Err(e) = (Talk { client: client.clone(), n, rtc, sockets, to, got, channel: None, queue: VecDeque::new(), part: vec![] }).run() {
            eprintln!("direct connection to a phone: {e}");
        }
        OPEN.lock().unwrap().retain(|c, o| *c != client || o.0 != n);
    });
    Ok(answer)
}

/// Passes on what comes to `socket`, for as long as someone takes it.
fn listen(at: SocketAddr, socket: &UdpSocket, to: &mpsc::Sender<Got>) {
    let _ = socket.set_read_timeout(Some(Duration::from_secs(1)));
    let mut buf = [0u8; 2048];
    loop {
        let got = match socket.recv_from(&mut buf) {
            Ok((n, from)) => Got::Packet { at, from, bytes: buf[..n].to_vec() },
            // (Windows says here that an earlier packet wasn't taken. An
            // empty message only asks whether anyone is still there.)
            Err(_) => Got::Packet { at, from: at, bytes: vec![] },
        };
        if to.send(got).is_err() {
            return;
        }
    }
}

/// An offered address given by name, "candidate:1 1 udp 2113937151
/// 5f….local 54321 typ host", with the name looked up.
fn find(line: &str) -> Option<Candidate> {
    let mut words: Vec<&str> = line.strip_prefix("a=")?.split_whitespace().collect();
    if !words.get(2)?.eq_ignore_ascii_case("udp") {
        return None;
    }
    let ip = (*words.get(4)?, 0).to_socket_addrs().ok()?.find(SocketAddr::is_ipv4)?.ip().to_string();
    words[4] = &ip;
    Candidate::from_sdp_string(&words.join(" ")).ok()
}

struct Talk {
    client: String,
    n: u64,
    rtc: Rtc,
    sockets: HashMap<SocketAddr, Arc<UdpSocket>>,
    to: mpsc::Sender<Got>,
    got: mpsc::Receiver<Got>,
    channel: Option<ChannelId>,
    /// Pieces to be sent.
    queue: VecDeque<Vec<u8>>,
    /// What came of a message so far.
    part: Vec<u8>,
}

impl Talk {
    fn run(mut self) -> Result<(), String> {
        let said = |e: str0m::RtcError| e.to_string();
        let mut heard = Instant::now();
        while self.rtc.is_alive() {
            // The phone's stream from the command center is what its token
            // is checked for: this ends with it.
            let known = ON.load(Ordering::SeqCst) && PHONES.lock().unwrap().contains_key(&self.client);
            if !known || heard.elapsed() > if self.channel.is_some() { SILENT } else { OPENING } {
                self.rtc.disconnect();
                break;
            }
            if let Some(mut c) = self.channel.and_then(|id| self.rtc.channel(id)) {
                while let Some(p) = self.queue.front() {
                    if !c.write(true, p).map_err(said)? {
                        break; // (No room until some of it arrived.)
                    }
                    self.queue.pop_front();
                }
            }
            let until = loop {
                match self.rtc.poll_output().map_err(said)? {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        if let Some(s) = self.sockets.get(&t.source) {
                            let _ = s.send_to(&t.contents, t.destination);
                        }
                    }
                    Output::Event(Event::ChannelOpen(id, _)) => {
                        self.channel = Some(id);
                        heard = Instant::now();
                        OPEN.lock().unwrap().insert(self.client.clone(), (self.n, self.to.clone()));
                    }
                    Output::Event(Event::ChannelClose(_)) => return Ok(()),
                    Output::Event(Event::ChannelData(d)) => {
                        heard = Instant::now();
                        self.take(&d.data)?;
                    }
                    Output::Event(_) => {}
                }
            };
            let wait = until.saturating_duration_since(Instant::now()).min(Duration::from_millis(500));
            let now = match self.got.recv_timeout(wait) {
                Ok(Got::Packet { at, from, bytes }) if !bytes.is_empty() => {
                    let now = Instant::now();
                    // (Anyone can send here; what isn't understood is let go.)
                    if let Ok(contents) = bytes.as_slice().try_into() {
                        self.rtc.handle_input(Input::Receive(now, Receive { proto: Protocol::Udp, source: from, destination: at, contents })).map_err(said)?;
                    }
                    continue;
                }
                Ok(Got::Phone(c)) => {
                    self.rtc.add_remote_candidate(c);
                    Instant::now()
                }
                Ok(Got::Say(s)) => {
                    self.put(&s);
                    Instant::now()
                }
                _ => Instant::now(),
            };
            self.rtc.handle_input(Input::Timeout(now)).map_err(said)?;
        }
        Ok(())
    }

    fn put(&mut self, message: &str) {
        let mut pieces = message.as_bytes().chunks(PIECE).peekable();
        while let Some(p) = pieces.next() {
            let mut out = vec![pieces.peek().is_some() as u8];
            out.extend(p);
            self.queue.push_back(out);
        }
    }

    /// A piece from the phone: with the last of a message, does what it
    /// asks.
    fn take(&mut self, piece: &[u8]) -> Result<(), String> {
        let Some((more, rest)) = piece.split_first() else { return Ok(()) };
        self.part.extend(rest);
        if self.part.len() > LARGEST {
            return Err("a message was too large".into());
        }
        if *more == 1 {
            return Ok(());
        }
        let v: Value = serde_json::from_slice(&std::mem::take(&mut self.part)).map_err(|e| e.to_string())?;
        if v["ping"] == true {
            self.put("{}");
            return Ok(());
        }
        let (client, to) = (self.client.clone(), self.to.clone());
        std::thread::spawn(move || {
            let mut said = answered(&client, &text(&v, "m"), v["p"].clone());
            said["k"] = v["k"].clone();
            let _ = to.send(Got::Say(said.to_string()));
        });
        Ok(())
    }
}
