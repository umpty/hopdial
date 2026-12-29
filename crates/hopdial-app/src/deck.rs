use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};

use hopdial_core::hls::Quality;
use hopdial_core::session::Fault;
use hopdial_core::text;
use hopdial_engine::{End, Event, Mpv, PlayerError};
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
    player: Box<dyn Mpv>,
    /// Whether the engine is in a process that may read no files. Files then come from the relay.
    is_isolated: bool,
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

const OPTIONS: [(&str, &str); 24] = [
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
    // Above the controls, which lie over the bottom of the picture.
    ("sub-pos", "90"),
    ("sid", "no"),
    ("osd-level", "0"),
    ("hr-seek", "yes"),
    ("force-seekable", "no"),
    ("stop-screensaver", "no"),
    ("image-display-duration", "5"),
];

/// What the engine is started with.
pub(crate) fn options() -> Vec<(&'static str, &'static str)> {
    let mut options = OPTIONS.to_vec();
    if cfg!(test) || std::env::var_os("HOPDIAL_SILENT").is_some() {
        options.push(("ao", "null"));
    }
    options
}

/// What is read of each track.
const NAMES: [&str; 5] = ["id", "lang", "title", "codec", "selected"];

impl Engine {
    pub(crate) fn new(player: Box<dyn Mpv>, net: Arc<Net>, post: Post, is_isolated: bool) -> Self {
        let (tell, problems) = channel();
        let sees_halves = player.set("deinterlace", "auto").is_ok();
        Self {
            player,
            is_isolated,
            net,
            post,
            number: 0,
            fault: None,
            is_loading: false,
            sees_halves,
            problems,
            tell,
        }
    }

    fn set(&self, name: &str, value: &str) {
        if let Err(problem) = self.player.set(name, value) {
            let _ = self.tell.send(problem);
        }
    }

    /// The sound tracks and the subtitles.
    fn tracks(&self) -> (Vec<Track>, Vec<Track>) {
        #[expect(clippy::cast_possible_truncation, reason = "a small whole number")]
        let count = self.player.number("track-list/count").unwrap_or(0.0) as i64;
        let count = count.clamp(0, 200);
        let names: Vec<String> = (0..count)
            .flat_map(|place| {
                std::iter::once(format!("track-list/{place}/type"))
                    .chain(NAMES.map(|name| format!("track-list/{place}/{name}")))
            })
            .collect();
        let values = self.player.get_many(&names);
        let make = |kind: &str| -> Vec<Track> {
            values
                .chunks(NAMES.len() + 1)
                .filter(|track| track.first().and_then(Option::as_deref) == Some(kind))
                .map(|track| {
                    let get =
                        |place: usize| track.get(place).cloned().flatten().unwrap_or_default();
                    let number = get(1).parse().unwrap_or(0);
                    let words = [get(2), get(3), get(4)].map(|word| text::line(&word, 40));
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
                        is_chosen: get(5) == "yes",
                    }
                })
                .collect()
        };
        (make("audio"), make("sub"))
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
            Reel::File(path) if self.is_isolated => {
                let (number, address) = self.net.relay().open_file(path.clone());
                self.number = number;
                (address, "http,tcp,crypto,data", "no")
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
        let names = [
            "time-pos",
            "duration",
            "demuxer-cache-duration",
            "video-params/h",
            "estimated-vf-fps",
        ]
        .map(str::to_owned);
        let values = self.player.get_many(&names);
        let number = |place: usize| {
            values
                .get(place)
                .cloned()
                .flatten()
                .and_then(|value| value.parse::<f64>().ok())
        };
        let (sounds, subtitles) = self.tracks();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small whole number"
        )]
        Status {
            position: number(0).unwrap_or(f64::NAN),
            length: number(1).unwrap_or(0.0),
            ahead: number(2).unwrap_or(0.0),
            sounds,
            subtitles,
            height: number(3).unwrap_or(0.0) as u32,
            rate: number(4).unwrap_or(0.0),
        }
    }
}

#[cfg(test)]
mod tests;
