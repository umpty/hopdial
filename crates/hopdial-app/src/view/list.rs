use egui::{Align2, Id, Rect, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use hopdial_core::playlist::Kind;
use hopdial_core::text;

use super::{Look, dialogs, parts};
use crate::model::{Lines, Model, Progress, Spot, View, now};
use crate::theme::{self, Icon, face, radius, size, space};

pub(super) fn search_id() -> Id {
    Id::unique("search")
}

/// Puts the keyboard into the search field, behind what is there.
pub(super) fn take_keyboard(ui: &Ui, length: usize) {
    ui.memory_mut(|memory| memory.request_focus(search_id()));
    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), search_id()).unwrap_or_default();
    let end = egui::text::CCursor::new(length);
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(end)));
    state.store(ui.ctx(), search_id());
}

/// The channels, with the field that finds them.
pub(super) fn draw(ui: &mut Ui, look: &mut Look, model: &mut Model) {
    let place = ui.max_rect();
    let (top, rest) = place.split_top_bottom_at_y(place.top() + size::CONTROL + 2.0 * space::SMALL);
    parts::inside(ui, top.shrink(space::SMALL), "find", |ui| {
        field(ui, look, model);
    });
    parts::inside(ui, rest, "rows", |ui| {
        if model.series.is_some() {
            series(ui, model);
        } else if model.rows.is_empty() {
            nothing(ui, look, model);
        } else {
            rows(ui, look, model);
        }
    });
}

fn field(ui: &mut Ui, look: &mut Look, model: &mut Model) {
    let colours = theme::colours(ui);
    let place = ui.max_rect();
    let field = egui::TextEdit::singleline(&mut model.typed)
        .id(search_id())
        .hint_text(egui::RichText::new("Search").color(colours.quiet))
        .font(face::body())
        .margin(egui::Margin {
            left: 32,
            right: 32,
            top: 7,
            bottom: 7,
        })
        .desired_width(place.width())
        .min_size(vec2(place.width(), size::CONTROL));
    let response = ui.put(place, field);
    response.widget_info(|| WidgetInfo::labeled(Role::SearchInput, true, "Search"));
    theme::icon(
        ui.painter(),
        pos2(place.left() + size::ICON, place.center().y),
        Icon::Search,
        colours.quiet,
    );
    if response.changed() {
        model.search();
        look.follows = true;
    }
    if !model.typed.is_empty() {
        let button = Rect::from_center_size(
            pos2(place.right() - size::ICON, place.center().y),
            Vec2::splat(size::CONTROL),
        );
        let is_clicked = parts::inside(ui, button, "clear", |ui| {
            parts::symbol(ui, Icon::Close, "Clear", "Esc", &colours, false).clicked()
        });
        if is_clicked {
            model.typed.clear();
            model.search();
        }
    }
}

fn nothing(ui: &mut Ui, look: &mut Look, model: &Model) {
    if model.shelves.is_empty() {
        if parts::empty(ui, "No lists yet", Some("Add a list")) {
            look.dialog = Some(dialogs::Dialog::add());
        }
    } else if !model.typed.is_empty() {
        parts::empty(ui, "Nothing found", None);
    } else if model
        .shelves
        .iter()
        .any(|shelf| shelf.loaded.is_none() && shelf.list == Progress::Loading)
    {
        parts::empty(ui, "Loading", None);
    } else if let Some(error) = model.shelves.iter().find_map(|shelf| match &shelf.list {
        Progress::Failed(error) if shelf.loaded.is_none() => {
            Some(format!("{}: {error}", shelf.name))
        }
        _ => None,
    }) {
        if parts::empty(ui, &error, Some("Lists")) {
            look.dialog = Some(dialogs::Dialog::Sources);
        }
    } else {
        let words = match model.view {
            View::Favourites => "No favourites yet",
            View::Recent => "Nothing watched yet",
            _ => "Nothing here",
        };
        parts::empty(ui, words, None);
    }
}

fn rows(ui: &mut Ui, look: &mut Look, model: &mut Model) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let height = ui.available_height();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive number"
    )]
    {
        look.page = (height / size::ROW) as usize;
    }
    let mut area = egui::ScrollArea::vertical().auto_shrink(false).id_salt((
        "rows",
        model.view,
        model.typed.is_empty(),
    ));
    let id = ui.make_persistent_id("offset");
    if look.follows {
        look.follows = false;
        let offset: f32 = ui.data(|data| data.get_temp(id)).unwrap_or(0.0);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a list is shorter than what a number holds exactly"
        )]
        let top = model.chosen as f32 * size::ROW;
        if top < offset {
            area = area.vertical_scroll_offset(top);
        } else if top + size::ROW > offset + height {
            area = area.vertical_scroll_offset(top + size::ROW - height);
        }
    }
    let moment = now();
    let count = model.rows.len();
    let output = area.show_rows(ui, size::ROW, count, |ui, range| {
        for place in range {
            if let Some(spot) = model.rows.get(place).copied() {
                row(ui, look, model, place, spot, moment);
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(id, output.state.clamped_offset().y));
}

fn row(ui: &mut Ui, look: &mut Look, model: &mut Model, place: usize, spot: Spot, moment: i64) {
    let colours = theme::colours(ui);
    let Some(entry) = model.entry(spot) else {
        return;
    };
    let (name, kind) = (entry.name.clone(), entry.kind);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), size::ROW), Sense::click());
    let is_playing = model
        .playing
        .as_ref()
        .is_some_and(|playing| playing.spot == Some(spot));
    let lines = if kind == Kind::Live {
        model.lines(spot, moment)
    } else {
        Lines::default()
    };
    let is_chosen = model.chosen == place;
    response.widget_info(|| {
        let now = lines.now.as_ref();
        let words = now.map_or(name.to_string(), |now| format!("{name}, {}", now.title));
        WidgetInfo::selected(Role::ListBoxOption, true, is_chosen, words)
    });
    let inner = rect.shrink2(vec2(space::SMALL, 0.0));
    if is_chosen {
        ui.painter()
            .rect_filled(inner, radius::CONTROL, colours.chosen);
    } else if response.hovered() {
        ui.painter()
            .rect_filled(inner, radius::CONTROL, colours.hover);
    }
    let tile = Rect::from_min_size(
        pos2(
            inner.left() + space::SMALL,
            rect.center().y - size::TILE / 2.0,
        ),
        Vec2::splat(size::TILE),
    );
    ui.painter()
        .rect_filled(tile, radius::CONTROL, colours.raised);
    if is_playing {
        theme::icon(ui.painter(), tile.center(), Icon::Play, colours.accent);
    } else if let Some(picture) = model.picture(spot) {
        parts::picture(ui, tile, picture);
    } else {
        let font = face::strong(face::SMALL);
        ui.painter().text(
            tile.center(),
            Align2::CENTER_CENTER,
            initials(&name),
            font,
            colours.quiet,
        );
    }
    let star = Rect::from_center_size(
        pos2(inner.right() - space::LARGE, rect.center().y),
        Vec2::splat(size::GROUP),
    );
    let is_near = response.hovered() || ui.rect_contains_pointer(rect);
    let is_starred = favourite(ui, star, &name, model.is_favourite(spot), is_near);
    let left = tile.right() + space::MEDIUM;
    let words = Rect::from_min_max(
        pos2(left, rect.top()),
        pos2(star.left() - space::TINY, rect.bottom()),
    );
    title(ui, words, &name, &lines, is_playing, moment);
    parts::ring(ui, inner, &response, &colours);
    if is_starred {
        model.toggle_favourite(spot);
    } else if response.clicked() {
        model.chosen = place;
        model.play(spot);
        look.has_list = false;
        ui.memory_mut(|memory| memory.surrender_focus(response.id));
    }
}

/// The star of a line, which is only seen when it is on or when the pointer is near.
fn favourite(ui: &Ui, place: Rect, name: &str, is_on: bool, is_near: bool) -> bool {
    let colours = theme::colours(ui);
    let response = ui.interact(
        place,
        ui.next_auto_id().with(("star", name)),
        Sense::click(),
    );
    response.widget_info(|| {
        WidgetInfo::selected(Role::CheckBox, true, is_on, format!("Favourite {name}"))
    });
    if is_on {
        theme::icon(ui.painter(), place.center(), Icon::StarFull, colours.accent);
    } else if is_near || response.has_focus() {
        theme::icon(ui.painter(), place.center(), Icon::Star, colours.quiet);
    }
    parts::ring(ui, place, &response, &colours);
    response.clicked()
}

/// The name of a channel, with what is on and how far that is.
fn title(ui: &Ui, place: Rect, name: &str, lines: &Lines, is_playing: bool, moment: i64) {
    let colours = theme::colours(ui);
    let font = if is_playing {
        face::strong(face::BODY)
    } else {
        face::body()
    };
    let Some(now) = &lines.now else {
        parts::words(
            ui,
            place.left_center(),
            place.width(),
            name,
            font,
            colours.text,
        );
        return;
    };
    let line = |y: f32| pos2(place.left(), place.top() + y);
    parts::words(ui, line(15.0), place.width(), name, font, colours.text);
    parts::words(
        ui,
        line(31.0),
        place.width(),
        &now.title,
        face::small(),
        colours.quiet,
    );
    #[expect(clippy::cast_precision_loss, reason = "hours in seconds")]
    let part = (moment - now.start) as f32 / (now.stop - now.start).max(1) as f32;
    let bar = Rect::from_min_size(line(size::ROW - 6.0), vec2(place.width(), 2.0));
    parts::progress(ui, bar, part, &colours);
}

fn series(ui: &mut Ui, model: &mut Model) {
    let colours = theme::colours(ui);
    let Some(series) = &model.series else { return };
    let mut is_left = false;
    ui.horizontal(|ui| {
        ui.add_space(space::SMALL);
        is_left = parts::symbol(ui, Icon::Back, "Back", "Esc", &colours, false).clicked();
        let place = ui.available_rect_before_wrap();
        parts::words(
            ui,
            place.left_center(),
            place.width() - space::SMALL,
            &series.name,
            face::strong(face::BODY),
            colours.text,
        );
    });
    let mut wanted = None;
    match &series.list {
        None => {
            parts::empty(ui, "Loading", None);
        }
        Some(Err(error)) => {
            parts::empty(ui, error, None);
        }
        Some(Ok(list)) if list.entries.is_empty() => {
            parts::empty(ui, "No parts", None);
        }
        Some(Ok(list)) => {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                ui,
                size::PROGRAMME,
                list.entries.len(),
                |ui, range| {
                    for place in range {
                        let entry = &list.entries[place];
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(ui.available_width(), size::PROGRAMME),
                            Sense::click(),
                        );
                        response
                            .widget_info(|| WidgetInfo::labeled(Role::Button, true, &entry.name));
                        let inner = rect.shrink2(vec2(space::SMALL, 0.0));
                        if response.hovered() {
                            ui.painter()
                                .rect_filled(inner, radius::CONTROL, colours.hover);
                        }
                        parts::words(
                            ui,
                            pos2(inner.left() + space::SMALL, rect.center().y),
                            inner.width() - 2.0 * space::SMALL,
                            &entry.name,
                            face::body(),
                            colours.text,
                        );
                        parts::ring(ui, inner, &response, &colours);
                        if response.clicked() {
                            wanted = Some(place);
                        }
                    }
                },
            );
        }
    }
    if is_left {
        model.series = None;
    } else if let Some(place) = wanted {
        model.play_part(place);
    }
}

/// Up to two letters that stand for a name. What stands before a colon or a line is mostly a country.
fn initials(name: &str) -> String {
    let name = name.split_once([':', '|']).map_or(name, |(_, name)| name);
    let words = name
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let letters: String = words
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect();
    text::name(&letters.to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_initials() {
        assert_eq!(initials("NL: Channel One"), "CO");
        assert_eq!(initials("één"), "É");
        assert_eq!(initials("|||"), "");
    }
}
