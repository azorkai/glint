//! Sign in with Twitch: OAuth 2.0 device code grant for a public client (no client secret).
//!
//! - [`oauth`]: the `id.twitch.tv` endpoints (device, token, validate, refresh, revoke).
//! - [`helix`]: the few Helix calls glint needs (profile, followed channels and streams).
//! - [`keychain`]: the OS credential store that keeps the tokens between runs.
//! - [`http`]: a small HTTP trait so all of the above is tested against scripted responses.
//!
//! [`Account`] owns a signed-in session. It is shared (`Arc`) between the UI thread, the net
//! pool, the chat thread and the hourly validator; every token refresh goes through
//! [`Account::refresh_after`], which serializes refreshes because Twitch refresh tokens of public
//! clients are single-use.

pub mod helix;
pub mod http;
pub mod keychain;
pub mod oauth;

use std::collections::HashMap;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use http::Http;
use keychain::TokenStore;
use oauth::{Clock, Outcome, RefreshError, Validation};

/// glint's public client id from the Twitch developer console (application type "Public").
/// A public client id is not a secret. `GLINT_CLIENT_ID` overrides it.
pub const CLIENT_ID: &str = "PLACEHOLDER";

/// Minimum scopes: read follows, and read + send chat over IRC.
pub const SCOPES: &[&str] = &["user:read:follows", "chat:read", "chat:edit"];

/// Where the user enters the code. Twitch's `verification_uri` points here with the code filled in.
pub const ACTIVATE_URL: &str = "https://www.twitch.tv/activate";

/// Twitch asks apps to validate tokens hourly while running.
pub const VALIDATE_EVERY: Duration = Duration::from_secs(60 * 60);
const VALIDATE_RETRY: Duration = Duration::from_secs(5 * 60);

/// The client id in effect: `GLINT_CLIENT_ID` if set, else [`CLIENT_ID`].
pub fn client_id() -> String {
    std::env::var("GLINT_CLIENT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| CLIENT_ID.to_string())
}

/// False for the placeholder: sign-in cannot work without a registered client id.
pub fn is_configured(client_id: &str) -> bool {
    !client_id.is_empty() && client_id != "PLACEHOLDER"
}

/// The URL "Open in browser" opens: Twitch's `verification_uri` when it is a twitch.tv URL,
/// otherwise the plain activation page.
pub fn activation_url(dc: &DeviceCode) -> String {
    if dc.verification_uri.starts_with("https://www.twitch.tv/") {
        dc.verification_uri.clone()
    } else {
        ACTIVATE_URL.to_string()
    }
}

/// Response of `POST /oauth2/device`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

impl std::fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceCode")
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

/// Tokens from the token endpoint (device grant or refresh).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_in: u64,
    #[serde(default)]
    pub scope: Vec<String>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires_in", &self.expires_in)
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

/// What the keychain holds.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSession {
    pub access_token: String,
    pub refresh_token: String,
    pub login: String,
    pub user_id: String,
}

impl std::fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredSession")
            .field("login", &self.login)
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum AuthError {
    /// The session is gone (refresh token rejected, or signed out): sign in again.
    SessionExpired,
    Other(anyhow::Error),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::SessionExpired => write!(f, "Twitch session expired, sign in again"),
            AuthError::Other(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for AuthError {}

impl From<anyhow::Error> for AuthError {
    fn from(e: anyhow::Error) -> Self {
        AuthError::Other(e)
    }
}

type Notify = Box<dyn Fn(String) + Send + Sync>;
type Sleep = Box<dyn Fn(Duration) + Send + Sync>;

/// A signed-in Twitch session.
pub struct Account {
    pub(crate) http: Arc<dyn Http>,
    store: Arc<dyn TokenStore>,
    pub(crate) client_id: String,
    session: Mutex<Option<StoredSession>>,
    refresh_lock: Mutex<()>,
    /// Called (from any thread) when the session ends on its own: refresh token rejected.
    on_expired: Notify,
    pub(crate) rate: Mutex<helix::RateLimit>,
    pub(crate) sleep: Sleep,
    /// Helix user id -> avatar URL, so live cards don't refetch avatars every minute.
    pub(crate) avatars: Mutex<HashMap<String, String>>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("login", &self.login())
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Account {
    pub fn new(
        http: Arc<dyn Http>,
        store: Arc<dyn TokenStore>,
        client_id: impl Into<String>,
        session: StoredSession,
        on_expired: impl Fn(String) + Send + Sync + 'static,
    ) -> Self {
        Self {
            http,
            store,
            client_id: client_id.into(),
            session: Mutex::new(Some(session)),
            refresh_lock: Mutex::new(()),
            on_expired: Box::new(on_expired),
            rate: Mutex::new(helix::RateLimit::default()),
            sleep: Box::new(std::thread::sleep),
            avatars: Mutex::new(HashMap::new()),
        }
    }

    /// Replace the sleep used for rate-limit waits (tests).
    pub fn with_sleep(mut self, f: impl Fn(Duration) + Send + Sync + 'static) -> Self {
        self.sleep = Box::new(f);
        self
    }

    /// Load the keychain session and validate it, refreshing an expired access token.
    /// `Ok(None)`: nothing stored, or the stored session is dead (then `on_expired` was called).
    /// Network trouble keeps the stored session; it is validated again later.
    pub fn restore(
        http: Arc<dyn Http>,
        store: Arc<dyn TokenStore>,
        client_id: &str,
        on_expired: impl Fn(String) + Send + Sync + 'static,
    ) -> anyhow::Result<Option<Account>> {
        let Some(session) = store.load()? else {
            return Ok(None);
        };
        let account = Account::new(http, store, client_id, session, on_expired);
        match account.validate() {
            Ok(_) => Ok(Some(account)),
            Err(AuthError::SessionExpired) => Ok(None),
            Err(AuthError::Other(e)) => {
                log::warn!("could not validate the saved Twitch session yet: {e:#}");
                Ok(Some(account))
            }
        }
    }

    pub fn is_signed_in(&self) -> bool {
        lock(&self.session).is_some()
    }

    pub fn login(&self) -> Option<String> {
        lock(&self.session).as_ref().map(|s| s.login.clone())
    }

    pub fn user_id(&self) -> Option<String> {
        lock(&self.session).as_ref().map(|s| s.user_id.clone())
    }

    pub fn access_token(&self) -> Option<String> {
        lock(&self.session).as_ref().map(|s| s.access_token.clone())
    }

    /// `GET /oauth2/validate`; on 401 refresh once and validate the new token.
    pub fn validate(&self) -> Result<Validation, AuthError> {
        let token = self.access_token().ok_or(AuthError::SessionExpired)?;
        let v = match oauth::validate(self.http.as_ref(), &token)? {
            Some(v) => v,
            None => {
                let fresh = self.refresh_after(&token)?;
                match oauth::validate(self.http.as_ref(), &fresh)? {
                    Some(v) => v,
                    None => {
                        self.expire("Twitch rejected the refreshed token");
                        return Err(AuthError::SessionExpired);
                    }
                }
            }
        };
        // A renamed account keeps its user id; keep the stored login current.
        let changed = {
            let mut s = lock(&self.session);
            match s.as_mut() {
                Some(s) if s.login != v.login || s.user_id != v.user_id => {
                    s.login = v.login.clone();
                    s.user_id = v.user_id.clone();
                    Some(s.clone())
                }
                _ => None,
            }
        };
        if let Some(s) = changed
            && let Err(e) = self.store.save(&s)
        {
            log::warn!("{e:#}");
        }
        Ok(v)
    }

    /// The access token `failed` was refused (401). Returns a usable token: the one another
    /// thread already refreshed to, or a new one from the refresh grant. A rejected refresh token
    /// ends the session ([`AuthError::SessionExpired`]).
    pub fn refresh_after(&self, failed: &str) -> Result<String, AuthError> {
        let _one_at_a_time = lock(&self.refresh_lock);
        let current = lock(&self.session)
            .clone()
            .ok_or(AuthError::SessionExpired)?;
        if current.access_token != failed {
            return Ok(current.access_token);
        }
        match oauth::refresh(self.http.as_ref(), &self.client_id, &current.refresh_token) {
            Ok(t) => {
                let next = StoredSession {
                    access_token: t.access_token,
                    // Single-use: always keep the rotated one (fall back only if none was sent).
                    refresh_token: if t.refresh_token.is_empty() {
                        current.refresh_token
                    } else {
                        t.refresh_token
                    },
                    ..current
                };
                if let Err(e) = self.store.save(&next) {
                    log::warn!("{e:#}");
                }
                let token = next.access_token.clone();
                *lock(&self.session) = Some(next);
                log::info!("Twitch access token refreshed");
                Ok(token)
            }
            Err(RefreshError::Invalid(m)) => {
                self.expire(&m);
                Err(AuthError::SessionExpired)
            }
            Err(RefreshError::Transient(e)) => Err(AuthError::Other(e)),
        }
    }

    fn expire(&self, reason: &str) {
        let had = lock(&self.session).take().is_some();
        if let Err(e) = self.store.clear() {
            log::warn!("{e:#}");
        }
        if had {
            log::warn!("Twitch session ended: {reason}");
            (self.on_expired)(reason.to_string());
        }
    }

    /// Sign out locally right away (forget the session, delete it from the keychain) and return
    /// the access token so it can be revoked off the UI thread with [`Account::revoke`].
    pub fn end_session(&self) -> Option<String> {
        let s = lock(&self.session).take();
        if let Err(e) = self.store.clear() {
            log::warn!("{e:#}");
        }
        s.map(|s| s.access_token)
    }

    /// `POST /oauth2/revoke` (blocking).
    pub fn revoke(&self, access_token: &str) {
        match oauth::revoke(self.http.as_ref(), &self.client_id, access_token) {
            Ok(()) => log::info!("Twitch token revoked"),
            Err(e) => log::warn!("{e:#}"),
        }
    }
}

/// Lets the chat thread log in as the user and recover from a refused token.
impl crate::chat::client::ChatAuth for Account {
    fn credentials(&self) -> Option<(String, String)> {
        lock(&self.session)
            .as_ref()
            .map(|s| (s.login.clone(), s.access_token.clone()))
    }

    fn refresh(&self, failed_token: &str) -> bool {
        match self.refresh_after(failed_token) {
            Ok(_) => true,
            Err(e) => {
                log::warn!("chat login: {e}");
                false
            }
        }
    }
}

#[derive(Debug)]
pub enum SignIn {
    /// `saved` is false when the OS keychain could not store the session (the session works
    /// for this run only).
    Done {
        account: Arc<Account>,
        saved: bool,
    },
    Expired,
    Denied,
    Cancelled,
}

/// The whole device flow, blocking: request a code (handed to `on_code` for display), poll until
/// approved, validate, store in the keychain.
#[allow(clippy::too_many_arguments)]
pub fn sign_in(
    http: Arc<dyn Http>,
    store: Arc<dyn TokenStore>,
    client_id: &str,
    clock: &mut dyn Clock,
    on_code: impl FnOnce(DeviceCode),
    on_expired: impl Fn(String) + Send + Sync + 'static,
) -> anyhow::Result<SignIn> {
    let dc = oauth::request_device_code(http.as_ref(), client_id, SCOPES)?;
    on_code(dc.clone());
    let tokens = match oauth::wait_for_tokens(http.as_ref(), client_id, SCOPES, &dc, clock)? {
        Outcome::Tokens(t) => t,
        Outcome::Expired => return Ok(SignIn::Expired),
        Outcome::Denied => return Ok(SignIn::Denied),
        Outcome::Cancelled => return Ok(SignIn::Cancelled),
    };
    let v = oauth::validate(http.as_ref(), &tokens.access_token)?
        .ok_or_else(|| anyhow::anyhow!("Twitch rejected the new token"))?;
    let session = StoredSession {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        login: v.login,
        user_id: v.user_id,
    };
    let saved = match store.save(&session) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("{e:#}");
            false
        }
    };
    log::info!("signed in to Twitch as {}", session.login);
    Ok(SignIn::Done {
        account: Arc::new(Account::new(http, store, client_id, session, on_expired)),
        saved,
    })
}

/// Background thread that validates the token every hour while the app runs (Twitch requires
/// this). Dropping the returned handle stops it.
pub struct Validator {
    _stop: Sender<()>,
}

pub fn spawn_validator(account: Arc<Account>) -> Validator {
    let (tx, rx) = channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("glint-validate".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut wait = VALIDATE_EVERY;
            loop {
                match rx.recv_timeout(wait) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
                if !account.is_signed_in() {
                    return;
                }
                wait = match account.validate() {
                    Ok(_) => VALIDATE_EVERY,
                    Err(AuthError::SessionExpired) => return,
                    Err(AuthError::Other(e)) => {
                        log::warn!("hourly validate: {e:#}");
                        VALIDATE_RETRY
                    }
                };
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot spawn validator: {e}");
    }
    Validator { _stop: tx }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::auth::http::mock::MockHttp;
    use crate::auth::keychain::MemoryStore;
    use crate::chat::client::ChatAuth;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub fn session() -> StoredSession {
        StoredSession {
            access_token: "at-1".into(),
            refresh_token: "rt-1".into(),
            login: "viewer".into(),
            user_id: "42".into(),
        }
    }

    pub const VALID: &str = r#"{"client_id":"cid","login":"viewer","scopes":["chat:read"],"user_id":"42","expires_in":5000}"#;
    pub const REFRESHED: &str = r#"{"access_token":"at-2","refresh_token":"rt-2","scope":["chat:read"],"token_type":"bearer"}"#;
    pub const BAD_REFRESH: &str = r#"{"status":400,"message":"Invalid refresh token"}"#;
    pub const UNAUTHORIZED: &str =
        r#"{"error":"Unauthorized","status":401,"message":"Invalid OAuth token"}"#;

    pub fn account(http: &Arc<MockHttp>, store: &Arc<MemoryStore>) -> (Account, Arc<AtomicUsize>) {
        let expired = Arc::new(AtomicUsize::new(0));
        let e = expired.clone();
        let acc = Account::new(http.clone(), store.clone(), "cid", session(), move |_| {
            e.fetch_add(1, Ordering::SeqCst);
        })
        .with_sleep(|_| {});
        (acc, expired)
    }

    #[test]
    fn placeholder_is_not_configured() {
        assert!(!is_configured("PLACEHOLDER"));
        assert!(!is_configured(""));
        assert!(is_configured("abc123"));
    }

    #[test]
    fn secrets_are_not_in_debug_output() {
        let s = format!("{:?}", session());
        assert!(!s.contains("at-1") && !s.contains("rt-1"), "{s}");
        let t = Tokens {
            access_token: "at-x".into(),
            refresh_token: "rt-x".into(),
            expires_in: 1,
            scope: vec![],
        };
        assert!(!format!("{t:?}").contains("at-x"));
    }

    #[test]
    fn restore_valid_session() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, VALID);
        let store = Arc::new(MemoryStore::with(session()));
        let acc = Account::restore(http.clone(), store, "cid", |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(acc.login().as_deref(), Some("viewer"));
        assert_eq!(http.requests()[0].url, oauth::VALIDATE_URL);
    }

    #[test]
    fn restore_nothing_stored() {
        let http = Arc::new(MockHttp::new());
        let store = Arc::new(MemoryStore::default());
        assert!(
            Account::restore(http.clone(), store, "cid", |_| {})
                .unwrap()
                .is_none()
        );
        assert!(http.requests().is_empty());
    }

    #[test]
    fn restore_refreshes_expired_token_and_stores_rotated_refresh_token() {
        let http = Arc::new(MockHttp::new());
        http.reply(401, UNAUTHORIZED)
            .reply(200, REFRESHED)
            .reply(200, VALID);
        let store = Arc::new(MemoryStore::with(session()));
        let acc = Account::restore(http.clone(), store.clone(), "cid", |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(acc.access_token().as_deref(), Some("at-2"));
        let saved = store.get().unwrap();
        assert_eq!(saved.access_token, "at-2");
        assert_eq!(saved.refresh_token, "rt-2");
        let reqs = http.requests();
        assert_eq!(reqs[1].form_value("refresh_token"), Some("rt-1"));
        assert_eq!(reqs[2].header_value("authorization"), Some("OAuth at-2"));
    }

    #[test]
    fn restore_with_dead_refresh_token_signs_out() {
        let http = Arc::new(MockHttp::new());
        http.reply(401, UNAUTHORIZED).reply(400, BAD_REFRESH);
        let store = Arc::new(MemoryStore::with(session()));
        let expired = Arc::new(AtomicUsize::new(0));
        let e = expired.clone();
        let r = Account::restore(http, store.clone(), "cid", move |_| {
            e.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        assert!(r.is_none());
        assert!(store.get().is_none(), "keychain entry must be deleted");
        assert_eq!(expired.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn restore_offline_keeps_session() {
        let http = Arc::new(MockHttp::new());
        http.network_error();
        let store = Arc::new(MemoryStore::with(session()));
        let acc = Account::restore(http, store.clone(), "cid", |_| {})
            .unwrap()
            .unwrap();
        assert!(acc.is_signed_in());
        assert!(store.get().is_some());
    }

    #[test]
    fn refresh_is_skipped_when_another_thread_already_refreshed() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, REFRESHED);
        let store = Arc::new(MemoryStore::with(session()));
        let (acc, _) = account(&http, &store);
        assert_eq!(acc.refresh_after("at-1").unwrap(), "at-2");
        // A second caller that also saw at-1 fail must not spend the new refresh token.
        assert_eq!(acc.refresh_after("at-1").unwrap(), "at-2");
        assert_eq!(http.requests().len(), 1);
    }

    #[test]
    fn transient_refresh_failure_keeps_session() {
        let http = Arc::new(MockHttp::new());
        http.network_error();
        let store = Arc::new(MemoryStore::with(session()));
        let (acc, expired) = account(&http, &store);
        assert!(matches!(
            acc.refresh_after("at-1"),
            Err(AuthError::Other(_))
        ));
        assert!(acc.is_signed_in());
        assert_eq!(expired.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn end_session_clears_keychain_and_revoke_posts_token() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, "");
        let store = Arc::new(MemoryStore::with(session()));
        let (acc, expired) = account(&http, &store);
        let tok = acc.end_session().unwrap();
        assert!(store.get().is_none());
        assert!(!acc.is_signed_in());
        acc.revoke(&tok);
        let req = &http.requests()[0];
        assert_eq!(req.url, oauth::REVOKE_URL);
        assert_eq!(req.form_value("token"), Some("at-1"));
        assert_eq!(req.form_value("client_id"), Some("cid"));
        // A deliberate sign-out is not an expiry.
        assert_eq!(expired.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn chat_auth_uses_current_token_and_refreshes() {
        let http = Arc::new(MockHttp::new());
        http.reply(200, REFRESHED).reply(400, BAD_REFRESH);
        let store = Arc::new(MemoryStore::with(session()));
        let (acc, expired) = account(&http, &store);
        assert_eq!(
            acc.credentials(),
            Some(("viewer".to_string(), "at-1".to_string()))
        );
        assert!(acc.refresh("at-1"));
        assert_eq!(acc.credentials().unwrap().1, "at-2");
        assert!(!acc.refresh("at-2"));
        assert_eq!(acc.credentials(), None);
        assert_eq!(expired.load(Ordering::SeqCst), 1);
    }

    struct InstantClock(Duration);
    impl Clock for InstantClock {
        fn elapsed(&self) -> Duration {
            self.0
        }
        fn sleep(&mut self, d: Duration) -> bool {
            self.0 += d;
            true
        }
    }

    #[test]
    fn full_sign_in_flow() {
        let http = Arc::new(MockHttp::new());
        http.reply(
            200,
            r#"{"device_code":"dev-1","expires_in":1800,"interval":5,"user_code":"WXYZ1234","verification_uri":"https://www.twitch.tv/activate?public=true&device-code=WXYZ1234"}"#,
        )
        .reply(400, r#"{"status":400,"message":"authorization_pending"}"#)
        .reply(
            200,
            r#"{"access_token":"at-9","expires_in":14000,"refresh_token":"rt-9","scope":["chat:edit","chat:read","user:read:follows"],"token_type":"bearer"}"#,
        )
        .reply(200, VALID);
        let store = Arc::new(MemoryStore::default());
        let mut shown = None;
        let out = sign_in(
            http.clone(),
            store.clone(),
            "cid",
            &mut InstantClock(Duration::ZERO),
            |dc| shown = Some(dc.user_code),
            |_| {},
        )
        .unwrap();
        assert_eq!(shown.as_deref(), Some("WXYZ1234"));
        let SignIn::Done { account, saved } = out else {
            panic!("{out:?}")
        };
        assert!(saved);
        assert_eq!(account.login().as_deref(), Some("viewer"));
        let stored = store.get().unwrap();
        assert_eq!(
            (stored.access_token.as_str(), stored.refresh_token.as_str()),
            ("at-9", "rt-9")
        );
        let scopes = http.requests()[0].form_value("scopes").unwrap().to_string();
        assert_eq!(scopes, "user:read:follows chat:read chat:edit");
    }

    #[test]
    fn activation_url_only_trusts_twitch() {
        let mut dc = DeviceCode {
            device_code: "d".into(),
            user_code: "C".into(),
            verification_uri: "https://www.twitch.tv/activate?public=true&device-code=C".into(),
            expires_in: 1,
            interval: 1,
        };
        assert!(activation_url(&dc).contains("device-code=C"));
        dc.verification_uri = "https://evil.example/activate".into();
        assert_eq!(activation_url(&dc), ACTIVATE_URL);
    }
}
