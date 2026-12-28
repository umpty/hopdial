#![expect(unsafe_code, reason = "loads a library and names the functions in it")]

use std::ffi::{CStr, c_char, c_int, c_ulong, c_void};
use std::path::{Path, PathBuf};

/// The oldest interface that has everything that is used here: that of mpv 0.35.
const OLDEST: (c_ulong, c_ulong) = (2, 0);

/// Why there is no engine.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// It is in none of the places.
    #[error("libmpv is not installed")]
    Missing,
    /// It is there, and is not what is needed.
    #[error("libmpv {0}.{1} is too old")]
    TooOld(c_ulong, c_ulong),
    /// It is there, and does not have a function.
    #[error("libmpv cannot be used: {0}")]
    Unusable(#[from] libloading::Error),
}

pub(crate) type Handle = *mut c_void;

#[repr(C)]
pub(crate) struct RawEvent {
    pub(crate) id: c_int,
    pub(crate) error: c_int,
    pub(crate) userdata: u64,
    pub(crate) data: *mut c_void,
}

#[repr(C)]
pub(crate) struct RawEnd {
    pub(crate) reason: c_int,
    pub(crate) error: c_int,
    pub(crate) entry: i64,
}

#[repr(C)]
pub(crate) struct RawParam {
    pub(crate) kind: c_int,
    pub(crate) data: *mut c_void,
}

pub(crate) type Callback = unsafe extern "C" fn(*mut c_void);

macro_rules! functions {
    ($($name:ident: fn($($argument:ty),*) $(-> $result:ty)?;)*) => {
        pub(crate) struct Functions {
            $(pub(crate) $name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
        }

        impl Functions {
            /// # Safety
            ///
            /// `library` is libmpv with a major version of 2.
            unsafe fn find(library: &libloading::Library) -> Result<Self, libloading::Error> {
                Ok(Self {
                    // SAFETY: the types are those of client.h and render.h, which stay the same within a major version.
                    $($name: *unsafe { library.get(concat!(stringify!($name), "\0").as_bytes()) }?,)*
                })
            }
        }
    };
}

functions! {
    mpv_error_string: fn(c_int) -> *const c_char;
    mpv_free: fn(*mut c_void);
    mpv_create: fn() -> Handle;
    mpv_initialize: fn(Handle) -> c_int;
    mpv_terminate_destroy: fn(Handle);
    mpv_set_option_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    mpv_command: fn(Handle, *mut *const c_char) -> c_int;
    mpv_command_async: fn(Handle, u64, *mut *const c_char) -> c_int;
    mpv_set_property_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    mpv_get_property_string: fn(Handle, *const c_char) -> *mut c_char;
    mpv_wait_event: fn(Handle, f64) -> *mut RawEvent;
    mpv_set_wakeup_callback: fn(Handle, Option<Callback>, *mut c_void);
    mpv_render_context_create: fn(*mut Handle, Handle, *mut RawParam) -> c_int;
    mpv_render_context_set_update_callback: fn(Handle, Option<Callback>, *mut c_void);
    mpv_render_context_update: fn(Handle) -> u64;
    mpv_render_context_render: fn(Handle, *mut RawParam) -> c_int;
    mpv_render_context_report_swap: fn(Handle);
    mpv_render_context_free: fn(Handle);
}

/// Tells the engine that this machine is reached without a proxy: the relay is here, and a proxy of the person is for
/// the internet.
///
/// Has to be the first thing that a program does, before it starts a thread.
pub fn prepare() {
    for name in ["no_proxy", "NO_PROXY"] {
        let mut hosts = std::env::var(name).unwrap_or_default();
        if !hosts.split(',').any(|host| host.trim() == "127.0.0.1") {
            if !hosts.is_empty() {
                hosts.push(',');
            }
            hosts.push_str("127.0.0.1");
            // SAFETY: nothing else reads or changes the environment, because the program has one thread yet.
            unsafe { std::env::set_var(name, hosts) };
        }
    }
}

/// The loaded library.
pub struct Library {
    pub(crate) functions: Functions,
    // The functions point into it.
    _library: libloading::Library,
}

impl Library {
    /// Looks for the library: first at `HOPDIAL_LIBMPV`, then in the package of the program, then where the system
    /// keeps its libraries.
    pub fn load() -> Result<Self, LoadError> {
        let mut failure = None;
        for place in places() {
            if place.is_absolute() && !place.exists() {
                continue;
            }
            match Self::open(&place) {
                Ok(library) => return Ok(library),
                Err(error) if place.is_absolute() || !matches!(error, LoadError::Unusable(_)) => {
                    failure = Some(error);
                }
                Err(_) => {}
            }
        }
        Err(failure.unwrap_or(LoadError::Missing))
    }

    /// Looks whether there is a library to load, without loading it.
    pub fn is_there() -> Result<(), LoadError> {
        if places()
            .iter()
            .any(|place| !place.is_absolute() || place.exists())
        {
            Ok(())
        } else {
            Err(LoadError::Missing)
        }
    }

    fn open(place: &Path) -> Result<Self, LoadError> {
        // SAFETY: libmpv does nothing when it is loaded that asks something of the program.
        let library = unsafe { libloading::Library::new(place) }?;
        // SAFETY: the function takes nothing and gives a number in every version there is.
        let version = unsafe {
            let version: libloading::Symbol<'_, unsafe extern "C" fn() -> c_ulong> =
                library.get(b"mpv_client_api_version\0")?;
            version()
        };
        let (major, minor) = (version >> 16, version & 0xffff);
        if major != OLDEST.0 || minor < OLDEST.1 {
            return Err(LoadError::TooOld(major, minor));
        }
        // SAFETY: the major version was just checked.
        let functions = unsafe { Functions::find(&library) }?;
        Ok(Self {
            functions,
            _library: library,
        })
    }

    pub(crate) fn describe(&self, error: c_int) -> String {
        // SAFETY: the library gives a constant text for every number.
        unsafe { CStr::from_ptr((self.functions.mpv_error_string)(error)) }
            .to_string_lossy()
            .into_owned()
    }
}

/// Where the packages have the library: next to the program, or where macOS and Linux have it.
fn beside(program: &Path, name: &str) -> Vec<PathBuf> {
    let Some(folder) = program.parent() else {
        return Vec::new();
    };
    ["", "../Frameworks", "../lib/hopdial"]
        .map(|way| folder.join(way).join(name))
        .into()
}

/// Whether the system has one of these libraries, for something else that loads it later and has no way to say that it
/// is missing.
pub fn is_installed(names: &[&str]) -> bool {
    names.iter().any(|name| {
        // SAFETY: only libraries of the system are named here, which do nothing when they are loaded.
        unsafe { libloading::Library::new(*name) }.is_ok()
    })
}

fn places() -> Vec<PathBuf> {
    if let Some(place) = std::env::var_os("HOPDIAL_LIBMPV") {
        return vec![place.into()];
    }
    let name = if cfg!(windows) {
        "libmpv-2.dll"
    } else if cfg!(target_os = "macos") {
        "libmpv.2.dylib"
    } else {
        "libmpv.so.2"
    };
    let mut places = std::env::current_exe()
        .and_then(|program| program.canonicalize())
        .map_or_default(|program| beside(&program, name));
    // On Windows a bare name is also looked for in the current folder, which anybody can fill.
    if !cfg!(windows) {
        places.push(name.into());
        if cfg!(target_os = "macos") {
            places.extend(
                ["/opt/homebrew/lib", "/usr/local/lib"]
                    .map(|folder| PathBuf::from(folder).join(name)),
            );
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_library_of_a_package() {
        let root = std::env::temp_dir().join(format!("hopdial-package-{}", std::process::id()));
        for (way, library) in [
            ("bin", "bin"),
            ("MacOS", "Frameworks"),
            ("bin", "lib/hopdial"),
        ] {
            let (program, library) = (root.join(way), root.join(library));
            std::fs::create_dir_all(&program).unwrap();
            std::fs::create_dir_all(&library).unwrap();
            let program = program.join("hopdial");
            std::fs::write(&program, "").unwrap();
            std::fs::write(library.join("engine"), "").unwrap();
            // Asked of the disk, because a way through a file is one on Windows alone.
            let found = beside(&program, "engine")
                .iter()
                .any(|place| place.is_file());
            std::fs::remove_dir_all(&root).unwrap();
            assert!(found, "{way}");
        }
    }
}
