//! A safe layer over libmpv, which reads, decodes and draws.
//!
//! The library is loaded when the program runs and not linked, so anybody can put another build of it in its place, and
//! a system without it gets a message instead of a program that does not start.

#[cfg(unix)]
mod decoder;
mod library;
mod mpv;
mod player;
#[cfg(unix)]
mod remote;
#[cfg(unix)]
mod remote_screen;
mod render;
#[cfg(unix)]
mod sandbox;
mod screen;
#[cfg(unix)]
mod shared;
#[cfg(unix)]
mod wire;

#[cfg(unix)]
pub use decoder::run as run_decoder;
pub use library::{Library, LoadError, is_installed, prepare};
pub use mpv::Mpv;
pub use player::{End, Event, Player, PlayerError};
#[cfg(unix)]
pub use remote::{Remote, Settings, decoder_program};
#[cfg(unix)]
pub use remote_screen::RemoteScreen;
pub use render::{Frame, Lookup, Renderer, Target};
pub use screen::Screen;
