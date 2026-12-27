#!/usr/bin/env bash
set -euo pipefail

# Fetches libmpv for Windows as the project mpv publishes it, in the build without any part under the GPL.
# usage: windows.sh <output directory> <x86_64|aarch64>
mkdir -p "$1"
case "$2" in
  x86_64) sum=8e5f77430efc53ef175804ba6618527e3af0448a0dcabf04d3cc72659d1a6fce ;;
  aarch64) sum=e5092a8ec0878127fcac2c33d15c566c569bd9dcf13cee4829ae91a2770abbcb ;;
  *)
    echo "usage: windows.sh <output directory> <x86_64|aarch64>" >&2
    exit 2
    ;;
esac
file=$1/$2.zip
if ! echo "$sum  $file" | sha256sum --check --status 2> /dev/null; then
  curl --fail --silent --show-error --location --retry 5 --output "$file" \
    "https://github.com/mpv-player/mpv/releases/download/v0.42.0/libmpv-v0.42.0-$2-w64-mingw32-lgpl.zip"
  echo "$sum  $file" | sha256sum --check
fi
mkdir -p "$1/$2"
# This tar comes with Windows and reads zip files. The one of Git does not.
"$SYSTEMROOT/System32/tar.exe" -xf "$file" -C "$1/$2" libmpv-2.dll
touch "$1/$2/libmpv-2.dll"
