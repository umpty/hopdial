use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

const LONGEST: usize = 16 * 1024;

/// What the engine asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) path: String,
    pub(crate) from: Option<u64>,
    pub(crate) range: Option<String>,
    pub(crate) wants_body: bool,
}

/// Reads the head of a request. The engine asks simple questions, so anything else is refused.
pub(crate) async fn read(source: &mut (impl AsyncRead + Unpin)) -> io::Result<Request> {
    let mut head = Vec::with_capacity(1024);
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= LONGEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        head.push(source.read_u8().await?);
    }
    parse(&head).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn parse(head: &[u8]) -> Option<Request> {
    let head = std::str::from_utf8(head).ok()?;
    let mut lines = head.split("\r\n");
    let mut words = lines.next()?.split(' ');
    let wants_body = match words.next()? {
        "GET" => true,
        "HEAD" => false,
        _ => return None,
    };
    let path = words.next()?.to_owned();
    let range = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("range"))
        .map(|(_, value)| value.trim().to_owned())
        .filter(|range| {
            range.strip_prefix("bytes=").is_some_and(|range| {
                range.split_once('-').is_some_and(|(from, to)| {
                    !from.is_empty()
                        && [from, to]
                            .iter()
                            .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
                })
            })
        });
    let from = range.as_deref().and_then(|range| {
        range
            .strip_prefix("bytes=")?
            .split('-')
            .next()?
            .parse()
            .ok()
    });
    Some(Request {
        path,
        from,
        range,
        wants_body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_engine_asks() {
        let request =
            parse(b"GET /a/1/0.ts HTTP/1.1\r\nHost: x\r\nrange: bytes=5-\r\n\r\n").unwrap();
        assert_eq!(
            (
                request.path.as_str(),
                request.from,
                request.range.as_deref()
            ),
            ("/a/1/0.ts", Some(5), Some("bytes=5-"))
        );
        assert_eq!(
            parse(b"GET / HTTP/1.1\r\nRange: bytes=-5\r\n\r\n")
                .unwrap()
                .range,
            None
        );
        assert_eq!(
            parse(b"GET / HTTP/1.1\r\nRange: bytes=1-2\r\n X: y\r\n\r\n")
                .unwrap()
                .from,
            Some(1)
        );
        assert!(!parse(b"HEAD / HTTP/1.1\r\n\r\n").unwrap().wants_body);
        assert_eq!(parse(b"POST / HTTP/1.1\r\n\r\n"), None);
        assert_eq!(parse(b"\r\n\r\n"), None);
    }
}
