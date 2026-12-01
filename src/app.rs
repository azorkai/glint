//! Application state and background message plumbing. Views live in [`crate::ui`].

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::anyhow;

use crate::auth::helix::HelixUser;
use crate::auth::{self, Account, DeviceCode};
use crate::chat::tokenize::{Token, tokenize};
use crate::chat::{ChatAuth, ChatClient, ChatEvent, ChatMessage, RoomModes, UserState};
use crate::emotes::{self, EmoteRef, EmoteSet};
use crate::images::ImageCache;
use crate::player::{GetProcAddress, Player, PlayerOptions};
use crate::store::{self, Config};
use crate::twitch::{self, Badge, ChannelInfo, Quality};
use crate::{net, ui};

/// Max chat lines kept per channel. Older lines are dropped.
pub const MAX_CHAT_LINES: usize = 300;
const HOME_REFRESH: Duration = Duration::from_secs(60);
/// How often the Twitch follow list is re-imported while the home screen is open.
const FOLLOW_SYNC: Duration = Duration::from_secs(15 * 60);

/// How video frames reach the screen.
pub enum Video {
    /// The real app: OpenGL paint callback.
    Gl(GetProcAddress),
    /// Headless (tests, snapshots): mpv software renderer into an egui texture.
    Software,
    /// No video at all (UI-only tests).
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    Watch,
}

pub(crate) enum Msg {
    Follows(Result<Vec<ChannelInfo>, String>),
    Top(Result<Vec<ChannelInfo>, String>),
    WatchInfo {
        login: String,
        info: Result<Option<ChannelInfo>, String>,
    },
    Qualities {
        login: String,
        result: Result<Vec<Quality>, String>,
    },
    ChannelEmotes {
        login: String,
        set: EmoteSet,
    },
    ChannelBadges {
        login: String,
        badges: Vec<Badge>,
    },
    GlobalEmotes(EmoteSet),
    GlobalBadges(Vec<Badge>),
    Chat {
        login: String,
        ev: ChatEvent,
    },
    AuthRestored(Result<Option<Arc<Account>>, String>),
    SignInCode {
        attempt: u64,
        code: DeviceCode,
    },
    SignInFinished {
        attempt: u64,
        result: Result<(Arc<Account>, bool), String>,
    },
    Profile(Result<HelixUser, String>),
    OfflineImage {
        login: String,
        url: Option<String>,
    },
    TwitchFollows(Result<Vec<(String, String)>, String>),
    SessionExpired(String),
}

/// The sign-in dialog. `None` in [`Auth::dialog`] means closed.
#[derive(Debug, Clone)]
pub enum SignInDialog {
    /// Waiting for Twitch to hand out a code.
    Requesting,
    /// Showing the code until the user approves it in a browser.
    Code {
        code: DeviceCode,
        expires_at: Instant,
        copied: bool,
    },
    Failed(String),
}

/// Twitch account state.
#[derive(Default)]
pub struct Auth {
    pub account: Option<Arc<Account>>,
    pub profile: Option<HelixUser>,
    pub dialog: Option<SignInDialog>,
    /// Shown next to the sign-in button (e.g. "session ended").
    pub notice: Option<String>,
    /// Restoring the keychain session at startup.
    pub restoring: bool,
    validator: Option<auth::Validator>,
    cancel: Option<Arc<AtomicBool>>,
    attempt: u64,
    last_follow_sync: Option<Instant>,
}

impl Auth {
    pub fn signed_in(&self) -> bool {
        self.account.is_some()
    }

    /// Name for the top bar.
    pub fn display_name(&self) -> String {
        self.profile
            .as_ref()
            .map(|p| p.display_name.clone())
            .or_else(|| self.account.as_ref().and_then(|a| a.login()))
            .unwrap_or_default()
    }
}

#[derive(Default)]
pub struct Home {
    pub follows: HashMap<String, ChannelInfo>,
    pub top: Vec<ChannelInfo>,
    pub last_refresh: Option<Instant>,
    pub loading: bool,
    pub error: Option<String>,
}

pub struct ChatLine {
    pub msg: ChatMessage,
    pub tokens: Vec<Token>,
}

pub struct Watch {
    pub login: String,
    pub info: Option<ChannelInfo>,
    pub qualities: Vec<Quality>,
    pub quality: Option<usize>,
    pub resolving: bool,
    pub error: Option<String>,
    pub chat: Option<ChatClient>,
    pub chat_status: String,
    pub lines: VecDeque<ChatLine>,
    pub emotes: EmoteSet,
    /// `set/version` -> image url
    pub badges: HashMap<String, String>,
    pub messages_seen: u64,
    /// Set while the chat connection is logged in as the user.
    pub chat_login: Option<String>,
    /// Joined and room state known: messages can be sent.
    pub chat_ready: bool,
    pub room: RoomModes,
    /// Our USERSTATE in this room (badges decide slow-mode exemption).
    pub me: Option<UserState>,
    /// The chat box.
    pub draft: String,
    pub send_error: Option<String>,
    pub last_sent: Option<Instant>,
    /// The channel's offline banner (backdrop when it is not live).
    pub offline_image: Option<String>,
}

pub struct App {
    pub(crate) ctx: egui::Context,
    pub cfg: Config,
    cfg_path: Option<PathBuf>,
    pub images: ImageCache,
    pub(crate) tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub screen: Screen,
    pub home: Home,
    pub watch: Option<Watch>,
    pub(crate) video: Video,
    pub player: Option<Arc<Player>>,
    pub player_error: Option<String>,
    pub(crate) sw_texture: Option<egui::TextureHandle>,
    pub global_emotes: EmoteSet,
    /// `set/version` -> image url
    pub global_badges: HashMap<String, String>,
    pub search: String,
    pub auth: Auth,
    pub(crate) fullscreen: bool,
    /// False in offline UI tests: no fetches, no chat connections.
    pub(crate) network: bool,
    /// View state: backdrop textures, window chrome.
    pub(crate) look: ui::Look,
    /// `--gl-test`: open a channel, play, read back a frame, exit.
    pub gl_test: Option<crate::gltest::GlTest>,
}

impl App {
    /// `cfg_path = None` keeps everything in memory (tests).
    pub fn new(ctx: egui::Context, cfg: Config, cfg_path: Option<PathBuf>, video: Video) -> Self {
        let mut app = Self::new_offline(ctx, cfg, cfg_path, video);
        app.network = true;
        app.fetch_globals();
        app.restore_session();
        app.refresh_home();
        app
    }

    /// Like [`App::new`] but never touches the network (for deterministic UI tests).
    pub fn new_offline(
        ctx: egui::Context,
        cfg: Config,
        cfg_path: Option<PathBuf>,
        video: Video,
    ) -> Self {
        ui::theme::apply(&ctx);
        let (tx, rx) = channel();
        Self {
            images: ImageCache::new(ctx.clone(), 1500),
            ctx,
            cfg,
            cfg_path,
            tx,
            rx,
            screen: Screen::Home,
            home: Home::default(),
            watch: None,
            video,
            player: None,
            player_error: None,
            sw_texture: None,
            global_emotes: EmoteSet::default(),
            global_badges: HashMap::new(),
            search: String::new(),
            auth: Auth::default(),
            fullscreen: false,
            network: false,
            look: ui::Look::default(),
            gl_test: None,
        }
    }

    pub(crate) fn send_later(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        if !self.network {
            return;
        }
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        net::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    fn fetch_globals(&self) {
        self.send_later(|| Msg::GlobalEmotes(emotes::fetch_global()));
        self.send_later(|| {
            Msg::GlobalBadges(twitch::gql::global_badges().unwrap_or_else(|e| {
                log::warn!("global badges: {e:#}");
                Vec::new()
            }))
        });
    }

    pub fn save_config(&self) {
        if let Some(p) = &self.cfg_path
            && let Err(e) = store::save_to(p, &self.cfg)
        {
            log::warn!("save config: {e}");
        }
    }

    /// Live status of the follow list and the "Live now" row. Signed in, the live follows come
    /// from Helix (`/streams/followed`); manual follows that are not followed on Twitch, and
    /// everything when Helix fails, come from GQL as before.
    pub fn refresh_home(&mut self) {
        self.home.loading = true;
        self.home.last_refresh = Some(Instant::now());
        let logins = self.cfg.logins();
        let manual = self.cfg.manual_logins();
        match self.auth.account.clone() {
            Some(acc) => self.send_later(move || {
                Msg::Follows(follow_status(&acc, &logins, &manual).map_err(|e| format!("{e:#}")))
            }),
            None if !logins.is_empty() => self.send_later(move || {
                Msg::Follows(twitch::gql::channels(&logins).map_err(|e| format!("{e:#}")))
            }),
            None => {}
        }
        self.send_later(|| Msg::Top(twitch::gql::top_streams(24).map_err(|e| format!("{e:#}"))));
    }

    fn expiry_notifier(&self) -> impl Fn(String) + Send + Sync + 'static {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        move |reason| {
            let _ = tx.send(Msg::SessionExpired(reason));
            ctx.request_repaint();
        }
    }

    /// Startup: load the keychain session and validate it (refreshing if needed).
    fn restore_session(&mut self) {
        let cid = auth::client_id();
        self.auth.restoring = true;
        let notify = self.expiry_notifier();
        self.send_later(move || {
            let r = Account::restore(
                Arc::new(auth::http::UreqHttp),
                Arc::new(auth::keychain::KeyringStore::default()),
                &cid,
                notify,
            );
            Msg::AuthRestored(r.map(|o| o.map(Arc::new)).map_err(|e| format!("{e:#}")))
        });
    }

    /// Open the sign-in dialog and start the device flow on its own thread (it can wait for
    /// the user for up to the code's lifetime, so it does not take a pool worker).
    pub fn begin_sign_in(&mut self) {
        self.cancel_sign_in();
        let cid = auth::client_id();
        if !auth::is_configured(&cid) {
            self.auth.dialog = Some(SignInDialog::Failed(
                "Sign-in is not available in this build: it has no Twitch client id. \
                 Set GLINT_CLIENT_ID to the id of a Twitch application of type \"Public\"."
                    .into(),
            ));
            return;
        }
        self.auth.dialog = Some(SignInDialog::Requesting);
        self.auth.notice = None;
        if !self.network {
            return;
        }
        self.auth.attempt += 1;
        let attempt = self.auth.attempt;
        let cancel = Arc::new(AtomicBool::new(false));
        self.auth.cancel = Some(cancel.clone());
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let notify = self.expiry_notifier();
        let spawned = std::thread::Builder::new()
            .name("glint-signin".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let code_tx = tx.clone();
                let code_ctx = ctx.clone();
                let result = auth::sign_in(
                    Arc::new(auth::http::UreqHttp),
                    Arc::new(auth::keychain::KeyringStore::default()),
                    &cid,
                    &mut auth::oauth::RealClock::new(cancel),
                    move |code| {
                        let _ = code_tx.send(Msg::SignInCode { attempt, code });
                        code_ctx.request_repaint();
                    },
                    notify,
                );
                let result = match result {
                    Ok(auth::SignIn::Done { account, saved }) => Ok((account, saved)),
                    Ok(auth::SignIn::Expired) => {
                        Err("The code expired before it was approved. Get a new code.".into())
                    }
                    Ok(auth::SignIn::Denied) => Err("The sign-in was declined on Twitch.".into()),
                    Ok(auth::SignIn::Cancelled) => Err(String::new()),
                    Err(e) => Err(format!("{e:#}")),
                };
                let _ = tx.send(Msg::SignInFinished { attempt, result });
                ctx.request_repaint();
            });
        if let Err(e) = spawned {
            self.auth.dialog = Some(SignInDialog::Failed(format!("cannot start sign-in: {e}")));
        }
    }

    /// Close the dialog and stop polling.
    pub fn cancel_sign_in(&mut self) {
        if let Some(c) = self.auth.cancel.take() {
            c.store(true, Ordering::SeqCst);
        }
        self.auth.dialog = None;
    }

    fn on_signed_in(&mut self, account: Arc<Account>) {
        self.auth.validator = Some(auth::spawn_validator(account.clone()));
        self.auth.account = Some(account.clone());
        self.auth.profile = None;
        self.send_later(move || Msg::Profile(account.me().map_err(|e| e.to_string())));
        self.sync_twitch_follows();
        self.restart_chat();
        self.refresh_home();
    }

    /// Re-import the follow list from Twitch.
    pub fn sync_twitch_follows(&mut self) {
        let Some(acc) = self.auth.account.clone() else {
            return;
        };
        self.auth.last_follow_sync = Some(Instant::now());
        self.send_later(move || {
            Msg::TwitchFollows(
                acc.followed_channels()
                    .map(|v| {
                        v.into_iter()
                            .map(|c| (c.broadcaster_login, c.broadcaster_name))
                            .collect()
                    })
                    .map_err(|e| e.to_string()),
            )
        });
    }

    /// Sign out: forget the session (keychain entry deleted now), revoke the token in the
    /// background, drop imported follows, reconnect chat anonymously.
    pub fn sign_out(&mut self) {
        self.cancel_sign_in();
        if let Some(acc) = self.auth.account.take()
            && let Some(token) = acc.end_session()
            && self.network
        {
            net::spawn(move || acc.revoke(&token));
        }
        self.auth.validator = None;
        self.auth.profile = None;
        self.auth.notice = None;
        self.cfg.clear_twitch_follows();
        let keep = self.cfg.logins();
        self.home.follows.retain(|l, _| keep.contains(l));
        self.save_config();
        self.restart_chat();
        self.refresh_home();
    }

    fn on_session_expired(&mut self, reason: String) {
        log::warn!("Twitch session ended: {reason}");
        self.auth.account = None;
        self.auth.validator = None;
        self.auth.profile = None;
        self.auth.notice = Some("Your Twitch session ended. Sign in again.".into());
        self.restart_chat();
        self.refresh_home();
    }

    fn connect_chat(&self, login: &str) -> Option<ChatClient> {
        if !self.network {
            return None;
        }
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let chat_login = login.to_string();
        let auth = self.auth.account.clone().map(|a| a as Arc<dyn ChatAuth>);
        Some(ChatClient::connect_with(login, auth, move |ev| {
            let _ = tx.send(Msg::Chat {
                login: chat_login.clone(),
                ev,
            });
            ctx.request_repaint();
        }))
    }

    /// Reconnect chat of the open channel (after signing in or out). Lines are kept.
    fn restart_chat(&mut self) {
        let Some(login) = self.watch.as_ref().map(|w| w.login.clone()) else {
            return;
        };
        let chat = self.connect_chat(&login);
        if let Some(w) = self.watch.as_mut() {
            if let Some(old) = w.chat.take() {
                old.stop();
            }
            w.chat = chat;
            w.chat_status = "connecting...".into();
            w.chat_login = None;
            w.chat_ready = false;
            w.me = None;
            w.send_error = None;
        }
    }

    /// Send what is in the chat box.
    pub fn send_chat(&mut self) {
        let signed_in = self.auth.signed_in();
        let Some(w) = self.watch.as_mut() else { return };
        if !signed_in {
            w.send_error = Some("Sign in with Twitch to chat.".into());
            return;
        }
        if w.chat_login.is_none() || !w.chat_ready {
            w.send_error = Some("Chat is still connecting. Try again in a moment.".into());
            return;
        }
        match crate::chat::outgoing(
            &w.draft,
            &w.room,
            w.me.as_ref(),
            w.last_sent.map(|t| t.elapsed()),
        ) {
            Ok(line) => {
                if let Some(c) = &w.chat {
                    c.send_message(&line);
                }
                w.last_sent = Some(Instant::now());
                w.draft.clear();
                w.send_error = None;
            }
            Err(e) if e.is_empty() => {}
            Err(e) => w.send_error = Some(e),
        }
    }

    pub fn follow(&mut self, login: &str) {
        if self.cfg.follow(login) {
            self.save_config();
            self.refresh_home();
        }
    }

    pub fn unfollow(&mut self, login: &str) {
        self.cfg.unfollow(login);
        self.home.follows.remove(login);
        self.save_config();
    }

    /// Open a channel: metadata, playlist, chat, emotes and badges all start in parallel.
    pub fn open_channel(&mut self, login: &str) {
        let login = login.to_string();
        self.close_channel();
        self.screen = Screen::Watch;
        let chat = self.connect_chat(&login);
        self.watch = Some(Watch {
            login: login.clone(),
            info: None,
            qualities: Vec::new(),
            quality: None,
            resolving: true,
            error: None,
            chat,
            chat_status: "connecting...".into(),
            lines: VecDeque::new(),
            emotes: EmoteSet::default(),
            badges: HashMap::new(),
            messages_seen: 0,
            chat_login: None,
            chat_ready: false,
            room: RoomModes::default(),
            me: None,
            draft: String::new(),
            send_error: None,
            last_sent: None,
            offline_image: None,
        });
        let l = login.clone();
        self.send_later(move || {
            let info = twitch::gql::channel(&l).map_err(|e| format!("{e:#}"));
            Msg::WatchInfo { login: l, info }
        });
        let l = login.clone();
        self.send_later(move || Msg::OfflineImage {
            url: twitch::gql::offline_image(&l).unwrap_or_default(),
            login: l,
        });
        self.resolve_playlist();
        let l = login.clone();
        self.send_later(move || Msg::ChannelBadges {
            badges: twitch::gql::channel_badges(&l).unwrap_or_default(),
            login: l,
        });
    }

    pub fn resolve_playlist(&mut self) {
        let Some(w) = self.watch.as_mut() else { return };
        w.resolving = true;
        w.error = None;
        let l = w.login.clone();
        self.send_later(move || {
            let result = twitch::usher::resolve(&l).map_err(|e| format!("{e:#}"));
            Msg::Qualities { login: l, result }
        });
    }

    pub fn close_channel(&mut self) {
        if let Some(w) = self.watch.take()
            && let Some(c) = &w.chat
        {
            c.stop();
        }
        if let Some(p) = &self.player {
            p.stop();
        }
        self.sw_texture = None;
    }

    pub fn go_home(&mut self) {
        self.close_channel();
        self.screen = Screen::Home;
        if self
            .home
            .last_refresh
            .is_none_or(|t| t.elapsed() > Duration::from_secs(15))
        {
            self.refresh_home();
        }
    }

    /// Create the player on first use. Errors (e.g. libmpv missing) are shown in the video area.
    pub fn ensure_player(&mut self) -> Option<Arc<Player>> {
        if matches!(self.video, Video::Disabled) {
            return None;
        }
        if self.player.is_none() && self.player_error.is_none() {
            let s = &self.cfg.settings;
            let opts = PlayerOptions {
                low_latency: s.low_latency,
                volume: s.volume,
                muted: s.muted,
                hwdec: if matches!(self.video, Video::Software) {
                    "auto-copy-safe".into()
                } else {
                    s.hwdec.clone()
                },
            };
            let ctx = self.ctx.clone();
            match Player::new(opts, move || ctx.request_repaint()) {
                Ok(p) => self.player = Some(Arc::new(p)),
                Err(e) => {
                    log::error!("player: {e:#}");
                    self.player_error = Some(format!("{e:#}"));
                }
            }
        }
        self.player.clone()
    }

    pub fn select_quality(&mut self, idx: usize) {
        let Some(w) = self.watch.as_mut() else { return };
        let Some(q) = w.qualities.get(idx) else {
            return;
        };
        w.quality = Some(idx);
        let url = q.url.clone();
        let name = q.name.clone();
        self.cfg.settings.quality = Some(quality_prefix(&name));
        self.save_config();
        if let Some(p) = self.ensure_player() {
            p.load(&url);
        }
    }

    fn lookup_emote(&self, name: &str) -> Option<EmoteRef> {
        self.watch
            .as_ref()
            .and_then(|w| w.emotes.get(name))
            .or_else(|| self.global_emotes.get(name))
            .cloned()
    }

    fn retokenize(&mut self) {
        let Some(mut w) = self.watch.take() else {
            return;
        };
        for line in &mut w.lines {
            line.tokens = tokenize(&line.msg, &|n| {
                w.emotes
                    .get(n)
                    .or_else(|| self.global_emotes.get(n))
                    .cloned()
            });
        }
        self.watch = Some(w);
    }

    /// Drain background results. Called once per frame.
    pub fn pump(&mut self) {
        let mut retokenize = false;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Follows(r) => {
                    self.home.loading = false;
                    match r {
                        Ok(v) => {
                            self.home.follows =
                                v.into_iter().map(|c| (c.login.clone(), c)).collect();
                            self.home.error = None;
                        }
                        Err(e) => self.home.error = Some(e),
                    }
                }
                Msg::Top(r) => {
                    self.home.loading = false;
                    match r {
                        Ok(v) => self.home.top = v,
                        Err(e) => self.home.error = Some(e),
                    }
                }
                Msg::GlobalEmotes(set) => {
                    log::info!("global emotes: {}", set.len());
                    self.global_emotes = set;
                    retokenize = true;
                }
                Msg::GlobalBadges(b) => {
                    self.global_badges = badge_map(b);
                }
                Msg::WatchInfo { login, info } => {
                    let Some(w) = self.watch.as_mut().filter(|w| w.login == login) else {
                        continue;
                    };
                    match info {
                        Ok(Some(info)) => {
                            let id = info.id.clone();
                            w.info = Some(info);
                            let l = login.clone();
                            self.send_later(move || Msg::ChannelEmotes {
                                set: emotes::fetch_channel(&id),
                                login: l,
                            });
                        }
                        Ok(None) => w.error = Some(format!("Channel \"{login}\" does not exist.")),
                        Err(e) => w.error = Some(e),
                    }
                }
                Msg::OfflineImage { login, url } => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.login == login) {
                        w.offline_image = url;
                    }
                }
                Msg::Qualities { login, result } => {
                    let Some(w) = self.watch.as_mut().filter(|w| w.login == login) else {
                        continue;
                    };
                    w.resolving = false;
                    match result {
                        Ok(q) => {
                            let pref = self.cfg.settings.quality.clone();
                            let idx = pref
                                .and_then(|p| q.iter().position(|x| x.name.starts_with(&p)))
                                .unwrap_or(0);
                            w.qualities = q;
                            self.select_quality(idx);
                        }
                        Err(e) => {
                            w.error = Some(
                                if e.contains("offline") || e.contains("no playback token") {
                                    "This channel is offline.".into()
                                } else {
                                    e
                                },
                            )
                        }
                    }
                }
                Msg::ChannelEmotes { login, set } => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.login == login) {
                        log::info!("channel emotes for {login}: {}", set.len());
                        w.emotes = set;
                        retokenize = true;
                    }
                }
                Msg::ChannelBadges { login, badges } => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.login == login) {
                        w.badges = badge_map(badges);
                    }
                }
                Msg::Chat { login, ev } => self.on_chat(&login, ev),
                Msg::AuthRestored(r) => {
                    self.auth.restoring = false;
                    match r {
                        Ok(Some(acc)) if self.auth.account.is_none() => self.on_signed_in(acc),
                        Ok(_) => {}
                        Err(e) => log::warn!("Twitch session: {e}"),
                    }
                }
                Msg::SignInCode { attempt, code } => {
                    if attempt == self.auth.attempt
                        && matches!(self.auth.dialog, Some(SignInDialog::Requesting))
                    {
                        let expires_at = Instant::now() + Duration::from_secs(code.expires_in);
                        log::info!(
                            "sign-in: device code received (expires in {} s)",
                            code.expires_in
                        );
                        self.auth.dialog = Some(SignInDialog::Code {
                            code,
                            expires_at,
                            copied: false,
                        });
                    }
                }
                Msg::SignInFinished { attempt, result } => {
                    if attempt != self.auth.attempt {
                        continue;
                    }
                    self.auth.cancel = None;
                    match result {
                        Ok((acc, saved)) => {
                            self.auth.dialog = None;
                            if !saved {
                                self.auth.notice = Some(
                                    "Signed in, but the OS keychain could not store the \
                                     session: you will have to sign in again next time."
                                        .into(),
                                );
                            }
                            self.on_signed_in(acc);
                        }
                        Err(e) if e.is_empty() => self.auth.dialog = None,
                        Err(e) => {
                            if self.auth.dialog.is_some() {
                                self.auth.dialog = Some(SignInDialog::Failed(e));
                            }
                        }
                    }
                }
                Msg::Profile(r) => match r {
                    Ok(p) if self.auth.signed_in() => self.auth.profile = Some(p),
                    Ok(_) => {}
                    Err(e) => log::warn!("Twitch profile: {e}"),
                },
                Msg::TwitchFollows(r) => match r {
                    Ok(list) if self.auth.signed_in() => {
                        log::info!("imported {} follows from Twitch", list.len());
                        if self.cfg.set_twitch_follows(&list) {
                            self.save_config();
                            self.refresh_home();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        log::warn!("Twitch follows: {e}");
                        self.home.error = Some(format!("Could not import follows: {e}"));
                    }
                },
                Msg::SessionExpired(reason) => match &self.auth.account {
                    // Only the current account counts (an old one may report late).
                    Some(a) if !a.is_signed_in() => self.on_session_expired(reason),
                    None if self.auth.restoring => {
                        self.auth.notice = Some("Your Twitch session ended. Sign in again.".into())
                    }
                    _ => {}
                },
            }
        }
        if retokenize {
            self.retokenize();
        }
        if self.network
            && self.screen == Screen::Home
            && self.auth.signed_in()
            && self
                .auth
                .last_follow_sync
                .is_none_or(|t| t.elapsed() > FOLLOW_SYNC)
        {
            self.sync_twitch_follows();
        }
        if self.network
            && self.screen == Screen::Home
            && self
                .home
                .last_refresh
                .is_none_or(|t| t.elapsed() > HOME_REFRESH)
        {
            self.refresh_home();
        }
        self.ctx.request_repaint_after(HOME_REFRESH);
    }

    /// Feed a chat event for the open channel as if it came from the socket (tests, demos).
    pub fn inject_chat(&mut self, ev: ChatEvent) {
        if let Some(login) = self.watch.as_ref().map(|w| w.login.clone()) {
            self.on_chat(&login, ev);
        }
    }

    fn on_chat(&mut self, login: &str, ev: ChatEvent) {
        if self.watch.as_ref().is_none_or(|w| w.login != login) {
            return;
        }
        let tokens = match &ev {
            ChatEvent::Message(m) | ChatEvent::Sent(m) => {
                Some(tokenize(m, &|n| self.lookup_emote(n)))
            }
            _ => None,
        };
        let Some(w) = self.watch.as_mut() else { return };
        match ev {
            ChatEvent::Connected => w.chat_status = "connected".into(),
            ChatEvent::Authenticated { login } => w.chat_login = Some(login),
            ChatEvent::Joined { .. } => w.chat_status = "joined".into(),
            ChatEvent::RoomState { modes, .. } => {
                w.room.merge(&modes);
                w.chat_ready = true;
            }
            ChatEvent::UserState(us) => w.me = Some(us),
            ChatEvent::SendFailed { reason } => w.send_error = Some(reason),
            ChatEvent::Message(msg) | ChatEvent::Sent(msg) => {
                w.messages_seen += 1;
                w.lines.push_back(ChatLine {
                    msg,
                    tokens: tokens.unwrap_or_default(),
                });
                while w.lines.len() > MAX_CHAT_LINES {
                    w.lines.pop_front();
                }
            }
            ChatEvent::ClearChat { target_login: None } => w.lines.clear(),
            ChatEvent::ClearChat {
                target_login: Some(t),
            } => w.lines.retain(|l| l.msg.login != t),
            ChatEvent::ClearMsg { id } => {
                w.lines.retain(|l| l.msg.id.as_deref() != Some(id.as_str()))
            }
            ChatEvent::Disconnected { reason } => {
                w.chat_status = format!("reconnecting ({reason})");
                w.chat_login = None;
                w.chat_ready = false;
            }
        }
    }

    /// One full frame of the app (used by eframe and by headless tests).
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        self.pump();
        crate::gltest::drive(self);
        ui::root(self, ui);
        self.images.end_frame();
    }

    /// Puts a decoded image under `url` in the image cache and the backdrop cache, as if it
    /// had been downloaded (offline screenshots and tests).
    pub fn preload_image(&mut self, url: &str, image: egui::ColorImage) {
        self.look.backdrop.insert(&self.ctx, url, &image);
        self.images.insert(url, image);
    }

    pub fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.close_channel();
        if let Some(p) = self.player.take() {
            p.destroy_gl(gl);
            drop(p);
        }
    }
}

/// Live status for the home screen while signed in (runs on the net pool).
fn follow_status(
    acc: &Account,
    all: &[String],
    manual: &[String],
) -> anyhow::Result<Vec<ChannelInfo>> {
    match acc.followed_streams() {
        Ok(mut live) => {
            let seen: std::collections::HashSet<String> =
                live.iter().map(|c| c.login.clone()).collect();
            // Manual follows the account does not follow on Twitch: GQL as when signed out.
            let rest: Vec<String> = manual
                .iter()
                .filter(|l| !seen.contains(*l))
                .cloned()
                .collect();
            if !rest.is_empty() {
                match twitch::gql::channels(&rest) {
                    Ok(v) => live.extend(v),
                    Err(e) => log::warn!("follow status (GQL): {e:#}"),
                }
            }
            Ok(live)
        }
        Err(e) => {
            log::warn!("followed streams (Helix): {e}; using GQL");
            if all.is_empty() {
                Ok(Vec::new())
            } else {
                twitch::gql::channels(all)
            }
        }
    }
}

fn badge_map(b: Vec<Badge>) -> HashMap<String, String> {
    b.into_iter()
        .map(|b| (format!("{}/{}", b.set_id, b.version), b.url))
        .collect()
}

/// `1080p60 (source)` -> `1080p60`; `audio_only` stays.
fn quality_prefix(name: &str) -> String {
    name.split_whitespace().next().unwrap_or(name).to_string()
}

struct EframeApp(App);

impl eframe::App for EframeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.frame(ui);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.0.on_exit(gl);
    }
}

pub fn run() -> anyhow::Result<()> {
    run_with(None)
}

/// Run with the system's window frame instead of glint's own title bar.
pub fn run_with_system_titlebar() -> anyhow::Result<()> {
    run_inner(None, false)
}

/// Run the app. With a [`crate::gltest::GlTest`] the window is placed off-screen and never
/// activated, so it cannot steal focus from whatever the user is doing.
pub fn run_with(gl_test: Option<crate::gltest::GlTest>) -> anyhow::Result<()> {
    run_inner(gl_test, true)
}

fn run_inner(gl_test: Option<crate::gltest::GlTest>, custom_chrome: bool) -> anyhow::Result<()> {
    let is_test = gl_test.is_some();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("glint")
        .with_app_id("glint")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([720.0, 460.0])
        .with_decorations(!custom_chrome);
    if is_test {
        viewport = viewport
            .with_position([-6000.0, -6000.0])
            .with_active(false)
            .with_taskbar(false);
    }
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "glint",
        options,
        Box::new(move |cc| {
            let gp = cc
                .get_proc_address
                .clone()
                .ok_or("OpenGL context unavailable")?;
            // The GL test never reads or writes the user's config.
            let path = if is_test { None } else { store::config_path() };
            let mut cfg = path.as_deref().map(store::load_from).unwrap_or_default();
            if is_test {
                cfg.settings.muted = true;
            }
            // Override the decoder for one run, e.g. GLINT_HWDEC=no or GLINT_HWDEC=d3d11va-copy.
            if let Ok(h) = std::env::var("GLINT_HWDEC") {
                cfg.settings.hwdec = h;
            }
            let mut app = App::new(cc.egui_ctx.clone(), cfg, path, Video::Gl(gp));
            app.gl_test = gl_test;
            app.look.custom_chrome = custom_chrome;
            Ok(Box::new(EframeApp(app)))
        }),
    )
    .map_err(|e| anyhow!("{e}"))
}
