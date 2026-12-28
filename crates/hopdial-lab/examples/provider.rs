//! A provider for the live tests. Says its address and ends when it is killed.
//!
//! `/film.mkv` is a film of a minute with two sound tracks and subtitles. `/live/1.ts` plays for ever, `/live/2.ts` breaks off every 20 seconds, and `/tv.m3u` names both and as many more as
//! the first argument says.

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::time::Duration;

use hopdial_lab::{Behaviour, Lab, media};

fn main() -> io::Result<()> {
    let more: usize = std::env::args()
        .nth(1)
        .and_then(|count| count.parse().ok())
        .unwrap_or(0);
    let lab = Lab::new();
    lab.plays(media::LIVE, media::SECONDS);
    lab.allow(1, Duration::ZERO);
    lab.stream("/live/1.ts", Behaviour::Fine);
    lab.stream("/live/2.ts", Behaviour::Cut(20.0));
    let mut list = String::from("#EXTM3U\n");
    for number in 1..=more + 2 {
        let _ = write!(
            list,
            "#EXTINF:-1 group-title=\"Group {}\",Channel {number}\n/live/{number}.ts\n",
            number % 100
        );
    }
    lab.file("/tv.m3u", list.into_bytes());
    lab.file("/film.mkv", media::LONG_FILM.to_vec());
    let mut out = io::stdout().lock();
    writeln!(out, "{}", lab.address(""))?;
    out.flush()?;
    loop {
        std::thread::sleep(Duration::from_secs(10));
        let (peak, refused) = lab.counted();
        writeln!(
            out,
            "asked {}, at once {peak}, refused {refused}",
            lab.asked().len()
        )?;
        out.flush()?;
    }
}
