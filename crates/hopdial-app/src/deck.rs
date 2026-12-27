use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};

use hopdial_core::hls::Quality;
use hopdial_core::session::Fault;
use hopdial_core::text;
use hopdial_engine::{End, Event, Library, Player, PlayerError};
use hopdial_net::{Net, Report, Wish};

/// What can be played.
#[derive(Debug, Clone)]
pub(crate) enum Reel {
    /// A stream or a file of the web.
    Web(Wish),
    /// A file on this machine.
    File(PathBuf),
}

/// One of the tracks of what plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Track {
    pub(crate) number: i64,
    pub(crate) name: String,
    pub(crate) is_chosen: bool,
}

/// How it stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Status {
    pub(crate) position: f64,
    pub(crate) length: f64,
    /// Seconds that are there and were not played yet.
    pub(crate) ahead: f64,
    pub(crate) sounds: Vec<Track>,
    pub(crate) subtitles: Vec<Track>,
    /// Lines and pictures per second.
    pub(crate) height: u32,
    pub(crate) rate: f64,
}

/// Something that happened.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum News {
    /// The first picture or sound is there.
    Started,
    /// Nothing more comes.
    Broke(Fault),
    /// The qualities there are, and the place of the one that plays.
    Qualities(Vec<Quality>, usize),
}

/// What plays things. The tests have one without an engine.
pub(crate) trait Deck {
    fn open(&mut self, reel: &Reel, from: f64);
    fn close(&mut self);
    fn pause(&mut self, is_paused: bool);
    fn seek(&mut self, to: f64);
    fn volume(&mut self, volume: u8, is_muted: bool);
    fn choose_sound(&mut self, track: i64);
    /// `None` switches subtitles off.
    fn choose_subtitles(&mut self, track: Option<i64>);
    fn news(&mut self) -> Vec<News>;
    fn status(&mut self) -> Status;
}

/// Passes the reports of the relay to the deck, which is made after it.
#[derive(Default, Clone)]
pub(crate) struct Post(Arc<Mutex<Vec<Report>>>);

impl Post {
    pub(crate) fn put(&self, report: Report) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(report);
    }

    fn take(&self) -> Vec<Report> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Seconds that wait in memory while something live plays. A provider begins each connection some seconds ahead, so with
/// every break more would wait, and the picture would fall behind what is live.
const AHEAD: &str = "30";
/// The same without a limit in time. That in bytes stays.
const FAR_AHEAD: &str = "3600";

/// The real one.
pub(crate) struct Engine {
    player: Player,
    net: Arc<Net>,
    post: Post,
    number: u64,
    /// What the relay said about the end, which the engine does not know.
    fault: Option<Fault>,
    is_loading: bool,
    /// Whether the engine sees by itself that a picture consists of two halves. It does since mpv 0.38.
    sees_halves: bool,
    problems: Receiver<PlayerError>,
    tell: std::sync::mpsc::Sender<PlayerError>,
}

/// What was played stays in memory for a jump back in a film.
const HISTORY: &str = "48MiB";

const OPTIONS: [(&str, &str); 23] = [
    ("vo", "libmpv"),
    ("idle", "yes"),
    ("hwdec", "auto-safe"),
    ("keep-open", "no"),
    ("cache", "yes"),
    // What waits in memory is bounded, also over a night or a long pause.
    ("demuxer-max-bytes", "96MiB"),
    ("demuxer-max-back-bytes", HISTORY),
    // What was played would otherwise also take the room of what comes.
    ("demuxer-donate-buffer", "no"),
    // The engine takes the larger one of this and `cache-secs`, which is set for each thing that is opened.
    ("demuxer-readahead-secs", "1"),
    ("cache-pause-initial", "no"),
    ("cache-pause-wait", "1"),
    ("demuxer-lavf-analyzeduration", "1"),
    ("demuxer-lavf-probesize", "2000000"),
    // The relay notices silence itself. The engine must not give up before it.
    ("network-timeout", "120"),
    ("video-sync", "audio"),
    ("audio-client-name", "hopdial"),
    ("sub-visibility", "yes"),
    ("sid", "no"),
    ("osd-level", "0"),
    ("hr-seek", "yes"),
    ("force-seekable", "no"),
    ("stop-screensaver", "no"),
    ("image-display-duration", "5"),
];

impl Engine {
    pub(crate) fn new(
        library: Arc<Library>,
        net: Arc<Net>,
        post: Post,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, PlayerError> {
        let mut options = OPTIONS.to_vec();
        if cfg!(test) || std::env::var_os("HOPDIAL_SILENT").is_some() {
            options.push(("ao", "null"));
        }
        let player = Player::new(library, &options, wake)?;
        let (tell, problems) = channel();
        let sees_halves = player.set("deinterlace", "auto").is_ok();
        Ok(Self {
            player,
            net,
            post,
            number: 0,
            fault: None,
            is_loading: false,
            sees_halves,
            problems,
            tell,
        })
    }

    pub(crate) fn player(&self) -> &Player {
        &self.player
    }

    fn set(&self, name: &str, value: &str) {
        if let Err(problem) = self.player.set(name, value) {
            let _ = self.tell.send(problem);
        }
    }

    fn tracks(&self, kind: &str) -> Vec<Track> {
        #[expect(clippy::cast_possible_truncation, reason = "a small whole number")]
        let count = self.player.number("track-list/count").unwrap_or(0.0) as i64;
        (0..count.min(200))
            .filter(|place| {
                self.player
                    .get(&format!("track-list/{place}/type"))
                    .as_deref()
                    == Some(kind)
            })
            .map(|place| {
                let get = |name: &str| {
                    self.player
                        .get(&format!("track-list/{place}/{name}"))
                        .unwrap_or_default()
                };
                let number = get("id").parse().unwrap_or(0);
                let words =
                    [get("lang"), get("title"), get("codec")].map(|word| text::line(&word, 40));
                let name = match &words {
                    [language, title, _] if !language.is_empty() && !title.is_empty() => {
                        format!("{title} ({language})")
                    }
                    [language, title, _] if !(language.is_empty() && title.is_empty()) => {
                        format!("{title}{language}")
                    }
                    [_, _, codec] => format!("{number} {codec}"),
                };
                Track {
                    number,
                    name,
                    is_chosen: get("selected") == "yes",
                }
            })
            .collect()
    }
}

impl Deck for Engine {
    fn open(&mut self, reel: &Reel, from: f64) {
        self.fault = None;
        self.is_loading = true;
        let from = if from > 0.0 {
            format!("{from:.3}")
        } else {
            "none".to_owned()
        };
        self.set("start", &from);
        self.set("pause", "no");
        // The choice for the last one says nothing about the tracks of this one.
        self.set("aid", "auto");
        self.set("sid", "no");
        if !self.sees_halves {
            self.set("deinterlace", "no");
        }
        // Nobody jumps back in what is live.
        let is_live = matches!(reel, Reel::Web(wish) if wish.is_live);
        self.set(
            "demuxer-max-back-bytes",
            if is_live { "1MiB" } else { HISTORY },
        );
        self.set("cache-secs", if is_live { AHEAD } else { FAR_AHEAD });
        let (address, allowed, may_name) = match reel {
            Reel::Web(wish) => {
                let (number, address) = self.net.relay().open(wish.clone());
                self.number = number;
                // A stream in pieces names them, and the relay has made every name its own.
                (address, "http,tcp,crypto,data", "yes")
            }
            Reel::File(path) => {
                self.net.relay().close();
                self.number = 0;
                (path.to_string_lossy().into_owned(), "file", "no")
            }
        };
        self.set("access-references", may_name);
        self.set("demuxer-lavf-o", &format!("protocol_whitelist=[{allowed}]"));
        if self
            .player
            .send_command(&["loadfile", &address, "replace"])
            .is_err()
        {
            self.fault = Some(Fault::Damaged);
        }
    }

    fn close(&mut self) {
        self.net.relay().close();
        self.number = 0;
        self.is_loading = false;
        let _ = self.player.send_command(&["stop"]);
    }

    fn pause(&mut self, is_paused: bool) {
        if is_paused {
            // Whoever pauses wants to go on from here.
            self.set("cache-secs", FAR_AHEAD);
        }
        self.set("pause", if is_paused { "yes" } else { "no" });
    }

    fn seek(&mut self, to: f64) {
        let _ = self
            .player
            .send_command(&["seek", &format!("{to:.3}"), "absolute"]);
    }

    fn volume(&mut self, volume: u8, is_muted: bool) {
        self.set("volume", &volume.to_string());
        self.set("mute", if is_muted { "yes" } else { "no" });
    }

    fn choose_sound(&mut self, track: i64) {
        self.set("aid", &track.to_string());
    }

    fn choose_subtitles(&mut self, track: Option<i64>) {
        self.set(
            "sid",
            &track.map_or("no".to_owned(), |track| track.to_string()),
        );
    }

    fn news(&mut self) -> Vec<News> {
        let mut news = Vec::new();
        for report in self.post.take() {
            match report {
                Report::Failed(number, fault) if number == self.number => self.fault = Some(fault),
                Report::Back(number) if number == self.number => self.fault = None,
                Report::Qualities(number, qualities, chosen) if number == self.number => {
                    news.push(News::Qualities(qualities, chosen));
                }
                _ => {}
            }
        }
        while let Some(event) = self.player.next_event(0.0) {
            match event {
                Event::Started => {
                    self.is_loading = false;
                    news.push(News::Started);
                }
                Event::Ended(End::Failed) => {
                    news.push(News::Broke(self.fault.take().unwrap_or(Fault::Damaged)));
                }
                Event::Ended(End::Finished) => {
                    news.push(News::Broke(self.fault.take().unwrap_or(Fault::Stopped)));
                }
                _ => {}
            }
        }
        while self.problems.try_recv().is_ok() {}
        news
    }

    fn status(&mut self) -> Status {
        // While something new is opened the engine still tells about the last one.
        if self.is_loading {
            return Status {
                position: f64::NAN,
                ..Status::default()
            };
        }
        if !self.sees_halves
            && self.player.get("video-frame-info/interlaced").as_deref() == Some("yes")
            && self.player.get("deinterlace").as_deref() == Some("no")
        {
            self.set("deinterlace", "yes");
        }
        let number = |name: &str| self.player.number(name).unwrap_or(0.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small whole number"
        )]
        Status {
            position: self.player.number("time-pos").unwrap_or(f64::NAN),
            length: number("duration"),
            ahead: number("demuxer-cache-duration"),
            sounds: self.tracks("audio"),
            subtitles: self.tracks("sub"),
            height: number("video-params/h") as u32,
            rate: number("estimated-vf-fps"),
        }
    }
}

#[cfg(test)]
mod tests;
