<img src=".github/logo.svg" width="72" height="72" alt="">

# hopdial

Plays live television from a playlist and any video file, on Linux, macOS and Windows.

Not released yet.

## Install and update

Linux. It needs libmpv and libxkbcommon-x11, which are `libmpv2 libxkbcommon-x11-0` on Debian and Ubuntu, `mpv-libs libxkbcommon-x11` on Fedora and `mpv libxkbcommon-x11` on Arch:

```sh
curl -fsSL https://raw.githubusercontent.com/umpty/install/main/install.sh | sh -s -- hopdial
```

Windows:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/umpty/install/main/install.ps1))) -Name hopdial
```

macOS 15 or newer: open the disk image of the [latest release](https://github.com/umpty/hopdial/releases/latest) and drag hopdial to Applications. It is not signed with an Apple certificate, so macOS refuses the first start: open System Settings, Privacy & Security, and click Open Anyway.

To update, do the same again. Lists, favourites and everything that was watched stay.

## Usage

```sh
hopdial television.m3u
```

Or start it and click Add a list. A list is

- an address or a file of the M3U form. The guide that it names comes along.
- a login: a server, a name and a password. An address such as `http://tv.example/get.php?username=...` is taken for the login that it holds, which also gives films, series and what was on earlier.

hopdial has no channels and names no providers.

Any video can be opened too: drop it on the window, or name it as above.

### Keys

| Key | |
|---|---|
| Letters | Search, in every list. Accents do not matter |
| Up, down, return | Choose and play |
| Page up, page down | The channel before or after, at once |
| Backspace | The channel before this one |
| Space | Pause |
| Left, right | 10 seconds back or on, in what has an end |
| Escape | End the search, the full screen or the small window |
| F11, or Ctrl and return | Full screen. Up and down bring the list |
| Ctrl J | A small window that stays on top |
| Ctrl D | Favourite |
| Ctrl U | Sound off and on |
| Ctrl T | The next sound track |
| Ctrl S | The next subtitles, and off after the last |
| Ctrl up, Ctrl down | Louder, quieter |
| Ctrl L | Add a list |
| Ctrl O | Open a file |
| Ctrl R | Fetch lists again |
| Media keys | Pause, and the channel before or after, also from a headset or while another program is in front |

With the keyboard of a Mac it is Command in place of Ctrl.

### What to know

- **One connection.** There is never more than one connection for streams, because many providers allow one and block who opens two.
- **A stream that breaks off comes back by itself**, and what is in the buffer plays on meanwhile.
- **What was on earlier** is in the guide below the picture, with a clock beside it, as far back as the provider keeps it. Click to play it from the start.
- **What does not play:** channels with an address other than `http` or `https`, such as `udp` or `rtmp`, streams of the DASH form, and what a provider protects. Lists says how many entries were left out.
- **Small window.** Under Wayland a program cannot keep a window on top by itself. macOS does not show it over the full screen of another program.
- **Pictures of channels** come from where the list says. Those of the provider itself wait until its stream has ended.
- **Without a video card** the processor draws everything, which takes a whole core. With one it takes little. That was measured in virtual machines, not on many real ones.
- A list from the internet cannot lead to an address in your own network. A list from a file can.
- **On macOS the engine is a process of its own** that has no right to read your files, to write, to start programs or to call any address but hopdial's own. A stream that breaks a decoder costs one decoder, which is replaced. Playing a file goes through hopdial. On Linux and Windows the engine runs in the program itself.
- **On macOS the engine scales and draws each picture with the processor** into memory that the program shares, at 2.3 million pixels at most (a bit more than 1080p), and the video card draws it larger. Decoding can still use the video chip. How much processor time that takes with a large picture on a real Mac was not measured: only in a virtual Mac, which has no video chip.

## Configuration

There is none beyond what the window has. The settings, with your logins, are in a file that only you can read: `~/.local/share/hopdial`, `~/Library/Application Support/hopdial` or `%APPDATA%\hopdial`. `HOPDIAL_LIBMPV` names another libmpv to use.

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[LGPL 2.1 or later](LICENSE). The packages for macOS and Windows hold libmpv under the same licence. It is a file of its own that can be replaced, and [engine](engine) says what it is made from: mpv and FFmpeg (LGPL 2.1 or later), libplacebo and FriBidi (LGPL 2.1 or later), libass (ISC), HarfBuzz (MIT), FreeType (FTL), dav1d (BSD 2-clause) and fast_float (MIT). The texts of all licences, also those of the Rust libraries and the font, are in `NOTICES` in the package (`hopdial.app/Contents/Resources`) and in this repository, and the exact sources of the engine are in [engine/sources.txt](engine/sources.txt) and with each release of the engine.
