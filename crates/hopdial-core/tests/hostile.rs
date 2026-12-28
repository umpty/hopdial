//! Lists, guides and playlists made to hurt. Each case has a deadline that a loaded machine still meets.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use hopdial_core::address::Address;
use hopdial_core::login::{self, Login, Question};
use hopdial_core::playlist::{self, Kind, MOST_ENTRIES};
use hopdial_core::text::{self, LONGEST_NAME};
use hopdial_core::xmltv::{self, GuideError};
use hopdial_core::{hls, state};

const DEADLINE: Duration = Duration::from_secs(60);

fn within<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    assert!(
        start.elapsed() < DEADLINE,
        "{what} took {:?}",
        start.elapsed()
    );
    result
}

fn harmless(text: &str) -> bool {
    text.chars().count() <= LONGEST_NAME && !text.chars().any(text::is_deceiving)
}

#[test]
fn millions_of_entries_are_cut_off_and_counted() {
    let list = playlist::parse(b"#EXTINF:-1,A\nhttp://a.example/1\n", None).unwrap();
    let mut builder = playlist::Builder::default();
    within("a long list", || {
        for _ in 0..(MOST_ENTRIES + 100_000) {
            builder.push(list.entries[0].clone());
        }
    });
    let list = builder.finish();
    assert_eq!(list.entries.len(), MOST_ENTRIES);
    assert_eq!(list.skipped.too_many, 100_000);
}

#[test]
fn a_line_without_end_is_one_damaged_line() {
    let mut bytes = b"#EXTM3U\n#EXTINF:-1,A\nhttp://a.example/".to_vec();
    bytes.extend(std::iter::repeat_n(b'x', 50_000_000));
    bytes.extend_from_slice(b"\n#EXTINF:-1,B\nhttp://a.example/b\n");
    let list = within("a long line", || playlist::parse(&bytes, None)).unwrap();
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.skipped.damaged, 1);
    let mut bytes = b"#EXTINF:-1,".to_vec();
    bytes.extend(std::iter::repeat_n(b'x', 50_000_000));
    assert!(within("a name without end", || playlist::parse(&bytes, None)).is_err());
}

#[test]
fn names_are_written_out_harmlessly() {
    let hostile = [
        "\u{1b}[2J\u{1b}]0;title\u{7}A",
        "A\u{202e}gnp.exe",
        "A\u{2066}B\u{2069}",
        "A\u{0}B\u{85}C\u{2028}D",
        "\u{feff}\u{200b}",
        &"\u{301}".repeat(100_000),
        &"x".repeat(1_000_000),
    ];
    for name in hostile {
        let bytes = format!(
            "#EXTM3U\n#EXTINF:-1 tvg-id=\"{name}\" group-title=\"{name}\",{name}\nhttp://a.example/1\n"
        );
        let list = playlist::parse(bytes.as_bytes(), None);
        let Ok(list) = list else { continue };
        for entry in &list.entries {
            assert!(harmless(&entry.name) && harmless(&entry.guide));
        }
        assert!(list.groups.iter().all(|group| harmless(group)));
    }
    let list = playlist::parse(
        b"#EXTINF:-1,A\xff\xfe\x80\x81\xc3\x28\nhttp://a.example/1\n",
        None,
    )
    .unwrap();
    assert!(harmless(&list.entries[0].name));
}

#[test]
fn every_scheme_but_the_web_is_left_out() {
    let mut bytes = String::from("#EXTM3U\n");
    for address in [
        "file:///etc/passwd",
        "data:text/plain;base64,AAAA",
        "udp://@239.0.0.1:1234",
        "concat:http://a.example/1|http://a.example/2",
        "subfile,,start,0,end,0,,:/etc/passwd",
        "lavf://x",
        "ffconcat://x",
        "rtmp://a.example/x",
        "http://a.example/ok",
        "crypto+http://a.example/x",
        "HTTP://A.EXAMPLE/UPPER",
        "pipe:cat /etc/passwd",
        "/etc/passwd",
        "../../etc/passwd",
    ] {
        _ = writeln!(bytes, "#EXTINF:-1,X\n{address}");
    }
    let list = playlist::parse(
        bytes.as_bytes(),
        Some(&Address::new("http://base.example/dir/list.m3u").unwrap()),
    )
    .unwrap();
    for entry in &list.entries {
        assert!(matches!(
            entry.address.reveal().split(':').next(),
            Some("http" | "https")
        ));
    }
    let list = playlist::parse(bytes.as_bytes(), None).unwrap();
    for entry in &list.entries {
        assert!(matches!(
            entry.address.reveal().split(':').next(),
            Some("http" | "https")
        ));
    }
    assert_eq!(list.entries.len(), 2);
}

#[test]
fn endless_attributes_and_groups_stay_small() {
    let mut attributes = String::new();
    for number in 0..200_000 {
        _ = write!(attributes, "a{number}=\"1\" ");
    }
    let mut groups = String::new();
    for number in 0..30_000 {
        _ = write!(groups, "g{number};");
    }
    let bytes = format!(
        "#EXTINF:-1 {attributes},A\nhttp://a.example/1\n#EXTINF:-1 group-title=\"{groups}\",B\nhttp://a.example/2\n"
    );
    let list = within("attributes", || playlist::parse(bytes.as_bytes(), None)).unwrap();
    assert_eq!(list.entries.len(), 2);
    assert!(list.entries[1].groups.len() <= 8);
}

#[test]
fn a_flood_of_brackets_is_read_in_time() {
    let mut guide = b"<tv><programme start='20261225' channel='a'><title x=\"".to_vec();
    guide.extend(std::iter::repeat_n(b'>', 1_000_000));
    guide.extend_from_slice(b"\">T</title></programme></tv>");
    within("brackets", || {
        let _ = xmltv::read(&guide[..], |_| Ok(()));
    });
    let mut guide = Vec::new();
    for _ in 0..60_000 {
        guide.extend_from_slice(b"<a b=\">>>>>>>>>>>>>>>>>>>>>>>>>>>>>>>");
    }
    within("open quotes", || {
        let _ = xmltv::read(&guide[..], |_| Ok(()));
    });
}

#[test]
fn a_guide_nested_for_ever_takes_no_memory() {
    let nested = "<a>".repeat(5_000_000);
    let report = within("nesting", || xmltv::read(nested.as_bytes(), |_| Ok(())));
    assert!(matches!(report, Err(GuideError::NotAGuide)));
}

#[test]
fn answers_nested_for_ever_are_refused() {
    let login = Login::new("tv.example", "u", "p").unwrap();
    let deep = "[".repeat(1_000_000);
    assert!(login::account(deep.as_bytes()).is_err());
    assert!(login::groups(deep.as_bytes()).is_err());
    let objects = "{\"a\":".repeat(1_000_000);
    assert!(login::account(objects.as_bytes()).is_err());
    let mut builder = playlist::Builder::default();
    assert!(login::entries(&login, Kind::Live, deep.as_bytes(), &[], &mut builder).is_err());
    assert!(login::episodes(&login, objects.as_bytes()).is_err());
    assert!(login.ask(Question::Account).is_ok());
    assert!(state::State::read(deep.as_bytes()).is_err());
    assert!(state::State::read(objects.as_bytes()).is_err());
}

#[test]
fn a_playlist_of_one_stream_is_cut_to_what_fits() {
    let base = Address::new("http://a.example/live/1.m3u8").unwrap();
    let segments = "#EXTINF:4,\ns.ts\n".repeat(hls::LARGEST / 16);
    let mut count = 0;
    let result = within("many segments", || {
        hls::rewrite(&segments, &base, 0, |_, _| {
            count += 1;
            "/x".to_owned()
        })
    });
    assert!(result.is_ok());
    assert!(count <= 100_000);
    let long = format!(
        "#EXT-X-KEY:METHOD=AES-128,URI=\"{}\"\n",
        "a".repeat(hls::LARGEST)
    );
    let _ = within("a long line", || {
        hls::rewrite(&long, &base, 0, |_, _| "/x".to_owned())
    });
    let quotes = format!("#EXT-X-MEDIA:{}\n", "URI=\",\"=\"".repeat(1_000_000));
    let _ = within("quotes", || {
        hls::rewrite(&quotes, &base, 0, |_, _| "/x".to_owned())
    });
}
