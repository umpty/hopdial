use std::collections::HashSet;
use std::error::Error;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hopdial_core::address::{Address, is_local};
use hopdial_core::playlist::Headers;
use hopdial_core::session::Fault;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT_ENCODING, HeaderValue, LOCATION, RANGE, REFERER, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Client, Response, StatusCode};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

const MOST_REDIRECTS: usize = 8;
const OWN_NAME: &str = concat!("hopdial/", env!("CARGO_PKG_VERSION"));

/// How long things may take. Nothing waits for ever, whatever the other side does.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Until a connection is made.
    pub connect: Duration,
    /// How long nothing may arrive before a connection counts as broken.
    pub silence: Duration,
    /// Until the answer begins, all redirects together, and for a playlist of a stream to arrive whole.
    pub head: Duration,
    /// For something that is fetched whole, from the first request to the last byte.
    pub download: Duration,
    /// How long a download may go on without being as fast as `slowest`.
    pub grace: Duration,
    /// The least bytes a second that a download may average once `grace` is over.
    pub slowest: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(8),
            silence: Duration::from_secs(10),
            head: Duration::from_secs(40),
            download: Duration::from_mins(30),
            grace: Duration::from_secs(30),
            slowest: 2048,
        }
    }
}

/// Where a request may lead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Also into the network at home, for what a person typed or keeps in a file. From an address on the internet it
    /// still never leads there.
    Anywhere,
    /// Only to the internet, for what a list from the internet names.
    Internet,
}

#[derive(Debug)]
struct LocalRefused;

impl fmt::Display for LocalRefused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("leads into the local network")
    }
}

impl Error for LocalRefused {}

/// Finds addresses, and leaves out those that are not on the internet.
struct InternetOnly;

impl Resolve for InternetOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            let allowed: Vec<SocketAddr> = found
                .iter()
                .copied()
                .filter(|address| !is_local(address.ip()))
                .collect();
            if allowed.is_empty() && !found.is_empty() {
                return Err(LocalRefused.into());
            }
            let addresses: Addrs = Box::new(allowed.into_iter());
            Ok(addresses)
        })
    }
}

/// One request.
pub(crate) struct Ask<'ask> {
    pub(crate) address: &'ask Address,
    pub(crate) headers: Option<&'ask Headers>,
    pub(crate) range: Option<&'ask str>,
    pub(crate) reach: Reach,
    pub(crate) is_stream: bool,
}

/// Makes requests.
pub struct Web {
    limits: Limits,
    anywhere: Client,
    internet: Client,
    /// The host of the stream that is open, which goes before everything else.
    stream: watch::Sender<Option<String>>,
    /// Hosts that refused a stream while something else was fetched from them.
    strict: Mutex<HashSet<String>>,
    background: Mutex<Vec<(String, CancellationToken)>>,
}

impl Web {
    /// Prepares the two clients.
    pub fn new() -> io::Result<Self> {
        Self::with(Limits::default())
    }

    /// The same with other limits.
    pub fn with(limits: Limits) -> io::Result<Self> {
        let builder = || {
            Client::builder()
                .connect_timeout(limits.connect)
                .read_timeout(limits.silence)
                .redirect(Policy::none())
                .pool_max_idle_per_host(1)
                .pool_idle_timeout(Duration::from_secs(4))
                .user_agent(OWN_NAME)
        };
        Ok(Self {
            limits,
            anywhere: builder().build().map_err(|error| cause(&error))?,
            internet: builder()
                .dns_resolver(Arc::new(InternetOnly))
                .build()
                .map_err(|error| cause(&error))?,
            stream: watch::Sender::new(None),
            strict: Mutex::default(),
            background: Mutex::default(),
        })
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Asks for something and follows redirects. Gives the answer when it is a success, where it came from, and whether
    /// the first answer came from the network at home.
    pub(crate) async fn get(&self, ask: &Ask<'_>) -> Result<(Response, Address, bool), Fault> {
        tokio::time::timeout(self.limits.head, self.follow(ask))
            .await
            .unwrap_or(Err(Fault::Silent))
    }

    async fn follow(&self, ask: &Ask<'_>) -> Result<(Response, Address, bool), Fault> {
        let mut address = ask.address.clone();
        let mut reach = ask.reach;
        let mut first_is_home = None;
        for _ in 0..=MOST_REDIRECTS {
            if reach == Reach::Internet && address.is_written_as_local() {
                return Err(Fault::Local);
            }
            let client = if reach == Reach::Internet {
                &self.internet
            } else {
                &self.anywhere
            };
            let mut request = client.get(address.reveal());
            if ask.is_stream {
                // The bytes of a stream are counted, so they have to come as they are.
                request = request.header(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
            }
            if let Some(range) = ask.range {
                request = request.header(RANGE, range);
            }
            if let Some(headers) = ask.headers {
                if let Some(name) = &headers.user_agent {
                    request = request.header(USER_AGENT, &**name);
                }
                if let Some(page) = &headers.referrer {
                    request = request.header(REFERER, &**page);
                }
            }
            let response = request.send().await.map_err(|error| fault(&error))?;
            let is_home = response
                .remote_addr()
                .is_some_and(|remote| is_local(remote.ip()))
                || address.is_written_as_local();
            let is_first_home = *first_is_home.get_or_insert(is_home);
            if !is_home {
                reach = Reach::Internet;
            }
            let status = response.status();
            if status.is_redirection() && status != StatusCode::NOT_MODIFIED {
                let next = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|next| std::str::from_utf8(next.as_bytes()).ok());
                address = next
                    .and_then(|next| address.join(next).ok())
                    .ok_or(Fault::Gone(status.as_u16()))?;
                continue;
            }
            if !status.is_success() {
                return Err(Fault::from_status(status.as_u16()));
            }
            return Ok((response, address, is_first_home));
        }
        Err(Fault::Unreachable)
    }

    /// Says from which host a stream is open.
    pub(crate) fn set_stream(&self, origin: Option<String>) {
        self.stream.send_replace(origin);
    }

    /// Ends everything else that is fetched from a host, because it refused a stream. Gives whether there was something.
    pub(crate) fn make_room(&self, origin: &str) -> bool {
        let mut background = self
            .background
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut found = false;
        background.retain(|(host, stop)| {
            let is_same = host == origin;
            if is_same {
                stop.cancel();
                found = true;
            }
            !is_same
        });
        if found {
            self.strict
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(origin.to_owned());
        }
        found
    }

    /// Waits until something that is not a stream may be fetched from a host. What it gives ends when a stream needs
    /// the place.
    pub(crate) async fn turn(&self, origin: &str, is_patient: bool) -> CancellationToken {
        let is_strict = is_patient
            || self
                .strict
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(origin);
        if is_strict {
            let mut stream = self.stream.subscribe();
            let _ = stream
                .wait_for(|open| open.as_deref() != Some(origin))
                .await;
        }
        let stop = CancellationToken::new();
        let mut background = self
            .background
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        background.retain(|(_, stop)| !stop.is_cancelled());
        background.push((origin.to_owned(), stop.clone()));
        stop
    }

    pub(crate) fn finished(&self, stop: &CancellationToken) {
        stop.cancel();
        self.background
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(_, stop)| !stop.is_cancelled());
    }
}

/// Why a client cannot be made. The error itself only says that. What it stems from tells what is missing.
fn cause(error: &reqwest::Error) -> io::Error {
    let mut deepest: &dyn Error = error;
    while let Some(source) = deepest.source() {
        deepest = source;
    }
    io::Error::other(deepest.to_string())
}

/// What a failed request means. The error itself holds the address, so nothing of its text is ever used.
pub(crate) fn fault(error: &reqwest::Error) -> Fault {
    let mut source: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(current) = source {
        if current.is::<LocalRefused>() {
            return Fault::Local;
        }
        if let Some(rustls::Error::InvalidCertificate(_)) = current.downcast_ref::<rustls::Error>()
        {
            return Fault::Certificate;
        }
        // Errors of the operating system hide what they carry.
        if let Some(inner) = current
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
            && let Some(rustls::Error::InvalidCertificate(_)) =
                inner.downcast_ref::<rustls::Error>()
        {
            return Fault::Certificate;
        }
        source = current.source();
    }
    if error.is_connect() || error.is_request() {
        Fault::Unreachable
    } else if error.is_timeout() {
        Fault::Silent
    } else {
        Fault::Stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_name_that_leads_home_is_refused() {
        let web = Web::new().unwrap();
        let ask = |client: &Client| client.get("http://localhost:1/").send();
        assert_eq!(fault(&ask(&web.internet).await.unwrap_err()), Fault::Local);
        assert_eq!(
            fault(&ask(&web.anywhere).await.unwrap_err()),
            Fault::Unreachable
        );
    }
}
