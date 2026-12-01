//! Planned: sign-in with the OAuth 2.0 device authorization grant.
//!
//! Nothing here is wired into the app yet. The MVP works fully anonymously. This module
//! fixes the shape of the next stage so the rest of the code does not have to change:
//!
//! 1. The user registers nothing: glint ships its own public client id (to be created by the
//!    project owner on the developer console; device-code flow needs no client secret).
//! 2. `POST https://id.twitch.tv/oauth2/device` with `client_id` and scopes
//!    (`user:read:follows`, later `chat:read chat:edit`) returns a `user_code` and
//!    `verification_uri`. The app shows both; the user approves in any browser.
//! 3. The app polls `POST https://id.twitch.tv/oauth2/token` with
//!    `grant_type=urn:ietf:params:oauth:grant-type:device_code` until it gets tokens.
//! 4. Tokens are stored in the OS keychain (not in `config.json`).
//! 5. `GET https://api.twitch.tv/helix/channels/followed?user_id=...` imports follows into
//!    [`crate::store::Config`] with [`crate::store::FollowSource::Twitch`]; manual follows stay.
//! 6. With a token, chat can log in with the user's nick instead of `justinfan` and send messages.

use serde::{Deserialize, Serialize};

/// Response of the device authorization request (step 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// Tokens after approval (step 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    pub scope: Vec<String>,
}

/// Session state the UI will show. Only `Anonymous` exists in the MVP.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Session {
    #[default]
    Anonymous,
    /// Waiting for the user to approve `user_code` at `verification_uri`.
    Pending(DeviceCode),
    SignedIn {
        login: String,
    },
}

/// Scopes the next stage will request.
pub const SCOPES: &[&str] = &["user:read:follows"];
