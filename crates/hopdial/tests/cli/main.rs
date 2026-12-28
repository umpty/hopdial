use std::process::{Command, Output};

/// Nothing here opens a window: without an engine the program ends before that.
fn run(arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hopdial"));
    command.args(arguments).env("HOPDIAL_SILENT", "1").env(
        "HOPDIAL_LIBMPV",
        if cfg!(windows) {
            "C:\\nothing\\mpv.dll"
        } else {
            "/nothing/mpv"
        },
    );
    command.output().expect("the test is set up right")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("the test is set up right")
}

#[test]
fn answers_options() {
    let version = run(&["--version"]);
    assert_eq!(
        (version.status.code(), text(&version.stdout).trim()),
        (Some(0), env!("CARGO_PKG_VERSION"))
    );
    for option in ["--help", "-h"] {
        let help = run(&[option]);
        assert_eq!(help.status.code(), Some(0));
        assert!(text(&help.stdout).starts_with("usage: hopdial"));
    }
}

#[test]
fn refuses_what_it_does_not_know() {
    for arguments in [&["--fast"][..], &["one", "two"], &["--", "one", "two"]] {
        let refused = run(arguments);
        assert_eq!(refused.status.code(), Some(2));
        assert!(text(&refused.stderr).starts_with("hopdial: unexpected argument"));
        assert_eq!(refused.stdout, [] as [u8; 0]);
    }
}

#[test]
fn says_when_there_is_no_engine() {
    let failed = run(&["film.mkv"]);
    assert_eq!(failed.status.code(), Some(1));
    let words = text(&failed.stderr);
    assert!(
        words.starts_with("hopdial: libmpv is not installed. Install "),
        "{words}"
    );
}

#[test]
#[cfg(target_os = "linux")]
fn says_when_there_is_no_screen() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hopdial"));
    command.env("HOPDIAL_SILENT", "1");
    for name in ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
        command.env_remove(name);
    }
    let failed = command.output().expect("the test is set up right");
    assert_eq!(failed.status.code(), Some(1));
    assert_eq!(
        text(&failed.stderr),
        "hopdial: There is no screen to open a window on\n"
    );
}

#[test]
fn an_unexpected_argument_never_echoes_a_login() {
    for arguments in [
        &[
            "one",
            "http://user:SECRET@tv.example/get.php?password=SECRET",
        ][..],
        &["--url=http://user:SECRET@tv.example/"],
        &["--", "one", "http://tv.example/live/user/SECRET/1.ts"],
    ] {
        let refused = run(arguments);
        assert_eq!(refused.status.code(), Some(2));
        let words = text(&refused.stderr);
        assert!(words.starts_with("hopdial: unexpected argument"), "{words}");
        assert!(!words.contains("SECRET"), "{words}");
    }
}
