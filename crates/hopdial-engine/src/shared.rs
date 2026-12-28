#![expect(unsafe_code, reason = "maps a file into memory")]

//! The memory that the decoder draws pictures in and the program reads them from.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr::NonNull;

/// How many pictures there is room for. One is being read, one is being drawn, and one is free.
pub(crate) const SLOTS: usize = 3;
/// The most pixels of a picture. A window that is larger gets a smaller picture, which is drawn larger again.
pub(crate) const MOST_PIXELS: usize = 2_304_000;
const SLOT_BYTES: usize = MOST_PIXELS * 4;

/// Gives the size of the picture to draw for a window of this size: the same shape, and not more pixels than there is
/// room for.
pub(crate) fn fit(width: u32, height: u32) -> (u32, u32) {
    let (width, height) = (width.clamp(1, 16_384), height.clamp(1, 16_384));
    let pixels = u64::from(width) * u64::from(height);
    let most = MOST_PIXELS as u64;
    if pixels <= most {
        return (width, height);
    }
    #[expect(clippy::cast_precision_loss, reason = "a size in pixels")]
    let scale = (most as f64 / pixels as f64).sqrt();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "smaller than the size it came from"
    )]
    let scaled = |side: u32| ((f64::from(side) * scale) as u32).max(1);
    (scaled(width), scaled(height))
}

/// A file that two processes have in memory.
pub(crate) struct Shared {
    place: NonNull<u8>,
    _file: File,
}

// SAFETY: the memory lives as long as this, and nothing in it is a reference. Who reads it while the other side writes
// gets a torn picture and nothing worse, which the protocol around it avoids.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

impl Shared {
    /// Makes a new file for the owner alone, and maps it.
    pub(crate) fn create(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.set_len((SLOTS * SLOT_BYTES) as u64)?;
        Self::map(file)
    }

    /// Maps the file that the other side made.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        if file.metadata()?.len() != (SLOTS * SLOT_BYTES) as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Self::map(file)
    }

    fn map(file: File) -> io::Result<Self> {
        // SAFETY: a new mapping of a file of the right length. Nothing else is at this place, and the result is checked.
        let place = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                SLOTS * SLOT_BYTES,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if place == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let place = NonNull::new(place.cast()).ok_or_else(io::Error::last_os_error)?;
        Ok(Self { place, _file: file })
    }

    /// Lets `look` see a picture of this size in this place, as the other side wrote it. Gives nothing for a place or a
    /// size that does not exist.
    pub(crate) fn view<T>(
        &self,
        slot: usize,
        width: u32,
        height: u32,
        look: impl FnOnce(&[u8]) -> T,
    ) -> Option<T> {
        let length = Self::length(slot, width, height)?;
        // SAFETY: the picture lies inside the mapping, which lives as long as `self`.
        let bytes = unsafe {
            std::slice::from_raw_parts(self.place.as_ptr().add(slot * SLOT_BYTES), length)
        };
        Some(look(bytes))
    }

    /// Lets `fill` write a picture of this size into this place. Gives whether there is such a place.
    pub(crate) fn write(
        &self,
        slot: usize,
        width: u32,
        height: u32,
        fill: impl FnOnce(&mut [u8]),
    ) -> bool {
        let Some(length) = Self::length(slot, width, height) else {
            return false;
        };
        // SAFETY: the picture lies inside the mapping. Nobody reads this place while it is drawn: the program takes
        // only what was announced, and the slot is announced when this is done.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(self.place.as_ptr().add(slot * SLOT_BYTES), length)
        };
        fill(bytes);
        true
    }

    fn length(slot: usize, width: u32, height: u32) -> Option<usize> {
        let pixels = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
        if slot < SLOTS && pixels > 0 && pixels <= MOST_PIXELS {
            pixels.checked_mul(4)
        } else {
            None
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the mapping was made with this size and is not used after this.
        unsafe { libc::munmap(self.place.as_ptr().cast(), SLOTS * SLOT_BYTES) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("hopdial-shared-{name}-{}", std::process::id()))
    }

    #[test]
    fn two_sides_see_the_same_pictures() {
        let place = path("two");
        let first = Shared::create(&place).unwrap();
        let second = Shared::open(&place).unwrap();
        std::fs::remove_file(&place).unwrap();
        assert!(second.write(2, 4, 3, |bytes| bytes.fill(9)));
        assert_eq!(first.view(2, 4, 3, <[u8]>::to_vec).unwrap(), vec![9; 48]);
        assert_eq!(first.view(1, 4, 3, <[u8]>::to_vec).unwrap(), vec![0; 48]);
    }

    #[test]
    fn refuses_places_and_sizes_that_do_not_exist() {
        let place = path("sizes");
        let shared = Shared::create(&place).unwrap();
        std::fs::remove_file(&place).unwrap();
        let none = |slot, width, height| shared.view(slot, width, height, |_| ()).is_none();
        assert!(none(SLOTS, 1, 1));
        assert!(none(0, 0, 5));
        assert!(none(0, 2000, 2000));
        assert!(none(0, u32::MAX, u32::MAX));
        assert!(!shared.write(0, 3000, 3000, |_| {}));
    }

    #[test]
    fn does_not_make_a_file_that_is_there_and_does_not_map_a_wrong_one() {
        let place = path("there");
        std::fs::write(&place, [0; 10]).unwrap();
        assert!(Shared::create(&place).is_err());
        assert!(Shared::open(&place).is_err());
        std::fs::remove_file(&place).unwrap();
        assert!(Shared::open(&place).is_err());
    }

    #[test]
    fn fits_a_window_to_the_room() {
        assert_eq!(fit(800, 450), (800, 450));
        assert_eq!(fit(0, 0), (1, 1));
        let (width, height) = fit(5120, 2880);
        let most = u32::try_from(MOST_PIXELS).unwrap();
        assert!(width * height <= most, "{width} {height}");
        assert!(width * height > most * 9 / 10);
        assert_eq!(fit(100_000, 100_000).0, fit(16_384, 16_384).0);
        let (width, height) = fit(16_384, 1);
        assert_eq!((width, height), (16_384, 1));
    }
}
