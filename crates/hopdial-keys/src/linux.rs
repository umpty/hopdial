//! MPRIS, which the desktops of Linux and programs such as playerctl speak over D-Bus.

use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use raw_window_handle::RawWindowHandle;
use zbus::blocking::{Connection, connection::Builder};
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Value};

use crate::{Motion, Press, Scene};

const PATH: &str = "/org/mpris/MediaPlayer2";
const TRACK: &str = "/io/github/umpty/hopdial/track";
const MICRO: f64 = 1_000_000.0;

type Heard = Arc<dyn Fn(Press) + Send + Sync>;

pub(crate) struct System(Sender<Scene>);

impl System {
    #[expect(clippy::unnecessary_wraps, reason = "other systems can refuse")]
    pub(crate) fn new(
        _: Option<RawWindowHandle>,
        heard: impl Fn(Press) + Send + Sync + 'static,
    ) -> Option<Self> {
        let (tell, scenes) = channel::<Scene>();
        let heard: Heard = Arc::new(heard);
        // Everything that is asked of the bus can take as long as the bus wants, so the window never does it. Without a
        // bus the thread ends, and what is told to it is lost.
        let _ = std::thread::Builder::new()
            .name("keys".to_owned())
            .spawn(move || {
                let Ok(connection) = open(&heard) else {
                    return;
                };
                while let Ok(scene) = scenes.recv() {
                    if tell_about(&connection, scene).is_err() {
                        return;
                    }
                }
            });
        Some(Self(tell))
    }

    pub(crate) fn show(&mut self, scene: &Scene) {
        let _ = self.0.send(scene.clone());
    }
}

fn open(heard: &Heard) -> zbus::Result<Connection> {
    let connection = Builder::session()?
        .serve_at(PATH, Root(Arc::clone(heard)))?
        .serve_at(
            PATH,
            Player {
                heard: Arc::clone(heard),
                scene: Mutex::new((Scene::default(), Instant::now())),
            },
        )?
        .build()?;
    let name = "org.mpris.MediaPlayer2.hopdial";
    // The first one has the name. MPRIS says how the others are called.
    let answer = connection.request_name_with_flags(name, RequestNameFlags::DoNotQueue.into());
    if !matches!(answer, Ok(RequestNameReply::PrimaryOwner)) {
        connection.request_name(format!("{name}.instance{}", std::process::id()))?;
    }
    Ok(connection)
}

fn tell_about(connection: &Connection, scene: Scene) -> zbus::Result<()> {
    let server = connection.object_server();
    let player = server.interface::<_, Player>(PATH)?;
    let position = micros(scene.position);
    *lock(&player.get().scene) = (scene, Instant::now());
    let emitter = player.signal_emitter();
    zbus::block_on(async {
        let player = player.get();
        player.metadata_changed(emitter).await?;
        player.playback_status_changed(emitter).await?;
        player.can_seek_changed(emitter).await?;
        Player::seeked(emitter, position).await
    })
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[expect(clippy::cast_possible_truncation, reason = "some hours at most")]
fn micros(seconds: f64) -> i64 {
    (seconds.max(0.0) * MICRO) as i64
}

#[expect(clippy::cast_precision_loss, reason = "some hours at most")]
fn seconds(micros: i64) -> f64 {
    micros as f64 / MICRO
}

struct Root(Heard);

#[expect(clippy::unused_self, reason = "the macro wants it")]
#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        (self.0)(Press::Raise);
    }
    fn quit(&self) {
        (self.0)(Press::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &'static str {
        "hopdial"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &'static str {
        "hopdial"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Player {
    heard: Heard,
    scene: Mutex<(Scene, Instant)>,
}

impl Player {
    fn scene<T>(&self, read: impl FnOnce(&Scene) -> T) -> T {
        read(&lock(&self.scene).0)
    }
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::unused_self,
    reason = "the macro wants both"
)]
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        (self.heard)(Press::Next);
    }
    fn previous(&self) {
        (self.heard)(Press::Previous);
    }
    fn pause(&self) {
        (self.heard)(Press::Pause);
    }
    fn play_pause(&self) {
        (self.heard)(Press::Toggle);
    }
    fn stop(&self) {
        (self.heard)(Press::Stop);
    }
    fn play(&self) {
        (self.heard)(Press::Play);
    }
    fn seek(&self, offset: i64) {
        (self.heard)(Press::SeekBy(seconds(offset)));
    }
    fn set_position(&self, track: ObjectPath<'_>, position: i64) {
        let end = self.scene(|scene| micros(scene.length));
        // Both are asked for by MPRIS: the call can be about what played before.
        if track.as_str() == TRACK && (0..=end).contains(&position) {
            (self.heard)(Press::Seek(seconds(position)));
        }
    }
    /// Another program could open anything with this, so nothing is.
    fn open_uri(&self, uri: String) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported(format!(
            "{} bytes are not opened",
            uri.len()
        )))
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        match self.scene(|scene| scene.motion) {
            Motion::Playing => "Playing",
            Motion::Paused => "Paused",
            Motion::Stopped => "Stopped",
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<&'static str, Value<'static>> {
        self.scene(|scene| {
            if scene.motion == Motion::Stopped {
                return HashMap::new();
            }
            let mut words = HashMap::from([
                (
                    "mpris:trackid",
                    Value::from(ObjectPath::from_static_str_unchecked(TRACK)),
                ),
                ("xesam:title", Value::from(scene.title.clone())),
            ]);
            if !scene.detail.is_empty() {
                words.insert("xesam:artist", Value::from(vec![scene.detail.clone()]));
            }
            if scene.length > 0.0 {
                words.insert("mpris:length", Value::from(micros(scene.length)));
            }
            words
        })
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        let scene = lock(&self.scene);
        let passed = if scene.0.motion == Motion::Playing {
            scene.1.elapsed().as_secs_f64()
        } else {
            0.0
        };
        micros(scene.0.position + passed)
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.scene(|scene| scene.length > 0.0)
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

#[cfg(test)]
#[path = "linux_tests.rs"]
#[expect(clippy::used_underscore_binding, reason = "the macro of zbus does")]
mod tests;
