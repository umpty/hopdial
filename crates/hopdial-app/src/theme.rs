use std::sync::Arc;

use egui::epaint::text::{FontData, FontDefinitions, FontFamily};
use egui::{
    Color32, Context, CornerRadius, FontId, Margin, Painter, Pos2, Rect, Shape, Stroke, TextStyle,
    Theme, Vec2, vec2,
};

/// Distances. Everything lies on steps of 4.
pub(crate) mod space {
    pub(crate) const TINY: f32 = 4.0;
    pub(crate) const SMALL: f32 = 8.0;
    pub(crate) const MEDIUM: f32 = 12.0;
    pub(crate) const LARGE: f32 = 16.0;
    pub(crate) const WIDE: f32 = 24.0;
}

/// Sizes of things.
pub(crate) mod size {
    pub(crate) const ICON: f32 = 16.0;
    pub(crate) const CONTROL: f32 = 32.0;
    pub(crate) const GROUP: f32 = 28.0;
    pub(crate) const ROW: f32 = 48.0;
    pub(crate) const PROGRAMME: f32 = 32.0;
    pub(crate) const TILE: f32 = 32.0;
    pub(crate) const BAR: f32 = 56.0;
    pub(crate) const SIDEBAR: f32 = 208.0;
    pub(crate) const LIST: f32 = 336.0;
    pub(crate) const GUIDE: f32 = 224.0;
    pub(crate) const DIALOG: f32 = 400.0;
    pub(crate) const LEAST: [f32; 2] = [880.0, 520.0];
    pub(crate) const FIRST: [f32; 2] = [1240.0, 760.0];
    pub(crate) const SMALL: [f32; 2] = [400.0, 225.0];
}

pub(crate) mod radius {
    pub(crate) const SMALL: u8 = 4;
    pub(crate) const CONTROL: u8 = 6;
    pub(crate) const DIALOG: u8 = 12;
}

pub(crate) mod face {
    use egui::{FontFamily, FontId};

    pub(crate) const SMALL: f32 = 11.5;
    pub(crate) const BODY: f32 = 13.5;
    pub(crate) const TITLE: f32 = 17.0;

    pub(crate) fn body() -> FontId {
        FontId::proportional(BODY)
    }

    pub(crate) fn small() -> FontId {
        FontId::proportional(SMALL)
    }

    pub(crate) fn strong(size: f32) -> FontId {
        FontId::new(size, FontFamily::Name("strong".into()))
    }
}

/// The colours by what they are for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Colours {
    pub(crate) background: Color32,
    pub(crate) sidebar: Color32,
    pub(crate) raised: Color32,
    pub(crate) hover: Color32,
    pub(crate) chosen: Color32,
    pub(crate) line: Color32,
    pub(crate) edge: Color32,
    pub(crate) text: Color32,
    pub(crate) quiet: Color32,
    pub(crate) accent: Color32,
    pub(crate) on_accent: Color32,
    pub(crate) danger: Color32,
}

const DARK: Colours = Colours {
    background: Color32::from_rgb(0x17, 0x18, 0x1a),
    sidebar: Color32::from_rgb(0x1f, 0x20, 0x23),
    raised: Color32::from_rgb(0x2a, 0x2c, 0x30),
    hover: Color32::from_rgb(0x26, 0x28, 0x2b),
    chosen: Color32::from_rgb(0x1d, 0x3f, 0x49),
    line: Color32::from_rgb(0x2e, 0x30, 0x34),
    edge: Color32::from_rgb(0x74, 0x79, 0x81),
    text: Color32::from_rgb(0xec, 0xed, 0xee),
    quiet: Color32::from_rgb(0xa3, 0xa8, 0xaf),
    accent: Color32::from_rgb(0x48, 0xd3, 0xf0),
    on_accent: Color32::from_rgb(0x0b, 0x1d, 0x22),
    danger: Color32::from_rgb(0xff, 0x8a, 0x80),
};

const LIGHT: Colours = Colours {
    background: Color32::from_rgb(0xfb, 0xfb, 0xfa),
    sidebar: Color32::from_rgb(0xf0, 0xf1, 0xf1),
    raised: Color32::from_rgb(0xff, 0xff, 0xff),
    hover: Color32::from_rgb(0xec, 0xee, 0xee),
    chosen: Color32::from_rgb(0xcd, 0xec, 0xf3),
    line: Color32::from_rgb(0xdd, 0xdf, 0xe0),
    edge: Color32::from_rgb(0x84, 0x89, 0x8e),
    text: Color32::from_rgb(0x1b, 0x1d, 0x1f),
    quiet: Color32::from_rgb(0x5a, 0x60, 0x66),
    accent: Color32::from_rgb(0x07, 0x6d, 0x84),
    on_accent: Color32::from_rgb(0xff, 0xff, 0xff),
    danger: Color32::from_rgb(0xb3, 0x26, 0x1e),
};

/// Colours of what lies on the picture, which can have any colour itself. They are the same in light and dark.
pub(crate) const ON_PICTURE: Colours = Colours {
    background: Color32::BLACK,
    sidebar: Color32::from_rgba_premultiplied(0x10, 0x11, 0x12, 0xe6),
    raised: Color32::from_rgba_premultiplied(0x10, 0x11, 0x12, 0xe6),
    hover: Color32::from_rgba_premultiplied(0x30, 0x30, 0x30, 0x30),
    chosen: Color32::from_rgb(0x1d, 0x3f, 0x49),
    line: Color32::from_rgba_premultiplied(0x40, 0x40, 0x40, 0x40),
    edge: Color32::from_rgb(0x90, 0x94, 0x9a),
    text: Color32::from_rgb(0xf4, 0xf5, 0xf5),
    quiet: Color32::from_rgb(0xc4, 0xc8, 0xcc),
    accent: Color32::from_rgb(0x48, 0xd3, 0xf0),
    on_accent: Color32::from_rgb(0x0b, 0x1d, 0x22),
    danger: Color32::from_rgb(0xff, 0x8a, 0x80),
};

pub(crate) fn colours(ui: &egui::Ui) -> Colours {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

/// Sets faces, colours and sizes for everything.
pub(crate) fn install(context: &Context) {
    let mut fonts = FontDefinitions::empty();
    for (name, bytes) in [
        ("regular", &include_bytes!("../fonts/Inter-Regular.ttf")[..]),
        ("strong", &include_bytes!("../fonts/Inter-SemiBold.ttf")[..]),
    ] {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    let family = |name: &str| vec![name.to_owned()];
    fonts
        .families
        .insert(FontFamily::Proportional, family("regular"));
    fonts
        .families
        .insert(FontFamily::Monospace, family("regular"));
    fonts
        .families
        .insert(FontFamily::Name("strong".into()), family("strong"));
    context.set_fonts(fonts);
    for (theme, colours) in [(Theme::Dark, DARK), (Theme::Light, LIGHT)] {
        context.style_mut_of(theme, |style| {
            style.text_styles = [
                (TextStyle::Small, face::small()),
                (TextStyle::Body, face::body()),
                (TextStyle::Button, face::body()),
                (TextStyle::Monospace, face::body()),
                (TextStyle::Heading, face::strong(face::TITLE)),
            ]
            .into();
            style.spacing.item_spacing = vec2(space::SMALL, space::SMALL);
            style.spacing.button_padding = vec2(space::MEDIUM, space::SMALL);
            style.spacing.interact_size = vec2(size::CONTROL, size::CONTROL);
            style.spacing.menu_margin = Margin::same(4);
            style.animation_time = 0.12;
            paint(&mut style.visuals, &colours);
        });
    }
}

fn paint(visuals: &mut egui::Visuals, colours: &Colours) {
    visuals.panel_fill = colours.background;
    visuals.window_fill = colours.raised;
    visuals.window_stroke = Stroke::new(1.0, colours.line);
    visuals.window_corner_radius = CornerRadius::same(radius::DIALOG);
    visuals.menu_corner_radius = CornerRadius::same(radius::CONTROL);
    visuals.extreme_bg_color = colours.background;
    visuals.selection.bg_fill = colours.chosen;
    visuals.selection.stroke = Stroke::new(2.0, colours.accent);
    visuals.hyperlink_color = colours.accent;
    visuals.error_fg_color = colours.danger;
    visuals.weak_text_color = Some(colours.quiet);
    for (widget, fill, edge) in [
        (
            &mut visuals.widgets.noninteractive,
            colours.background,
            colours.line,
        ),
        (&mut visuals.widgets.inactive, colours.raised, colours.edge),
        (&mut visuals.widgets.hovered, colours.hover, colours.edge),
        (&mut visuals.widgets.active, colours.chosen, colours.accent),
        (&mut visuals.widgets.open, colours.hover, colours.edge),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, edge);
        widget.fg_stroke = Stroke::new(1.0, colours.text);
        widget.corner_radius = CornerRadius::same(radius::CONTROL);
        widget.expansion = 0.0;
    }
}

/// The symbols. Each is drawn on a square of 16 with lines of 1.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icon {
    Play,
    Pause,
    Sound,
    Silent,
    Star,
    StarFull,
    Whole,
    Back,
    Tracks,
    Small,
    Plus,
    More,
    Search,
    Close,
    Clock,
}

pub(crate) fn icon(painter: &Painter, middle: Pos2, icon: Icon, colour: Color32) {
    let at = |x: f32, y: f32| middle + vec2(x - 8.0, y - 8.0);
    let stroke = Stroke::new(1.5, colour);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|(x, y)| at(*x, *y)).collect(),
            stroke,
        ));
    };
    let block = |x: f32, y: f32, width: f32, height: f32| {
        painter.rect_filled(
            Rect::from_min_size(at(x, y), Vec2::new(width, height)),
            1.0,
            colour,
        );
    };
    match icon {
        Icon::Star | Icon::StarFull => star(painter, middle, icon == Icon::StarFull, colour),
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![at(4.5, 2.5), at(13.5, 8.0), at(4.5, 13.5)],
                colour,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            block(3.5, 3.0, 3.0, 10.0);
            block(9.5, 3.0, 3.0, 10.0);
        }
        Icon::Sound | Icon::Silent => {
            painter.add(Shape::convex_polygon(
                vec![at(1.5, 6.0), at(4.0, 6.0), at(4.0, 10.0), at(1.5, 10.0)],
                colour,
                Stroke::NONE,
            ));
            painter.add(Shape::convex_polygon(
                vec![at(3.5, 6.0), at(8.0, 2.5), at(8.0, 13.5), at(3.5, 10.0)],
                colour,
                Stroke::NONE,
            ));
            if icon == Icon::Sound {
                line(&[(10.3, 5.6), (11.3, 8.0), (10.3, 10.4)]);
                line(&[(12.6, 3.6), (14.4, 8.0), (12.6, 12.4)]);
            } else {
                line(&[(10.5, 6.0), (14.5, 10.0)]);
                line(&[(14.5, 6.0), (10.5, 10.0)]);
            }
        }
        Icon::Whole => {
            line(&[(2.0, 5.5), (2.0, 2.0), (5.5, 2.0)]);
            line(&[(10.5, 2.0), (14.0, 2.0), (14.0, 5.5)]);
            line(&[(14.0, 10.5), (14.0, 14.0), (10.5, 14.0)]);
            line(&[(5.5, 14.0), (2.0, 14.0), (2.0, 10.5)]);
        }
        Icon::Back => line(&[(10.0, 3.0), (5.0, 8.0), (10.0, 13.0)]),
        Icon::Tracks => {
            painter.rect_stroke(
                Rect::from_min_max(at(1.5, 3.0), at(14.5, 13.0)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            line(&[(4.0, 8.0), (7.0, 8.0)]);
            line(&[(9.0, 8.0), (12.0, 8.0)]);
            line(&[(4.0, 10.5), (12.0, 10.5)]);
        }
        Icon::Small => {
            painter.rect_stroke(
                Rect::from_min_max(at(1.5, 2.5), at(14.5, 13.5)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            block(8.0, 8.0, 5.0, 4.0);
        }
        Icon::Plus => {
            line(&[(8.0, 3.0), (8.0, 13.0)]);
            line(&[(3.0, 8.0), (13.0, 8.0)]);
        }
        Icon::More => {
            for x in [3.0, 8.0, 13.0] {
                painter.circle_filled(at(x, 8.0), 1.4, colour);
            }
        }
        Icon::Search => {
            painter.circle_stroke(at(7.0, 7.0), 4.5, stroke);
            line(&[(10.3, 10.3), (14.0, 14.0)]);
        }
        Icon::Close => {
            line(&[(4.0, 4.0), (12.0, 12.0)]);
            line(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Clock => {
            painter.circle_stroke(at(8.0, 8.0), 6.0, stroke);
            line(&[(8.0, 4.5), (8.0, 8.0), (10.5, 9.5)]);
        }
    }
}

fn star(painter: &Painter, middle: Pos2, is_full: bool, colour: Color32) {
    let points: Vec<Pos2> = (0_u8..10)
        .map(|corner| {
            let angle = (f32::from(corner) * 36.0 - 90.0).to_radians();
            let far = if corner % 2 == 0 { 7.0 } else { 3.1 };
            middle + vec2(angle.cos() * far, angle.sin() * far + 0.5)
        })
        .collect();
    if !is_full {
        painter.add(Shape::closed_line(points, Stroke::new(1.2, colour)));
        return;
    }
    for corner in 0..5 {
        let place = corner * 2;
        let part = vec![
            points[place],
            points[place + 1],
            middle + vec2(0.0, 0.5),
            points[(place + 9) % 10],
        ];
        painter.add(Shape::convex_polygon(
            part,
            colour,
            Stroke::new(0.5, colour),
        ));
    }
}

/// How much lighter one colour is than another, from 1 to 21.
#[cfg(test)]
pub(crate) fn contrast(one: Color32, other: Color32) -> f32 {
    let bright = |colour: Color32| {
        let part = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(colour.r()) + 0.7152 * part(colour.g()) + 0.0722 * part(colour.b())
    };
    let (one, other) = (bright(one), bright(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

pub(crate) fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_can_be_read() {
        for (name, colours) in [("dark", DARK), ("light", LIGHT)] {
            for ground in [
                colours.background,
                colours.sidebar,
                colours.raised,
                colours.hover,
                colours.chosen,
            ] {
                for text in [colours.text, colours.quiet] {
                    assert!(
                        contrast(text, ground) >= 4.5,
                        "{name}: {text:?} on {ground:?} is {}",
                        contrast(text, ground)
                    );
                }
                assert!(
                    contrast(colours.accent, ground) >= 3.0,
                    "{name}: the accent on {ground:?}"
                );
            }
            assert!(contrast(colours.on_accent, colours.accent) >= 4.5, "{name}");
            assert!(
                contrast(colours.danger, colours.background) >= 4.5,
                "{name}"
            );
            assert!(contrast(colours.edge, colours.background) >= 3.0, "{name}");
        }
    }
}
