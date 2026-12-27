use egui::{Align, Align2, Layout, Rect, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use hopdial_core::session::Phase;

use super::{Look, Shape, parts};
use crate::deck::Track;
use crate::model::{Model, explain, now};
use crate::theme::{self, Icon, ON_PICTURE, face, radius, size, space};

/// With less room than this the name of what plays goes before the slider of the volume.
const WIDE_ENOUGH: f32 = 420.0;

/// How a shortcut is written on this system.
pub(super) fn command(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("\u{2318}{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// What is going on, on the picture.
pub(super) fn state(ui: &mut Ui, model: &mut Model) {
    let place = ui.max_rect();
    let colours = ON_PICTURE;
    if model.playing.is_none() {
        return;
    }
    let (words, can_try) = match model.phase() {
        Phase::Opening => ("Opening".to_owned(), false),
        Phase::Waiting => ("Buffering".to_owned(), false),
        Phase::Returning(fault) => (format!("{}. Trying again", explain(fault)), false),
        Phase::Failed(fault) => (explain(fault), true),
        Phase::Idle | Phase::Playing | Phase::Finished => return,
    };
    let galley =
        ui.fonts_mut(|fonts| fonts.layout_no_wrap(words.clone(), face::body(), colours.text));
    let height = if can_try {
        size::CONTROL * 2.0 + space::LARGE
    } else {
        size::CONTROL
    };
    let board = Rect::from_center_size(
        place.center(),
        vec2(galley.size().x + 2.0 * space::LARGE, height),
    );
    ui.painter()
        .rect_filled(board, radius::CONTROL, colours.raised);
    let response = ui.interact(board, ui.scope_id().with("state"), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Status, true, &words));
    let top = board.top() + size::CONTROL / 2.0 + if can_try { space::TINY } else { 0.0 };
    ui.painter().galley(
        pos2(
            board.center().x - galley.size().x / 2.0,
            top - galley.size().y / 2.0,
        ),
        galley,
        colours.text,
    );
    if can_try {
        let button = Rect::from_center_size(
            pos2(
                board.center().x,
                board.bottom() - space::SMALL - size::CONTROL / 2.0,
            ),
            vec2(96.0, size::CONTROL),
        );
        let is_clicked = parts::inside(ui, button, "again", |ui| {
            ui.centered_and_justified(|ui| parts::main_button(ui, "Try again", true))
                .inner
        });
        if is_clicked {
            model.again();
        }
    }
}

/// The controls below the picture. Gives whether one of them is in use.
pub(super) fn draw(ui: &mut Ui, look: &mut Look, model: &mut Model) -> bool {
    let place = ui.max_rect();
    let colours = ON_PICTURE;
    ui.painter().rect_filled(place, 0.0, colours.raised);
    let mut is_used = false;
    let (_, length) = model.position();
    if !model.is_live() && length > 0.0 {
        let bar = Rect::from_min_size(
            pos2(place.left(), place.top() - space::SMALL),
            vec2(place.width(), space::LARGE),
        );
        is_used |= timeline(ui, bar, model);
    }
    let inner = place.shrink2(vec2(space::MEDIUM, (size::BAR - size::CONTROL) / 2.0));
    parts::inside(ui, inner, "row", |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = space::TINY;
            let is_playing = !model.is_paused
                && matches!(
                    model.phase(),
                    Phase::Playing | Phase::Waiting | Phase::Opening | Phase::Returning(_)
                );
            let (icon, name) = if is_playing {
                (Icon::Pause, "Pause")
            } else {
                (Icon::Play, "Play")
            };
            if parts::symbol(ui, icon, name, "Space", &colours, false).clicked() {
                model.toggle_pause();
            }
            let icon = if model.state.is_muted || model.state.volume == 0 {
                Icon::Silent
            } else {
                Icon::Sound
            };
            if parts::symbol(ui, icon, "Sound", &command("U"), &colours, false).clicked() {
                model.toggle_mute();
            }
            if ui.available_width() > WIDE_ENOUGH {
                is_used |= volume(ui, model);
            }
            let right = 3.0 * size::CONTROL
                + 3.0 * space::TINY
                + if model.qualities.0.len() > 1 {
                    72.0
                } else {
                    0.0
                };
            let width = (ui.available_width() - right - space::MEDIUM).max(0.0);
            words(ui, width, model);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if parts::symbol(
                    ui,
                    Icon::Whole,
                    "Full screen",
                    &command("\u{21a9}").replace("Ctrl+\u{21a9}", "F11"),
                    &colours,
                    look.shape == Shape::Whole,
                )
                .clicked()
                {
                    look.toggle_whole(ui);
                }
                if parts::symbol(
                    ui,
                    Icon::Small,
                    "Small window",
                    &command("J"),
                    &colours,
                    look.shape == Shape::Small,
                )
                .clicked()
                {
                    look.toggle_small(ui);
                }
                tracks(ui, model);
                qualities(ui, model);
            });
        });
    });
    is_used || ui.rect_contains_pointer(place)
}

fn words(ui: &mut Ui, width: f32, model: &mut Model) {
    let colours = ON_PICTURE;
    let (place, _) = ui.allocate_exact_size(vec2(width, size::CONTROL), Sense::hover());
    let Some(playing) = &model.playing else {
        return;
    };
    let (title, spot, past) = (playing.title.clone(), playing.spot, playing.past.clone());
    let (position, length) = model.position();
    let second = if let Some(past) = past {
        format!(
            "{}  {} of {}",
            past.title,
            parts::duration(position),
            parts::duration(length)
        )
    } else if model.is_live() {
        spot.and_then(|spot| model.lines(spot, now()).now)
            .map_or_default(|now| now.title)
    } else if length > 0.0 {
        format!(
            "{} of {}",
            parts::duration(position),
            parts::duration(length)
        )
    } else {
        String::new()
    };
    let left = place.left() + space::SMALL;
    let width = place.width() - space::SMALL;
    if second.is_empty() {
        parts::words(
            ui,
            pos2(left, place.center().y),
            width,
            &title,
            face::strong(face::BODY),
            colours.text,
        );
    } else {
        parts::words(
            ui,
            pos2(left, place.top() + 7.0),
            width,
            &title,
            face::strong(face::BODY),
            colours.text,
        );
        parts::words(
            ui,
            pos2(left, place.bottom() - 7.0),
            width,
            &second,
            face::small(),
            colours.quiet,
        );
    }
}

fn slide(
    ui: &mut Ui,
    place: Rect,
    name: &str,
    part: f32,
    step: f32,
) -> (egui::Response, Option<f32>) {
    let colours = ON_PICTURE;
    let response = ui.interact(place, ui.scope_id().with(name), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::slider(true, f64::from(part), name));
    let rail = Rect::from_center_size(place.center(), vec2(place.width() - space::SMALL, 4.0));
    parts::progress(ui, rail, part, &colours);
    let x = rail.left() + rail.width() * part.clamp(0.0, 1.0);
    if response.hovered() || response.dragged() || response.has_focus() {
        ui.painter()
            .circle_filled(pos2(x, rail.center().y), 6.0, colours.accent);
    }
    parts::ring(ui, place, &response, &colours);
    let mut wanted = None;
    if (response.dragged() || response.clicked())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        wanted = Some(((pointer.x - rail.left()) / rail.width()).clamp(0.0, 1.0));
    }
    if response.has_focus() {
        for (key, by) in [(egui::Key::ArrowLeft, -step), (egui::Key::ArrowRight, step)] {
            if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key)) {
                wanted = Some((part + by).clamp(0.0, 1.0));
            }
        }
    }
    (response, wanted)
}

fn volume(ui: &mut Ui, model: &mut Model) -> bool {
    let (place, _) = ui.allocate_exact_size(vec2(88.0, size::CONTROL), Sense::hover());
    let part = if model.state.is_muted {
        0.0
    } else {
        f32::from(model.state.volume) / 100.0
    };
    let (response, wanted) = slide(ui, place, "Volume", part, 0.05);
    if let Some(wanted) = wanted {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "between 0 and 100"
        )]
        model.set_volume((wanted * 100.0).round() as u8);
    }
    response.dragged()
}

fn timeline(ui: &mut Ui, place: Rect, model: &mut Model) -> bool {
    let (position, length) = model.position();
    #[expect(clippy::cast_possible_truncation, reason = "a part of one")]
    let (part, step) = ((position / length) as f32, (10.0 / length) as f32);
    let (response, wanted) = slide(ui, place, "Position", part, step);
    let id = response.id.with("wanted");
    // Only where the pointer lets go is gone to: each step of the way would open another connection.
    if response.dragged() {
        if let Some(wanted) = wanted {
            ui.data_mut(|data| data.insert_temp(id, wanted));
            tag(ui, place, wanted, length);
        }
    } else if response.drag_stopped() {
        if let Some(wanted) = ui.data_mut(|data| data.remove_temp::<f32>(id)) {
            model.seek(f64::from(wanted) * length);
        }
    } else if let Some(wanted) = wanted {
        model.seek(f64::from(wanted) * length);
    } else if let Some(pointer) = response.hover_pos() {
        tag(
            ui,
            place,
            ((pointer.x - place.left()) / place.width()).clamp(0.0, 1.0),
            length,
        );
    }
    response.dragged()
}

fn tag(ui: &Ui, place: Rect, part: f32, length: f64) {
    let colours = ON_PICTURE;
    let words = parts::duration(f64::from(part) * length);
    let x = (place.left() + place.width() * part).clamp(place.left() + 32.0, place.right() - 32.0);
    let middle = pos2(x, place.top() - space::MEDIUM);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        ui.scope_id().with("tag"),
    ));
    painter.rect_filled(
        Rect::from_center_size(middle, vec2(56.0, 22.0)),
        radius::SMALL,
        colours.raised,
    );
    painter.text(
        middle,
        Align2::CENTER_CENTER,
        words,
        face::small(),
        colours.text,
    );
}

fn tracks(ui: &mut Ui, model: &mut Model) {
    let (sounds, subtitles) = (model.status.sounds.clone(), model.status.subtitles.clone());
    let button = parts::symbol(
        ui,
        Icon::Tracks,
        "Sound and subtitles",
        "",
        &ON_PICTURE,
        subtitles.iter().any(|track| track.is_chosen),
    );
    egui::Popup::menu(&button).show(|ui| {
        ui.set_min_width(176.0);
        ui.label(egui::RichText::new("Sound").font(face::small()).weak());
        if sounds.is_empty() {
            ui.weak("None");
        }
        for Track {
            number,
            name,
            is_chosen,
        } in &sounds
        {
            if ui.radio(*is_chosen, name).clicked() {
                model.choose_sound(*number);
            }
        }
        ui.separator();
        ui.label(egui::RichText::new("Subtitles").font(face::small()).weak());
        if ui
            .radio(!subtitles.iter().any(|track| track.is_chosen), "Off")
            .clicked()
        {
            model.choose_subtitles(None);
        }
        for Track {
            number,
            name,
            is_chosen,
        } in &subtitles
        {
            if ui.radio(*is_chosen, name).clicked() {
                model.choose_subtitles(Some(*number));
            }
        }
    });
}

fn qualities(ui: &mut Ui, model: &mut Model) {
    let (qualities, chosen) = model.qualities.clone();
    if qualities.len() < 2 {
        return;
    }
    let name = |place: usize| {
        qualities.get(place).map_or(String::new(), |quality| {
            if quality.height > 0 {
                format!("{}p", quality.height)
            } else {
                format!("{} kb/s", quality.bandwidth / 1000)
            }
        })
    };
    let words = egui::RichText::new(name(chosen))
        .font(theme::font(face::SMALL))
        .color(ON_PICTURE.text);
    let button = ui.add(
        egui::Button::new(words)
            .fill(egui::Color32::TRANSPARENT)
            .stroke((1.0, ON_PICTURE.edge))
            .min_size(vec2(64.0, 24.0)),
    );
    egui::Popup::menu(&button).show(|ui| {
        for place in 0..qualities.len() {
            if ui.radio(place == chosen, name(place)).clicked() {
                model.choose_quality(place);
            }
        }
    });
}
