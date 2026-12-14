//! Oak's background Chromium session for a Home plugin's own form.
//! Observing and sending input use Chromium's DevTools protocol, not scripts.

use crate::host::checked;
use crate::rt::{api, s};
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct Browser(String);

/// Opens a private background Chromium session at an HTTPS URL that the
/// plugin owns (interface 16): from any thread, and it keeps running
/// whatever Oak shows, until `Browser::close` or Oak exits. Close what
/// you open, including on plugin exit. Draw one with `App::background_browser_view`.
pub fn open(url: &str) -> Result<Browser, String> {
    checked(|out, user| unsafe { (api().background_browser_open)(s(url), out, user) }).map(Browser)
}

/// Like [`open`], routing Chromium through `proxy` (interface 19:
/// `http://host:port`, `https://host:port` or `socks5://host:port`).
/// Passing `None` or an empty string connects directly via [`open`].
/// Loopback addresses bypass the proxy so local OAuth callbacks still land.
pub fn open_with_proxy(url: &str, proxy: Option<&str>) -> Result<Browser, String> {
    let proxy = proxy.map(str::trim).filter(|p| !p.is_empty());
    let Some(proxy) = proxy else {
        return open(url);
    };
    if api().api < 19 {
        return Err("This Oak doesn't support opening a background browser through a proxy.".into());
    }
    checked(|out, user| unsafe { (api().background_browser_open_with_proxy)(s(url), s(proxy), out, user) }).map(Browser)
}

impl Browser {
    pub(crate) fn new(handle: String) -> Self {
        Self(handle)
    }

    pub(crate) fn handle(&self) -> &str {
        &self.0
    }

    pub fn same_session(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    fn command(&self, command: Command) -> Result<String, String> {
        let request = serde_json::to_string(&command).map_err(|_| "Invalid browser command.")?;
        checked(|out, user| unsafe {
            (api().background_browser_command)(s(&self.0), s(&request), out, user)
        })
    }

    /// Visible accessibility labels and controls; never returns field values.
    pub fn observe(&self) -> Result<Screen, String> {
        serde_json::from_str(&self.command(Command::Observe)?)
            .map_err(|_| "Invalid browser response.".into())
    }

    /// Focuses the field, replaces its text, and sends native input events.
    /// A changed document or a missing target fails without sending text.
    pub fn fill(&self, screen: &Screen, node: u64, text: &str) -> Result<(), String> {
        self.command(Command::Fill {
            screen: screen.address.clone(),
            node,
            text: text.to_owned(),
        })
        .map(|_| ())
    }

    /// Sends one native click to a button from this screen.
    pub fn click(&self, screen: &Screen, node: u64) -> Result<(), String> {
        self.command(Command::Click {
            screen: screen.address.clone(),
            node,
        })
        .map(|_| ())
    }

    /// Loads an HTTPS URL (without credentials) in this session, keeping its
    /// cookies: a flow can carry on from where an earlier one left it signed
    /// in. Returns once the navigation has started; observe to see it land.
    /// An Oak without it answers "Invalid browser command.".
    pub fn navigate(&self, url: &str) -> Result<(), String> {
        self.command(Command::Navigate { url: url.to_owned() }).map(|_| ())
    }

    /// Closes the browser and discards its private profile.
    pub fn close(&self) {
        let _ = self.command(Command::Close);
    }
}

#[doc(hidden)]
#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    Observe,
    Fill {
        screen: Address,
        node: u64,
        text: String,
    },
    Click {
        screen: Address,
        node: u64,
    },
    Navigate {
        url: String,
    },
    Close,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Address {
    pub origin: String,
    pub path: String,
    #[doc(hidden)]
    pub document: String,
}

#[derive(Deserialize, Serialize)]
pub struct Screen {
    pub address: Address,
    pub nodes: Vec<Node>,
}

#[derive(Deserialize, Serialize)]
pub struct Node {
    pub id: u64,
    pub role: String,
    pub label: String,
    pub disabled: bool,
    pub invalid: bool,
    pub busy: bool,
    /// Metadata from the element, excluding its text and value attributes.
    pub input_type: Option<String>,
    pub autocomplete: Option<String>,
    pub test_id: Option<String>,
}
