//! Measures the budgets of docs/architecture.md with made up lists and guides.

use std::fmt::Write as _;
use std::hint::black_box;
use std::io::{self, BufReader, Cursor, Read, Write};
use std::time::Instant;

use hopdial_core::guide::{Guide, GuideWriter, Wanted};
use hopdial_core::playlist::{self, Playlist};
use hopdial_core::search::Index;
use hopdial_core::state::keys;
use hopdial_core::{text, xmltv};

const CHANNELS: usize = 50_000;
const ROUNDS: usize = 9;

fn list() -> String {
    let words = [
        "Sport",
        "News",
        "Kids",
        "Music",
        "Cinema",
        "Nature",
        "World",
        "Télé",
        "Канал",
        "قناة",
    ];
    let mut list = String::from("#EXTM3U url-tvg=\"http://tv.example/guide.xml.gz\"\n");
    for number in 0..CHANNELS {
        let word = words[number % words.len()];
        _ = write!(
            list,
            "#EXTINF:-1 tvg-id=\"channel{number}.xx\" tvg-name=\"{word} {number}\" tvg-logo=\"http://tv.example/logo/{number}.png\" group-title=\"Group {}\",XX: {word} {number} HD\nhttp://tv.example:8080/live/some-user/some-password/{number}.ts\n",
            number % 300
        );
    }
    list
}

/// A guide that is made while it is read.
struct Made {
    number: usize,
    size: usize,
    piece: Cursor<Vec<u8>>,
}

impl Read for Made {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.piece.read(into)?;
            if count > 0 || self.size == 0 {
                self.size = self.size.saturating_sub(count);
                return Ok(count);
            }
            let mut piece = String::with_capacity(70_000);
            for _ in 0..100 {
                let (channel, hour) = (self.number % 1_000, self.number / 1_000);
                _ = write!(
                    piece,
                    "  <programme start=\"202612{:02}{:02}0000 +0100\" stop=\"202612{:02}{:02}5500 +0100\" channel=\"channel{channel}.xx\">\n    <title lang=\"xx\">A programme of the evening {hour}</title>\n    <desc lang=\"xx\">{}</desc>\n    <category>Series</category>\n  </programme>\n",
                    1 + hour / 24 % 28,
                    hour % 24,
                    1 + hour / 24 % 28,
                    hour % 24,
                    "Somebody comes home &amp; finds that nothing is where it was. ".repeat(5)
                );
                self.number += 1;
            }
            self.piece = Cursor::new(piece.into_bytes());
        }
    }
}

#[expect(clippy::cast_precision_loss, reason = "small numbers")]
fn megabytes(bytes: usize) -> f64 {
    bytes as f64 / 1e6
}

fn measure<T>(out: &mut impl Write, what: &str, mut work: impl FnMut() -> T) -> io::Result<()> {
    let mut times: Vec<f64> = (0..ROUNDS)
        .map(|_| {
            let start = Instant::now();
            black_box(work());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    writeln!(
        out,
        "{what}: median {:.2} ms, from {:.2} to {:.2}",
        times[ROUNDS / 2],
        times[0],
        times[ROUNDS - 1]
    )
}

fn main() -> io::Result<()> {
    let mut out = io::stdout().lock();
    let text = list();
    let read = || playlist::parse(text.as_bytes(), None).unwrap_or_default();
    let list: Playlist = read();
    writeln!(
        out,
        "{} channels, {:.1} MB",
        list.entries.len(),
        megabytes(text.len())
    )?;
    measure(&mut out, "read the list", read)?;
    measure(&mut out, "make its keys", || keys(1, &list))?;
    let index = || Index::new(list.entries.iter().map(|entry| &*entry.name));
    measure(&mut out, "make it searchable", index)?;
    let index = index();
    for typed in ["s", "news", "news 499", "канал 7", "nothing at all"] {
        measure(
            &mut out,
            &format!("search for {typed:?}, {} found", index.find(typed).len()),
            || index.find(typed),
        )?;
    }

    let wanted = Wanted {
        guides: list
            .entries
            .iter()
            .map(|entry| text::fold(&entry.guide))
            .collect(),
        names: std::collections::HashSet::default(),
        from: 0,
        until: i64::from(u32::MAX),
    };
    let start = Instant::now();
    let source = Made {
        number: 0,
        size: 300_000_000,
        piece: Cursor::default(),
    };
    let mut writer = GuideWriter::new(store(), &wanted)?;
    let report = xmltv::read(BufReader::with_capacity(256 * 1024, source), |item| {
        writer.take(item)
    })
    .map_err(io::Error::other)?;
    let file = writer.finish()?;
    writeln!(
        out,
        "read a guide of 300 MB with {} programmes: {:.2} s",
        report.programmes,
        start.elapsed().as_secs_f64()
    )?;
    let mut guide = Guide::open(file).map_err(io::Error::other)?;
    let channel = guide.find("channel7.xx", "").unwrap_or_default();
    measure(&mut out, "now and next", || {
        guide.at(channel, 1_797_000_000)
    })?;
    Ok(())
}

/// The guide is kept in memory here, so that the disk is not measured.
fn store() -> Cursor<Vec<u8>> {
    Cursor::new(Vec::new())
}
