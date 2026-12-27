use egui::accesskit::Role;
use egui::{Key, Modifiers, Theme};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use egui_system_font_provider::SystemFontProvider;
use hopdial_core::playlist::Kind;
use hopdial_core::session::{Fault, Phase};

use super::{Look, Shape, dialogs};
use crate::deck::{News, Status, Track};
use crate::model::View;
use crate::model::tests::Stand;
use crate::theme;

struct Window {
    look: Look,
    stand: Stand,
}

fn window(stand: Stand, theme: Theme, size: [f32; 2]) -> Harness<'static, Window> {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(2.0)
        .with_theme(theme)
        .with_context_setup(|context| {
            theme::install(context);
            context.add_font_provider(std::sync::Arc::new(SystemFontProvider::new()));
        })
        .allow_missing_glyphs()
        .wgpu()
        .build_ui_state(
            |ui, window: &mut Window| {
                window.stand.model.tick();
                window.look.draw(ui, &mut window.stand.model, None);
            },
            Window {
                look: Look::default(),
                stand,
            },
        );
    harness.run_steps(4);
    harness
}

fn filled() -> Stand {
    let mut stand = Stand::new();
    stand.add_list();
    stand
}

/// Writes a picture for a person to look at, when `HOPDIAL_PICTURES` names a folder.
fn picture(harness: &mut Harness<'_, Window>, name: &str) {
    if let Some(folder) = std::env::var_os("HOPDIAL_PICTURES") {
        let image = harness.render().unwrap();
        image
            .save(std::path::Path::new(&folder).join(format!("{name}.png")))
            .unwrap();
    }
}

const FIRST: [f32; 2] = theme::size::FIRST;

#[test]
fn draws_every_state() {
    for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        let mut empty = window(Stand::new(), theme, FIRST);
        empty.get_by_label("No lists yet");
        picture(&mut empty, &format!("{name}-empty"));

        let mut stand = filled();
        let favourite = stand.model.rows[2];
        stand.model.toggle_favourite(favourite);
        stand.play(0);
        let mut playing = window(stand, theme, FIRST);
        picture(&mut playing, &format!("{name}-playing"));

        let mut stand = filled();
        stand.play(3);
        stand
            .deck
            .0
            .borrow_mut()
            .news
            .push(News::Broke(Fault::Gone(404)));
        stand.model.tick();
        let mut least = window(stand, theme, theme::size::LEAST);
        picture(&mut least, &format!("{name}-least"));

        let mut stand = filled();
        stand.model.show(View::All(Kind::Film));
        let film = stand.model.rows[0];
        stand.model.play(film);
        let track = |number, name: &str, is_chosen| Track {
            number,
            name: name.into(),
            is_chosen,
        };
        stand.deck.0.borrow_mut().status = Status {
            position: 1800.0,
            length: 5400.0,
            sounds: vec![track(1, "Dutch", true), track(2, "English", false)],
            subtitles: vec![track(1, "Dutch", false)],
            ..Status::default()
        };
        stand.until("it plays", |model| model.phase() == Phase::Playing);
        let mut film = window(stand, theme, FIRST);
        picture(&mut film, &format!("{name}-film"));

        for (dialog, part) in [
            (dialogs::Dialog::add(), "add"),
            (dialogs::Dialog::Sources, "lists"),
        ] {
            let mut stand = filled();
            stand.model.shelves[0].list =
                crate::model::Progress::Failed("Refused by the provider (403)".into());
            let mut harness = window(stand, theme, FIRST);
            harness.state_mut().look.dialog = Some(dialog);
            harness.run_steps(4);
            picture(&mut harness, &format!("{name}-{part}"));
        }
    }
}

#[test]
fn everything_works_from_the_keyboard() {
    let mut harness = window(filled(), Theme::Dark, FIRST);
    // Typing looks for something, wherever the keyboard is.
    harness.event(egui::Event::Text("w".into()));
    harness.run_steps(2);
    harness.event(egui::Event::Text("ea".into()));
    harness.run_steps(3);
    assert_eq!(harness.state().stand.model.typed, "wea");
    assert_eq!(harness.state().stand.model.rows.len(), 1);
    harness.key_press(Key::Enter);
    harness.run_steps(2);
    let title = |harness: &Harness<'_, Window>| {
        harness
            .state()
            .stand
            .model
            .playing
            .as_ref()
            .map(|playing| playing.title.clone())
    };
    assert_eq!(title(&harness).as_deref(), Some("UK: Tea and Weather"));
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert_eq!(harness.state().stand.model.typed, "");
    harness.key_press(Key::Home);
    harness.key_press(Key::ArrowDown);
    harness.run_steps(2);
    assert_eq!(harness.state().stand.model.chosen, 1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::D);
    harness.run_steps(2);
    assert_eq!(harness.state().stand.model.state.favourites.len(), 1);
    harness.key_press(Key::PageDown);
    harness.run_steps(2);
    assert_eq!(title(&harness).as_deref(), Some("قناة الأخبار"));
    harness.key_press_modifiers(Modifiers::COMMAND, Key::U);
    harness.run_steps(2);
    assert!(harness.state().stand.model.state.is_muted);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::L);
    harness.run_steps(3);
    assert!(harness.query_all_by_label("Address or file").count() > 0);
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert!(harness.state().look.dialog.is_none());
    harness.key_press(Key::F11);
    harness.run_steps(2);
    assert_eq!(harness.state().look.shape, Shape::Whole);
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert_eq!(harness.state().look.shape, Shape::Columns);
}

#[test]
fn a_screen_reader_finds_everything() {
    let mut stand = filled();
    stand.play(0);
    let harness = window(stand, Theme::Light, FIRST);
    harness.get_by_role(Role::SearchInput);
    for name in [
        "Pause",
        "Sound",
        "Volume",
        "Full screen",
        "Small window",
        "Sound and subtitles",
        "Add a list",
        "Lists",
        "Favourites",
    ] {
        assert!(harness.query_all_by_label(name).count() > 0, "{name}");
    }
    let row = harness.get_by(|node| {
        node.role() == Role::ListBoxOption
            && node
                .label()
                .is_some_and(|label| label.starts_with("NL: Two HD, "))
    });
    row.click();
}

#[test]
fn a_list_can_be_added_and_removed() {
    let stand = Stand::new();
    stand.lab.file(
        "/tv.m3u",
        crate::model::tests::list(&stand.lab).into_bytes(),
    );
    let address = stand.lab.address("/tv.m3u");
    let mut harness = window(stand, Theme::Dark, FIRST);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::L);
    harness.run_steps(4);
    harness.event(egui::Event::Text(address));
    harness.run_steps(3);
    harness.get_by_label("Add").click();
    harness.run_steps(3);
    assert_eq!(harness.state().stand.model.shelves.len(), 1);
    harness.state_mut().look.dialog = Some(dialogs::Dialog::Sources);
    harness.run_steps(3);
    harness.get_by_label("Remove").click();
    harness.run_steps(3);
    assert_eq!(
        harness.state().stand.model.shelves.len(),
        1,
        "it asks first"
    );
    harness.get_by_label("Remove").click();
    harness.run_steps(3);
    assert!(harness.state().stand.model.shelves.is_empty());
}
