//! Emote sets from Twitch (via IRC tags), 7TV, BTTV and FFZ public APIs.

use std::collections::HashMap;

use serde_json::Value;

use crate::net;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    Twitch,
    SevenTv,
    Bttv,
    Ffz,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EmoteRef {
    pub name: String,
    pub provider: Provider,
    /// URL of the smallest (1x) static-or-animated image.
    pub url: String,
    /// 7TV zero-width / overlay emote.
    pub zero_width: bool,
}

/// Name -> emote. Later inserts win (channel sets override global sets).
#[derive(Debug, Clone, Default)]
pub struct EmoteSet {
    pub map: HashMap<String, EmoteRef>,
}

impl EmoteSet {
    pub fn get(&self, name: &str) -> Option<&EmoteRef> {
        self.map.get(name)
    }
    pub fn extend(&mut self, other: EmoteSet) {
        self.map.extend(other.map);
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// URL for a Twitch emote id at 1x, dark theme.
pub fn twitch_emote_url(id: &str) -> String {
    format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/1.0")
}

fn insert(set: &mut EmoteSet, name: &str, provider: Provider, url: String, zero_width: bool) {
    if name.is_empty() || url.is_empty() {
        return;
    }
    set.map.insert(
        name.to_string(),
        EmoteRef {
            name: name.to_string(),
            provider,
            url,
            zero_width,
        },
    );
}

/// Prefix protocol-relative URLs (`//cdn...`) with `https:`.
fn absolute_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        url.to_string()
    }
}

// ---------------------------------------------------------------------------
// Parsers (pure; fed with JSON so they can be tested without a network)
// ---------------------------------------------------------------------------

/// 7TV: `{"emotes":[...]}` (global set) or `{"emote_set":{"emotes":[...]}}` (user lookup).
/// Each item: `{"name", "flags", "data": {"host": {"url": "//cdn.7tv.app/emote/ID"}}}`.
/// The set-level `flags` bit 0 marks a zero-width emote.
pub fn parse_7tv(v: &Value) -> EmoteSet {
    let mut set = EmoteSet::default();
    let list = v
        .pointer("/emote_set/emotes")
        .or_else(|| v.get("emotes"))
        .and_then(Value::as_array);
    for item in list.into_iter().flatten() {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(host) = item.pointer("/data/host/url").and_then(Value::as_str) else {
            continue;
        };
        let zero_width = item.get("flags").and_then(Value::as_u64).unwrap_or(0) & 1 == 1;
        let url = format!("{}/1x.webp", absolute_url(host).trim_end_matches('/'));
        insert(&mut set, name, Provider::SevenTv, url, zero_width);
    }
    set
}

/// BTTV zero-width overlay emotes (the public API does not flag them).
const BTTV_ZERO_WIDTH: &[&str] = &[
    "SoSnowy",
    "IceCold",
    "SantaHat",
    "TopHat",
    "ReinDeer",
    "CandyCane",
    "cvMask",
    "cvHazmat",
];

/// BTTV: global is an array `[{"id","code"}]`; a channel is
/// `{"channelEmotes":[...],"sharedEmotes":[...]}`.
pub fn parse_bttv(v: &Value) -> EmoteSet {
    let mut set = EmoteSet::default();
    let mut add = |list: &Value| {
        for item in list.as_array().into_iter().flatten() {
            let (Some(id), Some(code)) = (
                item.get("id").and_then(Value::as_str),
                item.get("code").and_then(Value::as_str),
            ) else {
                continue;
            };
            let url = format!("https://cdn.betterttv.net/emote/{id}/1x");
            insert(
                &mut set,
                code,
                Provider::Bttv,
                url,
                BTTV_ZERO_WIDTH.contains(&code),
            );
        }
    };
    if v.is_array() {
        add(v);
    } else {
        for key in ["channelEmotes", "sharedEmotes"] {
            if let Some(list) = v.get(key) {
                add(list);
            }
        }
    }
    set
}

/// FFZ sets: every `sets[<id>].emoticons[]` whose id is in `ids` (`None` = all sets).
fn parse_ffz_sets(v: &Value, ids: Option<&[String]>) -> EmoteSet {
    let mut set = EmoteSet::default();
    let Some(sets) = v.get("sets").and_then(Value::as_object) else {
        return set;
    };
    for (id, s) in sets {
        if ids.is_some_and(|ids| !ids.contains(id)) {
            continue;
        }
        for e in s
            .get("emoticons")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = e.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(url) = e.pointer("/urls/1").and_then(Value::as_str) else {
                continue;
            };
            insert(&mut set, name, Provider::Ffz, absolute_url(url), false);
        }
    }
    set
}

/// FFZ global: only the sets listed in `default_sets`.
pub fn parse_ffz_global(v: &Value) -> EmoteSet {
    let ids: Vec<String> = v
        .get("default_sets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| {
            x.as_u64()
                .map(|n| n.to_string())
                .or_else(|| x.as_str().map(str::to_string))
        })
        .collect();
    parse_ffz_sets(v, Some(&ids))
}

/// FFZ room: every set in the response (normally just the room's own set).
pub fn parse_ffz_room(v: &Value) -> EmoteSet {
    parse_ffz_sets(v, None)
}

// ---------------------------------------------------------------------------
// Fetching
// ---------------------------------------------------------------------------

fn fetch_json(provider: &str, url: &str) -> Option<Value> {
    match net::get_json::<Value>(url) {
        Ok(v) => Some(v),
        Err(e) => {
            let msg = format!("{e:#}");
            if msg.contains("status: 404") {
                // The channel simply has no emotes on this provider.
                log::debug!("emotes: {provider}: none for this channel");
            } else {
                log::warn!("emotes: {provider} request failed: {msg}");
            }
            None
        }
    }
}

/// Fetch the three providers concurrently and merge them: FFZ < BTTV < 7TV.
fn fetch_all(urls: [&str; 3], parse: [fn(&Value) -> EmoteSet; 3]) -> EmoteSet {
    let names = ["7TV", "BTTV", "FFZ"];
    let mut results: [EmoteSet; 3] = Default::default();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..3)
            .map(|i| {
                let url = urls[i];
                let name = names[i];
                let parse = parse[i];
                scope.spawn(move || fetch_json(name, url).map(|v| parse(&v)).unwrap_or_default())
            })
            .collect();
        for (i, h) in handles.into_iter().enumerate() {
            match h.join() {
                Ok(set) => results[i] = set,
                Err(_) => log::warn!("emotes: {} fetch thread panicked", names[i]),
            }
        }
    });
    let [seven, bttv, ffz] = results;
    let mut merged = EmoteSet::default();
    merged.extend(ffz);
    merged.extend(bttv);
    merged.extend(seven);
    merged
}

/// Global 7TV + BTTV + FFZ emotes. Failures of a single provider are logged and skipped.
pub fn fetch_global() -> EmoteSet {
    fetch_all(
        [
            "https://7tv.io/v3/emote-sets/global",
            "https://api.betterttv.net/3/cached/emotes/global",
            "https://api.frankerfacez.com/v1/set/global",
        ],
        [parse_7tv, parse_bttv, parse_ffz_global],
    )
}

/// Channel 7TV + BTTV + FFZ emotes for a Twitch user id. Failures are logged and skipped.
pub fn fetch_channel(twitch_user_id: &str) -> EmoteSet {
    let id = twitch_user_id.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        log::warn!("emotes: invalid twitch user id {twitch_user_id:?}");
        return EmoteSet::default();
    }
    let seven = format!("https://7tv.io/v3/users/twitch/{id}");
    let bttv = format!("https://api.betterttv.net/3/cached/users/twitch/{id}");
    let ffz = format!("https://api.frankerfacez.com/v1/room/id/{id}");
    fetch_all(
        [&seven, &bttv, &ffz],
        [parse_7tv, parse_bttv, parse_ffz_room],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn seven_tv_global_and_channel_shapes() {
        let global = json!({"emotes": [
            {"id": "a", "name": "OMEGALUL", "flags": 0,
             "data": {"host": {"url": "//cdn.7tv.app/emote/01AAA", "files": []}}},
            {"id": "b", "name": "cvHazmat", "flags": 1,
             "data": {"host": {"url": "//cdn.7tv.app/emote/01BBB"}}},
            {"id": "c", "flags": 0, "data": {"host": {"url": "//x"}}},
        ]});
        let s = parse_7tv(&global);
        assert_eq!(s.len(), 2);
        let e = s.get("OMEGALUL").unwrap();
        assert_eq!(e.url, "https://cdn.7tv.app/emote/01AAA/1x.webp");
        assert_eq!(e.provider, Provider::SevenTv);
        assert!(!e.zero_width);
        assert!(s.get("cvHazmat").unwrap().zero_width);

        let channel = json!({"emote_set": {"emotes": [
            {"name": "Mine", "flags": 3, "data": {"host": {"url": "https://cdn.7tv.app/emote/01CCC/"}}}
        ]}});
        let s = parse_7tv(&channel);
        assert_eq!(
            s.get("Mine").unwrap().url,
            "https://cdn.7tv.app/emote/01CCC/1x.webp"
        );
        assert!(s.get("Mine").unwrap().zero_width);
        assert!(parse_7tv(&json!({"emote_set": null})).is_empty());
    }

    #[test]
    fn bttv_global_array_and_channel_object() {
        let global = json!([
            {"id": "54fa925e01e468494b85b54d", "code": "OhMyGoodness", "imageType": "png"},
            {"id": "5849c9a4f52be01a7ee5f79d", "code": "cvMask", "imageType": "png"},
            {"code": "NoId"}
        ]);
        let s = parse_bttv(&global);
        assert_eq!(s.len(), 2);
        let e = s.get("OhMyGoodness").unwrap();
        assert_eq!(
            e.url,
            "https://cdn.betterttv.net/emote/54fa925e01e468494b85b54d/1x"
        );
        assert_eq!(e.provider, Provider::Bttv);
        assert!(!e.zero_width);
        assert!(s.get("cvMask").unwrap().zero_width);

        let channel = json!({
            "id": "x",
            "channelEmotes": [{"id": "c1", "code": "ChanOne"}],
            "sharedEmotes": [{"id": "s1", "code": "SharedOne", "user": {"name": "z"}}]
        });
        let s = parse_bttv(&channel);
        assert_eq!(s.len(), 2);
        assert!(s.get("ChanOne").is_some() && s.get("SharedOne").is_some());
    }

    #[test]
    fn ffz_global_only_default_sets() {
        let v = json!({
            "default_sets": [3],
            "sets": {
                "3": {"emoticons": [
                    {"name": "ZrehplaR", "urls": {"1": "//cdn.frankerfacez.com/emote/1/1", "2": "//x/2"}},
                    {"name": "NoUrl", "urls": {}}
                ]},
                "4330": {"emoticons": [{"name": "Ignored", "urls": {"1": "//cdn/ign/1"}}]}
            }
        });
        let s = parse_ffz_global(&v);
        assert_eq!(s.len(), 1);
        let e = s.get("ZrehplaR").unwrap();
        assert_eq!(e.url, "https://cdn.frankerfacez.com/emote/1/1");
        assert_eq!(e.provider, Provider::Ffz);
    }

    #[test]
    fn ffz_room_takes_all_sets_and_keeps_absolute_urls() {
        let v = json!({
            "room": {"set": 77},
            "sets": {"77": {"emoticons": [
                {"name": "RoomEmote", "urls": {"1": "https://cdn.frankerfacez.com/emote/9/1"}}
            ]}}
        });
        let s = parse_ffz_room(&v);
        assert_eq!(
            s.get("RoomEmote").unwrap().url,
            "https://cdn.frankerfacez.com/emote/9/1"
        );
    }

    #[test]
    fn garbage_json_gives_empty_sets() {
        for v in [json!(null), json!({}), json!("x"), json!([1, 2])] {
            assert!(parse_7tv(&v).is_empty());
            assert!(parse_ffz_global(&v).is_empty());
            assert!(parse_ffz_room(&v).is_empty());
        }
        assert!(parse_bttv(&json!(null)).is_empty());
    }

    #[test]
    fn merge_order_later_wins() {
        let mut ffz = EmoteSet::default();
        let mut seven = EmoteSet::default();
        insert(&mut ffz, "Same", Provider::Ffz, "u1".into(), false);
        insert(&mut seven, "Same", Provider::SevenTv, "u2".into(), false);
        let mut merged = EmoteSet::default();
        merged.extend(ffz);
        merged.extend(seven);
        assert_eq!(merged.get("Same").unwrap().provider, Provider::SevenTv);
    }

    #[test]
    fn invalid_channel_id_does_not_hit_network() {
        assert!(fetch_channel("../evil").is_empty());
        assert!(fetch_channel("").is_empty());
    }

    #[test]
    #[ignore = "network"]
    fn live_fetch_counts() {
        let g = fetch_global();
        let by = |set: &EmoteSet, p: Provider| set.map.values().filter(|e| e.provider == p).count();
        println!(
            "global: total={} 7tv={} bttv={} ffz={}",
            g.len(),
            by(&g, Provider::SevenTv),
            by(&g, Provider::Bttv),
            by(&g, Provider::Ffz)
        );
        let id = std::env::var("GLINT_TEST_USER_ID").unwrap_or_else(|_| "71092938".into());
        let c = fetch_channel(&id);
        println!(
            "channel {id}: total={} 7tv={} bttv={} ffz={}",
            c.len(),
            by(&c, Provider::SevenTv),
            by(&c, Provider::Bttv),
            by(&c, Provider::Ffz)
        );
        assert!(by(&g, Provider::SevenTv) > 0);
        assert!(by(&g, Provider::Bttv) > 0);
        assert!(by(&g, Provider::Ffz) > 0);
        assert!(!c.is_empty());
    }
}
