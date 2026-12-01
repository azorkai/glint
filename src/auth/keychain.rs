//! Where the session lives between runs: the OS credential store, never `config.json`.
//!
//! Windows Credential Manager, macOS Keychain, Linux Secret Service (via the `keyring` crate).
//! One entry holds a small JSON blob with both tokens plus the login and user id.

use std::sync::Mutex;

use anyhow::{Context as _, Result, anyhow};

use super::StoredSession;

pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<StoredSession>>;
    fn save(&self, session: &StoredSession) -> Result<()>;
    fn clear(&self) -> Result<()>;
}

/// The OS keychain. Service `glint`, account `twitch-session`.
pub struct KeyringStore {
    service: String,
    user: String,
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self {
            service: "glint".into(),
            user: "twitch-session".into(),
        }
    }
}

impl KeyringStore {
    fn entry(&self) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, &self.user)
            .map_err(|e| anyhow!("OS keychain unavailable: {e}"))
    }
}

impl TokenStore for KeyringStore {
    fn load(&self) -> Result<Option<StoredSession>> {
        match self.entry()?.get_password() {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(s) => Ok(Some(s)),
                Err(_) => {
                    // Unreadable leftovers are useless; drop them instead of failing forever.
                    log::warn!("keychain entry is not a glint session; removing it");
                    self.clear().ok();
                    Ok(None)
                }
            },
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow!("read OS keychain: {e}")),
        }
    }

    fn save(&self, session: &StoredSession) -> Result<()> {
        let text = serde_json::to_string(session).context("encode session")?;
        self.entry()?
            .set_password(&text)
            .map_err(|e| anyhow!("write OS keychain: {e}"))
    }

    fn clear(&self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(anyhow!("delete from OS keychain: {e}")),
        }
    }
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryStore(pub Mutex<Option<StoredSession>>);

impl MemoryStore {
    pub fn with(session: StoredSession) -> Self {
        Self(Mutex::new(Some(session)))
    }

    pub fn get(&self) -> Option<StoredSession> {
        self.0.lock().ok()?.clone()
    }
}

impl TokenStore for MemoryStore {
    fn load(&self) -> Result<Option<StoredSession>> {
        Ok(self.get())
    }
    fn save(&self, session: &StoredSession) -> Result<()> {
        *self.0.lock().map_err(|_| anyhow!("poisoned"))? = Some(session.clone());
        Ok(())
    }
    fn clear(&self) -> Result<()> {
        *self.0.lock().map_err(|_| anyhow!("poisoned"))? = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes, reads and deletes a dummy entry under a test service name in the real OS store.
    #[test]
    #[ignore = "touches the OS credential store"]
    fn os_keychain_roundtrip() {
        let store = KeyringStore {
            service: "glint-test".into(),
            user: "roundtrip".into(),
        };
        let s = StoredSession {
            access_token: "dummy-access".into(),
            refresh_token: "dummy-refresh".into(),
            login: "nobody".into(),
            user_id: "0".into(),
        };
        store.save(&s).unwrap();
        assert_eq!(store.load().unwrap(), Some(s));
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
        store.clear().unwrap();
    }
}
