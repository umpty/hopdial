use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use hopdial_core::playlist::Kind;
use hopdial_core::session::{Fault, Phase};
use hopdial_core::state::Place;
use hopdial_lab::{Behaviour, Lab};
use hopdial_net::{Net, Reach};

use super::{Model, Progress, Spot, View, now, place};
use crate::deck::{Deck, News, Reel, Status};
use crate::files::Files;

/// A folder that is gone after the test.
pub(crate) struct Folder(PathBuf);

impl Folder {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder =
            std::env::temp_dir().join(format!("hopdial-test-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a deck was told, and what it will say.
#[derive(Default)]
pub(crate) struct Script {
    pub(crate) opened: Vec<(Reel, f64)>,
    pub(crate) closed: usize,
    pub(crate) seeks: Vec<f64>,
    pub(crate) sound: (u8, bool),
    pub(crate) pauses: Vec<bool>,
    pub(crate) sounds: Vec<i64>,
    pub(crate) subtitles: Vec<Option<i64>>,
    pub(crate) news: Vec<News>,
    pub(crate) status: Status,
}

/// A deck without an engine.
#[derive(Default, Clone)]
pub(crate) struct Dummy(pub(crate) Rc<RefCell<Script>>);

impl Deck for Dummy {
    fn open(&mut self, reel: &Reel, from: f64) {
        self.0.borrow_mut().opened.push((reel.clone(), from));
    }
    fn close(&mut self) {
        self.0.borrow_mut().closed += 1;
    }
    fn pause(&mut self, is_paused: bool) {
        self.0.borrow_mut().pauses.push(is_paused);
    }
    fn seek(&mut self, to: f64) {
        self.0.borrow_mut().seeks.push(to);
    }
    fn volume(&mut self, volume: u8, is_muted: bool) {
        self.0.borrow_mut().sound = (volume, is_muted);
    }
    fn choose_sound(&mut self, track: i64) {
        self.0.borrow_mut().sounds.push(track);
    }
    fn choose_subtitles(&mut self, track: Option<i64>) {
        self.0.borrow_mut().subtitles.push(track);
    }
    fn news(&mut self) -> Vec<News> {
        std::mem::take(&mut self.0.borrow_mut().news)
    }
    fn status(&mut self) -> Status {
        self.0.borrow().status.clone()
    }
}

/// A model with a provider and a deck of its own.
pub(crate) struct Stand {
    pub(crate) model: Model,
    pub(crate) deck: Dummy,
    pub(crate) lab: Lab,
    pub(crate) folder: Folder,
}

impl Stand {
    pub(crate) fn new() -> Self {
        let (lab, folder, deck) = (Lab::new(), Folder::new(), Dummy::default());
        let model = Self::model(&folder, &deck);
        Self {
            model,
            deck,
            lab,
            folder,
        }
    }

    fn model(folder: &Folder, deck: &Dummy) -> Model {
        let net = Arc::new(Net::start(|_| ()).unwrap());
        Model::new(
            net,
            Files::below(folder.path()),
            Box::new(deck.clone()),
            || (),
        )
    }

    /// The same as closing the program and starting it again.
    pub(crate) fn restart(&mut self) {
        self.model.finish();
        self.model = Self::model(&self.folder, &self.deck);
    }

    /// Lets time pass until something is so.
    pub(crate) fn until(&mut self, what: &str, is_so: impl Fn(&Model) -> bool) {
        let start = Instant::now();
        while !is_so(&self.model) {
            assert!(start.elapsed() < Duration::from_secs(60), "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
            self.model.tick();
        }
    }

    pub(crate) fn add_list(&mut self) {
        self.lab.file("/tv.m3u", list(&self.lab).into_bytes());
        self.lab.file("/guide.xml", guide(now()).into_bytes());
        let address = self.lab.address("/tv.m3u");
        self.model.add("Home", place(&address).unwrap());
        self.until("the guide is there", |model| {
            model.shelves[0].guide.is_some()
        });
    }

    pub(crate) fn play(&mut self, row: usize) {
        let spot = self.model.rows[row];
        self.model.play(spot);
        self.deck.0.borrow_mut().status = Status {
            position: 1.0,
            length: 0.0,
            ..Status::default()
        };
        self.until("it plays", |model| model.phase() == Phase::Playing);
    }
}

pub(crate) fn list(lab: &Lab) -> String {
    let mut text = format!("#EXTM3U url-tvg=\"{}\"\n", lab.address("/guide.xml"));
    for (name, group, guide) in [
        ("NL: One HD", "Netherlands", "one.nl"),
        ("NL: Two HD", "Netherlands", "two.nl"),
        ("UK: Tea and Weather", "United Kingdom", "tea.uk"),
        ("قناة الأخبار", "العربية", "news.ar"),
        (
            "Télé Été Haute Définition avec un très long nom",
            "France",
            "",
        ),
    ] {
        _ = write!(
            text,
            "#EXTINF:-1 tvg-id=\"{guide}\" tvg-logo=\"{}\" group-title=\"{group}\" catchup=\"shift\" catchup-days=\"3\",{name}\n{}\n",
            lab.address(&format!("/logo/{guide}.png")),
            lab.address(&format!("/live/user/word/{guide}{name}").replace(' ', "_"))
        );
    }
    for (name, path) in [
        ("The Long Film (2020)", "movie/1.mkv"),
        ("A Short One", "movie/2.mp4"),
    ] {
        _ = write!(
            text,
            "#EXTINF:5400 group-title=\"Drama\",{name}\n{}\n",
            lab.address(&format!("/{path}"))
        );
    }
    for part in 1..4 {
        _ = write!(
            text,
            "#EXTINF:1800 group-title=\"Comedy\",The Lamp S01E0{part}\n{}\n",
            lab.address(&format!("/series/{part}.mkv"))
        );
    }
    text
}

pub(crate) fn guide(now: i64) -> String {
    let mut text = String::from("<tv>");
    let titles = [
        "News",
        "Weather and traffic",
        "A Walk Along the Coast",
        "The Great Garden Show with a title that goes on",
        "Late Film",
    ];
    for channel in ["one.nl", "two.nl", "tea.uk", "news.ar"] {
        for (place, title) in (0..60_i64).zip(titles.iter().cycle()) {
            let start = (now - 30 * 2700) / 2700 * 2700 + place * 2700;
            let time = |second: i64| {
                let moment = jiff::Timestamp::from_second(second).unwrap();
                jiff::tz::TimeZone::UTC
                    .to_datetime(moment)
                    .strftime("%Y%m%d%H%M%S")
                    .to_string()
            };
            _ = write!(
                text,
                "<programme start=\"{}\" stop=\"{}\" channel=\"{channel}\"><title>{title}</title><desc>About {title}.</desc></programme>",
                time(start),
                time(start + 2700)
            );
        }
    }
    text + "</tv>"
}

fn names(model: &Model) -> Vec<String> {
    model
        .rows
        .iter()
        .map(|spot| model.entry(*spot).unwrap().name.to_string())
        .collect()
}

#[test]
fn a_list_is_loaded_once_and_then_kept() {
    let mut stand = Stand::new();
    stand.add_list();
    assert_eq!(stand.model.rows.len(), 5);
    assert_eq!(stand.model.shelves[0].list, Progress::Ready);
    let spot = stand.model.rows[0];
    let lines = stand.model.lines(spot, now());
    assert!(lines.now.is_some() && lines.next.is_some());
    let asked = stand.lab.asked().len();
    stand.restart();
    stand.until("the guide is there again", |model| {
        model.shelves[0].guide.is_some()
    });
    assert_eq!(stand.lab.asked().len(), asked, "nothing was fetched again");
    stand.model.refresh(1);
    stand.until("it was fetched again", |model| {
        model.shelves[0].list == Progress::Ready
    });
    assert!(stand.lab.asked().len() > asked);
}

#[test]
fn a_refresh_that_fails_keeps_what_there_was() {
    let mut stand = Stand::new();
    stand.add_list();
    for behaviour in [Behaviour::Page, Behaviour::Status(403), Behaviour::Empty] {
        stand.lab.stream("/tv.m3u", behaviour);
        stand.model.refresh(1);
        stand.until("it failed", |model| {
            matches!(model.shelves[0].list, Progress::Failed(_))
        });
        assert_eq!(stand.model.rows.len(), 5);
    }
    stand.restart();
    stand.until("it is there", |model| model.shelves[0].loaded.is_some());
    assert_eq!(
        stand.model.shelves[0]
            .loaded
            .as_ref()
            .unwrap()
            .list
            .entries
            .len(),
        10
    );
}

#[test]
fn finds_a_channel_while_typing() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.model.typed = "wea".into();
    stand.model.search();
    assert_eq!(names(&stand.model), ["UK: Tea and Weather"]);
    stand.model.typed = "ete".into();
    stand.model.search();
    assert!(names(&stand.model)[0].starts_with("Télé"));
    stand.model.typed.clear();
    stand.model.search();
    assert_eq!(stand.model.rows.len(), 5);
    stand.model.show(View::All(Kind::Film));
    assert_eq!(stand.model.rows.len(), 2);
    stand.model.show(View::All(Kind::Series));
    assert_eq!(stand.model.rows.len(), 3);
    let group = stand.model.shelves[0].groups[&Kind::Live][0];
    stand.model.show(View::Group(Kind::Live, 0, group));
    assert_eq!(names(&stand.model), ["NL: One HD", "NL: Two HD"]);
}

#[test]
fn remembers_favourites_and_what_was_watched() {
    let mut stand = Stand::new();
    stand.add_list();
    let (first, second) = (stand.model.rows[0], stand.model.rows[1]);
    stand.model.toggle_favourite(second);
    stand.play(0);
    stand.model.play(second);
    assert_eq!(stand.model.entry(first).unwrap().kind, Kind::Live);
    stand.restart();
    assert_eq!(stand.model.view, View::Favourites);
    stand.until("the list is there", |model| !model.rows.is_empty());
    assert_eq!(names(&stand.model), ["NL: Two HD"]);
    stand.model.show(View::Recent);
    assert_eq!(names(&stand.model), ["NL: Two HD", "NL: One HD"]);
    stand.model.remove(1);
    assert!(stand.model.rows.is_empty() && stand.model.state.favourites.is_empty());
}

#[test]
fn hopping_fast_opens_only_the_first_and_the_last() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.play(0);
    std::thread::sleep(Duration::from_millis(250));
    let before = stand.deck.0.borrow().opened.len();
    for _ in 0..3 {
        stand.model.hop(1);
        stand.model.tick();
    }
    assert_eq!(stand.deck.0.borrow().opened.len(), before + 1);
    let deck = stand.deck.clone();
    stand.until("the last one opened", |_| stand_opened(&deck) == before + 2);
    assert_eq!(stand.model.chosen, 3);
    stand.model.hop(1);
    stand.model.hop(1);
    assert_eq!(stand.model.chosen, 0, "it goes round");
    stand.model.back();
    assert!(
        stand
            .model
            .playing
            .as_ref()
            .unwrap()
            .title
            .starts_with("Télé")
    );
}

fn stand_opened(deck: &Dummy) -> usize {
    deck.0.borrow().opened.len()
}

#[test]
fn a_channel_that_breaks_is_opened_again() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.play(0);
    let before = stand.deck.0.borrow().opened.len();
    stand
        .deck
        .0
        .borrow_mut()
        .news
        .push(News::Broke(Fault::Stopped));
    stand.model.tick();
    assert_eq!(stand.model.phase(), Phase::Returning(Fault::Stopped));
    let deck = stand.deck.clone();
    stand.until("it opened again", |_| stand_opened(&deck) == before + 1);
    stand
        .deck
        .0
        .borrow_mut()
        .news
        .push(News::Broke(Fault::Protected));
    stand.model.tick();
    assert_eq!(stand.model.phase(), Phase::Failed(Fault::Protected));
}

#[test]
fn a_film_goes_on_where_it_was_left() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.model.show(View::All(Kind::Film));
    let film = stand.model.rows[0];
    stand.model.play(film);
    stand.deck.0.borrow_mut().status = Status {
        position: 1800.0,
        length: 5400.0,
        ..Status::default()
    };
    stand.until("it plays", |model| model.position().0 > 1000.0);
    stand.model.seek_by(10.0);
    stand.model.seek(99_999.0);
    assert_eq!(stand.deck.0.borrow().seeks, [1810.0, 5399.0]);
    stand.model.seek(1800.0);
    stand.restart();
    stand.until("the list is there", |model| {
        model.shelves[0].loaded.is_some()
    });
    stand.model.play(film);
    assert!((stand.deck.0.borrow().opened.last().unwrap().1 - 1800.0).abs() < 0.1);
}

#[test]
fn the_keys_for_sound_and_subtitles_go_round() {
    use crate::deck::Track;
    let mut stand = Stand::new();
    let track = |number, is_chosen| Track {
        number,
        name: String::new(),
        is_chosen,
    };
    stand.model.status = Status {
        sounds: vec![track(1, true), track(2, false)],
        subtitles: vec![track(3, false), track(4, false)],
        ..Status::default()
    };
    for _ in 0..3 {
        stand.model.next_sound();
        stand.model.next_subtitles();
    }
    assert_eq!(stand.deck.0.borrow().sounds, [2, 2, 2]);
    assert_eq!(stand.deck.0.borrow().subtitles, [Some(3), Some(3), Some(3)]);
    stand.model.status.sounds = vec![track(1, false), track(2, true)];
    stand.model.status.subtitles = vec![track(3, false), track(4, true)];
    stand.model.next_sound();
    stand.model.next_subtitles();
    assert_eq!(stand.deck.0.borrow().sounds.last(), Some(&1));
    assert_eq!(stand.deck.0.borrow().subtitles.last(), Some(&None));
    stand.model.status = Status::default();
    stand.model.next_sound();
    stand.model.next_subtitles();
    assert_eq!(stand.deck.0.borrow().sounds.len(), 4);
}

#[test]
fn plays_what_was_on_earlier() {
    let mut stand = Stand::new();
    stand.add_list();
    let spot = stand.model.rows[0];
    let moment = now();
    let programmes = stand.model.programmes(spot, moment);
    let earlier = programmes
        .iter()
        .rev()
        .find(|shown| shown.stop <= moment)
        .unwrap()
        .clone();
    assert!(stand.model.can_see(spot, &earlier, moment));
    stand.model.play_past(spot, &earlier);
    let opened = stand.deck.0.borrow().opened.last().unwrap().0.clone();
    let Reel::Web(wish) = opened else {
        panic!("not a stream")
    };
    assert!(
        wish.address
            .reveal()
            .contains(&format!("utc={}", earlier.start)),
        "{}",
        wish.address.reveal()
    );
    assert!(!wish.is_live);
}

/// Lets the provider answer as one with a login does.
pub(crate) fn answers_to_a_login(stand: &Stand) {
    let ask = |action: &str| format!("/player_api.php?username=user&password=word{action}");
    let file = |stand: &Stand, action: &str, answer: &str| {
        stand.lab.file(&ask(action), answer.as_bytes().to_vec());
    };
    file(
        stand,
        "",
        r#"{"user_info":{"auth":1,"status":"Active","max_connections":"1"},"server_info":{"timezone":"Europe/Amsterdam"}}"#,
    );
    file(
        stand,
        "&action=get_live_categories",
        r#"[{"category_id":"1","category_name":"News"}]"#,
    );
    file(
        stand,
        "&action=get_live_streams",
        r#"[{"name":"One","stream_id":7,"category_id":"1","tv_archive":1}]"#,
    );
    file(stand, "&action=get_vod_categories", "[]");
    file(
        stand,
        "&action=get_vod_streams",
        r#"[{"name":"Film","stream_id":8,"container_extension":"mkv"}]"#,
    );
    file(stand, "&action=get_series_categories", "[]");
    file(
        stand,
        "&action=get_series",
        r#"[{"name":"The Lamp","series_id":9}]"#,
    );
    file(
        stand,
        "&action=get_series_info&series_id=9",
        r#"{"episodes":{"1":[{"id":"10","episode_num":1,"title":"Light","container_extension":"mkv"}]}}"#,
    );
}

#[test]
fn a_login_gives_channels_films_and_series() {
    let mut stand = Stand::new();
    answers_to_a_login(&stand);
    let pasted = stand
        .lab
        .address("/get.php?username=user&password=word&type=m3u_plus");
    let login = place(&pasted).unwrap();
    assert!(matches!(login, Place::Login(_)));
    stand.model.add("", login);
    stand.until("it is there", |model| model.shelves[0].loaded.is_some());
    assert_eq!(stand.model.shelves[0].name, "127.0.0.1");
    assert_eq!(names(&stand.model), ["One"]);
    stand.model.show(View::All(Kind::Series));
    let series = stand.model.rows[0];
    stand.model.play(series);
    stand.until("the parts are there", |model| {
        model
            .series
            .as_ref()
            .is_some_and(|series| series.list.is_some())
    });
    stand.model.play_part(0);
    assert_eq!(
        stand.model.playing.as_ref().unwrap().title,
        "The Lamp - Light"
    );
    let Reel::Web(wish) = stand.deck.0.borrow().opened.last().unwrap().0.clone() else {
        panic!("not a stream")
    };
    assert!(wish.address.reveal().ends_with("/series/user/word/10.mkv"));
    stand.model.finish();
    // The login is in the settings, which only the owner can read, and nowhere else that anybody sees.
    assert!(!format!("{:?} {:?}", stand.model.playing, stand.model.state).contains("word"));
}

#[test]
fn a_list_of_the_internet_does_not_lead_home() {
    let stand = Stand::new();
    let mut model = stand.model;
    let number = model.state.add(
        "Far",
        Place::Web(hopdial_core::address::Address::new("http://tv.example/list.m3u").unwrap()),
    );
    let source = model
        .state
        .sources
        .iter()
        .find(|source| source.number == number)
        .unwrap()
        .clone();
    let loader = model.loader(&source);
    let reach =
        |address: &str| loader.reach(&hopdial_core::address::Address::new(address).unwrap());
    assert_eq!(reach("http://192.168.1.1/reboot"), Reach::Internet);
    assert_eq!(reach("http://other.example/1.ts"), Reach::Internet);
    // The name of the list itself may lead elsewhere by the next question.
    assert_eq!(reach("http://tv.example/1.ts"), Reach::Internet);
    // Only a name that answered from home leads there, and only to itself.
    for (is_home, own) in [(false, Reach::Internet), (true, Reach::Anywhere)] {
        let mut source = source.clone();
        source.is_home = Some(is_home);
        let loader = model.loader(&source);
        let reach =
            |address: &str| loader.reach(&hopdial_core::address::Address::new(address).unwrap());
        assert_eq!(reach("http://tv.example/1.ts"), own);
        assert_eq!(reach("http://192.168.1.1/reboot"), Reach::Internet);
        assert_eq!(reach("http://other.example/1.ts"), Reach::Internet);
    }
}

#[test]
fn a_list_remembers_that_it_answered_from_home() {
    let mut stand = Stand::new();
    stand.add_list();
    assert_eq!(stand.model.state.sources[0].is_home, Some(true));
    stand.restart();
    assert_eq!(stand.model.state.sources[0].is_home, Some(true));
}

#[test]
fn a_list_added_twice_is_there_once() {
    let mut stand = Stand::new();
    stand.add_list();
    let address = stand.lab.address("/tv.m3u");
    stand
        .model
        .add("Again", place(&address).expect("the test is set up right"));
    assert_eq!(stand.model.state.sources.len(), 1);
    assert_eq!(stand.model.shelves.len(), 1);
}

#[test]
fn reads_what_a_person_types() {
    assert!(matches!(place("tv.example/list.m3u"), Ok(Place::Web(_))));
    assert!(matches!(
        place(" http://tv.example/get.php?username=a&password=b "),
        Ok(Place::Login(_))
    ));
    assert!(place("rtsp://tv.example/1").is_err());
    let file = if cfg!(windows) {
        "C:\\tv.m3u"
    } else {
        "/tv.m3u"
    };
    assert!(matches!(place(file), Ok(Place::File(_))));
}

#[test]
fn a_channel_that_is_gone_from_the_list_plays_on() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.play(1);
    let short = list(&stand.lab)
        .lines()
        .take(3)
        .collect::<Vec<_>>()
        .join("\n");
    stand.lab.file("/tv.m3u", short.into_bytes());
    stand.model.refresh(1);
    stand.until("the short list is there", |model| model.rows.len() == 1);
    assert!(stand.model.playing.as_ref().unwrap().spot.is_none());
    assert_eq!(stand.model.phase(), Phase::Playing);
    stand.model.hop(1);
    assert_eq!(
        stand.model.playing.as_ref().unwrap().spot,
        Some(Spot { shelf: 0, entry: 0 })
    );
}

#[test]
fn a_provider_that_offers_qualities_is_asked_for_one() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.play(0);
    let quality = |height| hopdial_core::hls::Quality {
        height,
        bandwidth: 1_000_000,
    };
    stand
        .deck
        .0
        .borrow_mut()
        .news
        .push(News::Qualities(vec![quality(360), quality(1080)], 1));
    stand.model.tick();
    let deck = stand.deck.clone();
    let before = stand_opened(&deck);
    stand.model.choose_quality(9);
    stand.model.choose_quality(0);
    stand.until("it opened again", |_| stand_opened(&deck) == before + 1);
    let Reel::Web(wish) = stand.deck.0.borrow().opened.last().unwrap().0.clone() else {
        panic!("not a stream")
    };
    assert_eq!(wish.highest, 360);
}

#[test]
fn settings_that_cannot_be_used_are_told_and_kept() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.model.finish();
    let path = stand.folder.path().join("data/state.json");
    std::fs::write(&path, "{\"version\": 1, \"sou").unwrap();
    let model = Stand::model(&stand.folder, &stand.deck);
    assert!(model.notice.as_ref().unwrap().contains("damaged"));
    assert!(model.shelves.is_empty());
    drop(model);
    let newer = "{\"version\": 999999}";
    std::fs::write(&path, newer).unwrap();
    let mut model = Stand::model(&stand.folder, &stand.deck);
    assert!(model.notice.as_ref().unwrap().contains("newer"));
    model.set_volume(3);
    model.finish();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn a_change_is_written_although_nobody_touches_the_window() {
    let mut stand = Stand::new();
    stand.add_list();
    let path = stand.folder.path().join("data/state.json");
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "never written");
        // As the window does it.
        std::thread::sleep(Duration::from_secs_f32(stand.model.rest()));
        stand.model.tick();
    }
    assert!(start.elapsed() < Duration::from_secs(4));
    assert!(stand.model.rest() > 10.0, "it rests when all is written");
}

#[test]
fn obeys_the_keys_of_the_system() {
    use hopdial_keys::{Motion, Press};
    let mut stand = Stand::new();
    stand.add_list();
    assert_eq!(stand.model.scene().motion, Motion::Stopped);
    stand.play(0);
    let scene = stand.model.scene();
    assert_eq!(
        (&*scene.title, scene.motion),
        ("NL: One HD", Motion::Playing)
    );
    assert!(!scene.detail.is_empty(), "what is on now");
    assert!(scene.length.abs() < 0.1, "live has no end");
    for (press, motion) in [
        (Press::Play, Motion::Playing),
        (Press::Pause, Motion::Paused),
        (Press::Pause, Motion::Paused),
        (Press::Play, Motion::Playing),
        (Press::Toggle, Motion::Paused),
        (Press::Toggle, Motion::Playing),
        (Press::Stop, Motion::Stopped),
        (Press::Pause, Motion::Stopped),
        (Press::Play, Motion::Playing),
    ] {
        stand.model.press(press);
        assert_eq!(stand.model.scene().motion, motion, "{press:?}");
    }
    stand.model.press(Press::Next);
    assert_eq!(stand.model.scene().title, "NL: Two HD");
    stand.model.press(Press::Previous);
    assert_eq!(stand.model.scene().title, "NL: One HD");
    stand.model.play_address(
        hopdial_core::address::Address::new("http://tv.example/user/word/1.ts").unwrap(),
    );
    let scene = format!("{:?}", stand.model.scene());
    assert!(
        !scene.contains("word") && !scene.contains("http"),
        "{scene}"
    );
}

#[test]
fn shifts_that_are_too_large_to_add_are_no_fault() {
    let mut stand = Stand::new();
    let text = list(&stand.lab).replace("catchup=\"shift\"", "tvg-shift=\"1\" catchup=\"shift\"");
    stand.lab.file("/tv.m3u", text.into_bytes());
    stand.lab.file("/guide.xml", guide(now()).into_bytes());
    let address = stand.lab.address("/tv.m3u");
    stand.model.add("Home", place(&address).unwrap());
    stand.until("the guide is there", |model| {
        model.shelves[0].guide.is_some()
    });
    let spot = stand.model.rows[0];
    stand.model.state.sources[0].shift = i16::MAX;
    stand.model.lines.clear();
    // Moved by three weeks, the guide has nothing for it. What counts is that the sum is made.
    let lines = stand.model.lines(spot, now());
    assert!(lines.now.is_none());
    assert_eq!(stand.model.programmes(spot, now()).len(), 0);
}

#[test]
fn sixty_changes_in_a_row_leave_one_channel_and_no_old_news() {
    let mut stand = Stand::new();
    stand.add_list();
    stand.play(0);
    std::thread::sleep(Duration::from_millis(250));
    for change in 0..60 {
        stand.model.hop(1);
        if change % 3 == 0 {
            stand
                .deck
                .0
                .borrow_mut()
                .news
                .push(News::Broke(Fault::Server(503)));
        }
        if change % 7 == 0 {
            stand.deck.0.borrow_mut().news.push(News::Started);
        }
        stand.model.tick();
    }
    let wanted = stand
        .model
        .entry(stand.model.rows[stand.model.chosen])
        .unwrap()
        .address
        .clone();
    let deck = stand.deck.clone();
    stand.until("the last one is open", |model| {
        stand_opened(&deck) > 0
            && model.waiting.is_none()
            && matches!(deck.0.borrow().opened.last(), Some((Reel::Web(wish), _)) if wish.address == wanted)
    });
    let script = stand.deck.0.borrow();
    assert!(script.opened.len() < 20, "{} opens", script.opened.len());
    assert!(script.closed >= 1);
    drop(script);
    assert_eq!(stand.model.phase(), Phase::Opening);
    assert_eq!(
        stand.model.playing.as_ref().unwrap().title,
        stand
            .model
            .entry(stand.model.rows[stand.model.chosen])
            .unwrap()
            .name
            .to_string()
    );
}

#[test]
fn numbers_from_the_system_that_make_no_sense_change_nothing() {
    use hopdial_keys::Press;
    let mut stand = Stand::new();
    stand.add_list();
    stand.model.state.volume = 50;
    stand.model.show(View::All(Kind::Film));
    let spot = stand.model.rows[0];
    stand.model.play(spot);
    stand.deck.0.borrow_mut().status = Status {
        position: 100.0,
        length: 5400.0,
        ..Status::default()
    };
    stand.until("it plays", |model| model.phase() == Phase::Playing);
    for to in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -5.0, 1e300] {
        stand.model.press(Press::Seek(to));
        stand.model.press(Press::SeekBy(to));
    }
    stand.model.set_volume(255);
    assert!(stand.model.position().0.is_finite());
}

/// A list of television as long as providers have it.
pub(crate) fn big_list(count: usize) -> String {
    let mut text = String::from("#EXTM3U\n");
    for number in 0..count {
        _ = write!(
            text,
            "#EXTINF:-1 tvg-id=\"c{number}\" group-title=\"Group {}\",Channel {number} Chaîne Zender\nhttp://tv.example/live/u/p/{number}.ts\n",
            number % 200
        );
    }
    text
}

impl Stand {
    pub(crate) fn add_big_list(&mut self) {
        self.lab.file("/big.m3u", big_list(50_000).into_bytes());
        let address = self.lab.address("/big.m3u");
        self.model.add("Big", place(&address).unwrap());
        self.until("the list is there", |model| model.rows.len() == 50_000);
    }
}

#[test]
fn fifty_thousand_channels_stay_quick_to_use() {
    // A debug build on a busy machine. The real budgets are measured by the benches of the core.
    let slow = Duration::from_secs(5);
    let mut stand = Stand::new();
    stand.add_big_list();
    let timed = |what: &str, work: &mut dyn FnMut()| {
        let start = Instant::now();
        work();
        assert!(start.elapsed() < slow, "{what} took {:?}", start.elapsed());
    };
    for typed in [
        "c",
        "ch",
        "cha",
        "chan",
        "channel 4",
        "channel 49",
        "chaine zender 499",
    ] {
        stand.model.typed = typed.to_owned();
        timed(typed, &mut || stand.model.search());
    }
    assert_ne!(stand.model.rows.len(), 0);
    stand.model.typed.clear();
    stand.model.search();
    for group in 0..200 {
        timed("group", &mut || {
            stand.model.show(View::Group(Kind::Live, 0, group));
        });
        assert_eq!(stand.model.rows.len(), 250);
    }
    timed("all", &mut || stand.model.show(View::All(Kind::Live)));
    assert_eq!(stand.model.rows.len(), 50_000);
    timed("tick", &mut || stand.model.tick());
}

#[test]
fn a_login_shows_nowhere_that_is_shown_or_kept() {
    let mut stand = Stand::new();
    let host = stand.lab.address("");
    let secret = host.replace("http://", "http://USER:SECRET@");
    let guide = format!(
        "<tv><channel id=\"c1\"/><programme start=\"20260101000000\" stop=\"20990101000000\" channel=\"c1\"><title>{secret}/live/USER/SECRET/1.ts</title><desc>{host}/get.php?username=USER&amp;password=SECRET</desc></programme></tv>"
    );
    let list = format!(
        concat!(
            "#EXTM3U url-tvg=\"{host}/guide.xml?token=SECRET\"\n",
            "#EXTINF:-1 tvg-id=\"c1\" tvg-logo=\"{secret}/l.png\" group-title=\"{secret}/g\",{secret}/live/USER/SECRET/1.ts\n{host}/live/USER/SECRET/1.ts?token=SECRET\n",
            "#EXTINF:-1,\n{host}/play/SECRET\n",
            "#EXTINF:-1,Plain\n{secret}/live/USER/SECRET/3.ts\n",
        ),
        host = host,
        secret = secret
    );
    stand.lab.file("/guide.xml", guide.into_bytes());
    stand.lab.file("/tv.m3u", list.into_bytes());
    stand.lab.stream(
        "/get.php",
        Behaviour::Redirect("http://USER:SECRET@127.0.0.1:1/?token=SECRET"),
    );
    stand
        .model
        .add("", place(&stand.lab.address("/tv.m3u")).unwrap());
    stand.until("the list is there", |model| model.rows.len() == 3);
    let login = hopdial_core::login::Login::new(&secret, "USER", "SECRET").unwrap();
    stand.model.add("", Place::Login(login));
    stand.until("the login failed", |model| {
        matches!(model.shelves[1].list, Progress::Failed(_))
    });
    let mut shown = String::new();
    for row in 0..3 {
        let spot = stand.model.rows[row];
        _ = write!(
            shown,
            "{:?}",
            stand
                .model
                .entry(spot)
                .map(|entry| (&entry.name, &entry.guide, &entry.groups))
        );
        stand.model.toggle_favourite(spot);
        stand.play(row);
        _ = write!(shown, "{:?}", stand.model.scene());
        _ = write!(shown, "{:?}", stand.model.lines(spot, now()));
        for fault in [Fault::Silent, Fault::Gone(404), Fault::Login] {
            shown += &super::explain(fault);
        }
    }
    _ = write!(
        shown,
        "{:?}{:?}",
        stand.model.notice,
        stand
            .model
            .shelves
            .iter()
            .map(|shelf| (&shelf.name, &shelf.list, &shelf.guide_progress))
            .collect::<Vec<_>>()
    );
    for shelf in &stand.model.shelves {
        for group in stand.model.shelves[0].groups.values().flatten() {
            _ = write!(
                shown,
                "{:?}",
                shelf.loaded.as_ref().map(|loaded| loaded
                    .list
                    .groups
                    .get(*group as usize)
                    .cloned())
            );
        }
    }
    stand.model.finish();
    let bytes = std::fs::read(stand.folder.path().join("data/state.json")).unwrap();
    let state = hopdial_core::state::State::read(&bytes).unwrap();
    _ = write!(shown, "{:?}{:?}", state.favourites, state.recent);
    for source in &state.sources {
        _ = write!(
            shown,
            "{} {} {:?}",
            source.number, source.name, source.guide
        );
    }
    assert!(
        !shown.contains("SECRET") && !shown.contains("USER"),
        "{shown}"
    );
    assert!(shown.contains("127.0.0.1"));
}
