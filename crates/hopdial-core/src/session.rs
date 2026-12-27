//! What happens while something plays: opening, waiting, coming back after a break, and giving up when that is right.
//!
//! Nothing here looks at a clock. Every call gets the time as seconds that only go up.

use std::fmt;

/// Why something does not play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fault {
    /// The provider refused, with the number it gave.
    Refused(u16),
    /// The login is wrong or has ended.
    Login,
    /// It is not there, with the number the provider gave.
    Gone(u16),
    /// The server has a fault of its own, with its number.
    Server(u16),
    /// There is no connection to the server.
    Unreachable,
    /// The certificate of the server is not right.
    Certificate,
    /// Nothing came any more.
    Silent,
    /// It stopped.
    Stopped,
    /// A page of the web came instead of a stream.
    WebPage,
    /// What came is not a video or sound that can be played.
    NotMedia,
    /// It is locked for players that have an agreement with the provider.
    Protected,
    /// An address from the internet leads into the network at home.
    Local,
    /// The engine cannot read it.
    Damaged,
}

impl Fault {
    /// What an answer of a server means when it is not a stream.
    pub fn from_status(status: u16) -> Self {
        match status {
            401 | 407 => Self::Login,
            404 | 410 => Self::Gone(status),
            500..=599 if status != 509 => Self::Server(status),
            _ => Self::Refused(status),
        }
    }

    /// How often it is tried again before it is given up. `None` is for ever.
    fn patience(self, has_played: bool) -> Option<u32> {
        match self {
            Self::Protected | Self::Local | Self::Certificate => Some(0),
            Self::Login => Some(1),
            _ if has_played => None,
            Self::WebPage | Self::NotMedia | Self::Gone(_) | Self::Damaged => Some(2),
            Self::Refused(_) => Some(8),
            Self::Server(_) | Self::Unreachable | Self::Silent | Self::Stopped => Some(6),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(0) => formatter.write_str("Refused by the provider"),
            Self::Refused(status) => write!(formatter, "Refused by the provider ({status})"),
            Self::Login => formatter.write_str("Login refused"),
            Self::Gone(status) => write!(formatter, "Not there ({status})"),
            Self::Server(status) => write!(formatter, "The server has a fault ({status})"),
            Self::Unreachable => formatter.write_str("No connection"),
            Self::Certificate => formatter.write_str("The certificate of the server is not valid"),
            Self::Silent => formatter.write_str("Nothing arrives"),
            Self::Stopped => formatter.write_str("The stream stopped"),
            Self::WebPage => formatter.write_str("A web page came, not a stream"),
            Self::NotMedia => formatter.write_str("Not a video"),
            Self::Protected => formatter.write_str("Protected by the provider"),
            Self::Local => formatter.write_str("Leads into the local network"),
            Self::Damaged => formatter.write_str("Cannot be played"),
        }
    }
}

/// What is going on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    /// Nothing plays.
    Idle,
    /// It was asked for, and no picture or sound is there yet.
    Opening,
    /// It plays.
    Playing,
    /// It was playing and waits for more.
    Waiting,
    /// It broke off and is tried again.
    Returning(Fault),
    /// It was given up.
    Failed(Fault),
    /// It played to its end.
    Finished,
}

/// What has to be done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    /// Nothing.
    None,
    /// Open it, from this second when it has an end.
    Open(f64),
    /// Stop everything that is still open for it.
    Close,
}

/// How long nothing may move before it counts as a break.
pub const LONGEST_SILENCE: f64 = 12.0;
/// How long opening may take.
pub const LONGEST_OPENING: f64 = 20.0;
const PAUSES: [f64; 8] = [0.3, 0.7, 1.5, 3.0, 5.0, 8.0, 12.0, 15.0];

/// How long to wait before trying again, in seconds, after a number of attempts that failed.
pub fn pause(attempts: u32) -> f64 {
    PAUSES[(attempts as usize).min(PAUSES.len() - 1)]
}

/// After this many seconds without a break, the next one starts with the shortest pause again.
const STEADY: f64 = 30.0;
/// A film that stops this close to its end has ended.
const NEARLY: f64 = 15.0;

/// One thing that plays.
#[derive(Debug, Clone)]
pub struct Session {
    phase: Phase,
    is_live: bool,
    has_played: bool,
    is_paused: bool,
    attempts: u32,
    opened: f64,
    moved: f64,
    since: f64,
    again: Option<f64>,
    position: f64,
    length: f64,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            is_live: false,
            has_played: false,
            is_paused: false,
            attempts: 0,
            opened: 0.0,
            moved: 0.0,
            since: 0.0,
            again: None,
            position: 0.0,
            length: 0.0,
        }
    }
}

impl Session {
    /// Starts something, from `position` when it has an end.
    pub fn start(&mut self, is_live: bool, position: f64, now: f64) -> Action {
        *self = Self {
            phase: Phase::Opening,
            is_live,
            position,
            opened: now,
            moved: now,
            ..Self::default()
        };
        Action::Open(position)
    }

    /// Stops.
    pub fn stop(&mut self) -> Action {
        *self = Self::default();
        Action::Close
    }

    /// What is going on.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Whether it has no end.
    pub fn is_live(&self) -> bool {
        self.is_live
    }

    /// Where it is, in seconds.
    pub fn position(&self) -> f64 {
        self.position
    }

    /// How long it is, in seconds, or 0.
    pub fn length(&self) -> f64 {
        self.length
    }

    /// The person pauses or goes on.
    pub fn pause(&mut self, is_paused: bool, now: f64) {
        self.is_paused = is_paused;
        self.moved = now;
    }

    /// The engine says where it is.
    pub fn progress(&mut self, position: f64, length: f64, now: f64) {
        if !matches!(self.phase, Phase::Opening | Phase::Playing | Phase::Waiting) {
            return;
        }
        if length.is_finite() && length > 0.0 {
            self.length = length;
        }
        if !position.is_finite()
            || (self.phase == Phase::Playing && (position - self.position).abs() < 0.001)
        {
            return;
        }
        if self.phase != Phase::Playing {
            self.since = now;
        }
        self.phase = Phase::Playing;
        self.has_played = true;
        self.position = position;
        self.moved = now;
        if now - self.since > STEADY {
            self.attempts = 0;
        }
    }

    /// The engine or the connection gave up.
    pub fn broke(&mut self, fault: Fault, now: f64) -> Action {
        if matches!(self.phase, Phase::Idle | Phase::Failed(_) | Phase::Finished)
            || self.again.is_some()
        {
            return Action::None;
        }
        if !self.is_live
            && self.has_played
            && matches!(fault, Fault::Stopped)
            && (self.length <= 0.0 || self.position >= self.length - NEARLY)
        {
            self.phase = Phase::Finished;
            return Action::Close;
        }
        if fault
            .patience(self.has_played)
            .is_some_and(|most| self.attempts >= most)
        {
            self.phase = Phase::Failed(fault);
            return Action::Close;
        }
        let pause = pause(self.attempts);
        self.attempts += 1;
        self.again = Some(now + pause);
        self.phase = Phase::Returning(fault);
        Action::Close
    }

    /// Time passes. Called a few times each second.
    pub fn tick(&mut self, now: f64) -> Action {
        if let Some(again) = self.again {
            if now < again {
                return Action::None;
            }
            self.again = None;
            self.opened = now;
            self.moved = now;
            self.phase = Phase::Opening;
            return Action::Open(if self.is_live { 0.0 } else { self.position });
        }
        match self.phase {
            Phase::Opening if now - self.opened > LONGEST_OPENING => self.broke(Fault::Silent, now),
            Phase::Playing | Phase::Waiting if !self.is_paused => {
                let silence = now - self.moved;
                if silence > LONGEST_SILENCE {
                    return self.broke(Fault::Silent, now);
                }
                if silence > 0.8 {
                    self.phase = Phase::Waiting;
                }
                Action::None
            }
            _ => Action::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(is_live: bool) -> Session {
        let mut session = Session::default();
        assert_eq!(session.start(is_live, 0.0, 0.0), Action::Open(0.0));
        session.progress(0.1, 100.0, 1.0);
        assert_eq!(session.phase(), Phase::Playing);
        session
    }

    #[test]
    fn a_stream_that_falls_silent_comes_back() {
        let mut session = playing(true);
        assert_eq!(session.tick(1.5), Action::None);
        assert_eq!(session.phase(), Phase::Playing);
        session.tick(2.0);
        assert_eq!(session.phase(), Phase::Waiting);
        assert_eq!(session.tick(13.1), Action::Close);
        assert_eq!(session.phase(), Phase::Returning(Fault::Silent));
        assert_eq!(session.tick(13.2), Action::None);
        assert_eq!(session.tick(13.5), Action::Open(0.0));
        session.progress(5.0, 0.0, 14.0);
        assert_eq!(session.phase(), Phase::Playing);
    }

    #[test]
    fn a_pause_is_not_silence() {
        let mut session = playing(true);
        session.pause(true, 2.0);
        assert_eq!(session.tick(5_000.0), Action::None);
        session.pause(false, 5_000.0);
        assert_eq!(session.tick(5_000.5), Action::None);
        assert_eq!(session.phase(), Phase::Playing);
    }

    #[test]
    fn what_has_played_is_never_given_up() {
        let mut session = playing(true);
        let mut now = 2.0;
        let mut opened = 0;
        for _ in 0..500 {
            assert_eq!(session.broke(Fault::Unreachable, now), Action::Close);
            while !matches!(session.tick(now), Action::Open(_)) {
                now += 0.1;
            }
            opened += 1;
        }
        assert_eq!(opened, 500);
        assert!(now > 490.0 * 15.0, "it waits between attempts");
    }

    #[test]
    fn what_never_played_is_given_up_with_the_reason() {
        for (fault, most) in [
            (Fault::Gone(404), 2),
            (Fault::Refused(403), 8),
            (Fault::Protected, 0),
            (Fault::Local, 0),
        ] {
            let mut session = Session::default();
            session.start(true, 0.0, 0.0);
            let mut now = 0.0;
            let mut attempts = 0;
            while !matches!(session.phase(), Phase::Failed(_)) {
                session.broke(fault, now);
                while session.phase() == Phase::Returning(fault) {
                    now += 0.1;
                    if let Action::Open(_) = session.tick(now) {
                        attempts += 1;
                    }
                }
            }
            assert_eq!((session.phase(), attempts), (Phase::Failed(fault), most));
            assert_eq!(session.broke(fault, now), Action::None);
        }
    }

    #[test]
    fn a_film_goes_on_where_it_broke() {
        let mut session = playing(false);
        session.progress(40.0, 100.0, 3.0);
        assert_eq!(session.broke(Fault::Stopped, 4.0), Action::Close);
        assert_eq!(session.tick(4.5), Action::Open(40.0));
        session.progress(99.0, 100.0, 6.0);
        assert_eq!(session.broke(Fault::Stopped, 7.0), Action::Close);
        assert_eq!(session.phase(), Phase::Finished);
    }

    #[test]
    fn a_second_report_of_one_break_changes_nothing() {
        let mut session = playing(true);
        assert_eq!(session.broke(Fault::Stopped, 2.0), Action::Close);
        assert_eq!(session.broke(Fault::Damaged, 2.0), Action::None);
        assert_eq!(session.phase(), Phase::Returning(Fault::Stopped));
        session.progress(9.0, 0.0, 2.1);
        assert_eq!(session.phase(), Phase::Returning(Fault::Stopped));
    }

    #[test]
    fn opening_does_not_last_for_ever() {
        let mut session = Session::default();
        session.start(true, 0.0, 0.0);
        assert_eq!(session.tick(19.0), Action::None);
        assert_eq!(session.tick(20.1), Action::Close);
        assert_eq!(session.stop(), Action::Close);
        assert_eq!(session.tick(99.0), Action::None);
    }

    #[test]
    fn tells_answers_apart() {
        assert_eq!(Fault::from_status(401), Fault::Login);
        assert_eq!(Fault::from_status(403), Fault::Refused(403));
        assert_eq!(Fault::from_status(458), Fault::Refused(458));
        assert_eq!(Fault::from_status(509), Fault::Refused(509));
        assert_eq!(Fault::from_status(503), Fault::Server(503));
        assert_eq!(Fault::from_status(410), Fault::Gone(410));
        assert_eq!(
            Fault::Refused(403).to_string(),
            "Refused by the provider (403)"
        );
    }
}
