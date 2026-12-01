//! Minimal GQL client for anonymous, read-only queries.

use anyhow::{Context as _, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::net;

/// The public client id the twitch.tv web player uses (also used by streamlink).
pub const CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
pub const GQL_URL: &str = "https://gql.twitch.tv/gql";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StreamInfo {
    pub title: String,
    pub game: String,
    pub viewers: u64,
    /// RFC 3339 start time.
    pub started_at: String,
    /// 320x180 preview JPEG.
    pub preview_url: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChannelInfo {
    pub id: String,
    pub login: String,
    pub display_name: String,
    pub avatar_url: String,
    /// `None` when offline.
    pub stream: Option<StreamInfo>,
}

impl ChannelInfo {
    pub fn is_live(&self) -> bool {
        self.stream.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    pub set_id: String,
    pub version: String,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackToken {
    pub value: String,
    pub signature: String,
}

/// Run one raw GQL query and return `data`.
pub fn query(query: &str, variables: Value) -> Result<Value> {
    let body = json!({ "query": query, "variables": variables });
    let mut resp = net::agent()
        .post(GQL_URL)
        .header("Client-ID", CLIENT_ID)
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .context("GQL request")?;
    let text = resp
        .body_mut()
        .with_config()
        .limit(net::MAX_BODY)
        .read_to_string()
        .context("GQL body")?;
    let v: Value = serde_json::from_str(&text).context("GQL JSON")?;
    if let Some(errors) = v.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        let msg = errors
            .iter()
            .filter_map(|e| e.get("message").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("; ");
        if v.get("data").is_none_or(Value::is_null) {
            bail!("GQL error: {msg}");
        }
        log::warn!("GQL partial error: {msg}");
    }
    v.get("data")
        .cloned()
        .ok_or_else(|| anyhow!("GQL: no data"))
}

const CHANNELS_QUERY: &str = "query Channels($logins: [String!]) { users(logins: $logins) { \
    id login displayName profileImageURL(width: 70) \
    stream { title viewersCount createdAt game { displayName } previewImageURL(width: 320, height: 180) } } }";

/// Fetch info for up to 100 logins in one request. Unknown logins are skipped.
pub fn channels(logins: &[String]) -> Result<Vec<ChannelInfo>> {
    let mut out = Vec::with_capacity(logins.len());
    for chunk in logins.chunks(100) {
        let data = query(CHANNELS_QUERY, json!({ "logins": chunk }))?;
        out.extend(parse_channels(&data)?);
    }
    Ok(out)
}

pub fn channel(login: &str) -> Result<Option<ChannelInfo>> {
    Ok(channels(&[login.to_string()])?.into_iter().next())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawUser {
    id: String,
    login: String,
    display_name: Option<String>,
    #[serde(rename = "profileImageURL")]
    profile_image_url: Option<String>,
    stream: Option<RawStream>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStream {
    title: Option<String>,
    viewers_count: Option<u64>,
    created_at: Option<String>,
    game: Option<RawGame>,
    #[serde(rename = "previewImageURL")]
    preview_image_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGame {
    display_name: Option<String>,
}

pub(crate) fn parse_channels(data: &Value) -> Result<Vec<ChannelInfo>> {
    let users = data.get("users").cloned().unwrap_or(Value::Null);
    let users: Vec<Option<RawUser>> = serde_json::from_value(users).context("users")?;
    Ok(users
        .into_iter()
        .flatten()
        .map(|u| ChannelInfo {
            display_name: u.display_name.unwrap_or_else(|| u.login.clone()),
            id: u.id,
            login: u.login,
            avatar_url: u.profile_image_url.unwrap_or_default(),
            stream: u.stream.map(|s| StreamInfo {
                title: s.title.unwrap_or_default(),
                game: s.game.and_then(|g| g.display_name).unwrap_or_default(),
                viewers: s.viewers_count.unwrap_or(0),
                started_at: s.created_at.unwrap_or_default(),
                preview_url: s.preview_image_url.unwrap_or_default(),
            }),
        })
        .collect())
}

const OFFLINE_IMAGE_QUERY: &str =
    "query Offline($login: String!) { user(login: $login) { offlineImageURL } }";

/// The channel's offline banner (shown by Twitch when the channel is not live), if it has one.
pub fn offline_image(login: &str) -> Result<Option<String>> {
    let data = query(OFFLINE_IMAGE_QUERY, json!({ "login": login }))?;
    Ok(data
        .pointer("/user/offlineImageURL")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .map(str::to_string))
}

const TOP_QUERY: &str = "query Top($n: Int) { streams(first: $n) { edges { node { \
    title viewersCount createdAt game { displayName } previewImageURL(width: 320, height: 180) \
    broadcaster { id login displayName profileImageURL(width: 70) } } } } }";

/// Most-watched live channels right now (for the discovery row on the home screen).
pub fn top_streams(n: u32) -> Result<Vec<ChannelInfo>> {
    let data = query(TOP_QUERY, json!({ "n": n.min(100) }))?;
    Ok(parse_top(&data))
}

pub(crate) fn parse_top(data: &Value) -> Vec<ChannelInfo> {
    let edges = data.pointer("/streams/edges").and_then(Value::as_array);
    let s = |v: &Value, p: &str| {
        v.pointer(p)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    edges
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let n = e.get("node")?;
            let login = s(n, "/broadcaster/login");
            if login.is_empty() {
                return None;
            }
            let display = s(n, "/broadcaster/displayName");
            Some(ChannelInfo {
                id: s(n, "/broadcaster/id"),
                display_name: if display.is_empty() {
                    login.clone()
                } else {
                    display
                },
                login,
                avatar_url: s(n, "/broadcaster/profileImageURL"),
                stream: Some(StreamInfo {
                    title: s(n, "/title"),
                    game: s(n, "/game/displayName"),
                    viewers: n.get("viewersCount").and_then(Value::as_u64).unwrap_or(0),
                    started_at: s(n, "/createdAt"),
                    preview_url: s(n, "/previewImageURL"),
                }),
            })
        })
        .collect()
}

const TOKEN_QUERY: &str = "query PlaybackAccessToken($login: String!) { \
    streamPlaybackAccessToken(channelName: $login, \
    params: { platform: \"web\", playerBackend: \"mediaplayer\", playerType: \"site\" }) \
    { value signature } }";

pub fn playback_token(login: &str) -> Result<PlaybackToken> {
    let data = query(TOKEN_QUERY, json!({ "login": login }))?;
    let t = data
        .get("streamPlaybackAccessToken")
        .filter(|v| !v.is_null())
        .ok_or_else(|| anyhow!("no playback token (channel offline or does not exist)"))?;
    let value = t.get("value").and_then(Value::as_str).unwrap_or_default();
    let signature = t
        .get("signature")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if value.is_empty() || signature.is_empty() {
        bail!("empty playback token");
    }
    Ok(PlaybackToken {
        value: value.to_string(),
        signature: signature.to_string(),
    })
}

const GLOBAL_BADGES_QUERY: &str = "{ badges { setID version title imageURL(size: NORMAL) } }";
const CHANNEL_BADGES_QUERY: &str = "query Badges($login: String!) { user(login: $login) { \
    broadcastBadges { setID version title imageURL(size: NORMAL) } } }";

pub fn global_badges() -> Result<Vec<Badge>> {
    let data = query(GLOBAL_BADGES_QUERY, json!({}))?;
    Ok(parse_badges(data.get("badges")))
}

pub fn channel_badges(login: &str) -> Result<Vec<Badge>> {
    let data = query(CHANNEL_BADGES_QUERY, json!({ "login": login }))?;
    Ok(parse_badges(
        data.get("user").and_then(|u| u.get("broadcastBadges")),
    ))
}

pub(crate) fn parse_badges(v: Option<&Value>) -> Vec<Badge> {
    let Some(arr) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|b| {
            let s = |k: &str| b.get(k).and_then(Value::as_str).map(str::to_string);
            Some(Badge {
                set_id: s("setID")?,
                version: s("version")?,
                url: s("imageURL")?,
                title: s("title").unwrap_or_default(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_live_and_offline_and_missing() {
        let data = json!({ "users": [
            { "id": "1", "login": "alice", "displayName": "Alice", "profileImageURL": "a.png",
              "stream": { "title": "hi", "viewersCount": 42, "createdAt": "2026-01-01T00:00:00Z",
                          "game": { "displayName": "Chess" }, "previewImageURL": "p.jpg" } },
            { "id": "2", "login": "bob", "displayName": null, "profileImageURL": null, "stream": null },
            null
        ]});
        let v = parse_channels(&data).unwrap();
        assert_eq!(v.len(), 2);
        assert!(v[0].is_live());
        let s = v[0].stream.as_ref().unwrap();
        assert_eq!(
            (s.viewers, s.game.as_str(), s.title.as_str()),
            (42, "Chess", "hi")
        );
        assert_eq!(
            (v[0].avatar_url.as_str(), s.preview_url.as_str()),
            ("a.png", "p.jpg")
        );
        assert!(!v[1].is_live());
        assert_eq!(v[1].display_name, "bob");
    }

    #[test]
    fn parses_top() {
        let data = json!({ "streams": { "edges": [
            { "node": { "title": "t", "viewersCount": 7, "game": null, "previewImageURL": "p",
                        "broadcaster": { "id": "9", "login": "carol", "displayName": "Carol", "profileImageURL": "a" } } },
            { "node": { "broadcaster": null } }
        ]}});
        let v = parse_top(&data);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].login, "carol");
        assert_eq!(v[0].stream.as_ref().unwrap().viewers, 7);
    }

    #[test]
    fn parses_badges() {
        let v = json!([{ "setID": "moderator", "version": "1", "title": "Moderator", "imageURL": "m.png" },
                       { "setID": "broken" }]);
        let b = parse_badges(Some(&v));
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].set_id, "moderator");
    }
}
