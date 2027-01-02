use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use hopdial_core::address::Address;
use hopdial_core::catchup::{self, Span};
use hopdial_core::guide::Shown;
use hopdial_core::hls::Quality;
use hopdial_core::login::Login;
use hopdial_core::playlist::{Entry, Kind, Playlist};
use hopdial_core::session::{Action, Fault, Phase, Session};
use hopdial_core::state::{Key, Place, Source, State};
use hopdial_core::text;
use hopdial_keys::{Motion, Press, Scene};
use hopdial_net::{Net, Reach, Wish};

use crate::deck::{Deck, News, Reel, Status};
use crate::files::{Files, StateProblem};
use crate::load::{Loaded, Loader, OpenGuide};
use crate::pictures::Pictures;

/// Someone who changes channels faster than this has not arrived yet.
const HURRY: f64 = 0.2;
const POLL: f64 = 0.2;
/// What changed is written after this many seconds, so that a slider does not write with every step.
const WRITE: f64 = 2.0;
/// Lists and guides are looked at again after this many seconds, in a program that is never closed.
const AGAIN: f64 = 12.0 * 3600.0;

/// Where an entry is: the source by its place in the model, and its place in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Spot {
    pub(crate) shelf: usize,
    pub(crate) entry: u32,
}

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum View {
    Favourites,
    Recent,
    All(Kind),
    Group(Kind, usize, u32),
}

impl View {
    pub(crate) fn kind(self) -> Option<Kind> {
        match self {
            Self::All(kind) | Self::Group(kind, _, _) => Some(kind),
            _ => None,
        }
    }
}

/// How a list or a guide stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Progress {
    Loading,
    Ready,
    /// It could not be fetched. What there was before is still there.
    Failed(String),
}

/// A source with what it holds.
pub(crate) struct Shelf {
    pub(crate) number: u32,
    pub(crate) name: String,
    pub(crate) loaded: Option<Arc<Loaded>>,
    pub(crate) list: Progress,
    pub(crate) guide: Option<OpenGuide>,
    pub(crate) guide_progress: Progress,
    /// Groups that have something of a kind, in the order of the list.
    pub(crate) groups: HashMap<Kind, Vec<u32>>,
    /// How many entries there are of a kind.
    pub(crate) counts: HashMap<Kind, usize>,
}

/// What a series has, while it is looked at.
pub(crate) struct Series {
    pub(crate) name: String,
    pub(crate) shelf: usize,
    pub(crate) list: Option<Result<Playlist, String>>,
}

/// What plays.
#[derive(Debug, Clone)]
pub(crate) struct Playing {
    pub(crate) title: String,
    pub(crate) spot: Option<Spot>,
    pub(crate) key: Key,
    pub(crate) kind: Kind,
    /// The piece of the past, when it is one.
    pub(crate) past: Option<Shown>,
    reel: Reel,
}

/// What is on now and next.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Lines {
    pub(crate) now: Option<Shown>,
    pub(crate) next: Option<Shown>,
    until: i64,
}

enum Message {
    List(u32, Box<Result<Loaded, String>>),
    Guide(u32, Result<Option<OpenGuide>, String>),
    Series(String, Result<Playlist, String>),
}

/// Everything that is known, and everything that can be done.
pub(crate) struct Model {
    pub(crate) state: State,
    pub(crate) shelves: Vec<Shelf>,
    pub(crate) view: View,
    pub(crate) typed: String,
    /// What the list shows, in order.
    pub(crate) rows: Vec<Spot>,
    /// The chosen line of the list.
    pub(crate) chosen: usize,
    pub(crate) series: Option<Series>,
    pub(crate) playing: Option<Playing>,
    pub(crate) status: Status,
    pub(crate) qualities: (Vec<Quality>, usize),
    pub(crate) is_paused: bool,
    /// Something that has to be told once.
    pub(crate) notice: Option<String>,
    favourites: HashSet<Key>,
    last: Option<Playing>,
    highest: u32,
    session: Session,
    waiting: Option<(f64, f64)>,
    opened: f64,
    polled: f64,
    lines: HashMap<Spot, Lines>,
    deck: Box<dyn Deck>,
    net: Arc<Net>,
    files: Files,
    can_write: bool,
    is_changed: bool,
    written: f64,
    refreshed: f64,
    tell: Sender<Message>,
    messages: Receiver<Message>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub(crate) pictures: Pictures,
    start: Instant,
}

/// Seconds since 1970.
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .unwrap_or(0)
}

#[expect(clippy::similar_names, reason = "a shelf is a shelf, next to self")]
impl Model {
    pub(crate) fn new(
        net: Arc<Net>,
        files: Files,
        deck: Box<dyn Deck>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (tell, messages) = channel();
        let (state, notice, can_write) = match files.read_state() {
            Ok(state) => (state, None, true),
            Err(StateProblem::Newer) => (
                State::default(),
                Some("A newer hopdial has written the settings. Nothing is saved.".to_owned()),
                false,
            ),
            Err(StateProblem::Damaged(aside)) => (
                State::default(),
                Some(format!(
                    "The settings were damaged. They are kept in {}",
                    aside.display()
                )),
                true,
            ),
            Err(StateProblem::Storage(error)) => (
                State::default(),
                Some(format!(
                    "The settings cannot be read, and are not saved: {error}"
                )),
                false,
            ),
        };
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let mut model = Self {
            pictures: Pictures::new(Arc::clone(&net), files.clone(), Arc::clone(&wake)),
            shelves: Vec::new(),
            view: if state.favourites.is_empty() {
                View::All(Kind::Live)
            } else {
                View::Favourites
            },
            typed: String::new(),
            rows: Vec::new(),
            chosen: 0,
            series: None,
            playing: None,
            status: Status::default(),
            qualities: (Vec::new(), 0),
            is_paused: false,
            notice,
            favourites: state.favourites.iter().cloned().collect(),
            last: None,
            highest: u32::MAX,
            session: Session::default(),
            waiting: None,
            opened: f64::MIN,
            polled: 0.0,
            lines: HashMap::new(),
            deck,
            net,
            files,
            can_write,
            is_changed: false,
            written: 0.0,
            refreshed: 0.0,
            tell,
            messages,
            wake,
            start: Instant::now(),
            state,
        };
        model.deck.volume(model.state.volume, model.state.is_muted);
        for source in model.state.sources.clone() {
            model.shelve(&source);
        }
        model
    }

    /// Seconds since the start of the program.
    pub(crate) fn clock(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    // Sources

    fn loader(&self, source: &Source) -> Loader {
        Loader {
            web: self.net.web(),
            files: self.files.clone(),
            source: source.clone(),
        }
    }

    fn shelve(&mut self, source: &Source) {
        self.shelves.push(Shelf {
            number: source.number,
            name: source.name.clone(),
            loaded: None,
            list: Progress::Loading,
            guide: None,
            guide_progress: Progress::Loading,
            groups: HashMap::new(),
            counts: HashMap::new(),
        });
        self.fetch(source, false);
    }

    /// Loads a source, from the cache when that is fresh enough.
    fn fetch(&self, source: &Source, is_asked: bool) {
        let loader = self.loader(source);
        let (tell, wake, number) = (self.tell.clone(), Arc::clone(&self.wake), source.number);
        drop(self.net.spawn(async move {
            let send = |message| {
                let _ = tell.send(message);
                wake();
            };
            let cached = tokio::task::block_in_place(|| loader.cached_list());
            let is_old = cached.as_ref().is_none_or(|loaded| loaded.is_old);
            // Whoever asks for it again waits for the new one.
            if let Some(loaded) = cached.filter(|_| !is_asked) {
                send(Message::List(number, Box::new(Ok(loaded))));
            }
            if is_old || is_asked {
                send(Message::List(number, Box::new(loader.new_list().await)));
            }
        }));
    }

    fn fetch_guide(&self, number: u32, is_asked: bool) {
        let Some(source) = self
            .state
            .sources
            .iter()
            .find(|source| source.number == number)
        else {
            return;
        };
        let Some(loaded) = self
            .shelves
            .iter()
            .find(|shelf| shelf.number == number)
            .and_then(|shelf| shelf.loaded.clone())
        else {
            return;
        };
        let loader = self.loader(source);
        let (tell, wake) = (self.tell.clone(), Arc::clone(&self.wake));
        drop(self.net.spawn(async move {
            let send = |message| {
                let _ = tell.send(message);
                wake();
            };
            let (cached, is_old) = tokio::task::block_in_place(|| loader.guide_from_cache());
            if let Some(guide) = cached {
                send(Message::Guide(number, Ok(Some(guide))));
            }
            if is_old || is_asked {
                send(Message::Guide(
                    number,
                    loader.guide(&loaded.list, now()).await,
                ));
            }
        }));
    }

    /// Adds a list and loads it.
    pub(crate) fn add(&mut self, name: &str, place: Place) {
        if let Some(source) = self
            .state
            .sources
            .iter()
            .find(|source| source.place == place)
        {
            // It is there already, so it is asked again.
            self.refresh(source.number);
            return;
        }
        let name = text::name(name);
        let name = if name.is_empty() {
            suggest(&place)
        } else {
            name
        };
        self.state.add(&name, place);
        self.is_changed = true;
        if let Some(source) = self.state.sources.last().cloned() {
            self.shelve(&source);
        }
    }

    /// Removes a list with everything about it.
    pub(crate) fn remove(&mut self, number: u32) {
        if self
            .playing
            .as_ref()
            .is_some_and(|playing| playing.key.source == number)
        {
            self.stop();
        }
        self.state.remove(number);
        self.is_changed = true;
        self.shelves.retain(|shelf| shelf.number != number);
        self.files.forget(number);
        self.favourites = self.state.favourites.iter().cloned().collect();
        self.last = None;
        self.series = None;
        self.view = View::All(Kind::Live);
        self.lines.clear();
        if let Some(playing) = &mut self.playing {
            playing.spot = None;
        }
        self.arrange();
        self.find_playing();
    }

    /// Fetches a list and its guide again.
    pub(crate) fn refresh(&mut self, number: u32) {
        if let Some(shelf) = self.shelves.iter_mut().find(|shelf| shelf.number == number) {
            shelf.list = Progress::Loading;
        }
        if let Some(source) = self
            .state
            .sources
            .iter()
            .find(|source| source.number == number)
        {
            self.fetch(source, true);
        }
    }

    // The list

    pub(crate) fn entry(&self, spot: Spot) -> Option<&Entry> {
        self.shelves
            .get(spot.shelf)?
            .loaded
            .as_ref()?
            .list
            .entries
            .get(spot.entry as usize)
    }

    fn key(&self, spot: Spot) -> Option<&Key> {
        self.shelves
            .get(spot.shelf)?
            .loaded
            .as_ref()?
            .keys
            .get(spot.entry as usize)
    }

    /// The picture of an entry, once it is there.
    pub(crate) fn picture(&mut self, spot: Spot) -> Option<(egui::TextureId, egui::Vec2)> {
        let shelf = self.shelves.get(spot.shelf)?;
        let entry = shelf
            .loaded
            .as_ref()?
            .list
            .entries
            .get(spot.entry as usize)?;
        let address = entry.logo.clone()?;
        let number = shelf.number;
        let source = self
            .state
            .sources
            .iter()
            .find(|source| source.number == number)?;
        let loader = self.loader(source);
        self.pictures
            .get(number, &address, || loader.reach(&address))
    }

    pub(crate) fn show(&mut self, view: View) {
        self.view = view;
        self.series = None;
        self.typed.clear();
        self.arrange();
        self.chosen = self.place_of_playing().unwrap_or(0);
    }

    /// Looks for what was typed, in everything that was added.
    pub(crate) fn search(&mut self) {
        self.series = None;
        self.arrange();
        self.chosen = 0;
    }

    fn place_of_playing(&self) -> Option<usize> {
        let spot = self.playing.as_ref()?.spot?;
        self.rows.iter().position(|row| *row == spot)
    }

    /// Puts together what the list shows.
    fn arrange(&mut self) {
        let mut rows = Vec::new();
        if !self.typed.trim().is_empty() {
            for (shelf, loaded) in self.loaded() {
                rows.extend(
                    loaded
                        .index
                        .find(&self.typed)
                        .into_iter()
                        .map(|entry| Spot { shelf, entry }),
                );
            }
            self.rows = rows;
            return;
        }
        let spots =
            |(shelf, loaded): (usize, &Arc<Loaded>), keep: &dyn Fn(&Entry) -> bool| -> Vec<Spot> {
                let entries = loaded.list.entries.iter().enumerate();
                entries
                    .filter(|(_, entry)| keep(entry))
                    .filter_map(|(entry, _)| {
                        Some(Spot {
                            shelf,
                            entry: u32::try_from(entry).ok()?,
                        })
                    })
                    .collect()
            };
        match self.view {
            View::All(kind) => {
                for shelf in self.loaded() {
                    rows.extend(spots(shelf, &|entry| belongs(entry.kind, kind)));
                }
            }
            View::Group(kind, place, group) => {
                for shelf in self.loaded().filter(|(shelf, _)| *shelf == place) {
                    rows.extend(spots(shelf, &|entry| {
                        belongs(entry.kind, kind) && entry.groups.contains(&group)
                    }));
                }
            }
            View::Favourites | View::Recent => {
                let keys = if self.view == View::Recent {
                    &self.state.recent
                } else {
                    &self.state.favourites
                };
                let wanted: HashMap<&Key, usize> = keys
                    .iter()
                    .enumerate()
                    .map(|(place, key)| (key, place))
                    .collect();
                let mut found: Vec<(usize, Spot)> = Vec::new();
                for (shelf, loaded) in self.loaded() {
                    for (entry, key) in loaded.keys.iter().enumerate() {
                        if let Some(place) = wanted.get(key)
                            && let Ok(entry) = u32::try_from(entry)
                        {
                            found.push((*place, Spot { shelf, entry }));
                        }
                    }
                }
                found.sort_by_key(|(place, _)| *place);
                rows.extend(found.into_iter().map(|(_, spot)| spot));
            }
        }
        self.rows = rows;
        self.chosen = self.chosen.min(self.rows.len().saturating_sub(1));
    }

    fn loaded(&self) -> impl Iterator<Item = (usize, &Arc<Loaded>)> {
        self.shelves
            .iter()
            .enumerate()
            .filter_map(|(place, shelf)| Some((place, shelf.loaded.as_ref()?)))
    }

    pub(crate) fn count(&self, kind: Kind) -> usize {
        self.shelves
            .iter()
            .filter_map(|shelf| shelf.counts.get(&kind))
            .sum()
    }

    pub(crate) fn is_favourite(&self, spot: Spot) -> bool {
        self.key(spot)
            .is_some_and(|key| self.favourites.contains(key))
    }

    pub(crate) fn toggle_favourite(&mut self, spot: Spot) {
        let Some(key) = self.key(spot).cloned() else {
            return;
        };
        if self.state.toggle_favourite(&key) {
            self.favourites.insert(key);
        } else {
            self.favourites.remove(&key);
        }
        self.is_changed = true;
        if self.view == View::Favourites && self.typed.is_empty() {
            self.arrange();
        }
    }

    /// Moves the chosen line.
    pub(crate) fn step(&mut self, by: isize) {
        if !self.rows.is_empty() {
            self.chosen = self
                .chosen
                .saturating_add_signed(by)
                .min(self.rows.len() - 1);
        }
    }

    // The guide

    /// What is on now and next on a channel.
    pub(crate) fn lines(&mut self, spot: Spot, moment: i64) -> Lines {
        if let Some(lines) = self.lines.get(&spot)
            && moment < lines.until
        {
            return lines.clone();
        }
        let lines = self.look_up(spot, moment).unwrap_or_else(|| Lines {
            until: moment + 60,
            ..Lines::default()
        });
        if self.lines.len() > 5_000 {
            self.lines.clear();
        }
        self.lines.insert(spot, lines.clone());
        lines
    }

    fn look_up(&mut self, spot: Spot, moment: i64) -> Option<Lines> {
        let (channel, shift) = self.channel(spot)?;
        let guide = self.shelves.get_mut(spot.shelf)?.guide.as_mut()?;
        let (now, next) = guide.at(channel, moment - shift).ok()?;
        let (now, next) = (
            now.map(|shown| moved(shown, shift)),
            next.map(|shown| moved(shown, shift)),
        );
        let until = now
            .as_ref()
            .map(|now| now.stop)
            .or(next.as_ref().map(|next| next.start))
            .unwrap_or(moment + 60);
        Some(Lines {
            until: until.max(moment + 1),
            now,
            next,
        })
    }

    fn channel(&self, spot: Spot) -> Option<(u32, i64)> {
        let entry = self.entry(spot).filter(|entry| entry.kind == Kind::Live)?;
        let shelf = &self.shelves[spot.shelf];
        let own = self
            .state
            .sources
            .iter()
            .find(|source| source.number == shelf.number)
            .map_or(0, |source| source.shift);
        let channel = shelf.guide.as_ref()?.find(&entry.guide, &entry.name)?;
        Some((channel, (i64::from(entry.shift) + i64::from(own)) * 60))
    }

    /// The programmes of a channel, from as far back as the provider keeps them.
    pub(crate) fn programmes(&mut self, spot: Spot, moment: i64) -> Vec<Shown> {
        let Some((channel, shift)) = self.channel(spot) else {
            return Vec::new();
        };
        let days = self
            .entry(spot)
            .and_then(|entry| entry.catchup.as_ref())
            .map_or(0, |catchup| i64::from(catchup.days));
        let from = (moment - days * 86_400).min(moment - 3 * 3600);
        let Some(guide) = self.shelves[spot.shelf].guide.as_mut() else {
            return Vec::new();
        };
        let found = guide
            .between(channel, from - shift, moment + 3 * 86_400 - shift)
            .unwrap_or_default();
        found.into_iter().map(|shown| moved(shown, shift)).collect()
    }

    /// Whether a programme can still be seen.
    pub(crate) fn can_see(&self, spot: Spot, shown: &Shown, moment: i64) -> bool {
        self.entry(spot)
            .is_some_and(|entry| catchup::is_kept(entry, shown.start, moment))
    }

    // Playing

    fn wish(&self, spot: Spot, address: Address, is_live: bool) -> Option<Wish> {
        let shelf = self.shelves.get(spot.shelf)?;
        let source = self
            .state
            .sources
            .iter()
            .find(|source| source.number == shelf.number)?;
        let reach = self.loader(source).reach(&address);
        let headers = self.entry(spot).and_then(|entry| entry.headers.clone());
        Some(Wish {
            address,
            headers,
            reach,
            is_live,
            highest: self.highest,
        })
    }

    /// Plays an entry, or opens a series.
    pub(crate) fn play(&mut self, spot: Spot) {
        let Some(entry) = self.entry(spot).cloned() else {
            return;
        };
        if entry.kind == Kind::Series {
            self.open_series(spot, &entry);
            return;
        }
        let (Some(key), Some(wish)) = (
            self.key(spot).cloned(),
            self.wish(spot, entry.address, entry.kind == Kind::Live),
        ) else {
            return;
        };
        let playing = Playing {
            title: entry.name.into(),
            spot: Some(spot),
            key,
            kind: entry.kind,
            past: None,
            reel: Reel::Web(wish),
        };
        self.begin(playing);
    }

    /// Plays a programme that was on earlier, from its start.
    pub(crate) fn play_past(&mut self, spot: Spot, shown: &Shown) {
        let zone = self
            .shelves
            .get(spot.shelf)
            .and_then(|shelf| shelf.loaded.as_ref()?.account.as_ref())
            .map(|account| account.zone.clone());
        let span = Span {
            start: shown.start,
            stop: shown.stop,
        };
        let address = self
            .entry(spot)
            .and_then(|entry| catchup::address(entry, span, now(), &zone.unwrap_or_default()));
        let (Some(address), Some(key), Some(entry)) =
            (address, self.key(spot).cloned(), self.entry(spot))
        else {
            self.notice = Some("The provider does not say how to get this".to_owned());
            return;
        };
        let title = entry.name.to_string();
        let Some(wish) = self.wish(spot, address, false) else {
            return;
        };
        self.begin(Playing {
            title,
            spot: Some(spot),
            key: Key {
                source: key.source,
                entry: format!("{}@{}", key.entry, shown.start),
            },
            kind: Kind::Film,
            past: Some(shown.clone()),
            reel: Reel::Web(wish),
        });
    }

    /// Plays a part of the series that is looked at.
    pub(crate) fn play_part(&mut self, place: usize) {
        let Some(series) = &self.series else { return };
        let Some(Ok(list)) = &series.list else { return };
        let Some(entry) = list.entries.get(place) else {
            return;
        };
        let Some(source) = self.shelves.get(series.shelf).map(|shelf| shelf.number) else {
            return;
        };
        let title = format!("{} - {}", series.name, entry.name);
        let key = Key {
            source,
            entry: format!("e{}", entry.number),
        };
        let spot = Spot {
            shelf: series.shelf,
            entry: u32::MAX,
        };
        let Some(wish) = self.wish(spot, entry.address.clone(), false) else {
            return;
        };
        self.begin(Playing {
            title,
            spot: None,
            key,
            kind: Kind::Episode,
            past: None,
            reel: Reel::Web(wish),
        });
    }

    /// Plays a file, or an address that was typed.
    pub(crate) fn play_file(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let title = path
            .file_name()
            .map_or_default(|name| text::name(&name.to_string_lossy()));
        let key = Key {
            source: 0,
            entry: path.to_string_lossy().into_owned(),
        };
        self.begin(Playing {
            title,
            spot: None,
            key,
            kind: Kind::Film,
            past: None,
            reel: Reel::File(path),
        });
    }

    pub(crate) fn play_address(&mut self, address: Address) {
        let is_live = !matches!(
            address.extension().as_str(),
            "mp4" | "mkv" | "avi" | "mov" | "m4v" | "webm" | "mp3"
        );
        let key = Key {
            source: 0,
            entry: address.host(),
        };
        let title = address.host();
        let kind = if is_live { Kind::Live } else { Kind::Film };
        let wish = Wish {
            address,
            headers: None,
            reach: Reach::Anywhere,
            is_live,
            highest: self.highest,
        };
        self.begin(Playing {
            title,
            spot: None,
            key,
            kind,
            past: None,
            reel: Reel::Web(wish),
        });
    }

    fn begin(&mut self, playing: Playing) {
        self.leave();
        if self
            .playing
            .as_ref()
            .is_some_and(|last| last.key != playing.key)
        {
            self.last = self.playing.take();
        }
        if playing.key.source != 0 && playing.spot.is_some() && playing.past.is_none() {
            self.state.watched(&playing.key);
            self.is_changed = true;
        }
        let from = self
            .state
            .position(&playing.key)
            .map_or(0.0, |position| position.at);
        self.playing = Some(playing);
        self.qualities = (Vec::new(), 0);
        self.status = Status::default();
        self.is_paused = false;
        self.find_playing();
        let clock = self.clock();
        let is_live = self.is_live();
        if let Action::Open(from) = self.session.start(is_live, from, clock) {
            // The first change is at once. Who goes on through the channels gets the one where they stop.
            let is_hurried = clock - self.opened < HURRY;
            self.opened = clock;
            if is_hurried {
                self.deck.close();
                self.waiting = Some((clock + HURRY, from));
            } else {
                self.waiting = None;
                self.open(from);
            }
        }
    }

    fn open(&mut self, from: f64) {
        if let Some(playing) = &self.playing {
            self.deck.open(&playing.reel, from);
        }
    }

    /// Remembers where something with an end was left.
    fn leave(&mut self) {
        let Some(playing) = &self.playing else { return };
        if playing.kind == Kind::Live
            || !matches!(
                self.session.phase(),
                Phase::Playing | Phase::Waiting | Phase::Finished | Phase::Returning(_)
            )
        {
            return;
        }
        let (at, of) = (self.session.position(), self.session.length());
        let at = if self.session.phase() == Phase::Finished {
            of
        } else {
            at
        };
        self.state.stopped(&playing.key, at, of, now());
        self.is_changed = true;
    }

    /// Ends what plays.
    pub(crate) fn stop(&mut self) {
        self.leave();
        self.waiting = None;
        self.session.stop();
        self.deck.close();
        if self.playing.is_some() {
            self.last = self.playing.take();
        }
        self.status = Status::default();
    }

    /// Tries again what was given up.
    pub(crate) fn again(&mut self) {
        if let Some(playing) = self.playing.clone() {
            self.begin(playing);
        }
    }

    /// Goes back to what played before.
    pub(crate) fn back(&mut self) {
        if let Some(last) = self.last.take() {
            self.begin(last);
        }
    }

    /// The next or the last channel of the list, at once.
    pub(crate) fn hop(&mut self, by: isize) {
        let from = self.place_of_playing().unwrap_or(self.chosen);
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let place = match from.checked_add_signed(by) {
            Some(place) if place <= last => place,
            Some(_) => 0,
            None => last,
        };
        self.chosen = place;
        let spot = self.rows[place];
        if self
            .entry(spot)
            .is_some_and(|entry| entry.kind != Kind::Series)
        {
            self.play(spot);
        }
    }

    pub(crate) fn phase(&self) -> Phase {
        self.session.phase()
    }

    pub(crate) fn is_live(&self) -> bool {
        self.playing
            .as_ref()
            .is_some_and(|playing| playing.kind == Kind::Live)
    }

    pub(crate) fn position(&self) -> (f64, f64) {
        (self.session.position(), self.session.length())
    }

    pub(crate) fn toggle_pause(&mut self) {
        if matches!(self.phase(), Phase::Playing | Phase::Waiting) {
            self.is_paused = !self.is_paused;
            self.deck.pause(self.is_paused);
            self.session.pause(self.is_paused, self.clock());
        } else if matches!(self.phase(), Phase::Failed(_) | Phase::Finished) {
            self.again();
        }
    }

    /// Does what a key of the keyboard or a headset asks for. The window itself is not known here.
    pub(crate) fn press(&mut self, press: Press) {
        let is_moving = !self.is_paused
            && matches!(
                self.phase(),
                Phase::Opening | Phase::Playing | Phase::Waiting | Phase::Returning(_)
            );
        match press {
            // After a stop there is nothing to go on with but the last one.
            Press::Play | Press::Toggle if self.playing.is_none() => self.back(),
            Press::Toggle => self.toggle_pause(),
            Press::Play if !is_moving => self.toggle_pause(),
            Press::Pause if is_moving => self.toggle_pause(),
            Press::Stop => self.stop(),
            Press::Next => self.hop(1),
            Press::Previous => self.hop(-1),
            Press::Seek(to) => self.seek(to),
            Press::SeekBy(by) => self.seek_by(by),
            Press::Play | Press::Pause | Press::Raise | Press::Quit => {}
        }
    }

    /// What other programs may show of what plays.
    pub(crate) fn scene(&mut self) -> Scene {
        let Some(playing) = &self.playing else {
            return Scene::default();
        };
        let (title, spot) = (playing.title.clone(), playing.spot);
        let detail = match (&playing.past, spot) {
            (Some(past), _) => past.title.clone(),
            (None, Some(spot)) if playing.kind == Kind::Live => self
                .lines(spot, now())
                .now
                .map_or_default(|shown| shown.title),
            _ => String::new(),
        };
        let has_stopped = matches!(self.phase(), Phase::Failed(_) | Phase::Finished);
        let (position, length) = self.position();
        Scene {
            title,
            detail,
            // The key to play tries again what has stopped, so it is not gone.
            motion: if self.is_paused || has_stopped {
                Motion::Paused
            } else {
                Motion::Playing
            },
            position,
            length: if self.is_live() { 0.0 } else { length },
        }
    }

    pub(crate) fn seek(&mut self, to: f64) {
        let (_, length) = self.position();
        if length > 0.0 && !self.is_live() {
            let to = to.clamp(0.0, (length - 1.0).max(0.0));
            self.session.progress(to, length, self.clock());
            self.deck.seek(to);
        }
    }

    pub(crate) fn seek_by(&mut self, by: f64) {
        self.seek(self.position().0 + by);
    }

    pub(crate) fn set_volume(&mut self, volume: u8) {
        self.state.volume = volume.min(100);
        self.state.is_muted = false;
        self.sound();
    }

    pub(crate) fn toggle_mute(&mut self) {
        self.state.is_muted = !self.state.is_muted;
        self.sound();
    }

    fn sound(&mut self) {
        self.deck.volume(self.state.volume, self.state.is_muted);
        self.is_changed = true;
    }

    pub(crate) fn choose_sound(&mut self, track: i64) {
        self.deck.choose_sound(track);
        self.polled = 0.0;
    }

    /// The next sound track, and the first after the last.
    pub(crate) fn next_sound(&mut self) {
        let tracks = &self.status.sounds;
        let at = tracks.iter().position(|track| track.is_chosen);
        if let Some(next) = tracks.get(at.map_or(0, |at| (at + 1) % tracks.len())) {
            self.choose_sound(next.number);
        }
    }

    /// The next subtitles. After the last ones they are off, and after off come the first.
    pub(crate) fn next_subtitles(&mut self) {
        let tracks = &self.status.subtitles;
        let next = match tracks.iter().position(|track| track.is_chosen) {
            Some(at) => tracks.get(at + 1),
            None => tracks.first(),
        };
        let next = next.map(|track| track.number);
        if !tracks.is_empty() {
            self.choose_subtitles(next);
        }
    }

    pub(crate) fn choose_subtitles(&mut self, track: Option<i64>) {
        self.deck.choose_subtitles(track);
        self.polled = 0.0;
    }

    /// Plays another quality from now on.
    pub(crate) fn choose_quality(&mut self, place: usize) {
        let Some(quality) = self.qualities.0.get(place) else {
            return;
        };
        self.highest = quality.height;
        if let Some(playing) = &mut self.playing
            && let Reel::Web(wish) = &mut playing.reel
        {
            wish.highest = quality.height;
        }
        self.again();
    }

    // Series

    fn open_series(&mut self, spot: Spot, entry: &Entry) {
        let shelf = &self.shelves[spot.shelf];
        let Some(source) = self
            .state
            .sources
            .iter()
            .find(|source| source.number == shelf.number)
        else {
            return;
        };
        let loader = self.loader(source);
        let (tell, wake) = (self.tell.clone(), Arc::clone(&self.wake));
        let (address, name) = (entry.address.clone(), entry.name.to_string());
        self.series = Some(Series {
            name: name.clone(),
            shelf: spot.shelf,
            list: None,
        });
        drop(self.net.spawn(async move {
            let _ = tell.send(Message::Series(name, loader.series(&address).await));
            wake();
        }));
    }

    // Time

    /// Whether something changes by itself soon, so that the screen has to be drawn again.
    pub(crate) fn is_busy(&self) -> bool {
        !matches!(
            self.phase(),
            Phase::Idle | Phase::Failed(_) | Phase::Finished
        ) || self.waiting.is_some()
    }

    /// Seconds until [`Self::tick`] has something to do, also when nobody touches the window.
    pub(crate) fn rest(&self) -> f32 {
        if self.is_busy() && self.is_paused {
            2.0
        } else if self.is_busy() {
            0.25
        } else if self.is_changed && self.can_write {
            0.5
        } else {
            // The guide moves on by itself.
            30.0
        }
    }

    /// Takes everything that happened. Called before each time the screen is drawn.
    pub(crate) fn tick(&mut self) {
        let clock = self.clock();
        while let Ok(message) = self.messages.try_recv() {
            self.take(message);
        }
        for news in self.deck.news() {
            match news {
                News::Started => self.polled = 0.0,
                News::Broke(fault) if self.waiting.is_none() => {
                    let action = self.session.broke(fault, clock);
                    self.act(action);
                }
                News::Broke(_) => {}
                News::Qualities(qualities, chosen) => self.qualities = (qualities, chosen),
            }
        }
        if let Some((at, from)) = self.waiting {
            if clock >= at {
                self.waiting = None;
                self.opened = clock;
                self.open(from);
            }
        } else if clock - self.polled >= POLL {
            self.polled = clock;
            if self.playing.is_some() {
                self.status = self.deck.status();
                if !self.is_paused {
                    self.session
                        .progress(self.status.position, self.status.length, clock);
                }
                let action = self.session.tick(clock);
                self.act(action);
            }
        }
        if clock - self.refreshed > AGAIN {
            self.refreshed = clock;
            for source in &self.state.sources {
                self.fetch(source, false);
            }
        }
        if clock - self.written > WRITE {
            self.written = clock;
            self.write();
        }
    }

    fn write(&mut self) {
        if self.is_changed && self.can_write {
            self.is_changed = false;
            if let Err(error) = self.files.write_state(&self.state) {
                self.notice = Some(format!("The settings cannot be saved: {error}"));
            }
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Open(from) => self.open(from),
            Action::Close => {
                if self.phase() == Phase::Finished {
                    self.leave();
                }
                self.deck.close();
            }
        }
    }

    fn take(&mut self, message: Message) {
        match message {
            Message::List(number, result) => {
                let Some(place) = self.shelves.iter().position(|shelf| shelf.number == number)
                else {
                    return;
                };
                let shelf = &mut self.shelves[place];
                match *result {
                    Ok(loaded) => {
                        shelf.groups = groups(&loaded.list);
                        shelf.counts = counts(&loaded.list);
                        shelf.list = if loaded.is_old {
                            Progress::Loading
                        } else {
                            Progress::Ready
                        };
                        if let Some(is_home) = loaded.is_home
                            && let Some(source) =
                                self.state.sources.iter_mut().find(|source| {
                                    source.number == number && source.is_home.is_none()
                                })
                        {
                            source.is_home = Some(is_home);
                            self.is_changed = true;
                        }
                        let is_first = shelf.loaded.is_none();
                        let is_new = !loaded.is_old;
                        shelf.loaded = Some(Arc::new(loaded));
                        self.lines.clear();
                        self.arrange();
                        self.find_playing();
                        if is_first || is_new {
                            self.fetch_guide(number, false);
                        }
                    }
                    Err(error) => shelf.list = Progress::Failed(error),
                }
            }
            Message::Guide(number, result) => {
                let Some(shelf) = self.shelves.iter_mut().find(|shelf| shelf.number == number)
                else {
                    return;
                };
                match result {
                    Ok(guide) => {
                        shelf.guide = guide.or(shelf.guide.take());
                        shelf.guide_progress = Progress::Ready;
                    }
                    Err(error) => shelf.guide_progress = Progress::Failed(error),
                }
                self.lines.clear();
            }
            Message::Series(name, result) => {
                if let Some(series) = self.series.as_mut().filter(|series| series.name == name) {
                    series.list = Some(result);
                }
            }
        }
    }

    /// Finds what plays in a list that was loaded again.
    fn find_playing(&mut self) {
        let Some(playing) = &self.playing else { return };
        if playing.past.is_some() || playing.key.source == 0 {
            return;
        }
        let key = playing.key.clone();
        let spot = self.loaded().find_map(|(shelf, loaded)| {
            let entry = loaded.keys.iter().position(|known| *known == key)?;
            Some(Spot {
                shelf,
                entry: u32::try_from(entry).ok()?,
            })
        });
        if let Some(playing) = &mut self.playing {
            playing.spot = spot;
        }
        if let Some(place) = self.place_of_playing() {
            self.chosen = place;
        }
    }

    /// Writes what has to be remembered. Called when the program ends.
    pub(crate) fn finish(&mut self) {
        self.stop();
        self.write();
    }
}

fn belongs(kind: Kind, view: Kind) -> bool {
    kind == view || (view == Kind::Series && kind == Kind::Episode)
}

fn moved(mut shown: Shown, by: i64) -> Shown {
    shown.start += by;
    shown.stop += by;
    shown
}

fn counts(list: &Playlist) -> HashMap<Kind, usize> {
    let mut counts = HashMap::new();
    for entry in &list.entries {
        let kind = if entry.kind == Kind::Episode {
            Kind::Series
        } else {
            entry.kind
        };
        *counts.entry(kind).or_insert(0) += 1;
    }
    counts
}

fn groups(list: &Playlist) -> HashMap<Kind, Vec<u32>> {
    let mut groups: HashMap<Kind, Vec<u32>> = HashMap::new();
    let mut seen = HashSet::new();
    for entry in &list.entries {
        let kind = if entry.kind == Kind::Episode {
            Kind::Series
        } else {
            entry.kind
        };
        for group in &entry.groups {
            if seen.insert((kind, *group)) {
                groups.entry(kind).or_default().push(*group);
            }
        }
    }
    for places in groups.values_mut() {
        places.sort_unstable();
    }
    groups
}

fn suggest(place: &Place) -> String {
    match place {
        Place::File(path) => path
            .file_stem()
            .map_or_default(|name| text::name(&name.to_string_lossy())),
        Place::Web(address) => address.host(),
        Place::Login(login) => login.server.host(),
    }
}

/// Reads what a person typed as the place of a list: a file, an address, or an address with a login in it.
pub(crate) fn place(typed: &str) -> Result<Place, String> {
    let typed = typed.trim();
    let path = PathBuf::from(typed);
    if path.is_absolute() {
        return Ok(Place::File(path));
    }
    let address = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("http://{typed}")
    };
    let address = Address::new(&address).map_err(|error| error.to_string())?;
    Ok(Login::from_address(&address).map_or(Place::Web(address), Place::Login))
}

/// What is said about a fault, with what helps.
pub(crate) fn explain(fault: Fault) -> String {
    fault.to_string()
}

#[cfg(test)]
pub(crate) mod tests;
