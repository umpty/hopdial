use egui::{Role, Sense, Ui, WidgetInfo, pos2, vec2};
use hopdial_core::guide::Shown;

use super::parts;
use crate::model::{Model, Spot, now};
use crate::theme::{self, Icon, face, radius, size, space};

const HOUR: f32 = 52.0;

/// The programmes of the channel that plays, with the past as far as it can be seen.
pub(super) fn draw(ui: &mut Ui, model: &mut Model, spot: Spot) {
    let colours = theme::colours(ui);
    let place = ui.max_rect();
    ui.painter().rect_filled(place, 0.0, colours.background);
    let moment = now();
    let programmes = model.programmes(spot, moment);
    let current = programmes
        .iter()
        .position(|shown| shown.stop > moment)
        .unwrap_or(0);
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut wanted = None;
    let mut area = egui::ScrollArea::vertical()
        .auto_shrink(false)
        .id_salt(("programmes", spot));
    let id = ui.scope_id().with(("begun", spot));
    if ui.data(|data| data.get_temp::<bool>(id)).is_none() {
        ui.data_mut(|data| data.insert_temp(id, true));
        #[expect(clippy::cast_precision_loss, reason = "a small number")]
        let top = current as f32 * size::PROGRAMME;
        area = area.vertical_scroll_offset(top);
    }
    area.show_rows(ui, size::PROGRAMME, programmes.len(), |ui, range| {
        for place in range {
            let shown = &programmes[place];
            let can_see = shown.start < moment && model.can_see(spot, shown, moment);
            let day = place == 0 || local(shown.start).0 != local(programmes[place - 1].start).0;
            if line(
                ui,
                shown,
                place == current && shown.start <= moment,
                can_see,
                day,
            ) {
                wanted = Some(shown.clone());
            }
        }
    });
    if let Some(shown) = wanted {
        model.play_past(spot, &shown);
    }
}

fn line(ui: &mut Ui, shown: &Shown, is_now: bool, can_see: bool, says_day: bool) -> bool {
    let colours = theme::colours(ui);
    let sense = if can_see {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), size::PROGRAMME), sense);
    let inner = rect.shrink2(vec2(space::SMALL, 0.0));
    let (day, time) = local(shown.start);
    response.widget_info(|| {
        let role = if can_see { Role::Button } else { Role::Label };
        WidgetInfo::labeled(role, true, format!("{day} {time} {}", shown.title))
    });
    if is_now {
        ui.painter()
            .rect_filled(inner, radius::CONTROL, colours.chosen);
    } else if response.hovered() && can_see {
        ui.painter()
            .rect_filled(inner, radius::CONTROL, colours.hover);
    }
    let middle = rect.center().y;
    let mut left = inner.left() + space::SMALL;
    if is_now || says_day {
        let day = if is_now { "Now" } else { &day };
        parts::words(
            ui,
            pos2(left, middle),
            HOUR,
            day,
            face::small(),
            colours.quiet,
        );
    }
    left += HOUR;
    parts::words(
        ui,
        pos2(left, middle),
        HOUR,
        &time,
        face::body(),
        colours.quiet,
    );
    left += HOUR;
    let right = inner.right() - space::SMALL - size::ICON;
    let words = if shown.part.is_empty() {
        shown.title.clone()
    } else {
        format!("{}: {}", shown.title, shown.part)
    };
    let font = if is_now {
        face::strong(face::BODY)
    } else {
        face::body()
    };
    parts::words(
        ui,
        pos2(left, middle),
        right - left - space::SMALL,
        &words,
        font,
        colours.text,
    );
    if can_see {
        theme::icon(
            ui.painter(),
            pos2(right + space::SMALL, middle),
            Icon::Clock,
            colours.quiet,
        );
    }
    parts::ring(ui, inner, &response, &colours);
    let is_clicked = response.clicked();
    if !shown.description.is_empty() {
        response.on_hover_ui(|ui| {
            ui.set_max_width(size::DIALOG);
            ui.label(&shown.description);
        });
    }
    is_clicked
}

/// The day and the time on the clock of this machine.
fn local(second: i64) -> (String, String) {
    let zone = jiff::tz::TimeZone::system();
    let Ok(moment) = jiff::Timestamp::from_second(second) else {
        return (String::new(), String::new());
    };
    let moment = zone.to_datetime(moment);
    (
        moment.strftime("%a %-d").to_string(),
        moment.strftime("%H:%M").to_string(),
    )
}
