use std::time::{Duration, Instant};

use hopdial_core::address::Address;
use hopdial_engine::{Frame, Library, Player, Renderer, Target};
#[cfg(unix)]
use hopdial_engine::{Remote, Settings, decoder_program};
use hopdial_lab::{Behaviour, Lab, media};
use hopdial_net::Reach;

use super::*;
use crate::model::tests::Folder;

/// The real engine with a provider, and with somebody who takes its pictures.
struct Set {
    // Before the engine, which it draws for.
    renderer: Option<Renderer>,
    #[cfg(unix)]
    remote: Option<Remote>,
    engine: Engine,
    lab: Lab,
}

impl Set {
    /// The engine in this process.
    fn here() -> Self {
        let post = Post::default();
        let net = Self::net(&post);
        let library = Arc::new(Library::load().unwrap());
        let player = Player::new(library, &options(), || ()).unwrap();
        let renderer = Renderer::new(&player, &Target::Memory, || ()).unwrap();
        Self {
            renderer: Some(renderer),
            #[cfg(unix)]
            remote: None,
            engine: Engine::new(Box::new(player), net, post, false),
            lab: Lab::new(),
        }
    }

    /// The engine in a process of its own, with its rights taken away where the system can do that.
    #[cfg(unix)]
    fn apart() -> Self {
        let post = Post::default();
        let net = Self::net(&post);
        let settings = Settings {
            program: decoder_program().expect(
                "the decoder is built by `cargo test --workspace` or `cargo build --workspace`",
            ),
            port: net.relay().port(),
            options: options()
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
            is_sandboxed: cfg!(target_os = "macos"),
        };
        let remote = Remote::start(settings, || ()).unwrap();
        Self {
            renderer: None,
            remote: Some(remote.clone()),
            engine: Engine::new(Box::new(remote), net, post, true),
            lab: Lab::new(),
        }
    }

    fn net(post: &Post) -> Arc<Net> {
        let post = post.clone();
        Arc::new(Net::start(move |report| post.put(report)).unwrap())
    }

    fn open(&mut self, path: &str, is_live: bool, from: f64) {
        let wish = Wish {
            address: Address::new(&self.lab.address(path)).unwrap(),
            headers: None,
            reach: Reach::Anywhere,
            is_live,
            highest: u32::MAX,
        };
        self.engine.open(&Reel::Web(wish), from);
    }

    /// Lets time pass until something is so.
    fn until(&mut self, what: &str, mut is_so: impl FnMut(&mut Engine) -> bool) {
        let start = Instant::now();
        let mut pixels = vec![0; 32 * 18 * 4];
        while !is_so(&mut self.engine) {
            assert!(start.elapsed() < Duration::from_secs(60), "never: {what}");
            if let Some(renderer) = self.renderer.as_mut()
                && renderer.has_new()
            {
                let frame = Frame::Memory {
                    pixels: &mut pixels,
                    width: 32,
                    height: 18,
                };
                renderer.draw(frame).unwrap();
            }
            #[cfg(unix)]
            if let Some(remote) = &self.remote {
                remote.with_picture(|_, _, _| ());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn hears(&mut self, wanted: &News) {
        self.until(&format!("{wanted:?}"), |engine| {
            engine.news().contains(wanted)
        });
    }
}

fn plays_a_film_with_its_tracks(mut set: Set) {
    set.lab.file("/film.mkv", media::FILM);
    set.open("/film.mkv", false, 4.0);
    assert!(set.engine.status().position.is_nan());
    set.hears(&News::Started);
    set.until("it is where it was left", |engine| {
        engine.status().position >= 3.9
    });
    let status = set.engine.status();
    assert!((11.0..13.0).contains(&status.length), "{status:?}");
    assert_eq!(status.height, 180);
    let names: Vec<&str> = status
        .sounds
        .iter()
        .chain(&status.subtitles)
        .map(|track| track.name.as_str())
        .collect();
    assert_eq!(names, ["nld", "eng", "nld"]);
    assert!(status.sounds[0].is_chosen);
    assert!(!status.subtitles[0].is_chosen);

    set.engine.choose_sound(2);
    set.engine.choose_subtitles(Some(1));
    set.engine.volume(30, true);
    set.until("the tracks changed", |engine| {
        let status = engine.status();
        status.sounds[1].is_chosen && status.subtitles[0].is_chosen
    });
    set.engine.choose_subtitles(None);
    set.until("the subtitles are off", |engine| {
        !engine.status().subtitles[0].is_chosen
    });

    set.engine.pause(true);
    set.engine.seek(8.0);
    set.until("it went there", |engine| engine.status().position >= 7.9);
    let place = set.engine.status().position;
    std::thread::sleep(Duration::from_millis(300));
    assert!((set.engine.status().position - place).abs() < 0.1);
    set.engine.pause(false);
    set.hears(&News::Broke(Fault::Stopped));
}

fn tells_why_a_channel_does_not_play(mut set: Set) {
    set.lab.plays(media::LIVE, media::SECONDS);
    for (behaviour, fault) in [
        (Behaviour::Status(404), Fault::Gone(404)),
        (Behaviour::Page, Fault::WebPage),
    ] {
        set.lab.stream("/live/1", behaviour);
        set.open("/live/1", true, 0.0);
        set.hears(&News::Broke(fault));
    }
    // What the last one did says nothing about this one.
    set.lab.stream("/live/1", Behaviour::Fine);
    set.open("/live/1", true, 0.0);
    set.hears(&News::Started);
    set.engine.close();
    assert_eq!(set.engine.number, 0);
}

fn plays_a_file_of_this_machine(mut set: Set) {
    let folder = Folder::new();
    let film = folder.path().join("a film: 100%.mkv");
    // Windows has no colon in a name.
    let film = if cfg!(windows) {
        folder.path().join("a film 100%.mkv")
    } else {
        film
    };
    std::fs::write(&film, media::FILM).unwrap();
    set.engine.open(&Reel::File(film), 0.0);
    set.hears(&News::Started);
    let text = folder.path().join("no film.mkv");
    std::fs::write(&text, "This is no film. ".repeat(500)).unwrap();
    set.engine.open(&Reel::File(text), 0.0);
    set.hears(&News::Broke(Fault::Damaged));
}

/// A film of a stranger can be a list for the engine that names other addresses. Only the relay may ask for those.
fn a_film_never_leads_the_engine_elsewhere(mut set: Set) {
    set.lab.file("/secret.mkv", media::FILM);
    let secret = set.lab.address("/secret.mkv");
    let length = secret.len();
    let folder = Folder::new();
    for (name, words) in [
        ("edl.mkv", format!("# mpv EDL v0\n%{length}%{secret}\n")),
        (
            "pls.mkv",
            format!("[playlist]\nFile1={secret}\nNumberOfEntries=1\n"),
        ),
        ("m3u.mkv", format!("#EXTM3U\n#EXTINF:5,\n{secret}\n")),
        ("plain.txt", format!("{secret}\n")),
        (
            "cue.mkv",
            format!("FILE \"{secret}\" WAVE\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n"),
        ),
        (
            "concat.mkv",
            format!("ffconcat version 1.0\nfile '{secret}'\n"),
        ),
        ("url.mkv", format!("[InternetShortcut]\nURL={secret}\n")),
        (
            "asx.mkv",
            format!("<asx version=\"3.0\"><entry><ref href=\"{secret}\"/></entry></asx>\n"),
        ),
    ] {
        let path = format!("/{name}");
        set.lab.file(&path, words.clone().into_bytes());
        let file = folder.path().join(name);
        std::fs::write(&file, &words).unwrap();
        for is_live in [false, true] {
            set.open(&path, is_live, 0.0);
            set.until(name, |engine| !engine.news().is_empty());
        }
        set.engine.open(&Reel::File(file), 0.0);
        set.until(name, |engine| !engine.news().is_empty());
        std::thread::sleep(Duration::from_millis(100));
        let asked = set.lab.asked();
        println!("{name}: {asked:?}");
        assert!(!asked.iter().any(|line| line.contains("secret")), "{name}");
    }
}

/// A provider begins each connection ahead of time. That must not add up.
fn breaks_do_not_move_the_picture_away_from_live(mut set: Set) {
    set.lab.plays(media::LIVE, media::SECONDS);
    set.lab.stream("/live/1", Behaviour::Cut(0.3));
    set.open("/live/1", true, 0.0);
    set.hears(&News::Started);
    // A smaller limit than the real one, because that takes a minute to reach.
    assert_eq!(set.engine.player.number("cache-secs"), Some(30.0));
    set.engine.set("cache-secs", "3");
    // What came before the smaller limit has to be played first. A limit that does not hold never gets there.
    set.until("the smaller limit holds", |engine| {
        engine.news();
        let ahead = engine.status().ahead;
        ahead > 0.0 && ahead < 4.0
    });
    let start = Instant::now();
    let mut most: f64 = 0.0;
    set.until("it broke off many times", |engine| {
        engine.news();
        most = most.max(engine.status().ahead);
        start.elapsed() > Duration::from_secs(12)
    });
    assert!(set.lab.asked().len() > 8, "{}", set.lab.asked().len());
    assert!(most > 1.0 && most < 6.0, "{most}");
    set.engine.pause(true);
    assert_eq!(set.engine.player.number("cache-secs"), Some(3600.0));
}

/// Every test with the engine in this process and in a process of its own.
macro_rules! both {
    ($($name:ident),*) => {
        mod here {
            use super::*;
            $(#[test] fn $name() { super::$name(Set::here()); })*
        }
        #[cfg(unix)]
        mod apart {
            use super::*;
            $(#[test] fn $name() { super::$name(Set::apart()); })*
        }
    };
}

both!(
    plays_a_film_with_its_tracks,
    tells_why_a_channel_does_not_play,
    plays_a_file_of_this_machine,
    a_film_never_leads_the_engine_elsewhere,
    breaks_do_not_move_the_picture_away_from_live
);
