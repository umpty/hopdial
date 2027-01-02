//! The engine in a process of its own, with the rights taken away where the system can do that. It makes no sound.

#![cfg(unix)]
#![expect(unsafe_code, reason = "ends processes of the test")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use hopdial_core::address::Address;
use hopdial_engine::{End, Event, Mpv, Remote, Settings};
use hopdial_lab::{Lab, media};
use hopdial_net::{Net, Reach, Wish};

fn net() -> Arc<Net> {
    Arc::new(Net::start(|_| ()).expect("the test is set up right"))
}

fn settings(net: &Net, is_sandboxed: bool) -> Settings {
    Settings {
        program: env!("CARGO_BIN_EXE_hopdial-decoder").into(),
        port: net.relay().port(),
        options: [
            ("vo", "libmpv"),
            ("ao", "null"),
            ("idle", "yes"),
            ("cache", "yes"),
            ("access-references", "no"),
            ("hwdec", "auto-safe"),
            ("demuxer-lavf-analyzeduration", "1"),
            (
                "demuxer-lavf-o",
                "protocol_whitelist=[http,tcp,crypto,data]",
            ),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .into(),
        is_sandboxed,
    }
}

fn wish(address: &str) -> Wish {
    Wish {
        address: Address::new(address).expect("the test is set up right"),
        headers: None,
        reach: Reach::Anywhere,
        is_live: false,
        highest: 2160,
    }
}

fn wait_for(remote: &mut Remote, wanted: Event) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        remote.with_picture(|_, _, _| ());
        match remote.next_event(0.05) {
            Some(event) if event == wanted => return,
            Some(Event::Ended(End::Failed)) if wanted != Event::Ended(End::Failed) => {
                panic!("it failed: {:?}", remote.failure())
            }
            _ => {}
        }
    }
    panic!("{wanted:?} never came");
}

#[test]
fn plays_a_film_and_draws_it() {
    let (lab, net) = (Lab::new(), net());
    lab.file("/film.mkv", media::FILM.to_vec());
    let mut remote = Remote::start(settings(&net, cfg!(target_os = "macos")), || ())
        .expect("the test is set up right");
    let (_, address) = net.relay().open(wish(&lab.address("/film.mkv")));
    remote
        .send_command(&["loadfile", &address, "replace"])
        .expect("the test is set up right");
    wait_for(&mut remote, Event::Started);
    remote.set_size(160, 90);
    let start = Instant::now();
    let mut seen = None;
    while seen.is_none() && start.elapsed() < Duration::from_secs(20) {
        seen = remote
            .with_picture(|width, height, pixels| (width, height, pixels.to_vec()))
            .filter(|(width, _, _)| *width == 160);
        std::thread::sleep(Duration::from_millis(20));
    }
    let (width, height, pixels) = seen.expect("a picture came");
    assert_eq!((width, height), (160, 90));
    assert_eq!(pixels.len(), 160 * 90 * 4);
    println!("{:?}", &pixels[..8]);
}

#[cfg(target_os = "macos")]
fn started(remote: &mut Remote) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        remote.with_picture(|_, _, _| ());
        match remote.next_event(0.05) {
            Some(Event::Started) => return true,
            Some(Event::Ended(End::Failed)) => return false,
            _ => {}
        }
    }
    false
}

fn plays(remote: &mut Remote, net: &Net, lab: &Lab) {
    let (_, address) = net.relay().open(wish(&lab.address("/film.mkv")));
    remote
        .send_command(&["loadfile", &address, "replace"])
        .expect("the test is set up right");
    wait_for(remote, Event::Started);
}

fn gone(process: u32) -> bool {
    let process = i32::try_from(process).expect("the test is set up right");
    let start = Instant::now();
    // SAFETY: signal 0 only asks whether the process is there.
    while unsafe { libc::kill(process, 0) } == 0 && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    // SAFETY: as above.
    unsafe { libc::kill(process, 0) != 0 }
}

/// What the decoder may not do is tried with the same commands with and without the rights taken away, so that the
/// test shows that it is the rights.
#[cfg(target_os = "macos")]
#[test]
fn reads_no_file_and_calls_no_other_address() {
    let (lab, net) = (Lab::new(), net());
    lab.file("/film.mkv", media::FILM.to_vec());
    let folder = std::env::temp_dir().join(format!("hopdial-secret-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("the test is set up right");
    let file = folder.join("secret.mkv");
    std::fs::write(&file, media::FILM).expect("the test is set up right");
    let file = file.to_str().expect("the test is set up right").to_owned();
    let elsewhere = lab.address("/film.mkv");
    for (is_sandboxed, name) in [(false, "unrestricted"), (true, "restricted")] {
        let mut remote =
            Remote::start(settings(&net, is_sandboxed), || ()).expect("the test is set up right");
        // The first one is only possible for a decoder that may read files, the second for one that may call others.
        remote
            .set(
                "demuxer-lavf-o",
                "protocol_whitelist=[file,http,tcp,crypto,data]",
            )
            .expect("the test is set up right");
        for address in [&file, &elsewhere] {
            remote
                .send_command(&["loadfile", address, "replace"])
                .expect("the test is set up right");
            assert_eq!(started(&mut remote), !is_sandboxed, "{name} {address}");
        }
        let (_, relayed) = net.relay().open(wish(&lab.address("/film.mkv")));
        remote
            .send_command(&["loadfile", &relayed, "replace"])
            .expect("the test is set up right");
        assert!(started(&mut remote), "{name} through the relay");
    }
    std::fs::remove_dir_all(folder).expect("the test is set up right");
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[test]
fn writes_nothing_and_starts_nothing() {
    let net = net();
    let attempts = |is_sandboxed| {
        let remote =
            Remote::start(settings(&net, is_sandboxed), || ()).expect("the test is set up right");
        remote
            .attempts(&format!("hopdial-attempt-{}", std::process::id()))
            .expect("the decoder answers")
    };
    let free = attempts(false);
    // Where crash dumps go, only an administrator may write, so that one says something only for who is one.
    assert!(free[0] && free[2] && free[3], "{free:?}");
    assert_eq!(attempts(true), [false; 4], "without the sandbox: {free:?}");
}

#[test]
fn comes_back_when_the_decoder_is_killed() {
    let (lab, net) = (Lab::new(), net());
    lab.file("/film.mkv", media::FILM.to_vec());
    let mut remote = Remote::start(settings(&net, cfg!(target_os = "macos")), || ())
        .expect("the test is set up right");
    plays(&mut remote, &net, &lab);
    remote
        .set("volume", "33")
        .expect("the test is set up right");
    let before = remote.process();
    // SAFETY: signal 9 ends the process, which is the decoder of this test.
    unsafe {
        libc::kill(
            i32::try_from(before).expect("a process number"),
            libc::SIGKILL,
        )
    };
    wait_for(&mut remote, Event::Ended(End::Failed));
    assert_eq!(remote.get("volume"), None);
    assert!(gone(before));
    plays(&mut remote, &net, &lab);
    assert_ne!(remote.process(), before);
    // What was set is set again in the new one.
    assert_eq!(remote.number("volume"), Some(33.0));
}

#[test]
fn ends_a_decoder_that_does_not_answer() {
    let (lab, net) = (Lab::new(), net());
    lab.file("/film.mkv", media::FILM.to_vec());
    let mut remote = Remote::start(settings(&net, cfg!(target_os = "macos")), || ())
        .expect("the test is set up right");
    plays(&mut remote, &net, &lab);
    let process = remote.process();
    let number = i32::try_from(process).expect("a process number");
    // SAFETY: signal 19 stops the decoder of this test, which does not answer from then on.
    unsafe { libc::kill(number, libc::SIGSTOP) };
    let start = Instant::now();
    assert_eq!(remote.get("time-pos"), None);
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    wait_for(&mut remote, Event::Ended(End::Failed));
    assert!(gone(process));
}

#[test]
fn stops_the_decoder_with_the_program() {
    let net = net();
    let remote = Remote::start(settings(&net, cfg!(target_os = "macos")), || ())
        .expect("the test is set up right");
    let process = remote.process();
    drop(remote);
    assert!(gone(process));
}

#[test]
fn reads_nothing_that_a_decoder_makes_up() {
    let net = net();
    // Each of these writes something other than messages, or very much.
    for program in [
        "/usr/bin/yes",
        "/bin/cat",
        "/usr/bin/true",
        "/usr/bin/false",
    ] {
        let mut settings = settings(&net, false);
        settings.program = program.into();
        let start = Instant::now();
        assert!(Remote::start(settings, || ()).is_err(), "{program}");
        assert!(start.elapsed() < Duration::from_secs(10), "{program}");
    }
}

#[test]
fn says_when_it_cannot_start() {
    let net = net();
    let mut settings = settings(&net, false);
    settings.program = "/nonexistent/hopdial-decoder".into();
    assert!(Remote::start(settings, || ()).is_err());
    let mut settings = self::settings(&net, false);
    settings.options = vec![("no-such-option-at-all".to_owned(), "yes".to_owned())];
    let error = Remote::start(settings, || ())
        .err()
        .expect("it does not start")
        .to_string();
    assert!(
        error.contains("no-such-option-at-all") || error.contains("option"),
        "{error}"
    );
}

#[test]
fn draws_nothing_while_paused() {
    let (lab, net) = (Lab::new(), net());
    lab.file("/film.mkv", media::LONG_FILM.to_vec());
    let mut remote = Remote::start(settings(&net, cfg!(target_os = "macos")), || ())
        .expect("the test is set up right");
    plays(&mut remote, &net, &lab);
    remote
        .set("pause", "yes")
        .expect("the test is set up right");
    remote.set_size(320, 180);
    std::thread::sleep(Duration::from_secs(1));
    let mut count = 0;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        count += usize::from(remote.with_picture(|_, _, _| ()).is_some());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(count <= 1, "{count} pictures in four seconds of a pause");
}
