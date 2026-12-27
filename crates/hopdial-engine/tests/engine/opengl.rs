#![expect(unsafe_code, reason = "makes a context of OpenGL without a window")]

use std::ffi::CStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glow::HasContext;
use glutin::api::egl as system;
use glutin::config::{ConfigSurfaceTypes, ConfigTemplateBuilder};
use glutin::context::ContextAttributesBuilder;
use glutin::display::GlDisplay;
use hopdial_engine::Screen;
use hopdial_lab::{Behaviour, Lab, media};

use crate::player;

type Display = system::display::Display;
type Context = system::context::PossiblyCurrentContext;

fn display() -> Display {
    let device = system::device::Device::query_devices()
        .expect("the tests need EGL")
        .next()
        .expect("the tests need EGL");
    // SAFETY: a device lives as long as the program.
    unsafe { Display::with_device(&device, None) }.expect("the tests need EGL")
}

/// A context without a window, which is current as long as it lives.
fn context(display: &Display) -> Context {
    let template = ConfigTemplateBuilder::new()
        .with_surface_type(ConfigSurfaceTypes::empty())
        .build();
    // SAFETY: there is no window that the configuration would have to fit.
    let config = unsafe { display.find_configs(template) }
        .expect("the tests need EGL")
        .next()
        .expect("there is a configuration");
    let attributes = ContextAttributesBuilder::new().build(None);
    // SAFETY: as above.
    let context =
        unsafe { display.create_context(&config, &attributes) }.expect("the tests need EGL");
    context
        .make_current_surfaceless()
        .expect("the tests need EGL")
}

#[test]
fn draws_into_a_texture_between_the_drawings_of_the_interface() {
    let lab = Lab::new();
    lab.plays(media::LIVE, media::SECONDS);
    lab.stream("/live/1", Behaviour::Fine);
    let display = display();
    let _context = context(&display);
    let find = |name: &CStr| display.get_proc_address(name);
    // SAFETY: the context is current.
    let gl = Arc::new(unsafe { glow::Context::from_loader_function_cstr(find) });
    let mut player = player();
    let mut screen = Screen::new(&player, Arc::clone(&gl), &find, None, || ()).unwrap();
    // The tests draw with Mesa, which makes a black picture of the better scaling in a part of the runs.
    assert_eq!(player.get("scale").as_deref(), Some("bilinear"));
    player
        .command(&["loadfile", &lab.address("/live/1")])
        .unwrap();
    let start = Instant::now();
    let mut seen = Vec::new();
    while start.elapsed() < Duration::from_secs(30) && seen.len() < 60 {
        player.next_event(0.005);
        // SAFETY: the context is current. This is how the interface leaves it behind.
        unsafe {
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(0, 0, 4, 4);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        }
        if screen.update(320, 180).unwrap() {
            seen.push(middle(&gl, screen.texture()));
        }
    }
    assert_eq!(seen.len(), 60, "{seen:?}");
    let grey = seen
        .iter()
        .filter(|bright| (100..200).contains(*bright))
        .count();
    let white = seen.iter().filter(|bright| **bright > 200).count();
    assert!(grey > 40 && white > 0, "{seen:?}");
}

/// How bright the middle of a texture is.
fn middle(gl: &glow::Context, texture: glow::Texture) -> u8 {
    // SAFETY: the context is current, and the texture belongs to it.
    unsafe {
        let framebuffer = gl.create_framebuffer().expect("the context is current");
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(texture),
            0,
        );
        let mut pixel = [0; 4];
        gl.read_pixels(
            160,
            90,
            1,
            1,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut pixel)),
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.delete_framebuffer(framebuffer);
        pixel[0]
    }
}
