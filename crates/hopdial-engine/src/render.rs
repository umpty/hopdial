#![expect(unsafe_code, reason = "calls the render interface of libmpv")]

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;
use std::sync::Arc;

use raw_window_handle::{DisplayHandle, RawDisplayHandle, XlibDisplayHandle};

use crate::library::{Handle, RawParam};
use crate::player::{Core, Player, PlayerError, Wake, wake};

const API_TYPE: c_int = 1;
const OPENGL_INIT: c_int = 2;
const OPENGL_FBO: c_int = 3;
const FLIP_Y: c_int = 4;
const BLOCK_FOR_TARGET_TIME: c_int = 12;
const X11_DISPLAY: c_int = 8;
const WL_DISPLAY: c_int = 9;
const SW_SIZE: c_int = 17;
const SW_FORMAT: c_int = 18;
const SW_STRIDE: c_int = 19;
const SW_POINTER: c_int = 20;
const NEW_FRAME: u64 = 1;

/// Finds the functions of OpenGL by their name.
pub type Lookup<'a> = &'a dyn Fn(&CStr) -> *const c_void;

/// Where pictures are drawn.
pub enum Target<'a> {
    /// With OpenGL, in the context that is current when the renderer is made and each time it draws.
    OpenGl {
        /// Finds the functions of the current context.
        lookup: Lookup<'a>,
        /// The display, for decoders of Linux that hand over pictures through it.
        display: Option<DisplayHandle<'a>>,
    },
    /// Into memory.
    Memory,
}

/// One picture to draw.
pub enum Frame<'a> {
    /// Into a framebuffer of OpenGL, with the first line at the top of a texture.
    OpenGl {
        /// The number of the framebuffer.
        framebuffer: i32,
        /// Its width.
        width: i32,
        /// Its height.
        height: i32,
    },
    /// Into memory: four bytes for each pixel, red first.
    Memory {
        /// The pixels, line by line.
        pixels: &'a mut [u8],
        /// The width.
        width: usize,
        /// The height.
        height: usize,
    },
}

/// Draws the pictures of a player.
pub struct Renderer {
    context: Handle,
    is_opengl: bool,
    wake: Box<Wake>,
    core: Arc<Core>,
}

// SAFETY: the render interface may be used from any thread, as long as it is not used from two at the same time, which
// `&mut self` and the absence of `Sync` keep apart.
unsafe impl Send for Renderer {}

#[repr(C)]
struct OpenGlInit {
    lookup: unsafe extern "C" fn(*mut c_void, *const c_char) -> *const c_void,
    context: *mut c_void,
}

#[repr(C)]
struct OpenGlTarget {
    framebuffer: c_int,
    width: c_int,
    height: c_int,
    format: c_int,
}

unsafe extern "C" fn find(context: *mut c_void, name: *const c_char) -> *const c_void {
    // SAFETY: `context` is the lookup that lives until the renderer was made, and the engine asks only until then.
    let lookup = unsafe { &*context.cast::<Lookup<'_>>() };
    // SAFETY: the engine gives a text that ends in zero.
    lookup(unsafe { CStr::from_ptr(name) })
}

impl Renderer {
    /// Makes a renderer. `wake_up` is called from any thread when there may be a new picture.
    ///
    /// With OpenGL the context has to be current, here and in every later call until the renderer is dropped. A wrong
    /// context draws nothing or the wrong thing.
    pub fn new(
        player: &Player,
        target: &Target<'_>,
        wake_up: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, PlayerError> {
        let core = Arc::clone(&player.core);
        let functions = &core.library.functions;
        let mut context: Handle = ptr::null_mut();
        let mut params = Vec::new();
        let mut push = |kind, data: *mut c_void| params.push(RawParam { kind, data });
        let mut init;
        match target {
            Target::OpenGl { lookup, display } => {
                init = OpenGlInit {
                    lookup: find,
                    context: ptr::from_ref(lookup).cast_mut().cast(),
                };
                push(API_TYPE, c"opengl".as_ptr().cast_mut().cast());
                push(OPENGL_INIT, (&raw mut init).cast());
                match display.map(|display| display.as_raw()) {
                    Some(RawDisplayHandle::Xlib(XlibDisplayHandle {
                        display: Some(display),
                        ..
                    })) => {
                        push(X11_DISPLAY, display.as_ptr());
                    }
                    Some(RawDisplayHandle::Wayland(handle)) => {
                        push(WL_DISPLAY, handle.display.as_ptr());
                    }
                    _ => {}
                }
            }
            Target::Memory => push(API_TYPE, c"sw".as_ptr().cast_mut().cast()),
        }
        push(0, ptr::null_mut());
        // SAFETY: the list ends with an empty one, and everything it points to lives during the call.
        let result = unsafe {
            (functions.mpv_render_context_create)(
                &raw mut context,
                core.handle,
                params.as_mut_ptr(),
            )
        };
        core.check("to draw", result)?;
        let wake_box = Box::new(Wake(Box::new(wake_up)));
        // SAFETY: the box lives until the context was freed.
        unsafe {
            let data = ptr::from_ref::<Wake>(&wake_box).cast_mut().cast();
            (functions.mpv_render_context_set_update_callback)(context, Some(wake), data);
        }
        Ok(Self {
            context,
            is_opengl: matches!(target, Target::OpenGl { .. }),
            wake: wake_box,
            core,
        })
    }

    /// Whether there is a new picture to draw.
    pub fn has_new(&self) -> bool {
        // SAFETY: the context is alive.
        let flags =
            unsafe { (self.core.library.functions.mpv_render_context_update)(self.context) };
        flags & NEW_FRAME != 0
    }

    /// Draws the current picture. Never waits for the time at which it should be seen.
    pub fn draw(&mut self, frame: Frame<'_>) -> Result<(), PlayerError> {
        let mut no: c_int = 0;
        let mut yes: c_int = 1;
        match frame {
            Frame::OpenGl {
                framebuffer,
                width,
                height,
            } if self.is_opengl => {
                let mut target = OpenGlTarget {
                    framebuffer,
                    width,
                    height,
                    format: 0,
                };
                self.render(&mut [
                    RawParam {
                        kind: OPENGL_FBO,
                        data: (&raw mut target).cast(),
                    },
                    RawParam {
                        kind: FLIP_Y,
                        data: (&raw mut yes).cast(),
                    },
                    RawParam {
                        kind: BLOCK_FOR_TARGET_TIME,
                        data: (&raw mut no).cast(),
                    },
                    RawParam {
                        kind: 0,
                        data: ptr::null_mut(),
                    },
                ])
            }
            Frame::Memory {
                pixels,
                width,
                height,
            } if !self.is_opengl => {
                let mut stride = width * 4;
                let (Ok(columns), Ok(lines)) = (c_int::try_from(width), c_int::try_from(height))
                else {
                    return Err(PlayerError::Refused("to draw".into(), "too large".into()));
                };
                if pixels.len() < stride * height || width == 0 || height == 0 {
                    return Err(PlayerError::Refused("to draw".into(), "no room".into()));
                }
                let mut size = [columns, lines];
                self.render(&mut [
                    RawParam {
                        kind: SW_SIZE,
                        data: size.as_mut_ptr().cast(),
                    },
                    RawParam {
                        kind: SW_FORMAT,
                        data: c"rgb0".as_ptr().cast_mut().cast(),
                    },
                    RawParam {
                        kind: SW_STRIDE,
                        data: (&raw mut stride).cast(),
                    },
                    RawParam {
                        kind: SW_POINTER,
                        data: pixels.as_mut_ptr().cast(),
                    },
                    RawParam {
                        kind: BLOCK_FOR_TARGET_TIME,
                        data: (&raw mut no).cast(),
                    },
                    RawParam {
                        kind: 0,
                        data: ptr::null_mut(),
                    },
                ])
            }
            _ => Err(PlayerError::Refused(
                "to draw".into(),
                "the wrong kind of target".into(),
            )),
        }
    }

    fn render(&mut self, params: &mut [RawParam]) -> Result<(), PlayerError> {
        // SAFETY: the list ends with an empty one, and what it points to lives in the caller during the call. The room
        // for the pixels was checked there.
        let result = unsafe {
            (self.core.library.functions.mpv_render_context_render)(
                self.context,
                params.as_mut_ptr(),
            )
        };
        self.core.check("to draw", result)
    }

    /// Says that what was drawn is on the screen now, which keeps picture and sound together.
    pub fn shown(&self) {
        // SAFETY: the context is alive.
        unsafe { (self.core.library.functions.mpv_render_context_report_swap)(self.context) }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: the context is alive and not used after this. After the first call nobody calls the box any more.
        unsafe {
            (self
                .core
                .library
                .functions
                .mpv_render_context_set_update_callback)(
                self.context, None, ptr::null_mut()
            );
            (self.core.library.functions.mpv_render_context_free)(self.context);
        }
        let _ = &self.wake;
    }
}
