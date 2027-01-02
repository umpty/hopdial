# Architecture

## Context

hopdial talks to:

- the providers whose lists were added: their lists, guides and streams, over HTTP and HTTPS,
- the places where those lists say that pictures of channels are,
- files that a person opens,
- libmpv, which reads, decodes and draws,
- the window system, the sound output and the video chip, through libmpv and eframe,
- what the system has for media keys, which is told the name of what plays.

It talks to nobody else. There is no update check and no telemetry.

## Components

| Component | Responsible for | May depend on |
|---|---|---|
| `hopdial-core` | Everything that decides and touches nothing: lists, logins, the guide, search, addresses of the past, HLS playlists, the clock of a stream, what happens after a break, what is remembered | Nothing of ours |
| `hopdial-net` | Every connection: downloads, and the relay that gives streams to the engine | `hopdial-core` |
| `hopdial-engine` | A safe layer over libmpv and OpenGL, and on macOS the decoder: the engine in a process of its own, with its rights taken away. With `hopdial-keys` the only one with `unsafe` | Nothing of ours |
| `hopdial-keys` | Media keys, and what the system shows of what plays | Nothing of ours |
| `hopdial-app` | The interface, the files, and what holds the rest together | All of the above |
| `hopdial` | The program: reads its arguments and starts the interface | `hopdial-app` |
| `hopdial-lab` | Providers that misbehave, for the tests | Nothing of ours |

## Concurrency

- The interface thread owns the model, the player and the texture. It never waits for the network or for a list.
- Two threads of tokio serve every connection. Reading a large list or guide happens there too, marked as blocking.
- The engine has threads of its own. It wakes the interface thread through a callback that only asks for a new picture. On macOS it is in the decoder, which draws pictures into memory that it shares with the program, three at a time, and says which one is ready. The program asks it things over a pipe and waits at most five seconds, after which the decoder is ended and a new one is started.
- A thread of its own asks the system to keep the display on. On Linux that goes over D-Bus, where an answer can stay away.
- Results come back to the interface thread over a channel, and are taken before each time the screen is drawn.

## Data

| What | Where | Form |
|---|---|---|
| Sources with their logins, favourites, what was watched, where films stopped, the volume | `state.json` in the data folder | JSON with a version. A newer version is refused and left alone. A damaged file is put aside under another name |
| Lists and answers of a login | `<source>-*` in the cache folder | As the provider sent them |
| Pictures of channels | `<source>-picture-*` in the cache folder | PNG of 64 pixels at most, the newest 5,000 |
| The guide | `<source>-guide.bin` in the cache folder | An index and the texts, only of channels that are in the list, from 8 days ago to 10 days ahead. Made again when it cannot be read |

The data folder is `$XDG_DATA_HOME/hopdial`, else `~/.local/share/hopdial` on Linux, `~/Library/Application Support/hopdial` on macOS and `%APPDATA%\hopdial` on Windows. The cache folder is `$XDG_CACHE_HOME/hopdial`, else `~/.cache/hopdial`, `~/Library/Caches/hopdial` and `%LOCALAPPDATA%\cache\hopdial`.

Every file is written under another name first and then renamed, and only its owner can read it. Logins are in `state.json` as they are, and in lists of the cache. The keychain of the system is not used: on macOS it asks for a password again after every update of a program that is not signed with a paid identity.

Lists and guides are fetched again when they are older than 12 hours, at the start of the program.

## Flows

**A channel is chosen.** The model asks the session what to do, and the deck opens a stream at the relay. The relay ends the stream before it, waits until its place is free, asks the provider, judges the first bytes, and passes packets on. The engine gets an address on this machine. When its first picture is drawn the session is playing. When the channel is changed again within 0.2 seconds, nothing is opened until the person stops.

**A stream breaks off.** The relay notices the end, an error, or 10 seconds of silence. It asks again after 0.3 seconds, then in longer steps, up to seven times. The packets of the new connection get the clock of the old one. What the engine has in its buffer plays on meanwhile. When the relay gives up, the engine comes to an end, and the session opens the channel anew, for as long as it takes. A channel that never played is given up after some attempts, with the reason.

**A list is loaded.** From the cache when there is one, so the channels are there at once. If that is old, it is fetched. Only a list that can be read takes the place of the last one.

## Threats

Lists, guides and streams come from strangers.

| Asset | Entry point | Trust boundary | Threat | Defence |
|---|---|---|---|---|
| The login of a provider | Addresses in lists, answers, redirects | From a list to the screen, the engine and messages | It shows in a title, a message, a log or a report of a crash | An address is a type that prints its host and nothing else. Errors of the network never pass on their text. The engine gets an address of the relay, and playlists of streams are written again without their titles. Every address inside a name, a title or a description is cut back to its host. Nothing is logged |
| The login of a provider | `state.json`, the cache | From the disk to other users | Another user reads it | Files and folders are for the owner only |
| Devices in the network at home | Addresses in lists, redirects, names that resolve to a local address | From the internet to the local network | A list makes the player call a router or a camera | What a list from the internet names, and where a redirect leads, may not be a local address. That is checked on the address that is connected to. A list counts as one of the internet when its first answer came from there, also for its own name, and stays one: a name that is pointed at home later is refused |
| The machine | Lists, guides, JSON, HLS playlists | From bytes to values | Sizes without end, broken encodings, wrong structure | Written in Rust without `unsafe`, with a limit on every size, every count and every wait, and tested with random input and with servers that hang, trickle or never end |
| The machine | Pictures of channels | From bytes to pixels | A small file that unpacks to gigabytes, or that breaks what unpacks it | Unpacked by Rust without `unsafe` of ours, up to 4096 pixels and 80 MB, in a task that may fail |
| What is watched | Media keys | From the program to others of the same user | An address or a login shows there | Only the name is given, and nothing from outside is opened |
| The machine | Streams and files | From bytes to the engine, which is written in C | A fault in a decoder is used to run code | Only known kinds of streams are passed on. A stream that names others is written anew with addresses of the relay, or refused, and the engine opens no file that a stream names. It reads no settings and no scripts. On macOS it is a process of its own (`hopdial-decoder`) that takes its rights away before it reads a byte: it can read no file of the person, write no file, start no process, and call only the relay. What macOS gives every sandbox, such as reading the list of accounts, it keeps. Files that are played are given by the relay. Its answers are read as those of a stranger, with a limit on every size. A decoder that dies or does not answer is replaced. On Linux and Windows the engine is not kept apart yet: a fault in it has the rights of the program |
| The stream | The relay on this machine | From other programs to the relay | Another program takes the stream | It listens on this machine only, on a port that changes, behind 128 random bits |
| The account | Two connections at once | From the player to the provider | The provider blocks the account | One place for a connection |

Out of scope: a program that already runs as the same user, a provider that sends another film than it says, and a certificate that the system trusts and should not.

## Constraints

Linux (x86-64 and ARM64, with glibc 2.39 or newer and libmpv 0.37 or newer), macOS 15 or newer, and Windows 10 or newer (x86-64 and ARM64). OpenGL 3.2 or OpenGL ES 3.

The reference machine is an Apple M4 Max with macOS 27.

| Budget | Target | Measured by |
|---|---|---|
| Reading a list of 50,000 channels | 0.2 seconds | `cargo bench -p hopdial-core` |
| Search in 50,000 names | 5 milliseconds | `cargo bench -p hopdial-core` |
| Reading a guide of 300 MB | 5 seconds | `cargo bench -p hopdial-core` |
| Memory of the program at its highest, with 50,000 channels while it takes in that guide | 300 MB | By hand |
| Change of channel, on a provider on this machine | The first picture 1 second after the key, with a key picture each second | The live test |
| Memory while a channel plays | The same after a night as after ten minutes, within 10 percent | `live.yml` started by hand, which plays for 40 minutes on Linux with a break every 20 seconds |
| Processor while nothing plays | Nothing | The live test |

## Design tokens

[crates/hopdial-app/src/theme.rs](../crates/hopdial-app/src/theme.rs).
