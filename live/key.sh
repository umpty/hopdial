#!/usr/bin/env bash
set -euo pipefail

# Presses the media key for play and pause, as a keyboard does.
case "$(uname -s)" in
  Darwin)
    # shellcheck disable=SC2016 # The dollars belong to the script.
    osascript -l JavaScript -e '
      ObjC.import("AppKit"); ObjC.import("CoreGraphics");
      for (const state of [0xa, 0xb]) {
        const event = $.NSEvent.otherEventWithTypeLocationModifierFlagsTimestampWindowNumberContextSubtypeData1Data2(
          14, {x: 0, y: 0}, state << 8, 0, 0, $(), 8, (16 << 16) | (state << 8), -1);
        $.CGEventPost(0, event.CGEvent);
      }' > /dev/null
    ;;
  Linux) dbus-send --session --type=method_call --dest=org.mpris.MediaPlayer2.hopdial /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2.Player.PlayPause ;;
  *)
    powershell -NoProfile -Command '
      Add-Type -Namespace Live -Name Keys -MemberDefinition "[DllImport(\"user32.dll\")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);"
      [Live.Keys]::keybd_event(0xB3, 0, 0, [UIntPtr]::Zero)
      [Live.Keys]::keybd_event(0xB3, 0, 2, [UIntPtr]::Zero)'
    ;;
esac
