//! Servers that hang, trickle, never end or shout. Every call has to end by itself.

use std::io::Write;
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::GzEncoder;

use hopdial_net::Limits;

use super::*;

/// A program that does not wait as long as the real one does.
fn quick(slowest: u64) -> (Net, Receiver<Report>) {
    let (sender, reports) = channel();
    let limits = Limits {
        connect: Duration::from_secs(1),
        silence: Duration::from_secs(1),
        head: Duration::from_secs(3),
        download: Duration::from_secs(4),
        grace: Duration::from_secs(1),
        slowest,
    };
    (
        Net::start_with(limits, move |report| drop(sender.send(report)))
            .expect("the test is set up right"),
        reports,
    )
}

/// How long the slowest of these may take on a loaded machine.
const GUARD: Duration = Duration::from_secs(25);

fn fetch(net: &Net, address: &str, largest: u64) -> (Result<usize, DownloadError>, Duration) {
    let what = Download {
        address: Address::new(address).expect("the test is set up right"),
        headers: None,
        reach: Reach::Anywhere,
        largest,
        is_patient: false,
    };
    let web = net.web();
    let start = Instant::now();
    let result = net.wait(async move {
        let mut bytes = Vec::new();
        tokio::time::timeout(GUARD, web.download(&what, &mut bytes, |_| ())).await
    });
    let result = result.unwrap_or(Err(DownloadError::Displaced));
    (
        result.map(|length| usize::try_from(length).unwrap_or(0)),
        start.elapsed(),
    )
}

fn ended_by_itself(result: &Result<usize, DownloadError>, took: Duration) {
    assert!(
        took < Duration::from_secs(12),
        "it did not end by itself: {result:?}"
    );
    assert!(
        matches!(
            result,
            Err(DownloadError::Fault(_) | DownloadError::TooLarge)
        ),
        "{result:?}"
    );
}

#[test]
fn a_server_that_never_answers_ends_the_attempt() {
    let lab = lab();
    lab.stream("/hang", Behaviour::Hang);
    lab.stream("/stall", Behaviour::Stall);
    let (net, _reports) = quick(1000);
    for path in ["/hang", "/stall"] {
        let (result, took) = fetch(&net, &lab.address(path), 1 << 30);
        ended_by_itself(&result, took);
    }
}

#[test]
fn a_slow_trickle_does_not_go_on_for_ever() {
    let lab = lab();
    lab.stream("/trickle", Behaviour::Trickle(100));
    let (net, _reports) = quick(1000);
    let (result, took) = fetch(&net, &lab.address("/trickle"), 1 << 30);
    ended_by_itself(&result, took);
    assert!(
        matches!(result, Err(DownloadError::Fault(Fault::Silent))),
        "{result:?}"
    );
}

#[test]
fn a_fast_enough_trickle_still_ends() {
    let lab = lab();
    lab.stream("/trickle", Behaviour::Trickle(1));
    let (net, _reports) = quick(10);
    let (result, took) = fetch(&net, &lab.address("/trickle"), 1 << 30);
    ended_by_itself(&result, took);
    assert!(took > Duration::from_secs(3), "{took:?}");
    assert!(
        matches!(result, Err(DownloadError::Fault(Fault::Silent))),
        "{result:?}"
    );
}

#[test]
fn a_body_without_end_stops_at_the_largest() {
    let lab = lab();
    lab.stream("/endless", Behaviour::Endless);
    let (net, _reports) = quick(1000);
    let (result, took) = fetch(&net, &lab.address("/endless"), 1 << 20);
    ended_by_itself(&result, took);
    assert!(matches!(result, Err(DownloadError::TooLarge)));
}

#[test]
fn a_packed_bomb_stops_at_the_largest() {
    let mut packer = GzEncoder::new(Vec::new(), Compression::best());
    let zeros = vec![0_u8; 1 << 20];
    for _ in 0..64 {
        packer.write_all(&zeros).unwrap();
    }
    let bomb = packer.finish().unwrap();
    assert!(bomb.len() < 1 << 20);
    let lab = lab();
    lab.packed("/bomb.gz", bomb);
    let (net, _reports) = quick(1000);
    let (result, took) = fetch(&net, &lab.address("/bomb.gz"), 8 << 20);
    ended_by_itself(&result, took);
    assert!(matches!(result, Err(DownloadError::TooLarge)), "{result:?}");
}

#[test]
fn huge_headers_and_endless_redirects_end() {
    let lab = lab();
    lab.stream("/headers", Behaviour::Headers(20 << 20));
    lab.stream("/loop", Behaviour::Redirect("/loop"));
    let (net, _reports) = quick(1000);
    for path in ["/headers", "/loop"] {
        let (result, took) = fetch(&net, &lab.address(path), 1 << 20);
        ended_by_itself(&result, took);
    }
}

#[test]
fn a_connection_that_leads_nowhere_ends() {
    let (net, _reports) = quick(1000);
    let (result, took) = fetch(&net, "http://192.0.2.1:81/", 1 << 20);
    ended_by_itself(&result, took);
}

#[test]
fn a_stream_that_never_answers_is_given_up() {
    let lab = lab();
    lab.stream("/hang", Behaviour::Hang);
    lab.stream("/trickle", Behaviour::PlaylistTrickle(100));
    let (net, reports) = quick(1000);
    for path in ["/hang", "/trickle"] {
        let start = Instant::now();
        let (number, address) = net.relay().open(wish(&lab.address(path), true));
        let (_, _, _stream) = ask(&address, None);
        let report = reports
            .recv_timeout(GUARD)
            .expect("the stream was given up");
        assert!(
            matches!(report, Report::Failed(found, _) if found == number),
            "{report:?}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "{:?}",
            start.elapsed()
        );
    }
}
