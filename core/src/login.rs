//! Renewing an OAuth login: what each service's login server is asked, and
//! what its answer says.

use serde_json::{Value, json};

use crate::{claude, codex, net::form};

/// What a login server is sent: a POST of `body`, JSON or a form.
pub struct Ask {
    pub url: String,
    pub json: bool,
    pub body: String,
}

impl Ask {
    fn form(url: impl Into<String>, pairs: &[(&str, &str)]) -> Self {
        Ask { url: url.into(), json: false, body: form(pairs) }
    }

    pub fn content_type(&self) -> &'static str {
        if self.json { "application/json" } else { "application/x-www-form-urlencoded" }
    }
}

pub const CLAUDE_URL: &str = "https://platform.claude.com/v1/oauth/token";
pub const CODEX_URL: &str = "https://auth.openai.com/oauth/token";
pub const ANTIGRAVITY_URL: &str = "https://oauth2.googleapis.com/token";

/// Antigravity's OAuth client and its secret: Google's public desktop client
/// (not a private server secret), unless the environment names another.
pub fn antigravity_client() -> (String, String) {
    let or = |name: &str, default: &str| {
        let set = |of: &str| std::env::var(format!("{of}_{name}")).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        set("ANTIGRAVITY").or_else(|| set("NOAGY")).unwrap_or_else(|| {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD.decode(default).unwrap_or_default();
            String::from_utf8(bytes).unwrap_or_default()
        })
    };
    (
        or("CLIENT_ID", "MTA3MTAwNjA2MDU5MS10bWhzc2luMmgyMWxjcmUyMzV2dG9sb2poNGc0MDNlcC5hcHBzLmdvb2dsZXVzZXJjb250ZW50LmNvbQ=="),
        or("CLIENT_SECRET", "R09DU1BYLUs1OEZXUjQ4NkxkTEoxbUxCOHNYQzR6NnFEQWY="),
    )
}

/// Quick's login server in an AWS region (none: us-east-1); `path` is
/// "token" for a renewal.
pub fn quick_url(region: &str, path: &str) -> String {
    let region = if region.trim().is_empty() { "us-east-1" } else { region.trim() };
    format!("https://oidc.{region}.amazonaws.com/{path}")
}

/// Quick's: `endpoint` for a login signed in through one, else the region's.
pub struct Quick<'a> {
    pub client_id: &'a str,
    pub client_secret: &'a str,
    pub region: &'a str,
    pub endpoint: &'a str,
    pub resource: &'a str,
}

/// Whose login, for `ask`.
pub enum Service<'a> {
    Claude,
    Codex,
    Antigravity,
    Quick(Quick<'a>),
}

/// The request that trades `refresh` for new tokens.
pub fn ask(service: &Service, refresh: &str) -> Ask {
    const GRANT: (&str, &str) = ("grant_type", "refresh_token");
    match service {
        Service::Claude => Ask { url: CLAUDE_URL.into(), json: true, body: claude::renewal(refresh).to_string() },
        Service::Codex => Ask { url: CODEX_URL.into(), json: false, body: codex::renewal(refresh) },
        Service::Antigravity => {
            let (id, secret) = antigravity_client();
            Ask::form(ANTIGRAVITY_URL, &[GRANT, ("refresh_token", refresh), ("client_id", &id), ("client_secret", &secret)])
        }
        Service::Quick(q) if !q.endpoint.is_empty() => {
            Ask::form(q.endpoint, &[GRANT, ("client_id", q.client_id), ("refresh_token", refresh), ("resource", q.resource)])
        }
        Service::Quick(q) => {
            let body = json!({"clientId": q.client_id, "clientSecret": q.client_secret, "grantType": "refresh_token", "refreshToken": refresh});
            Ask { url: quick_url(q.region, "token"), json: true, body: body.to_string() }
        }
    }
}

/// A login server's answer, empty where it doesn't say: no `refresh` means
/// the old one goes on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub id_token: String,
    /// Seconds from now, when it says.
    pub expires_in: Option<f64>,
}

/// Reads one, in either spelling ("accessToken", as Quick's says, or
/// "access_token").
pub fn tokens(v: &Value) -> Tokens {
    let text = |a: &str, b: &str| [a, b].iter().find_map(|k| v[*k].as_str().map(str::trim).filter(|s| !s.is_empty())).unwrap_or("").to_string();
    Tokens {
        access: text("accessToken", "access_token"),
        refresh: text("refreshToken", "refresh_token"),
        id_token: text("idToken", "id_token"),
        expires_in: ["expiresIn", "expires_in"].iter().find_map(|k| v[*k].as_f64().filter(|s| *s > 0.0)),
    }
}

impl Tokens {
    /// When the access token expires, in ms since 1970: when the answer
    /// says, else when the token itself does, else an hour from `now_ms`.
    pub fn expires_at(&self, now_ms: i64) -> i64 {
        match self.expires_in {
            Some(s) => now_ms + (s * 1000.0) as i64,
            None => codex::expiry(&self.access).map_or(now_ms + 3_600_000, |s| s * 1000),
        }
    }
}

/// How an account without a name is kept: by its login.
pub fn antigravity_id(email: &str, refresh: &str) -> String {
    let email = email.trim().to_lowercase();
    if email.is_empty() { format!("account-{}", &crate::id::sha256_hex(refresh.as_bytes())[..16]) } else { email }
}

/// Why a login has no new tokens.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The login server turned it down for good.
    Rejected,
    Other(String),
}

/// Renews a login: sends `ask` and reads the answer, within 30 seconds.
pub fn renew(ask: &Ask) -> Result<Tokens, Failure> {
    use std::io::Read;
    let unreadable = || Failure::Other("the login server sent something unreadable".into());
    let headers = format!("Accept: application/json\nContent-Type: {}", ask.content_type());
    let resp = crate::net::fetch("POST", &ask.url, &headers, ask.body.as_bytes(), std::time::Duration::from_secs(30))
        .map_err(|e| Failure::Other(format!("couldn't reach the login server: {e}")))?;
    match resp.status().as_u16() {
        200 => {}
        400 | 401 | 403 => return Err(Failure::Rejected),
        s => return Err(Failure::Other(format!("the login server answered HTTP {s}"))),
    }
    let mut data = vec![];
    let _ = resp.take(1 << 20).read_to_end(&mut data);
    let t = tokens(&serde_json::from_slice(&data).map_err(|_| unreadable())?);
    if crate::text::credential(&t.access) { Ok(t) } else { Err(unreadable()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks() {
        let a = ask(&Service::Claude, "r");
        assert_eq!((a.url.as_str(), a.json), (CLAUDE_URL, true));
        assert_eq!(ask(&Service::Codex, "r t").body, format!("grant_type=refresh_token&refresh_token=r+t&client_id={}", codex::CLIENT_ID));
        let mut q = Quick { client_id: "c", client_secret: "s", region: "", endpoint: "", resource: "https://r" };
        let a = ask(&Service::Quick(q), "r");
        assert_eq!(a.url, "https://oidc.us-east-1.amazonaws.com/token");
        assert_eq!(serde_json::from_str::<Value>(&a.body).unwrap()["clientSecret"], "s");
        q = Quick { client_id: "c", client_secret: "s", region: "eu-west-1", endpoint: "https://x/t", resource: "https://r" };
        let a = ask(&Service::Quick(q), "r");
        assert_eq!((a.url.as_str(), a.body.as_str(), a.content_type()), ("https://x/t", "grant_type=refresh_token&client_id=c&refresh_token=r&resource=https%3A%2F%2Fr", "application/x-www-form-urlencoded"));
        assert!(antigravity_client().0.ends_with(".apps.googleusercontent.com"));
    }

    #[test]
    fn answers() {
        let t = tokens(&json!({"accessToken": "a", "refreshToken": "r", "expiresIn": 60}));
        assert_eq!((t.access.as_str(), t.refresh.as_str(), t.expires_at(1000)), ("a", "r", 61_000));
        let t = tokens(&json!({"access_token": "a", "refresh_token": "", "expires_in": 0}));
        assert_eq!((t.refresh.as_str(), t.expires_in, t.expires_at(0)), ("", None, 3_600_000));
        assert_eq!(antigravity_id(" A@b.c ", "r"), "a@b.c");
        assert_eq!(antigravity_id("", "abc"), "account-ba7816bf8f01cfea");
    }
}
