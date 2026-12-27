//! The media keys of a keyboard or a headset, and what the system shows of what plays: MPRIS on Linux, Now Playing on
//! macOS, and the media controls of Windows.

#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod system;

use std::time::{Duration, Instant};

use raw_window_handle::RawWindowHandle;

/// What somebody asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Press {
    /// Go on.
    Play,
    /// Stand still.
    Pause,
    /// One or the other.
    Toggle,
    /// End it.
    Stop,
    /// The channel after this one.
    Next,
    /// The channel before this one.
    Previous,
    /// Go to a moment, in seconds.
    Seek(f64),
    /// Go on or back by some seconds.
    SeekBy(f64),
    /// Bring the window to the front.
    Raise,
    /// Close the window.
    Quit,
}

/// What it does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Motion {
    /// Nothing is open.
    #[default]
    Stopped,
    /// It stands still.
    Paused,
    /// It plays.
    Playing,
}

/// What plays. Other programs can read this, so it never holds an address.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    /// The name of the channel or the film.
    pub title: String,
    /// What is on there, or nothing.
    pub detail: String,
    /// What it does.
    pub motion: Motion,
    /// Seconds from the start.
    pub position: f64,
    /// Seconds from the start to the end, or 0 for what has no end.
    pub length: f64,
}

/// A system counts on by itself. Only when it is further off than this it has to be told.
const FURTHEST: f64 = 2.0;

/// The keys, as long as this lives.
pub struct Keys {
    system: system::System,
    shown: Scene,
    since: Instant,
}

impl Keys {
    /// Asks the system for the keys. `heard` is called from any thread. Gives nothing where the system has no such
    /// thing.
    ///
    /// To be made and used on the thread of the window.
    pub fn new(
        window: Option<RawWindowHandle>,
        heard: impl Fn(Press) + Send + Sync + 'static,
    ) -> Option<Self> {
        Some(Self {
            system: system::System::new(window, heard)?,
            shown: Scene::default(),
            since: Instant::now(),
        })
    }

    /// Shows what plays. Can be called all the time: the system is only told what is new to it.
    pub fn show(&mut self, scene: Scene) {
        if is_new(&self.shown, &scene, self.since.elapsed()) {
            self.system.show(&scene);
            self.shown = scene;
            self.since = Instant::now();
        }
    }
}

fn is_new(shown: &Scene, scene: &Scene, since: Duration) -> bool {
    let passed = if shown.motion == Motion::Playing {
        since.as_secs_f64()
    } else {
        0.0
    };
    let is_elsewhere =
        scene.length > 0.0 && (shown.position + passed - scene.position).abs() > FURTHEST;
    is_elsewhere
        || (&shown.title, &shown.detail, shown.motion)
            != (&scene.title, &scene.detail, scene.motion)
        || (shown.length - scene.length).abs() > 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_is_told_only_what_it_cannot_know() {
        let film = Scene {
            title: "A film".into(),
            motion: Motion::Playing,
            position: 100.0,
            length: 5000.0,
            ..Scene::default()
        };
        let at = |position| Scene {
            position,
            ..film.clone()
        };
        let ten = Duration::from_secs(10);
        assert!(!is_new(&film, &at(110.4), ten));
        assert!(is_new(&film, &at(300.0), ten));
        assert!(is_new(&film, &at(100.0), ten), "it stood still");
        let paused = Scene {
            motion: Motion::Paused,
            ..film.clone()
        };
        assert!(is_new(&film, &paused, Duration::ZERO));
        assert!(!is_new(&paused, &paused, ten));
        // What is live has no place to be at.
        let live = Scene {
            length: 0.0,
            ..film.clone()
        };
        let later = Scene {
            position: 9000.0,
            ..live.clone()
        };
        assert!(!is_new(&live, &later, ten));
    }
}
