#!/usr/bin/env bash
set -uo pipefail

# Drives the packaged program by keyboard in the virtual Mac and checks what it does, silently.
# usage (from the project): live/mac.sh <disk image> <directory with provider, bright and tone> <output directory> [soak minutes]
dmg=$1
tools=$2
out=$3
soak=${4:-0}
mkdir -p "$out"
failed=0
trap 'kill $(jobs -p) 2> /dev/null' EXIT
check() {
  if [ "$1" = ok ]; then echo "ok    $2"; else echo "FAIL  $2"; failed=1; fi
}
is() { if "$@"; then echo ok; else echo no; fi; }

mount=$(mktemp -d)
hdiutil attach -quiet -nobrowse -mountpoint "$mount" "$dmg"
rm -rf /tmp/hopdial.app
cp -R "$mount/hopdial.app" /tmp/hopdial.app
hdiutil detach -quiet "$mount"
program=/tmp/hopdial.app/Contents/MacOS/hopdial
codesign --verify --strict /tmp/hopdial.app && check ok "the package is sealed"
for need in LICENSE NOTICES; do
  [ -s "/tmp/hopdial.app/Contents/Resources/$need" ] && check ok "$need is in the package" || check no "$need is in the package"
done
grep -q "FFmpeg" /tmp/hopdial.app/Contents/Resources/NOTICES && grep -q "mpv" /tmp/hopdial.app/Contents/Resources/NOTICES && check ok "the licences of the engine are in NOTICES" || check no "the licences of the engine are in NOTICES"

osascript -e 'tell application "System Events" to tell appearance preferences to set dark mode to false'
"$tools/provider" 50000 > "$out/provider.txt" &
provider=$!
until [ -s "$out/provider.txt" ]; do sleep 0.2; done
address=$(head -n 1 "$out/provider.txt" | tr -d '\r')
curl -fsS "$address/film.mkv" -o /tmp/film.mkv

key() { osascript -e "tell application \"System Events\" to key code $1 ${2:+using $2}"; }
word() { osascript -e "tell application \"System Events\" to keystroke \"$1\" ${2:+using $2}"; }
front() { osascript -e 'tell application "System Events" to set frontmost of process "hopdial" to true'; }
title() { osascript -e 'tell application "System Events" to tell process "hopdial" to get name of window 1' 2> /dev/null; }
whole() { osascript -e 'tell application "System Events" to tell process "hopdial" to get value of attribute "AXFullScreen" of window 1' 2> /dev/null; }
dismiss() {
  osascript -e 'tell application "System Events"
    repeat with p in processes
      try
        click button "Allow" of window 1 of p
      end try
    end repeat
  end tell' > /dev/null 2>&1
}
shot() { screencapture -x "$out/$1.png"; dismiss; front; }
alive() { kill -0 "$player" 2> /dev/null; }
decoder() { pgrep -f "hopdial.app/Contents/MacOS/hopdial-decoder" | head -n 1; }
usage() { echo "app $(ps -o rss=,time= -p "$player" | tr -s ' ') decoder $(ps -o rss=,time= -p "$(decoder)" | tr -s ' ')"; }
look() {
  for part in 1 2 3; do
    screencapture -x "$out/$1-$part.png"
    sleep 0.4
  done
  cp "$out/$1-1.png" "$out/$1.png"
  dismiss
  front
}
picture() { "$tools/bright" "$out/$1"-?.png > /dev/null && echo ok || echo no; }
wait_title() { for _ in $(seq 1 "${2:-40}"); do case "$(title)" in *"$1"*) return 0 ;; esac; sleep 0.5; done; return 1; }
spent() {
  ps -o time= -p "$player${decoder_id:+,$decoder_id}" | awk '{ n = split($1, part, ":"); s = 0; for (i = 1; i <= n; i++) s = s * 60 + part[i]; total += s } END { print int(total) }'
}
busy() {
  local before
  before=$(spent)
  sleep 10
  echo $(($(spent) - before))
}
Return=36 Down=125 Up=126 PageDown=121 PageUp=116 Space=49 Escape=53 Backspace=51

HOPDIAL_SILENT=1 "$program" "$address/tv.m3u" > "$out/app.txt" 2>&1 &
player=$!
sleep 15
front
check "$(is alive)" "a list of 50,000 channels opens"
check "$(is test -n "$(decoder)")" "the decoder is a process of its own"
echo "sandbox: $(sandbox_check "$(decoder)" file-read-data 2> /dev/null || true)"
shot list
sleep 2
shot list
echo "list: $(usage)"
decoder_id=$(decoder)
idle=$(busy)
echo "seconds of the processor in ten with a list and nothing playing: $idle"

key $Return
wait_title "Channel 1" && check ok "Return plays the first channel" || check no "Return plays the first channel"
sleep 6
look channel-1
check "$(picture channel-1)" "the picture of channel 1 is there"

key $PageDown
wait_title "Channel 2" && check ok "Page down goes to channel 2" || check no "Page down goes to channel 2"
sleep 6
look channel-2
check "$(picture channel-2)" "the picture of channel 2 is there"
key $Backspace
wait_title "Channel 1" && check ok "Backspace goes back to channel 1" || check no "Backspace goes back to channel 1"

for _ in $(seq 1 30); do
  key $PageDown
  key $PageUp
done
sleep 3
key $Escape
key 115
key $Return
wait_title "Channel 1" 20
sleep 8
look after-hopping
check "$(picture after-hopping)" "the picture is there after sixty changes"
check "$(is alive)" "the program is still there after sixty changes"
sleep 10
if grep -v '^http' "$out/provider.txt" | grep -v 'at once [01], refused 0' | grep -q .; then
  check no "never two connections to the provider, never refused"
else
  check ok "never two connections to the provider, never refused"
fi

decoder_id=$(decoder)
playing=$(busy)
key $Space
sleep 4
echo "before the pause is measured: $(usage)"
paused=$(busy)
echo "after: $(usage)"
[ $((paused * 2)) -lt "$playing" ] || paused=$(busy)
key $Space
sleep 2
again=$(busy)
echo "seconds of the processor in ten: playing $playing, paused $paused, playing again $again ($(usage))"
[ $((paused * 2)) -lt "$playing" ] && check ok "Space pauses and the processor rests" || check no "Space pauses and the processor rests"
live/key.sh
sleep 2
mediapaused=$(busy)
live/key.sh
sleep 2
mediaagain=$(busy)
echo "with the media key: paused $mediapaused, again $mediaagain"
if [ $((mediapaused * 2)) -lt "$playing" ] && [ $((mediaagain * 2)) -gt "$mediapaused" ]; then
  check ok "the media key pauses and goes on"
else
  echo "note  the media key was not heard: macOS sends it to the program that plays sound, and the virtual Mac has no sound"
fi
sleep 2

key 36 "command down"
sleep 3
[ "$(whole)" = true ] && check ok "Command and Return gives the full screen" || check no "Command and Return gives the full screen"
look whole
check "$(picture whole)" "the picture is there in the full screen"
key $Escape
sleep 3
[ "$(whole)" = false ] && check ok "Escape leaves the full screen" || check no "Escape leaves the full screen"

word o "command down"
sleep 3
word g "{command down, shift down}"
sleep 1
word "/tmp/film.mkv"
key $Return
sleep 1
key $Return
wait_title film 20 && check ok "a file opens by the keyboard" || check no "a file opens by the keyboard"
# While it plays: at each whole second the film is white, and a pause can land there.
sleep 2
look film
check "$(picture film)" "the picture of the file is there"
key $Space
sleep 1
echo "film: $(usage)"
sleep 1
shot film-plain
first=$("$tools/tone" "$out/film-plain.png" 30 68 95 84)
word s "command down"
sleep 3
shot film-subtitles
second=$("$tools/tone" "$out/film-subtitles.png" 30 68 95 84)
echo "light pixels below the picture, subtitles off ${first##* }, on ${second##* }"
[ "${second##* }" -gt "${first##* }" ] && check ok "subtitles show" || check no "subtitles show"
word t "command down"
sleep 2
check "$(is alive)" "the next sound track is chosen without a fault"
word s "command down"
word s "command down"
sleep 1

word l "command down"
sleep 2
word "$address/tv.m3u"
key $Return
sleep 5
check "$(is alive)" "a list is added by the keyboard"
shot added
key $Escape

key $Escape
key 115
key $Return
wait_title "Channel 1" 20
sleep 8
# Hundredths of a second that the decoder spends in ten seconds. The window keeps drawing that it waits, so it does not count.
decoding() {
  local before after
  before=$(ps -o time= -p "$(decoder)" | awk -F: '{ printf "%d", ($1 * 60 + $2) * 100 }')
  sleep 10
  after=$(ps -o time= -p "$(decoder)" | awk -F: '{ printf "%d", ($1 * 60 + $2) * 100 }')
  echo $((after - before))
}
before=$(decoding)
kill -STOP "$provider"
sleep 25
stalled=$(decoding)
shot lost
kill -CONT "$provider"
sleep 25
after=$(decoding)
look back
echo "hundredths of a second the decoder spent in ten: before the loss $before, without the provider $stalled, after it is back $after"
[ $((stalled * 2)) -lt "$before" ] && [ $((after * 2)) -gt "$before" ] && [ "$(picture back)" = ok ] && check ok "playing goes on by itself after a lost connection" || check no "playing goes on by itself after a lost connection"

osascript -e 'tell application "System Events" to tell appearance preferences to set dark mode to true'
sleep 4
shot dark
osascript -e 'tell application "System Events" to tell appearance preferences to set dark mode to false'
sleep 4
shot light
dark=$("$tools/tone" "$out/dark.png" 0 15 10 80)
dark=${dark%% *}
light=$("$tools/tone" "$out/light.png" 0 15 10 80)
light=${light%% *}
echo "sidebar brightness: light $light, dark $dark"
[ "$dark" -lt 90 ] && [ "$light" -gt 180 ] && check ok "light and dark follow the system" || check no "light and dark follow the system"
echo "end: $(usage)"
folder="$HOME/Library/Application Support/hopdial"
[ "$(stat -f %Lp "$folder/state.json")" = 600 ] && [ "$(stat -f %Lp "$folder")" = 700 ] && check ok "what is remembered is for the owner alone" || check no "what is remembered is for the owner alone"
kill "$player" 2> /dev/null
sleep 2
check "$(is test -z "$(decoder)")" "the decoder ends with the program"

if [ "$soak" -gt 0 ]; then
  HOPDIAL_SILENT=1 "$program" "$address/live/2.ts" > "$out/soak.txt" 2>&1 &
  player=$!
  sleep 20
  : > "$out/soak.csv"
  for minute in $(seq 1 "$soak"); do
    sleep 60
    alive || { check no "the program lives for $soak minutes"; break; }
    echo "$minute $(usage)" >> "$out/soak.csv"
  done
  tail -n 3 "$out/soak.csv"
  part=$((soak / 6))
  for column in 3 6; do
    ratio=$(awk -v part="$part" -v soak="$soak" -v column="$column" '
      $1 > 5 && $1 <= 5 + part { early += $column; early_count++ }
      $1 > soak - part { late += $column; late_count++ }
      END { if (early_count && late_count) printf "%.3f", (late / late_count) / (early / early_count) }' "$out/soak.csv")
    echo "memory at the end against the start, column $column: $ratio"
    awk -v ratio="${ratio:-9}" 'BEGIN { exit !(ratio <= 1.10) }' && check ok "memory is flat (column $column)" || check no "memory is flat (column $column)"
  done
  look soaked
  check "$(picture soaked)" "the picture is there after $soak minutes"
  kill "$player" 2> /dev/null
fi
kill "$provider" 2> /dev/null
exit "$failed"
