//! Now Playing, which the media keys, headsets and the control centre of macOS use.
#![expect(unsafe_code, reason = "calls the MediaPlayer framework")]

use std::ptr::NonNull;
use std::sync::Arc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSMutableDictionary, NSNumber, NSString};
use objc2_media_player::{
    MPChangePlaybackPositionCommandEvent, MPMediaItemPropertyArtist,
    MPMediaItemPropertyPlaybackDuration, MPMediaItemPropertyTitle, MPNowPlayingInfoCenter,
    MPNowPlayingInfoPropertyElapsedPlaybackTime, MPNowPlayingInfoPropertyIsLiveStream,
    MPNowPlayingInfoPropertyPlaybackRate, MPNowPlayingPlaybackState, MPRemoteCommand,
    MPRemoteCommandCenter, MPRemoteCommandEvent, MPRemoteCommandHandlerStatus,
};
use raw_window_handle::RawWindowHandle;

use crate::{Motion, Press, Scene};

type Heard = Arc<dyn Fn(Press) + Send + Sync>;

pub(crate) struct System {
    commands: Vec<(Retained<MPRemoteCommand>, Retained<AnyObject>)>,
}

fn listen(
    command: Retained<MPRemoteCommand>,
    heard: &Heard,
    press: impl Fn(&MPRemoteCommandEvent) -> Option<Press> + 'static,
) -> (Retained<MPRemoteCommand>, Retained<AnyObject>) {
    let heard = Arc::clone(heard);
    let block = RcBlock::new(move |event: NonNull<MPRemoteCommandEvent>| {
        // SAFETY: the event lives as long as the call.
        match press(unsafe { event.as_ref() }) {
            Some(press) => {
                heard(press);
                MPRemoteCommandHandlerStatus::Success
            }
            None => MPRemoteCommandHandlerStatus::CommandFailed,
        }
    });
    // SAFETY: the block takes and gives what the command wants, and may be called from any thread.
    let target = unsafe {
        command.setEnabled(true);
        command.addTargetWithHandler(&block)
    };
    (command, target)
}

impl System {
    #[expect(clippy::unnecessary_wraps, reason = "other systems can refuse")]
    pub(crate) fn new(
        _: Option<RawWindowHandle>,
        heard: impl Fn(Press) + Send + Sync + 'static,
    ) -> Option<Self> {
        let heard: Heard = Arc::new(heard);
        // SAFETY: the centre is there on every version that is supported.
        let commands = unsafe {
            let center = MPRemoteCommandCenter::sharedCommandCenter();
            let mut commands: Vec<_> = [
                (center.togglePlayPauseCommand(), Press::Toggle),
                (center.playCommand(), Press::Play),
                (center.pauseCommand(), Press::Pause),
                (center.stopCommand(), Press::Stop),
                (center.nextTrackCommand(), Press::Next),
                (center.previousTrackCommand(), Press::Previous),
            ]
            .into_iter()
            .map(|(command, press)| listen(command, &heard, move |_| Some(press)))
            .collect();
            let position = Retained::into_super(center.changePlaybackPositionCommand());
            commands.push(listen(position, &heard, |event| {
                event
                    .downcast_ref::<MPChangePlaybackPositionCommandEvent>()
                    .map(|event| Press::Seek(event.positionTime()))
            }));
            commands
        };
        Some(Self { commands })
    }

    #[expect(clippy::unused_self, reason = "the centre is one for the program")]
    pub(crate) fn show(&mut self, scene: &Scene) {
        // SAFETY: the values are of the kinds that the names want.
        unsafe {
            let center = MPNowPlayingInfoCenter::defaultCenter();
            if scene.motion == Motion::Stopped {
                center.setNowPlayingInfo(None);
                center.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                return;
            }
            let is_playing = scene.motion == Motion::Playing;
            let words = NSMutableDictionary::<NSString, AnyObject>::new();
            words.insert(MPMediaItemPropertyTitle, &NSString::from_str(&scene.title));
            if !scene.detail.is_empty() {
                words.insert(
                    MPMediaItemPropertyArtist,
                    &NSString::from_str(&scene.detail),
                );
            }
            words.insert(
                MPNowPlayingInfoPropertyPlaybackRate,
                &NSNumber::new_f64(if is_playing { 1.0 } else { 0.0 }),
            );
            if scene.length > 0.0 {
                words.insert(
                    MPMediaItemPropertyPlaybackDuration,
                    &NSNumber::new_f64(scene.length),
                );
                words.insert(
                    MPNowPlayingInfoPropertyElapsedPlaybackTime,
                    &NSNumber::new_f64(scene.position),
                );
            } else {
                words.insert(
                    MPNowPlayingInfoPropertyIsLiveStream,
                    &NSNumber::new_bool(true),
                );
            }
            center.setNowPlayingInfo(Some(&words));
            center.setPlaybackState(if is_playing {
                MPNowPlayingPlaybackState::Playing
            } else {
                MPNowPlayingPlaybackState::Paused
            });
        }
    }
}

impl Drop for System {
    fn drop(&mut self) {
        for (command, target) in &self.commands {
            // SAFETY: this is what was given for the block.
            unsafe { command.removeTarget(Some(target)) };
        }
    }
}
