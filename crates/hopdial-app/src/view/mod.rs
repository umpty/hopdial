mod controls;
mod dialogs;
mod guide;
mod list;
mod parts;
mod sidebar;

use egui::{Key, Modifiers, Rect, Ui, ViewportCommand, WindowLevel, pos2};
use hopdial_core::address::Address;
use hopdial_core::session::Phase;
use hopdial_core::state::Place;

use crate::model::{Model, View};
use crate::theme::{self, ON_PICTURE, face, size, space};

/// How long the controls stay when nothing moves, in seconds.
const STAY: f64 = 2.5;

/// The three forms of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Shape {
    #[default]
    Columns,
    /// The picture on the whole screen.
    Whole,
    /// A small picture on top of everything.
    Small,
}

/// What the window looks like now. Nothing here is remembered.
#[derive(Debug, Default)]
pub(crate) struct Look {
    pub(crate) dialog: Option<dialogs::Dialog>,
    pub(crate) shape: Shape,
    /// The list lies on the whole screen.
    pub(crate) has_list: bool,
    /// The window before it became small.
    before: Option<Rect>,
    moved: f64,
    /// The chosen line has to be brought into sight.
    pub(crate) follows: bool,
    /// How many lines fit, for the keys that go by pages.
    pub(crate) page: usize,
}

/// Where the picture is, for the engine that draws it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Picture {
    pub(crate) texture: egui::TextureId,
}

impl Look {
    /// Draws everything. Gives the place of the picture.
    pub(crate) fn draw(
        &mut self,
        ui: &mut Ui,
        model: &mut Model,
        picture: Option<Picture>,
    ) -> Rect {
        dropped(ui, model);
        if self.dialog.is_none() {
            self.keys(ui, model);
        }
        let colours = theme::colours(ui);
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, colours.background);
        let place = if self.shape == Shape::Columns {
            self.columns(ui, model, picture)
        } else {
            let place = ui.max_rect();
            self.stage(ui, place, model, picture);
            if self.shape == Shape::Whole && self.has_list {
                let mut left = place;
                left.set_width(size::LIST);
                ui.painter().rect_filled(left, 0.0, colours.background);
                parts::inside(ui, left, "list", |ui| list::draw(ui, self, model));
            }
            place
        };
        dialogs::draw(ui, self, model);
        model.pictures.tick(ui.ctx());
        place
    }

    fn columns(&mut self, ui: &mut Ui, model: &mut Model, picture: Option<Picture>) -> Rect {
        let whole = ui.max_rect();
        let colours = theme::colours(ui);
        let (sidebar, rest) = whole.split_left_right_at_x(whole.left() + size::SIDEBAR);
        let (middle, right) = rest.split_left_right_at_x(rest.left() + size::LIST);
        ui.painter().rect_filled(sidebar, 0.0, colours.sidebar);
        parts::inside(ui, sidebar, "sidebar", |ui| sidebar::draw(ui, self, model));
        parts::inside(ui, middle, "list", |ui| list::draw(ui, self, model));
        let spot = model.playing.as_ref().and_then(|playing| playing.spot);
        let shows_guide = spot.is_some_and(|spot| {
            let lines = model.lines(spot, crate::model::now());
            lines.now.is_some() || lines.next.is_some()
        });
        let below = if shows_guide {
            size::GUIDE.min(right.height() * 0.4)
        } else {
            0.0
        };
        let (stage, guide) = right.split_top_bottom_at_y(right.bottom() - below);
        self.stage(ui, stage, model, picture);
        if let Some(spot) = spot.filter(|_| shows_guide) {
            parts::inside(ui, guide, "guide", |ui| guide::draw(ui, model, spot));
        }
        ui.painter()
            .vline(middle.right(), whole.y_range(), (1.0, colours.line));
        stage
    }

    /// The picture with what lies on it.
    fn stage(&mut self, ui: &mut Ui, place: Rect, model: &mut Model, picture: Option<Picture>) {
        let ground = if model.playing.is_some() {
            ON_PICTURE.background
        } else {
            theme::colours(ui).background
        };
        ui.painter().rect_filled(place, 0.0, ground);
        let response = ui.interact(
            place,
            ui.scope_id().with("picture"),
            egui::Sense::click_and_drag(),
        );
        let is_there = model.playing.is_some();
        if let Some(picture) = picture.filter(|_| is_there) {
            ui.painter().image(
                picture.texture,
                place,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        if response.double_clicked() {
            self.toggle_whole(ui);
        } else if self.shape == Shape::Small && response.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        parts::inside(ui, place, "stage", |ui| controls::state(ui, model));
        let time = ui.input(|input| input.time);
        if ui.input(|input| input.pointer.delta() != egui::Vec2::ZERO || input.pointer.any_down())
            && response.contains_pointer()
        {
            self.moved = time;
        }
        let is_still =
            time - self.moved > STAY && !model.is_paused && matches!(model.phase(), Phase::Playing);
        let is_over =
            self.shape != Shape::Whole && self.shape != Shape::Small && response.contains_pointer();
        let is_shown = is_there
            && (!is_still || (is_over && time - self.moved <= STAY) || self.dialog.is_some());
        if self.shape == Shape::Whole && is_still && !self.has_list {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
        // Nothing changes by itself while it is paused, so it is drawn again only when something is done.
        if is_shown && !model.is_paused {
            ui.ctx().request_repaint_after_secs(0.25);
        }
        // The controls are always there for the keyboard and for screen readers, seen or not.
        if is_there {
            let part = ui
                .ctx()
                .animate_bool(ui.scope_id().with("controls"), is_shown);
            let bar = Rect::from_min_max(pos2(place.left(), place.bottom() - size::BAR), place.max);
            parts::inside(ui, bar, "controls", |ui| {
                ui.multiply_opacity(part);
                if controls::draw(ui, self, model) {
                    self.moved = time;
                }
            });
        }
    }

    pub(crate) fn toggle_whole(&mut self, ui: &Ui) {
        if self.shape == Shape::Small {
            self.toggle_small(ui);
            return;
        }
        self.shape = if self.shape == Shape::Whole {
            Shape::Columns
        } else {
            Shape::Whole
        };
        self.has_list = false;
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Fullscreen(self.shape == Shape::Whole));
    }

    /// Makes the window a small picture on top of everything, or puts it back.
    pub(crate) fn toggle_small(&mut self, ui: &Ui) {
        if self.shape == Shape::Whole {
            self.toggle_whole(ui);
        }
        self.shape = if self.shape == Shape::Small {
            Shape::Columns
        } else {
            Shape::Small
        };
        let context = ui.ctx();
        if self.shape == Shape::Small {
            self.before = context.input(|input| input.viewport().inner_rect);
            context.send_viewport_cmd(ViewportCommand::MinInnerSize(size::SMALL.into()));
            context.send_viewport_cmd(ViewportCommand::Decorations(false));
            context.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
            context.send_viewport_cmd(ViewportCommand::InnerSize(size::SMALL.into()));
        } else {
            context.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
            context.send_viewport_cmd(ViewportCommand::Decorations(true));
            let before = self
                .before
                .take()
                .map_or(size::FIRST.into(), |before| before.size());
            context.send_viewport_cmd(ViewportCommand::InnerSize(before));
            context.send_viewport_cmd(ViewportCommand::MinInnerSize(size::LEAST.into()));
        }
    }

    fn keys(&mut self, ui: &mut Ui, model: &mut Model) {
        self.commands(ui, model);
        if pressed(ui, Modifiers::NONE, Key::Escape) {
            self.escape(ui, model);
        }
        // Everything below belongs to a control when one has the keyboard.
        let focused = ui.memory(egui::Memory::focused);
        if focused.is_none_or(|focused| focused == list::search_id()) {
            self.moves(ui, model);
            if model.typed.is_empty() {
                self.plays(ui, model);
            }
        }
    }

    /// What works everywhere, whatever has the keyboard.
    fn commands(&mut self, ui: &mut Ui, model: &mut Model) {
        let command = Modifiers::COMMAND;
        if pressed(ui, Modifiers::NONE, Key::F11) || pressed(ui, command, Key::Enter) {
            self.toggle_whole(ui);
        }
        if pressed(ui, command, Key::J) {
            self.toggle_small(ui);
        }
        if pressed(ui, command, Key::U) {
            model.toggle_mute();
        }
        if pressed(ui, command, Key::T) {
            model.next_sound();
        }
        if pressed(ui, command, Key::S) {
            model.next_subtitles();
        }
        if pressed(ui, command, Key::ArrowUp) {
            model.set_volume(model.state.volume.saturating_add(5));
        }
        if pressed(ui, command, Key::ArrowDown) {
            model.set_volume(model.state.volume.saturating_sub(5));
        }
        if pressed(ui, command, Key::D)
            && let Some(spot) = model.rows.get(model.chosen).copied()
        {
            model.toggle_favourite(spot);
        }
        if pressed(ui, command, Key::R) {
            let numbers: Vec<u32> = model.shelves.iter().map(|shelf| shelf.number).collect();
            for number in numbers {
                model.refresh(number);
            }
        }
        if pressed(ui, command, Key::L) {
            self.dialog = Some(dialogs::Dialog::add());
        }
        if pressed(ui, command, Key::O) {
            dialogs::choose_file(model);
        }
        for (key, by) in [(Key::PageDown, 1), (Key::PageUp, -1)] {
            if pressed(ui, Modifiers::NONE, key) {
                model.hop(by);
                self.follows = true;
            }
        }
    }

    /// Leaves the last thing that was entered.
    fn escape(&mut self, ui: &Ui, model: &mut Model) {
        if !model.typed.is_empty() {
            model.typed.clear();
            model.search();
        } else if self.has_list {
            self.has_list = false;
        } else if model.series.is_some() {
            model.series = None;
        } else if self.shape == Shape::Whole {
            self.toggle_whole(ui);
        } else if self.shape == Shape::Small {
            self.toggle_small(ui);
        }
    }

    /// Through the list.
    fn moves(&mut self, ui: &mut Ui, model: &mut Model) {
        let is_covered = self.shape == Shape::Whole && !self.has_list;
        for (key, by) in [
            (Key::ArrowDown, 1),
            (Key::ArrowUp, -1),
            (Key::End, isize::MAX),
            (Key::Home, isize::MIN),
        ] {
            if pressed(ui, Modifiers::NONE, key) {
                if is_covered {
                    self.has_list = true;
                } else {
                    model.step(by);
                }
                self.follows = true;
            }
        }
        if !is_covered
            && model.series.is_none()
            && pressed(ui, Modifiers::NONE, Key::Enter)
            && let Some(spot) = model.rows.get(model.chosen).copied()
        {
            model.play(spot);
            self.has_list = false;
        }
    }

    /// What is only for what plays, as long as nothing is looked for.
    fn plays(&mut self, ui: &mut Ui, model: &mut Model) {
        if pressed(ui, Modifiers::NONE, Key::Space) {
            model.toggle_pause();
        }
        for (key, by) in [(Key::ArrowLeft, -10.0), (Key::ArrowRight, 10.0)] {
            if pressed(ui, Modifiers::NONE, key) {
                model.seek_by(by);
            }
        }
        if pressed(ui, Modifiers::NONE, Key::Backspace) {
            model.back();
            self.follows = true;
        }
        if ui.memory(egui::Memory::focused).is_none() && self.shape != Shape::Small {
            self.typed(ui, model);
        }
    }

    /// Whoever starts to type is looking for something.
    fn typed(&mut self, ui: &mut Ui, model: &mut Model) {
        let typed = ui.input_mut(|input| {
            let mut typed = String::new();
            input.events.retain(|event| match event {
                egui::Event::Text(text) => {
                    typed.push_str(text);
                    false
                }
                _ => true,
            });
            typed
        });
        if typed.trim().is_empty() {
            return;
        }
        self.has_list = self.shape == Shape::Whole;
        model.typed.push_str(&typed);
        model.search();
        list::take_keyboard(ui, model.typed.chars().count());
        self.follows = true;
    }
}

fn pressed(ui: &Ui, modifiers: Modifiers, key: Key) -> bool {
    ui.input_mut(|input| input.consume_key(modifiers, key))
}

fn dropped(ui: &Ui, model: &mut Model) {
    let files = ui.input(|input| input.raw.dropped_files.clone());
    if let Some(path) = files.first().map(|file| file.path().to_owned()) {
        open_path(model, &path);
    }
}

/// Opens a file that was dropped, chosen or named: a list is added, anything else plays.
pub(crate) fn open_path(model: &mut Model, path: &std::path::Path) {
    let extension = path
        .extension()
        .map_or_default(|end| end.to_string_lossy().to_ascii_lowercase());
    if matches!(extension.as_str(), "m3u" | "m3u8") {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        model.add("", Place::File(path));
        model.show(View::All(hopdial_core::playlist::Kind::Live));
    } else {
        model.play_file(path);
    }
}

/// Opens what was named on the command line. Nothing is remembered of an address.
pub(crate) fn open_named(model: &mut Model, open: &str) {
    let path = std::path::Path::new(open);
    if path.exists() {
        open_path(model, path);
        return;
    }
    match Address::new(open) {
        Ok(address) => match crate::model::place(open) {
            Ok(list @ Place::Login(_)) => model.add("", list),
            _ if address.extension() == "m3u" => {
                model.add("", Place::Web(address));
            }
            _ => model.play_address(address),
        },
        Err(_) => model.notice = Some("There is no such file".to_owned()),
    }
}

pub(crate) fn heading(ui: &mut Ui, words: &str) {
    let colours = theme::colours(ui);
    ui.label(
        egui::RichText::new(words)
            .font(face::strong(face::TITLE))
            .color(colours.text),
    );
    ui.add_space(space::TINY);
}

#[cfg(test)]
mod tests;
