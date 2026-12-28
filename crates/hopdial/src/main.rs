#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

const NAME: &str = "hopdial";
const HELP: &str = "\
usage: hopdial [--help] [--version] [file or address]

Plays live television from a playlist and any video file.

exit codes: 0 done, 1 failed, 2 wrong usage
example: hopdial television.m3u
";

/// What was asked for.
#[derive(Debug, PartialEq, Eq)]
enum Wish {
    Help,
    Version,
    Open(Option<String>),
}

fn read(arguments: &[String]) -> Result<Wish, &str> {
    let mut open = None;
    let mut has_options = true;
    for argument in arguments {
        match argument.as_str() {
            "--" if has_options => has_options = false,
            "--help" | "-h" if has_options => return Ok(Wish::Help),
            "--version" if has_options => return Ok(Wish::Version),
            // macOS gives this to a program that is opened from the Finder in some cases.
            option if has_options && option.starts_with("-psn_") => {}
            option if has_options && option.starts_with('-') => return Err(argument),
            _ if open.is_some() => return Err(argument),
            name => open = Some(name.to_owned()),
        }
    }
    Ok(Wish::Open(open))
}

fn main() -> ExitCode {
    hopdial_app::prepare();
    let arguments: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let (mut out, mut err) = (io::stdout().lock(), io::stderr());
    match read(&arguments) {
        Ok(Wish::Help) => finish(&write!(out, "{HELP}"), &mut err),
        Ok(Wish::Version) => finish(&writeln!(out, "{}", env!("CARGO_PKG_VERSION")), &mut err),
        Ok(Wish::Open(open)) => match hopdial_app::run(open) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let _ = writeln!(err, "{NAME}: {error}");
                if !err.is_terminal() {
                    hopdial_app::tell(&error);
                }
                ExitCode::from(1)
            }
        },
        Err(argument) => {
            // What is typed may be an address with a login in it, so only a plain option is repeated.
            let is_plain = argument.starts_with('-')
                && argument
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-');
            let shown = if is_plain {
                format!(" {argument:?}")
            } else {
                String::new()
            };
            let _ = write!(err, "{NAME}: unexpected argument{shown}\n{HELP}");
            ExitCode::from(2)
        }
    }
}

fn finish(result: &io::Result<()>, err: &mut impl Write) -> ExitCode {
    match result {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            let _ = writeln!(err, "{NAME}: {error}");
            ExitCode::from(1)
        }
        _ => ExitCode::SUCCESS,
    }
}
