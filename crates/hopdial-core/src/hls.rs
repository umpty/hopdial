//! Playlists of single streams (HLS), rewritten so that the engine only ever asks hopdial for what they name.
//!
//! The engine never sees an address of a stranger this way. What can be fetched, how many connections are open and what
//! a redirect may lead to is decided in one place, and no login gets into the engine.

use crate::address::Address;
use crate::text;

/// The largest playlist that is read, in bytes.
pub const LARGEST: usize = 8 * 1024 * 1024;
const MOST_PARTS: usize = 100_000;
/// The most qualities of one stream that are looked at.
pub const MOST_QUALITIES: usize = 64;

/// What a playlist names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Another playlist.
    Playlist,
    /// A piece of the stream.
    Segment,
    /// What the pieces need to be read.
    Start,
    /// The key of a piece.
    Key,
}

/// One of the qualities of a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quality {
    /// Bits per second.
    pub bandwidth: u64,
    /// Lines of the picture, or 0 when they are not said.
    pub height: u32,
}

/// Why a playlist cannot be played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HlsError {
    /// It is locked for players that have an agreement with the provider.
    #[error("Protected by the provider")]
    Protected,
    /// There is nothing in it that can be fetched.
    #[error("The stream has nothing to play")]
    Empty,
}

/// The value of an attribute, without its quotes.
fn attribute<'line>(line: &'line str, name: &str) -> Option<&'line str> {
    let (start, end) = place(line, name)?;
    Some(line[start..end].trim_matches('"'))
}

fn place(line: &str, name: &str) -> Option<(usize, usize)> {
    let mut from = line.find(':')? + 1;
    while from < line.len() {
        let equals = from + line[from..].find('=')?;
        let key = line[from..equals].trim();
        let start = equals + 1;
        let end = if line[start..].starts_with('"') {
            start + 1 + line[start + 1..].find('"')? + 1
        } else {
            line[start..]
                .find(',')
                .map_or(line.len(), |end| start + end)
        };
        if key == name {
            return Some((start, end));
        }
        from = end + usize::from(line[end..].starts_with(','));
    }
    None
}

/// The qualities a stream has, in the order of its playlist. Empty for a playlist that names the pieces itself.
pub fn qualities(text: &str) -> Vec<Quality> {
    text.lines()
        .filter(|line| line.starts_with("#EXT-X-STREAM-INF:"))
        .take(MOST_QUALITIES)
        .map(|line| Quality {
            bandwidth: attribute(line, "BANDWIDTH")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0),
            height: attribute(line, "RESOLUTION")
                .and_then(|value| value.split_once('x'))
                .and_then(|(_, height)| height.parse().ok())
                .unwrap_or(0),
        })
        .collect()
}

/// The best quality that has at most `highest` lines, or the smallest one when all have more.
pub fn choose(qualities: &[Quality], highest: u32) -> usize {
    let fitting = qualities
        .iter()
        .enumerate()
        .filter(|(_, quality)| quality.height <= highest);
    fitting
        .max_by_key(|(place, quality)| {
            (quality.height, quality.bandwidth, std::cmp::Reverse(*place))
        })
        .or_else(|| {
            qualities
                .iter()
                .enumerate()
                .min_by_key(|(_, quality)| (quality.height, quality.bandwidth))
        })
        .map_or(0, |(place, _)| place)
}

/// Writes a line that the engine needs as it is, without anything that could name an address or a login.
fn keep(result: &mut String, tag: &str, line: &str) {
    if tag == "#EXTINF" {
        // The title is for people, and the engine shows it where it can be read.
        let length = line.split(',').next().unwrap_or_default();
        result.push_str(&text::scrub(length));
        result.push(',');
    } else {
        result.push_str(&text::scrub(line));
    }
    result.push('\n');
}

/// Writes a playlist again with every address replaced by what `replace` makes of it. Of a playlist with qualities only
/// the one at `quality` stays, with the sound and the subtitles that belong to it.
pub fn rewrite(
    text: &str,
    base: &Address,
    quality: usize,
    mut replace: impl FnMut(Address, Part) -> String,
) -> Result<String, HlsError> {
    let streams: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("#EXT-X-STREAM-INF:"))
        .take(MOST_QUALITIES)
        .collect();
    let chosen = streams.get(quality).or(streams.first()).copied();
    let groups: Vec<&str> = ["AUDIO", "SUBTITLES"]
        .iter()
        .filter_map(|name| attribute(chosen?, name))
        .collect();
    let mut result = String::with_capacity(text.len() + 1024);
    let mut parts = 0;
    let mut keeps = chosen.is_none();
    let mut stream = 0;
    let wanted = if quality < streams.len() { quality } else { 0 };

    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('#') {
            if keeps
                && parts < MOST_PARTS
                && let Ok(address) = base.join(line)
            {
                let part = if chosen.is_some() {
                    Part::Playlist
                } else {
                    Part::Segment
                };
                result.push_str(&replace(address, part));
                result.push('\n');
                parts += 1;
            }
            keeps = chosen.is_none();
            continue;
        }
        let tag = line.split(':').next().unwrap_or_default();
        let part = match tag {
            "#EXT-X-STREAM-INF" => {
                keeps = stream == wanted;
                stream += 1;
                if keeps {
                    result.push_str(&text::scrub(line));
                    result.push('\n');
                }
                continue;
            }
            "#EXT-X-MEDIA" => {
                if !attribute(line, "GROUP-ID").is_some_and(|group| groups.contains(&group)) {
                    continue;
                }
                Part::Playlist
            }
            "#EXT-X-KEY" => match attribute(line, "METHOD") {
                Some("NONE" | "AES-128") => Part::Key,
                _ => return Err(HlsError::Protected),
            },
            "#EXT-X-MAP" => Part::Start,
            "#EXT-X-SESSION-KEY" => match attribute(line, "METHOD") {
                Some("NONE" | "AES-128") => continue,
                _ => return Err(HlsError::Protected),
            },
            // What is left out is an extra that the engine can do without. It could name addresses.
            "#EXTM3U"
            | "#EXTINF"
            | "#EXT-X-VERSION"
            | "#EXT-X-TARGETDURATION"
            | "#EXT-X-MEDIA-SEQUENCE"
            | "#EXT-X-DISCONTINUITY"
            | "#EXT-X-DISCONTINUITY-SEQUENCE"
            | "#EXT-X-ENDLIST"
            | "#EXT-X-PLAYLIST-TYPE"
            | "#EXT-X-BYTERANGE"
            | "#EXT-X-PROGRAM-DATE-TIME"
            | "#EXT-X-INDEPENDENT-SEGMENTS"
            | "#EXT-X-START" => {
                keep(&mut result, tag, line);
                continue;
            }
            _ => continue,
        };
        if let Some((start, end)) = place(line, "URI") {
            let Ok(address) = base.join(line[start..end].trim_matches('"')) else {
                continue;
            };
            result.push_str(&text::scrub(&line[..start]));
            result.push('"');
            result.push_str(&replace(address, part));
            result.push('"');
            result.push_str(&text::scrub(&line[end..]));
        } else {
            result.push_str(&text::scrub(line));
        }
        result.push('\n');
    }
    // A live playlist can be empty for a moment, one with qualities cannot.
    if parts == 0 && chosen.is_some() {
        return Err(HlsError::Empty);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn base() -> Address {
        Address::new("http://a.example/live/user/word/1.m3u8?t=1").unwrap()
    }

    fn rewritten(text: &str, quality: usize) -> (Result<String, HlsError>, Vec<(String, Part)>) {
        let mut found = Vec::new();
        let result = rewrite(text, &base(), quality, |address, part| {
            found.push((address.reveal().to_owned(), part));
            format!("/{}", found.len())
        });
        (result, found)
    }

    #[test]
    fn replaces_every_address() {
        let (text, found) = rewritten(
            concat!(
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-KEY:METHOD=AES-128,URI=\"http://k.example/user/key\",IV=0x1\n",
                "#EXT-X-MAP:URI=\"start.mp4\",BYTERANGE=\"5@0\"\n#EXT-X-PRELOAD-HINT:TYPE=PART,URI=\"http://10.0.0.1/\"\n",
                "#EXTINF:4,\nseg/1.ts\n#EXTINF:4,\nhttp://b.example/user/2.ts\n#EXTINF:4,\nfile:///etc/passwd\n#EXT-X-ENDLIST\n",
            ),
            0,
        );
        assert_eq!(
            text.unwrap(),
            concat!(
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-KEY:METHOD=AES-128,URI=\"/1\",IV=0x1\n#EXT-X-MAP:URI=\"/2\",BYTERANGE=\"5@0\"\n",
                "#EXTINF:4,\n/3\n#EXTINF:4,\n/4\n#EXTINF:4,\n#EXT-X-ENDLIST\n",
            )
        );
        assert_eq!(found[0], ("http://k.example/user/key".into(), Part::Key));
        assert_eq!(
            found[1],
            (
                "http://a.example/live/user/word/start.mp4".into(),
                Part::Start
            )
        );
        assert_eq!(
            found[2],
            (
                "http://a.example/live/user/word/seg/1.ts".into(),
                Part::Segment
            )
        );
        assert_eq!(found.len(), 4);
    }

    const QUALITIES: &str = concat!(
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"low\",NAME=\"x\",URI=\"low.m3u8\"\n",
        "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"high\",NAME=\"a, b\",URI=\"high.m3u8\"\n",
        "#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,AUDIO=\"low\"\n360.m3u8\n",
        "#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,CODECS=\"avc1,mp4a\",AUDIO=\"high\"\n1080.m3u8\n",
        "#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1,URI=\"i.m3u8\"\n",
    );

    #[test]
    fn keeps_one_quality_with_its_sound() {
        let found = qualities(QUALITIES);
        assert_eq!(
            found,
            [
                Quality {
                    bandwidth: 800_000,
                    height: 360
                },
                Quality {
                    bandwidth: 6_000_000,
                    height: 1080
                }
            ]
        );
        assert_eq!(
            (
                choose(&found, 2160),
                choose(&found, 720),
                choose(&found, 100),
                choose(&[], 1)
            ),
            (1, 0, 0, 0)
        );
        let (text, found) = rewritten(QUALITIES, 1);
        assert_eq!(
            found
                .iter()
                .map(|(address, _)| address.rsplit('/').next().unwrap())
                .collect::<Vec<_>>(),
            ["high.m3u8", "1080.m3u8"]
        );
        assert_eq!(text.unwrap().lines().count(), 4);
        assert_eq!(rewritten(QUALITIES, 9).1.len(), 2);
    }

    #[test]
    fn what_the_engine_gets_holds_no_login() {
        let text = concat!(
            "#EXTM3U\n#EXT-X-PROGRAM-DATE-TIME:http://USER:SECRET@h.example/x\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"http://USER:SECRET@h.example/x\",URI=\"a.m3u8\"\n",
            "#EXT-X-STREAM-INF:BANDWIDTH=1,NAME=\"https://h.example/live/USER/SECRET/1.ts\",AUDIO=\"a\"\n1.m3u8\n",
            "#EXTINF:4,http://USER:SECRET@h.example/?password=SECRET\n2.ts\n",
        );
        for text in [text, &text.replace("#EXT-X-STREAM-INF", "#EXT-X-ALIEN")] {
            let (result, _) = rewritten(text, 0);
            let result = result.unwrap();
            assert!(
                !result.contains("SECRET") && !result.contains("USER"),
                "{result}"
            );
        }
    }

    #[test]
    fn a_playlist_cannot_name_endless_qualities() {
        let text = "#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=1x1\nx.m3u8\n".repeat(100_000);
        assert!(qualities(&text).len() <= 64);
        let (result, found) = rewritten(&text, 63);
        assert!(result.is_ok());
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn says_what_cannot_be_played() {
        assert_eq!(
            rewritten(
                "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"\n1.ts",
                0
            )
            .0,
            Err(HlsError::Protected)
        );
        assert_eq!(
            rewritten("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n", 0).0,
            Err(HlsError::Empty)
        );
        assert!(rewritten("#EXTM3U\n#EXT-X-TARGETDURATION:4\n", 0).0.is_ok());
    }

    proptest! {
        #[test]
        fn no_address_ever_gets_through(parts in proptest::collection::vec(prop::sample::select(vec![
            "#EXTM3U", "#EXT-X-KEY:", "#EXT-X-MAP:", "#EXT-X-MEDIA:", "#EXT-X-STREAM-INF:", "#EXTINF:4,", "#EXT-X-X:", "METHOD=AES-128",
            "METHOD=NONE", "URI=", "\"", ",", "GROUP-ID=\"a\"", "AUDIO=\"a\"", "http://secret.example/1.ts", "\n", "\r\n", " ", "é"]), 0..40)) {
            if let Ok(text) = rewrite(&parts.concat(), &base(), 0, |_, _| "/x".into()) {
                for line in text.lines().filter(|line| !line.starts_with('#')) {
                    prop_assert_eq!(line, "/x");
                }
                for line in text.lines().filter(|line| line.starts_with("#EXT-X-KEY") || line.starts_with("#EXT-X-MAP")) {
                    if let Some(address) = attribute(line, "URI") {
                        prop_assert_eq!(address, "/x");
                    }
                }
            }
        }
    }
}
