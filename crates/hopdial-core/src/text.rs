//! Text of strangers: any encoding, any length, any character.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The longest name that is kept, in characters.
pub const LONGEST_NAME: usize = 200;

const WINDOWS_1252: [u16; 32] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0xFFFD, 0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0xFFFD, 0x017E, 0x0178,
];

/// Reads UTF-8, and takes what is not UTF-8 for Windows-1252.
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes
            .iter()
            .map(|&byte| match byte {
                0x80..=0x9F => char::from_u32(u32::from(WINDOWS_1252[usize::from(byte - 0x80)]))
                    .unwrap_or(char::REPLACEMENT_CHARACTER),
                _ => char::from(byte),
            })
            .collect(),
    }
}

/// Turns UTF-16 with a byte order mark into UTF-8, and drops the mark of UTF-8. `None` leaves the bytes as they are.
pub fn without_mark(bytes: &[u8]) -> Option<Vec<u8>> {
    let units = |swap: fn([u8; 2]) -> u16| {
        let units = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| swap([pair[0], pair[1]]));
        char::decode_utf16(units)
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
            .into_bytes()
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => Some(rest.to_vec()),
        [0xFF, 0xFE, ..] => Some(units(u16::from_le_bytes)),
        [0xFE, 0xFF, ..] => Some(units(u16::from_be_bytes)),
        _ => None,
    }
}

/// Whether a character has no place in a line of text: controls, and marks that hide or reorder what is around them.
pub fn is_deceiving(character: char) -> bool {
    character.is_control()
        || matches!(character,
            '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}' | '\u{200E}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// One line that is safe to show: no controls, single spaces, at most `longest` characters.
pub fn line(text: &str, longest: usize) -> String {
    let mut result = String::with_capacity(text.len().min(longest * 4));
    let mut length = 0;
    let mut gap = false;
    for character in text.chars() {
        if character.is_whitespace() {
            gap = length > 0;
            continue;
        }
        if is_deceiving(character) {
            continue;
        }
        if length + usize::from(gap) >= longest {
            break;
        }
        if gap {
            result.push(' ');
            length += 1;
            gap = false;
        }
        result.push(character);
        length += 1;
    }
    result
}

/// One line that is safe to show, with every address in it cut back to its scheme and host: lists and guides of
/// strangers write the address of a stream, with its login, where a name should be.
pub fn shown(text: &str, longest: usize) -> String {
    let line = line(text, longest);
    if line.contains(['/', '@', '?']) {
        scrub(&line)
    } else {
        line
    }
}

/// The name of a channel, a group or a programme.
pub fn name(text: &str) -> String {
    shown(text, LONGEST_NAME)
}

const SECRET_PATHS: [&str; 4] = ["/live/", "/movie/", "/series/", "/timeshift/"];

/// Cuts every address in a text back to scheme and host, and drops what looks like a login without a scheme.
pub fn scrub(text: &str) -> String {
    if !text.contains(['/', '@', '?']) {
        return text.to_owned();
    }
    let mut result = String::with_capacity(text.len());
    for token in text.split_inclusive(char::is_whitespace) {
        let word = token.trim_end_matches(char::is_whitespace);
        result.push_str(&scrub_word(word, 0));
        result.push_str(&token[word.len()..]);
    }
    result
}

fn scrub_word(word: &str, depth: u32) -> String {
    if let Some(place) = word.find("://") {
        let after = place + 3;
        let end = word[after..]
            .find(['"', '\'', '<', '>', '\u{201c}', '\u{201d}'])
            .map_or(word.len(), |found| after + found);
        let authority = word[after..end]
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        let mut result = format!("{}://{host}", &word[..place]);
        if depth < 8 {
            result.push_str(&scrub_word(&word[end..], depth + 1));
        }
        return result;
    }
    let before = word.split(['?', '/']).next().unwrap_or_default();
    if let Some((login, host)) = before.rsplit_once('@')
        && login.contains(':')
    {
        return host.to_owned();
    }
    if let Some((_, query)) = word.split_once('?')
        && query.contains('=')
    {
        return before.to_owned();
    }
    if SECRET_PATHS.iter().any(|path| word.contains(path)) {
        return word.split('/').next().unwrap_or_default().to_owned();
    }
    word.to_owned()
}

/// The form in which texts are compared: lower case, without accents.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.nfkd()
        .filter(|character| !is_combining_mark(*character))
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_utf_8_and_windows_1252() {
        assert_eq!(decode("Één".as_bytes()), "Één");
        assert_eq!(
            decode(b"Arte \xe9 \x80 \x81"),
            "Arte \u{e9} \u{20ac} \u{fffd}"
        );
    }

    #[test]
    fn reads_both_orders_of_utf_16() {
        assert_eq!(
            without_mark(b"\xff\xfeA\0\xe9\0").unwrap(),
            "A\u{e9}".as_bytes()
        );
        assert_eq!(
            without_mark(b"\xfe\xff\0A\0\xe9\0").unwrap(),
            "A\u{e9}".as_bytes()
        );
        assert_eq!(without_mark(b"\xef\xbb\xbfA").unwrap(), b"A");
        assert_eq!(without_mark(b"A"), None);
    }

    #[test]
    fn a_name_cannot_deceive() {
        assert_eq!(name("  a\u{202e}b\r\n\tc\u{1b}[31m \u{200b} "), "ab c[31m");
        assert_eq!(name(&"x ".repeat(500)).chars().count(), LONGEST_NAME - 1);
        assert_eq!(name("\u{0}\n"), "");
    }

    #[test]
    fn an_address_in_a_name_shows_only_its_host() {
        for (text, shown) in [
            (
                "http://u:p@h.example:80/live/u/p/1.ts?x=1",
                "http://h.example:80",
            ),
            ("Go: HTTPS://h.example/a b", "Go: HTTPS://h.example b"),
            ("NAME=\"http://u:p@h/x\",X", "NAME=\"http://h\",X"),
            ("a http:\u{200b}//u:p@h/x", "a http://h"),
            ("u:p@h.example/x", "h.example"),
            ("get.php?username=u&password=p", "get.php"),
            ("h.example/live/u/p/1.ts", "h.example"),
            ("mail me@h.example now? yes", "mail me@h.example now? yes"),
            ("http://a/http://b/http://c@d/", "http://a"),
            ("plain name", "plain name"),
        ] {
            assert_eq!(name(text), shown, "{text}");
        }
    }

    #[test]
    fn a_name_keeps_the_joiners_of_its_script() {
        assert_eq!(name("می\u{200c}خواهم"), "می\u{200c}خواهم");
    }

    #[test]
    fn folds_accents_and_case() {
        assert_eq!(fold("ARTÉ Žluťák"), "arte zlutak");
        assert_eq!(fold("NPO 1"), "npo 1");
        assert_eq!(fold("Россия"), "россия");
    }
}
