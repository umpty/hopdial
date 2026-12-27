#!/usr/bin/env bash
set -euo pipefail

# Starts the packaged program on a worker of GitHub and lets it play from a provider that breaks off.
# usage: run.sh <program> <directory of the examples of hopdial-lab> <output directory> [seconds]
if [ "${GITHUB_ACTIONS:-}" != true ]; then
  echo "live tests open windows, so they only run on a worker of GitHub" >&2
  exit 2
fi
program=$1
tools=$2
out=$3
seconds=${4:-60}
mkdir -p "$out"
"$program" --version

"$tools/provider" 50000 > "$out/provider.txt" &
provider_process=$!
trap 'kill "$provider_process" "${player:-}" 2> /dev/null || true' EXIT
until [ -s "$out/provider.txt" ]; do sleep 0.2; done
address=$(head -n 1 "$out/provider.txt" | tr -d '\r')

shot() {
  case "$(uname -s)" in
    Darwin) screencapture -x "$out/$1.png" ;;
    Linux) import -window root "$out/$1.png" ;;
    *) powershell -NoProfile -File live/shot.ps1 "$(cygpath -w "$out/$1.png")" ;;
  esac
}

# Resident memory in kilobytes and processor time in seconds.
usage() {
  case "$(uname -s)" in
    Darwin | Linux) ps -o rss=,time= -p "$player" ;;
    *) powershell -NoProfile -Command "\$p = Get-Process hopdial; [string][int](\$p.WorkingSet64 / 1024) + ' ' + [math]::Round(\$p.CPU, 1) + 's'" ;;
  esac
}

HOPDIAL_SILENT=1 XDG_DATA_HOME="$out/data" XDG_CACHE_HOME="$out/cache" "$program" "$address/tv.m3u" > "$out/list.txt" 2>&1 &
player=$!
sleep 15
if ! kill -0 "$player" 2> /dev/null; then
  status=0
  wait "$player" || status=$?
  cat "$out/list.txt" >&2
  echo "the program ended by itself with $status" >&2
  exit 1
fi
shot list
echo "with a list of 50,000 channels: $(usage)"
before=$(usage)
sleep 20
echo "20 seconds later, doing nothing: $before -> $(usage)"
kill "$player"
wait "$player" 2> /dev/null || true

HOPDIAL_SILENT=1 XDG_DATA_HOME="$out/data" XDG_CACHE_HOME="$out/cache" "$program" "$address/live/2.ts" > "$out/player.txt" 2>&1 &
player=$!
step=$((seconds / 6))
for part in 1 2 3 4 5 6; do
  sleep "$step"
  kill -0 "$player" || { cat "$out/player.txt" >&2; echo "the program ended by itself" >&2; exit 1; }
  echo "after $((part * step)) seconds: $(usage)"
  shot "playing-$part"
done
# Seconds of the processor while ten pass.
busy() {
  local before after
  before=$(spent)
  sleep 10
  after=$(spent)
  echo "$((after - before))"
}
spent() {
  case "$(uname -s)" in
    Darwin | Linux) ps -o time= -p "$player" | awk '{ n = split($1, part, ":"); s = 0; for (i = 1; i <= n; i++) s = s * 60 + part[i]; print int(s) }' ;;
    *) powershell -NoProfile -Command "[int](Get-Process hopdial).CPU" | tr -d '\r' ;;
  esac
}
playing=$(busy)
live/key.sh
sleep 2
paused=$(busy)
shot paused
live/key.sh
sleep 2
again=$(busy)
echo "seconds of the processor in ten: playing $playing, after the key for pause $paused, after the next $again"
# Without a video card every picture costs a lot, so it shows whether there are any.
if [ $((paused * 2)) -ge "$playing" ] || [ $((again * 2)) -le "$playing" ]; then
  echo "the media key was not heard" >&2
  exit 1
fi

# The picture is grey, and white for a moment each second. Without a picture that place is black.
"$tools/bright" "$out"/playing-*.png
cat "$out/player.txt"
tail -n 5 "$out/provider.txt"
asked=$(sed -n 's/^asked \([0-9]*\),.*/\1/p' "$out/provider.txt" | tail -n 1)
if [ "$asked" -lt $((seconds / 25 + 1)) ]; then
  echo "it did not come back after the breaks" >&2
  exit 1
fi
if grep -v '^http' "$out/provider.txt" | grep -v 'at once [01], refused 0'; then
  echo "it had two connections" >&2
  exit 1
fi
