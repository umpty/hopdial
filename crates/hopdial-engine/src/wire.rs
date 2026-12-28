//! What the program and its decoder say to each other: messages of words, each with its length in front.
//!
//! Either side reads what the other sent as what a stranger sent. Every size is checked before anything is made for it.

use std::io::{self, Read, Write};

use crate::player::{End, Event};

/// The most bytes in one message.
pub(crate) const LARGEST: usize = 1 << 20;
/// The most words in one message.
pub(crate) const MOST_WORDS: usize = 4096;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

/// Writes one message.
pub(crate) fn write(out: &mut impl Write, words: &[&[u8]]) -> io::Result<()> {
    let body: usize = 4 + words.iter().map(|word| 4 + word.len()).sum::<usize>();
    if body > LARGEST || words.len() > MOST_WORDS {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut message = Vec::with_capacity(4 + body);
    let number = |length: usize| u32::try_from(length).map_err(|_| invalid());
    message.extend(number(body)?.to_le_bytes());
    message.extend(number(words.len())?.to_le_bytes());
    for word in words {
        message.extend(number(word.len())?.to_le_bytes());
        message.extend_from_slice(word);
    }
    out.write_all(&message)?;
    out.flush()
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> io::Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count).ok_or_else(invalid)?;
        self.0 = tail;
        Ok(head)
    }

    fn number(&mut self) -> io::Result<usize> {
        let bytes: [u8; 4] = self.take(4)?.try_into().map_err(|_| invalid())?;
        usize::try_from(u32::from_le_bytes(bytes)).map_err(|_| invalid())
    }
}

/// Reads one message. An end of the input is an error of the kind `UnexpectedEof`.
pub(crate) fn read(input: &mut impl Read) -> io::Result<Vec<Vec<u8>>> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let body = usize::try_from(u32::from_le_bytes(size)).map_err(|_| invalid())?;
    if !(4..=LARGEST).contains(&body) {
        return Err(invalid());
    }
    let mut bytes = vec![0; body];
    input.read_exact(&mut bytes)?;
    let mut cursor = Cursor(bytes.as_slice());
    let count = cursor.number()?;
    if count > MOST_WORDS {
        return Err(invalid());
    }
    let mut words = Vec::with_capacity(count);
    for _ in 0..count {
        let length = cursor.number()?;
        words.push(cursor.take(length)?.to_vec());
    }
    if !cursor.0.is_empty() {
        return Err(invalid());
    }
    Ok(words)
}

/// The letter that stands for an event.
pub(crate) fn event_code(event: Event) -> Option<u8> {
    Some(match event {
        Event::Loaded => b'L',
        Event::Started => b'S',
        Event::Ended(End::Finished) => b'F',
        Event::Ended(End::Stopped) => b'X',
        Event::Ended(End::Failed) => b'E',
        Event::Picture => b'P',
        Event::Other => return None,
    })
}

/// The event that a letter stands for.
pub(crate) fn event_of(code: &[u8]) -> Option<Event> {
    Some(match code {
        b"L" => Event::Loaded,
        b"S" => Event::Started,
        b"F" => Event::Ended(End::Finished),
        b"X" => Event::Ended(End::Stopped),
        b"E" => Event::Ended(End::Failed),
        b"P" => Event::Picture,
        _ => return None,
    })
}

/// A number that was written as text.
pub(crate) fn number(word: &[u8]) -> Option<u32> {
    std::str::from_utf8(word).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_every_event_by_a_letter() {
        for event in [
            Event::Loaded,
            Event::Started,
            Event::Ended(End::Finished),
            Event::Ended(End::Stopped),
            Event::Ended(End::Failed),
            Event::Picture,
        ] {
            assert_eq!(event_of(&[event_code(event).unwrap()]), Some(event));
        }
        assert_eq!(event_code(Event::Other), None);
        assert_eq!(event_of(b"LL"), None);
        assert_eq!(event_of(b""), None);
        assert_eq!(number(b"12"), Some(12));
        assert_eq!(number(b"-1"), None);
        assert_eq!(number(b"\xff"), None);
    }

    fn round(words: &[&[u8]]) -> io::Result<Vec<Vec<u8>>> {
        let mut bytes = Vec::new();
        write(&mut bytes, words)?;
        read(&mut bytes.as_slice())
    }

    #[test]
    fn carries_words() {
        let words: [&[u8]; 3] = [b"get", b"", b"a\0b\n\xff"];
        assert_eq!(round(&words).unwrap(), words.map(<[u8]>::to_vec));
        assert_eq!(round(&[]).unwrap().len(), 0);
    }

    #[test]
    fn refuses_what_is_too_large_to_send() {
        let big = vec![0; LARGEST];
        assert!(round(&[&big]).is_err());
        let many = vec![&b""[..]; MOST_WORDS + 1];
        assert!(round(&many).is_err());
    }

    #[test]
    fn reads_nothing_that_lies() {
        let bad: [&[u8]; 8] = [
            // Too short for its own count.
            &[3, 0, 0, 0, 1, 0, 0],
            // A size that is too large, which must not be made.
            &[0xff, 0xff, 0xff, 0xff],
            &[0, 0, 0, 0],
            // A word longer than the message.
            &[12, 0, 0, 0, 1, 0, 0, 0, 200, 0, 0, 0, 7, 7, 7, 7],
            // More words than the count says.
            &[9, 0, 0, 0, 0, 0, 0, 0, 1],
            // A count that no message can hold.
            &[8, 0, 0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0],
            // Cut off in the middle.
            &[20, 0, 0, 0, 1],
            &[],
        ];
        for bytes in bad {
            assert!(read(&mut &bytes[..]).is_err(), "{bytes:?}");
        }
        assert_eq!(
            read(&mut &[][..]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
