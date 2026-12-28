#![expect(unsafe_code, reason = "calls OpenGL")]

use std::sync::Arc;

use glow::HasContext;

use crate::player::PlayerError;
use crate::remote::Remote;

/// The pictures of a decoder in another process, as a texture that an interface can put below its controls.
///
/// The context has to be current whenever this is used, and when it is dropped.
pub struct RemoteScreen {
    gl: Arc<glow::Context>,
    remote: Remote,
    texture: glow::Texture,
    size: (u32, u32),
}

fn refused(reason: String) -> PlayerError {
    PlayerError::Refused("to draw".to_owned(), reason)
}

impl RemoteScreen {
    /// Makes a texture for the pictures of `remote`.
    pub fn new(remote: Remote, gl: Arc<glow::Context>) -> Result<Self, PlayerError> {
        // SAFETY: the context is current, and the names come from it.
        let texture = unsafe {
            let texture = gl.create_texture().map_err(refused)?;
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
            texture
        };
        Ok(Self {
            gl,
            remote,
            texture,
            size: (0, 0),
        })
    }

    /// The texture. Its first line is the top of the picture.
    pub fn texture(&self) -> glow::Texture {
        self.texture
    }

    /// Asks for pictures of this size, and takes the newest one if there is one. Gives whether it did.
    pub fn update(&mut self, width: i32, height: i32) -> Result<bool, PlayerError> {
        self.remote.set_size(
            u32::try_from(width.clamp(1, 16_384)).unwrap_or(1),
            u32::try_from(height.clamp(1, 16_384)).unwrap_or(1),
        );
        let (gl, texture, size) = (&self.gl, self.texture, &mut self.size);
        let taken = self.remote.with_picture(|width, height, pixels| {
            let (Ok(columns), Ok(lines)) = (i32::try_from(width), i32::try_from(height)) else {
                return Err(refused("too large".to_owned()));
            };
            // SAFETY: the context is current. The picture has four bytes for each pixel, which `with_picture` checked.
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
                if *size == (width, height) {
                    gl.tex_sub_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        0,
                        0,
                        columns,
                        lines,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(pixels)),
                    );
                } else {
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8.cast_signed(),
                        columns,
                        lines,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(pixels)),
                    );
                    *size = (width, height);
                }
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            Ok(())
        });
        taken.transpose().map(|taken| taken.is_some())
    }
}

impl Drop for RemoteScreen {
    fn drop(&mut self) {
        // SAFETY: the context is current, and nothing uses the name after this.
        unsafe { self.gl.delete_texture(self.texture) };
    }
}
