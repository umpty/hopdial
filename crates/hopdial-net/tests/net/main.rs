//! The connections against a provider that misbehaves.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use hopdial_core::address::Address;
use hopdial_core::session::Fault;
use hopdial_lab::{Behaviour, Lab};
use hopdial_net::{Download, DownloadError, Net, Reach, Report, Wish};

mod hang;

const LONG: Duration = Duration::from_secs(60);

/// Two seconds of packets that hold their number.
fn packets() -> &'static [u8] {
    let bytes: Vec<u8> = (0..4000_u32)
        .flat_map(|number| {
            let mut packet = vec![0x47, 0x1f, 0xff, 0x10];
            packet.extend(number.to_be_bytes());
            packet.resize(188, 0);
            packet
        })
        .collect();
    bytes.leak()
}

fn net() -> (Net, Receiver<Report>) {
    let (sender, reports) = channel();
    (
        Net::start(move |report| drop(sender.send(report))).expect("the test is set up right"),
        reports,
    )
}

fn lab() -> Lab {
    let lab = Lab::new();
    lab.plays(packets(), 2);
    lab
}

fn wish(address: &str, is_live: bool) -> Wish {
    Wish {
        address: Address::new(address).expect("the test is set up right"),
        headers: None,
        reach: Reach::Anywhere,
        is_live,
        highest: 2160,
    }
}

/// Asks the relay as the engine does. Gives the first line, the other lines and what follows.
fn ask(address: &str, range: Option<&str>) -> (String, String, TcpStream) {
    let rest = address
        .strip_prefix("http://")
        .expect("the test is set up right");
    let (host, path) = rest.split_once('/').expect("the test is set up right");
    let mut stream = TcpStream::connect(host).expect("the test is set up right");
    stream
        .set_read_timeout(Some(LONG))
        .expect("the test is set up right");
    let range = range.map_or_default(|range| format!("Range: bytes={range}\r\n"));
    write!(
        stream,
        "GET /{path} HTTP/1.1\r\nHost: {host}\r\n{range}\r\n"
    )
    .expect("the test is set up right");
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        if stream.read(&mut byte).expect("the test is set up right") == 0 {
            break;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).expect("the test is set up right");
    let (first, others) = head.split_once("\r\n").unwrap_or((&head, ""));
    (first.to_owned(), others.to_owned(), stream)
}

fn body(address: &str, range: Option<&str>) -> Vec<u8> {
    let mut bytes = Vec::new();
    ask(address, range)
        .2
        .read_to_end(&mut bytes)
        .expect("the test is set up right");
    bytes
}

fn next(reports: &Receiver<Report>) -> Report {
    reports
        .recv_timeout(LONG)
        .expect("the test is set up right")
}

#[test]
fn never_opens_two_connections() {
    let lab = lab();
    lab.allow(1, Duration::ZERO);
    for channel in 0..60 {
        lab.stream(&format!("/live/{channel}"), Behaviour::Fine);
    }
    let (net, _reports) = net();
    let mut engines = Vec::new();
    for channel in 0..60 {
        let (_, address) = net
            .relay()
            .open(wish(&lab.address(&format!("/live/{channel}")), true));
        // Every third channel is left before the provider has answered.
        if channel % 3 == 0 {
            engines.push(std::thread::spawn(move || drop(ask(&address, None))));
            continue;
        }
        let (status, _, mut stream) = ask(&address, None);
        assert_eq!(status, "HTTP/1.1 200 OK", "channel {channel}");
        stream.read_exact(&mut [0; 1880]).unwrap();
        // The engine keeps its side open while the next channel is chosen.
        engines.push(std::thread::spawn(move || {
            drop(stream.read_to_end(&mut Vec::new()));
        }));
    }
    assert_eq!(lab.counted().0, 1);
    net.relay().close();
    for engine in engines {
        engine.join().unwrap();
    }
}

#[test]
fn sixty_changes_over_failing_channels_never_open_two() {
    let lab = lab();
    lab.allow(1, Duration::ZERO);
    for channel in 0..60 {
        let behaviour = match channel % 5 {
            0 => Behaviour::Fine,
            1 => Behaviour::Cut(0.05),
            2 => Behaviour::Silent(0.0),
            3 => Behaviour::Status(503),
            _ => Behaviour::Hang,
        };
        lab.stream(&format!("/live/{channel}"), behaviour);
    }
    let (net, reports) = net();
    let mut engines = Vec::new();
    let mut last = 0;
    for channel in 0..60_u64 {
        let (number, address) = net
            .relay()
            .open(wish(&lab.address(&format!("/live/{channel}")), true));
        last = number;
        engines.push(std::thread::spawn(move || {
            let (_, _, mut stream) = ask(&address, None);
            drop(stream.read_to_end(&mut Vec::new()));
        }));
        std::thread::sleep(Duration::from_millis((channel % 4) * 15));
    }
    // What happened to the channels that were left is not said any more once the last one is chosen.
    std::thread::sleep(Duration::from_millis(100));
    while reports.try_recv().is_ok() {}
    std::thread::sleep(Duration::from_millis(600));
    while let Ok(report) = reports.try_recv() {
        let (Report::Broke(number, _)
        | Report::Back(number)
        | Report::Failed(number, _)
        | Report::Qualities(number, ..)) = report;
        assert_eq!(number, last, "{report:?}");
    }
    net.relay().close();
    for engine in engines {
        engine.join().unwrap();
    }
    assert_eq!(lab.counted(), (1, 0), "one connection, and none refused");
}

#[test]
fn waits_for_a_provider_that_counts_too_long() {
    let lab = lab();
    lab.allow(1, Duration::from_millis(600));
    lab.stream("/live/1", Behaviour::Fine);
    lab.stream("/live/2", Behaviour::Fine);
    let (net, reports) = net();
    for path in ["/live/1", "/live/2", "/live/1"] {
        let (_, address) = net.relay().open(wish(&lab.address(path), true));
        let (status, _, mut stream) = ask(&address, None);
        assert_eq!(status, "HTTP/1.1 200 OK");
        stream.read_exact(&mut [0; 1880]).unwrap();
    }
    assert!(lab.counted().1 > 0, "the provider refused at least once");
    assert!(reports.try_recv().is_err());
}

#[test]
fn joins_a_stream_that_broke_off() {
    let lab = lab();
    lab.stream("/live/1", Behaviour::Cut(1.0));
    let (net, reports) = net();
    let (number, address) = net.relay().open(wish(&lab.address("/live/1"), true));
    let (_, _, mut stream) = ask(&address, None);
    let reader = std::thread::spawn(move || {
        let mut packet = [0; 188];
        // About five seconds of stream, so three connections.
        for _ in 0..12_000 {
            stream.read_exact(&mut packet).unwrap();
            // The lower half of the last byte counts the packets.
            packet[3] &= 0xf0;
            assert_eq!(packet[..4], [0x47, 0x1f, 0xff, 0x10]);
        }
    });
    assert_eq!(next(&reports), Report::Broke(number, Fault::Stopped));
    assert_eq!(next(&reports), Report::Back(number));
    assert_eq!(next(&reports), Report::Broke(number, Fault::Stopped));
    reader.join().unwrap();
    assert!(lab.asked().len() >= 3);
}

#[test]
fn notices_a_stream_that_falls_silent() {
    let lab = lab();
    lab.stream("/live/1", Behaviour::Silent(0.5));
    let (net, reports) = net();
    let (number, address) = net.relay().open(wish(&lab.address("/live/1"), true));
    let (_, _, mut stream) = ask(&address, None);
    std::thread::spawn(move || drop(stream.read_to_end(&mut Vec::new())));
    let start = Instant::now();
    let Report::Broke(broke, _) = next(&reports) else {
        panic!("it did not break")
    };
    assert_eq!(broke, number);
    assert!(start.elapsed() > Duration::from_secs(9));
    assert_eq!(next(&reports), Report::Back(number));
}

#[test]
fn says_what_came_in_place_of_a_stream() {
    let lab = lab();
    let (net, reports) = net();
    for (behaviour, fault) in [
        (Behaviour::Status(401), Fault::Login),
        (Behaviour::Status(404), Fault::Gone(404)),
        (Behaviour::Status(503), Fault::Server(503)),
        (Behaviour::Page, Fault::WebPage),
        (Behaviour::Empty, Fault::Refused(0)),
        (Behaviour::Status(458), Fault::Refused(458)),
        (Behaviour::Redirect("file:///etc/passwd"), Fault::Gone(302)),
        (Behaviour::Redirect("/live/user/word"), Fault::Unreachable),
    ] {
        lab.stream("/live/user/word", behaviour);
        let (number, address) = net
            .relay()
            .open(wish(&lab.address("/live/user/word"), true));
        let (status, _, _) = ask(&address, None);
        assert_eq!(status, "HTTP/1.1 404 Not Found");
        let report = next(&reports);
        assert_eq!(report, Report::Failed(number, fault));
        assert!(!format!("{report:?}").contains("word"));
    }
    let (number, address) = net.relay().open(wish("http://127.0.0.1:1/live", true));
    ask(&address, None);
    assert_eq!(next(&reports), Report::Failed(number, Fault::Unreachable));
}

#[test]
fn a_list_from_the_internet_never_leads_home() {
    let lab = lab();
    lab.stream("/live/1", Behaviour::Fine);
    let (net, reports) = net();
    let mut wish = wish(&lab.address("/live/1"), true);
    wish.reach = Reach::Internet;
    let (number, address) = net.relay().open(wish.clone());
    ask(&address, None);
    assert_eq!(next(&reports), Report::Failed(number, Fault::Local));
    // The same with a name that only the network at home knows.
    wish.address = Address::new(&lab.address("/live/1").replace("127.0.0.1", "localhost")).unwrap();
    let (number, address) = net.relay().open(wish);
    ask(&address, None);
    assert_eq!(next(&reports), Report::Failed(number, Fault::Local));
    assert_eq!(lab.asked().len(), 0);
}

fn film() -> Vec<u8> {
    let mut film = b"\x1a\x45\xdf\xa3".to_vec();
    film.extend((0..3_000_000_u32).map(|number| u8::try_from(number % 251).expect("it is small")));
    film
}

#[test]
fn a_film_is_passed_on_whole_although_it_breaks() {
    let lab = lab();
    let film = film();
    lab.file("/movie/1.mkv", film.clone());
    lab.break_files(1_200_000);
    let (net, _reports) = net();
    let (_, address) = net.relay().open(wish(&lab.address("/movie/1.mkv"), false));
    let whole = body(&address, None);
    let place = whole
        .iter()
        .zip(&film)
        .position(|(one, other)| one != other);
    assert_eq!(
        (whole.len(), place),
        (film.len(), None),
        "{:?}",
        lab.asked()
    );
    assert!(whole == film);
    let (status, others, mut stream) = ask(&address, Some("2000000-"));
    assert_eq!(status, "HTTP/1.1 206 Partial Content");
    assert!(
        others.contains(&format!(
            "Content-Range: bytes 2000000-{}/{}",
            film.len() - 1,
            film.len()
        )),
        "{others}"
    );
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).unwrap();
    assert!(rest == film[2_000_000..]);
}

#[test]
fn a_jump_in_a_film_takes_the_place_of_what_was_open() {
    let lab = lab();
    lab.file("/movie/1.mkv", film());
    let (net, _reports) = net();
    let (_, address) = net.relay().open(wish(&lab.address("/movie/1.mkv"), false));
    let (_, _, first) = ask(&address, None);
    // The engine opens the second one while the first is still there.
    let (status, _, _) = ask(&address, Some("5-"));
    assert_eq!(status, "HTTP/1.1 206 Partial Content");
    drop(first);
}

#[test]
fn the_engine_never_sees_an_address_of_the_provider() {
    let lab = lab();
    lab.file("/live/user/word/1.m3u8", &b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=2x360\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2,RESOLUTION=2x720\nhigh.m3u8\n"[..]);
    let list = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n1.ts?user=word\n#EXTINF:2,\n{}\n#EXT-X-ENDLIST\n",
        lab.address("/live/user/word/2.ts")
    );
    lab.file("/live/user/word/high.m3u8", list.into_bytes());
    lab.file("/live/user/word/1.ts?user=word", packets());
    lab.file("/live/user/word/2.ts", packets());
    let (net, reports) = net();
    let (number, address) = net
        .relay()
        .open(wish(&lab.address("/live/user/word/1.m3u8"), true));
    let place = |line: &str| format!("{}{line}", &address[..address[7..].find('/').unwrap() + 7]);
    let first = String::from_utf8(body(&address, None)).unwrap();
    let Report::Qualities(from, qualities, chosen) = next(&reports) else {
        panic!("no qualities")
    };
    assert_eq!((from, qualities.len(), chosen), (number, 2, 1));
    let second = String::from_utf8(body(&place(first.lines().last().unwrap()), None)).unwrap();
    for text in [&first, &second] {
        assert!(
            !text.contains("word") && !text.contains("http:") && !text.contains("low"),
            "{text}"
        );
    }
    let pieces: Vec<&str> = second
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    assert_eq!(pieces.len(), 2);
    // The first piece is left half read, as the engine does when sound and picture come apart.
    let (_, _, half) = ask(&place(pieces[0]), None);
    assert!(body(&place(pieces[1]), None) == packets());
    drop(half);
}

#[test]
fn nobody_else_gets_a_stream() {
    let lab = lab();
    lab.stream("/live/1", Behaviour::Fine);
    let (net, _reports) = net();
    let (_, address) = net.relay().open(wish(&lab.address("/live/1"), true));
    let parts: Vec<&str> = address.split('/').collect();
    let wrong = address.replace(parts[3], &"0".repeat(32));
    for address in [
        wrong,
        address.replace("/0.ts", "/5.ts"),
        address.replace("/1/0.ts", "/2/0.ts"),
        format!("http://{}/", parts[2]),
    ] {
        assert_eq!(ask(&address, None).0, "HTTP/1.1 404 Not Found");
    }
    assert_eq!(lab.asked().len(), 0);
    net.relay().close();
    assert_eq!(ask(&address, None).0, "HTTP/1.1 404 Not Found");
}

#[test]
fn fetches_no_more_than_was_allowed() {
    let lab = lab();
    lab.file("/list.m3u", vec![b'a'; 5000]);
    let (net, _reports) = net();
    let web = net.web();
    let download = |path: &str, largest| {
        let what = Download {
            address: Address::new(&lab.address(path)).unwrap(),
            headers: None,
            reach: Reach::Anywhere,
            largest,
            is_patient: false,
        };
        let mut bytes = Vec::new();
        net.wait(web.download(&what, &mut bytes, |_| ()))
            .map(|_| bytes.len())
    };
    assert_eq!(download("/list.m3u", 5000).unwrap(), 5000);
    assert!(matches!(
        download("/list.m3u", 4999),
        Err(DownloadError::TooLarge)
    ));
    assert!(matches!(
        download("/nothing", 1),
        Err(DownloadError::Fault(Fault::Gone(404)))
    ));
}

#[test]
fn a_picture_waits_until_the_stream_has_ended() {
    let lab = lab();
    lab.stream("/live/1", Behaviour::Fine);
    lab.file("/logo.png", b"a picture".to_vec());
    let (net, _reports) = net();
    let (_, address) = net.relay().open(wish(&lab.address("/live/1"), true));
    let (_, _, mut stream) = ask(&address, None);
    stream.read_exact(&mut [0; 1880]).unwrap();
    let what = Download {
        address: Address::new(&lab.address("/logo.png")).unwrap(),
        headers: None,
        reach: Reach::Anywhere,
        largest: 1000,
        is_patient: true,
    };
    let web = net.web();
    let picture = net.spawn(async move {
        let mut bytes = Vec::new();
        web.download(&what, &mut bytes, |_| ()).await.map(|_| bytes)
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(lab.asked().len(), 1, "only the stream");
    net.relay().close();
    drop(stream);
    assert_eq!(net.wait(picture).unwrap().unwrap(), b"a picture");
}

fn folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("hopdial-net-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("the test is set up right");
    folder
}

#[test]
fn gives_a_file_of_this_machine_in_parts() {
    let (net, _reports) = net();
    let folder = folder("file");
    let path = folder.join("film.bin");
    let bytes: Vec<u8> = (0..300_000_u32)
        .map(|number| (number % 251) as u8)
        .collect();
    std::fs::write(&path, &bytes).expect("the test is set up right");
    let (_, address) = net.relay().open_file(path);
    assert_eq!(body(&address, None), bytes);
    let (first, others, mut stream) = ask(&address, Some("1000-"));
    assert!(first.contains("206"), "{first}");
    assert!(
        others.contains("Content-Range: bytes 1000-299999/300000"),
        "{others}"
    );
    let mut rest = Vec::new();
    stream
        .read_to_end(&mut rest)
        .expect("the test is set up right");
    assert_eq!(rest, bytes[1000..]);
    let (first, _, _) = ask(&address, Some("999999-"));
    assert!(first.contains("206"), "{first}");
    std::fs::remove_dir_all(folder).expect("the test is set up right");
}

#[test]
fn gives_nothing_that_is_no_file() {
    let (net, reports) = net();
    let folder = folder("nofile");
    let (number, address) = net.relay().open_file(folder.join("missing.bin"));
    assert!(ask(&address, None).0.contains("404"));
    assert_eq!(next(&reports), Report::Failed(number, Fault::Gone(404)));
    let (number, address) = net.relay().open_file(folder.clone());
    assert!(ask(&address, None).0.contains("404"));
    assert_eq!(next(&reports), Report::Failed(number, Fault::Damaged));
    assert!(net.relay().port() > 0);
    std::fs::remove_dir_all(folder).expect("the test is set up right");
}
