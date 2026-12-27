# Brief

| Field | Value |
|---|---|
| Size | product |
| Blueprint | [desktop-app.md](https://github.com/umpty/handbook/blob/main/blueprints/desktop-app.md) |
| Stack | rust |
| Owner | ssl |

## Problem

Television over the internet comes as a playlist with tens of thousands of channels, or as a login that gives the same. Players for files open such a list as a flat queue: no groups, no guide, no search that keeps up, and when the channel is changed fast the provider refuses the connection. Programs that are made for it are often a web page in a window, or paid, or full of lists of doubtful origin. And when a stream breaks off at night, most of them just stop.

## Users

People with a television subscription, or a receiver at home, that gives them a playlist or a login. They know the names of their channels, not the words M3U or XMLTV. They also have films in files, and want one program for both.

## Prior art

mpv and VLC were run in a container with Debian 13 against a server that misbehaves, on 2026-12-27. The others were judged from their pages and their issues.

| Tool | Used or read | Gets right | Gets wrong | We take |
|---|---|---|---|---|
| mpv 0.40 (GPL, or LGPL without some parts) | Used | Plays everything, decodes on the chip on every system. Its library can be built into other programs | A list is a queue. On an account with one connection every other change of channel was refused, 45 refusals for ten changes. A stream that fell silent ended after 81 seconds | Its library, as the engine |
| VLC 3.0 (GPL) | Used | Plays everything, is everywhere | The same queue, 68 refusals for ten changes | Nothing |
| IPTVnator 0.26 (MIT) | Read | Groups, favourites, guide, catch up, logins | Electron, 200 MB to download. Its issues tell of playback that stops after 30 seconds, and ask for a shift of the guide for each channel | Its issues, as a list of traps |
| IINA 1.5 (GPL) | Read | The best looking player for files on macOS | Its issues ask for a better list of channels, and for a search in it | Nothing |
| Fred TV 1.9 | Read | A download of 12 to 19 MB on Linux and macOS | Opens channels in mpv, with what is said of it above | Nothing |

## What makes this one worth using

1. It never opens a second connection to a provider. Sixty changes of channel in a row on an account that allows one: one connection at a time, no refusal reaches the viewer. This is a test.
2. A stream that breaks off or falls silent comes back by itself, and sound and picture still belong together: less than a tenth of a second apart after four breaks in twenty seconds. Without the part that joins them it was 1.3 seconds. This is a test.
3. A login never leaves the program: it is not in a title, a message, a log or in what the engine sees.

## Stack

Rust, with libmpv as the engine and egui for the interface. The reasons and the measurements are in [decisions](decisions): the [engine](decisions/0002-engine.md), the [interface](decisions/0003-interface.md) and the [connections](decisions/0004-connections.md).

## Scope

What the first release does:

- Lists: an M3U file, an address, or a login of the Xtream form. An address with a login in it is recognised as a login. Several at once.
- Groups, favourites, what was watched last, and the channel before this one.
- Search while typing, in every list, without accents.
- Programme guide (XMLTV, also packed): now and next in the list, days of programmes for the channel that plays, and what was on earlier where the provider keeps it.
- Films and series, which go on where they were left.
- Sound tracks, subtitles, qualities.
- Any video file.
- Full screen, and a small window that stays on top.

## Non goals

- Finding channels. The program has none, names no provider and links to none.
- Recording, downloading, sharing a stream with others.
- Accounts, a cloud, ratings, posters from a third service.
- Playing what is protected by the provider (DRM).

## Updates

A new version is installed over the old one, see the [README](../README.md#install-and-update). What is remembered lies outside of the program and has a version. A file that a newer version wrote is left alone.

## Budgets

In [architecture.md](architecture.md#constraints).

## Entry points

In [architecture.md](architecture.md#threats).

## Deviations

- **LGPL 2.1 or later** in place of MIT, because the packages for macOS and Windows hold an engine under that licence. See [the decision](decisions/0002-engine.md).
- **The packages are not signed with a paid identity.** The README says how to open them.
- **Picture in picture is a small window of our own** that stays on top, on every system. That of macOS only takes pictures from its own kind of layer, and Windows and Linux have none.

## Done

- The tests pass on Linux, macOS and Windows, with the real engine.
- The packages of all three systems start on a clean worker and play a stream.
- 50,000 channels and 300 MB of guide stay inside the budgets.
- A stream with a thousand breaks plays in the same memory.
- Media keys pause and go on on all three systems, pressed by a program.

What only a real device can show is not part of this: decoding and drawing on many video cards, headsets, and an evening in front of it.
