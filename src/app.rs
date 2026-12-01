//! Application state and background message plumbing. Views live in [`crate::ui`].

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::anyhow;

use crate::chat::tokenize::{Token, tokenize};
use crate::chat::{ChatClient, ChatEvent, ChatMessage};
use crate::emotes::{self, EmoteRef, EmoteSet};
use crate::images::ImageCache;
use crate::player::{GetProcAddress, Player, PlayerOptions};
use crate::store::{self, Config};
use crate::twitch::{self, Badge, ChannelInfo, Quality};
use crate::{net, ui};

/// Max chat lines kept per channel. Older lines are dropped.
pub const MAX_CHAT_LINES: usize = 300;
const HOME_REFRESH: Duration = Duration::from_secs(60);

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
    pub(crate) fullscreen: bool,
    /// False in offline UI tests: no fetches, no chat connections.
    network: bool,
    /// `--gl-test`: open a channel, play, read back a frame, exit.
    pub gl_test: Option<crate::gltest::GlTest>,
}

impl App {
    /// `cfg_path = None` keeps everything in memory (tests).
    pub fn new(ctx: egui::Context, cfg: Config, cfg_path: Option<PathBuf>, video: Video) -> Self {
        let mut app = Self::new_offline(ctx, cfg, cfg_path, video);
        app.network = true;
        app.fetch_globals();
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
            fullscreen: false,
            network: false,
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

    pub fn refresh_home(&mut self) {
        self.home.loading = true;
        self.home.last_refresh = Some(Instant::now());
        let logins = self.cfg.logins();
        if !logins.is_empty() {
            self.send_later(move || {
                Msg::Follows(twitch::gql::channels(&logins).map_err(|e| format!("{e:#}")))
            });
        }
        self.send_later(|| Msg::Top(twitch::gql::top_streams(24).map_err(|e| format!("{e:#}"))));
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
        let chat = self.network.then(|| {
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            let chat_login = login.clone();
            ChatClient::connect(&login, move |ev| {
                let _ = tx.send(Msg::Chat {
                    login: chat_login.clone(),
                    ev,
                });
                ctx.request_repaint();
            })
        });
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
        });
        let l = login.clone();
        self.send_later(move || {
            let info = twitch::gql::channel(&l).map_err(|e| format!("{e:#}"));
            Msg::WatchInfo { login: l, info }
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
            }
        }
        if retokenize {
            self.retokenize();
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
            ChatEvent::Message(m) => Some(tokenize(m, &|n| self.lookup_emote(n))),
            _ => None,
        };
        let Some(w) = self.watch.as_mut() else { return };
        match ev {
            ChatEvent::Connected => w.chat_status = "connected".into(),
            ChatEvent::Joined { .. } => w.chat_status = "joined".into(),
            ChatEvent::RoomState { .. } => {}
            ChatEvent::Message(msg) => {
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
                w.chat_status = format!("reconnecting ({reason})")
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

    pub fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.close_channel();
        if let Some(p) = self.player.take() {
            p.destroy_gl(gl);
            drop(p);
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

/// Run the app. With a [`crate::gltest::GlTest`] the window is placed off-screen and never
/// activated, so it cannot steal focus from whatever the user is doing.
pub fn run_with(gl_test: Option<crate::gltest::GlTest>) -> anyhow::Result<()> {
    let is_test = gl_test.is_some();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("glint")
        .with_app_id("glint")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([640.0, 400.0]);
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
            Ok(Box::new(EframeApp(app)))
        }),
    )
    .map_err(|e| anyhow!("{e}"))
}
