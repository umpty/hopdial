use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Sender, channel};

/// Keeps the display on while there is something to see.
///
/// The system is asked from a thread of its own. On Linux it answers over D-Bus, where an answer can stay away, and
/// where keepawake panics when the connection is gone. Neither may reach the window or what plays.
pub(crate) struct Awake {
    orders: Sender<bool>,
    is_wanted: bool,
}

impl Awake {
    pub(crate) fn new() -> Self {
        Self::with(|| {
            keepawake::Builder::default()
                .display(true)
                .reason("Playing")
                .app_name("hopdial")
                .app_reverse_domain("io.github.umpty.hopdial")
                .create()
                .ok()
        })
    }

    /// `make` asks for the display. Dropping what it gives lets go of it.
    fn with<Hold: 'static>(mut make: impl FnMut() -> Option<Hold> + Send + 'static) -> Self {
        let (orders, inbox) = channel::<bool>();
        // Without the thread the display follows the settings of the system.
        let _ = std::thread::Builder::new()
            .name("awake".to_owned())
            .spawn(move || {
                let mut held = None;
                while let Ok(mut wanted) = inbox.recv() {
                    while let Ok(later) = inbox.try_recv() {
                        wanted = later;
                    }
                    if !wanted {
                        let _ = catch_unwind(AssertUnwindSafe(|| drop(held.take())));
                    } else if held.is_none() {
                        held = catch_unwind(AssertUnwindSafe(&mut make)).unwrap_or(None);
                    }
                }
            });
        Self {
            orders,
            is_wanted: false,
        }
    }

    /// Never waits.
    pub(crate) fn want(&mut self, is_wanted: bool) {
        if self.is_wanted != is_wanted {
            self.is_wanted = is_wanted;
            let _ = self.orders.send(is_wanted);
        }
    }
}

#[cfg(test)]
mod tests;
