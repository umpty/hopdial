use egui::{Ui, vec2};
use hopdial_core::login::Login;
use hopdial_core::playlist::Kind;
use hopdial_core::state::Place;

use super::{Look, heading, open_path, parts};
use crate::model::{Model, Progress, View, place};
use crate::theme::{self, face, size, space};

/// What lies over the window.
#[derive(Debug)]
pub(crate) enum Dialog {
    /// A list is added.
    Add(Form),
    /// The lists there are.
    Sources,
    /// A list is about to be removed.
    Remove(u32, String),
}

/// What was filled in.
#[derive(Default)]
pub(crate) struct Form {
    is_login: bool,
    name: String,
    address: String,
    user: String,
    password: String,
    problem: Option<String>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Form")
    }
}

impl Dialog {
    pub(crate) fn add() -> Self {
        Self::Add(Form::default())
    }
}

/// Lets the person choose a video or a list.
pub(crate) fn choose_file(model: &mut Model) {
    if let Some(path) = rfd::FileDialog::new().pick_file() {
        open_path(model, &path);
    }
}

pub(super) fn draw(ui: &mut Ui, look: &mut Look, model: &mut Model) {
    notice(ui, model);
    let Some(mut dialog) = look.dialog.take() else {
        return;
    };
    let mut next = None;
    let mut is_done = false;
    let response = egui::Modal::new(egui::Id::unique("dialog"))
        .frame(egui::Frame::window(ui.style()).inner_margin(space::LARGE))
        .show(ui.ctx(), |ui| {
            ui.set_width(size::DIALOG);
            ui.spacing_mut().item_spacing = vec2(space::SMALL, space::SMALL);
            match &mut dialog {
                Dialog::Add(form) => is_done = add(ui, form, model),
                Dialog::Sources => next = sources(ui, model, &mut is_done),
                Dialog::Remove(number, name) => {
                    heading(ui, &format!("Remove {name}?"));
                    ui.label("Its favourites and what was watched go too.");
                    foot(ui, |ui| {
                        if parts::main_button(ui, "Remove", true) {
                            model.remove(*number);
                            next = Some(Dialog::Sources);
                        }
                        if ui.button("Cancel").clicked() {
                            next = Some(Dialog::Sources);
                        }
                    });
                }
            }
        });
    if let Some(next) = next {
        look.dialog = Some(next);
    } else if !is_done && !response.should_close() {
        look.dialog = Some(dialog);
    }
}

fn notice(ui: &mut Ui, model: &mut Model) {
    let Some(words) = model.notice.clone() else {
        return;
    };
    let mut is_read = false;
    egui::Area::new(egui::Id::unique("notice"))
        .anchor(egui::Align2::CENTER_TOP, vec2(0.0, space::MEDIUM))
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(size::DIALOG);
                ui.horizontal_wrapped(|ui| {
                    ui.label(&words);
                    is_read = ui.button("OK").clicked();
                });
            });
        });
    if is_read {
        model.notice = None;
    }
}

fn foot(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    ui.add_space(space::SMALL);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_height(size::CONTROL);
        draw(ui);
    });
}

fn label(ui: &mut Ui, name: &str) -> egui::Id {
    let colours = theme::colours(ui);
    ui.label(
        egui::RichText::new(name)
            .font(face::small())
            .color(colours.quiet),
    )
    .id
}

fn edit<'value>(ui: &Ui, value: &'value mut String, hint: &str) -> egui::TextEdit<'value> {
    egui::TextEdit::singleline(value)
        .hint_text(egui::RichText::new(hint).color(theme::colours(ui).quiet))
        .margin(egui::Margin::symmetric(8, 7))
        .desired_width(f32::INFINITY)
        .min_size(vec2(0.0, size::CONTROL))
}

fn field(ui: &mut Ui, name: &str, value: &mut String, hint: &str) -> egui::Response {
    let label = label(ui, name);
    let edit = edit(ui, value, hint);
    ui.add(edit).labelled_by(label)
}

fn secret(ui: &mut Ui, name: &str, value: &mut String) {
    let label = label(ui, name);
    let edit = edit(ui, value, "").password(true);
    ui.add(edit).labelled_by(label);
}

/// A field with a button on the same line. Gives the field, and whether the button was clicked.
fn field_with_button(
    ui: &mut Ui,
    name: &str,
    value: &mut String,
    hint: &str,
    action: &str,
) -> (egui::Response, bool) {
    let label = label(ui, name);
    let edit = edit(ui, value, hint);
    let width = ui.available_width() - 80.0 - space::SMALL;
    ui.horizontal(|ui| {
        let field = ui
            .add_sized([width, size::CONTROL], edit)
            .labelled_by(label);
        (
            field,
            ui.add_sized([80.0, size::CONTROL], egui::Button::new(action))
                .clicked(),
        )
    })
    .inner
}

fn add(ui: &mut Ui, form: &mut Form, model: &mut Model) -> bool {
    heading(ui, "Add a list");
    ui.horizontal(|ui| {
        ui.radio_value(&mut form.is_login, false, "Address or file");
        ui.radio_value(&mut form.is_login, true, "Login");
    });
    if form.is_login {
        let first = field(ui, "Server", &mut form.address, "http://");
        if ui.memory(egui::Memory::focused).is_none() {
            first.request_focus();
        }
        field(ui, "Name", &mut form.user, "");
        secret(ui, "Password", &mut form.password);
    } else {
        let first = field_with_button(
            ui,
            "Address or file",
            &mut form.address,
            "http://",
            "Choose",
        );
        if ui.memory(egui::Memory::focused).is_none() {
            first.0.request_focus();
        }
        if first.1
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Lists", &["m3u", "m3u8"])
                .pick_file()
        {
            form.address = path.to_string_lossy().into_owned();
        }
    }
    field(ui, "Call it", &mut form.name, "");
    if let Some(problem) = &form.problem {
        let colours = theme::colours(ui);
        ui.label(egui::RichText::new(problem).color(colours.danger));
    }
    let can = !form.address.trim().is_empty() && (!form.is_login || !form.user.trim().is_empty());
    let mut is_done = false;
    let is_entered = ui.input(|input| input.key_pressed(egui::Key::Enter));
    foot(ui, |ui| {
        if parts::main_button(ui, "Add", can) || (is_entered && can) {
            match read(form) {
                Ok(place) => {
                    model.add(&form.name, place);
                    model.show(View::All(Kind::Live));
                    is_done = true;
                }
                Err(problem) => form.problem = Some(problem),
            }
        }
        is_done |= ui.button("Cancel").clicked();
    });
    is_done
}

fn read(form: &Form) -> Result<Place, String> {
    if form.is_login {
        return Login::new(&form.address, &form.user, &form.password)
            .map(Place::Login)
            .map_err(|error| error.to_string());
    }
    place(&form.address)
}

fn sources(ui: &mut Ui, model: &mut Model, is_done: &mut bool) -> Option<Dialog> {
    let colours = theme::colours(ui);
    let mut next = None;
    heading(ui, "Lists");
    if model.shelves.is_empty() {
        ui.label(egui::RichText::new("No lists yet").color(colours.quiet));
    }
    let mut refresh = None;
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            for shelf in &model.shelves {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(size::DIALOG - 200.0);
                        ui.spacing_mut().item_spacing.y = space::TINY;
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&shelf.name).font(face::strong(face::BODY)),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(about(shelf))
                                    .font(face::small())
                                    .color(colours.quiet),
                            )
                            .wrap(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Remove").clicked() {
                            next = Some(Dialog::Remove(shelf.number, shelf.name.clone()));
                        }
                        if ui.button("Refresh").clicked() {
                            refresh = Some(shelf.number);
                        }
                    });
                });
                ui.add_space(space::SMALL);
            }
        });
    if let Some(number) = refresh {
        model.refresh(number);
    }
    foot(ui, |ui| {
        *is_done = parts::main_button(ui, "Done", true);
        if ui.button("Add a list").clicked() {
            next = Some(Dialog::add());
        }
    });
    next
}

/// How a list stands: what it holds, what was left out of it, and what went wrong.
fn about(shelf: &crate::model::Shelf) -> String {
    let mut words = Vec::new();
    if let Some(loaded) = &shelf.loaded {
        words.push(format!("{} entries", loaded.list.entries.len()));
        let skipped = loaded.list.skipped;
        for (count, what) in [
            (skipped.unsupported, "with an address that is not played"),
            (skipped.damaged, "damaged"),
            (skipped.too_many, "too many"),
        ] {
            if count > 0 {
                words.push(format!("{count} left out, {what}"));
            }
        }
        if let Some(connections) = loaded
            .account
            .as_ref()
            .and_then(|account| account.connections)
        {
            words.push(format!("{connections} at a time"));
        }
        if let Some(guide) = &shelf.guide {
            words.push(format!("{} programmes", guide.len()));
        }
    }
    match &shelf.list {
        Progress::Loading => words.push("Loading".to_owned()),
        Progress::Failed(error) => words.push(format!("Not refreshed: {error}")),
        Progress::Ready => {}
    }
    if let Progress::Failed(error) = &shelf.guide_progress {
        words.push(format!("No new guide: {error}"));
    }
    words.join("\n")
}
