//! Which way model requests leave the machine (Settings, "Model requests"):
//! by the system's default route, like everything else, or around a VPN
//! while tools, web search and FETCH stay in it. Linux only; elsewhere the
//! choice is always the default route.
//!
//! - An interface: sockets are bound to it (`SO_BINDTODEVICE`), so the
//!   VPN's routing rules don't apply to them. Enough for a plain WireGuard
//!   tunnel.
//! - Outside Mullvad: while connected, Mullvad's firewall rejects all that
//!   leaves outside its tunnel, whatever it is bound to, except from the
//!   processes in its split tunneling group. Only the user puts one there:
//!   Oak never runs `mullvad-exclude`. It offers a desktop entry, "Oak model
//!   relay" (`oak --model-relay`), which the user starts from Mullvad's
//!   Split tunneling page. That is a SOCKS5 server on the loopback address
//!   which only takes who knows its token, and Oak sends model requests
//!   through it. It runs until the choice changes or the user logs out.
//!
//! A chosen way that isn't there fails the request, saying why, and never
//! falls back on the VPN. (Outside Mullvad with no tunnel up needs no
//! relay: the default route is already outside.)

use std::net::TcpStream;
use std::sync::Mutex;

/// The setting's value for the relay.
pub const MULLVAD: &str = "mullvad";
/// What the setting's value for an interface starts with; its name follows.
pub const INTERFACE: &str = "if:";

/// The setting (`Settings::model_route`): empty, `MULLVAD`, or `INTERFACE`
/// and a name.
static CHOICE: Mutex<String> = Mutex::new(String::new());

/// Puts the setting in force. Requests under way finish as they started.
pub fn set(choice: &str) {
    *CHOICE.lock().unwrap() = choice.to_string();
}

/// How a request goes now.
#[derive(Clone, PartialEq, Debug)]
enum Way {
    Default,
    #[cfg(target_os = "linux")]
    Interface(String),
    #[cfg(target_os = "linux")]
    Relay { port: u16, token: String },
}

/// The chosen way can't be taken: why, as the user reads it.
#[derive(Clone, PartialEq, Debug)]
pub struct Unavailable(String);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unavailable {}

#[cfg(not(target_os = "linux"))]
fn way() -> Result<Way, Unavailable> {
    Ok(Way::Default)
}

#[cfg(target_os = "linux")]
use linux::way;
#[cfg(target_os = "linux")]
pub use linux::*;

/// The client model requests are sent with, for the way they go now.
/// `redirects` false answers a redirect instead of following it. One client
/// for the way in use: its clones share a connection pool, dropped when
/// the way changes.
pub fn client(redirects: bool) -> reqwest::blocking::Client {
    type Kept = (Result<Way, Unavailable>, reqwest::blocking::Client);
    static KEPT: [Mutex<Option<Kept>>; 2] = [const { Mutex::new(None) }; 2];
    let way = way();
    let mut kept = KEPT[redirects as usize].lock().unwrap();
    if let Some((w, client)) = &*kept
        && *w == way
        && crate::bench::shared_client()
    {
        return client.clone();
    }
    let client = build(crate::api::oak_client(redirects), &way);
    *kept = Some((way, client.clone()));
    client
}

fn build(b: reqwest::blocking::ClientBuilder, way: &Result<Way, Unavailable>) -> reqwest::blocking::Client {
    let b = match way {
        Ok(Way::Default) => b,
        // (Not through a proxy from the environment, which may be in the VPN.)
        #[cfg(target_os = "linux")]
        Ok(Way::Interface(name)) => b.no_proxy().interface(name),
        #[cfg(target_os = "linux")]
        Ok(Way::Relay { port, token }) => b.proxy(reqwest::Proxy::all(format!("socks5h://oak:{token}@127.0.0.1:{port}")).unwrap()),
        // Every request asks for the address of a proxy, and is told why
        // it can't go: nothing is ever sent.
        Err(why) => b.proxy(reqwest::Proxy::all("socks5h://unavailable.invalid:1").unwrap()).dns_resolver(std::sync::Arc::new(Refuse(why.clone()))),
    };
    b.build().unwrap()
}

/// A resolver that only says why nothing can be sent.
struct Refuse(Unavailable);

impl reqwest::dns::Resolve for Refuse {
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let why = self.0.clone();
        Box::pin(async move { Err(why.into()) })
    }
}

thread_local! {
    static SERVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs a plugin's model provider: requests it sends with Oak's client on
/// this thread are model requests (`serving_model`), unlike a plugin's
/// others.
pub fn as_model<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SERVING.set(self.0);
        }
    }
    let _restore = Restore(SERVING.replace(true));
    f()
}

/// Whether this thread runs a plugin's model provider.
pub fn serving_model() -> bool {
    SERVING.get()
}

/// `tcp` to `host`, encrypted.
pub fn tls(host: &str, tcp: TcpStream) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    use std::sync::{Arc, LazyLock};
    static CONFIG: LazyLock<Arc<rustls::ClientConfig>> = LazyLock::new(|| {
        // The provider reqwest's clients use too (ring).
        crate::api::tls_provider();
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth())
    });
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| format!("the host name is unusual: {host}"))?;
    let conn = rustls::ClientConnection::new(CONFIG.clone(), name).map_err(|e| e.to_string())?;
    Ok(rustls::StreamOwned::new(conn, tcp))
}

/// A connection to `host` the way model requests go, for what speaks its
/// own protocol (Quick's socket, `dictation::claude`).
pub fn connect(host: &str, port: u16) -> Result<TcpStream, String> {
    match way().map_err(|e| e.to_string())? {
        Way::Default => TcpStream::connect((host, port)).map_err(|e| e.to_string()),
        #[cfg(target_os = "linux")]
        Way::Interface(name) => dial(host, port, Some(&name)).map_err(|e| e.to_string()),
        #[cfg(target_os = "linux")]
        Way::Relay { port: relay, token } => socks_connect(relay, &token, host, port).map_err(|e| e.to_string()),
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{CHOICE, INTERFACE, MULLVAD, Unavailable, Way};
    use serde::{Deserialize, Serialize};
    use std::io::{self, Read, Write};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// The command-line mode the relay runs in.
    pub const FLAG: &str = "--model-relay";
    /// The relay's name in Mullvad's list of applications.
    pub const RELAY_NAME: &str = "Oak model relay";
    /// The cgroup (net_cls) Mullvad keeps split tunneling processes in.
    const EXCLUDED_GROUP: &str = "mullvad-exclusions";

    pub(super) fn way() -> Result<Way, Unavailable> {
        let choice = CHOICE.lock().unwrap().clone();
        if let Some(name) = choice.strip_prefix(INTERFACE) {
            return if net_dir(name).exists() {
                Ok(Way::Interface(name.to_string()))
            } else {
                Err(Unavailable(format!("Settings sends model requests through {name}, and there is no such network interface now.")))
            };
        }
        if choice != MULLVAD {
            return Ok(Way::Default);
        }
        match relay() {
            Some(r) => Ok(Way::Relay { port: r.port, token: r.token }),
            None if !tunnelled() => Ok(Way::Default),
            None => Err(Unavailable(format!(
                "Settings sends model requests outside Mullvad, and {RELAY_NAME} isn't running. Start it from Split tunneling in the Mullvad app."
            ))),
        }
    }

    fn net_dir(interface: &str) -> PathBuf {
        Path::new("/sys/class/net").join(interface)
    }

    /// WireGuard and tun interfaces have no link layer (ARPHRD_NONE).
    fn is_tunnel(interface: &str) -> bool {
        std::fs::read_to_string(net_dir(interface).join("type")).is_ok_and(|t| t.trim() == "65534")
    }

    /// Whether the system's default route goes into a tunnel: the interface
    /// that has the address it would send from. (Connecting a UDP socket
    /// only looks the route up.)
    pub fn tunnelled() -> bool {
        let from = |bind: IpAddr, to: IpAddr| -> io::Result<IpAddr> {
            let s = UdpSocket::bind((bind, 0))?;
            s.connect((to, 443))?;
            Ok(s.local_addr()?.ip())
        };
        let v4 = from(Ipv4Addr::UNSPECIFIED.into(), Ipv4Addr::new(1, 1, 1, 1).into());
        let v6 = from(Ipv6Addr::UNSPECIFIED.into(), Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111).into());
        let ours: Vec<IpAddr> = [v4, v6].into_iter().flatten().collect();
        addresses().iter().any(|(name, ip)| ours.contains(ip) && is_tunnel(name))
    }

    /// Every interface's addresses.
    fn addresses() -> Vec<(String, IpAddr)> {
        let mut out = vec![];
        let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
        // SAFETY: getifaddrs fills a list that stays valid until
        // freeifaddrs; each address is read as what its family says it is.
        unsafe {
            if libc::getifaddrs(&mut first) != 0 {
                return out;
            }
            let mut at = first;
            while let Some(a) = at.as_ref() {
                at = a.ifa_next;
                let Some(addr) = a.ifa_addr.as_ref() else { continue };
                let ip = match addr.sa_family as i32 {
                    libc::AF_INET => IpAddr::V4(u32::from_be((*a.ifa_addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr).into()),
                    libc::AF_INET6 => IpAddr::V6((*a.ifa_addr.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr.into()),
                    _ => continue,
                };
                out.push((std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned(), ip));
            }
            libc::freeifaddrs(first);
        }
        out
    }

    /// The interfaces to choose from: the machine's network cards, and
    /// tunnels. (Not the bridges and virtual pairs of containers.)
    pub fn interfaces() -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| net_dir(n).join("device").exists() || is_tunnel(n))
            .collect();
        names.sort();
        names
    }

    /// Whether Mullvad is installed.
    pub fn has_mullvad() -> bool {
        ["/usr/bin/mullvad-exclude", "/usr/local/bin/mullvad-exclude", "/run/wrappers/bin/mullvad-exclude"].iter().any(|p| Path::new(p).exists())
    }

    // --------------------------------------------------------- the relay

    /// A running relay, as it writes itself down for Oak.
    #[derive(Serialize, Deserialize, Clone)]
    pub struct Relay {
        pid: u32,
        port: u16,
        token: String,
    }

    fn relay_file() -> PathBuf {
        crate::store::dir().join("model-relay.json")
    }

    /// The relay, while it runs and Mullvad excludes it. (The file outlives
    /// it at a logout, and its process id may be another's by then.)
    pub fn relay() -> Option<Relay> {
        let r: Relay = crate::store::read_json(&relay_file())?;
        (is_relay(r.pid) && excluded(&r.pid.to_string())).then_some(r)
    }

    fn is_relay(pid: u32) -> bool {
        std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.split(|b| *b == 0).nth(1) == Some(FLAG.as_bytes()))
    }

    /// Whether Mullvad keeps the process (an id, or "self") out of its tunnel.
    fn excluded(pid: &str) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
            .is_ok_and(|g| g.lines().any(|l| l.rsplit('/').next() == Some(EXCLUDED_GROUP)))
    }

    /// Stops the relay, once the setting no longer wants it.
    fn stop_relay() {
        if let Some(r) = crate::store::read_json::<Relay>(&relay_file())
            && is_relay(r.pid)
        {
            // SAFETY: a signal to a process just seen to be the relay.
            unsafe { libc::kill(r.pid as i32, libc::SIGTERM) };
        }
        let _ = std::fs::remove_file(relay_file());
    }

    /// Where Mullvad looks for the user's applications (it doesn't read
    /// XDG_DATA_HOME).
    fn entry_file() -> Option<PathBuf> {
        Some(dirs::home_dir()?.join(".local/share/applications/oak-model-relay.desktop"))
    }

    /// The setting was changed from `before` to `now`: the relay is offered
    /// to Mullvad, or taken away with its entry.
    pub fn changed(before: &str, now: &str) -> io::Result<()> {
        if now == MULLVAD {
            return offer();
        }
        if before == MULLVAD {
            stop_relay();
            if let Some(f) = entry_file() {
                let _ = std::fs::remove_file(f);
            }
        }
        Ok(())
    }

    /// Adds the relay to the applications Mullvad lists.
    fn offer() -> io::Result<()> {
        let file = entry_file().ok_or_else(|| io::Error::other("there is no home folder"))?;
        let exe = std::env::current_exe()?;
        // The data folder it is for: the relay is started without Oak's
        // environment.
        let dir = std::path::absolute(crate::store::dir())?;
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(
            file,
            format!(
                "[Desktop Entry]\nType=Application\nName={RELAY_NAME}\nComment=Sends Oak's model requests outside the VPN. Start it from Split tunneling in the Mullvad app.\n\
                 Exec=\"{}\" {FLAG} \"{}\"\nIcon=oak\nTerminal=false\nCategories=Network;\n",
                exe.display(),
                dir.display()
            ),
        )
    }

    /// `oak --model-relay <data folder>`: relays until it is stopped. Only
    /// when Mullvad excludes it: otherwise it would send model requests
    /// into the tunnel while Settings says it doesn't.
    pub fn main(args: &[String]) -> i32 {
        if let Some(dir) = args.first() {
            // SAFETY: no other thread has started.
            unsafe { std::env::set_var("OAK_DIR", dir) };
        }
        if !excluded("self") {
            let _ = writeln!(io::stderr(), "{RELAY_NAME}: Mullvad doesn't exclude this process. Start it from Split tunneling in the Mullvad app.");
            return 1;
        }
        if relay().is_some() {
            return 0;
        }
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
            Ok(l) => l,
            Err(e) => {
                let _ = writeln!(io::stderr(), "{RELAY_NAME}: couldn't listen: {e}");
                return 1;
            }
        };
        let token = crate::api::hex(&rand::random::<[u8; 24]>());
        let port = listener.local_addr().map_or(0, |a| a.port());
        let me = Relay { pid: std::process::id(), port, token: token.clone() };
        if let Err(e) = crate::store::write_private_json(&relay_file(), &me) {
            let _ = writeln!(io::stderr(), "{RELAY_NAME}: couldn't write {}: {e}", relay_file().display());
            return 1;
        }
        serve(&listener, &token);
        0
    }

    fn serve(listener: &TcpListener, token: &str) {
        for conn in listener.incoming() {
            let Ok(conn) = conn else {
                // (Out of file descriptors, say.)
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let token = token.to_string();
            let _ = std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
                let _ = relay_one(conn, &token);
            });
        }
    }

    const HANDSHAKE: Duration = Duration::from_secs(10);

    /// One connection: SOCKS5 with a user name and password (RFC 1928 and
    /// 1929), CONNECT only, then bytes both ways until both ends are done.
    fn relay_one(mut near: TcpStream, token: &str) -> io::Result<()> {
        let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
        near.set_nodelay(true)?;
        near.set_read_timeout(Some(HANDSHAKE))?;
        let [version, methods] = take(&mut near)?;
        let mut offered = vec![0; methods as usize];
        near.read_exact(&mut offered)?;
        if version != 5 || !offered.contains(&2) {
            near.write_all(&[5, 0xff])?;
            return Err(bad("no password offered"));
        }
        near.write_all(&[5, 2])?;
        let [_, n] = take(&mut near)?;
        near.read_exact(&mut vec![0; n as usize])?;
        let [n] = take(&mut near)?;
        let mut password = vec![0; n as usize];
        near.read_exact(&mut password)?;
        if password != token.as_bytes() {
            near.write_all(&[1, 1])?;
            return Err(bad("wrong token"));
        }
        near.write_all(&[1, 0])?;
        let [_, command, _, kind] = take(&mut near)?;
        let host = match kind {
            1 => Ipv4Addr::from(take::<4>(&mut near)?).to_string(),
            4 => Ipv6Addr::from(take::<16>(&mut near)?).to_string(),
            3 => {
                let [n] = take(&mut near)?;
                let mut name = vec![0; n as usize];
                near.read_exact(&mut name)?;
                String::from_utf8(name).map_err(|_| bad("host"))?
            }
            _ => return Err(bad("address type")),
        };
        let port = u16::from_be_bytes(take(&mut near)?);
        let answer = |code: u8| [5, code, 0, 1, 0, 0, 0, 0, 0, 0];
        if command != 1 {
            near.write_all(&answer(7))?;
            return Err(bad("command"));
        }
        let far = match dial(&host, port, None) {
            Ok(s) => s,
            Err(e) => {
                near.write_all(&answer(match e.kind() {
                    io::ErrorKind::ConnectionRefused => 5,
                    io::ErrorKind::NetworkUnreachable => 3,
                    _ => 4,
                }))?;
                return Err(e);
            }
        };
        near.write_all(&answer(0))?;
        near.set_read_timeout(None)?;
        let (near_in, far_out) = (near.try_clone()?, far.try_clone()?);
        let up = std::thread::Builder::new().stack_size(256 << 10).spawn(move || pump(near_in, far_out))?;
        pump(far, near);
        let _ = up.join();
        Ok(())
    }

    fn take<const N: usize>(s: &mut TcpStream) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        s.read_exact(&mut b)?;
        Ok(b)
    }

    /// Copies until `from` ends, then ends `to`; when either breaks, both
    /// are closed so the other direction stops too.
    fn pump(mut from: TcpStream, mut to: TcpStream) {
        if io::copy(&mut from, &mut to).is_ok() {
            let _ = to.shutdown(Shutdown::Write);
        } else {
            let _ = from.shutdown(Shutdown::Both);
            let _ = to.shutdown(Shutdown::Both);
        }
    }

    /// Connects to `host`, trying each of its addresses, through
    /// `interface` when one is given.
    pub(super) fn dial(host: &str, port: u16, interface: Option<&str>) -> io::Result<TcpStream> {
        use socket2::{Domain, Protocol, Socket, TcpKeepalive, Type};
        let one = |a: SocketAddr| -> io::Result<TcpStream> {
            let s = Socket::new(Domain::for_address(a), Type::STREAM, Some(Protocol::TCP))?;
            if let Some(name) = interface {
                s.bind_device(Some(name.as_bytes()))?;
            }
            s.connect_timeout(&a.into(), Duration::from_secs(15))?;
            s.set_tcp_nodelay(true)?;
            s.set_tcp_keepalive(&TcpKeepalive::new().with_time(Duration::from_secs(30)).with_interval(Duration::from_secs(15)))?;
            Ok(s.into())
        };
        let mut last = io::Error::new(io::ErrorKind::NotFound, format!("{host} has no address"));
        for a in (host, port).to_socket_addrs()? {
            match one(a) {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// A connection to `host` through the relay on `relay`.
    pub(super) fn socks_connect(relay: u16, token: &str, host: &str, port: u16) -> io::Result<TcpStream> {
        let refused = |what: String| io::Error::other(format!("{RELAY_NAME}: {what}"));
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, relay))?;
        // (The relay may try several addresses.)
        s.set_read_timeout(Some(Duration::from_secs(60)))?;
        let mut hello = vec![5, 1, 2, 1, 3];
        hello.extend(b"oak");
        hello.push(token.len() as u8);
        hello.extend(token.as_bytes());
        s.write_all(&hello)?;
        if take::<4>(&mut s)? != [5, 2, 1, 0] {
            return Err(refused("it didn't accept Oak's token".into()));
        }
        let mut ask = vec![5, 1, 0, 3, u8::try_from(host.len()).map_err(|_| refused("the host name is too long".into()))?];
        ask.extend(host.as_bytes());
        ask.extend(port.to_be_bytes());
        s.write_all(&ask)?;
        match take::<10>(&mut s)?[1] {
            0 => {}
            3 => return Err(refused("network unreachable".into())),
            5 => return Err(refused("connection refused".into())),
            _ => return Err(refused(format!("couldn't reach {host}"))),
        }
        s.set_read_timeout(None)?;
        Ok(s)
    }

    #[cfg(test)]
    mod tests {
        use super::super::{Refuse, build};
        use super::*;

        fn base() -> reqwest::blocking::ClientBuilder {
            crate::api::client_builder().timeout(Duration::from_secs(5))
        }

        /// A server that answers each connection's request with its peer's
        /// bytes' first line.
        fn echo_http() -> u16 {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for mut c in l.incoming().flatten() {
                    let mut b = [0; 2048];
                    let n = c.read(&mut b).unwrap_or(0);
                    let line = String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("").to_string();
                    let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{line}", line.len());
                }
            });
            port
        }

        /// Requests cross the relay with the token, as does a plain
        /// connection, and nothing does without it.
        #[test]
        fn the_relay_takes_only_its_token() {
            let web = echo_http();
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || serve(&l, "secret"));
            let url = format!("http://localhost:{web}/through");
            let get = |token: &str| build(base(), &Ok(Way::Relay { port, token: token.into() })).get(&url).send();
            assert_eq!(get("secret").unwrap().text().unwrap(), "GET /through HTTP/1.1");
            assert!(get("wrong").is_err());

            let mut s = socks_connect(port, "secret", "127.0.0.1", web).unwrap();
            s.write_all(b"GET /raw HTTP/1.1\r\n\r\n").unwrap();
            let mut all = String::new();
            s.read_to_string(&mut all).unwrap();
            assert!(all.ends_with("GET /raw HTTP/1.1"), "{all}");
            assert!(socks_connect(port, "wrong", "127.0.0.1", web).is_err());
        }

        /// A way that isn't there sends nothing, by name or by address, and
        /// the error is the reason alone.
        #[test]
        fn an_unavailable_way_fails_with_its_reason() {
            let web = echo_http();
            let why = Unavailable("No relay.".into());
            let client = build(base(), &Err(why.clone()));
            for host in ["localhost", "127.0.0.1"] {
                let e = client.get(format!("http://{host}:{web}/")).send().unwrap_err();
                assert_eq!(crate::api::error_chain(&e), "No relay.");
            }
            let _ = Refuse(why);
        }

        /// A socket bound to the loopback interface reaches it and nothing
        /// else.
        #[test]
        fn an_interface_is_the_only_way_out() {
            let web = echo_http();
            assert!(dial("127.0.0.1", web, Some("lo")).is_ok());
            assert!(dial("127.0.0.1", web, Some("no-such-if")).is_err());
            let client = build(base(), &Ok(Way::Interface("lo".into())));
            assert!(client.get(format!("http://127.0.0.1:{web}/")).send().is_ok());
            assert!(client.get("http://192.0.2.1/").send().is_err());
        }
    }
}
