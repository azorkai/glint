//! OpenGL render path: mpv -> our FBO -> blit into egui's framebuffer.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Arc;

use eframe::glow::{self, HasContext as _};

use super::ffi::*;
use super::{Handle, Notify, on_render_update};

pub type GetProcAddress = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

pub(crate) struct GlVideo {
    h: Arc<Handle>,
    notify: Arc<Notify>,
    ctx: *mut mpv_render_context,
    /// Boxed so the pointer handed to mpv stays valid.
    proc_box: Option<Box<GetProcAddress>>,
    fbo: Option<glow::Framebuffer>,
    tex: Option<glow::Texture>,
    size: (i32, i32),
    failed: bool,
    pub frames_rendered: u64,
    /// When set, the next paint reads the FBO back into RGBA (top row first).
    pub readback_requested: bool,
    pub readback: Option<egui::ColorImage>,
}
// Only touched from the GL (UI) thread inside paint callbacks; the Mutex serializes access.
unsafe impl Send for GlVideo {}

unsafe extern "C" fn get_proc(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    let f = unsafe { &*(ctx as *const GetProcAddress) };
    let name = unsafe { CStr::from_ptr(name) };
    f(name) as *mut c_void
}

impl GlVideo {
    pub fn new(h: Arc<Handle>, notify: Arc<Notify>) -> Self {
        Self {
            h,
            notify,
            ctx: std::ptr::null_mut(),
            proc_box: None,
            fbo: None,
            tex: None,
            size: (0, 0),
            failed: false,
            frames_rendered: 0,
            readback_requested: false,
            readback: None,
        }
    }

    fn ensure_ctx(&mut self, get_proc_address: &GetProcAddress) -> bool {
        if !self.ctx.is_null() {
            return true;
        }
        if self.failed {
            return false;
        }
        let proc_box = Box::new(get_proc_address.clone());
        let mut init = mpv_opengl_init_params {
            get_proc_address: Some(get_proc),
            get_proc_address_ctx: (&*proc_box as *const GetProcAddress) as *mut c_void,
        };
        let mut params = [
            mpv_render_param {
                type_: MPV_RENDER_PARAM_API_TYPE,
                data: c"opengl".as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut init as *mut mpv_opengl_init_params).cast(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let mut ctx: *mut mpv_render_context = std::ptr::null_mut();
        let r = unsafe {
            (self.h.api.render_context_create)(&mut ctx, self.h.mpv, params.as_mut_ptr())
        };
        if r < 0 {
            log::error!("mpv OpenGL render context: {}", self.h.api.err(r));
            self.failed = true;
            return false;
        }
        unsafe {
            (self.h.api.render_context_set_update_callback)(
                ctx,
                Some(on_render_update),
                Arc::as_ptr(&self.notify) as *mut c_void,
            )
        };
        self.ctx = ctx;
        self.proc_box = Some(proc_box);
        true
    }

    unsafe fn ensure_target(&mut self, gl: &glow::Context, w: i32, h: i32) -> bool {
        if self.fbo.is_some() && self.size == (w, h) {
            return false;
        }
        unsafe {
            if self.tex.is_none() {
                self.tex = gl.create_texture().ok();
            }
            if self.fbo.is_none() {
                self.fbo = gl.create_framebuffer().ok();
            }
            let (Some(tex), Some(fbo)) = (self.tex, self.fbo) else {
                return false;
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );
        }
        self.size = (w, h);
        true
    }

    pub fn paint(
        &mut self,
        info: &egui::PaintCallbackInfo,
        painter: &eframe::egui_glow::Painter,
        get_proc_address: &GetProcAddress,
    ) {
        if !self.ensure_ctx(get_proc_address) {
            return;
        }
        let gl = painter.gl();
        let vp = info.viewport_in_pixels();
        let (w, h) = (vp.width_px.max(1), vp.height_px.max(1));
        unsafe {
            let resized = self.ensure_target(gl, w, h);
            let Some(fbo) = self.fbo else { return };
            let flags = (self.h.api.render_context_update)(self.ctx);
            if resized || flags & MPV_RENDER_UPDATE_FRAME != 0 {
                let mut target = mpv_opengl_fbo {
                    fbo: fbo.0.get() as c_int,
                    w,
                    h,
                    internal_format: 0,
                };
                // Render "as if to a window" (bottom-left origin) so a 1:1 blit is upright.
                let mut flip: c_int = 1;
                let mut params = [
                    mpv_render_param {
                        type_: MPV_RENDER_PARAM_OPENGL_FBO,
                        data: (&mut target as *mut mpv_opengl_fbo).cast(),
                    },
                    mpv_render_param {
                        type_: MPV_RENDER_PARAM_FLIP_Y,
                        data: (&mut flip as *mut c_int).cast(),
                    },
                    mpv_render_param {
                        type_: MPV_RENDER_PARAM_INVALID,
                        data: std::ptr::null_mut(),
                    },
                ];
                let r = (self.h.api.render_context_render)(self.ctx, params.as_mut_ptr());
                if r < 0 {
                    log::warn!("mpv render: {}", self.h.api.err(r));
                } else {
                    self.frames_rendered += 1;
                }
            }
            if self.readback_requested {
                self.readback_requested = false;
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
                let mut px = vec![0u8; (w * h * 4) as usize];
                gl.read_pixels(
                    0,
                    0,
                    w,
                    h,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut px)),
                );
                // GL rows are bottom-up.
                let row = (w * 4) as usize;
                let mut flipped = Vec::with_capacity(px.len());
                for y in (0..h as usize).rev() {
                    flipped.extend_from_slice(&px[y * row..(y + 1) * row]);
                }
                for a in flipped.iter_mut().skip(3).step_by(4) {
                    *a = 255;
                }
                self.readback = Some(egui::ColorImage::from_rgba_unmultiplied(
                    [w as usize, h as usize],
                    &flipped,
                ));
            }
            let dst = painter.intermediate_fbo();
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, dst);
            gl.disable(glow::SCISSOR_TEST);
            gl.blit_framebuffer(
                0,
                0,
                w,
                h,
                vp.left_px,
                vp.from_bottom_px,
                vp.left_px + w,
                vp.from_bottom_px + h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, dst);
            (self.h.api.render_context_report_swap)(self.ctx);
        }
    }

    pub fn destroy(&mut self, gl: Option<&glow::Context>) {
        if !self.ctx.is_null() {
            unsafe { (self.h.api.render_context_free)(self.ctx) };
            self.ctx = std::ptr::null_mut();
        }
        if let Some(gl) = gl {
            unsafe {
                if let Some(f) = self.fbo.take() {
                    gl.delete_framebuffer(f);
                }
                if let Some(t) = self.tex.take() {
                    gl.delete_texture(t);
                }
            }
        }
        self.proc_box = None;
    }
}
