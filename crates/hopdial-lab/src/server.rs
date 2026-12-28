use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::stream::Stream;

/// What a provider does with one of its streams.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behaviour {
    /// Sends for ever, at the speed of the stream.
    Fine,
    /// Hangs up after this many seconds.
    Cut(f64),
    /// Sends nothing more after this many seconds, and does not hang up.
    Silent(f64),
    /// Answers with this number.
    Status(u16),
    /// Sends a page of the web with a good number.
    Page,
    /// Sends nothing with a good number.
    Empty,
    /// Leads to another address.
    Redirect(&'static str),
    /// Takes the request and never answers.
    Hang,
    /// Answers with a head that promises much, and then sends nothing.
    Stall,
    /// Sends one byte every so many milliseconds for ever, after a good head.
    Trickle(u64),
    /// Sends bytes without end as fast as they are taken, after a good head without a length.
    Endless,
    /// Answers with a head that has this many bytes of headers.
    Headers(usize),
    /// Sends the start of a playlist, and then a byte every so many milliseconds for ever.
    PlaylistTrickle(u64),
}

struct Shared {
    streams: Mutex<Vec<(String, Behaviour)>>,
    files: Mutex<Vec<(String, Arc<[u8]>)>>,
    packed: Mutex<Vec<String>>,
    /// How many bytes of a file are sent before the connection breaks.
    breaks: AtomicUsize,
    media: Mutex<Option<(&'static [u8], u64)>>,
    limit: AtomicUsize,
    linger: Mutex<Duration>,
    open: AtomicUsize,
    peak: AtomicUsize,
    refused: AtomicUsize,
    asked: Mutex<Vec<String>>,
    stop: AtomicBool,
    start: Instant,
}

/// A provider on this machine.
pub struct Lab {
    shared: Arc<Shared>,
    address: SocketAddr,
}

impl Default for Lab {
    fn default() -> Self {
        Self::new()
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Lab {
    /// Starts a provider that has nothing yet and allows as many connections as anybody wants.
    pub fn new() -> Self {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("this machine has a free port");
        let address = listener.local_addr().expect("a bound port has an address");
        let shared = Arc::new(Shared {
            streams: Mutex::default(),
            files: Mutex::default(),
            packed: Mutex::default(),
            breaks: AtomicUsize::new(usize::MAX),
            media: Mutex::default(),
            limit: AtomicUsize::new(usize::MAX),
            linger: Mutex::default(),
            open: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            refused: AtomicUsize::new(0),
            asked: Mutex::default(),
            stop: AtomicBool::new(false),
            start: Instant::now(),
        });
        let serving = Arc::clone(&shared);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if serving.stop.load(Ordering::Relaxed) {
                    return;
                }
                let shared = Arc::clone(&serving);
                thread::spawn(move || {
                    let _ = shared.serve(stream);
                });
            }
        });
        Self { shared, address }
    }

    /// The address of a path.
    pub fn address(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    /// The stream that every channel sends: whole seconds of it.
    pub fn plays(&self, bytes: &'static [u8], seconds: u64) {
        *lock(&self.shared.media) = Some((bytes, seconds));
    }

    /// Adds a channel, or changes what it does.
    pub fn stream(&self, path: &str, behaviour: Behaviour) {
        let mut streams = lock(&self.shared.streams);
        streams.retain(|(known, _)| known != path);
        streams.push((path.to_owned(), behaviour));
    }

    /// Adds a file.
    pub fn file(&self, path: &str, bytes: impl Into<Arc<[u8]>>) {
        let mut files = lock(&self.shared.files);
        files.retain(|(known, _)| known != path);
        files.push((path.to_owned(), bytes.into()));
    }

    /// Adds a file that is sent as it is, and said to be packed with gzip.
    pub fn packed(&self, path: &str, bytes: impl Into<Arc<[u8]>>) {
        self.file(path, bytes);
        lock(&self.shared.packed).push(path.to_owned());
    }

    /// Breaks every connection for a file after this many bytes.
    pub fn break_files(&self, after: usize) {
        self.shared.breaks.store(after, Ordering::Relaxed);
    }

    /// Allows this many streams at once and refuses the next one with 403. A connection that was closed counts for
    /// `linger` longer, as it does at many providers.
    pub fn allow(&self, streams: usize, linger: Duration) {
        self.shared.limit.store(streams, Ordering::Relaxed);
        *lock(&self.shared.linger) = linger;
    }

    /// The most streams that were open at once, and how many were refused, since the last time this was asked.
    pub fn counted(&self) -> (usize, usize) {
        let open = self.shared.open.load(Ordering::SeqCst);
        (
            self.shared.peak.swap(open, Ordering::SeqCst),
            self.shared.refused.swap(0, Ordering::SeqCst),
        )
    }

    /// Every path that was asked for, in order.
    pub fn asked(&self) -> Vec<String> {
        lock(&self.shared.asked).clone()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address);
    }
}

fn head(
    out: &mut TcpStream,
    status: u16,
    kind: &str,
    length: Option<usize>,
    more: &str,
) -> io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nConnection: close\r\n{more}"
    )?;
    if let Some(length) = length {
        write!(out, "Content-Length: {length}\r\n")?;
    }
    write!(out, "\r\n")
}

impl Shared {
    fn serve(&self, mut out: TcpStream) -> io::Result<()> {
        out.set_nodelay(true)?;
        let mut lines = BufReader::new(out.try_clone()?).lines();
        let first = lines.next().ok_or(io::ErrorKind::UnexpectedEof)??;
        let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
        let mut range = None;
        for line in lines {
            let line = line?.to_ascii_lowercase();
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.strip_prefix("range: bytes=") {
                let (from, to) = value.split_once('-').unwrap_or((value, ""));
                range = Some((from.parse::<usize>().unwrap_or(0), to.parse::<usize>().ok()));
            }
        }
        lock(&self.asked).push(path.clone());
        let behaviour = lock(&self.streams)
            .iter()
            .find(|(known, _)| *known == path)
            .map(|(_, behaviour)| *behaviour);
        if let Some(behaviour) = behaviour {
            return self.channel(&mut out, behaviour);
        }
        let file = lock(&self.files)
            .iter()
            .find(|(known, _)| *known == path)
            .map(|(_, bytes)| Arc::clone(bytes));
        let Some(file) = file else {
            return head(&mut out, 404, "text/plain", Some(0), "");
        };
        let Some((from, to)) = range else {
            let more = if lock(&self.packed).contains(&path) {
                "Content-Encoding: gzip\r\n"
            } else {
                "Accept-Ranges: bytes\r\n"
            };
            head(
                &mut out,
                200,
                "application/octet-stream",
                Some(file.len()),
                more,
            )?;
            return self.pass(&mut out, &file);
        };
        let end = to.map_or(file.len(), |to| (to + 1).min(file.len()));
        if from >= end {
            return head(&mut out, 416, "text/plain", Some(0), "");
        }
        let place = format!("Content-Range: bytes {from}-{}/{}\r\n", end - 1, file.len());
        head(
            &mut out,
            206,
            "application/octet-stream",
            Some(end - from),
            &place,
        )?;
        self.pass(&mut out, &file[from..end])
    }

    fn pass(&self, out: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
        let count = self.breaks.load(Ordering::Relaxed).min(bytes.len());
        out.write_all(&bytes[..count])
    }

    fn channel(&self, out: &mut TcpStream, behaviour: Behaviour) -> io::Result<()> {
        match behaviour {
            Behaviour::Status(status) => return head(out, status, "text/plain", Some(0), ""),
            Behaviour::Page => {
                let page = b"<!DOCTYPE html><title>Login</title>";
                head(out, 200, "text/html", Some(page.len()), "")?;
                return out.write_all(page);
            }
            Behaviour::Empty => return head(out, 200, "video/mp2t", Some(0), ""),
            Behaviour::Redirect(to) => {
                return head(
                    out,
                    302,
                    "text/plain",
                    Some(0),
                    &format!("Location: {to}\r\n"),
                );
            }
            Behaviour::Hang => return self.wait(out),
            Behaviour::Stall => {
                head(out, 200, "video/mp2t", Some(usize::MAX / 2), "")?;
                return self.wait(out);
            }
            Behaviour::Trickle(milliseconds) => {
                head(out, 200, "video/mp2t", None, "")?;
                while !self.stop.load(Ordering::Relaxed) {
                    out.write_all(&[0x47])?;
                    thread::sleep(Duration::from_millis(milliseconds));
                }
                return Ok(());
            }
            Behaviour::Endless => {
                head(out, 200, "application/octet-stream", None, "")?;
                let block = vec![b'a'; 64 * 1024];
                while !self.stop.load(Ordering::Relaxed) {
                    out.write_all(&block)?;
                }
                return Ok(());
            }
            Behaviour::PlaylistTrickle(milliseconds) => {
                head(out, 200, "application/vnd.apple.mpegurl", None, "")?;
                out.write_all(b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n")?;
                out.write_all(format!("#{}\n", " ".repeat(1100)).as_bytes())?;
                while !self.stop.load(Ordering::Relaxed) {
                    out.write_all(b"\n")?;
                    thread::sleep(Duration::from_millis(milliseconds));
                }
                return Ok(());
            }
            Behaviour::Headers(count) => {
                let mut more = String::new();
                while more.len() < count {
                    more.push_str("X-Filler: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n");
                }
                head(out, 200, "video/mp2t", Some(0), &more)?;
                return Ok(());
            }
            _ => {}
        }
        let open = self.open.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(open, Ordering::SeqCst);
        if open > self.limit.load(Ordering::Relaxed) {
            self.refused.fetch_add(1, Ordering::SeqCst);
            self.open.fetch_sub(1, Ordering::SeqCst);
            return head(out, 403, "text/plain", Some(0), "");
        }
        // The place is free as soon as the other side hangs up, and not only when the next bytes cannot be sent.
        let is_gone = AtomicBool::new(false);
        let mut other = out.try_clone()?;
        thread::scope(|scope| {
            scope.spawn(|| {
                let _ = io::copy(&mut other, &mut io::sink());
                is_gone.store(true, Ordering::Relaxed);
                thread::sleep(*lock(&self.linger));
                self.open.fetch_sub(1, Ordering::SeqCst);
            });
            let result = self.send(out, behaviour, &is_gone);
            let _ = out.shutdown(std::net::Shutdown::Both);
            result
        })
    }

    fn wait(&self, out: &mut TcpStream) -> io::Result<()> {
        out.set_read_timeout(Some(Duration::from_millis(100)))?;
        while !self.stop.load(Ordering::Relaxed) {
            let mut byte = [0];
            if io::Read::read(out, &mut byte).is_ok_and(|count| count == 0) {
                break;
            }
        }
        Ok(())
    }

    fn send(
        &self,
        out: &mut TcpStream,
        behaviour: Behaviour,
        is_gone: &AtomicBool,
    ) -> io::Result<()> {
        let Some((bytes, seconds)) = *lock(&self.media) else {
            return head(out, 404, "text/plain", Some(0), "");
        };
        head(out, 200, "video/mp2t", None, "")?;
        // As at a real provider the times go on, whoever listens.
        let mut stream = Stream::new(bytes, seconds, self.start.elapsed().as_secs());
        let start = Instant::now();
        let rate = stream.rate();
        // A provider sends a little ahead, so that a player can begin at once.
        let ahead = 1.5;
        let mut sent = 0;
        loop {
            let elapsed = start.elapsed().as_secs_f64();
            let is_over = match behaviour {
                Behaviour::Cut(after) => elapsed >= after,
                _ => false,
            };
            if is_over || is_gone.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "small positive numbers"
            )]
            let due = ((elapsed + ahead) * rate / 188.0) as usize;
            let is_silent = matches!(behaviour, Behaviour::Silent(after) if elapsed >= after);
            if due > sent && !is_silent {
                out.write_all(&stream.take(due - sent))?;
                sent = due;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}
