use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use super::*;

const LONG: Duration = Duration::from_secs(20);

/// What was asked of the system.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Asked,
    LetGo,
}

struct Hold(Sender<Step>);

impl Drop for Hold {
    fn drop(&mut self) {
        let _ = self.0.send(Step::LetGo);
        panic!("the connection is gone");
    }
}

#[test]
fn a_system_that_is_gone_ends_nothing() {
    let (tell, steps) = channel();
    let mut awake = Awake::with(move || {
        let _ = tell.send(Step::Asked);
        Some(Hold(tell.clone()))
    });
    for _ in 0..3 {
        awake.want(true);
        assert_eq!(steps.recv_timeout(LONG), Ok(Step::Asked));
        awake.want(true);
        awake.want(false);
        assert_eq!(steps.recv_timeout(LONG), Ok(Step::LetGo));
    }
}

#[test]
fn a_system_that_does_not_answer_is_not_waited_for() {
    let (answer, answers) = channel::<()>();
    let (tell, asked) = channel();
    let mut awake = Awake::with(move || {
        let _ = tell.send(());
        answers.recv().ok()
    });
    awake.want(true);
    asked.recv_timeout(LONG).unwrap();
    // It is busy with the first one, and these come back all the same.
    for number in 0..100 {
        awake.want(number % 2 == 1);
    }
    awake.want(false);
    drop(answer);
    assert_eq!(
        asked.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout),
        "only the last wish counts"
    );
}

#[cfg(target_os = "linux")]
#[expect(clippy::used_underscore_binding, reason = "the macro of zbus does")]
mod bus {
    //! A bus that misbehaves, for a program that runs in a process of its own because the bus is named in its
    //! environment.

    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::Receiver;

    use zbus::blocking::connection::{Builder, Connection};

    use super::*;
    use crate::model::tests::Folder;

    struct Bus;

    #[expect(clippy::unused_self, reason = "the macro wants it")]
    #[zbus::interface(name = "org.freedesktop.DBus")]
    impl Bus {
        fn hello(&self) -> &'static str {
            ":1.1"
        }
        fn add_match(&self, _rule: &str) {}
        fn remove_match(&self, _rule: &str) {}
    }

    struct Saver(Sender<Step>);

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl Saver {
        fn inhibit(&self, _name: &str, _reason: &str) -> u32 {
            let _ = self.0.send(Step::Asked);
            7
        }
        fn un_inhibit(&self, cookie: u32) {
            if cookie == 7 {
                let _ = self.0.send(Step::LetGo);
            }
        }
    }

    struct Set {
        _folder: Folder,
        program: Child,
        words: BufReader<std::process::ChildStdout>,
        steps: Receiver<Step>,
        raw: UnixStream,
        _connection: Connection,
    }

    impl Set {
        fn new() -> Self {
            let folder = Folder::new();
            let path = folder.path().join("bus");
            let listener = UnixListener::bind(&path).unwrap();
            let mut program = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "awake::tests::bus::program",
                    "--ignored",
                    "--nocapture",
                ])
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={}", path.display()),
                )
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let words = BufReader::new(program.stdout.take().unwrap());
            let (stream, _) = listener.accept().unwrap();
            let raw = stream.try_clone().unwrap();
            let (tell, steps) = channel();
            let connection = Builder::async_io_unix_stream(stream)
                .server(zbus::Guid::generate())
                .unwrap()
                .p2p()
                .serve_at("/org/freedesktop/DBus", Bus)
                .unwrap()
                .serve_at("/org/freedesktop/ScreenSaver", Saver(tell))
                .unwrap()
                .build()
                .unwrap();
            Self {
                _folder: folder,
                program,
                words,
                steps,
                raw,
                _connection: connection,
            }
        }

        fn pauses(&mut self) {
            let input = self.program.stdin.as_mut().unwrap();
            input.write_all(b"pause\n").unwrap();
        }

        /// The program is still there, and its window was never kept waiting.
        fn goes_on(mut self) {
            let input = self.program.stdin.as_mut().unwrap();
            input.write_all(b"end\n").unwrap();
            let is_well = self
                .words
                .by_ref()
                .lines()
                .map_while(Result::ok)
                .any(|line| line.contains("all is well"));
            assert!(is_well);
            assert!(self.program.wait().unwrap().success());
        }
    }

    /// Not a test, but the program of those below.
    #[test]
    #[ignore = "it needs the bus of the other tests"]
    fn program() {
        let mut awake = Awake::new();
        awake.want(true);
        let mut lines = std::io::stdin().lines();
        assert_eq!(lines.next().unwrap().unwrap(), "pause");
        let start = std::time::Instant::now();
        awake.want(false);
        assert!(start.elapsed() < Duration::from_millis(100));
        assert_eq!(lines.next().unwrap().unwrap(), "end");
        println!("all is well");
    }

    #[test]
    fn the_display_is_let_go() {
        let mut set = Set::new();
        assert_eq!(set.steps.recv_timeout(LONG), Ok(Step::Asked));
        set.pauses();
        assert_eq!(set.steps.recv_timeout(LONG), Ok(Step::LetGo));
        set.goes_on();
    }

    #[test]
    fn a_bus_that_goes_away_ends_nothing() {
        let mut set = Set::new();
        assert_eq!(set.steps.recv_timeout(LONG), Ok(Step::Asked));
        set.raw.shutdown(std::net::Shutdown::Both).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        set.pauses();
        std::thread::sleep(Duration::from_millis(300));
        set.goes_on();
    }

    /// A message that RUSTSEC-2026-0724 is about: one of its fields has a code that nobody knows.
    fn message() -> Vec<u8> {
        let mut fields = Vec::new();
        for (code, kind, words) in [
            (1_u8, b'o', "/a"),
            (2, b's', "a.b"),
            (3, b's', "C"),
            (200, b's', "x"),
        ] {
            fields.resize(fields.len().next_multiple_of(8), 0);
            fields.extend([code, 1, kind, 0]);
            fields.extend(u32::try_from(words.len()).unwrap().to_le_bytes());
            fields.extend(words.as_bytes());
            fields.push(0);
        }
        let mut message = vec![b'l', 4, 1, 1];
        for number in [0, 99, u32::try_from(fields.len()).unwrap()] {
            message.extend(number.to_le_bytes());
        }
        message.extend(fields);
        message.resize(message.len().next_multiple_of(8), 0);
        message
    }

    #[test]
    fn a_message_that_cuts_off_the_bus_still_lets_the_display_go() {
        let mut set = Set::new();
        assert_eq!(set.steps.recv_timeout(LONG), Ok(Step::Asked));
        // The answer to the question goes first.
        std::thread::sleep(Duration::from_millis(300));
        set.raw.write_all(&message()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        set.pauses();
        // Either it says so, or its connection ends, which means the same to the system.
        match set.steps.recv_timeout(LONG) {
            Ok(Step::LetGo) | Err(RecvTimeoutError::Disconnected) => {}
            other => {
                let is_closed = set.raw.write_all(&message()).is_err();
                assert!(is_closed, "the display stays on: {other:?}");
            }
        }
        set.goes_on();
    }
}
