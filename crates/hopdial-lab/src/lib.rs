//! Providers that misbehave, on this machine. Only the tests use them.
//!
//! Every picture and sound is made here: a grey picture that turns white for a moment each second, with a beep at the
//! same time.

#![forbid(unsafe_code)]

mod server;
mod stream;

pub use server::{Behaviour, Lab};
pub use stream::{Stream, retime};

/// What the streams are made of. `media/make.sh` makes them.
pub mod media {
    /// Whole seconds in each of the streams.
    pub const SECONDS: u64 = 12;
    /// H.264 and MPEG sound, as most television has it.
    pub const LIVE: &[u8] = include_bytes!("../media/live.ts");
    /// The first one, locked with [`KEY`] and a start of 1, as HLS does it.
    pub const LOCKED: &[u8] = include_bytes!("../media/locked.ts");
    /// The key of [`LOCKED`].
    pub const KEY: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    /// The same with two half pictures in each picture.
    pub const INTERLACED: &[u8] = include_bytes!("../media/interlaced.ts");
    /// H.265 and AC-3.
    pub const HEVC: &[u8] = include_bytes!("../media/hevc.ts");
    /// A file with two sound tracks and subtitles.
    pub const FILM: &[u8] = include_bytes!("../media/film.mkv");
    /// The same five times over, a minute, with the subtitles in each part.
    pub const LONG_FILM: &[u8] = include_bytes!("../media/long.mkv");
}
