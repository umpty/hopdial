//! A safe layer over libmpv, which reads, decodes and draws.
//!
//! The library is loaded when the program runs and not linked, so anybody can put another build of it in its place, and
//! a system without it gets a message instead of a program that does not start.

mod library;
mod player;
mod render;
mod screen;

pub use library::{Library, LoadError, is_installed, prepare};
pub use player::{End, Event, Player, PlayerError};
pub use render::{Frame, Lookup, Renderer, Target};
pub use screen::Screen;
