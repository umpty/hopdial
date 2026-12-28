use crate::player::{Event, Player, PlayerError};

/// What the program asks of the engine, which may be in this process or in another.
pub trait Mpv: Send {
    /// Changes a property.
    fn set(&self, name: &str, value: &str) -> Result<(), PlayerError>;
    /// Reads a property. A property with parts comes as JSON.
    fn get(&self, name: &str) -> Option<String>;
    /// Reads many properties at once.
    fn get_many(&self, names: &[String]) -> Vec<Option<String>>;
    /// Gives a command and does not wait for it.
    fn send_command(&self, words: &[&str]) -> Result<(), PlayerError>;
    /// Takes the next event, and waits at most `seconds` for it.
    fn next_event(&mut self, seconds: f64) -> Option<Event>;

    /// Reads a property that is a number.
    fn number(&self, name: &str) -> Option<f64> {
        self.get(name)?.parse().ok()
    }
}

impl Mpv for Player {
    fn set(&self, name: &str, value: &str) -> Result<(), PlayerError> {
        Player::set(self, name, value)
    }

    fn get(&self, name: &str) -> Option<String> {
        Player::get(self, name)
    }

    fn get_many(&self, names: &[String]) -> Vec<Option<String>> {
        names.iter().map(|name| Player::get(self, name)).collect()
    }

    fn send_command(&self, words: &[&str]) -> Result<(), PlayerError> {
        Player::send_command(self, words)
    }

    fn next_event(&mut self, seconds: f64) -> Option<Event> {
        Player::next_event(self, seconds)
    }
}
