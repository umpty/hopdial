//! The interface of hopdial and what holds it together.

#![forbid(unsafe_code)]

mod awake;
mod deck;
mod files;
mod load;
mod model;
mod pictures;
mod theme;
mod view;
mod window;

pub use hopdial_engine::prepare;
pub use window::{run, tell};
