use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use hopdial_core::address::Address;
use hopdial_net::{Download, Net, Reach, Web};
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbaImage};

use crate::files::{Files, write};

/// Pixels of each side, for a tile on a screen with two pixels for each point.
const SIDE: u32 = 64;
const LARGEST: u64 = 4 * 1024 * 1024;
/// The most pixels of each side that are unpacked, and the most memory for that.
const LARGEST_SIDE: u32 = 4096;
const MOST_MEMORY: u64 = 80 * 1024 * 1024;
const AT_ONCE: usize = 4;
/// Someone who scrolls has left the ones that waited longer.
const MOST_WAITING: usize = 40;
const MOST_IN_MEMORY: usize = 400;
const MOST_ON_DISK: usize = 5_000;
const PATIENCE: Duration = Duration::from_secs(20);

struct Order {
    key: u64,
    path: PathBuf,
    what: Download,
}

enum Known {
    Asked,
    /// With the number of the drawing that used it last.
    There(egui::TextureHandle, u64),
    Nothing,
}

enum Outcome {
    There(RgbaImage),
    /// It is no picture, or it is not there.
    Nothing,
    /// A stream needed the connection, or it took too long. It can be asked for again.
    Later,
}

/// The pictures of channels and films. They are fetched when their line is seen, a few at a time, and kept small.
pub(crate) struct Pictures {
    net: Arc<Net>,
    files: Files,
    wake: Arc<dyn Fn() + Send + Sync>,
    known: HashMap<u64, Known>,
    waiting: Vec<Order>,
    busy: usize,
    drawing: u64,
    tell: Sender<(u64, Outcome)>,
    done: Receiver<(u64, Outcome)>,
}

/// The same in every version, because files are named with it.
fn key(source: u32, address: &str) -> u64 {
    source
        .to_le_bytes()
        .iter()
        .chain(address.as_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

impl Pictures {
    pub(crate) fn new(net: Arc<Net>, files: Files, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tell, done) = channel();
        files.keep_newest("picture-", MOST_ON_DISK);
        Self {
            net,
            files,
            wake,
            known: HashMap::new(),
            waiting: Vec::new(),
            busy: 0,
            drawing: 0,
            tell,
            done,
        }
    }

    /// The picture, when it is there. Otherwise it is fetched.
    pub(crate) fn get(
        &mut self,
        source: u32,
        address: &Address,
        reach: impl FnOnce() -> Reach,
    ) -> Option<(egui::TextureId, egui::Vec2)> {
        let key = key(source, address.reveal());
        match self.known.get_mut(&key) {
            Some(Known::There(texture, used)) => {
                *used = self.drawing;
                return Some((texture.id(), texture.resolution_vec2()));
            }
            Some(_) => return None,
            None => {}
        }
        self.known.insert(key, Known::Asked);
        self.waiting.push(Order {
            key,
            path: self
                .files
                .cached(&format!("{source}-picture-{key:016x}.png")),
            what: Download {
                address: address.clone(),
                headers: None,
                reach: reach(),
                largest: LARGEST,
                is_patient: true,
            },
        });
        if self.waiting.len() > MOST_WAITING {
            let left = self.waiting.remove(0);
            self.known.remove(&left.key);
        }
        None
    }

    /// Takes what came and fetches what is wanted. Called once for each drawing, after the lines were drawn.
    pub(crate) fn tick(&mut self, context: &egui::Context) {
        self.drawing += 1;
        while let Ok((key, outcome)) = self.done.try_recv() {
            self.busy -= 1;
            match outcome {
                Outcome::There(picture) => {
                    let size = [picture.width() as usize, picture.height() as usize];
                    let texture = context.load_texture(
                        "picture",
                        egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw()),
                        egui::TextureOptions::LINEAR,
                    );
                    self.known.insert(key, Known::There(texture, self.drawing));
                }
                Outcome::Nothing => {
                    self.known.insert(key, Known::Nothing);
                }
                Outcome::Later => {
                    self.known.remove(&key);
                }
            }
        }
        while self.busy < AT_ONCE
            && let Some(order) = self.waiting.pop()
        {
            self.busy += 1;
            self.fetch(order);
        }
        self.forget();
    }

    fn fetch(&self, order: Order) {
        let (web, tell, wake) = (self.net.web(), self.tell.clone(), Arc::clone(&self.wake));
        drop(self.net.spawn(async move {
            let Order { key, path, what } = order;
            let work = tokio::spawn(async move { bring(&web, &path, &what).await });
            let outcome = match tokio::time::timeout(PATIENCE, work).await {
                Ok(Ok(outcome)) => outcome,
                // A picture that breaks what unpacks it.
                Ok(Err(_)) => Outcome::Nothing,
                Err(_) => Outcome::Later,
            };
            let _ = tell.send((key, outcome));
            wake();
        }));
    }

    fn forget(&mut self) {
        let mut times: Vec<u64> = self
            .known
            .values()
            .filter_map(|known| match known {
                Known::There(_, used) => Some(*used),
                _ => None,
            })
            .collect();
        if times.len() > MOST_IN_MEMORY {
            let middle = times.len() / 2;
            let (_, &mut oldest, _) = times.select_nth_unstable(middle);
            self.known
                .retain(|_, known| !matches!(known, Known::There(_, used) if *used < oldest));
        }
    }
}

async fn bring(web: &Web, path: &Path, what: &Download) -> Outcome {
    if let Ok(bytes) = fs::read(path)
        && let Some(picture) = tokio::task::block_in_place(|| unpack(&bytes))
    {
        return Outcome::There(picture);
    }
    let mut bytes = Vec::new();
    match web.download(what, &mut bytes, |_| ()).await {
        Ok(_) => {}
        Err(hopdial_net::DownloadError::Displaced) => return Outcome::Later,
        Err(_) => return Outcome::Nothing,
    }
    let Some(picture) = tokio::task::block_in_place(|| unpack(&bytes)) else {
        return Outcome::Nothing;
    };
    let mut small = Cursor::new(Vec::new());
    if picture.write_to(&mut small, ImageFormat::Png).is_ok() {
        // Without it the picture is fetched again the next time.
        let _ = write(path, |file| {
            std::io::Write::write_all(file, small.get_ref())
        });
    }
    Outcome::There(picture)
}

/// Unpacks a picture of a stranger and makes it small.
fn unpack(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(LARGEST_SIDE);
    limits.max_image_height = Some(LARGEST_SIDE);
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    if picture.width() <= SIDE && picture.height() <= SIDE {
        return Some(picture.into_rgba8());
    }
    Some(DynamicImage::resize(&picture, SIDE, SIDE, FilterType::Triangle).into_rgba8())
}

#[cfg(test)]
impl Pictures {
    pub(crate) fn is_done(&self) -> bool {
        self.busy == 0 && self.waiting.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests;
