use std::collections::HashMap;
use std::fmt::Write as _;
use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use hopdial_core::address::Address;
use hopdial_core::hls::{self, Part, Quality};
use hopdial_core::playlist::Headers;
use hopdial_core::session::{Fault, pause};
use hopdial_core::sniff::{self, Content};
use reqwest::Response;
use reqwest::header::{ACCEPT_RANGES, CONTENT_RANGE};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::live::Packets;
use crate::request::{self, Request};
use crate::web::{Ask, Reach, Web, fault};

const HEAD_TIME: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(30);
const LINGER: Duration = Duration::from_secs(60);
const LARGEST_SEGMENT: usize = 128 * 1024 * 1024;
/// How often a stream is opened again before the engine is told that it ended.
const MOST_ATTEMPTS: u32 = 7;
/// Pieces of a live stream that were not named for this long are forgotten.
const FORGET: Duration = Duration::from_secs(300);
/// The most pieces and playlists of one stream that are remembered.
const MOST_NAMED: usize = 100_000;

/// Something that happened to a stream. The number is the one [`Relay::open`] gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// It broke off and is opened again. What is in the buffer plays on.
    Broke(u64, Fault),
    /// It is back.
    Back(u64),
    /// It cannot be had. The engine gets nothing any more.
    Failed(u64, Fault),
    /// The qualities it has, and the place of the one that plays.
    Qualities(u64, Vec<Quality>, usize),
}

/// What is to be played.
#[derive(Debug, Clone)]
pub struct Wish {
    /// Where it is.
    pub address: Address,
    /// What the provider wants to be told.
    pub headers: Option<Arc<Headers>>,
    /// Where it may lead.
    pub reach: Reach,
    /// Whether it has no end.
    pub is_live: bool,
    /// The most lines the picture may have, when there is a choice.
    pub highest: u32,
}

struct Named {
    address: Address,
    part: Part,
    seen: Instant,
}

#[derive(Default)]
struct Parts {
    named: HashMap<u64, Named>,
    numbers: HashMap<Address, u64>,
    next: u64,
}

struct Show {
    number: u64,
    wish: Wish,
    /// A file of this machine, which the engine may not read itself.
    local: Option<PathBuf>,
    parts: Mutex<Parts>,
    stop: CancellationToken,
    /// Counts the questions for the stream itself. A new one takes the place of the one before.
    turn: watch::Sender<u64>,
}

struct Inner {
    web: Arc<Web>,
    secret: String,
    port: u16,
    next: AtomicU64,
    current: Mutex<Option<Arc<Show>>>,
    /// One connection to a provider, for every stream together.
    line: Arc<Semaphore>,
    left: Arc<Mutex<Option<Instant>>>,
    report: Box<dyn Fn(Report) + Send + Sync>,
}

/// Gives streams to the engine, on an address of this machine that only the engine knows.
///
/// The engine never learns where a stream comes from. There is never more than one connection for streams: a new one is
/// opened when the last one is closed.
pub struct Relay {
    inner: Arc<Inner>,
}

impl Relay {
    pub(crate) async fn start(
        web: Arc<Web>,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let mut secret = [0; 16];
        getrandom::fill(&mut secret).map_err(io::Error::other)?;
        let inner = Arc::new(Inner {
            web,
            secret: secret.iter().fold(String::new(), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            }),
            port: listener.local_addr()?.port(),
            next: AtomicU64::new(1),
            current: Mutex::default(),
            line: Arc::new(Semaphore::new(1)),
            left: Arc::default(),
            report: Box::new(report),
        });
        let serving = Arc::clone(&inner);
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        tokio::spawn(Arc::clone(&serving).serve(stream));
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        });
        Ok(Self { inner })
    }

    /// Ends what is open and prepares something new. Gives its number and the address for the engine.
    pub fn open(&self, wish: Wish) -> (u64, String) {
        let inner = &self.inner;
        let number = inner.next.fetch_add(1, Ordering::Relaxed);
        inner.web.set_stream(Some(wish.address.origin()));
        let extension = if wish.is_live { "ts" } else { "bin" };
        let show = Arc::new(Show {
            number,
            wish,
            local: None,
            parts: Mutex::default(),
            stop: CancellationToken::new(),
            turn: watch::Sender::new(0),
        });
        if let Some(last) = lock(&inner.current).replace(show) {
            last.stop.cancel();
        }
        (
            number,
            format!(
                "http://127.0.0.1:{}/{}/{number}/0.{extension}",
                inner.port, inner.secret
            ),
        )
    }

    /// The same for a file of this machine, which the engine is not allowed to open. Gives the number and the address.
    pub fn open_file(&self, path: PathBuf) -> (u64, String) {
        let inner = &self.inner;
        let number = inner.next.fetch_add(1, Ordering::Relaxed);
        inner.web.set_stream(None);
        let show = Arc::new(Show {
            number,
            wish: Wish {
                address: Address::nowhere(),
                headers: None,
                reach: Reach::Anywhere,
                is_live: false,
                highest: 0,
            },
            local: Some(path),
            parts: Mutex::default(),
            stop: CancellationToken::new(),
            turn: watch::Sender::new(0),
        });
        if let Some(last) = lock(&inner.current).replace(show) {
            last.stop.cancel();
        }
        (
            number,
            format!(
                "http://127.0.0.1:{}/{}/{number}/0.bin",
                inner.port, inner.secret
            ),
        )
    }

    /// The port of the relay on this machine.
    pub fn port(&self) -> u16 {
        self.inner.port
    }

    /// Ends what is open.
    pub fn close(&self) {
        if let Some(last) = lock(&self.inner.current).take() {
            last.stop.cancel();
        }
        self.inner.web.set_stream(None);
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.close();
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The place for a connection while it is taken.
struct Line {
    left: Arc<Mutex<Option<Instant>>>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Line {
    fn drop(&mut self) {
        *lock(&self.left) = Some(Instant::now());
    }
}

/// Why the engine gets no more.
enum Stop {
    /// The engine does not listen any more.
    Engine,
    /// The provider does not give it.
    Fault(Fault),
}

impl From<io::Error> for Stop {
    fn from(_: io::Error) -> Self {
        Self::Engine
    }
}

impl From<Fault> for Stop {
    fn from(fault: Fault) -> Self {
        Self::Fault(fault)
    }
}

async fn head(
    out: &mut OwnedWriteHalf,
    status: &str,
    kind: &str,
    length: Option<u64>,
    range: Option<&str>,
) -> io::Result<()> {
    let mut text = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nConnection: close\r\n");
    if let Some(length) = length {
        let _ = write!(text, "Content-Length: {length}\r\n");
    }
    if let Some(range) = range {
        let _ = write!(text, "Accept-Ranges: bytes\r\n{range}");
    }
    text.push_str("\r\n");
    out.write_all(text.as_bytes()).await
}

impl Inner {
    async fn serve(self: Arc<Self>, stream: TcpStream) {
        let _ = stream.set_nodelay(true);
        let (mut source, mut out) = stream.into_split();
        let Ok(Ok(request)) = tokio::time::timeout(HEAD_TIME, request::read(&mut source)).await
        else {
            return;
        };
        let Some((show, part)) = self.find(&request.path) else {
            let _ = head(&mut out, "404 Not Found", "text/plain", Some(0), None).await;
            return;
        };
        let mut turn = show.turn.subscribe();
        if part == 0 {
            show.turn.send_modify(|turn| *turn += 1);
            turn.mark_unchanged();
        }
        let mut nothing = [0; 16];
        let is_done = tokio::select! {
            () = show.stop.cancelled() => false,
            // The engine says nothing more on a connection, so this ends when the engine hangs up.
            () = async { while source.read(&mut nothing).await.is_ok_and(|count| count > 0) {} } => false,
            _ = turn.changed(), if part == 0 => false,
            () = self.answer(&show, part, &request, &mut out) => true,
        };
        if is_done {
            // What is on its way is lost when this side closes first.
            let hang_up =
                async { while source.read(&mut nothing).await.is_ok_and(|count| count > 0) {} };
            let _ = tokio::time::timeout(LINGER, hang_up).await;
        }
    }

    fn find(&self, path: &str) -> Option<(Arc<Show>, u64)> {
        let mut parts = path.strip_prefix('/')?.split('/');
        if parts.next()? != self.secret {
            return None;
        }
        let number: u64 = parts.next()?.parse().ok()?;
        let part = parts.next()?.split('.').next()?.parse().ok()?;
        let show = lock(&self.current)
            .clone()
            .filter(|show| show.number == number)?;
        Some((show, part))
    }

    fn report(&self, show: &Show, report: Report) {
        if !show.stop.is_cancelled() {
            (self.report)(report);
        }
    }

    async fn answer(&self, show: &Show, part: u64, request: &Request, out: &mut OwnedWriteHalf) {
        let named = lock(&show.parts)
            .named
            .get(&part)
            .map(|named| (named.address.clone(), named.part));
        let is_piece = named
            .as_ref()
            .is_some_and(|(_, part)| *part != Part::Playlist);
        let result = match named {
            _ if part == 0 && show.local.is_some() => self.local(show, request, out).await,
            _ if part == 0 => self.stream(show, request, out).await,
            Some((address, Part::Playlist)) => self.playlist(show, &address, out).await,
            Some((address, _)) => self.segment(show, &address, request, out).await,
            None => Err(Stop::Fault(Fault::Gone(404))),
        };
        if let Err(Stop::Fault(fault)) = result {
            // A piece that is missing is not the end of a stream. The engine goes on with the next one.
            if !is_piece {
                // Said first, because the engine gives up as soon as it has its answer.
                self.report(show, Report::Failed(show.number, fault));
            }
            let _ = head(out, "404 Not Found", "text/plain", Some(0), None).await;
        }
        let _ = out.shutdown().await;
    }

    /// Gives a file of this machine, with the parts of it that the engine asks for.
    async fn local(
        &self,
        show: &Show,
        request: &Request,
        out: &mut OwnedWriteHalf,
    ) -> Result<(), Stop> {
        let Some(path) = &show.local else {
            return Err(Fault::Damaged.into());
        };
        let mut file = tokio::fs::File::open(path).await.map_err(|error| {
            Stop::Fault(match error.kind() {
                io::ErrorKind::NotFound => Fault::Gone(404),
                _ => Fault::Damaged,
            })
        })?;
        let metadata = file.metadata().await.map_err(|_| Fault::Damaged)?;
        // Something that is no file, such as a pipe, never ends or never begins.
        if !metadata.is_file() {
            return Err(Fault::Damaged.into());
        }
        let length = metadata.len();
        let from = request.from.unwrap_or(0).min(length);
        let (status, line) = if request.from.is_some() {
            (
                "206 Partial Content",
                format!(
                    "Content-Range: bytes {from}-{}/{length}\r\n",
                    length.saturating_sub(1)
                ),
            )
        } else {
            ("200 OK", String::new())
        };
        head(
            out,
            status,
            "application/octet-stream",
            Some(length - from),
            Some(&line),
        )
        .await?;
        if !request.wants_body {
            return Ok(());
        }
        file.seek(io::SeekFrom::Start(from))
            .await
            .map_err(|_| Fault::Damaged)?;
        let mut piece = vec![0; 64 * 1024];
        let mut left = length - from;
        while left > 0 {
            let want = piece.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let count = file
                .read(&mut piece[..want])
                .await
                .map_err(|_| Fault::Damaged)?;
            if count == 0 {
                break;
            }
            out.write_all(&piece[..count]).await?;
            left -= count as u64;
        }
        Ok(())
    }

    /// The one place for a connection. It is given a moment after the last one was left, so that the provider sees the
    /// end of the last one before the beginning of the next.
    async fn line(&self) -> Result<Line, Stop> {
        let permit = Arc::clone(&self.line)
            .acquire_owned()
            .await
            .map_err(|_| Stop::Engine)?;
        let left = *lock(&self.left);
        if let Some(rest) = left.and_then(|left| SETTLE.checked_sub(left.elapsed())) {
            tokio::time::sleep(rest).await;
        }
        Ok(Line {
            left: Arc::clone(&self.left),
            _permit: permit,
        })
    }

    async fn ask(
        &self,
        show: &Show,
        address: &Address,
        range: Option<&str>,
    ) -> Result<(Response, Address), Fault> {
        let headers = show.wish.headers.as_deref();
        self.web
            .get(&Ask {
                address,
                headers,
                range,
                reach: show.wish.reach,
                is_stream: true,
            })
            .await
            .map(|(response, place, _)| (response, place))
    }

    /// Opens the stream. A provider can count the last connection for a moment after it was closed, so a refusal is
    /// asked again a few times before it is believed.
    async fn begin(&self, show: &Show, range: Option<&str>) -> Result<(Response, Address), Fault> {
        let mut attempts = 0;
        loop {
            match self.ask(show, &show.wish.address, range).await {
                Err(Fault::Refused(status)) if attempts < 4 => {
                    if !self.web.make_room(&show.wish.address.origin()) && attempts == 3 {
                        return Err(Fault::Refused(status));
                    }
                    tokio::time::sleep(Duration::from_secs_f64(pause(attempts))).await;
                    attempts += 1;
                }
                other => return other,
            }
        }
    }

    async fn stream(
        &self,
        show: &Show,
        request: &Request,
        out: &mut OwnedWriteHalf,
    ) -> Result<(), Stop> {
        if show.wish.is_live && !request.wants_body {
            head(out, "200 OK", "video/mp2t", None, None).await?;
            return Ok(());
        }
        let line = self.line().await?;
        let range = request.range.as_deref().filter(|_| !show.wish.is_live);
        let (mut response, place) = self.begin(show, range).await?;
        let start = first(&mut response, self.web.limits().silence).await?;
        if range.is_some() && request.from.is_some_and(|from| from > 0) {
            return self.file(show, request, response, start, out).await;
        }
        match sniff::sniff(&start) {
            Content::Playlist => {
                let text = whole(response, start, self.web.limits().head).await?;
                drop(line);
                self.write_playlist(show, &text, &place, out).await
            }
            Content::Transport(skip) if show.wish.is_live => {
                self.live(show, response, start.slice(skip..), out).await
            }
            Content::Transport(_) | Content::Media if show.wish.is_live => {
                head(out, "200 OK", "application/octet-stream", None, None).await?;
                copy(&mut response, start, out).await.map(drop)
            }
            Content::Transport(_) | Content::Media => {
                self.file(show, request, response, start, out).await
            }
            Content::WebPage => Err(Fault::WebPage.into()),
            // Some providers answer like this when all connections are in use.
            Content::Nothing => Err(Fault::Refused(0).into()),
            Content::Unknown => Err(Fault::NotMedia.into()),
        }
    }

    /// Passes a stream without end on, and joins the next one to it when it breaks off.
    async fn live(
        &self,
        show: &Show,
        mut response: Response,
        start: Bytes,
        out: &mut OwnedWriteHalf,
    ) -> Result<(), Stop> {
        head(out, "200 OK", "video/mp2t", None, None).await?;
        let mut packets = Packets::default();
        out.write_all(&packets.take(&start)).await?;
        loop {
            let broke = loop {
                match response.chunk().await {
                    Ok(Some(piece)) => out.write_all(&packets.take(&piece)).await?,
                    Ok(None) => break Fault::Stopped,
                    Err(error) => break fault(&error),
                }
            };
            drop(response);
            packets.restart();
            self.report(show, Report::Broke(show.number, broke));
            let mut attempts = 0;
            response = loop {
                tokio::time::sleep(Duration::from_secs_f64(pause(attempts))).await;
                attempts += 1;
                let again = async {
                    let (mut response, _) = self.ask(show, &show.wish.address, None).await?;
                    let start = first(&mut response, self.web.limits().silence).await?;
                    match sniff::sniff(&start) {
                        Content::Transport(skip) => Ok((response, start.slice(skip..))),
                        Content::Nothing => Err(Fault::Refused(0)),
                        _ => Err(Fault::NotMedia),
                    }
                };
                match again.await {
                    Ok((response, start)) => {
                        out.write_all(&packets.take(&start)).await?;
                        break response;
                    }
                    Err(fault) if attempts >= MOST_ATTEMPTS => {
                        self.report(show, Report::Failed(show.number, fault));
                        return Ok(());
                    }
                    Err(_) => {}
                }
            };
            self.report(show, Report::Back(show.number));
        }
    }

    /// Passes a file on, from where the engine asked, and goes on where it broke off.
    async fn file(
        &self,
        show: &Show,
        request: &Request,
        mut response: Response,
        start: Bytes,
        out: &mut OwnedWriteHalf,
    ) -> Result<(), Stop> {
        let range = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|range| range.to_str().ok())
            .map(str::to_owned);
        let is_part = response.status().as_u16() == 206 && range.is_some();
        let can_seek = is_part
            || response
                .headers()
                .get(ACCEPT_RANGES)
                .is_some_and(|ranges| ranges.as_bytes().eq_ignore_ascii_case(b"bytes"));
        // This counts what is still to come, so what was read to tell what it is has to be added.
        let length = response
            .content_length()
            .map(|length| length.saturating_add(start.len() as u64));
        let mut place = if is_part {
            request.from.unwrap_or(0)
        } else {
            0
        };
        let end = length.map(|length| place.saturating_add(length));
        let status = if is_part {
            "206 Partial Content"
        } else {
            "200 OK"
        };
        let line = range
            .filter(|_| is_part)
            .map_or_default(|range| format!("Content-Range: {range}\r\n"));
        head(
            out,
            status,
            "application/octet-stream",
            length,
            can_seek.then_some(line.as_str()),
        )
        .await?;
        if !request.wants_body {
            return Ok(());
        }
        let mut start = start;
        let mut attempts = 0;
        loop {
            let before = place;
            place = place.saturating_add(copy(&mut response, start, out).await?);
            let Some(end) = end.filter(|end| place < *end) else {
                return Ok(());
            };
            if place > before {
                attempts = 0;
            }
            if !can_seek || attempts >= MOST_ATTEMPTS {
                return Ok(());
            }
            drop(response);
            self.report(show, Report::Broke(show.number, Fault::Stopped));
            let range = format!("bytes={place}-{}", end - 1);
            (response, start) = loop {
                tokio::time::sleep(Duration::from_secs_f64(pause(attempts))).await;
                attempts += 1;
                match self.ask(show, &show.wish.address, Some(&range)).await {
                    // Without a part the file would start again in the middle.
                    Ok((response, _)) if response.status().as_u16() == 206 => {
                        break (response, Bytes::new());
                    }
                    Err(_) if attempts < MOST_ATTEMPTS => {}
                    _ => return Ok(()),
                }
            };
            self.report(show, Report::Back(show.number));
        }
    }

    async fn playlist(
        &self,
        show: &Show,
        address: &Address,
        out: &mut OwnedWriteHalf,
    ) -> Result<(), Stop> {
        let line = self.line().await?;
        let (mut response, place) = self.ask(show, address, None).await?;
        let start = first(&mut response, self.web.limits().silence).await?;
        if sniff::sniff(&start) != Content::Playlist {
            return Err(Fault::NotMedia.into());
        }
        let text = whole(response, start, self.web.limits().head).await?;
        drop(line);
        self.write_playlist(show, &text, &place, out).await
    }

    async fn write_playlist(
        &self,
        show: &Show,
        text: &str,
        place: &Address,
        out: &mut OwnedWriteHalf,
    ) -> Result<(), Stop> {
        let qualities = hls::qualities(text);
        let chosen = hls::choose(&qualities, show.wish.highest);
        let rewritten = {
            let mut parts = lock(&show.parts);
            let now = Instant::now();
            let result = hls::rewrite(text, place, chosen, |address, part| {
                let number = parts.number(address, part, now);
                format!(
                    "/{}/{}/{number}.{}",
                    self.secret,
                    show.number,
                    parts.extension(number)
                )
            });
            parts.forget(now);
            result
        };
        let rewritten = rewritten.map_err(|error| match error {
            hls::HlsError::Protected => Fault::Protected,
            hls::HlsError::Empty => Fault::NotMedia,
        })?;
        if qualities.len() > 1 {
            self.report(show, Report::Qualities(show.number, qualities, chosen));
        }
        head(
            out,
            "200 OK",
            "application/vnd.apple.mpegurl",
            Some(rewritten.len() as u64),
            None,
        )
        .await?;
        out.write_all(rewritten.as_bytes()).await?;
        Ok(())
    }

    /// Fetches a piece at full speed, whatever the engine does with it: the engine can leave one piece half read while it
    /// asks for the next, and the one connection must not wait for that.
    async fn segment(
        &self,
        show: &Show,
        address: &Address,
        request: &Request,
        out: &mut OwnedWriteHalf,
    ) -> Result<(), Stop> {
        let line = self.line().await?;
        let mut attempts = 0;
        let (mut response, _) = loop {
            match self.ask(show, address, request.range.as_deref()).await {
                Ok(answer) => break answer,
                Err(Fault::Gone(status)) => return Err(Fault::Gone(status).into()),
                Err(fault) if attempts >= 3 => return Err(fault.into()),
                Err(_) => tokio::time::sleep(Duration::from_secs_f64(pause(attempts))).await,
            }
            attempts += 1;
        };
        let length = response.content_length();
        let range = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|range| range.to_str().ok());
        let range = range.map(|range| format!("Content-Range: {range}\r\n"));
        let status = if range.is_some() {
            "206 Partial Content"
        } else {
            "200 OK"
        };
        head(
            out,
            status,
            "application/octet-stream",
            length,
            range.as_deref(),
        )
        .await?;
        let (sender, mut pieces) = mpsc::unbounded_channel::<Bytes>();
        let fetch = async move {
            let mut size = 0;
            while let Ok(Some(piece)) = response.chunk().await {
                size += piece.len();
                if size > LARGEST_SEGMENT || sender.send(piece).is_err() {
                    break;
                }
            }
            drop((response, line));
        };
        let pass = async {
            while let Some(piece) = pieces.recv().await {
                out.write_all(&piece).await?;
            }
            io::Result::Ok(())
        };
        let ((), passed) = tokio::join!(fetch, pass);
        Ok(passed?)
    }
}

impl Parts {
    fn number(&mut self, address: Address, part: Part, now: Instant) -> u64 {
        let number = *self.numbers.entry(address.clone()).or_insert_with(|| {
            self.next += 1;
            self.next
        });
        self.named.insert(
            number,
            Named {
                address,
                part,
                seen: now,
            },
        );
        number
    }

    fn extension(&self, number: u64) -> &'static str {
        const KNOWN: [&str; 14] = [
            "ts", "m4s", "mp4", "m4a", "m4v", "aac", "ac3", "ec3", "mp3", "vtt", "webvtt", "cmfv",
            "cmfa", "mov",
        ];
        let Some(named) = self.named.get(&number) else {
            return "ts";
        };
        if named.part == Part::Playlist {
            return "m3u8";
        }
        let extension = named.address.extension();
        KNOWN
            .into_iter()
            .find(|known| *known == extension)
            .unwrap_or("ts")
    }

    fn forget(&mut self, now: Instant) {
        if self.named.len() < 2_000 {
            return;
        }
        self.named.retain(|_, named| {
            named.part == Part::Playlist || now.duration_since(named.seen) < FORGET
        });
        if self.named.len() > MOST_NAMED {
            // A stream that names new pieces at every turn would fill the memory. The oldest go first.
            let mut order: Vec<(Instant, u64)> = self
                .named
                .iter()
                .map(|(number, named)| (named.seen, *number))
                .collect();
            order.sort_unstable();
            for (_, number) in &order[..order.len() - MOST_NAMED] {
                self.named.remove(number);
            }
        }
        self.numbers
            .retain(|_, number| self.named.contains_key(number));
    }
}

/// The first bytes of an answer: enough to tell what it is.
async fn first(response: &mut Response, silence: Duration) -> Result<Bytes, Fault> {
    let mut start = BytesMut::new();
    let fill = async {
        while start.len() < sniff::ENOUGH {
            match response.chunk().await {
                Ok(Some(piece)) => start.extend_from_slice(&piece),
                Ok(None) => return Ok(()),
                Err(error) => return Err(fault(&error)),
            }
        }
        Ok(())
    };
    tokio::time::timeout(silence, fill)
        .await
        .map_err(|_| Fault::Silent)??;
    Ok(start.freeze())
}

async fn whole(mut response: Response, start: Bytes, within: Duration) -> Result<String, Fault> {
    let mut bytes = BytesMut::from(&start[..]);
    let read = async {
        while let Some(piece) = response.chunk().await.map_err(|error| fault(&error))? {
            bytes.extend_from_slice(&piece);
            if bytes.len() > hls::LARGEST {
                return Err(Fault::NotMedia);
            }
        }
        Ok(())
    };
    tokio::time::timeout(within, read)
        .await
        .map_err(|_| Fault::Silent)??;
    Ok(hopdial_core::text::decode(&bytes))
}

/// Passes on until it breaks off. Gives how many bytes there were.
async fn copy(
    response: &mut Response,
    start: Bytes,
    out: &mut OwnedWriteHalf,
) -> Result<u64, Stop> {
    out.write_all(&start).await?;
    let mut count = start.len() as u64;
    while let Ok(Some(piece)) = response.chunk().await {
        out.write_all(&piece).await?;
        count += piece.len() as u64;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_cannot_name_pieces_without_end() {
        let mut parts = Parts::default();
        let now = Instant::now();
        for number in 0..(2 * MOST_NAMED) {
            let address = Address::new(&format!("http://a.example/{number}.ts")).unwrap();
            parts.number(address, Part::Segment, now);
            if number % 1000 == 0 {
                let address = Address::new(&format!("http://a.example/{number}.m3u8")).unwrap();
                parts.number(address, Part::Playlist, now);
            }
        }
        parts.forget(now);
        assert!(parts.named.len() <= MOST_NAMED);
        assert_eq!(parts.numbers.len(), parts.named.len());
    }
}
