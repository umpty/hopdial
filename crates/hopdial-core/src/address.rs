//! Addresses. Those of television hold a name and a password, so an address never prints itself.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::Url;

/// The longest address that is read, in bytes.
pub const LONGEST: usize = 8 * 1024;

/// An address that can hold a login. Printing it gives the host and nothing else.
#[derive(Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Address(Box<str>);

/// Why a text is no address that can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// It cannot be read as an address.
    #[error("Not an address")]
    Malformed,
    /// Its scheme is not one of http and https.
    #[error("Only http and https addresses")]
    Scheme,
}

impl Address {
    /// An address that leads nowhere, for what is not on the web.
    pub fn nowhere() -> Self {
        Self("http://nowhere.invalid/".into())
    }

    /// Reads an address of the web.
    pub fn new(text: &str) -> Result<Self, AddressError> {
        let text = text.trim();
        if text.len() > LONGEST {
            return Err(AddressError::Malformed);
        }
        let url = Url::parse(text).map_err(|_| AddressError::Malformed)?;
        Self::from_url(&url)
    }

    fn from_url(url: &Url) -> Result<Self, AddressError> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(AddressError::Scheme);
        }
        if url.host_str().is_none_or(str::is_empty) {
            return Err(AddressError::Malformed);
        }
        Ok(Self(url.as_str().into()))
    }

    /// Reads an address that is written relative to this one.
    pub fn join(&self, text: &str) -> Result<Self, AddressError> {
        if text.len() > LONGEST {
            return Err(AddressError::Malformed);
        }
        let url = self.url().ok_or(AddressError::Malformed)?.join(text.trim());
        Self::from_url(&url.map_err(|_| AddressError::Malformed)?)
    }

    /// The whole address with everything secret in it, for the one place that opens it.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    fn url(&self) -> Option<Url> {
        Url::parse(&self.0).ok()
    }

    /// The name of the host, which is all that may be shown.
    pub fn host(&self) -> String {
        self.url()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// The host with its port: what a provider counts connections for.
    pub fn origin(&self) -> String {
        let Some(url) = self.url() else {
            return String::new();
        };
        format!(
            "{}:{}",
            url.host_str().unwrap_or_default(),
            url.port_or_known_default().unwrap_or_default()
        )
    }

    /// Whether the host is written as an address inside of a home, an office or this machine.
    pub fn is_written_as_local(&self) -> bool {
        match self.url().as_ref().and_then(Url::host) {
            Some(url::Host::Ipv4(ip)) => is_local(IpAddr::V4(ip)),
            Some(url::Host::Ipv6(ip)) => is_local(IpAddr::V6(ip)),
            Some(url::Host::Domain(name)) => {
                let name = name.trim_end_matches('.');
                name == "localhost"
                    || name.ends_with(".localhost")
                    || name.rsplit('.').next() == Some("local")
                    || !name.contains('.')
            }
            None => false,
        }
    }

    /// The end of the path, such as `ts` or `m3u8`, in lower case.
    pub fn extension(&self) -> String {
        let Some(url) = self.url() else {
            return String::new();
        };
        let name = url.path().rsplit('/').next().unwrap_or_default();
        match name.rsplit_once('.') {
            Some((_, end)) if end.len() <= 5 => end.to_ascii_lowercase(),
            _ => String::new(),
        }
    }

    /// The parts of the path.
    pub fn segments(&self) -> Vec<String> {
        self.url()
            .and_then(|url| {
                url.path_segments()
                    .map(|parts| parts.map(str::to_owned).collect())
            })
            .unwrap_or_default()
    }
}

impl fmt::Display for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.host())
    }
}

impl fmt::Debug for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Address({})", self.host())
    }
}

/// Whether an address belongs to this machine or to a network that is not the internet.
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_local_v4(ip),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map_or_else(|| is_local_v6(ip), is_local_v4),
    }
}

fn is_local_v4(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || first == 0
        || (first == 100 && (64..128).contains(&second))
        || (first == 192 && second == 0 && ip.octets()[2] == 0)
        || (first == 198 && (second == 18 || second == 19))
        || first >= 240
}

fn is_local_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    // Addresses that carry an IPv4 address inside lead to it through a translator.
    let inner = match ip.segments() {
        [0x64, 0xff9b, 0, 0, 0, 0, high, low] | [0x2002, high, low, ..] => {
            Some(Ipv4Addr::from((u32::from(high) << 16) | u32::from(low)))
        }
        _ => None,
    };
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (first & 0xfe00) == 0xfc00
        || (first & 0xffc0) == 0xfe80
        || inner.is_some_and(is_local_v4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_prints_a_login() {
        let address =
            Address::new("http://user:word@tv.example:8080/live/name/pass/1.ts?token=abc").unwrap();
        for text in [
            format!("{address}"),
            format!("{address:?}"),
            format!("{:#?}", Some(&address)),
        ] {
            assert!(text.contains("tv.example"));
            for secret in ["user", "word", "name", "pass", "abc"] {
                assert!(!text.contains(secret));
            }
        }
        assert_eq!(address.origin(), "tv.example:8080");
        assert_eq!(address.extension(), "ts");
    }

    #[test]
    fn takes_only_the_web() {
        assert_eq!(
            Address::new("file:///etc/passwd"),
            Err(AddressError::Scheme)
        );
        assert_eq!(
            Address::new("rtsp://a.example/1"),
            Err(AddressError::Scheme)
        );
        assert_eq!(Address::new("nothing"), Err(AddressError::Malformed));
        assert_eq!(
            Address::new(&format!("http://a.example/{}", "x".repeat(LONGEST))),
            Err(AddressError::Malformed)
        );
        let base = Address::new("http://a.example/live/list.m3u8?x=1").unwrap();
        assert_eq!(
            base.join("2.ts").unwrap().reveal(),
            "http://a.example/live/2.ts"
        );
        assert_eq!(base.join("//b.example/2.ts").unwrap().host(), "b.example");
        assert_eq!(base.join("file:///etc/passwd"), Err(AddressError::Scheme));
    }

    #[test]
    fn knows_local_networks() {
        for text in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.16.9.9",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:192.168.1.1",
            "64:ff9b::a00:1",
            "2002:c0a8:101::1",
        ] {
            assert!(is_local(text.parse().unwrap()), "{text}");
        }
        for text in [
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "2a00:1450::1",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
        ] {
            assert!(!is_local(text.parse().unwrap()), "{text}");
        }
        for text in [
            "http://192.168.1.1/",
            "http://localhost:80/",
            "http://router/",
            "http://tv.local/",
            "http://[::1]/",
            "http://0x7f.1/",
        ] {
            assert!(Address::new(text).unwrap().is_written_as_local(), "{text}");
        }
        assert!(
            !Address::new("http://tv.example/")
                .unwrap()
                .is_written_as_local()
        );
    }
}
