//! Tells whether pictures of a screen show the made up film, wherever the window is: a large part of them has to be
//! its grey. The film is white for a moment each second, so half of the pictures are enough. Ends with 1 otherwise.

use std::io::{self, Write as _};
use std::process::ExitCode;

/// The part of a screen that the film takes at least, in percent.
const LEAST: usize = 8;

fn is_grey(pixel: image::Rgb<u8>) -> bool {
    pixel.0.iter().all(|part| (112..=144).contains(part))
        && pixel
            .0
            .iter()
            .max()
            .zip(pixel.0.iter().min())
            .is_some_and(|(most, least)| most - least <= 6)
}

fn main() -> io::Result<ExitCode> {
    let mut out = io::stdout().lock();
    let (mut seen, mut count) = (0, 0);
    for path in std::env::args().skip(1) {
        let picture = image::open(&path).map_err(io::Error::other)?.into_rgb8();
        let grey = picture.pixels().filter(|pixel| is_grey(**pixel)).count();
        let part = grey * 100 / picture.pixels().len().max(1);
        count += 1;
        seen += usize::from(part >= LEAST);
        writeln!(out, "{path}: {part} percent of the film")?;
    }
    Ok(if count > 0 && seen * 2 >= count {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
