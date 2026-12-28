//! Channels, films and series, and the playlists (M3U) that name them.
//!
//! There is no standard for these lists. What is read here is what lists of providers hold in practice.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::address::{Address, AddressError};
use crate::text;

/// The most entries that are kept of one list.
pub const MOST_ENTRIES: usize = 500_000;
const LONGEST_LINE: usize = 64 * 1024;
pub(crate) const MOST_GROUPS: usize = 20_000;
const MOST_GUIDES: usize = 8;

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    /// Television or radio that goes on for ever.
    Live,
    /// Something with an end.
    Film,
    /// A part of a series.
    Episode,
    /// A series whose parts have to be asked for.
    Series,
}

/// How the past of a channel is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatchupKind {
    /// The source is a complete address with places for the time.
    Default,
    /// The source is put behind the address of the channel.
    Append,
    /// `utc` and `lutc` are put behind the address of the channel.
    Shift,
    /// The paths of a Flussonic server.
    Flussonic,
    /// The paths of a login in the Xtream form.
    Xtream,
}

/// The past of a channel.
#[derive(Clone, PartialEq, Eq)]
pub struct Catchup {
    /// How it is asked for.
    pub kind: CatchupKind,
    /// The template, when the kind has one.
    pub source: Box<str>,
    /// How many days it goes back.
    pub days: u16,
}

impl fmt::Debug for Catchup {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Catchup({:?}, {} days)", self.kind, self.days)
    }
}

/// One line of a list that can be played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name as it is shown.
    pub name: Box<str>,
    /// Where it plays. For a series this is the address that names its parts.
    pub address: Address,
    /// Places in [`Playlist::groups`].
    pub groups: Box<[u32]>,
    /// What it is.
    pub kind: Kind,
    /// The picture of the channel.
    pub logo: Option<Address>,
    /// Its name in the guide.
    pub guide: Box<str>,
    /// Minutes that the guide of this channel is off.
    pub shift: i16,
    /// Its past.
    pub catchup: Option<Box<Catchup>>,
    /// What the provider wants to be told.
    pub headers: Option<Arc<Headers>>,
    /// The number a provider gives it, for asking more about it.
    pub number: u64,
}

/// What a provider wants to be told with each request.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Headers {
    /// The name of the player.
    pub user_agent: Option<Box<str>>,
    /// The page it comes from.
    pub referrer: Option<Box<str>>,
}

impl fmt::Debug for Headers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Headers(agent: {}, referrer: {})",
            self.user_agent.is_some(),
            self.referrer.is_some()
        )
    }
}

/// A whole list.
#[derive(Debug, Clone, Default)]
pub struct Playlist {
    /// Every entry in the order of the list.
    pub entries: Vec<Entry>,
    /// The names of the groups in the order in which they first appear.
    pub groups: Vec<Box<str>>,
    /// Where the list says its guide is.
    pub guides: Vec<Address>,
    /// What was left out.
    pub skipped: Skipped,
}

/// Lines that were left out, so that they can be named.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Lines without an address that can be read.
    pub damaged: usize,
    /// Addresses of a kind that is not played, such as `udp` and `rtmp`.
    pub unsupported: usize,
    /// Entries beyond [`MOST_ENTRIES`].
    pub too_many: usize,
}

/// Why a file is no list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlaylistError {
    /// A page of the web, which is what an expired login often gives.
    #[error("A web page, not a playlist")]
    WebPage,
    /// Nothing in it can be played.
    #[error("No channels in it")]
    Empty,
    /// The playlist of one stream, and not a list of channels.
    #[error("One stream, not a list of channels")]
    Stream,
}

/// Collects entries and shares what they have in common.
#[derive(Debug, Default)]
pub struct Builder {
    list: Playlist,
    places: HashMap<Box<str>, u32>,
    headers: HashMap<Headers, Arc<Headers>>,
}

impl Builder {
    /// The place of a group, which is added when it is new.
    pub fn group(&mut self, name: &str) -> Option<u32> {
        let name = text::name(name);
        if name.is_empty() {
            return None;
        }
        if let Some(&place) = self.places.get(name.as_str()) {
            return Some(place);
        }
        if self.list.groups.len() >= MOST_GROUPS {
            return None;
        }
        let place = u32::try_from(self.list.groups.len()).ok()?;
        self.list.groups.push(name.as_str().into());
        self.places.insert(name.into(), place);
        Some(place)
    }

    fn share(&mut self, headers: Headers) -> Option<Arc<Headers>> {
        if headers == Headers::default() {
            return None;
        }
        let shared = self
            .headers
            .entry(headers.clone())
            .or_insert_with(|| Arc::new(headers));
        Some(Arc::clone(shared))
    }

    /// Adds an entry as long as there is room.
    pub fn push(&mut self, entry: Entry) {
        if self.list.entries.len() < MOST_ENTRIES {
            self.list.entries.push(entry);
        } else {
            self.list.skipped.too_many += 1;
        }
    }

    /// Counts a line that cannot be used.
    pub fn skip(&mut self, error: AddressError) {
        match error {
            AddressError::Scheme => self.list.skipped.unsupported += 1,
            AddressError::Malformed => self.list.skipped.damaged += 1,
        }
    }

    /// The list.
    pub fn finish(mut self) -> Playlist {
        self.list.entries.shrink_to_fit();
        self.list
    }
}

#[derive(Default)]
struct Pending {
    name: String,
    groups: Vec<u32>,
    logo: String,
    guide: String,
    guide_name: String,
    shift: Option<i16>,
    catchup: Option<String>,
    catchup_source: String,
    catchup_days: u16,
    headers: Headers,
    seconds: f64,
    described: bool,
}

/// Reads a list. `base` is where it came from, for addresses that are written relative to it.
pub fn parse(bytes: &[u8], base: Option<&Address>) -> Result<Playlist, PlaylistError> {
    let converted = text::without_mark(bytes);
    let bytes = converted.as_deref().unwrap_or(bytes);
    let start = &bytes[..bytes.len().min(512)];
    let start = String::from_utf8_lossy(start)
        .trim_start()
        .to_ascii_lowercase();
    if start.starts_with("<!doctype") || start.starts_with("<html") {
        return Err(PlaylistError::WebPage);
    }

    let mut builder = Builder::default();
    let mut pending = Pending::default();
    let mut everywhere = Attributes::default();
    for line in memchr_lines(bytes) {
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        if line.len() > LONGEST_LINE {
            builder.list.skipped.damaged += 1;
            pending = Pending::default();
            continue;
        }
        let line = text::decode(line);
        let Some(directive) = line.strip_prefix('#') else {
            let entry = std::mem::take(&mut pending);
            add(&mut builder, entry, &line, base, &everywhere);
            continue;
        };
        if let Some(rest) = after(directive, "EXTM3U") {
            let header = Attributes::read(rest).0;
            for key in ["url-tvg", "x-tvg-url", "tvg-url"] {
                for part in header.get(key).unwrap_or_default().split(',') {
                    if let Ok(address) =
                        base.map_or_else(|| Address::new(part), |base| base.join(part))
                        && !part.trim().is_empty()
                        && builder.list.guides.len() < MOST_GUIDES
                        && !builder.list.guides.contains(&address)
                    {
                        builder.list.guides.push(address);
                    }
                }
            }
            everywhere = header;
        } else if let Some(rest) = after(directive, "EXTINF:") {
            describe(&mut builder, &mut pending, rest);
        } else if let Some(rest) = after(directive, "EXTGRP:") {
            if pending.groups.is_empty() {
                pending.groups = groups(&mut builder, rest);
            }
        } else if let Some(rest) = after(directive, "EXTVLCOPT:") {
            if let Some((key, value)) = rest.split_once('=') {
                header(&mut pending.headers, key, value);
            }
        } else if after(directive, "EXT-X-TARGETDURATION").is_some()
            || after(directive, "EXT-X-STREAM-INF").is_some()
        {
            return Err(PlaylistError::Stream);
        }
    }
    let list = builder.finish();
    if list.entries.is_empty() && list.skipped.unsupported == 0 {
        return Err(PlaylistError::Empty);
    }
    Ok(list)
}

fn memchr_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    // Lists of old programs end their lines with a carriage return alone.
    let end = if memchr::memchr(b'\n', bytes).is_some() {
        b'\n'
    } else {
        b'\r'
    };
    let mut rest = Some(bytes);
    std::iter::from_fn(move || {
        let bytes = rest?;
        if let Some(place) = memchr::memchr(end, bytes) {
            rest = Some(&bytes[place + 1..]);
            Some(&bytes[..place])
        } else {
            rest = None;
            Some(bytes)
        }
    })
}

fn after<'line>(line: &'line str, name: &str) -> Option<&'line str> {
    let start = line.get(..name.len())?;
    start
        .eq_ignore_ascii_case(name)
        .then(|| &line[name.len()..])
}

/// `key="value"` in the order of the line. A few keys are looked for, so there is no map.
#[derive(Default)]
struct Attributes(Vec<(String, String)>);

impl Attributes {
    /// Reads attributes up to the first comma that is not in one of them. Gives what is behind the comma.
    fn read(line: &str) -> (Self, Option<&str>) {
        let mut found = Vec::new();
        let mut rest = line;
        loop {
            rest = rest.trim_start();
            if let Some(name) = rest.strip_prefix(',') {
                return (Self(found), Some(name));
            }
            let Some(end) = rest.find(['=', ',', ' ', '\t']) else {
                return (Self(found), None);
            };
            if !rest[end..].starts_with('=') {
                rest = &rest[end..];
                continue;
            }
            let key = rest[..end].to_ascii_lowercase();
            rest = &rest[end + 1..];
            let quote = rest
                .chars()
                .next()
                .filter(|first| matches!(first, '"' | '\u{201c}' | '\u{201d}'));
            let value = if let Some(quote) = quote {
                rest = &rest[quote.len_utf8()..];
                let end = closing(rest);
                let value = &rest[..end];
                rest = rest[end..].trim_start_matches(['"', '\u{201c}', '\u{201d}']);
                value
            } else {
                let end = rest.find([',', ' ', '\t']).unwrap_or(rest.len());
                let value = &rest[..end];
                rest = &rest[end..];
                value
            };
            if found.len() < 64 {
                found.push((key, value.to_owned()));
            }
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Where a value ends. A quote that was forgotten ends before the next attribute or the name.
fn closing(rest: &str) -> usize {
    let quote = rest.find(['"', '\u{201c}', '\u{201d}']);
    let Some(quote) = quote else {
        return rest.find(',').unwrap_or(rest.len());
    };
    if let Some(equals) = rest[..quote].rfind('=')
        && rest[equals + 1..quote].is_empty()
        && let Some(space) = rest[..equals].rfind(' ')
    {
        return space;
    }
    quote
}

fn describe(builder: &mut Builder, pending: &mut Pending, rest: &str) {
    let digits = rest.find([' ', '\t', ',']).unwrap_or(rest.len());
    let seconds = rest[..digits].trim().parse().unwrap_or(-1.0);
    let (attributes, name) = Attributes::read(&rest[digits..]);
    let get = |key| attributes.get(key).unwrap_or_default();
    let shown = text::name(name.unwrap_or_default());
    let known = std::mem::take(&mut pending.headers);
    *pending = Pending {
        name: if shown.is_empty() {
            text::name(get("tvg-name"))
        } else {
            shown
        },
        groups: groups(builder, get("group-title")),
        logo: get("tvg-logo").to_owned(),
        guide: text::name(get("tvg-id")),
        guide_name: text::name(get("tvg-name")),
        shift: attributes.get("tvg-shift").and_then(shift),
        catchup: attributes
            .get("catchup")
            .or_else(|| attributes.get("catchup-type"))
            .map(str::to_ascii_lowercase),
        catchup_source: get("catchup-source").to_owned(),
        catchup_days: attributes
            .get("catchup-days")
            .or_else(|| attributes.get("timeshift"))
            .or_else(|| attributes.get("tvg-rec"))
            .and_then(|days| days.trim().parse().ok())
            .unwrap_or(0),
        headers: known,
        seconds,
        described: true,
    };
    for key in ["user-agent", "http-user-agent", "http-referrer"] {
        if let Some(value) = attributes.get(key) {
            header(&mut pending.headers, key, value);
        }
    }
}

fn groups(builder: &mut Builder, names: &str) -> Vec<u32> {
    let mut found = Vec::new();
    for name in names.split(';').take(8) {
        if let Some(place) = builder.group(name)
            && !found.contains(&place)
        {
            found.push(place);
        }
    }
    found
}

/// Hours with a fraction, such as `+1.5`, in minutes.
fn shift(text: &str) -> Option<i16> {
    let hours: f32 = text.trim().parse().ok()?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the range is checked in the same line"
    )]
    (hours.abs() <= 24.0).then(|| (hours * 60.0).round() as i16)
}

fn header(headers: &mut Headers, key: &str, value: &str) {
    let value = text::line(value.trim_matches('"'), 1000);
    if value.is_empty() || !value.is_ascii() {
        return;
    }
    match key.trim().to_ascii_lowercase().as_str() {
        "http-user-agent" | "user-agent" => headers.user_agent = Some(value.into()),
        "http-referrer" | "http-referer" | "referer" | "referrer" => {
            headers.referrer = Some(value.into());
        }
        _ => {}
    }
}

fn add(
    builder: &mut Builder,
    mut pending: Pending,
    line: &str,
    base: Option<&Address>,
    everywhere: &Attributes,
) {
    // Behind a pipe stand headers in the form of a query.
    let (address, options) = line.split_once('|').unwrap_or((line, ""));
    for (key, value) in url::form_urlencoded::parse(options.as_bytes()) {
        header(&mut pending.headers, &key, &value);
    }
    let address = match base {
        Some(base) => base.join(address),
        None => Address::new(address),
    };
    let address = match address {
        Ok(address) => address,
        Err(error) => return builder.skip(error),
    };
    if pending.name.is_empty() {
        pending.name = last_part(&address);
    }
    let kind = kind(&address, &pending);
    let inherited = |key: &str| everywhere.get(key).unwrap_or_default();
    let catchup = pending
        .catchup
        .take()
        .unwrap_or_else(|| inherited("catchup").to_ascii_lowercase());
    if pending.catchup_source.is_empty() {
        inherited("catchup-source").clone_into(&mut pending.catchup_source);
    }
    if pending.catchup_days == 0 {
        pending.catchup_days = inherited("catchup-days").trim().parse().unwrap_or(0);
    }
    let shift = pending
        .shift
        .or_else(|| shift(inherited("tvg-shift")))
        .unwrap_or(0);
    let headers = builder.share(pending.headers);
    builder.push(Entry {
        logo: Address::new(&pending.logo).ok(),
        guide: if pending.guide.is_empty() {
            pending.guide_name
        } else {
            pending.guide
        }
        .into(),
        catchup: (kind == Kind::Live)
            .then(|| past(&catchup, pending.catchup_source, pending.catchup_days))
            .flatten()
            .map(Box::new),
        name: pending.name.into(),
        groups: pending.groups.into(),
        address,
        kind,
        shift,
        headers,
        number: 0,
    });
}

fn past(kind: &str, source: String, days: u16) -> Option<Catchup> {
    let kind = match kind {
        "default" if !source.is_empty() => CatchupKind::Default,
        "append" if !source.is_empty() => CatchupKind::Append,
        "shift" | "archive" | "timeshift" => CatchupKind::Shift,
        "flussonic" | "flussonic-ts" | "flussonic-hls" | "fs" => CatchupKind::Flussonic,
        "xc" | "xtream" => CatchupKind::Xtream,
        "" if !source.is_empty() && days > 0 => CatchupKind::Default,
        _ => return None,
    };
    Some(Catchup {
        kind,
        source: source.into(),
        days: if days == 0 { 7 } else { days.min(60) },
    })
}

/// What an entry is called that has no name: the file in its address, when that is a video or a number. Anything else
/// in an address can be a name, a password or a token, so it is left alone.
fn last_part(address: &Address) -> String {
    let part = address.segments().pop().unwrap_or_default();
    let stem = part.rsplit_once('.').map_or("", |(stem, _)| stem);
    let is_file = !address.reveal().contains(['?', '@'])
        && (VIDEO.contains(&address.extension().as_str())
            || (!stem.is_empty() && stem.bytes().all(|byte| byte.is_ascii_digit())));
    if !is_file {
        return address.host();
    }
    let part = percent_encoding::percent_decode_str(&part)
        .decode_utf8_lossy()
        .into_owned();
    let name = part
        .rsplit_once('.')
        .map_or(part.as_str(), |(name, _)| name);
    let name = text::name(name);
    if name.is_empty() {
        address.host()
    } else {
        name
    }
}

const VIDEO: [&str; 12] = [
    "mp4", "mkv", "avi", "mov", "m4v", "wmv", "flv", "webm", "mpg", "mpeg", "ogv", "divx",
];

fn kind(address: &Address, pending: &Pending) -> Kind {
    let path = address.segments();
    let has = |part: &str| {
        path.iter()
            .rev()
            .skip(1)
            .any(|segment| segment.eq_ignore_ascii_case(part))
    };
    let file = VIDEO.contains(&address.extension().as_str());
    if has("series") || (file && is_episode(&pending.name)) {
        Kind::Episode
    } else if has("movie") || file || (pending.described && pending.seconds > 0.0) {
        Kind::Film
    } else {
        Kind::Live
    }
}

/// Whether a name holds something like `S01E02`.
pub fn is_episode(name: &str) -> bool {
    episode(name).is_some()
}

/// The name of the series, the season and the part in a name such as `The Lamp S01 E02`.
pub fn episode(name: &str) -> Option<(&str, u32, u32)> {
    let bytes = name.as_bytes();
    let number = |from: usize| {
        let digits = bytes[from..]
            .iter()
            .take(4)
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        (digits > 0).then(|| {
            (
                from + digits,
                name[from..from + digits].parse().unwrap_or(0),
            )
        })
    };
    for start in 0..bytes.len() {
        if !bytes[start].eq_ignore_ascii_case(&b's')
            || (start > 0 && bytes[start - 1].is_ascii_alphanumeric())
        {
            continue;
        }
        let Some((mut next, season)) = number(start + 1) else {
            continue;
        };
        while bytes
            .get(next)
            .is_some_and(|byte| matches!(byte, b' ' | b'.' | b'_' | b'-'))
        {
            next += 1;
        }
        if bytes
            .get(next)
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&b'e'))
            && let Some((_, part)) = number(next + 1)
        {
            let series = name[..start].trim_end_matches([' ', '-', '.', '_', ':', '(', '[']);
            return Some((series, season, part));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn read(text: &str) -> Playlist {
        parse(text.as_bytes(), None).unwrap()
    }

    #[test]
    fn reads_what_a_provider_sends() {
        let list = read(concat!(
            "#EXTM3U url-tvg=\"http://a.example/guide.xml.gz,http://b.example/2.xml\"\r\n",
            "#EXTINF:-1 tvg-id=\"One.nl\" tvg-name=\"One\" tvg-logo=\"http://a.example/1.png\" ",
            "group-title=\"News, and more;Dutch\" tvg-shift=\"-1.5\",One, the first\r\n",
            "#EXTVLCOPT:http-user-agent=Player/1\r\n",
            "http://a.example/live/u/p/1.ts\r\n",
            "#EXTINF:5400,A Film (2020)\r\nhttp://a.example/movie/u/p/2.mkv\r\n",
            "#EXTINF:-1,The Lamp S01 E02\r\nhttp://a.example/series/u/p/3.mp4|Referer=http%3A%2F%2Fc.example&User-Agent=X\r\n",
        ));
        assert_eq!(list.guides.len(), 2);
        assert_eq!(list.groups, ["News, and more".into(), "Dutch".into()]);
        let one = &list.entries[0];
        assert_eq!(
            (&*one.name, &*one.guide, one.shift, one.kind),
            ("One, the first", "One.nl", -90, Kind::Live)
        );
        assert_eq!(*one.groups, [0, 1]);
        assert_eq!(
            one.headers.as_ref().unwrap().user_agent.as_deref(),
            Some("Player/1")
        );
        assert_eq!(list.entries[1].kind, Kind::Film);
        assert_eq!(list.entries[2].kind, Kind::Episode);
        assert_eq!(
            list.entries[2]
                .headers
                .as_ref()
                .unwrap()
                .referrer
                .as_deref(),
            Some("http://c.example")
        );
        assert_eq!(
            list.entries[2].address.reveal(),
            "http://a.example/series/u/p/3.mp4"
        );
        assert_eq!(list.skipped, Skipped::default());
    }

    #[test]
    fn a_login_in_a_text_of_the_list_never_shows() {
        let list = read(concat!(
            "#EXTM3U\n",
            "#EXTINF:-1 tvg-id=\"http://USER:SECRET@h.example/x\" tvg-name=\"http://h.example/live/USER/SECRET/9.ts\" ",
            "group-title=\"http://h.example/get.php?username=USER&password=SECRET\" ",
            "catchup=\"default\" catchup-source=\"http://h.example/a?password=SECRET&utc={utc}\",http://USER:SECRET@h.example/live/1.ts\n",
            "#EXTVLCOPT:http-referrer=http://r.example/?token=SECRET\n",
            "http://h.example/live/USER/SECRET/1.ts\n",
            "#EXTINF:-1,see USER:SECRET@h.example or h.example/get.php?username=USER&password=SECRET\n",
            "http://h.example/live/USER/SECRET/2.ts\n",
            "#EXTINF:-1\nhttp://h.example/play/SECRET\n",
            "#EXTINF:-1\nhttp://h.example/USER/SECRET.m3u8\n",
            "#EXTINF:-1\nhttp://USER:SECRET@h.example/\n",
            "#EXTINF:-1\nhttp://h.example/live/USER/SECRET/3.ts?token=SECRET\n",
        ));
        let mut shown = format!("{list:?}");
        for entry in &list.entries {
            shown.push_str(&entry.name);
            shown.push_str(&entry.guide);
        }
        for group in &list.groups {
            shown.push_str(group);
        }
        assert!(list.entries.len() >= 6);
        assert!(!shown.contains("SECRET"), "{shown}");
        assert!(!shown.contains("USER"), "{shown}");
    }

    #[test]
    fn a_forgotten_quote_does_not_eat_the_name() {
        let list = read(
            "#EXTINF:-1 tvg-id=\"one tvg-logo=\"http://a.example/1.png\" group-title=\"G\",Name\nhttp://a.example/1\n",
        );
        assert_eq!(&*list.entries[0].name, "Name");
        assert_eq!(&*list.entries[0].guide, "one");
        let list = read("#EXTINF:-1 group-title=\"G,Name\nhttp://a.example/1\n");
        assert_eq!((&*list.entries[0].name, &*list.groups[0]), ("Name", "G"));
        let list =
            read("#EXTINF:-1 group-title=\u{201c}G\u{201d} tvg-id=x,Name\nhttp://a.example/1\n");
        assert_eq!((&*list.entries[0].name, &*list.groups[0]), ("Name", "G"));
    }

    #[test]
    fn a_wrong_encoding_is_read_line_by_line() {
        let list = parse(b"#EXTM3U\n#EXTINF:-1,Arte \xe9\nhttp://a.example/1\n#EXTINF:-1,Arte \xc3\xa9\nhttp://a.example/2\n", None).unwrap();
        assert_eq!(list.entries[0].name, list.entries[1].name);
    }

    #[test]
    fn names_what_it_left_out() {
        let list = read(
            "#EXTINF:-1,A\nudp://@239.0.0.1:1234\n#EXTINF:-1,B\n:::\n#EXTINF:-1,C\nhttp://a.example/1\n",
        );
        assert_eq!(
            list.skipped,
            Skipped {
                damaged: 1,
                unsupported: 1,
                too_many: 0
            }
        );
        assert_eq!(&*list.entries[0].name, "C");
        assert_eq!(
            read("#EXTINF:-1,A\nudp://@239.0.0.1:1234\n").entries.len(),
            0
        );
    }

    #[test]
    fn says_what_is_not_a_list() {
        let error = |text: &str| parse(text.as_bytes(), None).unwrap_err();
        assert_eq!(error("\n <!DOCTYPE html><html>"), PlaylistError::WebPage);
        assert_eq!(error(""), PlaylistError::Empty);
        assert_eq!(error("#EXTM3U\n"), PlaylistError::Empty);
        assert_eq!(
            error("#EXTM3U\n#EXT-X-TARGETDURATION:6\n1.ts"),
            PlaylistError::Stream
        );
    }

    #[test]
    fn relative_lines_belong_to_the_list() {
        let base = Address::new("http://a.example/lists/tv.m3u").unwrap();
        let list = parse(
            b"#EXTINF:-1,A\nstream/1.ts\n#EXTINF:-1,B\nfile:///etc/passwd\n",
            Some(&base),
        )
        .unwrap();
        assert_eq!(
            list.entries[0].address.reveal(),
            "http://a.example/lists/stream/1.ts"
        );
        assert_eq!(list.skipped.unsupported, 1);
    }

    #[test]
    fn reads_the_past_of_a_channel() {
        let list = read(concat!(
            "#EXTM3U catchup=\"shift\" catchup-days=\"3\"\n#EXTINF:-1,A\nhttp://a.example/1\n",
            "#EXTINF:-1 catchup=\"append\" catchup-source=\"?utc={utc}\" catchup-days=\"400\",B\nhttp://a.example/2\n",
        ));
        let first = list.entries[0].catchup.as_ref().unwrap();
        assert_eq!((&first.kind, first.days), (&CatchupKind::Shift, 3));
        let second = list.entries[1].catchup.as_ref().unwrap();
        assert_eq!(
            (&second.kind, &*second.source, second.days),
            (&CatchupKind::Append, "?utc={utc}", 60)
        );
    }

    #[test]
    fn finds_parts_of_series() {
        assert_eq!(
            episode("The Lamp - S01E02 - Light"),
            Some(("The Lamp", 1, 2))
        );
        assert_eq!(episode("The Lamp s1.e12"), Some(("The Lamp", 1, 12)));
        assert_eq!(episode("Class5E2"), None);
        assert_eq!(episode("S"), None);
        assert_eq!(episode("Ünïcödé S02E03"), Some(("Ünïcödé", 2, 3)));
    }

    proptest! {
        #[test]
        fn never_fails_on_anything(bytes in proptest::collection::vec(any::<u8>(), 0..2000)) {
            let _ = parse(&bytes, None);
        }

        #[test]
        fn never_fails_on_broken_lines(parts in proptest::collection::vec(
            prop::sample::select(vec!["#EXTINF:", "-1", " ", ",", "\"", "=", "tvg-id", "group-title", "\n", "\r", "é", "\u{201c}",
                "http://a.example/", "|", "#EXTM3U", "S01E", "9", ";"]), 0..60)) {
            if let Ok(list) = parse(parts.concat().as_bytes(), None) {
                for entry in &list.entries {
                    prop_assert!(!entry.name.is_empty());
                    prop_assert!(entry.groups.iter().all(|&place| (place as usize) < list.groups.len()));
                }
            }
        }
    }
}
