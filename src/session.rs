//! Persistent state: session cookie, user ids and credentials.

use std::{fs, path::PathBuf};

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

const KEYRING_SERVICE: &str = "fitnessfirst-cli";
pub const ENV_USER: &str = "FITNESSFIRST_USER";
pub const ENV_PASSWORD: &str = "FITNESSFIRST_PASSWORD";
/// Overrides the Netpulse backend, e.g. for other EGYM/Netpulse-branded apps.
pub const ENV_BASE_URL: &str = "FITNESSFIRST_BASE_URL";
/// Club uuid used when `--club` is not given (before falling back to the home club).
pub const ENV_CLUB: &str = "FITNESSFIRST_CLUB";

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Session {
    /// Login e-mail.
    pub username: Option<String>,
    /// `JSESSIONID=...` cookie value.
    pub cookie: Option<String>,
    /// Exerciser uuid of the logged-in user.
    pub uuid: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub chain_uuid: Option<String>,
    /// Backend the session belongs to; a session is discarded when the base URL changes.
    pub base_url: Option<String>,
    /// Stable pseudo device id sent in `X-NP-User-Agent`.
    pub device_uid: Option<String>,
}

impl Session {
    pub fn path() -> Result<PathBuf> {
        let dir = dirs::config_dir()
            .ok_or_else(|| anyhow!("no config directory found"))?
            .join("fitnessfirst");
        Ok(dir.join("session.json"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(serde_json::from_str(&raw).unwrap_or_default())
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&path, serde_json::to_string_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    pub fn device_uid(&mut self) -> String {
        self.device_uid
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone()
    }

    pub fn require_uuid(&self) -> Result<&str> {
        self.uuid
            .as_deref()
            .ok_or_else(|| anyhow!("not logged in – run `fitnessfirst login`"))
    }
}

/// Login credentials. Resolution order: environment (`.env` included) → OS keychain.
#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl Credentials {
    pub fn resolve(session: &Session) -> Option<Self> {
        let env_user = std::env::var(ENV_USER).ok().filter(|s| !s.is_empty());
        let env_pass = std::env::var(ENV_PASSWORD).ok().filter(|s| !s.is_empty());
        if let (Some(username), Some(password)) = (env_user.clone(), env_pass) {
            return Some(Self { username, password });
        }
        let username = env_user.or_else(|| session.username.clone())?;
        let password = keyring_entry(&username).ok()?.get_password().ok()?;
        Some(Self { username, password })
    }

    pub fn store_in_keychain(&self) -> Result<()> {
        keyring_entry(&self.username)?
            .set_password(&self.password)
            .context("storing password in keychain")
    }

    pub fn delete_from_keychain(username: &str) {
        if let Ok(entry) = keyring_entry(username) {
            let _ = entry.delete_credential();
        }
    }
}

fn keyring_entry(username: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, username).context("opening keychain entry")
}

#[cfg(test)]
mod tests {
    /// Touches the real OS keychain with a dummy entry; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn keychain_roundtrip() {
        let entry = keyring::Entry::new("fitnessfirst-cli-test", "dummy").unwrap();
        entry.set_password("secret").unwrap();
        assert_eq!(entry.get_password().unwrap(), "secret");
        entry.delete_credential().unwrap();
    }
}
