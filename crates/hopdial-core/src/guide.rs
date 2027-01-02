//! The guide as it is kept: an index in memory and the texts in a file.
//!
//! A guide of a million programmes takes 24 MB of memory this way. The file is a cache: whatever is wrong with it, it
//! is made again from the source.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek, SeekFrom, Write};

use crate::text;
use crate::xmltv::{GuideError, Item, Programme};

const MAGIC: &[u8; 8] = b"HOPGUID1";
const RECORD: usize = 24;
const MOST_PROGRAMMES: usize = 5_000_000;
const MOST_CHANNELS: usize = 200_000;
/// A programme without an end lasts at most this long, in seconds.
const LONGEST_GUESS: u32 = 6 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Record {
    start: u32,
    stop: u32,
    place: u64,
    title: u16,
    part: u16,
    description: u16,
}

/// Which programmes are worth keeping.
#[derive(Debug, Default)]
pub struct Wanted {
    /// Names in the guide, folded.
    pub guides: HashSet<String>,
    /// Names of channels as [`plain_name`] gives them.
    pub names: HashSet<String>,
    /// The first and the last second.
    pub from: i64,
    /// The last second.
    pub until: i64,
}

/// The name of a channel without what says only how it is sent. Numbers, regions and `+1` stay.
pub fn plain_name(name: &str) -> String {
    let folded = text::fold(name);
    let mut result = String::with_capacity(folded.len());
    for word in folded.split(|character: char| !character.is_alphanumeric() && character != '+') {
        let is_quality = matches!(
            word,
            "hd" | "fhd"
                | "uhd"
                | "sd"
                | "4k"
                | "8k"
                | "hevc"
                | "h264"
                | "h265"
                | "x265"
                | "raw"
                | "1080p"
                | "1080i"
                | "720p"
                | "2160p"
                | "50fps"
                | "60fps"
        );
        if !is_quality {
            result.push_str(word);
        }
    }
    result
}

/// Collects programmes and writes them.
pub struct GuideWriter<'wanted, W> {
    out: W,
    place: u64,
    wanted: &'wanted Wanted,
    channels: Vec<Channel>,
    places: HashMap<String, Option<u32>>,
    count: usize,
    /// The most programmes that are kept.
    most: usize,
}

#[derive(Debug, Default)]
struct Channel {
    id: String,
    names: Vec<String>,
    records: Vec<Record>,
}

impl<'wanted, W: Write + Seek> GuideWriter<'wanted, W> {
    /// Starts a guide.
    pub fn new(mut out: W, wanted: &'wanted Wanted) -> io::Result<Self> {
        out.write_all(MAGIC)?;
        out.write_all(&0_u64.to_le_bytes())?;
        Ok(Self {
            out,
            place: 16,
            wanted,
            channels: Vec::new(),
            places: HashMap::new(),
            count: 0,
            most: MOST_PROGRAMMES,
        })
    }

    /// The channel with this name, or `None` when nobody asked for it.
    fn channel(&mut self, id: &str, names: &[String]) -> Option<u32> {
        let key = text::fold(id);
        if let Some(&place) = self.places.get(&key)
            && (place.is_some() || names.is_empty())
        {
            return place;
        }
        let is_wanted = self.wanted.guides.contains(&key)
            || self.wanted.names.contains(&plain_name(id))
            || names
                .iter()
                .any(|name| self.wanted.names.contains(&plain_name(name)));
        let place = (is_wanted && self.channels.len() < MOST_CHANNELS)
            .then(|| u32::try_from(self.channels.len()).ok())
            .flatten();
        if place.is_some() {
            self.channels.push(Channel {
                id: key.clone(),
                names: names.iter().map(|name| plain_name(name)).collect(),
                records: Vec::new(),
            });
        }
        if self.places.len() < MOST_CHANNELS {
            self.places.insert(key, place);
        }
        place
    }

    /// Adds an item of a guide when it is wanted.
    pub fn take(&mut self, item: Item) -> io::Result<()> {
        match item {
            Item::Channel(id, names) => {
                self.channel(&id, &names);
            }
            Item::Programme(programme) => self.programme(&programme)?,
        }
        Ok(())
    }

    fn programme(&mut self, programme: &Programme) -> io::Result<()> {
        let is_in_time = programme.stop.unwrap_or(programme.start) >= self.wanted.from
            && programme.start <= self.wanted.until;
        if !is_in_time || self.count >= self.most {
            return Ok(());
        }
        let (Ok(start), Some(channel)) = (
            u32::try_from(programme.start),
            self.channel(&programme.channel, &[]),
        ) else {
            return Ok(());
        };
        let mut length = |words: &str| -> io::Result<u16> {
            let words = &words[..words.floor_char_boundary(usize::from(u16::MAX))];
            self.out.write_all(words.as_bytes())?;
            Ok(u16::try_from(words.len()).unwrap_or(u16::MAX))
        };
        let (title, part, description) = (
            length(&programme.title)?,
            length(&programme.part)?,
            length(&programme.description)?,
        );
        self.channels[channel as usize].records.push(Record {
            start,
            stop: programme
                .stop
                .and_then(|stop| u32::try_from(stop).ok())
                .filter(|stop| *stop > start)
                .unwrap_or(0),
            place: self.place,
            title,
            part,
            description,
        });
        self.place += u64::from(title) + u64::from(part) + u64::from(description);
        self.count += 1;
        Ok(())
    }

    /// Writes the index and gives back the file.
    pub fn finish(mut self) -> io::Result<W> {
        let place = self.place;
        let channels = std::mem::take(&mut self.channels);
        let mut index = Vec::new();
        index.extend(size(channels.len()).to_le_bytes());
        for mut channel in channels {
            tidy(&mut channel.records);
            word(&mut index, &channel.id);
            index.extend(size(channel.names.len()).to_le_bytes());
            for name in &channel.names {
                word(&mut index, name);
            }
            index.extend(size(channel.records.len()).to_le_bytes());
            for record in &channel.records {
                index.extend(record.start.to_le_bytes());
                index.extend(record.stop.to_le_bytes());
                index.extend(record.place.to_le_bytes());
                index.extend(record.title.to_le_bytes());
                index.extend(record.part.to_le_bytes());
                index.extend(record.description.to_le_bytes());
                index.extend([0; 2]);
            }
        }
        self.out.write_all(&index)?;
        self.out.seek(SeekFrom::Start(8))?;
        self.out.write_all(&place.to_le_bytes())?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// Puts programmes in order, drops doubles, and ends each one where the next begins.
fn tidy(records: &mut Vec<Record>) {
    records.sort_by_key(|record| record.start);
    records.dedup_by_key(|record| record.start);
    for place in 0..records.len() {
        let next = records.get(place + 1).map(|next| next.start);
        let record = &mut records[place];
        if record.stop == 0 {
            record.stop = record.start.saturating_add(LONGEST_GUESS);
        }
        if let Some(next) = next {
            record.stop = record.stop.min(next);
        }
    }
}

fn size(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

fn word(index: &mut Vec<u8>, word: &str) {
    let word = &word[..word.floor_char_boundary(1000)];
    index.extend(size(word.len()).to_le_bytes());
    index.extend(word.as_bytes());
}

/// A programme that is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// Seconds since 1970.
    pub start: i64,
    /// Seconds since 1970.
    pub stop: i64,
    /// The title.
    pub title: String,
    /// The title of this part.
    pub part: String,
    /// What it is about.
    pub description: String,
}

/// A guide that can be asked.
pub struct Guide<R> {
    file: R,
    channels: Vec<Vec<Record>>,
    ids: HashMap<String, u32>,
    names: HashMap<String, u32>,
}

struct Index<'bytes>(&'bytes [u8]);

impl<'bytes> Index<'bytes> {
    fn take(&mut self, count: usize) -> io::Result<&'bytes [u8]> {
        let (head, rest) = self
            .0
            .split_at_checked(count)
            .ok_or(io::ErrorKind::InvalidData)?;
        self.0 = rest;
        Ok(head)
    }

    fn number<const COUNT: usize>(&mut self) -> io::Result<[u8; COUNT]> {
        Ok(self
            .take(COUNT)?
            .first_chunk()
            .copied()
            .unwrap_or([0; COUNT]))
    }

    fn count(&mut self) -> io::Result<usize> {
        Ok(u32::from_le_bytes(self.number()?) as usize)
    }

    fn word(&mut self) -> io::Result<String> {
        let length = self.count()?;
        String::from_utf8(self.take(length)?.to_vec())
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }
}

impl<R: Read + Seek> Guide<R> {
    /// Loads the index of a guide.
    pub fn open(mut file: R) -> Result<Self, GuideError> {
        file.seek(SeekFrom::Start(0))?;
        let mut head = [0; 16];
        file.read_exact(&mut head)?;
        let place = u64::from_le_bytes(head[8..].first_chunk().copied().unwrap_or_default());
        if &head[..8] != MAGIC || place < 16 {
            return Err(io::Error::from(io::ErrorKind::InvalidData).into());
        }
        file.seek(SeekFrom::Start(place))?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(512 * 1024 * 1024)
            .read_to_end(&mut bytes)?;
        let mut index = Index(&bytes);
        let mut guide = Self {
            file,
            channels: Vec::new(),
            ids: HashMap::new(),
            names: HashMap::new(),
        };
        for channel in 0..index.count()? {
            let channel = size(channel);
            guide.ids.insert(index.word()?, channel);
            for _ in 0..index.count()? {
                let name = index.word()?;
                if !name.is_empty() {
                    guide.names.entry(name).or_insert(channel);
                }
            }
            let count = index.count()?;
            let mut records = Index(
                index.take(
                    count
                        .checked_mul(RECORD)
                        .ok_or(io::ErrorKind::InvalidData)
                        .map_err(io::Error::from)?,
                )?,
            );
            let mut kept = Vec::with_capacity(count);
            for _ in 0..count {
                let record = Record {
                    start: u32::from_le_bytes(records.number()?),
                    stop: u32::from_le_bytes(records.number()?),
                    place: u64::from_le_bytes(records.number()?),
                    title: u16::from_le_bytes(records.number()?),
                    part: u16::from_le_bytes(records.number()?),
                    description: u16::from_le_bytes(records.number()?),
                };
                records.take(2)?;
                kept.push(record);
            }
            guide.channels.push(kept);
        }
        Ok(guide)
    }

    /// The channel of the guide for an entry of a list: by its name in the guide, or else by a name that is the same.
    pub fn find(&self, guide: &str, name: &str) -> Option<u32> {
        self.ids
            .get(&text::fold(guide))
            .or_else(|| self.names.get(&plain_name(name)))
            .or_else(|| self.names.get(&plain_name(guide)))
            .copied()
            .filter(|channel| !self.channels[*channel as usize].is_empty())
    }

    /// How many programmes there are.
    pub fn len(&self) -> usize {
        self.channels.iter().map(Vec::len).sum()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn records(&self, channel: u32) -> &[Record] {
        self.channels
            .get(channel as usize)
            .map_or(&[], Vec::as_slice)
    }

    /// The programme at a moment, and the one after it.
    pub fn at(&mut self, channel: u32, moment: i64) -> io::Result<(Option<Shown>, Option<Shown>)> {
        let records = self.records(channel);
        let after = records.partition_point(|record| i64::from(record.start) <= moment);
        let now = after
            .checked_sub(1)
            .map(|place| records[place])
            .filter(|record| i64::from(record.stop) > moment);
        let next = records.get(after).copied();
        Ok((
            now.map(|record| self.show(record)).transpose()?,
            next.map(|record| self.show(record)).transpose()?,
        ))
    }

    /// Every programme that is on between two moments.
    pub fn between(&mut self, channel: u32, from: i64, until: i64) -> io::Result<Vec<Shown>> {
        let found: Vec<Record> = self
            .records(channel)
            .iter()
            .filter(|record| i64::from(record.stop) > from && i64::from(record.start) < until)
            .copied()
            .collect();
        found.into_iter().map(|record| self.show(record)).collect()
    }

    fn show(&mut self, record: Record) -> io::Result<Shown> {
        let (title, part, description) = (
            usize::from(record.title),
            usize::from(record.part),
            usize::from(record.description),
        );
        let mut words = vec![0; title + part + description];
        self.file.seek(SeekFrom::Start(record.place))?;
        self.file.read_exact(&mut words)?;
        Ok(Shown {
            start: i64::from(record.start),
            stop: i64::from(record.stop),
            title: text::name(&text::decode(&words[..title])),
            part: text::name(&text::decode(&words[title..title + part])),
            description: text::shown(&text::decode(&words[title + part..]), 2_000),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::io::Cursor;

    fn programme(channel: &str, start: i64, stop: Option<i64>, title: &str) -> Item {
        Item::Programme(Programme {
            channel: channel.into(),
            start,
            stop,
            title: title.into(),
            ..Programme::default()
        })
    }

    fn made(items: Vec<Item>) -> Vec<u8> {
        let wanted = Wanted {
            guides: ["one.nl".to_owned()].into(),
            names: [plain_name("BBC One HD")].into(),
            from: 1_000,
            until: 90_000,
        };
        let mut writer = GuideWriter::new(Cursor::new(Vec::new()), &wanted).unwrap();
        for item in items {
            writer.take(item).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn keeps_no_more_programmes_than_the_most() {
        let wanted = Wanted {
            guides: ["one".to_owned()].into(),
            names: [].into(),
            from: 0,
            until: 90_000,
        };
        let mut writer = GuideWriter::new(Cursor::new(Vec::new()), &wanted).unwrap();
        assert_eq!(writer.most, 5_000_000);
        writer.most = 3;
        for start in 1..10 {
            writer
                .take(programme("one", start * 100, None, "Again"))
                .unwrap();
        }
        let guide = Guide::open(Cursor::new(writer.finish().unwrap().into_inner())).unwrap();
        assert_eq!(guide.len(), 3);
    }

    #[test]
    fn answers_now_and_next() {
        let bytes = made(vec![
            programme("One.nl", 7_000, Some(8_000), "Third"),
            programme("ONE.nl", 2_000, Some(5_000), "First"),
            programme("one.nl", 4_000, None, "Second"),
            programme("one.nl", 4_000, None, "Double"),
            programme("one.nl", 100, Some(200), "Too old"),
            programme("other", 2_000, None, "Nobody asked"),
            Item::Channel("bbc1".into(), vec!["BBC One".into()]),
            programme("bbc1", 2_000, None, "Tea"),
        ]);
        let mut guide = Guide::open(Cursor::new(bytes)).unwrap();
        assert_eq!(guide.len(), 4);
        let one = guide.find("one.NL", "").unwrap();
        let titles = |(now, next): (Option<Shown>, Option<Shown>)| {
            (now.map(|now| now.title), next.map(|next| next.title))
        };
        assert_eq!(
            titles(guide.at(one, 3_999).unwrap()),
            (Some("First".into()), Some("Second".into()))
        );
        assert_eq!(
            titles(guide.at(one, 4_000).unwrap()),
            (Some("Second".into()), Some("Third".into()))
        );
        assert_eq!(
            titles(guide.at(one, 1_999).unwrap()),
            (None, Some("First".into()))
        );
        assert_eq!(titles(guide.at(one, 8_000).unwrap()), (None, None));
        assert_eq!(guide.between(one, 4_500, 7_001).unwrap().len(), 2);
        let tea = guide.find("", "bbc one FHD").unwrap();
        assert_eq!(
            titles(guide.at(tea, 2_000 + 6 * 3600 - 1).unwrap()).0,
            Some("Tea".into())
        );
        assert_eq!(guide.find("", "BBC One Wales"), None);
    }

    #[test]
    fn never_takes_one_channel_for_another() {
        for (one, other) in [
            ("RTL 4", "RTL 5"),
            ("BBC One", "BBC One Wales"),
            ("RTL 4", "RTL 4 +1"),
            ("Canal+", "Canal"),
        ] {
            assert_ne!(plain_name(one), plain_name(other));
        }
        assert_eq!(plain_name("RTL 4 HD"), plain_name("rtl4"));
        assert_eq!(plain_name("NPO 1 | FHD"), plain_name("NPO 1"));
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let whole = made(vec![programme("one.nl", 2_000, None, "First")]);
        assert!(Guide::open(Cursor::new(&whole)).is_ok());
        for length in 0..whole.len() {
            assert!(
                Guide::open(Cursor::new(&whole[..length])).is_err(),
                "{length}"
            );
        }
    }

    proptest! {
        #[test]
        fn a_changed_file_never_brings_it_down(place in 0_usize..200, value: u8) {
            let mut bytes = made(vec![programme("one.nl", 2_000, None, "First"), programme("one.nl", 3_000, None, "Second")]);
            let place = place % bytes.len();
            bytes[place] = value;
            if let Ok(mut guide) = Guide::open(Cursor::new(bytes)) {
                let _ = guide.at(0, 2_500);
            }
        }
    }
}
