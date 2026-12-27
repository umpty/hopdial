//! A bus that is played here, for a program in a process of its own, because the bus is named in its environment.

use std::io::{BufRead, BufReader, Lines};
use std::os::unix::net::UnixListener;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

use zbus::blocking::Proxy;
use zbus::zvariant::OwnedValue;

use super::*;
use crate::Keys;

/// Has one name that is taken, as when the program runs twice.
struct Bus(Mutex<Vec<String>>);

#[expect(clippy::unused_self, reason = "the macro wants it")]
#[zbus::interface(name = "org.freedesktop.DBus")]
impl Bus {
    fn hello(&self) -> &'static str {
        ":1.1"
    }
    fn add_match(&self, _rule: &str) {}
    fn remove_match(&self, _rule: &str) {}
    fn request_name(&self, name: &str, _flags: u32) -> u32 {
        lock(&self.0).push(name.to_owned());
        if name.ends_with(".hopdial") { 3 } else { 1 }
    }
}

/// Not a test, but the program of the one below.
#[test]
#[ignore = "it needs the bus of the other test"]
fn program() {
    let (tell, presses) = channel();
    let mut keys = Keys::new(None, move |press| {
        let _ = tell.send(press);
    })
    .unwrap();
    keys.show(Scene {
        title: "One".into(),
        detail: "News".into(),
        motion: Motion::Paused,
        position: 60.0,
        length: 600.0,
    });
    for press in presses {
        println!("{press:?}");
        if press == Press::Quit {
            return;
        }
    }
}

/// Starts the program with a bus, and gives what it says.
fn start() -> (Child, Lines<BufReader<ChildStdout>>, Connection) {
    let folder = std::env::temp_dir().join(format!("hopdial-keys-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("bus");
    let listener = UnixListener::bind(&path).unwrap();
    let mut program = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "system::tests::program",
            "--ignored",
            "--nocapture",
        ])
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", path.display()),
        )
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let words = BufReader::new(program.stdout.take().unwrap()).lines();
    let (stream, _) = listener.accept().unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let connection = Builder::async_io_unix_stream(stream)
        .server(zbus::Guid::generate())
        .unwrap()
        .p2p()
        .serve_at("/org/freedesktop/DBus", Bus(Mutex::default()))
        .unwrap()
        .build()
        .unwrap();
    let start = Instant::now();
    // It cannot be asked anything before it has its name.
    let names = loop {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
        let bus = connection
            .object_server()
            .interface::<_, Bus>("/org/freedesktop/DBus")
            .unwrap();
        let names = lock(&bus.get().0).clone();
        if names.len() == 2 {
            break names;
        }
    };
    assert!(names[1].contains(".hopdial.instance"), "{names:?}");
    (program, words, connection)
}

#[test]
fn another_program_sees_what_plays_and_presses_the_keys() {
    let (mut program, mut words, connection) = start();
    let player = Proxy::new(&connection, ":1.1", PATH, "org.mpris.MediaPlayer2.Player").unwrap();
    let get = |name: &str| {
        connection
            .call_method(
                Some(":1.1"),
                PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.mpris.MediaPlayer2.Player", name),
            )
            .and_then(|answer| answer.body().deserialize::<OwnedValue>())
            .unwrap()
    };
    let start = Instant::now();
    while get("PlaybackStatus") != OwnedValue::from(zbus::zvariant::Str::from("Paused")) {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    let metadata = format!("{:?}", get("Metadata"));
    assert!(
        metadata.contains("One") && metadata.contains("News"),
        "{metadata}"
    );
    assert_eq!(i64::try_from(get("Position")).unwrap(), 60_000_000);
    assert!(bool::try_from(get("CanSeek")).unwrap());

    let track = ObjectPath::from_static_str_unchecked(TRACK);
    let other = ObjectPath::from_static_str_unchecked("/other");
    for key in ["PlayPause", "Play", "Pause", "Stop", "Next", "Previous"] {
        player.call_method(key, &()).unwrap();
    }
    player.call_method("Seek", &(-5_000_000_i64)).unwrap();
    player.call_method("SetPosition", &(&other, 1_i64)).unwrap();
    player
        .call_method("SetPosition", &(&track, 601_000_000_i64))
        .unwrap();
    player
        .call_method("SetPosition", &(&track, 90_000_000_i64))
        .unwrap();
    assert!(
        player
            .call_method("OpenUri", &"file:///etc/passwd")
            .is_err()
    );
    let root = Proxy::new(&connection, ":1.1", PATH, "org.mpris.MediaPlayer2").unwrap();
    root.call_method("Raise", &()).unwrap();
    // It ends before it can answer.
    let _ = root.call_noreply("Quit", &());
    let heard: Vec<String> = words
        .by_ref()
        .map_while(Result::ok)
        .skip_while(|line| !line.contains("Toggle"))
        .take(10)
        .collect();
    let wanted = [
        "Toggle",
        "Play",
        "Pause",
        "Stop",
        "Next",
        "Previous",
        "SeekBy(-5.0)",
        "Seek(90.0)",
        "Raise",
        "Quit",
    ];
    for (heard, wanted) in heard.iter().zip(wanted) {
        assert!(heard.ends_with(wanted), "{heard} is not {wanted}");
    }
    assert_eq!(heard.len(), wanted.len());
    assert!(program.wait().unwrap().success());
}
