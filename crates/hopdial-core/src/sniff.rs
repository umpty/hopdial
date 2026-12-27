//! What a stream is, judged by its first bytes and not by its name or by what the server says.

/// How many bytes are enough to tell.
pub const ENOUGH: usize = 1024;

/// What was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    /// An MPEG transport stream, with the place of its first whole packet.
    Transport(usize),
    /// A playlist of the HLS form.
    Playlist,
    /// A file or stream with pictures or sound.
    Media,
    /// A page of the web, which is what an expired login often gives.
    WebPage,
    /// Nothing at all.
    Nothing,
    /// Something else, which is not given to the engine: it knows forms that name other files and addresses.
    Unknown,
}

const PACKET: usize = 188;

/// Tells what bytes are the beginning of.
pub fn sniff(bytes: &[u8]) -> Content {
    if bytes.is_empty() {
        return Content::Nothing;
    }
    let words = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start();
    if words.starts_with(b"#EXTM3U") {
        return Content::Playlist;
    }
    if let Some(place) = packet(bytes) {
        return Content::Transport(place);
    }
    let start = words
        .get(..words.len().min(15))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if start.starts_with(b"<!doctype html")
        || start.starts_with(b"<html")
        || start.starts_with(b"<head")
    {
        return Content::WebPage;
    }
    if is_media(bytes) {
        Content::Media
    } else {
        Content::Unknown
    }
}

/// Where the first whole packet of a transport stream begins.
pub fn packet(bytes: &[u8]) -> Option<usize> {
    (0..bytes.len().min(PACKET)).find(|&start| {
        let marks = bytes[start..].iter().step_by(PACKET);
        let count = marks.len();
        count >= 3 && marks.take(5).all(|byte| *byte == 0x47)
    })
}

fn is_media(bytes: &[u8]) -> bool {
    let at = |place: usize, mark: &[u8]| bytes.get(place..place + mark.len()) == Some(mark);
    let is_box = [
        &b"ftyp"[..],
        b"moov",
        b"mdat",
        b"free",
        b"skip",
        b"wide",
        b"styp",
        b"moof",
        b"sidx",
        b"pnot",
    ]
    .iter()
    .any(|mark| at(4, mark));
    is_box
        || at(0, b"\x1a\x45\xdf\xa3")
        || (at(0, b"RIFF") && (at(8, b"AVI ") || at(8, b"WAVE")))
        || at(0, b"FLV\x01")
        || at(0, b"\x00\x00\x01\xba")
        || at(0, b"\x00\x00\x01\xb3")
        || at(0, b"OggS")
        || at(0, b"fLaC")
        || at(0, b"ID3")
        || at(0, b"\x30\x26\xb2\x75\x8e\x66\xcf\x11")
        || at(0, b"\x0b\x77")
        || at(0, b".RMF")
        || at(0, b"FORM")
        || (bytes[0] == 0xff && bytes.get(1).is_some_and(|byte| byte & 0xe0 == 0xe0))
        // Packets of 192 bytes, as cameras and discs have them.
        || (at(4, b"\x47") && at(196, b"\x47") && at(388, b"\x47"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_what_it_is() {
        let mut stream = vec![0; 1024];
        for place in (7..1024).step_by(188) {
            stream[place] = 0x47;
        }
        assert_eq!(sniff(&stream), Content::Transport(7));
        assert_eq!(
            sniff(b"\xef\xbb\xbf#EXTM3U\n#EXT-X-VERSION:3"),
            Content::Playlist
        );
        assert_eq!(
            sniff(b"\n<!DOCTYPE html><title>Login</title>"),
            Content::WebPage
        );
        assert_eq!(sniff(b"\x00\x00\x00\x20ftypisom"), Content::Media);
        assert_eq!(sniff(b"\x1a\x45\xdf\xa3\x01"), Content::Media);
        assert_eq!(sniff(b""), Content::Nothing);
        assert_eq!(sniff(b"{\"error\":1}"), Content::Unknown);
    }

    #[test]
    fn keeps_forms_that_name_others_from_the_engine() {
        for text in [
            "ffconcat version 1.0\nfile /etc/passwd",
            "v=0\r\no=- 0 0 IN IP4 10.0.0.1",
            "<?xml version=\"1.0\"?><MPD>",
            "[playlist]\nFile1=/etc/passwd",
        ] {
            assert_eq!(sniff(text.as_bytes()), Content::Unknown);
        }
    }
}
