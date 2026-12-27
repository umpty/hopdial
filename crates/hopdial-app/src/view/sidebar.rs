use egui::{Role, Sense, Ui, WidgetInfo, pos2, vec2};
use hopdial_core::playlist::Kind;

use super::{Look, dialogs, parts};
use crate::model::{Model, Progress, View};
use crate::theme::{self, Icon, face, radius, size, space};

/// The groups of the lists.
pub(super) fn draw(ui: &mut Ui, look: &mut Look, model: &mut Model) {
    let place = ui.max_rect();
    let (top, foot) =
        place.split_top_bottom_at_y(place.bottom() - size::CONTROL - 2.0 * space::SMALL);
    parts::inside(ui, foot.shrink(space::SMALL), "foot", |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::TINY;
            let colours = theme::colours(ui);
            if parts::symbol(
                ui,
                Icon::Plus,
                "Add a list",
                &super::controls::command("L"),
                &colours,
                false,
            )
            .clicked()
            {
                look.dialog = Some(dialogs::Dialog::add());
            }
            if parts::symbol(ui, Icon::More, "Lists", "", &colours, false).clicked() {
                look.dialog = Some(dialogs::Dialog::Sources);
            }
        });
    });
    parts::inside(ui, top.shrink2(vec2(space::SMALL, 0.0)), "groups", |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(space::SMALL);
                entries(ui, model);
                ui.add_space(space::SMALL);
            });
    });
}

fn entries(ui: &mut Ui, model: &mut Model) {
    let mut wanted = None;
    let view = model.view;
    let is_searching = !model.typed.is_empty();
    let mut item = |ui: &mut Ui, name: &str, target: View, count: Option<usize>, indent: f32| {
        if line(ui, name, count, !is_searching && view == target, indent) {
            wanted = Some(target);
        }
    };
    item(ui, "Favourites", View::Favourites, None, 0.0);
    item(ui, "Recent", View::Recent, None, 0.0);
    ui.add_space(space::SMALL);
    let kinds: Vec<(Kind, &str)> = [
        (Kind::Live, "Live"),
        (Kind::Film, "Films"),
        (Kind::Series, "Series"),
    ]
    .into_iter()
    .filter(|(kind, _)| {
        *kind == Kind::Live
            || model
                .shelves
                .iter()
                .any(|shelf| shelf.groups.contains_key(kind))
            || model.count(*kind) > 0
    })
    .collect();
    for (kind, name) in &kinds {
        item(ui, name, View::All(*kind), Some(model.count(*kind)), 0.0);
    }
    let kind = view.kind().unwrap_or(Kind::Live);
    for (place, shelf) in model.shelves.iter().enumerate() {
        ui.add_space(space::MEDIUM);
        title(ui, &shelf.name, &shelf.list);
        let Some(loaded) = &shelf.loaded else {
            continue;
        };
        for group in shelf.groups.get(&kind).into_iter().flatten() {
            if let Some(name) = loaded.list.groups.get(*group as usize) {
                item(ui, name, View::Group(kind, place, *group), None, 0.0);
            }
        }
    }
    if let Some(wanted) = wanted {
        model.show(wanted);
    }
}

fn title(ui: &mut Ui, name: &str, progress: &Progress) {
    let colours = theme::colours(ui);
    let (place, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), size::GROUP), Sense::hover());
    let state = match progress {
        Progress::Loading => "loading",
        Progress::Ready => "",
        Progress::Failed(_) => "not refreshed",
    };
    let colour = if matches!(progress, Progress::Failed(_)) {
        colours.danger
    } else {
        colours.quiet
    };
    let font = face::small();
    let width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(state.to_owned(), font.clone(), colour)
            .size()
            .x
    });
    let right = place.right() - space::SMALL - width;
    parts::words(
        ui,
        pos2(right, place.center().y),
        width + 1.0,
        state,
        font,
        colour,
    );
    let left = place.left() + space::SMALL;
    parts::words(
        ui,
        pos2(left, place.center().y),
        right - left - space::SMALL,
        name,
        face::strong(face::SMALL),
        colours.quiet,
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Heading, true, format!("{name} {state}")));
    if let Progress::Failed(error) = progress {
        response.on_hover_text(error);
    }
}

fn line(ui: &mut Ui, name: &str, count: Option<usize>, is_chosen: bool, indent: f32) -> bool {
    let colours = theme::colours(ui);
    let (place, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), size::GROUP), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, is_chosen, name));
    if !ui.is_rect_visible(place) {
        return response.clicked();
    }
    if is_chosen {
        ui.painter()
            .rect_filled(place, radius::CONTROL, colours.chosen);
    } else if response.hovered() {
        ui.painter()
            .rect_filled(place, radius::CONTROL, colours.hover);
    }
    let mut right = place.right() - space::SMALL;
    if let Some(count) = count.filter(|count| *count > 0) {
        let count = grouped(count);
        let width = ui.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(count.clone(), face::small(), colours.quiet)
                .size()
                .x
        });
        right -= width;
        parts::words(
            ui,
            pos2(right, place.center().y),
            width + 1.0,
            &count,
            face::small(),
            colours.quiet,
        );
        right -= space::SMALL;
    }
    let left = place.left() + space::SMALL + indent;
    parts::words(
        ui,
        pos2(left, place.center().y),
        right - left,
        name,
        face::body(),
        colours.text,
    );
    parts::ring(ui, place, &response, &colours);
    response.clicked()
}

/// A number with a thin space between thousands.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut result = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            result.push('\u{2009}');
        }
        result.push(digit);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(50_000), "50\u{2009}000");
        assert_eq!(grouped(1_234_567), "1\u{2009}234\u{2009}567");
    }
}
