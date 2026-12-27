//! Addresses of what was on earlier, for providers that keep it.

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use crate::address::Address;
use crate::playlist::{CatchupKind, Entry};

/// A piece of the past.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Seconds since 1970.
    pub start: i64,
    /// Seconds since 1970.
    pub stop: i64,
}

/// Whether the provider still has what began at `start`.
pub fn is_kept(entry: &Entry, start: i64, now: i64) -> bool {
    entry
        .catchup
        .as_ref()
        .is_some_and(|catchup| start < now && start >= now - i64::from(catchup.days) * 86_400)
}

/// The address of what a channel had in `span`. `zone` is the time zone of the server, for a login.
pub fn address(entry: &Entry, span: Span, now: i64, zone: &str) -> Option<Address> {
    let catchup = entry.catchup.as_ref()?;
    let live = entry.address.reveal();
    let fill = |template: &str| fill(template, span, now);
    match catchup.kind {
        CatchupKind::Default => entry.address.join(&fill(&catchup.source)?).ok(),
        CatchupKind::Append => Address::new(&format!("{live}{}", fill(&catchup.source)?)).ok(),
        CatchupKind::Shift => {
            let sign = if live.contains('?') { '&' } else { '?' };
            Address::new(&format!("{live}{sign}utc={}&lutc={now}", span.start)).ok()
        }
        CatchupKind::Flussonic => flussonic(entry, span, now),
        CatchupKind::Xtream => xtream(&entry.address, span, zone),
    }
}

fn with_path(
    address: &Address,
    change: impl FnOnce(&mut Vec<String>) -> Option<()>,
) -> Option<Address> {
    let mut url = url::Url::parse(address.reveal()).ok()?;
    let mut parts = address.segments();
    change(&mut parts)?;
    url.set_path(&parts.join("/"));
    Address::new(url.as_str()).ok()
}

fn flussonic(entry: &Entry, span: Span, now: i64) -> Option<Address> {
    with_path(&entry.address, |parts| {
        let last = parts.last_mut()?;
        *last = if let Some(name) = last.strip_suffix(".m3u8") {
            let name = if name == "index" {
                String::new()
            } else {
                format!("{name}-")
            };
            format!("{name}timeshift_rel-{}.m3u8", now - span.start)
        } else {
            format!("timeshift_abs-{}.ts", span.start)
        };
        Some(())
    })
}

fn xtream(address: &Address, span: Span, zone: &str) -> Option<Address> {
    let zone = TimeZone::get(zone).unwrap_or(TimeZone::UTC);
    let start = zone.to_datetime(Timestamp::from_second(span.start).ok()?);
    let minutes = (span.stop - span.start).max(60).div_euclid(60) + 1;
    with_path(address, |parts| {
        let number = parts.pop()?;
        let password = parts.pop()?;
        let user = parts.pop()?;
        if parts.last().is_some_and(|part| part == "live") {
            parts.pop();
        }
        let number = number
            .rsplit_once('.')
            .map_or(number.as_str(), |(number, _)| number);
        let moment = start.strftime("%Y-%m-%d:%H-%M").to_string();
        parts.extend([
            "timeshift".into(),
            user,
            password,
            minutes.to_string(),
            moment,
            format!("{number}.ts"),
        ]);
        Some(())
    })
}

/// Fills the places of a template, in the names that players for television have agreed on.
fn fill(template: &str, span: Span, now: i64) -> Option<String> {
    let mut result = String::with_capacity(template.len() + 32);
    let mut rest = template;
    let written_at = |second| {
        let moment = Timestamp::from_second(second).ok()?;
        Some((second, TimeZone::UTC.to_datetime(moment)))
    };
    let start = written_at(span.start)?;
    let stop = written_at(span.stop)?;
    let current = written_at(now)?;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        let before = &rest[..open];
        result.push_str(before.strip_suffix('$').unwrap_or(before));
        let (name, form) = rest[open + 1..close]
            .split_once(':')
            .unwrap_or((&rest[open + 1..close], ""));
        let moment = |(second, moment): &(i64, DateTime)| {
            if form.is_empty() {
                second.to_string()
            } else {
                written(moment, form)
            }
        };
        let count = |seconds: i64| (seconds / form.parse::<i64>().unwrap_or(1).max(1)).to_string();
        match name {
            "utc" | "start" => result.push_str(&moment(&start)),
            "utcend" | "end" => result.push_str(&moment(&stop)),
            "lutc" | "now" | "timestamp" => result.push_str(&moment(&current)),
            "duration" => result.push_str(&count(span.stop - span.start)),
            "offset" => result.push_str(&count(now - span.start)),
            "Y" | "m" | "d" | "H" | "M" | "S" => result.push_str(&written(&start.1, name)),
            _ => return None,
        }
        rest = &rest[close + 1..];
    }
    result.push_str(rest);
    Some(result)
}

fn written(moment: &DateTime, form: &str) -> String {
    form.chars()
        .map(|part| match part {
            'Y' => format!("{:04}", moment.year()),
            'm' => format!("{:02}", moment.month()),
            'd' => format!("{:02}", moment.day()),
            'H' => format!("{:02}", moment.hour()),
            'M' => format!("{:02}", moment.minute()),
            'S' => format!("{:02}", moment.second()),
            other => other.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist;

    const SPAN: Span = Span {
        start: 1_798_219_800,
        stop: 1_798_221_600,
    };
    const NOW: i64 = 1_798_230_000;

    fn past(attributes: &str, live: &str, zone: &str) -> Option<String> {
        let list = playlist::parse(
            format!("#EXTINF:-1 {attributes},A\n{live}\n").as_bytes(),
            None,
        )
        .unwrap();
        address(&list.entries[0], SPAN, NOW, zone).map(|address| address.reveal().to_owned())
    }

    #[test]
    fn fills_templates() {
        assert_eq!(
            past("catchup=\"append\" catchup-source=\"?a=${start}&b={duration:60}&c={utc:Y-m-d}&d=${offset}\"", "http://a.example/1", "").unwrap(),
            "http://a.example/1?a=1798219800&b=30&c=2026-12-25&d=10200"
        );
        assert_eq!(
            past("catchup=\"default\" catchup-source=\"http://b.example/{Y}/{m}/{d}/{H}{M}{S}/{utcend}-{lutc}\"", "http://a.example/1", "").unwrap(),
            "http://b.example/2026/12/25/173000/1798221600-1798230000"
        );
        assert_eq!(
            past(
                "catchup=\"append\" catchup-source=\"?a={catchup-id}\"",
                "http://a.example/1",
                ""
            ),
            None
        );
        assert_eq!(
            past("catchup=\"shift\"", "http://a.example/1?t=2", "").unwrap(),
            "http://a.example/1?t=2&utc=1798219800&lutc=1798230000"
        );
    }

    #[test]
    fn knows_the_paths_of_servers() {
        assert_eq!(
            past(
                "catchup=\"flussonic\"",
                "http://a.example/5/mpegts?token=x",
                ""
            )
            .unwrap(),
            "http://a.example/5/timeshift_abs-1798219800.ts?token=x"
        );
        assert_eq!(
            past("catchup=\"fs\"", "http://a.example/5/index.m3u8", "").unwrap(),
            "http://a.example/5/timeshift_rel-10200.m3u8"
        );
        assert_eq!(
            past("catchup=\"fs\"", "http://a.example/5/mono.m3u8", "").unwrap(),
            "http://a.example/5/mono-timeshift_rel-10200.m3u8"
        );
        for live in ["http://a.example/live/u/p/9.ts", "http://a.example/u/p/9"] {
            assert_eq!(
                past("catchup=\"xc\"", live, "Europe/Amsterdam").unwrap(),
                "http://a.example/timeshift/u/p/31/2026-12-25:18-30/9.ts"
            );
        }
        assert_eq!(past("catchup=\"xc\"", "http://a.example/9", ""), None);
        assert_eq!(past("", "http://a.example/9", ""), None);
    }

    #[test]
    fn knows_how_far_back_it_goes() {
        let list = playlist::parse(b"#EXTINF:-1 catchup=\"shift\" catchup-days=\"2\",A\nhttp://a.example/1\n#EXTINF:-1,B\nhttp://a.example/2\n", None).unwrap();
        let entry = &list.entries[0];
        assert!(is_kept(entry, NOW - 86_400, NOW));
        assert!(!is_kept(entry, NOW - 3 * 86_400, NOW));
        assert!(!is_kept(entry, NOW + 1, NOW));
        assert!(!is_kept(&list.entries[1], NOW - 60, NOW));
    }
}
