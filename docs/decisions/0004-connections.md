# 4. hopdial makes every connection itself

Status: accepted

## Context

Most providers allow one connection for each account, and some count a connection for a while after it was closed. Players for files do not know that. Tried on 2026-12-27 against a server that allows one stream and answers the second with 403, changing the channel ten times, 0.7 seconds apart:

| Player | Streams open at once | Refused | What the viewer sees |
|---|---|---|---|
| mpv 0.40 | 2 | 45 | Every other change is refused, and each refusal makes it jump on through the list |
| VLC 3.0 | 2 | 68 | The same |

On a stream that falls silent without closing, mpv 0.40 stopped after 81 seconds and did not come back.

An engine that opens addresses itself also has the login in its messages and its title, and follows whatever a playlist or a redirect names, into the network at home as well.

## Decision

The engine only ever talks to a relay inside of hopdial, on an address of this machine with a secret in it. The relay

- has one place for a connection to a provider. A new stream waits until the last one is closed, and 30 milliseconds more.
- asks again when it is refused, because the provider can still count the last connection.
- joins a stream that broke off to the next connection, and moves the times in its packets so that one clock goes on. Without that, sound and picture were 1.3 seconds apart after a break in our test. With it, less than a millisecond.
- rewrites playlists of the HLS form, so the engine never learns an address of the provider.
- judges a stream by its first bytes. Only transport streams, HLS and files with a known beginning reach the engine. A web page is named as such.
- never lets a list from the internet lead into a local network, also not by a redirect or by a name that resolves to one.

## Consequences

- Every byte passes through one more socket on this machine. At 8 megabits per second that is not measurable next to decoding.
- What is not HTTP does not play: RTSP, RTMP, UDP and RTP. The number of such channels in a list is shown.
- DASH does not play, because its lists are not rewritten.
