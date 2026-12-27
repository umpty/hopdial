#!/usr/bin/env bash
set -euo pipefail

# Fetches the libmpv for macOS that the engine workflow built from exactly these sources, when there is one.
# usage: fetch.sh <output directory>
here=$(cd "$(dirname "$0")" && pwd)
recipe=$("$here/recipe.sh")
read -r known sum < "$here/macos.sha256" || true
if [ "${known:-}" != "$recipe" ]; then
  echo "no build of this engine was published yet, so it is built here" >&2
  exit 1
fi
mkdir -p "$1"
curl --fail --silent --show-error --location --retry 5 --output "$1/libmpv.part" \
  "https://github.com/umpty/hopdial/releases/download/engine-$recipe/libmpv.2.dylib"
echo "$sum  $1/libmpv.part" | shasum -a 256 --check --status
mv "$1/libmpv.part" "$1/libmpv.2.dylib"
