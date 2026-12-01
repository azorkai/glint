//! Twitch OAuth endpoints for a public client (no client secret): device code grant,
//! validate, refresh and revoke.
//!
//! Reference: <https://dev.twitch.tv/docs/authentication/getting-tokens-oauth/#device-code-grant-flow>
//! and RFC 8628. Twitch documents `authorization_pending` and `invalid device code`; `slow_down`,
//! `expired_token` and `access_denied` come from RFC 8628 and are handled as well.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;

use super::http::{Http, Request};
use super::{DeviceCode, Tokens};

pub const DEVICE_URL: &str = "https://id.twitch.tv/oauth2/device";
pub const TOKEN_URL: &str = "https://id.twitch.tv/oauth2/token";
pub const VALIDATE_URL: &str = "https://id.twitch.tv/oauth2/validate";
pub const REVOKE_URL: &str = "https://id.twitch.tv/oauth2/revoke";
pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// Step 1: ask for a user code. `scopes` are space separated on the wire.
pub fn request_device_code(
    http: &dyn Http,
    client_id: &str,
    scopes: &[&str],
) -> Result<DeviceCode> {
    let scopes = scopes.join(" ");
    let resp = http.send(&Request::post_form(
        DEVICE_URL,
        &[("client_id", client_id), ("scopes", &scopes)],
    ))?;
    if resp.status != 200 {
        bail!(
            "Twitch refused the sign-in request ({}: {})",
            resp.status,
            resp.error_message()
        );
    }
    let dc: DeviceCode = resp.json()?;
    if dc.user_code.is_empty() || dc.device_code.is_empty() {
        bail!("Twitch sent an empty device code");
    }
    Ok(dc)
}

/// Result of one token poll.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll {
    /// The user has not approved yet.
    Pending,
    /// Polling too fast: add 5 s to the interval (RFC 8628 3.5).
    SlowDown,
    /// The code expired, was already used or is unknown.
    Expired,
    /// The user declined.
    Denied,
    Done(Tokens),
}

/// Step 3: one poll of the token endpoint.
pub fn poll_token(
    http: &dyn Http,
    client_id: &str,
    scopes: &[&str],
    device_code: &str,
) -> Result<Poll> {
    let scopes = scopes.join(" ");
    let resp = http.send(&Request::post_form(
        TOKEN_URL,
        &[
            ("client_id", client_id),
            ("scopes", &scopes),
            ("device_code", device_code),
            ("grant_type", DEVICE_GRANT),
        ],
    ))?;
    if resp.status == 200 {
        return Ok(Poll::Done(resp.json()?));
    }
    let msg = resp.error_message().to_ascii_lowercase();
    Ok(match msg.as_str() {
        "authorization_pending" => Poll::Pending,
        "slow_down" => Poll::SlowDown,
        "expired_token" | "invalid device code" => Poll::Expired,
        "access_denied" => Poll::Denied,
        _ => bail!("token request failed ({}: {msg})", resp.status),
    })
}

/// Time source for the poll loop. `sleep` returns `false` when the wait was cancelled.
pub trait Clock {
    fn elapsed(&self) -> Duration;
    fn sleep(&mut self, d: Duration) -> bool;
}

/// Wall clock with a cancel flag, checked every 100 ms.
pub struct RealClock {
    start: Instant,
    cancel: Arc<AtomicBool>,
}

impl RealClock {
    pub fn new(cancel: Arc<AtomicBool>) -> Self {
        Self {
            start: Instant::now(),
            cancel,
        }
    }
}

impl Clock for RealClock {
    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    fn sleep(&mut self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.cancel.load(Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100).min(end - Instant::now()));
        }
        !self.cancel.load(Ordering::SeqCst)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Tokens(Tokens),
    Expired,
    Denied,
    Cancelled,
}

/// Consecutive network failures tolerated while polling (a flaky Wi-Fi should not end sign-in).
const MAX_POLL_ERRORS: u32 = 5;

/// Poll until the user approves, the code expires (`expires_in`) or `clock` is cancelled.
/// Waits `interval` seconds before every poll and adds 5 s on `slow_down`.
pub fn wait_for_tokens(
    http: &dyn Http,
    client_id: &str,
    scopes: &[&str],
    dc: &DeviceCode,
    clock: &mut dyn Clock,
) -> Result<Outcome> {
    let mut interval = Duration::from_secs(dc.interval.max(1));
    let deadline = Duration::from_secs(dc.expires_in);
    let mut errors = 0;
    loop {
        if !clock.sleep(interval) {
            return Ok(Outcome::Cancelled);
        }
        if clock.elapsed() >= deadline {
            return Ok(Outcome::Expired);
        }
        match poll_token(http, client_id, scopes, &dc.device_code) {
            Ok(Poll::Pending) => errors = 0,
            Ok(Poll::SlowDown) => {
                errors = 0;
                interval += Duration::from_secs(5);
            }
            Ok(Poll::Expired) => return Ok(Outcome::Expired),
            Ok(Poll::Denied) => return Ok(Outcome::Denied),
            Ok(Poll::Done(t)) => return Ok(Outcome::Tokens(t)),
            Err(e) => {
                errors += 1;
                log::warn!("sign-in poll failed ({errors}/{MAX_POLL_ERRORS}): {e:#}");
                if errors >= MAX_POLL_ERRORS {
                    return Err(e);
                }
            }
        }
    }
}

/// `GET /oauth2/validate` answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Validation {
    pub client_id: String,
    pub login: String,
    pub user_id: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub expires_in: u64,
}

/// `Ok(None)` means the token is no longer valid (401).
pub fn validate(http: &dyn Http, access_token: &str) -> Result<Option<Validation>> {
    let resp = http.send(
        &Request::get(VALIDATE_URL).header("Authorization", format!("OAuth {access_token}")),
    )?;
    match resp.status {
        200 => Ok(Some(resp.json()?)),
        401 => Ok(None),
        s => Err(anyhow!("validate failed ({s}: {})", resp.error_message())),
    }
}

#[derive(Debug)]
pub enum RefreshError {
    /// The refresh token is invalid, used or expired: the user must sign in again.
    Invalid(String),
    /// Network trouble or a server error: keep the session and try later.
    Transient(anyhow::Error),
}

impl std::fmt::Display for RefreshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RefreshError::Invalid(m) => write!(f, "refresh token rejected: {m}"),
            RefreshError::Transient(e) => write!(f, "refresh failed: {e:#}"),
        }
    }
}

/// Public clients refresh with the client id only. Twitch rotates the refresh token on every
/// use (it is single-use), so the caller must store the returned one.
pub fn refresh(
    http: &dyn Http,
    client_id: &str,
    refresh_token: &str,
) -> std::result::Result<Tokens, RefreshError> {
    let resp = http
        .send(&Request::post_form(
            TOKEN_URL,
            &[
                ("client_id", client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ],
        ))
        .map_err(RefreshError::Transient)?;
    match resp.status {
        200 => resp.json().map_err(RefreshError::Transient),
        400 | 401 | 403 => Err(RefreshError::Invalid(resp.error_message())),
        s => Err(RefreshError::Transient(anyhow!(
            "token endpoint answered {s}: {}",
            resp.error_message()
        ))),
    }
}

/// Revoke an access token. An already invalid token counts as revoked.
pub fn revoke(http: &dyn Http, client_id: &str, token: &str) -> Result<()> {
    let resp = http.send(&Request::post_form(
        REVOKE_URL,
        &[("client_id", client_id), ("token", token)],
    ))?;
    match resp.status {
        200 => Ok(()),
        400 if resp.error_message().eq_ignore_ascii_case("invalid token") => Ok(()),
        s => Err(anyhow!("revoke failed ({s}: {})", resp.error_message())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::http::mock::MockHttp;

    /// Virtual time: sleeping just advances the clock.
    struct FakeClock {
        now: Duration,
        sleeps: Vec<u64>,
        cancel_after: Option<usize>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                now: Duration::ZERO,
                sleeps: Vec::new(),
                cancel_after: None,
            }
        }
    }

    impl Clock for FakeClock {
        fn elapsed(&self) -> Duration {
            self.now
        }
        fn sleep(&mut self, d: Duration) -> bool {
            if self.cancel_after == Some(self.sleeps.len()) {
                return false;
            }
            self.sleeps.push(d.as_secs());
            self.now += d;
            true
        }
    }

    fn dc(expires_in: u64) -> DeviceCode {
        DeviceCode {
            device_code: "dev-123".into(),
            user_code: "ABCDEFGH".into(),
            verification_uri: "https://www.twitch.tv/activate?public=true&device-code=ABCDEFGH"
                .into(),
            expires_in,
            interval: 5,
        }
    }

    const PENDING: &str = r#"{"status":400,"message":"authorization_pending"}"#;
    const TOKENS: &str = r#"{"access_token":"at-1","expires_in":14820,"refresh_token":"rt-1","scope":["chat:edit","chat:read","user:read:follows"],"token_type":"bearer"}"#;

    #[test]
    fn device_request_shape() {
        let http = MockHttp::new();
        http.reply(
            200,
            r#"{"device_code":"dev-123","expires_in":1800,"interval":5,"user_code":"ABCDEFGH","verification_uri":"https://www.twitch.tv/activate?public=true&device-code=ABCDEFGH"}"#,
        );
        let d = request_device_code(&http, "cid", &["user:read:follows", "chat:read"]).unwrap();
        assert_eq!(d.user_code, "ABCDEFGH");
        assert_eq!(d.interval, 5);
        let req = &http.requests()[0];
        assert_eq!(req.url, DEVICE_URL);
        assert_eq!(req.form_value("client_id"), Some("cid"));
        assert_eq!(
            req.form_value("scopes"),
            Some("user:read:follows chat:read")
        );
        assert_eq!(req.form_value("client_secret"), None);
    }

    #[test]
    fn device_request_bad_client() {
        let http = MockHttp::new();
        http.reply(400, r#"{"status":400,"message":"invalid client"}"#);
        let e = request_device_code(&http, "PLACEHOLDER", &["chat:read"]).unwrap_err();
        assert!(format!("{e}").contains("invalid client"));
    }

    #[test]
    fn pending_then_success() {
        let http = MockHttp::new();
        http.reply(400, PENDING)
            .reply(400, PENDING)
            .reply(200, TOKENS);
        let mut clock = FakeClock::new();
        let out = wait_for_tokens(&http, "cid", &["chat:read"], &dc(1800), &mut clock).unwrap();
        let Outcome::Tokens(t) = out else {
            panic!("{out:?}")
        };
        assert_eq!(t.access_token, "at-1");
        assert_eq!(t.refresh_token, "rt-1");
        assert_eq!(t.scope.len(), 3);
        assert_eq!(clock.sleeps, vec![5, 5, 5]);
        let reqs = http.requests();
        assert_eq!(reqs.len(), 3);
        for r in &reqs {
            assert_eq!(r.url, TOKEN_URL);
            assert_eq!(r.form_value("grant_type"), Some(DEVICE_GRANT));
            assert_eq!(r.form_value("device_code"), Some("dev-123"));
            assert_eq!(r.form_value("client_id"), Some("cid"));
        }
    }

    #[test]
    fn slow_down_backs_off() {
        let http = MockHttp::new();
        http.reply(400, r#"{"status":400,"message":"slow_down"}"#)
            .reply(400, PENDING)
            .reply(400, r#"{"error":"slow_down"}"#)
            .reply(200, TOKENS);
        let mut clock = FakeClock::new();
        let out = wait_for_tokens(&http, "cid", &[], &dc(1800), &mut clock).unwrap();
        assert!(matches!(out, Outcome::Tokens(_)));
        assert_eq!(clock.sleeps, vec![5, 10, 10, 15]);
    }

    #[test]
    fn expires_by_time_without_extra_poll() {
        let http = MockHttp::new();
        for _ in 0..3 {
            http.reply(400, PENDING);
        }
        let mut clock = FakeClock::new();
        // 18 s lifetime, 5 s interval: polls at 5, 10, 15; at 20 the code is dead.
        let out = wait_for_tokens(&http, "cid", &[], &dc(18), &mut clock).unwrap();
        assert_eq!(out, Outcome::Expired);
        assert_eq!(http.requests().len(), 3);
        assert_eq!(http.remaining(), 0);
    }

    #[test]
    fn expired_and_denied_answers() {
        let http = MockHttp::new();
        http.reply(400, r#"{"status":400,"message":"invalid device code"}"#);
        let out = wait_for_tokens(&http, "cid", &[], &dc(1800), &mut FakeClock::new()).unwrap();
        assert_eq!(out, Outcome::Expired);
        let http = MockHttp::new();
        http.reply(400, r#"{"error":"expired_token"}"#);
        let out = wait_for_tokens(&http, "cid", &[], &dc(1800), &mut FakeClock::new()).unwrap();
        assert_eq!(out, Outcome::Expired);
        let http = MockHttp::new();
        http.reply(400, r#"{"status":400,"message":"access_denied"}"#);
        let out = wait_for_tokens(&http, "cid", &[], &dc(1800), &mut FakeClock::new()).unwrap();
        assert_eq!(out, Outcome::Denied);
    }

    #[test]
    fn cancel_stops_polling() {
        let http = MockHttp::new();
        http.reply(400, PENDING);
        let mut clock = FakeClock::new();
        clock.cancel_after = Some(1);
        let out = wait_for_tokens(&http, "cid", &[], &dc(1800), &mut clock).unwrap();
        assert_eq!(out, Outcome::Cancelled);
        assert_eq!(http.requests().len(), 1);
    }

    #[test]
    fn transient_errors_are_tolerated_then_fatal() {
        let http = MockHttp::new();
        http.network_error().network_error().reply(200, TOKENS);
        let out = wait_for_tokens(&http, "cid", &[], &dc(1800), &mut FakeClock::new()).unwrap();
        assert!(matches!(out, Outcome::Tokens(_)));
        let http = MockHttp::new();
        for _ in 0..MAX_POLL_ERRORS {
            http.network_error();
        }
        assert!(wait_for_tokens(&http, "cid", &[], &dc(1800), &mut FakeClock::new()).is_err());
    }

    #[test]
    fn validate_ok_and_invalid() {
        let http = MockHttp::new();
        http.reply(
            200,
            r#"{"client_id":"cid","login":"someone","scopes":["chat:read"],"user_id":"42","expires_in":5520}"#,
        )
        .reply(401, r#"{"status":401,"message":"invalid access token"}"#)
        .reply(500, "oops");
        let v = validate(&http, "at-1").unwrap().unwrap();
        assert_eq!(v.login, "someone");
        assert_eq!(v.user_id, "42");
        assert_eq!(
            http.requests()[0].header_value("authorization"),
            Some("OAuth at-1")
        );
        assert_eq!(validate(&http, "at-1").unwrap(), None);
        assert!(validate(&http, "at-1").is_err());
    }

    #[test]
    fn refresh_public_client() {
        let http = MockHttp::new();
        http.reply(
            200,
            r#"{"access_token":"at-2","refresh_token":"rt-2","scope":["chat:read"],"token_type":"bearer"}"#,
        )
        .reply(400, r#"{"status":400,"message":"Invalid refresh token"}"#)
        .reply(503, "busy");
        let t = refresh(&http, "cid", "rt-1").unwrap();
        assert_eq!(
            (t.access_token.as_str(), t.refresh_token.as_str()),
            ("at-2", "rt-2")
        );
        let req = &http.requests()[0];
        assert_eq!(req.form_value("grant_type"), Some("refresh_token"));
        assert_eq!(req.form_value("refresh_token"), Some("rt-1"));
        assert_eq!(req.form_value("client_id"), Some("cid"));
        assert_eq!(req.form_value("client_secret"), None);
        assert!(matches!(
            refresh(&http, "cid", "rt-1"),
            Err(RefreshError::Invalid(_))
        ));
        assert!(matches!(
            refresh(&http, "cid", "rt-2"),
            Err(RefreshError::Transient(_))
        ));
    }

    #[test]
    fn revoke_request() {
        let http = MockHttp::new();
        http.reply(200, "")
            .reply(400, r#"{"status":400,"message":"Invalid token"}"#)
            .reply(500, "");
        revoke(&http, "cid", "at-1").unwrap();
        let req = &http.requests()[0];
        assert_eq!(req.url, REVOKE_URL);
        assert_eq!(req.form_value("client_id"), Some("cid"));
        assert_eq!(req.form_value("token"), Some("at-1"));
        revoke(&http, "cid", "at-1").unwrap();
        assert!(revoke(&http, "cid", "at-1").is_err());
    }
}
