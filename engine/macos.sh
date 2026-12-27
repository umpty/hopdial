#!/usr/bin/env bash
set -euo pipefail

# Builds libmpv for macOS from pinned sources, without any part under the GPL.
# usage: macos.sh <output directory> [arm64|x86_64]...
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
shift
if [ $# -eq 0 ]; then
  set -- arm64 x86_64
fi
jobs=${JOBS:-4}
export MACOSX_DEPLOYMENT_TARGET=15.0
sources=$out/sources
mkdir -p "$sources"

while read -r name sum url; do
  file=$sources/$name.tar
  if ! echo "$sum  $file" | shasum -a 256 --check --status 2> /dev/null; then
    curl --fail --silent --show-error --location --retry 5 --retry-all-errors --connect-timeout 20 --output "$file" "$url"
    echo "$sum  $file" | shasum -a 256 --check --status || {
      echo "$url does not have the expected checksum" >&2
      exit 1
    }
  fi
done < "$here/sources.txt"

if [ ! -x "$out/tools/bin/meson" ]; then
  python3 -m venv "$out/tools"
  "$out/tools/bin/pip" install --quiet --disable-pip-version-check 'meson==1.9.1' 'ninja==1.13.0' 'jinja2==3.1.6'
fi
PATH=$out/tools/bin:$PATH

unpack() {
  rm -rf "${work:?}/$1"
  mkdir -p "$work/$1"
  tar -xf "$sources/$1.tar" -C "$work/$1" --strip-components 1
  cd "$work/$1"
}

library() {
  local name=$1
  shift
  if [ -f "$work/$name.done" ]; then
    return
  fi
  unpack "$name"
  echo "$arch $name"
  if ! { meson setup build --cross-file "$work/cross.ini" --prefix "$prefix" --libdir lib --buildtype release \
    --default-library static --wrap-mode nodownload "$@" && meson compile -C build -j "$jobs" && meson install -C build; } > "$work/$name.log" 2>&1; then
    tail -40 "$work/$name.log" >&2
    exit 1
  fi
  touch "$work/$name.done"
}

for arch in "$@"; do
  work=$out/$arch
  prefix=$work/prefix
  # What was finished by this very script stays, so a build that broke off goes on where it stopped.
  recipe=$(cat "$here/macos.sh" "$here/sources.txt" | shasum -a 256)
  if [ "$(cat "$work/recipe" 2> /dev/null)" != "$recipe" ]; then
    rm -rf "$work"
  fi
  mkdir -p "$prefix"
  echo "$recipe" > "$work/recipe"
  export PKG_CONFIG_LIBDIR=$prefix/lib/pkgconfig
  family=x86_64
  if [ "$arch" = arm64 ]; then
    family=aarch64
  fi
  cat > "$work/cross.ini" <<INI
[binaries]
c = ['clang', '-arch', '$arch']
cpp = ['clang++', '-arch', '$arch']
objc = ['clang', '-arch', '$arch']
ar = 'ar'
strip = 'strip'
nasm = 'nasm'
pkg-config = 'pkg-config'
[host_machine]
system = 'darwin'
subsystem = 'macos'
cpu_family = '$family'
cpu = '$family'
endian = 'little'
[built-in options]
c_args = ['-I$prefix/include']
cpp_args = ['-I$prefix/include']
[properties]
needs_exe_wrapper = true
INI

  library dav1d -Denable_tools=false -Denable_tests=false
  library freetype -Dharfbuzz=disabled -Dpng=disabled -Dbrotli=disabled -Dbzip2=disabled -Dzlib=system
  library harfbuzz -Dtests=disabled -Ddocs=disabled -Dutilities=disabled -Dglib=disabled -Dgobject=disabled \
    -Dcairo=disabled -Dicu=disabled -Dfreetype=enabled -Dcoretext=enabled -Dsubset=disabled
  library fribidi -Ddocs=false -Dbin=false -Dtests=false
  library libass -Dfontconfig=disabled -Dcoretext=enabled -Dtest=disabled -Dprofile=disabled

  if [ ! -f "$work/ffmpeg.done" ]; then
    unpack ffmpeg
    echo "$arch ffmpeg"
    if ! { ./configure --prefix="$prefix" --arch="$arch" --target-os=darwin --enable-cross-compile \
      --cc="clang -arch $arch" --as="clang -arch $arch" --pkg-config=pkg-config --pkg-config-flags=--static \
      --enable-static --disable-shared --enable-pic --disable-programs --disable-doc --disable-debug \
      --disable-autodetect --disable-avdevice --disable-encoders --disable-muxers --disable-devices \
      --disable-protocols --enable-protocol=file,http,tcp,crypto,data --enable-videotoolbox --enable-zlib \
      --enable-bzlib --enable-libdav1d && make -j "$jobs" install; } > "$work/ffmpeg.log" 2>&1; then
      tail -40 "$work/ffmpeg.log" >&2
      exit 1
    fi
    grep -qx 'License: LGPL version 2.1 or later' "$work/ffmpeg.log"
    touch "$work/ffmpeg.done"
  fi

  mkdir -p "$prefix/include"
  for headers in fast_float vulkan_headers; do
    unpack "$headers"
    cp -R include/. "$prefix/include/"
  done
  library libplacebo -Dvulkan=disabled -Dopengl=disabled -Dd3d11=disabled -Dglslang=disabled -Dshaderc=disabled \
    -Dlcms=disabled -Ddovi=enabled -Dlibdovi=disabled -Dunwind=disabled -Dxxhash=disabled -Ddemos=false -Dtests=false

  unpack mpv
  # Decoding by the video chip hands its pictures to OpenGL without anything of the window code of mpv, but its build
  # asks for that code, which in turn needs Swift and Vulkan.
  perl -0pi -e "s/features\\['gl-cocoa'\\] or features\\['ios-gl'\\],/true,/ or die" meson.build
  echo "$arch mpv"
  if ! { meson setup build --cross-file "$work/cross.ini" --prefix "$prefix" --libdir lib --buildtype release \
    --default-library shared --prefer-static --wrap-mode nodownload -Dauto_features=disabled -Dgpl=false \
    -Dcplayer=false -Dlibmpv=true -Dbuild-date=false -Dgl=enabled -Dplain-gl=enabled -Dvideotoolbox-gl=enabled \
    "-Dc_link_args=['-liconv', '-framework', 'OpenGL']" -Dcoreaudio=enabled -Diconv=enabled -Dzlib=enabled \
    && meson compile -C build -j "$jobs" && meson install -C build; } > "$work/mpv.log" 2>&1; then
    tail -40 "$work/mpv.log" >&2
    exit 1
  fi
  strip -x -o "$work/libmpv.2.dylib" "$prefix/lib/libmpv.2.dylib"
  install_name_tool -id @rpath/libmpv.2.dylib "$work/libmpv.2.dylib"
  if otool -L "$work/libmpv.2.dylib" | tail -n +3 | grep -vE '^\s+(/usr/lib/|/System/Library/)'; then
    echo "libmpv needs a library that is not part of macOS" >&2
    exit 1
  fi
done
parts=()
for arch in "$@"; do
  parts+=("$out/$arch/libmpv.2.dylib")
done
lipo -create "${parts[@]}" -output "$out/libmpv.2.dylib"
codesign --force --sign - "$out/libmpv.2.dylib"
