//! The Helix calls glint makes as the signed-in user.
//!
//! Every request sends `Client-Id` and `Authorization: Bearer`. A 401 triggers one refresh and
//! one retry. The `Ratelimit-Remaining` / `Ratelimit-Reset` headers are tracked: when the bucket
//! is empty the next request waits for the reset, and a 429 is retried after it.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::anyhow;
use serde::Deserialize;
use serde_json::Value;

use super::http::{Request, Response, encode_pairs};
use super::{Account, AuthError, lock};
use crate::twitch::{ChannelInfo, StreamInfo};

pub const HELIX: &str = "https://api.twitch.tv/helix";
/// Safety stop for pagination (100 per page).
const MAX_PAGES: usize = 50;
const MAX_RATE_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Default, Clone, Copy)]
pub struct RateLimit {
    pub remaining: Option<u64>,
    /// Unix seconds when the bucket refills.
    pub reset: Option<u64>,
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl RateLimit {
    fn update(&mut self, resp: &Response) {
        if let Some(r) = resp
            .header("ratelimit-remaining")
            .and_then(|v| v.trim().parse().ok())
        {
            self.remaining = Some(r);
        }
        if let Some(r) = resp
            .header("ratelimit-reset")
            .and_then(|v| v.trim().parse().ok())
        {
            self.reset = Some(r);
        }
    }

    /// How long to wait before the next request (`now` in Unix seconds).
    pub fn wait(&self, now: u64) -> Option<Duration> {
        if self.remaining != Some(0) {
            return None;
        }
        let reset = self.reset?;
        (reset >= now).then(|| Duration::from_secs(reset - now + 1).min(MAX_RATE_WAIT))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HelixUser {
    pub id: String,
    pub login: String,
    pub display_name: String,
    #[serde(default)]
    pub profile_image_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FollowedChannel {
    pub broadcaster_id: String,
    pub broadcaster_login: String,
    pub broadcaster_name: String,
}

#[derive(Deserialize)]
struct HelixStream {
    user_id: String,
    user_login: String,
    user_name: String,
    #[serde(default)]
    game_name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    viewer_count: u64,
    #[serde(default)]
    started_at: String,
    #[serde(default)]
    thumbnail_url: String,
}

impl Account {
    /// `GET {HELIX}{path}?{query}` as the user. Returns the JSON body.
    pub fn helix_get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, AuthError> {
        let pairs: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let url = if pairs.is_empty() {
            format!("{HELIX}{path}")
        } else {
            format!("{HELIX}{path}?{}", encode_pairs(&pairs))
        };
        let mut refreshed = false;
        let mut rate_retries = 0;
        loop {
            let wait = lock(&self.rate).wait(now_epoch());
            if let Some(d) = wait {
                log::info!("Helix rate limit reached; waiting {}s", d.as_secs());
                (self.sleep)(d);
                lock(&self.rate).remaining = None;
            }
            let token = self.access_token().ok_or(AuthError::SessionExpired)?;
            let resp = self.http.send(
                &Request::get(url.clone())
                    .header("Client-Id", self.client_id.clone())
                    .header("Authorization", format!("Bearer {token}")),
            )?;
            lock(&self.rate).update(&resp);
            match resp.status {
                200 => return Ok(resp.json()?),
                401 if !refreshed => {
                    refreshed = true;
                    self.refresh_after(&token)?;
                }
                429 if rate_retries < 2 => {
                    rate_retries += 1;
                    let d = lock(&self.rate)
                        .wait(now_epoch())
                        .unwrap_or(Duration::from_secs(1));
                    log::info!("Helix 429; retrying in {}s", d.as_secs());
                    (self.sleep)(d);
                    lock(&self.rate).remaining = None;
                }
                s => {
                    return Err(AuthError::Other(anyhow!(
                        "Helix {path} answered {s}: {}",
                        resp.error_message()
                    )));
                }
            }
        }
    }

    /// All pages of a cursor-paginated endpoint (`first=100`, `after=<cursor>`).
    fn helix_all(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Value>, AuthError> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut q: Vec<(&str, &str)> = query.to_vec();
            q.push(("first", "100"));
            if let Some(c) = &cursor {
                q.push(("after", c.as_str()));
            }
            let v = self.helix_get(path, &q)?;
            if let Some(items) = v.get("data").and_then(Value::as_array) {
                out.extend(items.iter().cloned());
            }
            cursor = v
                .pointer("/pagination/cursor")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                return Ok(out);
            }
        }
        log::warn!("Helix {path}: stopped after {MAX_PAGES} pages");
        Ok(out)
    }

    fn user_id_or_expired(&self) -> Result<String, AuthError> {
        self.user_id().ok_or(AuthError::SessionExpired)
    }

    /// The signed-in user (`GET /users` without parameters).
    pub fn me(&self) -> Result<HelixUser, AuthError> {
        let v = self.helix_get("/users", &[])?;
        let users: Vec<HelixUser> =
            serde_json::from_value(v.get("data").cloned().unwrap_or_default())
                .map_err(|e| AuthError::Other(anyhow!("users: {e}")))?;
        let me = users
            .into_iter()
            .next()
            .ok_or_else(|| AuthError::Other(anyhow!("Helix returned no user")))?;
        lock(&self.avatars).insert(me.id.clone(), me.profile_image_url.clone());
        Ok(me)
    }

    pub fn users_by_id(&self, ids: &[String]) -> Result<Vec<HelixUser>, AuthError> {
        let mut out = Vec::new();
        for chunk in ids.chunks(100) {
            let q: Vec<(&str, &str)> = chunk.iter().map(|id| ("id", id.as_str())).collect();
            let v = self.helix_get("/users", &q)?;
            let users: Vec<HelixUser> =
                serde_json::from_value(v.get("data").cloned().unwrap_or_default())
                    .map_err(|e| AuthError::Other(anyhow!("users: {e}")))?;
            out.extend(users);
        }
        Ok(out)
    }

    /// Everyone the user follows (`GET /channels/followed`, all pages).
    pub fn followed_channels(&self) -> Result<Vec<FollowedChannel>, AuthError> {
        let uid = self.user_id_or_expired()?;
        let items = self.helix_all("/channels/followed", &[("user_id", &uid)])?;
        Ok(items
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect())
    }

    /// Followed channels that are live now (`GET /streams/followed`, all pages), with avatars.
    pub fn followed_streams(&self) -> Result<Vec<ChannelInfo>, AuthError> {
        let uid = self.user_id_or_expired()?;
        let items = self.helix_all("/streams/followed", &[("user_id", &uid)])?;
        let streams: Vec<HelixStream> = items
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        let missing: Vec<String> = {
            let known = lock(&self.avatars);
            streams
                .iter()
                .filter(|s| !known.contains_key(&s.user_id))
                .map(|s| s.user_id.clone())
                .collect()
        };
        if !missing.is_empty() {
            match self.users_by_id(&missing) {
                Ok(users) => {
                    let mut known = lock(&self.avatars);
                    for u in users {
                        known.insert(u.id, u.profile_image_url);
                    }
                }
                Err(e) => log::warn!("avatars: {e}"),
            }
        }
        let known = lock(&self.avatars);
        Ok(streams
            .into_iter()
            .map(|s| ChannelInfo {
                avatar_url: known.get(&s.user_id).cloned().unwrap_or_default(),
                id: s.user_id,
                login: s.user_login,
                display_name: s.user_name,
                stream: Some(StreamInfo {
                    title: s.title,
                    game: s.game_name,
                    viewers: s.viewer_count,
                    started_at: s.started_at,
                    preview_url: s
                        .thumbnail_url
                        .replace("{width}", "320")
                        .replace("{height}", "180"),
                }),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::auth::http::mock::MockHttp;
    use crate::auth::keychain::MemoryStore;
    use crate::auth::tests::{BAD_REFRESH, REFRESHED, UNAUTHORIZED, account, session};

    fn setup() -> (Arc<MockHttp>, Arc<MemoryStore>) {
        (
            Arc::new(MockHttp::new()),
            Arc::new(MemoryStore::with(session())),
        )
    }

    #[test]
    fn headers_and_profile() {
        let (http, store) = setup();
        http.reply(
            200,
            r#"{"data":[{"id":"42","login":"viewer","display_name":"Viewer","profile_image_url":"https://img/a.png"}]}"#,
        );
        let (acc, _) = account(&http, &store);
        let me = acc.me().unwrap();
        assert_eq!(me.display_name, "Viewer");
        let req = &http.requests()[0];
        assert_eq!(req.url, "https://api.twitch.tv/helix/users");
        assert_eq!(req.header_value("client-id"), Some("cid"));
        assert_eq!(req.header_value("authorization"), Some("Bearer at-1"));
    }

    #[test]
    fn unauthorized_refreshes_once_and_retries() {
        let (http, store) = setup();
        http.reply(401, UNAUTHORIZED).reply(200, REFRESHED).reply(
            200,
            r#"{"data":[{"id":"42","login":"viewer","display_name":"Viewer"}]}"#,
        );
        let (acc, expired) = account(&http, &store);
        acc.me().unwrap();
        let reqs = http.requests();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[1].form_value("grant_type"), Some("refresh_token"));
        assert_eq!(reqs[2].header_value("authorization"), Some("Bearer at-2"));
        assert_eq!(store.get().unwrap().refresh_token, "rt-2");
        assert_eq!(expired.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unauthorized_twice_is_an_error_not_a_loop() {
        let (http, store) = setup();
        http.reply(401, UNAUTHORIZED)
            .reply(200, REFRESHED)
            .reply(401, UNAUTHORIZED);
        let (acc, _) = account(&http, &store);
        assert!(matches!(acc.me(), Err(AuthError::Other(_))));
        assert_eq!(http.remaining(), 0);
        assert!(acc.is_signed_in());
    }

    #[test]
    fn failed_refresh_ends_session() {
        let (http, store) = setup();
        http.reply(401, UNAUTHORIZED).reply(400, BAD_REFRESH);
        let (acc, expired) = account(&http, &store);
        assert!(matches!(acc.me(), Err(AuthError::SessionExpired)));
        assert!(!acc.is_signed_in());
        assert!(store.get().is_none());
        assert_eq!(expired.load(Ordering::SeqCst), 1);
        // Later calls fail fast without touching the network.
        assert!(matches!(acc.me(), Err(AuthError::SessionExpired)));
        assert_eq!(http.requests().len(), 2);
    }

    #[test]
    fn followed_channels_paginates() {
        let (http, store) = setup();
        http.reply(
            200,
            r#"{"total":3,"data":[{"broadcaster_id":"1","broadcaster_login":"a","broadcaster_name":"A","followed_at":"x"},{"broadcaster_id":"2","broadcaster_login":"b","broadcaster_name":"B","followed_at":"x"}],"pagination":{"cursor":"CUR1"}}"#,
        )
        .reply(
            200,
            r#"{"total":3,"data":[{"broadcaster_id":"3","broadcaster_login":"c","broadcaster_name":"C","followed_at":"x"}],"pagination":{}}"#,
        );
        let (acc, _) = account(&http, &store);
        let f = acc.followed_channels().unwrap();
        let logins: Vec<&str> = f.iter().map(|c| c.broadcaster_login.as_str()).collect();
        assert_eq!(logins, vec!["a", "b", "c"]);
        let reqs = http.requests();
        assert_eq!(
            reqs[0].url,
            "https://api.twitch.tv/helix/channels/followed?user_id=42&first=100"
        );
        assert_eq!(
            reqs[1].url,
            "https://api.twitch.tv/helix/channels/followed?user_id=42&first=100&after=CUR1"
        );
    }

    #[test]
    fn followed_streams_with_avatars() {
        let (http, store) = setup();
        http.reply(
            200,
            r#"{"data":[{"id":"s1","user_id":"7","user_login":"live_one","user_name":"Live_One","game_name":"Chess","type":"live","title":"hi","viewer_count":1234,"started_at":"2026-01-01T00:00:00Z","thumbnail_url":"https://static-cdn.jtvnw.net/previews-ttv/live_user_live_one-{width}x{height}.jpg"}],"pagination":{}}"#,
        )
        .reply(
            200,
            r#"{"data":[{"id":"7","login":"live_one","display_name":"Live_One","profile_image_url":"https://img/7.png"}]}"#,
        )
        .reply(
            200,
            r#"{"data":[{"id":"s1","user_id":"7","user_login":"live_one","user_name":"Live_One","title":"hi","viewer_count":1}],"pagination":{}}"#,
        );
        let (acc, _) = account(&http, &store);
        let live = acc.followed_streams().unwrap();
        assert_eq!(live.len(), 1);
        let c = &live[0];
        assert_eq!(c.login, "live_one");
        assert_eq!(c.avatar_url, "https://img/7.png");
        let s = c.stream.as_ref().unwrap();
        assert_eq!(s.viewers, 1234);
        assert!(s.preview_url.ends_with("-320x180.jpg"));
        assert_eq!(
            http.requests()[1].url,
            "https://api.twitch.tv/helix/users?id=7"
        );
        // Second refresh: the avatar is cached, no /users call.
        let live = acc.followed_streams().unwrap();
        assert_eq!(live[0].avatar_url, "https://img/7.png");
        assert_eq!(http.requests().len(), 3);
    }

    #[test]
    fn rate_limit_waits_for_reset() {
        let (http, store) = setup();
        let reset = (now_epoch() + 5).to_string();
        http.reply_with_headers(
            200,
            r#"{"data":[{"id":"42","login":"viewer","display_name":"Viewer"}]}"#,
            &[("Ratelimit-Remaining", "0"), ("Ratelimit-Reset", &reset)],
        )
        .reply_with_headers(
            429,
            r#"{"message":"Too Many Requests"}"#,
            &[("Ratelimit-Remaining", "0"), ("Ratelimit-Reset", &reset)],
        )
        .reply(
            200,
            r#"{"data":[{"id":"42","login":"viewer","display_name":"Viewer"}]}"#,
        );
        let slept = Arc::new(Mutex::new(Vec::new()));
        let s = slept.clone();
        let (acc, _) = account(&http, &store);
        let acc = acc.with_sleep(move |d| s.lock().unwrap().push(d.as_secs()));
        acc.me().unwrap();
        assert!(slept.lock().unwrap().is_empty());
        // Bucket empty: wait before sending; then a 429 waits again and retries.
        acc.me().unwrap();
        let waits = slept.lock().unwrap().clone();
        assert_eq!(waits.len(), 2, "{waits:?}");
        assert!(waits.iter().all(|&w| (1..=6).contains(&w)), "{waits:?}");
        assert_eq!(http.remaining(), 0);
    }

    #[test]
    fn rate_limit_math() {
        let r = RateLimit {
            remaining: Some(0),
            reset: Some(100),
        };
        assert_eq!(r.wait(98), Some(Duration::from_secs(3)));
        assert_eq!(r.wait(101), None);
        assert_eq!(r.wait(0), Some(MAX_RATE_WAIT));
        let r = RateLimit {
            remaining: Some(5),
            reset: Some(100),
        };
        assert_eq!(r.wait(98), None);
    }
}
