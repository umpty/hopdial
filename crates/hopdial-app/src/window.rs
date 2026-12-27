use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use hopdial_engine::{Library, Screen};
use hopdial_net::Net;
use raw_window_handle::HasDisplayHandle;

use crate::deck::{Engine, Post};
use crate::files::Files;
use crate::model::{Model, place};
use crate::theme::{self, size};
use crate::view::{Look, Picture, Shape, open_path};

struct Window {
    model: Model,
    look: Look,
    screen: Screen,
    texture: Option<egui::TextureId>,
    title: String,
    is_whole: bool,
    /// Keeps the display on while there is something to see.
    awake: Option<keepawake::KeepAwake>,
    is_watched: bool,
}

/// Opens the window and stays until it is closed. `open` is a file, a list or an address to begin with.
pub fn run(open: Option<String>) -> Result<(), String> {
    let library = Arc::new(Library::load().map_err(|error| missing(&error.to_string()))?);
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

impl Window {
    fn new(
        context: &eframe::CreationContext<'_>,
        library: Arc<Library>,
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
        let engine = Engine::new(library, Arc::clone(&net), post, wake(&context.egui_ctx))
            .map_err(|error| error.to_string())?;
        let (Some(gl), Some(lookup)) = (context.gl.clone(), context.get_proc_address.as_ref())
        else {
            return Err("There is no OpenGL".to_owned());
        };
        let display = context.display_handle().ok();
        let screen = Screen::new(
            engine.player(),
            gl,
            &|name| lookup(name),
            display,
            wake(&context.egui_ctx),
        )
        .map_err(|error| error.to_string())?;
        let mut model = Model::new(net, files, Box::new(engine), wake(&context.egui_ctx));
        if let Some(open) = open {
            begin(&mut model, &open);
        }
        Ok(Self {
            model,
            look: Look::default(),
            screen,
            texture: None,
            title: String::new(),
            is_whole: false,
            awake: None,
            is_watched: false,
        })
    }
}

impl Window {
    fn stay_awake(&mut self) {
        let is_watched = self.model.is_busy() && !self.model.is_paused;
        if is_watched == self.is_watched {
            return;
        }
        self.is_watched = is_watched;
        // Where the system has no such thing the display follows its own settings.
        self.awake = is_watched
            .then(|| {
                keepawake::Builder::default()
                    .display(true)
                    .reason("Playing")
                    .app_name("hopdial")
                    .app_reverse_domain("io.github.umpty.hopdial")
                    .create()
                    .ok()
            })
            .flatten();
    }
}

/// Opens what was named on the command line. Nothing is remembered of an address.
fn begin(model: &mut Model, open: &str) {
    let path = PathBuf::from(open);
    if path.exists() {
        open_path(model, &path);
        return;
    }
    match hopdial_core::address::Address::new(open) {
        Ok(address) => match place(open) {
            Ok(list @ hopdial_core::state::Place::Login(_)) => model.add("", list),
            _ if address.extension() == "m3u" => {
                model.add("", hopdial_core::state::Place::Web(address));
            }
            _ => model.play_address(address),
        },
        Err(_) => model.notice = Some("There is no such file".to_owned()),
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.model.tick();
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
        if self.screen.update(width, height).is_err() {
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
        self.stay_awake();
        if self.model.is_busy() {
            ui.ctx().request_repaint_after_secs(0.25);
        } else {
            // The guide moves on by itself.
            ui.ctx().request_repaint_after_secs(30.0);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.model.finish();
    }
}
