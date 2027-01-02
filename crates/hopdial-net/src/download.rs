use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use hopdial_core::address::Address;
use hopdial_core::playlist::Headers;
use hopdial_core::session::Fault;

use crate::web::{Ask, Reach, Web, fault};

/// Something that is fetched whole: a list, a guide, a picture.
#[derive(Debug, Clone)]
pub struct Download {
    /// Where it is.
    pub address: Address,
    /// What the provider wants to be told.
    pub headers: Option<Arc<Headers>>,
    /// Where it may lead.
    pub reach: Reach,
    /// The most bytes it may have.
    pub largest: u64,
    /// Whether it waits as long as a stream of the same provider is open. Otherwise it waits only when that provider
    /// refused a stream before.
    pub is_patient: bool,
}

/// Why something was not fetched.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// The provider or the connection did not give it.
    #[error("{0}")]
    Fault(Fault),
    /// It has more bytes than it may have.
    #[error("Too large")]
    TooLarge,
    /// A stream from the same provider needed the connection.
    #[error("Waits for the stream")]
    Displaced,
    /// It could not be written.
    #[error("Cannot be stored: {0}")]
    Storage(std::io::Error),
}

impl Web {
    /// Fetches something and writes it to `into`. `progress` gets the bytes so far. A stream from a provider that
    /// allows one connection goes first: then this ends with [`DownloadError::Displaced`] and can be tried again.
    pub async fn download(
        &self,
        what: &Download,
        into: &mut (dyn Write + Send),
        progress: impl FnMut(u64) + Send,
    ) -> Result<u64, DownloadError> {
        let (length, _) = self.download_noting(what, into, progress).await?;
        Ok(length)
    }

    /// The same, and says whether the answer came from the network at home.
    pub async fn download_noting(
        &self,
        what: &Download,
        into: &mut (dyn Write + Send),
        mut progress: impl FnMut(u64) + Send,
    ) -> Result<(u64, bool), DownloadError> {
        let origin = what.address.origin();
        let stop = self.turn(&origin, what.is_patient).await;
        let result = tokio::select! {
            () = stop.cancelled() => Err(DownloadError::Displaced),
            result = tokio::time::timeout(self.limits().download, self.copy(what, into, &mut progress)) => {
                result.unwrap_or(Err(DownloadError::Fault(Fault::Silent)))
            }
        };
        self.finished(&stop);
        result
    }

    async fn copy(
        &self,
        what: &Download,
        into: &mut (dyn Write + Send),
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<(u64, bool), DownloadError> {
        let ask = Ask {
            address: &what.address,
            headers: what.headers.as_deref(),
            range: None,
            reach: what.reach,
            is_stream: false,
        };
        let (mut response, _, is_home) = self.get(&ask).await.map_err(DownloadError::Fault)?;
        if response
            .content_length()
            .is_some_and(|length| length > what.largest)
        {
            return Err(DownloadError::TooLarge);
        }
        let mut length = 0;
        let start = Instant::now();
        while let Some(piece) = response
            .chunk()
            .await
            .map_err(|error| DownloadError::Fault(fault(&error)))?
        {
            length += piece.len() as u64;
            if length > what.largest {
                return Err(DownloadError::TooLarge);
            }
            let limits = self.limits();
            let seconds = start.elapsed().as_secs_f64();
            #[expect(
                clippy::cast_precision_loss,
                reason = "a rate does not need every digit"
            )]
            if start.elapsed() > limits.grace && (length as f64) < seconds * limits.slowest as f64 {
                return Err(DownloadError::Fault(Fault::Silent));
            }
            into.write_all(&piece).map_err(DownloadError::Storage)?;
            progress(length);
        }
        Ok((length, is_home))
    }
}
