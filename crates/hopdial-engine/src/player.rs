#![expect(unsafe_code, reason = "calls the client interface of libmpv")]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::Arc;

use crate::library::{Handle, Library, RawEnd};

const OPTION_NOT_FOUND: c_int = -5;

/// What the engine must not do by itself: read settings and scripts of another player, take keys, look for files that
/// belong to a video, or follow what a video or a list names. Builds that lack one of these lack what it switches.
const SWITCHED_OFF: [(&str, &str); 15] = [
    ("config", "no"),
    ("load-scripts", "no"),
    ("ytdl", "no"),
    ("osc", "no"),
    ("terminal", "no"),
    ("input-default-bindings", "no"),
    ("input-vo-keyboard", "no"),
    ("input-media-keys", "no"),
    ("load-unsafe-playlists", "no"),
    ("access-references", "no"),
    ("ordered-chapters", "no"),
    ("sub-auto", "no"),
    ("audio-file-auto", "no"),
    ("cover-art-auto", "no"),
    ("resume-playback", "no"),
];

/// Something the engine refused.
#[derive(Debug, Clone, thiserror::Error)]
pub enum PlayerError {
    /// It could not be started.
    #[error("the engine does not start")]
    Start,
    /// It gave a reason. What it was asked is not part of the message, because it can hold an address.
    #[error("the engine refused {0}: {1}")]
    Refused(String, String),
}

/// How something ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// It came to its end.
    Finished,
    /// It was asked to stop, or something else took its place.
    Stopped,
    /// It could not be read or played.
    Failed,
}

/// Something that happened in the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Something was opened and its tracks are known.
    Loaded,
    /// The picture and the sound begin, after opening or after a jump.
    Started,
    /// Something ended.
    Ended(End),
    /// The size or the form of the picture changed.
    Picture,
    /// Something that is not of interest.
    Other,
}

pub(crate) struct Core {
    pub(crate) library: Arc<Library>,
    pub(crate) handle: Handle,
    wake: Box<Wake>,
}

pub(crate) struct Wake(pub(crate) Box<dyn Fn() + Send + Sync>);

pub(crate) unsafe extern "C" fn wake(data: *mut c_void) {
    // SAFETY: `data` is the box that lives until the callback was taken away.
    let wake = unsafe { &*data.cast::<Wake>() };
    (wake.0)();
}

// SAFETY: every function of the client interface may be called from any thread. The one exception, waiting for
// events, needs `&mut Player`.
unsafe impl Send for Core {}
// SAFETY: as above.
unsafe impl Sync for Core {}

impl Drop for Core {
    fn drop(&mut self) {
        // SAFETY: the handle is alive, and nothing uses it after this.
        unsafe {
            (self.library.functions.mpv_set_wakeup_callback)(self.handle, None, ptr::null_mut());
            (self.library.functions.mpv_terminate_destroy)(self.handle);
        }
        let _ = &self.wake;
    }
}

/// One player. A clone is the same player, so that one thread can wait for events while others use it. Only one of them
/// may wait for events.
#[derive(Clone)]
pub struct Player {
    pub(crate) core: Arc<Core>,
}

fn text(words: &str) -> CString {
    // Nothing that is said to the engine holds a zero. If it does, what comes before it is said.
    CString::new(words).unwrap_or_else(|error| {
        let end = error.nul_position();
        CString::new(&error.into_vec()[..end]).unwrap_or_default()
    })
}

impl Player {
    /// Starts a player with options. `wake` is called from any thread when there are events.
    pub fn new(
        library: Arc<Library>,
        options: &[(&str, &str)],
        wake_up: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, PlayerError> {
        // SAFETY: the function takes nothing.
        let handle = unsafe { (library.functions.mpv_create)() };
        if handle.is_null() {
            return Err(PlayerError::Start);
        }
        let core = Core {
            library,
            handle,
            wake: Box::new(Wake(Box::new(wake_up))),
        };
        let functions = &core.library.functions;
        let off = SWITCHED_OFF.iter().map(|option| (option, true));
        for ((name, value), may_lack) in off.chain(options.iter().map(|option| (option, false))) {
            // SAFETY: both texts end in zero and live during the call.
            let result = unsafe {
                (functions.mpv_set_option_string)(handle, text(name).as_ptr(), text(value).as_ptr())
            };
            if !(may_lack && result == OPTION_NOT_FOUND) {
                core.check(name, result)?;
            }
        }
        // SAFETY: the handle was made above and is not in use yet. The box lives as long as the handle.
        unsafe {
            core.check("to start", (functions.mpv_initialize)(handle))?;
            let data = ptr::from_ref::<Wake>(&core.wake).cast_mut().cast();
            (functions.mpv_set_wakeup_callback)(handle, Some(wake), data);
        }
        Ok(Self {
            core: Arc::new(core),
        })
    }

    /// Gives a command and waits until it was taken.
    pub fn command(&self, words: &[&str]) -> Result<(), PlayerError> {
        self.send(words, |handle, words| {
            // SAFETY: `words` is a list of texts that ends with a null, and lives during the call.
            unsafe { (self.core.library.functions.mpv_command)(handle, words) }
        })
    }

    /// Gives a command and does not wait for it.
    pub fn send_command(&self, words: &[&str]) -> Result<(), PlayerError> {
        self.send(words, |handle, words| {
            // SAFETY: as in `command`; the engine copies the texts before it returns.
            unsafe { (self.core.library.functions.mpv_command_async)(handle, 0, words) }
        })
    }

    fn send(
        &self,
        words: &[&str],
        call: impl Fn(Handle, *mut *const c_char) -> c_int,
    ) -> Result<(), PlayerError> {
        let owned: Vec<CString> = words.iter().map(|word| text(word)).collect();
        let mut pointers: Vec<*const c_char> = owned.iter().map(|word| word.as_ptr()).collect();
        pointers.push(ptr::null());
        self.core.check(
            words.first().unwrap_or(&""),
            call(self.core.handle, pointers.as_mut_ptr()),
        )
    }

    /// Changes a property.
    pub fn set(&self, name: &str, value: &str) -> Result<(), PlayerError> {
        // SAFETY: both texts end in zero and live during the call.
        let result = unsafe {
            (self.core.library.functions.mpv_set_property_string)(
                self.core.handle,
                text(name).as_ptr(),
                text(value).as_ptr(),
            )
        };
        self.core.check(name, result)
    }

    /// Reads a property. A property with parts comes as JSON.
    pub fn get(&self, name: &str) -> Option<String> {
        let functions = &self.core.library.functions;
        // SAFETY: the name ends in zero. The result is null or a text that is ours until it is freed.
        unsafe {
            let value = (functions.mpv_get_property_string)(self.core.handle, text(name).as_ptr());
            if value.is_null() {
                return None;
            }
            let result = CStr::from_ptr(value).to_string_lossy().into_owned();
            (functions.mpv_free)(value.cast());
            Some(result)
        }
    }

    /// Reads a property that is a number.
    pub fn number(&self, name: &str) -> Option<f64> {
        self.get(name)?.parse().ok()
    }

    /// Takes the next event, and waits at most `seconds` for it.
    pub fn next_event(&mut self, seconds: f64) -> Option<Event> {
        // SAFETY: only this function waits for events, and it needs the player for itself. The event is valid until the
        // next call, and everything of it is copied before.
        unsafe {
            let event = &*(self.core.library.functions.mpv_wait_event)(self.core.handle, seconds);
            Some(match event.id {
                0 => return None,
                7 => {
                    let reason = event
                        .data
                        .cast::<RawEnd>()
                        .as_ref()
                        .map_or(4, |end| end.reason);
                    match reason {
                        0 => Event::Ended(End::Finished),
                        4 => Event::Ended(End::Failed),
                        _ => Event::Ended(End::Stopped),
                    }
                }
                8 => Event::Loaded,
                17 => Event::Picture,
                21 => Event::Started,
                _ => Event::Other,
            })
        }
    }
}

impl Core {
    pub(crate) fn check(&self, what: &str, result: c_int) -> Result<(), PlayerError> {
        if result < 0 {
            return Err(PlayerError::Refused(
                what.to_owned(),
                self.library.describe(result),
            ));
        }
        Ok(())
    }
}
