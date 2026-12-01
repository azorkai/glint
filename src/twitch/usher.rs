//! usher multivariant HLS playlist: URL building and parsing.

use anyhow::{Result, bail};

use super::gql::{self, PlaybackToken};
use crate::net;

#[derive(Debug, Clone, PartialEq)]
pub struct Quality {
    /// e.g. `1080p60`, `720p60`, `audio_only`. The first entry of a playlist is the source.
    pub name: String,
    pub url: String,
    pub bandwidth: u64,
    pub resolution: Option<(u32, u32)>,
    pub fps: Option<f32>,
    pub codecs: String,
}

impl Quality {
    pub fn is_audio_only(&self) -> bool {
        self.name == "audio_only"
    }
}

pub fn usher_url(login: &str, token: &PlaybackToken) -> String {
    let p: u32 = rand::random_range(100_000..10_000_000);
    let mut url = format!("https://usher.ttvnw.net/api/channel/hls/{login}.m3u8?");
    let params = [
        ("allow_source", "true"),
        ("allow_audio_only", "true"),
        ("fast_bread", "true"),
        ("playlist_include_framerate", "true"),
        ("supported_codecs", "h264"),
        ("p", &p.to_string()),
        ("sig", &token.signature),
        ("token", &token.value),
    ];
    for (i, (k, v)) in params.iter().enumerate() {
        if i > 0 {
            url.push('&');
        }
        url.push_str(k);
        url.push('=');
        url.push_str(&percent_encode(v));
    }
    url
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3 / 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Token -> usher -> parsed qualities, best first.
pub fn resolve(login: &str) -> Result<Vec<Quality>> {
    let token = gql::playback_token(login)?;
    let text = net::get_text(&usher_url(login, &token))?;
    let q = parse_master(&text);
    if q.is_empty() {
        bail!("usher returned no variants");
    }
    Ok(q)
}

/// Parse a multivariant playlist. Names come from `#EXT-X-MEDIA NAME=` (matched via the
/// `VIDEO=` group id), falling back to the group id or `<height>p`.
pub fn parse_master(text: &str) -> Vec<Quality> {
    let mut names: Vec<(String, String)> = Vec::new(); // (group id, name)
    let mut out = Vec::new();
    let mut pending: Option<Quality> = None;
    for line in text.lines().map(str::trim) {
        if let Some(attrs) = line.strip_prefix("#EXT-X-MEDIA:") {
            let a = attributes(attrs);
            if let (Some(g), Some(n)) = (get(&a, "GROUP-ID"), get(&a, "NAME")) {
                names.push((g.to_string(), n.to_string()));
            }
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let a = attributes(attrs);
            let group = get(&a, "VIDEO").unwrap_or_default().to_string();
            let resolution = get(&a, "RESOLUTION").and_then(|r| {
                let (w, h) = r.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            });
            let name = names
                .iter()
                .rev()
                .find(|(g, _)| *g == group)
                .map(|(_, n)| n.clone())
                .or_else(|| (!group.is_empty()).then(|| group.clone()))
                .or_else(|| resolution.map(|(_, h)| format!("{h}p")))
                .unwrap_or_else(|| "unknown".into());
            pending = Some(Quality {
                name,
                url: String::new(),
                bandwidth: get(&a, "BANDWIDTH")
                    .and_then(|b| b.parse().ok())
                    .unwrap_or(0),
                resolution,
                fps: get(&a, "FRAME-RATE").and_then(|f| f.parse().ok()),
                codecs: get(&a, "CODECS").unwrap_or_default().to_string(),
            });
        } else if !line.is_empty()
            && !line.starts_with('#')
            && let Some(mut q) = pending.take()
        {
            q.url = line.to_string();
            out.push(q);
        }
    }
    out
}

/// Split an HLS attribute list (`A=1,B="x,y",C=z`) into pairs; quotes removed.
fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut key = String::new();
    let mut val = String::new();
    let mut in_key = true;
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '=' if in_key => in_key = false,
            '"' if !in_key => quoted = !quoted,
            ',' if !quoted => {
                out.push((std::mem::take(&mut key), std::mem::take(&mut val)));
                in_key = true;
            }
            _ if in_key => key.push(c),
            _ => val.push(c),
        }
    }
    if !key.is_empty() {
        out.push((key, val));
    }
    out
}

fn get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = "#EXTM3U
#EXT-X-TWITCH-INFO:NODE=\"x\",CLUSTER=\"y\"
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID=\"chunked\",NAME=\"1080p60 (source)\",AUTOSELECT=YES,DEFAULT=YES
#EXT-X-STREAM-INF:BANDWIDTH=8042999,RESOLUTION=1920x1080,CODECS=\"avc1.4D401F,mp4a.40.2\",VIDEO=\"chunked\",FRAME-RATE=60.000
https://example.invalid/v1/playlist/source.m3u8
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID=\"720p60\",NAME=\"720p60\",AUTOSELECT=YES,DEFAULT=YES
#EXT-X-STREAM-INF:BANDWIDTH=3322199,RESOLUTION=1280x720,CODECS=\"avc1.4D401F,mp4a.40.2\",VIDEO=\"720p60\",FRAME-RATE=60.000
https://example.invalid/v1/playlist/720.m3u8
#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID=\"audio_only\",NAME=\"audio_only\",AUTOSELECT=NO,DEFAULT=NO
#EXT-X-STREAM-INF:BANDWIDTH=160000,CODECS=\"mp4a.40.2\",VIDEO=\"audio_only\"
https://example.invalid/v1/playlist/audio.m3u8
";

    #[test]
    fn parses_variants() {
        let q = parse_master(MASTER);
        assert_eq!(q.len(), 3);
        assert_eq!(q[0].name, "1080p60 (source)");
        assert_eq!(q[0].resolution, Some((1920, 1080)));
        assert_eq!(q[0].fps, Some(60.0));
        assert_eq!(q[0].codecs, "avc1.4D401F,mp4a.40.2");
        assert_eq!(q[1].url, "https://example.invalid/v1/playlist/720.m3u8");
        assert!(q[2].is_audio_only());
        assert_eq!(q[2].resolution, None);
    }

    #[test]
    fn encodes_token() {
        let t = PlaybackToken {
            value: "{\"a\":1}".into(),
            signature: "abc".into(),
        };
        let u = usher_url("foo", &t);
        assert!(u.starts_with("https://usher.ttvnw.net/api/channel/hls/foo.m3u8?"));
        assert!(u.contains("token=%7B%22a%22%3A1%7D"));
        assert!(u.contains("sig=abc"));
    }
}
