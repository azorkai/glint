//! Headless UI rendering with egui_kittest (wgpu, no window).
//!
//! - `offline_*` tests run in `cargo test`: fixture data, no network, no video.
//! - `live_screens` is ignored by default. It uses real channel data, real chat and real video
//!   (libmpv software renderer) and writes `docs/screens/home.png` and `docs/screens/watch.png`:
//!   `cargo test --test screens -- --ignored --nocapture`

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use glint::app::{App, Video};
use glint::chat::{ChatEvent, ChatMessage, MsgKind, TwitchEmoteRange};
use glint::store::Config;
use glint::twitch::{ChannelInfo, StreamInfo};

const SIZE: [f32; 2] = [1280.0, 760.0];

/// The GPU-backed harnesses are run one at a time: two wgpu devices created and torn down on
/// parallel test threads crashed the test process at exit on Windows (D3D12).
static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn harness<'a>() -> Harness<'a, Option<App>> {
    Harness::builder()
        .with_size(SIZE)
        .with_accessibility_check(false)
        // Same on-demand system font fallback the real app gets from eframe (emoji, CJK, ...).
        .with_context_setup(|ctx| {
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut Option<App>| {
                if let Some(a) = app {
                    a.frame(ui);
                }
            },
            None,
        )
}

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("screens")
}

fn quiet_config() -> Config {
    let mut cfg = Config::default();
    cfg.settings.muted = true;
    cfg
}

fn channel(login: &str, live: Option<(&str, &str, u64)>) -> ChannelInfo {
    ChannelInfo {
        id: format!("id-{login}"),
        login: login.to_string(),
        display_name: login.to_string(),
        avatar_url: String::new(),
        stream: live.map(|(title, game, viewers)| StreamInfo {
            title: title.into(),
            game: game.into(),
            viewers,
            started_at: String::new(),
            preview_url: format!("fixture:{login}"),
        }),
    }
}

/// Stand-in stream thumbnails (CC0 photos, see tests/fixtures/CREDITS.md) for the fixture
/// channels, loaded into the image and backdrop caches as if they had been downloaded.
fn preload_thumbnails(app: &mut App) {
    for (login, file) in [
        ("alpha_plays", "arena.jpg"),
        ("betacodes", "code.jpg"),
        ("bigstreamer", "street.jpg"),
        ("speedrunner", "arcade.jpg"),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(file);
        let img = image::open(&path).expect("fixture image").to_rgba8();
        let size = [img.width() as usize, img.height() as usize];
        let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
        app.preload_image(&format!("fixture:{login}"), color);
    }
}

fn save(h: &mut Harness<'_, Option<App>>, name: &str) -> image::RgbaImage {
    // The GPU may be busy with other work (games); a slow submission is retried.
    let mut img = None;
    for attempt in 0..6 {
        match h.render() {
            Ok(i) => {
                img = Some(i);
                break;
            }
            Err(e) => {
                eprintln!("render attempt {attempt} failed: {e}");
                std::thread::sleep(Duration::from_millis(500));
                h.step();
            }
        }
    }
    let mut img = img.expect("render failed repeatedly");
    // The harness draws the UI inside an 8 px frame; crop it so the PNG matches the window.
    let (w, hh) = img.dimensions();
    if w > 16 && hh > 16 {
        img = image::imageops::crop_imm(&img, 8, 8, w - 16, hh - 16).to_image();
    }
    if std::env::var_os("GLINT_WRITE_SCREENS").is_some() {
        let p = out_dir().join(name);
        std::fs::create_dir_all(out_dir()).ok();
        img.save(&p).expect("save png");
        println!("wrote {}", p.display());
    }
    img
}

/// Not a blank frame: there are many distinct colors.
fn assert_has_content(img: &image::RgbaImage) {
    let mut seen = std::collections::HashSet::new();
    for p in img.pixels().step_by(97) {
        seen.insert(p.0);
    }
    assert!(seen.len() > 20, "frame looks blank ({} colors)", seen.len());
}

#[test]
fn offline_home() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let mut cfg = quiet_config();
    for l in ["alpha_plays", "betacodes", "gamma", "delta_irl"] {
        cfg.follow(l);
    }
    let mut app = App::new_offline(h.ctx.clone(), cfg, None, Video::Disabled);
    preload_thumbnails(&mut app);
    app.home.follows.insert(
        "alpha_plays".into(),
        channel(
            "alpha_plays",
            Some(("Ranked grind, road to top 500", "Overwatch 2", 12_400)),
        ),
    );
    app.home.follows.insert(
        "betacodes".into(),
        channel(
            "betacodes",
            Some((
                "Writing a video player in Rust",
                "Software and Game Development",
                830,
            )),
        ),
    );
    app.home
        .follows
        .insert("gamma".into(), channel("gamma", None));
    app.home.top = vec![
        channel(
            "bigstreamer",
            Some(("Day 3 of the marathon", "Just Chatting", 48_000)),
        ),
        channel("speedrunner", Some(("Any% WR attempts", "Celeste", 6_100))),
    ];
    *h.state_mut() = Some(app);
    h.run_steps(4);
    let img = save(&mut h, "offline-home.png");
    assert_has_content(&img);
}

fn msg(login: &str, color: Option<[u8; 3]>, badges: &[(&str, &str)], text: &str) -> ChatMessage {
    ChatMessage {
        id: Some(format!("{login}-{}", text.len())),
        login: login.into(),
        display_name: login.into(),
        color,
        badges: badges
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        text: text.into(),
        twitch_emotes: Vec::<TwitchEmoteRange>::new(),
        is_action: false,
        timestamp_ms: None,
        kind: MsgKind::Normal,
    }
}

#[test]
fn offline_watch() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let mut app = App::new_offline(h.ctx.clone(), quiet_config(), None, Video::Disabled);
    preload_thumbnails(&mut app);
    app.open_channel("betacodes");
    if let Some(w) = app.watch.as_mut() {
        w.info = Some(channel(
            "betacodes",
            Some((
                "Writing a video player in Rust",
                "Software and Game Development",
                830,
            )),
        ));
        w.resolving = false;
        w.chat_status = "joined".into();
    }
    app.inject_chat(ChatEvent::Message(msg(
        "viewer_one",
        Some([255, 80, 80]),
        &[],
        "hello chat",
    )));
    app.inject_chat(ChatEvent::Message(msg(
        "mod_person",
        None,
        &[("moderator", "1")],
        "@viewer_one welcome! rules are in the panel below",
    )));
    app.inject_chat(ChatEvent::Message(msg(
        "darkname",
        Some([10, 10, 40]),
        &[],
        "dark colors get lifted so they stay readable",
    )));
    app.inject_chat(ChatEvent::Message(msg(
        "linker",
        None,
        &[],
        "docs: https://example.com/glint",
    )));
    *h.state_mut() = Some(app);
    h.run_steps(4);
    let img = save(&mut h, "offline-watch.png");
    assert_has_content(&img);
    let app = h.state().as_ref().unwrap();
    assert_eq!(app.watch.as_ref().unwrap().lines.len(), 4);
}

/// The sign-in dialog with a fake device code: no network, no keychain.
#[test]
fn offline_sign_in_dialog() {
    use egui_kittest::kittest::Queryable as _;
    use glint::app::SignInDialog;
    use glint::auth::DeviceCode;

    let _gpu = gpu_lock();
    with_client_id();
    let mut h = harness();
    let mut app = App::new_offline(h.ctx.clone(), quiet_config(), None, Video::Disabled);
    preload_thumbnails(&mut app);
    app.auth.dialog = Some(SignInDialog::Code {
        code: DeviceCode {
            device_code: "fake-device-code".into(),
            user_code: "WDJBMJHT".into(),
            verification_uri: "https://www.twitch.tv/activate?public=true&device-code=WDJBMJHT"
                .into(),
            expires_in: 1800,
            interval: 5,
        },
        expires_at: Instant::now() + Duration::from_secs(1799),
        copied: false,
    });
    *h.state_mut() = Some(app);
    h.run_steps(4);
    assert!(h.query_by_label("WDJBMJHT").is_some(), "code not shown");
    assert!(h.query_by_label("Copy code").is_some());
    assert!(h.query_by_label("Open in browser").is_some());
    // Dialog heading plus the top-bar button behind the modal.
    assert_eq!(h.query_all_by_label("Sign in with Twitch").count(), 2);
    let img = save(&mut h, "offline-signin.png");
    assert_has_content(&img);

    // "Copy code" marks the dialog as copied; "Cancel" closes it.
    h.get_by_label("Copy code").click();
    h.run_steps(2);
    assert!(h.query_by_label("Copied").is_some());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.state().as_ref().unwrap().auth.dialog.is_none());
}

/// The sign-in buttons only show when a client id is built in; UI tests use a stand-in id.
fn with_client_id() {
    // SAFETY: UI tests hold the GPU lock while they run; the value is the same everywhere.
    unsafe { std::env::set_var("GLINT_CLIENT_ID", "glint-test-client") };
}

/// Signed-out chat panel shows the sign-in hint; the composer appears only when signed in.
#[test]
fn offline_chat_signed_out_hint() {
    use egui_kittest::kittest::Queryable as _;

    let _gpu = gpu_lock();
    with_client_id();
    let mut h = harness();
    let mut app = App::new_offline(h.ctx.clone(), quiet_config(), None, Video::Disabled);
    preload_thumbnails(&mut app);
    app.open_channel("betacodes");
    *h.state_mut() = Some(app);
    h.run_steps(3);
    assert!(h.query_by_label("Sign in to chat").is_some());
    assert!(h.query_by_label("Send a message").is_none());
}

/// Signed in (fake session, in-memory keychain, no network): name in the top bar, chat box,
/// room modes, our own echoed message and a refusal.
#[test]
fn offline_watch_signed_in() {
    use egui_kittest::kittest::Queryable as _;
    use glint::auth::helix::HelixUser;
    use glint::auth::keychain::MemoryStore;
    use glint::auth::{Account, StoredSession};
    use glint::chat::{RoomModes, UserState};
    use std::sync::Arc;

    let _gpu = gpu_lock();
    let mut h = harness();
    let mut app = App::new_offline(h.ctx.clone(), quiet_config(), None, Video::Disabled);
    preload_thumbnails(&mut app);
    let session = StoredSession {
        access_token: "fake".into(),
        refresh_token: "fake".into(),
        login: "glint_viewer".into(),
        user_id: "1".into(),
    };
    app.auth.account = Some(Arc::new(Account::new(
        Arc::new(glint::auth::http::UreqHttp),
        Arc::new(MemoryStore::default()),
        "test",
        session,
        |_| {},
    )));
    app.auth.profile = Some(HelixUser {
        id: "1".into(),
        login: "glint_viewer".into(),
        display_name: "Glint_Viewer".into(),
        profile_image_url: String::new(),
    });
    app.open_channel("betacodes");
    let me = UserState {
        display_name: "Glint_Viewer".into(),
        color: Some([120, 200, 255]),
        badges: vec![],
        id: None,
    };
    if let Some(w) = app.watch.as_mut() {
        w.info = Some(channel(
            "betacodes",
            Some((
                "Writing a video player in Rust",
                "Software and Game Development",
                830,
            )),
        ));
        w.resolving = false;
        w.chat_status = "joined".into();
        w.chat_login = Some("glint_viewer".into());
        w.chat_ready = true;
        w.room = RoomModes {
            slow: Some(30),
            followers_only: Some(10),
            ..Default::default()
        };
        w.me = Some(me.clone());
    }
    app.inject_chat(ChatEvent::Message(msg(
        "viewer_one",
        None,
        &[],
        "hello chat",
    )));
    app.inject_chat(ChatEvent::Sent(me.echo("glint_viewer", "hi from glint")));
    app.inject_chat(ChatEvent::SendFailed {
        reason: "This room is in slow mode and you are sending messages too quickly.".into(),
    });
    *h.state_mut() = Some(app);
    h.run_steps(4);
    assert!(h.query_by_label("Glint_Viewer").is_some(), "top bar name");
    assert!(
        h.query_by_label("Slow mode 30s  |  Followers-only (10 min)")
            .is_some()
    );
    assert!(h.query_by_label("Sign in to chat").is_none());
    let img = save(&mut h, "offline-watch-signed-in.png");
    assert_has_content(&img);
    let app = h.state().as_ref().unwrap();
    let w = app.watch.as_ref().unwrap();
    assert_eq!(w.lines.len(), 2);
    assert_eq!(w.lines[1].msg.text, "hi from glint");
}

/// Steps the harness for up to `max`, sleeping between frames, until `done` is true.
fn pump_until(
    h: &mut Harness<'_, Option<App>>,
    max: Duration,
    mut done: impl FnMut(&App) -> bool,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < max {
        h.step();
        if done(h.state().as_ref().unwrap()) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
#[ignore = "needs network, libmpv and a live channel; writes docs/screens"]
fn live_screens() {
    // SAFETY: single-threaded test setup before any other code reads the env.
    unsafe { std::env::set_var("GLINT_WRITE_SCREENS", "1") };
    let _gpu = gpu_lock();
    let mut h = harness();
    let app = App::new(h.ctx.clone(), quiet_config(), None, Video::Software);
    *h.state_mut() = Some(app);
    assert!(
        pump_until(&mut h, Duration::from_secs(20), |a| !a.home.top.is_empty()),
        "no live channels"
    );

    // Follow a few live channels (in-memory config only) so the Following row is populated.
    let mut picks: Vec<String> = h
        .state()
        .as_ref()
        .unwrap()
        .home
        .top
        .iter()
        .map(|c| c.login.clone())
        .collect();
    if let Ok(chan) = std::env::var("GLINT_TEST_CHANNEL") {
        picks.insert(0, chan);
    }
    {
        let app = h.state_mut().as_mut().unwrap();
        for l in picks.iter().skip(1).take(3) {
            app.follow(l);
        }
    }
    pump_until(&mut h, Duration::from_secs(10), |a| {
        a.home.follows.len() >= 3
    });
    pump_until(&mut h, Duration::from_secs(8), |_| false); // thumbnails
    save(&mut h, "home.png");

    let watch = picks[0].clone();
    println!("watching {watch}");
    h.state_mut().as_mut().unwrap().open_channel(&watch);
    let got_chat = pump_until(&mut h, Duration::from_secs(30), |a| {
        a.watch.as_ref().is_some_and(|w| w.lines.len() >= 25)
    });
    // Let the pre-roll placeholder pass and real video play for a while.
    pump_until(&mut h, Duration::from_secs(70), |_| false);
    let img = save(&mut h, "watch.png");
    assert_has_content(&img);
    let app = h.state().as_ref().unwrap();
    let w = app.watch.as_ref().unwrap();
    let st = app.player.as_ref().map(|p| p.state()).unwrap_or_default();
    println!(
        "chat lines: {} (seen {}), channel emotes: {}, global emotes: {}, video {}x{} {:?}",
        w.lines.len(),
        w.messages_seen,
        w.emotes.len(),
        app.global_emotes.len(),
        st.width,
        st.height,
        st.status
    );
    if !got_chat {
        println!("note: fewer than 25 chat lines within 30 s (quiet channel)");
    }
    assert!(w.messages_seen >= 1, "no chat messages parsed");
    assert!(st.width > 0, "no video");
}

/// Real device-code request against id.twitch.tv, shown in the real dialog. Needs a client id
/// (`GLINT_CLIENT_ID` or the built-in one). The code is never printed; set `GLINT_SIGNIN_SHOT`
/// to a path outside the repository to save a screenshot of the dialog. Nothing is approved:
/// the dialog is cancelled, so the code simply expires.
#[test]
#[ignore = "network: requests a real device code from Twitch"]
fn live_sign_in_code() {
    use glint::app::SignInDialog;
    let _gpu = gpu_lock();
    let mut h = harness();
    let app = App::new(h.ctx.clone(), quiet_config(), None, Video::Disabled);
    *h.state_mut() = Some(app);
    h.state_mut().as_mut().unwrap().begin_sign_in();
    let shown = pump_until(&mut h, Duration::from_secs(20), |a| {
        !matches!(a.auth.dialog, Some(SignInDialog::Requesting))
    });
    assert!(shown, "no answer from Twitch within 20 s");
    let state = h.state().as_ref().unwrap().auth.dialog.clone();
    match &state {
        Some(SignInDialog::Code { code, .. }) => {
            println!(
                "device code received: {} characters, expires in {} s, poll interval {} s, \
                 verification uri on twitch.tv: {}",
                code.user_code.len(),
                code.expires_in,
                code.interval,
                code.verification_uri
                    .starts_with("https://www.twitch.tv/activate")
            );
            h.run_steps(2);
            if let Some(p) = std::env::var_os("GLINT_SIGNIN_SHOT") {
                let mut img = h.render().expect("render");
                let (w, hh) = img.dimensions();
                img = image::imageops::crop_imm(&img, 8, 8, w - 16, hh - 16).to_image();
                img.save(&p).expect("save");
                println!("wrote {}", std::path::Path::new(&p).display());
            }
        }
        other => println!("dialog state: {other:?}"),
    }
    h.state_mut().as_mut().unwrap().cancel_sign_in();
    assert!(
        matches!(state, Some(SignInDialog::Code { .. })),
        "Twitch did not hand out a code"
    );
}
