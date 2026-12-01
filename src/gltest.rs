//! `--gl-test`: end-to-end check of the real OpenGL video path.
//!
//! Runs the normal app in a window placed off-screen and never activated (no focus stealing),
//! opens a channel, waits until the OpenGL path has rendered frames for N seconds, reads one
//! frame back from the FBO, optionally saves it as PNG, reports and closes.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::app::App;

pub struct GlTest {
    pub channel: String,
    pub seconds: f64,
    pub frame_out: Option<PathBuf>,
    /// Filled with a one-line report (or an error starting with `error:`) before closing.
    pub result: Arc<Mutex<Option<String>>>,
    started: Option<Instant>,
    playing_since: Option<Instant>,
    frames_at_start: u64,
    readback_asked: bool,
}

impl GlTest {
    pub fn new(channel: String, seconds: f64, frame_out: Option<PathBuf>) -> Self {
        Self {
            channel,
            seconds,
            frame_out,
            result: Arc::new(Mutex::new(None)),
            started: None,
            playing_since: None,
            frames_at_start: 0,
            readback_asked: false,
        }
    }

    fn finish(&self, app: &App, msg: String) {
        if let Ok(mut r) = self.result.lock() {
            *r = Some(msg);
        }
        app.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

pub fn drive(app: &mut App) {
    let Some(mut t) = app.gl_test.take() else {
        return;
    };
    let started = *t.started.get_or_insert_with(Instant::now);
    if app.watch.is_none() {
        let c = t.channel.clone();
        app.open_channel(&c);
    }
    app.ctx.request_repaint_after(Duration::from_millis(100));
    if t.playing_since.is_none() && started.elapsed() > Duration::from_secs(45) {
        t.finish(app, "error: no frames rendered within 45 s".into());
        return;
    }
    if let Some(e) = app
        .player_error
        .clone()
        .or_else(|| app.watch.as_ref().and_then(|w| w.error.clone()))
    {
        t.finish(app, format!("error: {e}"));
        return;
    }
    if let Some(p) = app.player.clone() {
        let frames = p.gl_frames_rendered();
        if t.playing_since.is_none() && frames > 0 {
            t.playing_since = Some(Instant::now());
            t.frames_at_start = frames;
        }
        if let Some(since) = t.playing_since {
            if !t.readback_asked && since.elapsed().as_secs_f64() >= t.seconds {
                p.request_gl_readback();
                t.readback_asked = true;
            } else if t.readback_asked
                && let Some(img) = p.take_gl_readback()
            {
                let st = p.state();
                let n = p.gl_frames_rendered() - t.frames_at_start;
                let secs = since.elapsed().as_secs_f64();
                let mut msg = format!(
                    "gl: {n} frames rendered in {secs:.2} s ({:.1} fps) | video {}x{} @ {:.0} fps {} | hwdec '{}' | dropped {} | readback {}x{}",
                    n as f64 / secs,
                    st.width,
                    st.height,
                    st.fps,
                    st.video_codec,
                    st.hwdec,
                    st.dropped_frames,
                    img.width(),
                    img.height()
                );
                if let Some(path) = &t.frame_out {
                    match crate::save_png(&img, path) {
                        Ok(()) => msg.push_str(&format!(" | saved {}", path.display())),
                        Err(e) => msg.push_str(&format!(" | save failed: {e:#}")),
                    }
                }
                if let Some(mem) = crate::sysinfo::working_set_bytes() {
                    msg.push_str(&format!(
                        " | working set {:.0} MB",
                        mem as f64 / 1_048_576.0
                    ));
                }
                t.finish(app, msg);
                return;
            }
        }
    }
    app.gl_test = Some(t);
}
