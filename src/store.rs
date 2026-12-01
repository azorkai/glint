//! Locally saved state: follow list and player settings, one small JSON file.
//!
//! Location: the OS config dir (`%APPDATA%\glint\config.json`, `~/.config/glint/config.json`,
//! `~/Library/Application Support/glint/config.json`). Override with `GLINT_CONFIG_DIR`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where a followed channel came from. `Twitch` entries are imported from the signed-in
/// account (see [`crate::auth`]) and replaced on every sync; they are dropped on sign-out.
/// A channel followed both ways stays `Manual`, so it survives signing out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FollowSource {
    #[default]
    Manual,
    Twitch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Follow {
    pub login: String,
    #[serde(default)]
    pub source: FollowSource,
    /// Display name as Twitch reported it (imported follows), for the offline list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub volume: f64,
    pub muted: bool,
    pub low_latency: bool,
    /// Preferred quality name prefix (`1080p`, `720p`, `480p`, ...); `None` = source.
    pub quality: Option<String>,
    pub hwdec: String,
    pub chat_width: f32,
    pub show_chat: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 60.0,
            muted: false,
            low_latency: true,
            quality: None,
            hwdec: "auto-safe".into(),
            chat_width: 340.0,
            show_chat: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub follows: Vec<Follow>,
    pub settings: Settings,
}

impl Config {
    /// Adds a manual follow; returns false if it already exists.
    pub fn follow(&mut self, login: &str) -> bool {
        if self.is_following(login) {
            return false;
        }
        self.follows.push(Follow {
            login: login.to_string(),
            source: FollowSource::Manual,
            display_name: None,
        });
        true
    }

    /// Replace the imported follows with `list` (`(login, display_name)`), keeping manual ones.
    /// Returns true if anything changed.
    pub fn set_twitch_follows(&mut self, list: &[(String, String)]) -> bool {
        let before = self.follows.clone();
        let wanted: std::collections::HashSet<&str> =
            list.iter().map(|(l, _)| l.as_str()).collect();
        self.follows
            .retain(|f| f.source == FollowSource::Manual || wanted.contains(f.login.as_str()));
        for (login, name) in list {
            match self.follows.iter_mut().find(|f| &f.login == login) {
                Some(f) => {
                    if f.source == FollowSource::Twitch || f.display_name.is_some() {
                        f.display_name = Some(name.clone());
                    }
                }
                None => self.follows.push(Follow {
                    login: login.clone(),
                    source: FollowSource::Twitch,
                    display_name: Some(name.clone()),
                }),
            }
        }
        self.follows != before
    }

    /// Drop everything imported from Twitch (sign-out).
    pub fn clear_twitch_follows(&mut self) {
        self.follows.retain(|f| f.source == FollowSource::Manual);
    }

    /// Followed only through the Twitch account (glint cannot unfollow it).
    pub fn is_twitch_follow(&self, login: &str) -> bool {
        self.follows
            .iter()
            .any(|f| f.login == login && f.source == FollowSource::Twitch)
    }

    pub fn display_name(&self, login: &str) -> Option<&str> {
        self.follows
            .iter()
            .find(|f| f.login == login)
            .and_then(|f| f.display_name.as_deref())
    }

    pub fn manual_logins(&self) -> Vec<String> {
        self.follows
            .iter()
            .filter(|f| f.source == FollowSource::Manual)
            .map(|f| f.login.clone())
            .collect()
    }

    pub fn unfollow(&mut self, login: &str) {
        self.follows.retain(|f| f.login != login);
    }

    pub fn is_following(&self, login: &str) -> bool {
        self.follows.iter().any(|f| f.login == login)
    }

    pub fn logins(&self) -> Vec<String> {
        self.follows.iter().map(|f| f.login.clone()).collect()
    }
}

pub fn config_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("GLINT_CONFIG_DIR") {
        return Some(PathBuf::from(p));
    }
    directories::ProjectDirs::from("", "", "glint").map(|d| d.config_dir().to_path_buf())
}

pub fn config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.json"))
}

pub fn load_from(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            log::warn!("config {} is invalid ({e}); starting fresh", path.display());
            Config::default()
        }),
        Err(_) => Config::default(),
    }
}

/// Atomic-ish save: write a temp file next to it, then rename.
pub fn save_to(path: &Path, cfg: &Config) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

pub fn load() -> Config {
    config_path().map(|p| load_from(&p)).unwrap_or_default()
}

pub fn save(cfg: &Config) {
    if let Some(p) = config_path()
        && let Err(e) = save_to(&p, cfg)
    {
        log::warn!("could not save config to {}: {e}", p.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_dedupe() {
        let dir = std::env::temp_dir().join(format!("glint-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut c = Config::default();
        assert!(c.follow("alice"));
        assert!(!c.follow("alice"));
        assert!(c.follow("bob"));
        c.unfollow("alice");
        c.settings.volume = 33.0;
        save_to(&path, &c).unwrap();
        let back = load_from(&path);
        assert_eq!(back, c);
        assert_eq!(back.logins(), vec!["bob".to_string()]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn twitch_follows_merge_with_manual_ones() {
        let mut c = Config::default();
        c.follow("mine");
        c.follow("both");
        let list = |v: &[&str]| -> Vec<(String, String)> {
            v.iter()
                .map(|l| (l.to_string(), l.to_uppercase()))
                .collect()
        };
        assert!(c.set_twitch_follows(&list(&["both", "tw1", "tw2"])));
        assert_eq!(c.logins(), vec!["mine", "both", "tw1", "tw2"]);
        assert!(!c.is_twitch_follow("both"), "manual wins");
        assert!(c.is_twitch_follow("tw1"));
        assert_eq!(c.display_name("tw1"), Some("TW1"));
        assert!(
            !c.set_twitch_follows(&list(&["both", "tw1", "tw2"])),
            "no change"
        );
        // Unfollowed on Twitch: gone after the next sync; manual entries stay.
        assert!(c.set_twitch_follows(&list(&["tw2"])));
        assert_eq!(c.logins(), vec!["mine", "both", "tw2"]);
        c.clear_twitch_follows();
        assert_eq!(c.logins(), vec!["mine", "both"]);
        assert_eq!(c.manual_logins(), vec!["mine", "both"]);
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("display_name"), "{json}");
    }

    #[test]
    fn tolerates_missing_fields() {
        let c: Config = serde_json::from_str(r#"{"follows":[{"login":"x"}]}"#).unwrap();
        assert_eq!(c.follows[0].source, FollowSource::Manual);
        assert_eq!(c.settings, Settings::default());
    }
}
