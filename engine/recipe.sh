#!/usr/bin/env bash
set -euo pipefail

# Names a build of the engine by what it is made from.
cd "$(dirname "$0")"
cat macos.sh sources.txt | shasum -a 256 | cut -c 1-12
