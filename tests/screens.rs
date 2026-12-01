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
            preview_url: String::new(),
        }),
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
