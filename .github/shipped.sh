#!/usr/bin/env bash
set -euo pipefail

if ! cargo metadata --locked --no-deps --format-version 1 | jq -e 'any(.packages[].targets[]; .kind | index("bin"))' > /dev/null; then
  exit 0
fi

targets=()
for target in {x86_64,aarch64}-{unknown-linux-gnu,unknown-linux-musl,apple-darwin,pc-windows-msvc}; do
  targets+=(--target "$target")
done
crates=$(cargo tree --workspace --locked --edges normal,no-proc-macro "${targets[@]}" --prefix none --format '{p}' |
  tr -d '\r' | awk 'NF { print $1 "@" substr($2, 2) }' | sort -u | jq -R . | jq -s .)
cargo metadata --locked --all-features --format-version 1 | jq -r --argjson crates "$crates" '
  .packages[]
  | select(.source and (.name + "@" + .version | IN($crates[])))
  | (.manifest_path | gsub("\\\\"; "/") | rtrimstr("/Cargo.toml")) as $directory
  | [
      .name,
      .version,
      .license // "see below",
      $directory + (if .license_file then "/" + .license_file else "" end),
      if .authors == [] then "" else "Copyright (c) " + (.authors | map(sub(" *<.*"; "")) | join(", ")) end
    ]
  | @tsv'

mkdir -p target
perl -0pe 's/<(style|script).*?<\/\1>//gs; s/<[^>]*>//g; s/&lt;/</g; s/&gt;/>/g; s/&quot;/"/g; s/&#39;/\x27/g; s/&amp;/&/g; s/[ \t\r]+\n/\n/g; s/\n{3,}/\n\n/g' \
  "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" > target/standard-library.txt
printf 'Rust standard library\t%s\tApache-2.0 OR MIT\ttarget/standard-library.txt\t\n' "$(rustc --version | awk '{ print $2 }')"

# What is in the packages and is no crate.
row() {
  printf '%s\t%s\t%s\t%s\t\n' "$1" "$2" "$3" "$4"
}
row Inter 4.1 OFL-1.1 crates/hopdial-app/fonts/LICENSE.txt
row "mpv, in the packages for macOS and Windows" 0.42.0 "LGPL-2.1-or-later" engine/licenses/mpv.txt
row "FFmpeg, in the packages for macOS and Windows" 9.0.3 "LGPL-2.1-or-later" engine/licenses/ffmpeg.txt
row libplacebo 7.387.0 "LGPL-2.1-or-later" engine/licenses/libplacebo.txt
row FriBidi 1.0.18 "LGPL-2.1-or-later" engine/licenses/fribidi.txt
row libass 0.17.5 ISC engine/licenses/libass.txt
row HarfBuzz 15.2.0 MIT engine/licenses/harfbuzz.txt
row FreeType 2.15.0 FTL engine/licenses/freetype.txt
row dav1d 1.5.5 BSD-2-Clause engine/licenses/dav1d.txt
row fast_float 8.4.0 MIT engine/licenses/fast_float.txt
