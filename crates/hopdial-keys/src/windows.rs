//! The media controls of Windows, which its keys, its lock screen and headsets use.
#![expect(unsafe_code, reason = "asks for the controls of a window")]

use std::time::Duration;

use raw_window_handle::RawWindowHandle;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::{HSTRING, Ref, Result, factory};

use crate::{Motion, Press, Scene};

pub(crate) struct System(SystemMediaTransportControls);

impl System {
    pub(crate) fn new(
        window: Option<RawWindowHandle>,
        heard: impl Fn(Press) + Send + Sync + 'static,
    ) -> Option<Self> {
        let Some(RawWindowHandle::Win32(window)) = window else {
            return None;
        };
        open(window.hwnd.get(), heard).ok().map(Self)
    }

    pub(crate) fn show(&mut self, scene: &Scene) {
        // What the system does not take is only not shown.
        let _ = show(&self.0, scene);
    }
}

impl Drop for System {
    fn drop(&mut self) {
        let _ = self.0.SetIsEnabled(false);
    }
}

fn open(
    window: isize,
    heard: impl Fn(Press) + Send + Sync + 'static,
) -> Result<SystemMediaTransportControls> {
    let interop: ISystemMediaTransportControlsInterop =
        factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
    let window = HWND(std::ptr::with_exposed_provenance_mut(
        window.cast_unsigned(),
    ));
    // SAFETY: the window is there, because its handle was just asked for on its thread.
    let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(window) }?;
    controls.SetIsPlayEnabled(true)?;
    controls.SetIsPauseEnabled(true)?;
    controls.SetIsStopEnabled(true)?;
    controls.SetIsNextEnabled(true)?;
    controls.SetIsPreviousEnabled(true)?;
    let heard = std::sync::Arc::new(heard);
    let on_button = std::sync::Arc::clone(&heard);
    controls.ButtonPressed(&TypedEventHandler::new(
        move |_, event: Ref<'_, SystemMediaTransportControlsButtonPressedEventArgs>| {
            let press = match event.ok()?.Button()? {
                Button::Play => Press::Play,
                Button::Pause => Press::Pause,
                Button::Stop => Press::Stop,
                Button::Next => Press::Next,
                Button::Previous => Press::Previous,
                _ => return Ok(()),
            };
            on_button(press);
            Ok(())
        },
    ))?;
    controls.PlaybackPositionChangeRequested(&TypedEventHandler::new(
        move |_, event: Ref<'_, PlaybackPositionChangeRequestedEventArgs>| {
            let position = Duration::from(event.ok()?.RequestedPlaybackPosition()?);
            heard(Press::Seek(position.as_secs_f64()));
            Ok(())
        },
    ))?;
    Ok(controls)
}

fn show(controls: &SystemMediaTransportControls, scene: &Scene) -> Result<()> {
    let is_there = scene.motion != Motion::Stopped;
    controls.SetIsEnabled(is_there)?;
    controls.SetPlaybackStatus(match scene.motion {
        Motion::Stopped => MediaPlaybackStatus::Stopped,
        Motion::Paused => MediaPlaybackStatus::Paused,
        Motion::Playing => MediaPlaybackStatus::Playing,
    })?;
    let screen = controls.DisplayUpdater()?;
    screen.ClearAll()?;
    if is_there {
        screen.SetType(MediaPlaybackType::Video)?;
        let words = screen.VideoProperties()?;
        words.SetTitle(&HSTRING::from(&scene.title))?;
        words.SetSubtitle(&HSTRING::from(&scene.detail))?;
    }
    screen.Update()?;
    let span = |seconds: f64| {
        TimeSpan::from(Duration::try_from_secs_f64(seconds).unwrap_or(Duration::ZERO))
    };
    let line = SystemMediaTransportControlsTimelineProperties::new()?;
    line.SetEndTime(span(scene.length))?;
    line.SetMaxSeekTime(span(scene.length))?;
    line.SetPosition(span(if scene.length > 0.0 {
        scene.position
    } else {
        0.0
    }))?;
    controls.UpdateTimelineProperties(&line)
}
