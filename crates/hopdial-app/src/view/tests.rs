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
    crate::pictures::tests::logos(&stand.lab);
    stand.add_list();
    stand
}

/// Writes a picture for a person to look at, when `HOPDIAL_PICTURES` names a folder.
fn picture(harness: &mut Harness<'_, Window>, name: &str) {
    for _ in 0..200 {
        if harness.state().stand.model.pictures.is_done() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        harness.run_steps(1);
    }
    harness.run_steps(1);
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

fn film() -> Stand {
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
        position: 100.0,
        length: 1000.0,
        sounds: vec![track(1, "Dutch", true), track(2, "English", false)],
        subtitles: vec![track(3, "Frisian", false)],
        ..Status::default()
    };
    stand.until("it plays", |model| model.phase() == Phase::Playing);
    stand
}

fn press(harness: &mut Harness<'_, Window>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(3);
}

fn click(harness: &mut Harness<'_, Window>, name: &str) {
    harness.get_by_label(name).click();
    harness.run_steps(4);
}

#[test]
fn a_film_is_controlled_with_keys_and_pointer() {
    let mut harness = window(film(), Theme::Dark, FIRST);
    let script = std::rc::Rc::clone(&harness.state().stand.deck.0);
    press(&mut harness, Modifiers::NONE, Key::ArrowRight);
    assert!((script.borrow().seeks[0] - 110.0).abs() < 1.0);
    press(&mut harness, Modifiers::NONE, Key::Space);
    press(&mut harness, Modifiers::NONE, Key::Space);
    assert_eq!(script.borrow().pauses, [true, false]);
    for _ in 0..30 {
        press(&mut harness, Modifiers::COMMAND, Key::ArrowUp);
    }
    assert_eq!(script.borrow().sound, (100, false));
    press(&mut harness, Modifiers::COMMAND, Key::ArrowDown);
    assert_eq!(script.borrow().sound, (95, false));

    // The pointer goes to a place only where it lets go.
    let rail = harness.get_by_label("Position").rect();
    let before = script.borrow().seeks.len();
    harness.drag_at(egui::pos2(rail.left() + 20.0, rail.center().y));
    harness.run_steps(2);
    harness.hover_at(egui::pos2(rail.right() - 40.0, rail.center().y));
    harness.run_steps(2);
    harness.hover_at(rail.center());
    harness.run_steps(2);
    assert_eq!(script.borrow().seeks.len(), before);
    harness.drop_at(rail.center());
    harness.run_steps(2);
    let seeks = script.borrow().seeks.clone();
    assert_eq!(seeks.len(), before + 1);
    assert!((seeks[before] - 500.0).abs() < 10.0, "{seeks:?}");

    click(&mut harness, "Sound and subtitles");
    click(&mut harness, "English");
    click(&mut harness, "Sound and subtitles");
    click(&mut harness, "Frisian");
    assert_eq!(script.borrow().sounds, [2]);
    assert_eq!(script.borrow().subtitles, [Some(3)]);
}

#[test]
fn the_quality_is_chosen_from_a_menu() {
    let mut stand = filled();
    stand.play(0);
    let quality = |height, bandwidth| hopdial_core::hls::Quality { bandwidth, height };
    stand.deck.0.borrow_mut().news.push(News::Qualities(
        vec![quality(0, 500_000), quality(720, 3_000_000)],
        1,
    ));
    let mut harness = window(stand, Theme::Light, FIRST);
    let before = harness.state().stand.deck.0.borrow().opened.len();
    click(&mut harness, "720p");
    click(&mut harness, "500 kb/s");
    assert_eq!(
        harness.state().stand.deck.0.borrow().opened.len(),
        before + 1
    );
}

#[test]
fn a_channel_that_failed_can_be_tried_again() {
    let mut stand = filled();
    stand.play(0);
    let failed = News::Broke(Fault::Protected);
    stand.deck.0.borrow_mut().news.push(failed);
    let mut harness = window(stand, Theme::Dark, FIRST);
    let before = harness.state().stand.deck.0.borrow().opened.len();
    click(&mut harness, "Try again");
    assert_eq!(
        harness.state().stand.deck.0.borrow().opened.len(),
        before + 1
    );
}

#[test]
fn the_window_becomes_small_and_whole_and_comes_back() {
    let mut stand = filled();
    stand.play(0);
    let mut harness = window(stand, Theme::Dark, FIRST);
    press(&mut harness, Modifiers::COMMAND, Key::J);
    assert_eq!(harness.state().look.shape, Shape::Small);
    press(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(harness.state().look.shape, Shape::Columns);
    click(&mut harness, "Full screen");
    assert_eq!(harness.state().look.shape, Shape::Whole);
    // The list lies on the picture as long as it is needed.
    press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    assert!(harness.state().look.has_list);
    press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    press(&mut harness, Modifiers::NONE, Key::Enter);
    assert!(!harness.state().look.has_list);
    let title = |harness: &Harness<'_, Window>| {
        let playing = harness.state().stand.model.playing.as_ref();
        playing.unwrap().title.clone()
    };
    assert_eq!(title(&harness), "NL: Two HD");
    press(&mut harness, Modifiers::NONE, Key::Backspace);
    assert_eq!(title(&harness), "NL: One HD");
    press(&mut harness, Modifiers::COMMAND, Key::J);
    assert_eq!(harness.state().look.shape, Shape::Small);
    press(&mut harness, Modifiers::NONE, Key::F11);
    assert_eq!(harness.state().look.shape, Shape::Columns);
}

#[test]
fn a_series_opens_and_closes() {
    let mut stand = Stand::new();
    crate::model::tests::answers_to_a_login(&stand);
    let login = stand.lab.address("/get.php?username=user&password=word");
    stand.model.add("", crate::model::place(&login).unwrap());
    stand.until("it is there", |model| model.shelves[0].loaded.is_some());
    stand.model.show(View::All(Kind::Series));
    let mut harness = window(stand, Theme::Dark, FIRST);
    for _ in 0..2 {
        press(&mut harness, Modifiers::NONE, Key::Enter);
        harness
            .state_mut()
            .stand
            .until("the parts are there", |model| {
                let series = model.series.as_ref();
                series.is_some_and(|series| series.list.is_some())
            });
        harness.run_steps(3);
        if harness.state().stand.model.playing.is_none() {
            click(&mut harness, "Light");
            assert!(harness.state().stand.model.playing.is_some());
        }
        click(&mut harness, "Back");
        assert!(harness.state().stand.model.series.is_none());
    }
}

#[test]
fn says_why_there_is_nothing() {
    let mut stand = filled();
    stand.model.typed = "nothing has this name".into();
    stand.model.search();
    let mut harness = window(stand, Theme::Dark, FIRST);
    harness.get_by_label("Nothing found");
    click(&mut harness, "Clear");
    for (view, words) in [
        (View::Favourites, "No favourites yet"),
        (View::Recent, "Nothing watched yet"),
    ] {
        harness.state_mut().stand.model.show(view);
        harness.run_steps(3);
        harness.get_by_label(words);
    }

    let mut stand = Stand::new();
    stand.lab.stream("/tv.m3u", hopdial_lab::Behaviour::Page);
    let address = stand.lab.address("/tv.m3u");
    stand
        .model
        .add("Home", crate::model::place(&address).unwrap());
    stand.until("it failed", |model| {
        matches!(model.shelves[0].list, crate::model::Progress::Failed(_))
    });
    let harness = window(stand, Theme::Dark, FIRST);
    assert!(harness.query_all_by_label_contains("Home: ").count() > 0);
}

#[test]
fn a_file_is_opened_by_what_it_is() {
    let mut stand = Stand::new();
    let folder = crate::model::tests::Folder::new();
    let list = folder.path().join("TV.M3U");
    std::fs::write(&list, "#EXTM3U\n#EXTINF:-1,One\nhttp://tv.example/1.ts\n").unwrap();
    super::open_path(&mut stand.model, &list);
    stand.until("the list is there", |model| model.rows.len() == 1);
    super::open_path(&mut stand.model, &folder.path().join("a film.mkv"));
    assert_eq!(stand.model.playing.as_ref().unwrap().title, "a film.mkv");
}

#[test]
fn the_command_line_names_a_list_a_stream_or_a_file() {
    let open = |words: &str| {
        let mut stand = Stand::new();
        super::open_named(&mut stand.model, words);
        stand
    };
    assert_eq!(open("http://127.0.0.1:1/tv.m3u").model.shelves.len(), 1);
    let login = open("http://127.0.0.1:1/get.php?username=user&password=word");
    assert_eq!(login.model.shelves.len(), 1);
    let stream = open("http://127.0.0.1:1/live/user/word/1.ts");
    assert!(stream.model.shelves.is_empty());
    let playing = stream.model.playing.as_ref().unwrap();
    assert!(!format!("{playing:?}").contains("word"));
    assert_eq!(playing.kind, Kind::Live);
    let film = open("http://127.0.0.1:1/film.mkv");
    assert_eq!(film.model.playing.as_ref().unwrap().kind, Kind::Film);
    let nothing = open("no such file.mkv");
    assert!(nothing.model.playing.is_none());
    assert_eq!(
        nothing.model.notice.as_deref(),
        Some("There is no such file")
    );
}

#[test]
fn a_list_of_fifty_thousand_lays_out_only_the_rows_that_are_seen() {
    let mut stand = Stand::new();
    stand.add_big_list();
    let mut harness = window(stand, Theme::Light, FIRST);
    harness.run_steps(4);
    let rows = harness.query_all_by_role(Role::ListBoxOption).count();
    assert!((1..120).contains(&rows), "{rows} rows were laid out");
    assert_eq!(harness.state().stand.model.rows.len(), 50_000);
}
