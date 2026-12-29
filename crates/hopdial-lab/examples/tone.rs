//! Measures a part of a picture of a screen. Arguments: the file, then the left, top, right and bottom of the part in
//! percent. Says the mean brightness (0 to 255) and how many pixels are almost black.

use std::io::{self, Write as _};

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, left, top, right, bottom] = args.as_slice() else {
        return Err(io::Error::other("usage: tone file left top right bottom"));
    };
    let part = |text: &String| text.parse::<u32>().map_err(io::Error::other);
    let (left, top, right, bottom) = (part(left)?, part(top)?, part(right)?, part(bottom)?);
    let picture = image::open(path).map_err(io::Error::other)?.into_rgb8();
    let (width, height) = picture.dimensions();
    let (mut sum, mut count, mut dark, mut light) = (0_u64, 0_u64, 0_u64, 0_u64);
    for y in height * top / 100..height * bottom / 100 {
        for x in width * left / 100..width * right / 100 {
            let pixel = picture.get_pixel(x, y).0;
            sum += pixel.iter().map(|part| u64::from(*part)).sum::<u64>() / 3;
            count += 1;
            dark += u64::from(pixel.iter().all(|part| *part < 40));
            light += u64::from(pixel.iter().all(|part| *part > 150));
        }
    }
    writeln!(io::stdout().lock(), "{} {dark} {light}", sum / count.max(1))
}
