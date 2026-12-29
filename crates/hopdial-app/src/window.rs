use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use hopdial_engine::{Library, Screen};
#[cfg(unix)]
use hopdial_engine::{Remote, RemoteScreen, Settings, decoder_program};
use hopdial_keys::{Keys, Press};
use hopdial_net::Net;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::awake::Awake;
use crate::deck::{Engine, Post, options};
use crate::files::Files;
use crate::model::Model;
use crate::theme::{self, size};
use crate::view::{Look, Picture, Shape, open_named};

/// Where the pictures come from: the engine of this process, or the decoder, which is a process of its own.
enum Pictures {
    Here(Screen),
    #[cfg(unix)]
    Apart(RemoteScreen),
}

impl Pictures {
    fn texture(&self) -> eframe::glow::Texture {
        match self {
            Self::Here(screen) => screen.texture(),
            #[cfg(unix)]
            Self::Apart(screen) => screen.texture(),
        }
    }

    fn update(&mut self, width: i32, height: i32) -> bool {
        match self {
            Self::Here(screen) => screen.update(width, height).is_ok(),
            #[cfg(unix)]
            Self::Apart(screen) => screen.update(width, height).is_ok(),
        }
    }

    fn shown(&self) {
        match self {
            Self::Here(screen) => screen.shown(),
            #[cfg(unix)]
            Self::Apart(_) => {}
        }
    }
}

struct Window {
    model: Model,
    look: Look,
    screen: Pictures,
    texture: Option<egui::TextureId>,
    title: String,
    is_whole: bool,
    awake: Awake,
    keys: Option<Keys>,
    presses: Receiver<Press>,
}

/// Opens the window and stays until it is closed. `open` is a file, a list or an address to begin with.
pub fn run(open: Option<String>) -> Result<(), String> {
    // The decoder looks for the library itself, and says when it is not there.
    let library = if cfg!(target_os = "macos") {
        Library::is_there().map_err(|error| missing(&error.to_string()))?;
        None
    } else {
        Some(Arc::new(
            Library::load().map_err(|error| missing(&error.to_string()))?,
        ))
    };
    if cfg!(target_os = "linux") {
        look_for_a_screen()?;
    }
    let files = Files::of_the_system().ok_or("There is no home folder to keep anything in")?;
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_app_id("hopdial")
            .with_title("hopdial")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../../../packaging/icon.png"))
                    .unwrap_or_default(),
            )
            .with_inner_size(size::FIRST)
            .with_min_inner_size(size::LEAST),
        persist_window: false,
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "hopdial",
        options,
        Box::new(move |context| Ok(Box::new(Window::new(context, library, files, open)?))),
    )
    .map_err(|error| error.to_string())
}

/// What the window would only find out with a panic.
fn look_for_a_screen() -> Result<(), String> {
    let has = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if has("WAYLAND_DISPLAY") || has("WAYLAND_SOCKET") {
        return Ok(());
    }
    if !has("DISPLAY") {
        return Err("There is no screen to open a window on".to_owned());
    }
    if !hopdial_engine::is_installed(&["libxkbcommon-x11.so.0", "libxkbcommon-x11.so"]) {
        return Err("libxkbcommon-x11 is not installed. Install libxkbcommon-x11-0 (Debian, Ubuntu) or libxkbcommon-x11 (Fedora, Arch)".to_owned());
    }
    Ok(())
}

/// Shows why the program does not start, to somebody who did not start it from a terminal.
pub fn tell(error: &str) {
    if std::env::var_os("HOPDIAL_SILENT").is_none() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("hopdial")
            .set_description(error)
            .show();
    }
}

fn missing(error: &str) -> String {
    let help = if cfg!(target_os = "linux") {
        "Install libmpv2 (Debian, Ubuntu), mpv-libs (Fedora) or mpv (Arch)"
    } else {
        "Install hopdial again"
    };
    format!("{error}. {help}")
}

/// The engine in a process of its own, where there is one.
#[cfg(unix)]
fn apart(
    ctx: &egui::Context,
    gl: Arc<eframe::glow::Context>,
    net: &Arc<Net>,
    post: Post,
) -> Result<(Engine, Pictures), String> {
    let program = decoder_program().ok_or("The decoder is missing. Install hopdial again")?;
    let settings = Settings {
        program,
        port: net.relay().port(),
        options: options()
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect(),
        is_sandboxed: true,
    };
    let context = ctx.clone();
    let remote = Remote::start(settings, move || context.request_repaint())
        .map_err(|error| error.to_string())?;
    let screen = RemoteScreen::new(remote.clone(), gl).map_err(|error| error.to_string())?;
    let engine = Engine::new(Box::new(remote), Arc::clone(net), post, true);
    Ok((engine, Pictures::Apart(screen)))
}

#[cfg(not(unix))]
fn apart(
    _: &egui::Context,
    _: Arc<eframe::glow::Context>,
    _: &Arc<Net>,
    _: Post,
) -> Result<(Engine, Pictures), String> {
    Err("There is no engine".to_owned())
}

impl Window {
    fn new(
        context: &eframe::CreationContext<'_>,
        library: Option<Arc<Library>>,
        files: Files,
        open: Option<String>,
    ) -> Result<Self, String> {
        theme::install(&context.egui_ctx);
        let wake = |context: &egui::Context| {
            let context = context.clone();
            move || context.request_repaint()
        };
        let post = Post::default();
        let net = {
            let (post, wake) = (post.clone(), wake(&context.egui_ctx));
            Net::start(move |report| {
                post.put(report);
                wake();
            })
        };
        let net = Arc::new(net.map_err(|error| format!("The network cannot be used: {error}"))?);
        let (Some(gl), Some(lookup)) = (context.gl.clone(), context.get_proc_address.as_ref())
        else {
            return Err("There is no OpenGL".to_owned());
        };
        let (engine, screen) = if let Some(library) = library {
            let player = hopdial_engine::Player::new(library, &options(), wake(&context.egui_ctx))
                .map_err(|error| error.to_string())?;
            let display = context.display_handle().ok();
            let screen = Screen::new(
                &player,
                gl,
                &|name| lookup(name),
                display,
                wake(&context.egui_ctx),
            )
            .map_err(|error| error.to_string())?;
            let engine = Engine::new(Box::new(player), Arc::clone(&net), post, false);
            (engine, Pictures::Here(screen))
        } else {
            apart(&context.egui_ctx, gl, &net, post)?
        };
        let (tell, presses) = channel();
        let keys = {
            let wake = wake(&context.egui_ctx);
            let window = context.window_handle().ok().map(|window| window.as_raw());
            Keys::new(window, move |press| {
                let _ = tell.send(press);
                wake();
            })
        };
        let mut model = Model::new(net, files, Box::new(engine), wake(&context.egui_ctx));
        if let Some(open) = open {
            open_named(&mut model, &open);
        }
        Ok(Self {
            model,
            look: Look::default(),
            screen,
            texture: None,
            title: String::new(),
            is_whole: false,
            awake: Awake::new(),
            keys,
            presses,
        })
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        while let Ok(press) = self.presses.try_recv() {
            match press {
                Press::Raise => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus),
                Press::Quit => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                press => self.model.press(press),
            }
        }
        self.model.tick();
        if let Some(keys) = &mut self.keys {
            keys.show(self.model.scene());
        }
        // The person can also leave the full screen with what the system has for that.
        let is_whole = ui.input(|input| input.viewport().fullscreen.unwrap_or(false));
        if self.is_whole && !is_whole && self.look.shape == Shape::Whole {
            self.look.shape = Shape::Columns;
        }
        self.is_whole = is_whole;
        let texture = *self
            .texture
            .get_or_insert_with(|| frame.register_native_glow_texture(self.screen.texture()));
        let place = self
            .look
            .draw(ui, &mut self.model, Some(Picture { texture }));
        let scale = ui.pixels_per_point();
        #[expect(clippy::cast_possible_truncation, reason = "the size of a window")]
        let (width, height) = (
            (place.width() * scale).round() as i32,
            (place.height() * scale).round() as i32,
        );
        // Drawn after the interface decided where it goes, and before any of it reaches the screen.
        if !self.screen.update(width, height) {
            self.model.notice = Some("The picture cannot be drawn".to_owned());
        }
        self.screen.shown();
        let title = self
            .model
            .playing
            .as_ref()
            .map_or_else(|| "hopdial".to_owned(), |playing| playing.title.clone());
        if title != self.title {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.awake
            .want(self.model.is_busy() && !self.model.is_paused);
        ui.ctx().request_repaint_after_secs(self.model.rest());
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.model.finish();
    }
}
