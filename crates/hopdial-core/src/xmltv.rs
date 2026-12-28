//! Programme guides in the XMLTV form, read as a stream.
//!
//! Guides of hundreds of megabytes are normal, and so are a raw `&`, a wrong encoding and an end that is missing.
//! What is complete is kept, and what is lost is counted.

use std::io::{self, BufRead, Read};

use jiff::civil;
use jiff::tz::Offset;

use crate::text;

/// The most that is read of one guide after unpacking, in bytes.
pub const LARGEST: u64 = 4 * 1024 * 1024 * 1024;
const LONGEST_PIECE: usize = 64 * 1024;
const LONGEST_TEXT: usize = 2_000;

/// A programme as the guide has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Programme {
    /// The channel in the words of the guide.
    pub channel: String,
    /// Seconds since 1970.
    pub start: i64,
    /// Seconds since 1970, when the guide says it.
    pub stop: Option<i64>,
    /// The title.
    pub title: String,
    /// The title of this part.
    pub part: String,
    /// What it is about.
    pub description: String,
}

/// Something that a guide holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A channel with its names.
    Channel(String, Vec<String>),
    /// A programme.
    Programme(Programme),
}

/// What became of a guide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    /// Programmes that were read.
    pub programmes: u64,
    /// Programmes without a time, a channel or a title that can be read.
    pub damaged: u64,
    /// Whether the guide stopped before its end.
    pub is_cut_off: bool,
}

/// Why a guide could not be read.
#[derive(Debug, thiserror::Error)]
pub enum GuideError {
    /// It is something else.
    #[error("Not a programme guide")]
    NotAGuide,
    /// It is larger than [`LARGEST`].
    #[error("The guide is too large")]
    TooLarge,
    /// It could not be stored or loaded.
    #[error("The guide cannot be stored: {0}")]
    Storage(#[from] io::Error),
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    None,
    Name,
    Title,
    Part,
    Description,
}

/// Reads a guide and hands over each item. A source that breaks off gives what came before it.
pub fn read(
    source: impl BufRead,
    take: impl FnMut(Item) -> io::Result<()>,
) -> Result<Report, GuideError> {
    read_at_most(source, LARGEST, take)
}

fn read_at_most(
    source: impl BufRead,
    largest: u64,
    take: impl FnMut(Item) -> io::Result<()>,
) -> Result<Report, GuideError> {
    let mut source = source.take(largest);
    let mut piece = Vec::new();
    let mut reader = Reader {
        take,
        report: Report::default(),
        is_guide: false,
        is_closed: false,
        channel: None,
        programme: None,
        field: Field::None,
        collected: String::new(),
    };
    while !reader.is_closed
        && let Some(tag) = next_piece(&mut source, &mut piece)
    {
        let (words, tag) = (&piece[..tag.start - 1], &piece[tag]);
        reader.words(words);
        if let Some(literal) = tag.strip_prefix(b"![CDATA[") {
            reader.literal(literal.strip_suffix(b"]]").unwrap_or(literal));
        } else if let Some(name) = tag.strip_prefix(b"/") {
            reader.close(name.trim_ascii())?;
        } else {
            reader.open(tag)?;
        }
    }
    if source.limit() == 0 {
        return Err(GuideError::TooLarge);
    }
    if !reader.is_guide {
        return Err(GuideError::NotAGuide);
    }
    reader.report.damaged += u64::from(reader.programme.is_some());
    reader.report.is_cut_off = !reader.is_closed;
    Ok(reader.report)
}

/// What is known at one place in a guide.
struct Reader<F> {
    take: F,
    report: Report,
    is_guide: bool,
    is_closed: bool,
    channel: Option<(String, Vec<String>)>,
    /// With whether its time and its channel could be read.
    programme: Option<(Programme, bool)>,
    field: Field,
    collected: String,
}

impl<F: FnMut(Item) -> io::Result<()>> Reader<F> {
    fn words(&mut self, words: &[u8]) {
        if self.field != Field::None {
            push_limited(&mut self.collected, &unescape(&text::decode(words)));
        }
    }

    fn literal(&mut self, words: &[u8]) {
        if self.field != Field::None {
            push_limited(&mut self.collected, &text::decode(words));
        }
    }

    fn close(&mut self, name: &[u8]) -> io::Result<()> {
        match name {
            b"tv" => self.is_closed = true,
            b"channel" => {
                if let Some((id, names)) = self.channel.take() {
                    (self.take)(Item::Channel(id, names))?;
                }
            }
            b"programme" => match self.programme.take() {
                Some((programme, true)) if !programme.title.is_empty() => {
                    self.report.programmes += 1;
                    (self.take)(Item::Programme(programme))?;
                }
                Some(_) => self.report.damaged += 1,
                None => {}
            },
            b"display-name" | b"title" | b"sub-title" | b"desc" => self.keep(),
            _ => return Ok(()),
        }
        self.field = Field::None;
        Ok(())
    }

    /// Puts what was collected where it belongs.
    fn keep(&mut self) {
        match (self.field, &mut self.programme, &mut self.channel) {
            (Field::Name, _, Some((_, names))) if names.len() < 16 => {
                names.push(text::name(&self.collected));
            }
            (Field::Title, Some((programme, _)), _) => {
                programme.title = text::name(&self.collected);
            }
            (Field::Part, Some((programme, _)), _) => programme.part = text::name(&self.collected),
            (Field::Description, Some((programme, _)), _) => {
                programme.description = text::shown(&self.collected, LONGEST_TEXT);
            }
            _ => {}
        }
    }

    fn open(&mut self, tag: &[u8]) -> io::Result<()> {
        let is_empty = tag.ends_with(b"/");
        let end = tag
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || *byte == b'/')
            .unwrap_or(tag.len());
        // Of several titles in several languages the first one counts.
        let lacks = |field: fn(&Programme) -> &String| {
            self.programme
                .as_ref()
                .is_some_and(|(programme, _)| field(programme).is_empty())
        };
        let next = match &tag[..end] {
            b"tv" => Field::None,
            b"channel" => {
                let id = attribute(tag, b"id").map_or_default(|id| text::name(&id));
                self.channel = (!id.is_empty()).then(|| (id, Vec::new()));
                if is_empty && let Some((id, names)) = self.channel.take() {
                    (self.take)(Item::Channel(id, names))?;
                }
                Field::None
            }
            b"programme" => {
                self.begin(tag);
                Field::None
            }
            b"display-name" if self.channel.is_some() => Field::Name,
            b"title" if lacks(|programme| &programme.title) => Field::Title,
            b"sub-title" if lacks(|programme| &programme.part) => Field::Part,
            b"desc" if lacks(|programme| &programme.description) => Field::Description,
            _ => return Ok(()),
        };
        self.is_guide |= matches!(&tag[..end], b"tv" | b"channel" | b"programme");
        self.field = if is_empty { Field::None } else { next };
        self.collected.clear();
        Ok(())
    }

    fn begin(&mut self, tag: &[u8]) {
        if self.programme.is_some() {
            self.report.damaged += 1;
        }
        let start = attribute(tag, b"start").and_then(|start| time(&start));
        let channel = attribute(tag, b"channel").map_or_default(|id| text::name(&id));
        let is_sound = start.is_some() && !channel.is_empty();
        let programme = Programme {
            channel,
            start: start.unwrap_or_default(),
            stop: attribute(tag, b"stop").and_then(|stop| time(&stop)),
            ..Programme::default()
        };
        self.programme = Some((programme, is_sound));
    }
}

/// What is known of the piece that is being read, so that a tag full of brackets is not read again at every one.
#[derive(Default)]
struct Seen {
    bang: Option<usize>,
    lt: Option<usize>,
    quotes: usize,
    counted: usize,
}

impl Seen {
    /// Takes in what was added to the piece from `before` on.
    fn scan(&mut self, piece: &[u8], before: usize) {
        if self.bang.is_none() {
            let from = before.saturating_sub(1);
            self.bang = memchr::memmem::find(&piece[from..], b"<!").map(|place| from + place);
        }
        if let Some(place) = memchr::memrchr(b'<', &piece[before..]) {
            self.lt = Some(before + place);
            self.counted = before + place;
            self.quotes = 0;
        }
        if self.lt.is_some() {
            self.quotes += memchr::memchr_iter(b'"', &piece[self.counted..]).count();
            self.counted = piece.len();
        }
    }

    /// Where the tag at the end of a piece starts. What looks like one inside of a comment or literal text is none.
    fn start(&self, piece: &[u8]) -> Option<usize> {
        match self.bang {
            Some(first)
                if piece[first..].starts_with(b"<![CDATA[")
                    || piece[first..].starts_with(b"<!--") =>
            {
                Some(first)
            }
            _ => self.lt,
        }
    }
}

/// Reads up to the end of the next tag. Gives where in `piece` the tag is, without its brackets, so it never starts at 0.
fn next_piece(source: &mut impl BufRead, piece: &mut Vec<u8>) -> Option<std::ops::Range<usize>> {
    loop {
        piece.clear();
        let mut seen = Seen::default();
        loop {
            let room = (2 * LONGEST_PIECE).saturating_sub(piece.len());
            if room == 0 {
                break;
            }
            let before = piece.len();
            // A source that breaks off is an end like any other.
            let count = source
                .by_ref()
                .take(room as u64)
                .read_until(b'>', piece)
                .unwrap_or(0);
            if count == 0 {
                return None;
            }
            seen.scan(piece, before);
            if piece.last() != Some(&b'>') {
                continue;
            }
            let Some(start) = seen.start(piece) else {
                continue;
            };
            let tag = &piece[start..];
            let is_whole = if tag.starts_with(b"<![CDATA[") {
                tag.ends_with(b"]]>")
            } else if tag.starts_with(b"<!--") {
                tag.len() >= 7 && tag.ends_with(b"-->")
            } else {
                tag.len() > LONGEST_PIECE || seen.quotes.is_multiple_of(2)
            };
            if is_whole {
                return Some(start + 1..piece.len() - 1);
            }
        }
    }
}

fn push_limited(collected: &mut String, words: &str) {
    if collected.len() < 4 * LONGEST_TEXT {
        collected.push_str(words);
    }
}

fn unescape(words: &str) -> String {
    let mut result = String::with_capacity(words.len());
    let mut rest = words;
    while let Some(start) = rest.find('&') {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = rest
            .char_indices()
            .take(10)
            .find(|(_, character)| *character == ';')
            .and_then(|(end, _)| {
                let character = match &rest[1..end] {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => ' ',
                    other => {
                        let digits = other.strip_prefix('#')?;
                        let number = match digits.strip_prefix(['x', 'X']) {
                            Some(digits) => u32::from_str_radix(digits, 16).ok()?,
                            None => digits.parse().ok()?,
                        };
                        char::from_u32(number)?
                    }
                };
                Some((end, character))
            });
        if let Some((end, character)) = known {
            result.push(character);
            rest = &rest[end + 1..];
        } else {
            result.push('&');
            rest = &rest[1..];
        }
    }
    result.push_str(rest);
    result
}

fn attribute(tag: &[u8], name: &[u8]) -> Option<String> {
    let mut rest = tag;
    loop {
        let equals = memchr::memchr(b'=', rest)?;
        let key = rest[..equals].trim_ascii_end();
        let start = key
            .iter()
            .rposition(u8::is_ascii_whitespace)
            .map_or(0, |place| place + 1);
        let key = &key[start..];
        rest = rest[equals + 1..].trim_ascii_start();
        let quote = *rest.first()?;
        if !matches!(quote, b'"' | b'\'') {
            continue;
        }
        let end = memchr::memchr(quote, &rest[1..])?;
        if key == name {
            return Some(unescape(&text::decode(&rest[1..=end])));
        }
        rest = &rest[end + 2..];
    }
}

/// Reads a time such as `20261225183000 +0100`. The end may be missing, and without a zone it is UTC, as the form says.
pub fn time(words: &str) -> Option<i64> {
    let words = words.trim();
    let digits = words.bytes().take_while(u8::is_ascii_digit).count();
    let (written, zone) = words.split_at(digits);
    if digits < 8 {
        return None;
    }
    let part = |from: usize, length: usize| {
        written
            .get(from..from + length)
            .map_or(Some(0), |part| part.parse::<i8>().ok())
    };
    let moment = civil::DateTime::new(
        written.get(..4)?.parse().ok()?,
        part(4, 2)?,
        part(6, 2)?,
        part(8, 2)?,
        part(10, 2)?,
        // A second that is added to a day does not matter to a guide.
        part(12, 2)?.min(59),
        0,
    )
    .ok()?;
    let offset = Offset::from_seconds(zone_seconds(zone.trim())?).ok()?;
    offset
        .to_timestamp(moment)
        .ok()
        .map(jiff::Timestamp::as_second)
}

fn zone_seconds(zone: &str) -> Option<i32> {
    let sign = match zone.as_bytes().first() {
        None => return Some(0),
        Some(b'+') => 1,
        Some(b'-') => -1,
        Some(_) => {
            return Some(match zone.to_ascii_uppercase().as_str() {
                "BST" | "CET" | "WEST" | "MEZ" => 3600,
                "CEST" | "EET" | "MESZ" => 7200,
                "EEST" | "MSK" => 10_800,
                "EDT" | "AST" => -14_400,
                "EST" | "CDT" => -18_000,
                "CST" | "MDT" => -21_600,
                "PST" => -28_800,
                "MST" | "PDT" => -25_200,
                _ => 0,
            });
        }
    };
    let digits: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 2 {
        return None;
    }
    let hours: i32 = digits.get(..2)?.parse().ok()?;
    let minutes: i32 = digits
        .get(2..4)
        .map_or(Some(0), |minutes| minutes.parse().ok())?;
    (hours <= 14 && minutes < 60).then_some(sign * (hours * 3600 + minutes * 60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn all(guide: &[u8]) -> (Vec<Item>, Report) {
        let mut items = Vec::new();
        let report = read(guide, |item| {
            items.push(item);
            Ok(())
        });
        (items, report.unwrap())
    }

    #[test]
    fn reads_channels_and_programmes() {
        let (items, report) = all(br#"<?xml version="1.0"?><!DOCTYPE tv SYSTEM "xmltv.dtd">
            <tv><!-- a > b <title>no</title> --><channel id="one.nl"><display-name lang="nl">One &amp; All</display-name><display-name>1</display-name></channel>
            <programme start="20261225183000 +0100" stop="20261225190000 +0100" channel="one.nl">
            <title lang="nl">News & weather</title><title>Second</title><sub-title>Part &#x41;</sub-title>
            <desc><![CDATA[1 < 2 > 1]]></desc><category>x</category></programme></tv>"#);
        assert_eq!(
            items[0],
            Item::Channel("one.nl".into(), vec!["One & All".into(), "1".into()])
        );
        assert_eq!(
            items[1],
            Item::Programme(Programme {
                channel: "one.nl".into(),
                start: 1_798_219_800,
                stop: Some(1_798_221_600),
                title: "News & weather".into(),
                part: "Part A".into(),
                description: "1 < 2 > 1".into(),
            })
        );
        assert_eq!(
            report,
            Report {
                programmes: 1,
                damaged: 0,
                is_cut_off: false
            }
        );
    }

    #[test]
    fn a_login_in_a_guide_never_shows() {
        let (items, _) = all(br#"<tv><channel id="http://USER:SECRET@h.example/x"><display-name>http://h.example/live/USER/SECRET/1.ts</display-name></channel>
            <programme start="20261225183000" channel="a"><title>Go to http://USER:SECRET@h.example/?password=SECRET</title>
            <sub-title>h.example/get.php?username=USER&amp;password=SECRET</sub-title>
            <desc>Log in at https://h.example/live/USER/SECRET/1.ts now</desc></programme></tv>"#);
        let shown = format!("{items:?}");
        assert!(
            !shown.contains("SECRET") && !shown.contains("USER"),
            "{shown}"
        );
    }

    #[test]
    fn a_guide_of_endless_size_is_refused() {
        let head = io::Cursor::new(b"<tv><channel id='a'/>".to_vec());
        let source = io::BufReader::new(head.chain(io::repeat(b' ').take(1 << 20)));
        assert!(matches!(
            read_at_most(source, 1 << 16, |_| Ok(())),
            Err(GuideError::TooLarge)
        ));
    }

    #[test]
    fn keeps_what_is_whole() {
        let (items, report) = all(b"<tv><programme start='20261225' channel='a'><title>A</title></programme><programme start='x' channel='a'><title>B</title></programme><programme start='20261225' channel='a'><title>C");
        assert_eq!(items.len(), 1);
        assert_eq!(
            report,
            Report {
                programmes: 1,
                damaged: 2,
                is_cut_off: true
            }
        );
    }

    #[test]
    fn refuses_other_things() {
        let refuse = |text: &str| read(text.as_bytes(), |_| Ok(())).unwrap_err();
        assert!(matches!(
            refuse("<html><title>Login</title></html>"),
            GuideError::NotAGuide
        ));
        assert!(matches!(refuse(""), GuideError::NotAGuide));
    }

    #[test]
    fn a_text_without_end_takes_no_memory() {
        let source = io::BufReader::new(io::repeat(b'a').take(50_000_000));
        let start =
            io::Cursor::new(b"<tv><programme start='20261225' channel='a'><title>".to_vec());
        let report = read(io::BufReader::new(start.chain(source)), |_| Ok(())).unwrap();
        assert!(report.is_cut_off);
    }

    #[test]
    fn reads_times() {
        assert_eq!(time("20261225183000 +0100"), Some(1_798_219_800));
        assert_eq!(time("20261225173000"), Some(1_798_219_800));
        assert_eq!(time("202612251730"), Some(1_798_219_800));
        assert_eq!(time("20261225183000 CET"), Some(1_798_219_800));
        assert_eq!(time("20261225183000+01:00"), Some(1_798_219_800));
        assert_eq!(time("20261225123000 -0500"), Some(1_798_219_800));
        assert_eq!(time("20261325183000"), None);
        assert_eq!(time("20261225183000 +9900"), None);
        assert_eq!(time("2026"), None);
        assert_eq!(time("é"), None);
    }

    proptest! {
        #[test]
        fn never_fails_on_anything(parts in proptest::collection::vec(prop::sample::select(vec![
            "<tv>", "</tv>", "<programme start=\"20261225\" channel=\"a\">", "</programme>", "<title>", "</title>", "<", ">", "\"", "&", "&#", ";",
            "<![CDATA[", "]]>", "<!--", "-->", "/", "é", "<channel id='", "'", "=", "start", " "]), 0..60)) {
            let _ = read(parts.concat().as_bytes(), |_| Ok(()));
        }

        #[test]
        fn never_fails_on_a_time(words in "[0-9]{0,16}.{0,8}") {
            let _ = time(&words);
        }
    }
}
