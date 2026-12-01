//! Embedded video player on top of libmpv's render API.
//!
//! Two render paths share one mpv instance:
//! - **OpenGL** (the app): inside an egui paint callback mpv renders into our own FBO at the
//!   exact on-screen pixel size, and the FBO is blitted into egui's framebuffer. No extra copy
//!   through the CPU, mpv does scaling on the GPU, hardware decoding stays on.
//! - **Software** (`--probe`, tests, snapshots): mpv renders RGBA into a CPU buffer. Slow, but
//!   needs no window or GPU context, so it can prove decoding works headlessly.

pub mod ffi;
mod gl;

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use anyhow::{Result, anyhow};

use ffi::*;
pub use gl::GetProcAddress;

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerOptions {
    /// Start closer to the live edge with a smaller buffer.
    pub low_latency: bool,
    /// 0..=100
    pub volume: f64,
    pub muted: bool,
    /// `hwdec` mpv option, e.g. `auto-safe`, `auto-copy-safe`, `no`.
    pub hwdec: String,
}

impl Default for PlayerOptions {
    fn default() -> Self {
        Self {
            low_latency: true,
            volume: 60.0,
            muted: false,
            hwdec: "auto-safe".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    Loading,
    Playing,
    Buffering,
    Ended,
    Error(String),
}

/// Snapshot of what mpv reports, updated by the event thread.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerState {
    pub status: Status,
    pub paused: bool,
    pub volume: f64,
    pub muted: bool,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub cache_secs: f64,
    pub dropped_frames: i64,
    pub hwdec: String,
    pub video_codec: String,
}

pub(crate) struct Handle {
    pub api: Arc<Api>,
    pub mpv: *mut mpv_handle,
}
// mpv_handle is documented thread-safe for the client API.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

type RepaintFn = Box<dyn Fn() + Send + Sync>;

/// Shared between the mpv update callback and whoever renders.
pub(crate) struct Notify {
    pub repaint: RepaintFn,
    pub pending: Mutex<bool>,
    pub cv: Condvar,
    pub updates: AtomicU64,
}

unsafe extern "C" fn on_render_update(ctx: *mut c_void) {
    // Called from an mpv thread. Must not call back into mpv.
    let n = unsafe { &*(ctx as *const Notify) };
    n.updates.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut p) = n.pending.lock() {
        *p = true;
    }
    n.cv.notify_all();
    (n.repaint)();
}

pub struct Player {
    h: Arc<Handle>,
    state: Arc<Mutex<PlayerState>>,
    notify: Arc<Notify>,
    gl: Arc<Mutex<gl::GlVideo>>,
    sw: Mutex<Option<SwRenderer>>,
    events: Option<JoinHandle<()>>,
    quit: Arc<AtomicBool>,
    options: Mutex<PlayerOptions>,
    current_url: Mutex<Option<String>>,
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

impl Handle {
    fn set_option(&self, k: &str, v: &str) {
        let r =
            unsafe { (self.api.set_option_string)(self.mpv, cstr(k).as_ptr(), cstr(v).as_ptr()) };
        if r < 0 {
            log::warn!("mpv option {k}={v}: {}", self.api.err(r));
        }
    }
    pub fn set_prop(&self, k: &str, v: &str) {
        let r =
            unsafe { (self.api.set_property_string)(self.mpv, cstr(k).as_ptr(), cstr(v).as_ptr()) };
        if r < 0 {
            log::warn!("mpv property {k}={v}: {}", self.api.err(r));
        }
    }
    fn command(&self, args: &[&str]) {
        let owned: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let r = unsafe { (self.api.command_async)(self.mpv, 0, ptrs.as_mut_ptr()) };
        if r < 0 {
            log::warn!("mpv command {args:?}: {}", self.api.err(r));
        }
    }
}

impl Player {
    /// Load libmpv and create an idle player. `repaint` is called (from an mpv thread)
    /// whenever a new video frame is ready.
    pub fn new(
        options: PlayerOptions,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> Result<Player> {
        let api = Arc::new(Api::load()?);
        log::info!("libmpv {} loaded from {}", api.version_string(), api.path);
        let mpv = unsafe { (api.create)() };
        if mpv.is_null() {
            return Err(anyhow!("mpv_create failed"));
        }
        let h = Arc::new(Handle {
            api: api.clone(),
            mpv,
        });

        // Embedded, quiet, no user config, no scripts, no youtube-dl, no OSD.
        for (k, v) in [
            ("vo", "libmpv"),
            ("config", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("osc", "no"),
            ("terminal", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("idle", "yes"),
            ("keep-open", "no"),
            ("user-agent", crate::net::USER_AGENT),
            // Live streams: forward cache only, bounded memory.
            ("cache", "yes"),
            ("demuxer-max-bytes", "48MiB"),
            ("demuxer-max-back-bytes", "0"),
            ("hwdec", options.hwdec.as_str()),
            ("volume-max", "100"),
        ] {
            h.set_option(k, v);
        }
        apply_latency(&h, options.low_latency, true);
        h.set_option("volume", &format!("{}", options.volume.clamp(0.0, 100.0)));
        h.set_option("mute", if options.muted { "yes" } else { "no" });
        // Power users / debugging: extra mpv options, `GLINT_MPV_OPTS="key=value;key=value"`.
        if let Ok(extra) = std::env::var("GLINT_MPV_OPTS") {
            for kv in extra.split(';').filter(|s| !s.trim().is_empty()) {
                let (k, v) = kv.split_once('=').unwrap_or((kv, "yes"));
                h.set_option(k.trim(), v.trim());
            }
        }

        let r = unsafe { (api.initialize)(mpv) };
        if r < 0 {
            unsafe { (api.terminate_destroy)(mpv) };
            return Err(anyhow!("mpv_initialize: {}", api.err(r)));
        }
        unsafe { (api.request_log_messages)(mpv, c"warn".as_ptr()) };

        let props: [(&CStr, c_int); 12] = [
            (c"pause", MPV_FORMAT_FLAG),
            (c"volume", MPV_FORMAT_DOUBLE),
            (c"mute", MPV_FORMAT_FLAG),
            (c"paused-for-cache", MPV_FORMAT_FLAG),
            (c"core-idle", MPV_FORMAT_FLAG),
            (c"demuxer-cache-duration", MPV_FORMAT_DOUBLE),
            (c"width", MPV_FORMAT_INT64),
            (c"height", MPV_FORMAT_INT64),
            (c"container-fps", MPV_FORMAT_DOUBLE),
            (c"frame-drop-count", MPV_FORMAT_INT64),
            (c"hwdec-current", MPV_FORMAT_STRING),
            (c"video-codec", MPV_FORMAT_STRING),
        ];
        for (i, (name, fmt)) in props.iter().enumerate() {
            unsafe { (api.observe_property)(mpv, i as u64 + 1, name.as_ptr(), *fmt) };
        }

        let state = Arc::new(Mutex::new(PlayerState {
            volume: options.volume,
            muted: options.muted,
            ..Default::default()
        }));
        let quit = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify {
            repaint: Box::new(repaint),
            pending: Mutex::new(false),
            cv: Condvar::new(),
            updates: AtomicU64::new(0),
        });
        let events = {
            let h = h.clone();
            let state = state.clone();
            let quit = quit.clone();
            let notify = notify.clone();
            std::thread::Builder::new()
                .name("glint-mpv-events".into())
                .stack_size(256 * 1024)
                .spawn(move || event_loop(&h, &state, &quit, &notify))?
        };

        Ok(Player {
            gl: Arc::new(Mutex::new(gl::GlVideo::new(h.clone(), notify.clone()))),
            h,
            state,
            notify,
            sw: Mutex::new(None),
            events: Some(events),
            quit,
            options: Mutex::new(options),
            current_url: Mutex::new(None),
        })
    }

    pub fn libmpv_path(&self) -> &str {
        &self.h.api.path
    }

    pub fn load(&self, url: &str) {
        if let Ok(mut s) = self.state.lock() {
            s.status = Status::Loading;
        }
        if let Ok(mut u) = self.current_url.lock() {
            *u = Some(url.to_string());
        }
        self.h.command(&["loadfile", url, "replace"]);
        self.h.set_prop("pause", "no");
    }

    pub fn stop(&self) {
        if let Ok(mut u) = self.current_url.lock() {
            *u = None;
        }
        self.h.command(&["stop"]);
        if let Ok(mut s) = self.state.lock() {
            s.status = Status::Idle;
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.current_url
            .lock()
            .map(|u| u.is_some())
            .unwrap_or(false)
    }

    pub fn set_volume(&self, volume: f64) {
        let v = volume.clamp(0.0, 100.0);
        self.h.set_prop("volume", &format!("{v}"));
        if let Ok(mut o) = self.options.lock() {
            o.volume = v;
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.h.set_prop("mute", if muted { "yes" } else { "no" });
        if let Ok(mut o) = self.options.lock() {
            o.muted = muted;
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.h.set_prop("pause", if paused { "yes" } else { "no" });
    }

    /// Changing latency mode re-opens the current stream so the demuxer picks it up.
    pub fn set_low_latency(&self, on: bool) {
        apply_latency(&self.h, on, false);
        if let Ok(mut o) = self.options.lock() {
            o.low_latency = on;
        }
        let url = self.current_url.lock().ok().and_then(|u| u.clone());
        if let Some(url) = url {
            self.load(&url);
        }
    }

    pub fn options(&self) -> PlayerOptions {
        self.options.lock().map(|o| o.clone()).unwrap_or_default()
    }

    pub fn state(&self) -> PlayerState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Number of "new frame / redraw" notifications mpv sent so far.
    pub fn update_count(&self) -> u64 {
        self.notify.updates.load(Ordering::Relaxed)
    }

    /// egui paint callback that draws the current video frame into `rect` (OpenGL backend).
    /// `get_proc_address` comes from `eframe::CreationContext::get_proc_address`.
    pub fn paint_callback(
        &self,
        rect: egui::Rect,
        get_proc_address: GetProcAddress,
    ) -> egui::PaintCallback {
        let gl = self.gl.clone();
        egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                if let Ok(mut g) = gl.lock() {
                    g.paint(&info, painter, &get_proc_address);
                }
            })),
        }
    }

    /// Software-render the current frame at `w`x`h`. Blocks up to `timeout` waiting for mpv to
    /// signal a new frame. Returns `(image, was_new_frame)`.
    pub fn render_sw(
        &self,
        w: u32,
        h: u32,
        timeout: std::time::Duration,
    ) -> Result<(egui::ColorImage, bool)> {
        let mut guard = self.sw.lock().map_err(|_| anyhow!("sw lock"))?;
        if guard.is_none() {
            *guard = Some(SwRenderer::new(self.h.clone(), self.notify.clone())?);
        }
        let sw = guard.as_mut().expect("sw renderer");
        sw.wait(timeout);
        sw.render(w, h)
    }

    /// Frames rendered by the OpenGL path so far.
    pub fn gl_frames_rendered(&self) -> u64 {
        self.gl.lock().map(|g| g.frames_rendered).unwrap_or(0)
    }

    /// Ask the OpenGL path to read back the next painted frame; fetch it with [`Self::take_gl_readback`].
    pub fn request_gl_readback(&self) {
        if let Ok(mut g) = self.gl.lock() {
            g.readback_requested = true;
        }
    }

    pub fn take_gl_readback(&self) -> Option<egui::ColorImage> {
        self.gl.lock().ok().and_then(|mut g| g.readback.take())
    }

    /// Free GL resources. Call from `eframe::App::on_exit` with the GL context current.
    pub fn destroy_gl(&self, gl: Option<&eframe::glow::Context>) {
        if let Ok(mut g) = self.gl.lock() {
            g.destroy(gl);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Order matters: render contexts must be freed before the core is destroyed,
        // and nobody may be inside mpv_wait_event during mpv_terminate_destroy.
        if let Ok(mut g) = self.gl.lock() {
            g.destroy(None);
        }
        if let Ok(mut sw) = self.sw.lock() {
            sw.take();
        }
        self.quit.store(true, Ordering::SeqCst);
        unsafe { (self.h.api.wakeup)(self.h.mpv) };
        if let Some(t) = self.events.take() {
            let _ = t.join();
        }
        unsafe { (self.h.api.terminate_destroy)(self.h.mpv) };
    }
}

fn apply_latency(h: &Handle, low: bool, as_option: bool) {
    // Twitch serves 2 s segments. ffmpeg's HLS demuxer starts 3 segments behind the live edge
    // by default; low-latency mode starts at the last full segment and keeps a small buffer.
    // (Twitch's prefetch/LL-HLS segments are not used: ffmpeg ignores them.)
    let opts: [(&str, &str); 4] = if low {
        [
            ("demuxer-lavf-o", "live_start_index=-1"),
            ("demuxer-readahead-secs", "2"),
            ("cache-secs", "4"),
            ("video-latency-hacks", "yes"),
        ]
    } else {
        [
            ("demuxer-lavf-o", "live_start_index=-3"),
            ("demuxer-readahead-secs", "6"),
            ("cache-secs", "12"),
            ("video-latency-hacks", "no"),
        ]
    };
    for (k, v) in opts {
        if as_option {
            h.set_option(k, v);
        } else {
            h.set_prop(k, v);
        }
    }
}

fn event_loop(h: &Handle, state: &Mutex<PlayerState>, quit: &AtomicBool, notify: &Notify) {
    while !quit.load(Ordering::SeqCst) {
        let ev = unsafe { (h.api.wait_event)(h.mpv, -1.0) };
        if ev.is_null() {
            continue;
        }
        let ev = unsafe { &*ev };
        let mut changed = true;
        match ev.event_id {
            MPV_EVENT_NONE => changed = false,
            MPV_EVENT_SHUTDOWN => break,
            MPV_EVENT_LOG_MESSAGE => {
                changed = false;
                let m = unsafe { &*(ev.data as *const mpv_event_log_message) };
                let s = |p: *const c_char| unsafe { CStr::from_ptr(p).to_string_lossy() };
                log::warn!("mpv[{}] {}", s(m.prefix), s(m.text).trim_end());
            }
            MPV_EVENT_START_FILE => set(state, |s| s.status = Status::Loading),
            MPV_EVENT_FILE_LOADED | MPV_EVENT_PLAYBACK_RESTART => {
                set(state, |s| s.status = Status::Playing)
            }
            MPV_EVENT_END_FILE => {
                let e = unsafe { &*(ev.data as *const mpv_event_end_file) };
                match e.reason {
                    MPV_END_FILE_REASON_ERROR => {
                        let msg = h.api.err(e.error);
                        set(state, |s| s.status = Status::Error(msg.clone()));
                    }
                    MPV_END_FILE_REASON_EOF => set(state, |s| s.status = Status::Ended),
                    _ => {}
                }
            }
            MPV_EVENT_PROPERTY_CHANGE => {
                let p = unsafe { &*(ev.data as *const mpv_event_property) };
                let name = unsafe { CStr::from_ptr(p.name).to_string_lossy() };
                apply_property(state, &name, p);
            }
            _ => changed = false,
        }
        if changed {
            (notify.repaint)();
        }
    }
}

fn set(state: &Mutex<PlayerState>, f: impl FnOnce(&mut PlayerState)) {
    if let Ok(mut s) = state.lock() {
        f(&mut s);
    }
}

fn apply_property(state: &Mutex<PlayerState>, name: &str, p: &mpv_event_property) {
    let flag = || {
        (p.format == MPV_FORMAT_FLAG && !p.data.is_null())
            .then(|| unsafe { *(p.data as *const c_int) } != 0)
    };
    let dbl = || {
        (p.format == MPV_FORMAT_DOUBLE && !p.data.is_null())
            .then(|| unsafe { *(p.data as *const f64) })
    };
    let int = || {
        (p.format == MPV_FORMAT_INT64 && !p.data.is_null())
            .then(|| unsafe { *(p.data as *const i64) })
    };
    let string = || {
        (p.format == MPV_FORMAT_STRING && !p.data.is_null()).then(|| unsafe {
            let sp = *(p.data as *const *const c_char);
            if sp.is_null() {
                String::new()
            } else {
                CStr::from_ptr(sp).to_string_lossy().into_owned()
            }
        })
    };
    set(state, |s| match name {
        "pause" => s.paused = flag().unwrap_or(false),
        "volume" => s.volume = dbl().unwrap_or(s.volume),
        "mute" => s.muted = flag().unwrap_or(false),
        "paused-for-cache" => {
            if flag() == Some(true) {
                s.status = Status::Buffering;
            } else if s.status == Status::Buffering {
                s.status = Status::Playing;
            }
        }
        "demuxer-cache-duration" => s.cache_secs = dbl().unwrap_or(0.0),
        "width" => s.width = int().unwrap_or(0),
        "height" => s.height = int().unwrap_or(0),
        "container-fps" => s.fps = dbl().unwrap_or(0.0),
        "frame-drop-count" => s.dropped_frames = int().unwrap_or(0),
        "hwdec-current" => s.hwdec = string().unwrap_or_default(),
        "video-codec" => s.video_codec = string().unwrap_or_default(),
        _ => {}
    });
}

/// mpv's software renderer writing into a 64-byte aligned RGBA buffer.
struct SwRenderer {
    h: Arc<Handle>,
    ctx: *mut mpv_render_context,
    notify: Arc<Notify>,
    buf: Vec<u8>,
}
unsafe impl Send for SwRenderer {}

impl SwRenderer {
    fn new(h: Arc<Handle>, notify: Arc<Notify>) -> Result<Self> {
        let mut ctx: *mut mpv_render_context = std::ptr::null_mut();
        let mut params = [
            mpv_render_param {
                type_: MPV_RENDER_PARAM_API_TYPE,
                data: c"sw".as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let r = unsafe { (h.api.render_context_create)(&mut ctx, h.mpv, params.as_mut_ptr()) };
        if r < 0 {
            return Err(anyhow!("mpv sw render context: {}", h.api.err(r)));
        }
        unsafe {
            (h.api.render_context_set_update_callback)(
                ctx,
                Some(on_render_update),
                Arc::as_ptr(&notify) as *mut c_void,
            )
        };
        Ok(Self {
            h,
            ctx,
            notify,
            buf: Vec::new(),
        })
    }

    fn wait(&self, timeout: std::time::Duration) {
        let Ok(mut pending) = self.notify.pending.lock() else {
            return;
        };
        if !*pending {
            pending = match self.notify.cv.wait_timeout(pending, timeout) {
                Ok((p, _)) => p,
                Err(_) => return,
            };
        }
        *pending = false;
    }

    fn render(&mut self, w: u32, h: u32) -> Result<(egui::ColorImage, bool)> {
        let flags = unsafe { (self.h.api.render_context_update)(self.ctx) };
        let new_frame = flags & MPV_RENDER_UPDATE_FRAME != 0;
        let stride = (w as usize * 4).div_ceil(64) * 64;
        // Over-allocate so we can hand mpv a 64-byte aligned pointer.
        let need = stride * h as usize + 64;
        if self.buf.len() != need {
            self.buf = vec![0u8; need];
        }
        let off = self.buf.as_ptr().align_offset(64);
        let ptr = unsafe { self.buf.as_mut_ptr().add(off) };
        let mut size: [c_int; 2] = [w as c_int, h as c_int];
        let mut stride_v: usize = stride;
        let mut params = [
            mpv_render_param {
                type_: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_SW_FORMAT,
                data: c"rgb0".as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride_v as *mut usize).cast(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_SW_POINTER,
                data: ptr.cast(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let r = unsafe { (self.h.api.render_context_render)(self.ctx, params.as_mut_ptr()) };
        if r < 0 {
            return Err(anyhow!("mpv sw render: {}", self.h.api.err(r)));
        }
        let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
        for y in 0..h as usize {
            let row = &self.buf[off + y * stride..off + y * stride + w as usize * 4];
            for px in row.chunks_exact(4) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        Ok((
            egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba),
            new_frame,
        ))
    }
}

impl Drop for SwRenderer {
    fn drop(&mut self) {
        unsafe { (self.h.api.render_context_free)(self.ctx) };
    }
}
