//! What is remembered: sources, favourites, what was watched and where it stopped.

use std::collections::BTreeMap;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::address::Address;
use crate::login::Login;
use crate::playlist::{Kind, Playlist};
use crate::text;

/// The version of the file.
pub const VERSION: u32 = 1;
const MOST_RECENT: usize = 50;
const MOST_POSITIONS: usize = 2_000;
/// Less than this from the start or the end is not worth going back to, in seconds.
const EDGE: f64 = 60.0;

/// Where a list comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// A file on this machine.
    File(std::path::PathBuf),
    /// An address of the web.
    Web(Address),
    /// A login of the Xtream form.
    Login(Login),
}

/// A list that was added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Its number, which is never used again.
    pub number: u32,
    /// What the person calls it.
    pub name: String,
    /// Where it comes from.
    pub place: Place,
    /// A guide in place of the one the list names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<Address>,
    /// Minutes that its guide is off.
    #[serde(default)]
    pub shift: i16,
    /// Whether the first answer for the list came from the network at home. Not known before there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_home: Option<bool>,
}

/// One entry of one source. It stays the same when the provider changes the address.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Key {
    /// The number of the source, or 0 for a file that was opened.
    pub source: u32,
    /// What tells it apart in that source.
    pub entry: String,
}

/// Where something stopped.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    /// Seconds from the start.
    pub at: f64,
    /// How long it is, in seconds.
    pub of: f64,
    /// When that was, in seconds since 1970.
    pub when: i64,
}

/// Everything that is remembered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    version: u32,
    next: u32,
    /// The lists.
    pub sources: Vec<Source>,
    /// Favourites in the order of the person.
    pub favourites: Vec<Key>,
    /// What was watched, last first.
    pub recent: Vec<Key>,
    #[serde(with = "pairs")]
    positions: BTreeMap<Key, Position>,
    /// From 0 to 100.
    pub volume: u8,
    /// Whether the sound is off.
    pub is_muted: bool,
}

mod pairs {
    use super::{BTreeMap, Deserialize, Key, Position, Serialize};

    pub(super) fn serialize<S: serde::Serializer>(
        map: &BTreeMap<Key, Position>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        map.iter().collect::<Vec<_>>().serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<Key, Position>, D::Error> {
        Ok(Vec::<(Key, Position)>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: VERSION,
            next: 1,
            sources: Vec::new(),
            favourites: Vec::new(),
            recent: Vec::new(),
            positions: BTreeMap::new(),
            volume: 100,
            is_muted: false,
        }
    }
}

/// Why what is remembered cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StateError {
    /// A newer hopdial wrote it.
    #[error("Written by a newer version of hopdial")]
    Newer,
    /// It cannot be read.
    #[error("The file cannot be read")]
    Damaged,
}

impl State {
    /// Reads what was remembered.
    pub fn read(bytes: &[u8]) -> Result<Self, StateError> {
        #[derive(Deserialize)]
        struct Head {
            version: u32,
        }
        let head: Head = serde_json::from_slice(bytes).map_err(|_| StateError::Damaged)?;
        if head.version > VERSION {
            return Err(StateError::Newer);
        }
        let mut state: Self = serde_json::from_slice(bytes).map_err(|_| StateError::Damaged)?;
        state.volume = state.volume.min(100);
        let highest = state
            .sources
            .iter()
            .map(|source| source.number)
            .max()
            .unwrap_or(0);
        state.next = state.next.max(highest.saturating_add(1));
        Ok(state)
    }

    /// Writes it for [`State::read`].
    pub fn write(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec_pretty(self)
    }

    /// Adds a list and gives its number. A list that is there already is not added again.
    pub fn add(&mut self, name: &str, place: Place) -> u32 {
        if let Some(source) = self.sources.iter().find(|source| source.place == place) {
            return source.number;
        }
        let number = self.next;
        self.next += 1;
        self.sources.push(Source {
            number,
            name: text::name(name),
            place,
            guide: None,
            shift: 0,
            is_home: None,
        });
        number
    }

    /// Removes a list with everything that was remembered about it.
    pub fn remove(&mut self, number: u32) {
        self.sources.retain(|source| source.number != number);
        self.favourites.retain(|key| key.source != number);
        self.recent.retain(|key| key.source != number);
        self.positions.retain(|key, _| key.source != number);
    }

    /// Makes something a favourite, or no longer.
    pub fn toggle_favourite(&mut self, key: &Key) -> bool {
        if let Some(place) = self
            .favourites
            .iter()
            .position(|favourite| favourite == key)
        {
            self.favourites.remove(place);
            false
        } else {
            self.favourites.push(key.clone());
            true
        }
    }

    /// Puts something on top of what was watched.
    pub fn watched(&mut self, key: &Key) {
        self.recent.retain(|recent| recent != key);
        self.recent.insert(0, key.clone());
        self.recent.truncate(MOST_RECENT);
    }

    /// Remembers where something stopped. What has just begun or is nearly over starts from the beginning.
    pub fn stopped(&mut self, key: &Key, at: f64, of: f64, when: i64) {
        if !at.is_finite() || !of.is_finite() || at < EDGE || at > of - EDGE {
            self.positions.remove(key);
            return;
        }
        self.positions
            .insert(key.clone(), Position { at, of, when });
        if self.positions.len() > MOST_POSITIONS
            && let Some(oldest) = self
                .positions
                .iter()
                .min_by_key(|(_, position)| position.when)
                .map(|(key, _)| key.clone())
        {
            self.positions.remove(&oldest);
        }
    }

    /// Where something stopped.
    pub fn position(&self, key: &Key) -> Option<Position> {
        self.positions.get(key).copied()
    }
}

/// The keys of every entry of a list, in its order.
pub fn keys(source: u32, list: &Playlist) -> Vec<Key> {
    let mut seen: HashMap<String, u32> = HashMap::with_capacity(list.entries.len());
    list.entries
        .iter()
        .map(|entry| {
            let kind = match entry.kind {
                Kind::Live => 'l',
                Kind::Film => 'f',
                Kind::Episode => 'e',
                Kind::Series => 's',
            };
            let mut key = if entry.number > 0 {
                format!("{kind}{}", entry.number)
            } else {
                format!(
                    "{kind}:{}:{}",
                    text::fold(&entry.guide),
                    text::fold(&entry.name)
                )
            };
            let count = seen.entry(key.clone()).or_insert(0);
            *count += 1;
            if *count > 1 {
                key = format!("{key}:{count}");
            }
            Key { source, entry: key }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(entry: &str) -> Key {
        Key {
            source: 1,
            entry: entry.into(),
        }
    }

    fn filled() -> State {
        let mut state = State::default();
        let number = state.add(
            "Home\u{202e}",
            Place::Login(Login::new("tv.example", "u", &["p", "w"].join("/")).unwrap()),
        );
        assert_eq!((number, &*state.sources[0].name), (1, "Home"));
        state.toggle_favourite(&key("a"));
        state.watched(&key("a"));
        state.stopped(&key("a"), 600.0, 3600.0, 5);
        state
    }

    #[test]
    fn comes_back_as_it_was() {
        let state = filled();
        assert_eq!(State::read(&state.write().unwrap()).unwrap(), state);
        assert_eq!(State::read(b"{\"version\":1}").unwrap(), State::default());
        assert_eq!(State::read(b"{\"version\":2}"), Err(StateError::Newer));
        assert_eq!(State::read(b"{}"), Err(StateError::Damaged));
        assert_eq!(State::read(b""), Err(StateError::Damaged));
    }

    #[test]
    fn a_number_is_never_used_again() {
        let mut state = filled();
        state.remove(1);
        assert_eq!(state.add("Other", Place::File("/tv.m3u".into())), 2);
        assert!(
            state.favourites.is_empty()
                && state.recent.is_empty()
                && state.position(&key("a")).is_none()
        );
    }

    #[test]
    fn remembers_only_the_middle_of_a_film() {
        let mut state = filled();
        assert_eq!(state.position(&key("a")).unwrap().at, 600.0);
        state.stopped(&key("a"), 3590.0, 3600.0, 6);
        assert!(state.position(&key("a")).is_none());
        state.stopped(&key("a"), f64::NAN, 3600.0, 6);
        assert!(state.position(&key("a")).is_none());
        for number in 0..=MOST_POSITIONS {
            state.stopped(
                &key(&number.to_string()),
                600.0,
                3600.0,
                i64::try_from(number).unwrap(),
            );
        }
        assert!(state.position(&key("0")).is_none());
        assert!(state.position(&key("1")).is_some());
    }

    #[test]
    fn the_last_watched_is_on_top_once() {
        let mut state = State::default();
        for entry in ["a", "b", "a"] {
            state.watched(&key(entry));
        }
        assert_eq!(state.recent, [key("a"), key("b")]);
        assert!(state.toggle_favourite(&key("b")));
        assert!(!state.toggle_favourite(&key("b")));
    }

    #[test]
    fn a_key_survives_another_address() {
        let read = |address: &str| {
            let list = crate::playlist::parse(format!("#EXTINF:-1 tvg-id=\"One.nl\",One\n{address}\n#EXTINF:-1 tvg-id=\"One.nl\",One\n{address}\n").as_bytes(), None);
            keys(1, &list.unwrap())
        };
        assert_eq!(
            read("http://a.example/live/u/old/1.ts"),
            read("http://b.example/live/u/new/1.ts")
        );
        assert_eq!(read("http://a.example/1")[1].entry, "l:one.nl:one:2");
    }
}
