//! The gateway's configuration.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub(super) struct Config {
    #[serde(default)]
    pub(super) port: u16,
    #[serde(default)]
    pub(super) token: String,
    #[serde(default)]
    pub(super) in_app: bool,
}
