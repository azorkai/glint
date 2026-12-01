//! Anonymous access to public live-stream metadata and HLS playback.
//!
//! The flow is the same one streamlink's open-source plugin uses:
//! 1. GQL (`gql.twitch.tv`) with the public web client id for channel info.
//! 2. GQL `streamPlaybackAccessToken` -> `{ value, signature }`.
//! 3. usher (`usher.ttvnw.net`) multivariant HLS playlist -> one media playlist per quality.

pub mod gql;
pub mod usher;

pub use gql::{Badge, ChannelInfo, StreamInfo};
pub use usher::Quality;

/// Normalize user input (`https://www.twitch.tv/Foo`, `@foo`, ` foo `) to a login (`foo`).
/// Returns `None` if the result is not a plausible login (4-25 chars of `[a-z0-9_]`;
/// we accept 1-25 because some legacy logins are shorter).
pub fn normalize_login(input: &str) -> Option<String> {
    let mut s = input.trim();
    for prefix in ["https://", "http://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
        }
    }
    for prefix in ["www.", "m.", "twitch.tv/", "@"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
        }
    }
    if let Some(rest) = s.strip_prefix("twitch.tv/") {
        s = rest;
    }
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let login = s.to_ascii_lowercase();
    let ok = (1..=25).contains(&login.len())
        && login
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    ok.then_some(login)
}

#[cfg(test)]
mod tests {
    use super::normalize_login;

    #[test]
    fn logins() {
        assert_eq!(normalize_login(" Foo_Bar "), Some("foo_bar".into()));
        assert_eq!(
            normalize_login("https://www.twitch.tv/xQc"),
            Some("xqc".into())
        );
        assert_eq!(
            normalize_login("twitch.tv/shroud/videos"),
            Some("shroud".into())
        );
        assert_eq!(normalize_login("@pokimane"), Some("pokimane".into()));
        assert_eq!(normalize_login("not a login"), None);
        assert_eq!(normalize_login(""), None);
    }
}
