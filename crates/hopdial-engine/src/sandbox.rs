#![expect(unsafe_code, reason = "asks the system to restrict this process")]

//! Takes every right from the process of the decoder, except those that playing needs.

/// The message "failed" with the reason "fault", as `wire` writes it.
const FAULT: [u8; 27] = *b"\x17\0\0\0\x02\0\0\0\x06\0\0\0failed\x05\0\0\0fault";

extern "C" fn end_quietly(_: libc::c_int) {
    // SAFETY: writes bytes that are there, and ends the process at once. Both are allowed in a handler of a signal.
    unsafe {
        libc::write(1, FAULT.as_ptr().cast(), FAULT.len());
        libc::_exit(70)
    }
}

/// Lets this process end by itself where it would crash. A fault in a decoder has to cost one decoder, not a report to
/// the person that a program quit unexpectedly: the program starts another.
pub(crate) fn end_quietly_on_faults() {
    for signal in [
        libc::SIGABRT,
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGTRAP,
        libc::SIGFPE,
    ] {
        // SAFETY: the handler only ends the process.
        unsafe {
            libc::signal(
                signal,
                end_quietly as extern "C" fn(libc::c_int) as libc::sighandler_t,
            )
        };
    }
}

/// Tries what a decoder may never do, and says what went through: writing a file among the temporary ones, writing one
/// where crash dumps go, starting a copy of itself, and starting another program. Only in builds for tests.
#[cfg(debug_assertions)]
pub(crate) fn attempts(name: &str) -> [bool; 4] {
    let writes = |path: std::path::PathBuf| {
        let is_made = std::fs::write(&path, b"x").is_ok();
        let _ = std::fs::remove_file(path);
        is_made
    };
    // SAFETY: the child does nothing but end itself, which is allowed after a fork of a program with threads.
    let forks = unsafe {
        match libc::fork() {
            0 => libc::_exit(0),
            -1 => false,
            child => {
                libc::waitpid(child, std::ptr::null_mut(), 0);
                true
            }
        }
    };
    [
        writes(std::env::temp_dir().join(name)),
        writes(std::path::Path::new("/cores").join(name)),
        forks,
        std::process::Command::new("/usr/bin/true").status().is_ok(),
    ]
}

/// Restricts this process for good. It may then read nothing of the person's files, write nothing, start no process, and
/// call no address except the relay on this machine, at `port`.
#[cfg(target_os = "macos")]
pub(crate) fn enter(port: u16) -> Result<(), String> {
    use std::ffi::{CStr, CString, c_char, c_int};

    unsafe extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(error: *mut c_char);
    }

    let profile = CString::new(profile(port, &own_folder()?)).map_err(|error| error.to_string())?;
    let mut error = std::ptr::null_mut();
    // SAFETY: the profile ends in zero and lives during the call. With flags of zero it is the text of a profile.
    let result = unsafe { sandbox_init(profile.as_ptr(), 0, &raw mut error) };
    if result == 0 {
        return Ok(());
    }
    let reason = if error.is_null() {
        "the sandbox does not start".to_owned()
    } else {
        // SAFETY: the system gives a text that ends in zero, which is ours until it is freed.
        let reason = unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: the text came from the system and is not used after this.
        unsafe { sandbox_free_error(error) };
        reason
    };
    Err(reason)
}

/// There is no way to take the rights away on this system yet.
#[cfg(not(target_os = "macos"))]
pub(crate) fn enter(_port: u16) -> Result<(), String> {
    Err("this system has no sandbox for the decoder".to_owned())
}

/// What the system looks at to know which program this is: the package of the program, or the folder it is in.
#[cfg(target_os = "macos")]
fn own_folder() -> Result<String, String> {
    let program = std::env::current_exe()
        .and_then(|program| program.canonicalize())
        .map_err(|error| error.to_string())?;
    let mut folders = program.ancestors().skip(1);
    let own = folders.next().ok_or("the program has no folder")?;
    let package = folders
        .next()
        .zip(folders.next())
        .filter(|(contents, package)| {
            own.ends_with("Contents/MacOS")
                && contents.ends_with("Contents")
                && package
                    .extension()
                    .is_some_and(|extension| extension == "app")
        })
        .map(|(_, package)| package);
    let folder = package
        .unwrap_or(own)
        .to_str()
        .ok_or("the folder has a strange name")?;
    if folder
        .chars()
        .any(|letter| letter == '"' || letter == '\\' || letter.is_control())
    {
        return Err("the folder has a strange name".to_owned());
    }
    Ok(folder.to_owned())
}

#[cfg(target_os = "macos")]
fn profile(port: u16, folder: &str) -> String {
    include_str!("sandbox.sb")
        .replace("PORT", &port.to_string())
        .replace("FOLDER", folder)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    /// What every sandbox of macOS gets lets a file be made where crash dumps go. Only a rule for the same operation
    /// takes that back, and on a Mac where nobody may write there no attempt can show it.
    #[test]
    fn takes_back_the_place_of_crash_dumps() {
        let profile = super::profile(1, "/Applications/hopdial.app");
        assert!(profile.contains(r#"(deny file-write-create (prefix "/cores/"))"#));
    }
}
