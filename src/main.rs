#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};

use glint::{player, twitch};

const HELP: &str = "glint - native live-stream viewer

USAGE:
  glint                                   start the app
  glint --system-titlebar                 start with the system window frame instead of
                                          glint's own title bar
  glint --probe <channel> [--seconds N] [--quality NAME] [--frame OUT.png]
                                          resolve the HLS playlist, decode N seconds
                                          headlessly (software render) and report frames
  glint --gl-test <channel> [--seconds N] [--frame OUT.png]
                                          run the real OpenGL path in an off-screen,
                                          never-activated window, read back a frame, exit
  glint --chat-probe <channel> [--seconds N]
                                          read anonymous chat for N seconds and print
                                          parsed messages
  glint --version";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_console();
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("glint=info,warn"))
        .format_timestamp_millis()
        .init();

    let result = match args.first().map(String::as_str) {
        None => glint::app::run(),
        Some("--system-titlebar") => glint::app::run_with_system_titlebar(),
        Some("--version") => {
            println!("glint {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            Ok(())
        }
        Some("--probe") => probe(&args[1..]),
        Some("--chat-probe") => chat_probe(&args[1..]),
        Some("--gl-test") => gl_test(&args[1..]),
        Some(other) => Err(anyhow!("unknown argument {other}\n\n{HELP}")),
    };
    if let Err(e) = result {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

/// Release builds use the Windows GUI subsystem (no console window). When started from a
/// terminal with CLI arguments, attach to that terminal so output is visible.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn probe(args: &[String]) -> Result<()> {
    let input = args.first().context("missing <channel>")?;
    let login = twitch::normalize_login(input).context("not a channel name")?;
    let seconds: f64 = flag(args, "--seconds")
        .map(str::parse)
        .transpose()?
        .unwrap_or(6.0);
    let frame_out = flag(args, "--frame").map(PathBuf::from);

    let t0 = Instant::now();
    let info = twitch::gql::channel(&login)?.ok_or_else(|| anyhow!("channel {login} not found"))?;
    match &info.stream {
        Some(s) => println!(
            "channel: {} | LIVE | {} viewers | {} | {}",
            info.display_name, s.viewers, s.game, s.title
        ),
        None => return Err(anyhow!("{} is offline", info.display_name)),
    }
    let qualities = twitch::usher::resolve(&login)?;
    println!(
        "playlist resolved in {} ms, qualities:",
        t0.elapsed().as_millis()
    );
    for q in &qualities {
        println!(
            "  {:<18} {:>9} bps  {:<10} {}",
            q.name,
            q.bandwidth,
            q.resolution
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_else(|| "-".into()),
            q.codecs
        );
    }
    let want = flag(args, "--quality");
    let q = want
        .and_then(|w| qualities.iter().find(|q| q.name.starts_with(w)))
        .or_else(|| qualities.iter().find(|q| q.name.starts_with("480p")))
        .or_else(|| qualities.iter().find(|q| !q.is_audio_only()))
        .ok_or_else(|| anyhow!("no video quality"))?;
    println!(
        "decoding {} for {seconds:.1} s (software render, audio muted)",
        q.name
    );

    let opts = player::PlayerOptions {
        muted: true,
        hwdec: "auto-copy-safe".into(),
        ..Default::default()
    };
    let p = player::Player::new(opts, || {})?;
    println!("libmpv: {}", p.libmpv_path());
    p.load(&q.url);

    let (w, h) = (640u32, 360u32);
    let start = Instant::now();
    let mut first_frame_at = None;
    let mut new_frames = 0u64;
    let mut last = None;
    // Up to 20 s to get the first frame, then decode for `seconds`.
    loop {
        if first_frame_at.is_none() && start.elapsed() > Duration::from_secs(20) {
            break;
        }
        let (img, is_new) = p.render_sw(w, h, Duration::from_millis(200))?;
        if is_new {
            new_frames += 1;
            if first_frame_at.is_none() {
                first_frame_at = Some(start.elapsed());
                println!("first frame after {} ms", start.elapsed().as_millis());
            }
            last = Some(img);
        }
        if let Some(ff) = first_frame_at
            && start.elapsed() >= ff + Duration::from_secs_f64(seconds)
        {
            break;
        }
        if let player::Status::Error(e) = p.state().status {
            return Err(anyhow!("playback error: {e}"));
        }
    }
    let st = p.state();
    let decoded_for = first_frame_at
        .map(|ff| start.elapsed() - ff)
        .unwrap_or_default();
    println!(
        "decoded: {new_frames} frames in {:.2} s ({:.1} fps rendered) | video {}x{} {} | stream fps {:.2} | hwdec '{}' | dropped {} | cache {:.1} s",
        decoded_for.as_secs_f64(),
        new_frames as f64 / decoded_for.as_secs_f64().max(0.001),
        st.width,
        st.height,
        st.video_codec,
        st.fps,
        st.hwdec,
        st.dropped_frames,
        st.cache_secs
    );
    if new_frames == 0 {
        return Err(anyhow!("no frames decoded"));
    }
    if let (Some(path), Some(img)) = (frame_out, last) {
        glint::save_png(&img, &path)?;
        println!("last frame saved to {}", path.display());
    }
    Ok(())
}

fn chat_probe(args: &[String]) -> Result<()> {
    let input = args.first().context("missing <channel>")?;
    let login = twitch::normalize_login(input).context("not a channel name")?;
    let seconds: u64 = flag(args, "--seconds")
        .map(str::parse)
        .transpose()?
        .unwrap_or(15);
    let (tx, rx) = std::sync::mpsc::channel();
    let client = glint::chat::ChatClient::connect(&login, move |ev| {
        let _ = tx.send(ev);
    });
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut count = 0;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(ev) = rx.recv_timeout(left) else { break };
        match ev {
            glint::chat::ChatEvent::Message(m) => {
                count += 1;
                let badges: Vec<String> =
                    m.badges.iter().map(|(s, v)| format!("{s}/{v}")).collect();
                println!(
                    "[{}] {}: {} (twitch emotes: {})",
                    badges.join(","),
                    m.display_name,
                    m.text,
                    m.twitch_emotes.len()
                );
            }
            other => println!("event: {other:?}"),
        }
    }
    client.stop();
    println!("{count} messages in {seconds} s");
    if count == 0 {
        return Err(anyhow!("no chat messages received"));
    }
    Ok(())
}

fn gl_test(args: &[String]) -> Result<()> {
    let input = args.first().context("missing <channel>")?;
    let login = twitch::normalize_login(input).context("not a channel name")?;
    let seconds: f64 = flag(args, "--seconds")
        .map(str::parse)
        .transpose()?
        .unwrap_or(5.0);
    let t = glint::gltest::GlTest::new(login, seconds, flag(args, "--frame").map(PathBuf::from));
    let result = t.result.clone();
    glint::app::run_with(Some(t))?;
    let msg = result
        .lock()
        .ok()
        .and_then(|r| r.clone())
        .unwrap_or_else(|| "error: window closed early".into());
    println!("{msg}");
    if msg.starts_with("error") {
        return Err(anyhow!("gl test failed"));
    }
    Ok(())
}
