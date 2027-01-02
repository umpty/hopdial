//! The engine in a process of its own, as the program sees it.
//!
//! What comes back from the decoder is read as what a stranger sent: the decoder holds what a stream can break.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::mpv::Mpv;
use crate::player::{End, Event, PlayerError};
use crate::shared::{SLOTS, Shared};
use crate::wire::{self, event_of, number};

/// How long the decoder may take to answer, before it is taken for stuck.
const ANSWER: Duration = Duration::from_secs(5);
/// How long it may take to start.
const START: Duration = Duration::from_secs(30);
/// How often it is asked whether it is still there.
const CHECK: Duration = Duration::from_secs(5);
/// The most events that wait to be taken.
const MOST_EVENTS: usize = 1024;
/// The longest text of a reason that the decoder gives.
const LONGEST_REASON: usize = 200;

/// Where the decoder is: at `HOPDIAL_DECODER`, or next to the program.
pub fn decoder_program() -> Option<PathBuf> {
    if let Some(place) = std::env::var_os("HOPDIAL_DECODER") {
        return Some(place.into());
    }
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    // The tests of cargo are some folders below the programs.
    let levels = if cfg!(debug_assertions) { 6 } else { 1 };
    program
        .ancestors()
        .skip(1)
        .take(levels)
        .map(|folder| folder.join("hopdial-decoder"))
        .find(|place| place.is_file())
}

/// How the decoder is started.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The program of the decoder.
    pub program: PathBuf,
    /// The port of the relay, which is the only address the decoder may call.
    pub port: u16,
    /// What the engine is told when it starts.
    pub options: Vec<(String, String)>,
    /// Whether the decoder takes the rights away from itself. It is not started when it cannot.
    pub is_sandboxed: bool,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What happened, for whoever asks.
struct Hub {
    events: Mutex<VecDeque<Event>>,
    happened: Condvar,
    wake: Box<dyn Fn() + Send + Sync>,
    /// Why the decoder said it ended, when it did.
    failure: Mutex<Option<String>>,
}

impl Hub {
    fn push(&self, event: Event) {
        {
            let mut events = lock(&self.events);
            if events.len() < MOST_EVENTS {
                events.push_back(event);
            }
        }
        self.happened.notify_all();
        (self.wake)();
    }
}

#[derive(Default)]
struct Mailbox {
    is_alive: bool,
    /// How the start went, when it is known.
    started: Option<Result<(), String>>,
    replies: HashMap<u64, Vec<Vec<u8>>>,
    /// The picture that was drawn last and was not taken yet: its place and size.
    picture: Option<(usize, u32, u32)>,
}

/// One decoder that runs.
struct Link {
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    pictures: Shared,
    mail: Mutex<Mailbox>,
    arrived: Condvar,
    next: AtomicU64,
}

impl Link {
    fn say(&self, words: &[&[u8]]) -> bool {
        let sent = wire::write(&mut *lock(&self.stdin), words).is_ok();
        if !sent {
            self.kill();
        }
        sent
    }

    fn is_alive(&self) -> bool {
        lock(&self.mail).is_alive
    }

    fn kill(&self) {
        let _ = lock(&self.child).kill();
        self.arrived.notify_all();
    }

    /// Asks, and waits for the answer. A decoder that does not answer is ended.
    fn ask(&self, words: &[&[u8]]) -> Option<Vec<Vec<u8>>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let id_text = id.to_string();
        let mut message: Vec<&[u8]> = vec![words.first().copied().unwrap_or_default()];
        message.push(id_text.as_bytes());
        message.extend(words.iter().skip(1));
        if !self.is_alive() || !self.say(&message) {
            return None;
        }
        let end = Instant::now() + ANSWER;
        let mut mail = lock(&self.mail);
        loop {
            if let Some(reply) = mail.replies.remove(&id) {
                return Some(reply);
            }
            let left = end.saturating_duration_since(Instant::now());
            if !mail.is_alive || left.is_zero() {
                drop(mail);
                self.kill();
                return None;
            }
            mail = self
                .arrived
                .wait_timeout(mail, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

fn reason(word: &[u8]) -> String {
    String::from_utf8_lossy(word)
        .chars()
        .filter(|letter| !letter.is_control())
        .take(LONGEST_REASON)
        .collect()
}

/// Takes in what the decoder says, until it is gone.
fn listen(link: &Arc<Link>, mut output: impl io::Read, hub: &Hub) {
    while let Ok(message) = wire::read(&mut output) {
        let words: Vec<&[u8]> = message.iter().map(Vec::as_slice).collect();
        match words.as_slice() {
            [b"ready"] => {
                lock(&link.mail).started = Some(Ok(()));
            }
            [b"failed", why] => {
                *lock(&hub.failure) = Some(reason(why));
                lock(&link.mail).started = Some(Err(reason(why)));
            }
            [b"reply", id, rest @ ..] => {
                if let Some(id) = std::str::from_utf8(id).ok().and_then(|id| id.parse().ok()) {
                    let mut mail = lock(&link.mail);
                    if mail.replies.len() < 64 {
                        mail.replies
                            .insert(id, rest.iter().map(|word| word.to_vec()).collect());
                    }
                }
            }
            [b"event", code] => {
                if let Some(event) = event_of(code) {
                    hub.push(event);
                }
            }
            [b"frame", slot, width, height] => {
                let place = (
                    number(slot)
                        .map(|slot| slot as usize)
                        .filter(|slot| *slot < SLOTS),
                    number(width),
                    number(height),
                );
                if let (Some(slot), Some(width), Some(height)) = place {
                    let before = lock(&link.mail).picture.replace((slot, width, height));
                    // The picture that nobody took is let go, so that the decoder can draw in its place.
                    if let Some((before, _, _)) = before {
                        link.say(&[b"ack", before.to_string().as_bytes()]);
                    }
                    (hub.wake)();
                }
            }
            _ => {}
        }
        link.arrived.notify_all();
    }
    let was_there = {
        let mut mail = lock(&link.mail);
        std::mem::replace(&mut mail.is_alive, false)
    };
    link.arrived.notify_all();
    // The decoder is given a moment to end by itself, and the child is waited for without holding others up.
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        if lock(&link.child).try_wait().ok().flatten().is_some() {
            break;
        }
        if Instant::now() >= end {
            let _ = lock(&link.child).kill();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if was_there {
        hub.push(Event::Ended(End::Failed));
    }
}

fn random_name() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    }))
}

fn start(settings: &Settings, hub: &Arc<Hub>) -> io::Result<Arc<Link>> {
    let place = std::env::temp_dir().join(format!("hopdial-{}", random_name()?));
    let pictures = Shared::create(&place)?;
    let result = launch(settings, hub, pictures, &place);
    let _ = std::fs::remove_file(&place);
    result
}

fn launch(
    settings: &Settings,
    hub: &Arc<Hub>,
    pictures: Shared,
    place: &std::path::Path,
) -> io::Result<Arc<Link>> {
    let mut command = Command::new(&settings.program);
    command
        .arg(place)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(library) = std::env::var_os("HOPDIAL_LIBMPV") {
        command.env("HOPDIAL_LIBMPV", library);
    }
    let mut child = command.spawn()?;
    let (Some(stdin), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(io::ErrorKind::BrokenPipe.into());
    };
    let link = Arc::new(Link {
        stdin: Mutex::new(stdin),
        child: Mutex::new(child),
        pictures,
        mail: Mutex::new(Mailbox {
            is_alive: true,
            ..Mailbox::default()
        }),
        arrived: Condvar::new(),
        next: AtomicU64::new(1),
    });
    {
        let (link, hub) = (Arc::clone(&link), Arc::clone(hub));
        std::thread::Builder::new()
            .name("decoder-output".to_owned())
            .spawn(move || listen(&link, output, &hub))?;
    }
    let port = settings.port.to_string();
    let mut words: Vec<&[u8]> = vec![
        b"start",
        if settings.is_sandboxed { b"1" } else { b"0" },
        port.as_bytes(),
    ];
    for (name, value) in &settings.options {
        words.push(name.as_bytes());
        words.push(value.as_bytes());
    }
    if !link.say(&words) {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    let end = Instant::now() + START;
    let mut mail = lock(&link.mail);
    let outcome = loop {
        if let Some(outcome) = mail.started.take() {
            break outcome;
        }
        let left = end.saturating_duration_since(Instant::now());
        if !mail.is_alive || left.is_zero() {
            break Err(String::new());
        }
        mail = link
            .arrived
            .wait_timeout(mail, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    };
    drop(mail);
    if let Err(why) = outcome {
        link.kill();
        return Err(io::Error::other(why));
    }
    Ok(link)
}

/// The engine in a process of its own, with its rights taken away. It has the same properties as one in this process.
/// A clone is the same engine.
#[derive(Clone)]
pub struct Remote {
    shared: Arc<Common>,
}

struct Common {
    settings: Settings,
    hub: Arc<Hub>,
    link: Mutex<Arc<Link>>,
    /// What was set, to set it again in a new decoder.
    remembered: Mutex<HashMap<String, String>>,
    size: Mutex<(u32, u32)>,
}

impl Remote {
    /// Starts the decoder. `wake_up` is called from any thread when there are events or a picture.
    pub fn start(
        settings: Settings,
        wake_up: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, PlayerError> {
        let hub = Arc::new(Hub {
            events: Mutex::default(),
            happened: Condvar::new(),
            wake: Box::new(wake_up),
            failure: Mutex::default(),
        });
        let link = start(&settings, &hub).map_err(|error| {
            PlayerError::Refused("to start".to_owned(), reason(error.to_string().as_bytes()))
        })?;
        let common = Arc::new(Common {
            settings,
            hub,
            link: Mutex::new(link),
            remembered: Mutex::default(),
            size: Mutex::new((0, 0)),
        });
        let weak = Arc::downgrade(&common);
        std::thread::Builder::new()
            .name("decoder-check".to_owned())
            .spawn(move || {
                // A decoder that hangs is ended, so that a call that waits for it does not wait for ever.
                while let Some(common) = weak.upgrade() {
                    let link = Arc::clone(&lock(&common.link));
                    drop(common);
                    if link.is_alive() {
                        link.ask(&[b"ping"]);
                    }
                    std::thread::sleep(CHECK);
                }
            })
            .map_err(|_| PlayerError::Start)?;
        Ok(Self { shared: common })
    }

    fn link(&self) -> Arc<Link> {
        Arc::clone(&lock(&self.shared.link))
    }

    /// Starts a new decoder when the last one is gone, and sets what was set. Says whether there is one.
    fn revive(&self) -> bool {
        let mut slot = lock(&self.shared.link);
        if slot.is_alive() {
            return true;
        }
        let Ok(link) = start(&self.shared.settings, &self.shared.hub) else {
            drop(slot);
            self.shared.hub.push(Event::Ended(End::Failed));
            return false;
        };
        *slot = Arc::clone(&link);
        drop(slot);
        let remembered = lock(&self.shared.remembered).clone();
        for (name, value) in remembered {
            link.ask(&[b"set", name.as_bytes(), value.as_bytes()]);
        }
        let (width, height) = *lock(&self.shared.size);
        if width > 0 {
            link.say(&[
                b"size",
                width.to_string().as_bytes(),
                height.to_string().as_bytes(),
            ]);
        }
        true
    }

    /// Tells the decoder how large the picture is that it has to draw. It draws one in a smaller size when this is too
    /// large for its room.
    pub fn set_size(&self, width: u32, height: u32) {
        let mut size = lock(&self.shared.size);
        if *size != (width, height) {
            *size = (width, height);
            self.link().say(&[
                b"size",
                width.to_string().as_bytes(),
                height.to_string().as_bytes(),
            ]);
        }
    }

    /// Lets `show` see the last picture that was drawn, with its width and height, when there is a new one. The place
    /// of the picture is given back to the decoder afterwards.
    pub fn with_picture<T>(&self, show: impl FnOnce(u32, u32, &[u8]) -> T) -> Option<T> {
        let link = self.link();
        let (slot, width, height) = lock(&link.mail).picture.take()?;
        let result = link
            .pictures
            .view(slot, width, height, |pixels| show(width, height, pixels));
        link.say(&[b"ack", slot.to_string().as_bytes()]);
        result
    }

    /// Why the decoder ended, as it said itself, when it did.
    pub fn failure(&self) -> Option<String> {
        lock(&self.shared.hub.failure).clone()
    }

    /// What the decoder could do of what it may never do, for the tests.
    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn attempts(&self, name: &str) -> Option<Vec<bool>> {
        let reply = self.link().ask(&[b"attempts", name.as_bytes()])?;
        Some(reply.iter().map(|word| word == b"1").collect())
    }

    /// The number of the process of the decoder.
    pub fn process(&self) -> u32 {
        lock(&self.link().child).id()
    }
}

impl Mpv for Remote {
    fn set(&self, name: &str, value: &str) -> Result<(), PlayerError> {
        lock(&self.shared.remembered).insert(name.to_owned(), value.to_owned());
        let reply = self
            .link()
            .ask(&[b"set", name.as_bytes(), value.as_bytes()]);
        match reply.as_deref() {
            Some([ok]) if ok == b"ok" => Ok(()),
            Some([error, why]) if error == b"error" => {
                Err(PlayerError::Refused(name.to_owned(), reason(why)))
            }
            // Gone, which is said by an event. It is set again in the next one.
            _ => Ok(()),
        }
    }

    fn get(&self, name: &str) -> Option<String> {
        self.get_many(&[name.to_owned()]).pop().flatten()
    }

    fn get_many(&self, names: &[String]) -> Vec<Option<String>> {
        let mut words: Vec<&[u8]> = vec![b"many"];
        words.extend(names.iter().map(String::as_bytes));
        let reply = self.link().ask(&words).unwrap_or_default();
        (0..names.len())
            .map(|place| {
                let word = reply.get(place)?;
                match word.split_first() {
                    Some((1, value)) => Some(String::from_utf8_lossy(value).into_owned()),
                    _ => None,
                }
            })
            .collect()
    }

    fn send_command(&self, words: &[&str]) -> Result<(), PlayerError> {
        if !self.revive() {
            return Err(PlayerError::Start);
        }
        let mut message: Vec<&[u8]> = vec![b"cmd"];
        message.extend(words.iter().map(|word| word.as_bytes()));
        if self.link().say(&message) {
            Ok(())
        } else {
            Err(PlayerError::Start)
        }
    }

    fn next_event(&mut self, seconds: f64) -> Option<Event> {
        let hub = &self.shared.hub;
        let mut events = lock(&hub.events);
        if events.is_empty() && seconds > 0.0 {
            events = hub
                .happened
                .wait_timeout(events, Duration::from_secs_f64(seconds.min(60.0)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        events.pop_front()
    }
}

impl Drop for Common {
    fn drop(&mut self) {
        let link = Arc::clone(&lock(&self.link));
        link.say(&[b"quit"]);
        let end = Instant::now() + Duration::from_secs(2);
        while link.is_alive() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        link.kill();
    }
}
