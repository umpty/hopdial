//! Every connection that hopdial makes, in one place: how many there are, where they may lead, and what is said when
//! one fails.

#![forbid(unsafe_code)]

mod download;
mod live;
mod relay;
mod request;
mod web;

use std::io;
use std::sync::Arc;

pub use download::{Download, DownloadError};
pub use relay::{Relay, Report, Wish};
pub use web::{Limits, Reach, Web};

/// The connections of the program, with the threads that serve them.
pub struct Net {
    runtime: tokio::runtime::Runtime,
    web: Arc<Web>,
    relay: Relay,
}

impl Net {
    /// Starts the threads and the relay. `report` is called from one of them.
    pub fn start(report: impl Fn(Report) + Send + Sync + 'static) -> io::Result<Self> {
        Self::start_with(Limits::default(), report)
    }

    /// The same with other limits, for tests that cannot wait.
    pub fn start_with(
        limits: Limits,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let web = Arc::new(Web::with(limits)?);
        let relay = runtime.block_on(Relay::start(Arc::clone(&web), report))?;
        Ok(Self {
            runtime,
            web,
            relay,
        })
    }

    /// What passes streams to the engine.
    pub fn relay(&self) -> &Relay {
        &self.relay
    }

    /// Runs something that needs the network, away from the caller.
    pub fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        self.runtime.spawn(work)
    }

    /// Fetches things whole.
    pub fn web(&self) -> Arc<Web> {
        Arc::clone(&self.web)
    }

    /// Waits for something from a thread that is not one of the network.
    pub fn wait<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.block_on(work)
    }
}
