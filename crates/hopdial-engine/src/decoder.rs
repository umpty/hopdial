//! The decoder: the engine in a process of its own, which gets only what it needs and can lose nothing but itself.
//!
//! It is started by the program with one message on its input, takes its commands from the same place, and gives its
//! answers, events and the numbers of pictures on its output. The pictures lie in memory that both have.

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::library::Library;
use crate::player::Player;
use crate::render::{Frame, Renderer, Target};
use crate::sandbox;
use crate::shared::{SLOTS, Shared, fit};
use crate::wire::{self, event_code, number};

/// Wakes the thread that draws.
#[derive(Default)]
struct Signal {
    is_set: Mutex<bool>,
    wait: Condvar,
}

impl Signal {
    fn set(&self) {
        *self.is_set.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wait.notify_all();
    }

    fn wait(&self, longest: Duration) {
        let mut is_set = self.is_set.lock().unwrap_or_else(PoisonError::into_inner);
        if !*is_set {
            is_set = self
                .wait
                .wait_timeout(is_set, longest)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *is_set = false;
    }
}

/// Where the answers go. The program is gone when this fails, and then so is this process.
#[derive(Clone)]
struct Out(Arc<Mutex<io::Stdout>>);

impl Out {
    fn say(&self, words: &[&[u8]]) {
        let mut out = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if wire::write(&mut *out, words).is_err() {
            std::process::exit(0);
        }
    }
}

/// What the thread that draws and the thread that listens share.
struct State {
    /// The pictures that the program still reads, one bit for each place.
    held: AtomicU8,
    /// The size to draw, width above and height below.
    size: AtomicU64,
    is_over: AtomicBool,
}

const FIRST_SIZE: (u32, u32) = (320, 180);

fn pack(width: u32, height: u32) -> u64 {
    u64::from(width) << 32 | u64::from(height)
}

fn unpack(size: u64) -> (u32, u32) {
    let bytes = size.to_be_bytes();
    let part = |range: std::ops::Range<usize>| {
        bytes
            .get(range)
            .and_then(|part| part.try_into().ok())
            .map_or(0, u32::from_be_bytes)
    };
    (part(0..4), part(4..8))
}

/// Draws and reports until the program is gone.
fn draw(
    mut player: Player,
    mut renderer: Renderer,
    pictures: &Shared,
    out: &Out,
    state: &State,
    signal: &Signal,
) {
    let mut drawn = (0, 0);
    let mut is_due = true;
    while !state.is_over.load(Ordering::Acquire) {
        signal.wait(Duration::from_secs(2));
        while let Some(event) = player.next_event(0.0) {
            if let Some(code) = event_code(event) {
                out.say(&[b"event", &[code]]);
            }
        }
        let size = unpack(state.size.load(Ordering::Acquire));
        is_due |= renderer.has_new() || size != drawn;
        if !is_due {
            continue;
        }
        let held = state.held.load(Ordering::Acquire);
        let Some(slot) = (0..SLOTS).find(|slot| held & (1 << slot) == 0) else {
            continue;
        };
        let (width, height) = size;
        let mut result = Ok(());
        let is_there = pictures.write(slot, width, height, |pixels| {
            result = renderer.draw(Frame::Memory {
                pixels,
                width: width as usize,
                height: height as usize,
            });
        });
        is_due = false;
        drawn = size;
        if is_there && result.is_ok() {
            state.held.fetch_or(1 << slot, Ordering::AcqRel);
            out.say(&[
                b"frame",
                slot.to_string().as_bytes(),
                width.to_string().as_bytes(),
                height.to_string().as_bytes(),
            ]);
        }
    }
}

fn text(word: &[u8]) -> String {
    String::from_utf8_lossy(word).into_owned()
}

/// Answers one message of the program.
fn answer(player: &Player, out: &Out, state: &State, signal: &Signal, message: &[Vec<u8>]) {
    let words: Vec<&[u8]> = message.iter().map(Vec::as_slice).collect();
    match words.as_slice() {
        [b"ping", id] => out.say(&[b"reply", id, b"ok"]),
        #[cfg(debug_assertions)]
        [b"attempts", id, name] => {
            let done =
                sandbox::attempts(&text(name)).map(|is_done| if is_done { b"1" } else { b"0" });
            out.say(&[b"reply", id, done[0], done[1], done[2], done[3]]);
        }
        [b"get", id, name] => {
            let value = player.get(&text(name));
            out.say(&[b"reply", id, &value_word(value)]);
        }
        [b"many", id, names @ ..] => {
            let values: Vec<Vec<u8>> = names
                .iter()
                .map(|name| value_word(player.get(&text(name))))
                .collect();
            let mut reply: Vec<&[u8]> = vec![b"reply", id];
            reply.extend(values.iter().map(Vec::as_slice));
            out.say(&reply);
        }
        [b"set", id, name, value] => match player.set(&text(name), &text(value)) {
            Ok(()) => out.say(&[b"reply", id, b"ok"]),
            Err(error) => out.say(&[b"reply", id, b"error", error.to_string().as_bytes()]),
        },
        [b"cmd", command @ ..] if !command.is_empty() => {
            let command: Vec<String> = command.iter().map(|word| text(word)).collect();
            let command: Vec<&str> = command.iter().map(String::as_str).collect();
            let _ = player.send_command(&command);
        }
        [b"size", width, height] => {
            if let (Some(width), Some(height)) = (number(width), number(height)) {
                let (width, height) = fit(width, height);
                state.size.store(pack(width, height), Ordering::Release);
                signal.set();
            }
        }
        [b"ack", slot] => {
            if let Some(slot) = number(slot).filter(|slot| (*slot as usize) < SLOTS) {
                state.held.fetch_and(!(1 << slot), Ordering::AcqRel);
                signal.set();
            }
        }
        _ => {}
    }
}

/// One value, which is empty when there is none: a one for what is there, and a zero before it for what is not.
fn value_word(value: Option<String>) -> Vec<u8> {
    value.map_or_else(
        || vec![0],
        |value| {
            let mut word = vec![1];
            word.extend(value.bytes());
            word
        },
    )
}

/// Starts as the program asked and does what it says, until it hangs up. `arguments` hold the file with the pictures.
///
/// It does not go on unless the rights are taken away, when the program asks for that.
pub fn run(arguments: &[String]) -> ExitCode {
    match serve(arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            let out = Out(Arc::new(Mutex::new(io::stdout())));
            out.say(&[b"failed", reason.as_bytes()]);
            ExitCode::FAILURE
        }
    }
}

fn serve(arguments: &[String]) -> Result<(), String> {
    sandbox::end_quietly_on_faults();
    let [place] = arguments else {
        return Err("it is started with the file of the pictures".to_owned());
    };
    // The folder where the program was started is of no use here, and may be one of the person's.
    let _ = std::env::set_current_dir("/");
    let pictures = Arc::new(Shared::open(Path::new(place)).map_err(|error| error.to_string())?);
    let mut input = io::stdin().lock();
    let first = wire::read(&mut input).map_err(|error| error.to_string())?;
    let [command, is_sandboxed, port, options @ ..] = first.as_slice() else {
        return Err("it was not told how to start".to_owned());
    };
    if command != b"start" || options.len() % 2 != 0 {
        return Err("it was not told how to start".to_owned());
    }
    let port = number(port).and_then(|port| u16::try_from(port).ok());
    let options: Vec<(String, String)> = options
        .chunks(2)
        .map(|pair| (text(&pair[0]), text(&pair[1])))
        .collect();
    let options: Vec<(&str, &str)> = options
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let library = Arc::new(Library::load().map_err(|error| error.to_string())?);
    let signal = Arc::new(Signal::default());
    let player = {
        let signal = Arc::clone(&signal);
        Player::new(library, &options, move || signal.set()).map_err(|error| error.to_string())?
    };
    let renderer = {
        let signal = Arc::clone(&signal);
        Renderer::new(&player, &Target::Memory, move || signal.set())
            .map_err(|error| error.to_string())?
    };
    if is_sandboxed.as_slice() == b"1" {
        let port = port.ok_or("it was not told which port to use")?;
        sandbox::enter(port)
            .map_err(|reason| format!("the rights are not taken away: {reason}"))?;
    }
    let out = Out(Arc::new(Mutex::new(io::stdout())));
    let state = Arc::new(State {
        held: AtomicU8::new(0),
        size: AtomicU64::new(pack(FIRST_SIZE.0, FIRST_SIZE.1)),
        is_over: AtomicBool::new(false),
    });
    let drawing = {
        let (player, pictures, out, state, signal) = (
            player.clone(),
            Arc::clone(&pictures),
            out.clone(),
            Arc::clone(&state),
            Arc::clone(&signal),
        );
        std::thread::Builder::new()
            .name("drawing".to_owned())
            .spawn(move || draw(player, renderer, &pictures, &out, &state, &signal))
            .map_err(|error| error.to_string())?
    };
    out.say(&[b"ready"]);
    while let Ok(message) = wire::read(&mut input) {
        if message.first().is_some_and(|word| word == b"quit") {
            break;
        }
        answer(&player, &out, &state, &signal, &message);
    }
    state.is_over.store(true, Ordering::Release);
    signal.set();
    let _ = drawing.join();
    let _ = io::stdout().flush();
    Ok(())
}
