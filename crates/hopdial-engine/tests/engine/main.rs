//! The real engine against a provider that misbehaves. It draws into memory and makes no sound.

// Elsewhere OpenGL needs a window, or the main thread.
#[cfg(target_os = "linux")]
mod opengl;

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hopdial_core::address::Address;
use hopdial_engine::{End, Event, Frame, Library, Player, Renderer, Target};
use hopdial_lab::{Behaviour, Lab, media};
use hopdial_net::{Net, Reach, Wish};

const WIDTH: usize = 160;
const HEIGHT: usize = 90;

struct Watcher {
    player: Player,
    renderer: Renderer,
    pixels: Vec<u8>,
}

/// What was seen for a while.
#[derive(Debug, Default)]
struct Seen {
    pictures: usize,
    /// How far each flash was from the whole second in which it belongs, in seconds.
    flashes: Vec<f64>,
    /// The distance between sound and picture that the engine reported most of the time.
    apart: f64,
}

/// A player that makes no sound.
fn player() -> Player {
    let library = Arc::new(Library::load().expect("the tests need libmpv, see CONTRIBUTING.md"));
    let options = [
        ("vo", "libmpv"),
        ("ao", "null"),
        ("idle", "yes"),
        ("cache", "yes"),
        ("access-references", "yes"),
        ("hwdec", "auto-safe"),
        ("demuxer-lavf-analyzeduration", "1"),
    ];
    let player = Player::new(library, &options, || ()).expect("the test is set up right");
    // Not known before mpv 0.38.
    let _ = player.set("deinterlace", "auto");
    player
}

impl Watcher {
    fn new() -> Self {
        let player = player();
        let renderer =
            Renderer::new(&player, &Target::Memory, || ()).expect("the test is set up right");
        Self {
            player,
            renderer,
            pixels: vec![0; WIDTH * HEIGHT * 4],
        }
    }

    fn open(&self, address: &str) {
        self.player
            .command(&["loadfile", address])
            .expect("the test is set up right");
    }

    fn wait_for(&mut self, wanted: Event) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            self.picture();
            if self.player.next_event(0.02) == Some(wanted) {
                return;
            }
        }
        panic!("{wanted:?} never came");
    }

    /// Draws when there is a new picture. Gives how bright its middle is.
    fn picture(&mut self) -> Option<u8> {
        if !self.renderer.has_new() {
            return None;
        }
        self.renderer
            .draw(Frame::Memory {
                pixels: &mut self.pixels,
                width: WIDTH,
                height: HEIGHT,
            })
            .expect("the test is set up right");
        Some(self.pixels[(HEIGHT / 2 * WIDTH + WIDTH / 2) * 4])
    }

    fn watch(&mut self, seconds: f64) -> Seen {
        let mut seen = Seen::default();
        let mut distances = Vec::new();
        let mut was_white = true;
        let start = Instant::now();
        while start.elapsed().as_secs_f64() < seconds {
            if let Some(bright) = self.picture() {
                seen.pictures += 1;
                let is_white = bright > 200;
                if is_white
                    && !was_white
                    && let Some(time) = self.player.number("time-pos")
                {
                    seen.flashes.push(time - time.round());
                }
                was_white = is_white;
            }
            if let Some(apart) = self.player.number("avsync") {
                distances.push(apart.abs());
            }
            self.player.next_event(0.002);
        }
        distances.sort_by(f64::total_cmp);
        seen.apart = distances
            .get(distances.len() / 2)
            .copied()
            .unwrap_or(f64::MAX);
        seen
    }
}

fn wish(address: &str, is_live: bool) -> Wish {
    Wish {
        address: Address::new(address).expect("the test is set up right"),
        headers: None,
        reach: Reach::Anywhere,
        is_live,
        highest: 2160,
    }
}

#[test]
fn sound_and_picture_stay_together_when_the_stream_breaks() {
    let lab = Lab::new();
    lab.plays(media::LIVE, media::SECONDS);
    lab.stream("/live/1", Behaviour::Cut(4.0));
    let net = Net::start(|_| ()).unwrap();
    let (_, address) = net.relay().open(wish(&lab.address("/live/1"), true));
    let mut watcher = Watcher::new();
    watcher.open(&address);
    watcher.wait_for(Event::Started);
    let seen = watcher.watch(20.0);
    assert!(
        lab.asked().len() >= 4,
        "it broke {} times",
        lab.asked().len()
    );
    println!("{seen:?}");
    assert!(seen.pictures > 300, "{seen:?}");
    assert!(seen.apart < 0.08, "{seen:?}");
    let settled = watcher.watch(3.0);
    println!("{settled:?}");
    assert!(settled.apart < 0.08, "{settled:?}");
}

#[test]
fn plays_every_kind_of_television() {
    let lab = Lab::new();
    let net = Net::start(|_| ()).unwrap();
    let mut watcher = Watcher::new();
    for (name, bytes, least) in [
        ("live", media::LIVE, 20),
        ("interlaced", media::INTERLACED, 20),
        ("hevc", media::HEVC, 20),
    ] {
        lab.plays(bytes, media::SECONDS);
        lab.stream("/live/1", Behaviour::Fine);
        let (_, address) = net.relay().open(wish(&lab.address("/live/1"), true));
        watcher.open(&address);
        watcher.wait_for(Event::Started);
        watcher.watch(1.0);
        let seen = watcher.watch(2.0);
        println!(
            "{name}: {seen:?} {:?} {:?}",
            watcher.player.get("hwdec-current"),
            watcher.player.get("audio-codec-name")
        );
        assert!(seen.pictures >= least * 2, "{name}: {seen:?}");
        assert!(seen.apart < 0.08, "{name}: {seen:?}");
    }
}

#[test]
fn plays_streams_in_pieces() {
    let lab = Lab::new();
    let third = media::LIVE.len() / 188 / 3 * 188;
    let mut list = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n");
    for (number, piece) in media::LIVE.chunks(third).enumerate() {
        lab.file(&format!("/live/{number}.ts"), piece);
        let _ = write!(list, "#EXTINF:4,\n{number}.ts\n");
    }
    list += "#EXT-X-ENDLIST\n";
    lab.file("/live/list.m3u8", list.into_bytes());
    lab.file(
        "/live/1.m3u8",
        &b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=9,RESOLUTION=320x180\nlist.m3u8\n"[..],
    );
    lab.file("/live/key", media::KEY.to_vec());
    lab.file("/live/locked.ts", media::LOCKED);
    lab.file(
        "/live/2.m3u8",
        &b"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:12\n#EXT-X-KEY:METHOD=AES-128,URI=\"key\",IV=0x00000000000000000000000000000001\n#EXTINF:12,\nlocked.ts\n#EXT-X-ENDLIST\n"[..],
    );
    let net = Net::start(|_| ()).unwrap();
    let mut watcher = Watcher::new();
    for path in ["/live/1.m3u8", "/live/2.m3u8"] {
        let (_, address) = net.relay().open(wish(&lab.address(path), false));
        watcher.open(&address);
        watcher.wait_for(Event::Started);
        let seen = watcher.watch(2.0);
        assert!(seen.pictures >= 20, "{path}: {seen:?}");
        assert_eq!(
            watcher.player.get("file-format").as_deref(),
            Some("hls"),
            "{path}"
        );
        watcher.player.command(&["seek", "9", "absolute"]).unwrap();
        watcher.wait_for(Event::Started);
        assert!(
            (watcher.player.number("time-pos").unwrap() - 9.0).abs() < 1.5,
            "{path}"
        );
    }
}

#[test]
fn a_film_has_tracks_and_can_be_moved_through() {
    let lab = Lab::new();
    lab.file("/movie/1.mkv", media::FILM);
    let net = Net::start(|_| ()).unwrap();
    let (_, address) = net.relay().open(wish(&lab.address("/movie/1.mkv"), false));
    let mut watcher = Watcher::new();
    watcher.open(&address);
    watcher.wait_for(Event::Loaded);
    let tracks = watcher.player.get("track-list").unwrap();
    assert_eq!(tracks.matches("\"type\":\"audio\"").count(), 2, "{tracks}");
    assert_eq!(tracks.matches("\"type\":\"sub\"").count(), 1, "{tracks}");
    watcher.player.command(&["seek", "8", "absolute"]).unwrap();
    watcher.wait_for(Event::Started);
    assert!((watcher.player.number("time-pos").unwrap() - 8.0).abs() < 0.5);
    watcher.wait_for(Event::Ended(End::Finished));
}

#[test]
fn says_when_something_cannot_be_played() {
    let mut watcher = Watcher::new();
    watcher.open("http://127.0.0.1:1/nothing");
    watcher.wait_for(Event::Ended(End::Failed));
    assert!(watcher.player.command(&["no-such-command"]).is_err());
    assert!(watcher.player.set("no-such-property", "1").is_err());
    assert_eq!(watcher.player.get("no-such-property"), None);
}
