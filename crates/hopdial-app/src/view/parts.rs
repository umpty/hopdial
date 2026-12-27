use egui::{
    Color32, FontId, Rect, Response, Role, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, pos2,
    vec2,
};

use crate::theme::{self, Colours, Icon, face, radius, size, space};

/// Draws something in a place of its own, and nothing of it outside.
pub(crate) fn inside<R>(
    ui: &mut Ui,
    place: Rect,
    name: &str,
    draw: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut inner = ui.new_child(UiBuilder::new().id_salt(name).max_rect(place));
    inner.set_clip_rect(place.intersect(ui.clip_rect()));
    draw(&mut inner)
}

/// The ring around what has the keyboard.
pub(crate) fn ring(ui: &Ui, place: Rect, response: &Response, colours: &Colours) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            place.shrink(1.0),
            radius::CONTROL,
            Stroke::new(2.0, colours.accent),
            egui::StrokeKind::Inside,
        );
    }
}

/// A button with a symbol. Its name is for the pointer that rests on it and for screen readers.
/// A picture as large as it fits into a tile, in its own proportions.
pub(crate) fn picture(ui: &Ui, tile: Rect, (texture, size): (egui::TextureId, Vec2)) {
    let inner = tile.shrink(space::TINY / 2.0);
    let place = Rect::from_center_size(
        tile.center(),
        size * (inner.width() / size.x).min(inner.height() / size.y),
    );
    let whole = Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(texture, place, whole, Color32::WHITE);
}

pub(crate) fn symbol(
    ui: &mut Ui,
    icon: Icon,
    name: &str,
    keys: &str,
    colours: &Colours,
    is_on: bool,
) -> Response {
    let (place, response) = ui.allocate_exact_size(Vec2::splat(size::CONTROL), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
    if response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(place, radius::CONTROL, colours.line);
    } else if response.hovered() {
        ui.painter()
            .rect_filled(place, radius::CONTROL, colours.hover);
    }
    theme::icon(
        ui.painter(),
        place.center(),
        icon,
        if is_on { colours.accent } else { colours.text },
    );
    ring(ui, place, &response, colours);
    let words = if keys.is_empty() {
        name.to_owned()
    } else {
        format!("{name}  {keys}")
    };
    response.on_hover_text(words)
}

/// One line of text that ends in dots when it does not fit. Gives how wide it became.
///
/// The drawing library puts the letters of a word right, but the words of a line always from left to right. For
/// writing that goes the other way they are put in order here.
#[expect(
    clippy::needless_pass_by_value,
    reason = "a face is made where it is used"
)]
pub(crate) fn words(
    ui: &Ui,
    from: egui::Pos2,
    width: f32,
    text: &str,
    font: FontId,
    colour: Color32,
) -> f32 {
    let measure = |text: &str| {
        ui.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(text.to_owned(), font.clone(), colour)
                .size()
                .x
        })
    };
    let text = in_order(text, |text| measure(text) <= width);
    let mut job = egui::text::LayoutJob::simple_singleline(text, font.clone(), colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let place = pos2(from.x, from.y - galley.size().y / 2.0);
    let used = galley.size().x;
    ui.painter().galley(place, galley, colour);
    used
}

/// Puts the words of a line that begins from the right in the order in which they are drawn from the left. What does not
/// fit is left out at its end, which then is on the left.
fn in_order(text: &str, fits: impl Fn(&str) -> bool) -> String {
    let is_left = |word: &&str| word.chars().any(goes_left);
    let words: Vec<&str> = text.split(' ').collect();
    if !words.iter().any(&is_left) {
        return text.to_owned();
    }
    let begins_right = text
        .chars()
        .find(|character| character.is_alphabetic())
        .is_some_and(goes_left);
    if !begins_right {
        // Only the words that go to the left change places with each other.
        let runs = words.chunk_by(|one, next| is_left(one) && is_left(next));
        return runs
            .flat_map(|run| run.iter().rev())
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut count = words.len();
    loop {
        let mut line: Vec<&str> = Vec::with_capacity(count + 1);
        // Words that go to the right keep their order among each other.
        for run in words[..count]
            .chunk_by(|one, next| !is_left(one) && !is_left(next))
            .rev()
        {
            line.extend(run);
        }
        if count < words.len() {
            line.insert(0, "\u{2026}");
        }
        let line = line.join(" ");
        if count <= 1 || fits(&line) {
            return line;
        }
        count -= 1;
    }
}

/// Whether a letter belongs to a writing that goes from right to left.
fn goes_left(letter: char) -> bool {
    matches!(letter, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}' | '\u{10800}'..='\u{10FFF}' | '\u{1E800}'..='\u{1EFFF}')
}

/// How far something is, as a thin line.
pub(crate) fn progress(ui: &Ui, place: Rect, part: f32, colours: &Colours) {
    ui.painter().rect_filled(place, 1.0, colours.line);
    let mut done = place;
    done.set_width(place.width() * part.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 1.0, colours.accent);
}

/// The main button of a dialog.
pub(crate) fn main_button(ui: &mut Ui, words: &str, can: bool) -> bool {
    let colours = theme::colours(ui);
    let button = egui::Button::new(egui::RichText::new(words).color(if can {
        colours.on_accent
    } else {
        colours.quiet
    }))
    .fill(if can { colours.accent } else { colours.hover })
    .stroke(Stroke::NONE)
    .min_size(vec2(96.0, size::CONTROL));
    ui.add_enabled(can, button).clicked()
}

/// A state in the middle of an empty place: what it is, and what can be done.
pub(crate) fn empty(ui: &mut Ui, title: &str, action: Option<&str>) -> bool {
    let colours = theme::colours(ui);
    let place = ui.available_rect_before_wrap();
    let mut is_clicked = false;
    let height = if action.is_some() { 72.0 } else { 24.0 };
    let middle = Rect::from_center_size(
        place.center(),
        vec2((place.width() - 2.0 * space::WIDE).max(0.0), height),
    );
    inside(ui, middle, "empty", |ui| {
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(title)
                    .font(face::body())
                    .color(colours.quiet),
            );
            if let Some(action) = action {
                ui.add_space(space::TINY);
                is_clicked = main_button(ui, action, true);
            }
        });
    });
    is_clicked
}

/// Hours, minutes and seconds.
pub(crate) fn duration(seconds: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a length in seconds, not below zero"
    )]
    let seconds = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_words_in_the_order_of_their_writing() {
        let all = |text: &str| in_order(text, |_| true);
        assert_eq!(all("One Two"), "One Two");
        assert_eq!(all("قناة الأخبار"), "الأخبار قناة");
        assert_eq!(all("قناة Sport One HD ١"), "١ Sport One HD قناة");
        assert_eq!(all("AR: قناة الأخبار HD"), "AR: الأخبار قناة HD");
        assert_eq!(all(""), "");
        assert_eq!(
            in_order("ا ب ج د", |line| line.chars().count() <= 6),
            "\u{2026} ب ا"
        );
        assert_eq!(in_order("ا ب", |_| false), "\u{2026} ا");
    }

    #[test]
    fn writes_durations() {
        assert_eq!(duration(5.0), "0:05");
        assert_eq!(duration(3725.9), "1:02:05");
        assert_eq!(duration(-1.0), "0:00");
    }
}
