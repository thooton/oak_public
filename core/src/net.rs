//! The HTTP client Oak's requests go out with.

use std::sync::OnceLock;
use std::time::Duration;

/// Installs rustls' ring provider as the process's, once. reqwest is built
/// without a provider of its own (`rustls-no-provider` in Cargo.toml: its
/// default, aws-lc, is a second large C library to build), so this comes
/// before any client is made (`client_builder`).
pub fn tls_provider() {
    static RING: std::sync::Once = std::sync::Once::new();
    RING.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// `reqwest::blocking::Client::builder()`, with the TLS provider installed
/// first; every client is made with it (clippy.toml disallows the plain one).
#[allow(clippy::disallowed_methods)]
pub fn client_builder() -> reqwest::blocking::ClientBuilder {
    tls_provider();
    let b = reqwest::blocking::Client::builder();
    // reqwest asks the system which certificates to trust, which on Android
    // takes Java classes the app would have to carry: Mozilla's there.
    #[cfg(target_os = "android")]
    let b = {
        static ROOTS: OnceLock<Vec<reqwest::Certificate>> = OnceLock::new();
        let roots = ROOTS.get_or_init(|| webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().filter_map(|c| reqwest::Certificate::from_der(c).ok()).collect());
        b.tls_certs_only(roots.iter().cloned())
    };
    b
}

/// A builder with the options of Oak's clients; `redirects` false answers a
/// redirect instead of following it.
pub fn oak_client(redirects: bool) -> reqwest::blocking::ClientBuilder {
    let b = client_builder()
        .timeout(None)
        .connect_timeout(Duration::from_secs(30))
        // Idle connections are dropped before the server or a NAT is likely
        // to close them; keepalive probes notice a dead one sooner.
        .pool_idle_timeout(Duration::from_secs(60))
        .tcp_keepalive(Duration::from_secs(30));
    if redirects { b } else { b.redirect(reqwest::redirect::Policy::none()) }
}

/// One such client for the whole process (its clones share the connections).
pub fn shared() -> reqwest::blocking::Client {
    static SHARED: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    SHARED.get_or_init(|| oak_client(true).build().unwrap()).clone()
}

/// An error with its causes ("error sending request: …: connection
/// reset"): reqwest's own message leaves out why. A cause `alone` gives a
/// text for is that text, with nothing around it.
pub fn error_chain(e: &dyn std::error::Error, alone: impl Fn(&(dyn std::error::Error + 'static)) -> Option<String>) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        if let Some(why) = alone(c) {
            return why;
        }
        let text = c.to_string();
        if !out.contains(&text) {
            out += &format!(": {text}");
        }
        cur = c.source();
    }
    out
}

/// `pairs` form-encoded (for a body, or a query).
pub fn form(pairs: &[(&str, &str)]) -> String {
    reqwest::Url::parse_with_params("http://x/", pairs).map(|u| u.query().unwrap_or("").to_string()).unwrap_or_default()
}

/// Sends one request and waits for its reply's start, at most `timeout` for
/// all of it; Err says why there is none. `headers` is "Name: value" lines.
pub fn fetch(method: &str, url: &str, headers: &str, body: &[u8], timeout: Duration) -> Result<reqwest::blocking::Response, String> {
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
    let mut req = shared().request(method, url).timeout(timeout);
    for (name, value) in headers.lines().filter_map(|l| l.split_once(':')) {
        req = req.header(name.trim(), value.trim());
    }
    if !body.is_empty() {
        req = req.body(body.to_vec());
    }
    req.send().map_err(|e| error_chain(&e, |_| None))
}
