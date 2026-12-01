//! libmpv C API, loaded at runtime with `libloading`.
//!
//! Loading at runtime (instead of linking) means glint starts and its chat/home screens work
//! even when libmpv is missing, and no import library is needed at build time on Windows.
//! Only the handful of functions glint uses are bound.

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::path::PathBuf;

use anyhow::{Result, anyhow};

#[repr(C)]
pub struct mpv_handle {
    _p: [u8; 0],
}
#[repr(C)]
pub struct mpv_render_context {
    _p: [u8; 0],
}

#[repr(C)]
pub struct mpv_event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_property {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_end_file {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub struct mpv_event_log_message {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

#[repr(C)]
pub struct mpv_render_param {
    pub type_: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_opengl_init_params {
    pub get_proc_address: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct mpv_opengl_fbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

// mpv_format
pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

// mpv_event_id
pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_LOG_MESSAGE: c_int = 2;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

// mpv_end_file_reason
pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;

// mpv_render_param_type
pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
pub const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
pub const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

pub const MPV_RENDER_UPDATE_FRAME: u64 = 1;

pub type UpdateCb = unsafe extern "C" fn(*mut c_void);

/// Function table. Fields are copied out of the library; `_lib` keeps it loaded.
pub struct Api {
    _lib: libloading::Library,
    pub path: String,
    pub client_api_version: unsafe extern "C" fn() -> c_ulong,
    pub error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub free: unsafe extern "C" fn(*mut c_void),
    pub create: unsafe extern "C" fn() -> *mut mpv_handle,
    pub initialize: unsafe extern "C" fn(*mut mpv_handle) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(*mut mpv_handle),
    pub set_option_string:
        unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int,
    pub set_property_string:
        unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int,
    pub set_property:
        unsafe extern "C" fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int,
    pub get_property:
        unsafe extern "C" fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int,
    pub command_async: unsafe extern "C" fn(*mut mpv_handle, u64, *mut *const c_char) -> c_int,
    pub observe_property: unsafe extern "C" fn(*mut mpv_handle, u64, *const c_char, c_int) -> c_int,
    pub request_log_messages: unsafe extern "C" fn(*mut mpv_handle, *const c_char) -> c_int,
    pub wait_event: unsafe extern "C" fn(*mut mpv_handle, f64) -> *mut mpv_event,
    pub wakeup: unsafe extern "C" fn(*mut mpv_handle),
    pub render_context_create: unsafe extern "C" fn(
        *mut *mut mpv_render_context,
        *mut mpv_handle,
        *mut mpv_render_param,
    ) -> c_int,
    pub render_context_set_update_callback:
        unsafe extern "C" fn(*mut mpv_render_context, Option<UpdateCb>, *mut c_void),
    pub render_context_update: unsafe extern "C" fn(*mut mpv_render_context) -> u64,
    pub render_context_render:
        unsafe extern "C" fn(*mut mpv_render_context, *mut mpv_render_param) -> c_int,
    pub render_context_report_swap: unsafe extern "C" fn(*mut mpv_render_context),
    pub render_context_free: unsafe extern "C" fn(*mut mpv_render_context),
}

// The function pointers are plain C functions; libmpv is thread-safe for these calls.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

/// File names tried, in order, next to the executable and then via the OS search path.
pub fn candidate_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"]
    } else if cfg!(target_os = "macos") {
        &["libmpv.2.dylib", "libmpv.dylib"]
    } else {
        &["libmpv.so.2", "libmpv.so.1", "libmpv.so"]
    }
}

fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("GLINT_LIBMPV") {
        out.push(PathBuf::from(p));
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    for name in candidate_names() {
        if let Some(dir) = &exe_dir {
            out.push(dir.join(name));
            if cfg!(target_os = "macos") {
                // glint.app/Contents/MacOS/glint -> glint.app/Contents/Frameworks/
                out.push(dir.join("../Frameworks").join(name));
            }
        }
        if cfg!(target_os = "macos") {
            out.push(PathBuf::from("/opt/homebrew/lib").join(name));
            out.push(PathBuf::from("/usr/local/lib").join(name));
        }
        // Bare name: let the OS loader search (PATH / LD_LIBRARY_PATH / ldconfig).
        out.push(PathBuf::from(name));
    }
    out
}

macro_rules! sym {
    ($lib:expr, $name:literal) => {{
        let s: libloading::Symbol<'_, _> = unsafe { $lib.get(concat!($name, "\0").as_bytes()) }
            .map_err(|e| anyhow!("libmpv is missing symbol {}: {e}", $name))?;
        *s
    }};
}

impl Api {
    pub fn load() -> Result<Api> {
        let mut errors = Vec::new();
        for path in candidate_paths() {
            // SAFETY: loading libmpv runs its initializers; it is a well-known C library.
            match unsafe { libloading::Library::new(&path) } {
                Ok(lib) => return Self::from_lib(lib, path.display().to_string()),
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        Err(anyhow!(
            "libmpv not found. Put {} next to glint, install mpv/libmpv, or set GLINT_LIBMPV.\nTried:\n{}",
            candidate_names()[0],
            errors.join("\n")
        ))
    }

    fn from_lib(lib: libloading::Library, path: String) -> Result<Api> {
        let api = Api {
            path,
            client_api_version: sym!(lib, "mpv_client_api_version"),
            error_string: sym!(lib, "mpv_error_string"),
            free: sym!(lib, "mpv_free"),
            create: sym!(lib, "mpv_create"),
            initialize: sym!(lib, "mpv_initialize"),
            terminate_destroy: sym!(lib, "mpv_terminate_destroy"),
            set_option_string: sym!(lib, "mpv_set_option_string"),
            set_property_string: sym!(lib, "mpv_set_property_string"),
            set_property: sym!(lib, "mpv_set_property"),
            get_property: sym!(lib, "mpv_get_property"),
            command_async: sym!(lib, "mpv_command_async"),
            observe_property: sym!(lib, "mpv_observe_property"),
            request_log_messages: sym!(lib, "mpv_request_log_messages"),
            wait_event: sym!(lib, "mpv_wait_event"),
            wakeup: sym!(lib, "mpv_wakeup"),
            render_context_create: sym!(lib, "mpv_render_context_create"),
            render_context_set_update_callback: sym!(lib, "mpv_render_context_set_update_callback"),
            render_context_update: sym!(lib, "mpv_render_context_update"),
            render_context_render: sym!(lib, "mpv_render_context_render"),
            render_context_report_swap: sym!(lib, "mpv_render_context_report_swap"),
            render_context_free: sym!(lib, "mpv_render_context_free"),
            _lib: lib,
        };
        let v = unsafe { (api.client_api_version)() };
        if (v >> 16) < 2 {
            return Err(anyhow!(
                "libmpv client API {}.{} is too old (need 2.x)",
                v >> 16,
                v & 0xffff
            ));
        }
        Ok(api)
    }

    pub fn err(&self, code: c_int) -> String {
        if code >= 0 {
            return "ok".into();
        }
        unsafe {
            let p = (self.error_string)(code);
            if p.is_null() {
                format!("mpv error {code}")
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    pub fn version_string(&self) -> String {
        let v = unsafe { (self.client_api_version)() };
        format!("{}.{}", v >> 16, v & 0xffff)
    }
}
