# 2. libmpv is the engine

Status: accepted

## Context

A player for television has to read MPEG-TS over HTTP, HLS, and every common file, decode H.264, HEVC and MPEG-2 on the video chip, and handle AC-3, MPEG sound, interlaced pictures, subtitles as text and as pictures, and a second sound track. It has to do that on macOS, Linux and Windows, and to give its pictures to an interface that draws over them.

| Candidate | Plays all of that | On the three systems | Licence | Work that is left for us |
|---|---|---|---|---|
| What the system has (AVPlayer, Media Foundation, GStreamer) | No. AVPlayer does not read MPEG-TS over HTTP, and each has its own gaps | Three engines | Of the system | Three times everything |
| FFmpeg | Yes | Yes | LGPL 2.1 or later, when it is built without its GPL parts | Clock, sound output on three systems, buffers, subtitles, deinterlacing, pictures from the chip into the GPU |
| libVLC | Yes | Yes | LGPL 2.1 or later, many plugins GPL | Pictures reach another program through a copy in memory, or OpenGL without decoding on the chip on macOS |
| libmpv | Yes, through FFmpeg | Yes | LGPL 2.1 or later with `-Dgpl=false` | The connections, see [0004](0004-connections.md) |

What stands here of libVLC and of the systems comes from their documentation and was not tried.

FFmpeg 9.0.3 was built for ARM64 under the LGPL to look at this: 3.5 minutes with four jobs, 21 MB of static libraries.

## Decision

libmpv, loaded when the program starts and not linked. The functions that are used exist since mpv 0.35.

- **macOS.** Nobody publishes libmpv without GPL parts, so [engine/macos.sh](../../engine/macos.sh) builds it from pinned sources: mpv, FFmpeg, libplacebo, libass, HarfBuzz, FriBidi, FreeType and dav1d, all in one library. It is shipped in the package.
- **Windows.** The project mpv publishes libmpv under the LGPL. It is shipped in the package as it is, pinned by its checksum.
- **Linux.** libmpv belongs to the system there, and every large distribution has it. The program uses the one that is installed and ships none.

Because LGPL software is shipped with it, hopdial itself is under the LGPL 2.1 or later. The handbook asks for that: a project under the MIT licence never bundles a library under the LGPL.

## Consequences

- Anybody can put another build of libmpv in the place of ours, which the licence asks for and which costs nothing here.
- On macOS the engine runs in a process of its own with its rights taken away, and draws with the processor into shared memory, at most 2.3 million pixels a picture. Elsewhere it runs in the process of the program, and a fault in a decoder ends the program. What reaches it is limited, see the threats in [architecture.md](../architecture.md#threats).
- On Linux the version of the engine is the one of the distribution, so what works can differ. The tests run against the one of Ubuntu 24.04, mpv 0.37, which is the oldest that is supported. That of Debian 13, mpv 0.40, was tried by hand.
