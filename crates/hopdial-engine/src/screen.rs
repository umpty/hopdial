#![expect(unsafe_code, reason = "calls OpenGL")]

use std::sync::Arc;

use glow::HasContext;
use raw_window_handle::DisplayHandle;

use crate::player::{Player, PlayerError};
use crate::render::{Frame, Lookup, Renderer, Target};

/// The picture of a player as a texture, which an interface that draws with OpenGL can put below its controls.
///
/// The context has to be current whenever this is used, and when it is dropped.
pub struct Screen {
    gl: Arc<glow::Context>,
    // Before the texture, because it draws into it.
    renderer: Renderer,
    texture: glow::Texture,
    framebuffer: glow::Framebuffer,
    size: (i32, i32),
    is_drawn: bool,
}

fn refused(reason: String) -> PlayerError {
    PlayerError::Refused("to draw".to_owned(), reason)
}

/// Parts of the names of renderers that draw with the processor.
const WITHOUT_A_CARD: [&str; 5] = ["llvmpipe", "softpipe", "software", "swiftshader", "warp"];

/// Without a video card the better scaling of the engine is too slow. Mesa also draws it black in a part of the runs,
/// for as long as the program lives.
fn scale_simply(player: &Player, gl: &glow::Context) -> Result<(), PlayerError> {
    // SAFETY: the context is current.
    let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) }.to_lowercase();
    if WITHOUT_A_CARD.iter().any(|name| renderer.contains(name)) {
        for scaler in ["scale", "cscale", "dscale"] {
            player.set(scaler, "bilinear")?;
        }
    }
    Ok(())
}

impl Screen {
    /// Makes a texture for the pictures of `player`. `wake_up` is called from any thread when there may be a new one.
    pub fn new(
        player: &Player,
        gl: Arc<glow::Context>,
        lookup: Lookup<'_>,
        display: Option<DisplayHandle<'_>>,
        wake_up: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, PlayerError> {
        scale_simply(player, &gl)?;
        let renderer = Renderer::new(player, &Target::OpenGl { lookup, display }, wake_up)?;
        // SAFETY: the context is current, and the names come from it.
        let (texture, framebuffer) = unsafe {
            let texture = gl.create_texture().map_err(refused)?;
            let framebuffer = gl.create_framebuffer().map_err(refused)?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value.cast_signed());
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            (texture, framebuffer)
        };
        Ok(Self {
            gl,
            renderer,
            texture,
            framebuffer,
            size: (0, 0),
            is_drawn: false,
        })
    }

    /// The texture. Its first line is the top of the picture.
    pub fn texture(&self) -> glow::Texture {
        self.texture
    }

    /// Draws when there is a new picture or another size. Gives whether it did.
    pub fn update(&mut self, width: i32, height: i32) -> Result<bool, PlayerError> {
        let size = (width.clamp(1, 16_384), height.clamp(1, 16_384));
        let is_new = self.renderer.has_new();
        if self.size != size {
            self.resize(size)?;
        } else if !is_new && self.is_drawn {
            return Ok(false);
        }
        let framebuffer =
            i32::try_from(self.framebuffer.0.get()).map_err(|_| refused(String::new()))?;
        self.renderer.draw(Frame::OpenGl {
            framebuffer,
            width: size.0,
            height: size.1,
        })?;
        // SAFETY: the context is current.
        unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
        self.is_drawn = true;
        Ok(is_new)
    }

    fn resize(&mut self, size: (i32, i32)) -> Result<(), PlayerError> {
        let gl = &self.gl;
        // SAFETY: the context is current, and both names were made in it.
        let status = unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8.cast_signed(),
                size.0,
                size.1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.texture),
                0,
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            status
        };
        if status != glow::FRAMEBUFFER_COMPLETE {
            return Err(refused(format!("framebuffer {status:#x}")));
        }
        self.size = size;
        Ok(())
    }

    /// Says that the last picture is on the screen now.
    pub fn shown(&self) {
        self.renderer.shown();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: the context is current, and nothing uses the names after this.
        unsafe {
            self.gl.delete_framebuffer(self.framebuffer);
            self.gl.delete_texture(self.texture);
        }
    }
}
