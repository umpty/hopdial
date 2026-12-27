# 3. The interface is drawn on the GPU, in Rust

Status: accepted

## Context

The [blueprint](https://github.com/umpty/handbook/blob/main/blueprints/desktop-app.md) has two forms for a program that runs on several systems: a web view over a Rust core, or an interface that Rust draws on the GPU. In a player the controls lie on the picture. The picture should not be copied for that.

Both were built small, with the same engine, the same list of 50,000 channels that scrolls all the time, and a bar on the picture. Five rounds in turn on 2026-12-27, in a container with Ubuntu 24.04, 3 cores and no video card. Two screenshots of every round showed that the picture was there and moved. Everything is drawn by the processor, so a film of 1920 x 1080 at 50 pictures per second is more than it can do, and what counts is how far each form gets:

| | egui with OpenGL | Web view (WebKitGTK) over OpenGL |
|---|---|---|
| Pictures drawn per second, of 50 | 26.4, 18.9, 17.3, 15.7, 17.6 | 16.1, 11.4, 11.0, 11.0, 12.1 |
| Dropped in 25 seconds | 592, 781, 821, 861, 814 | 847, 964, 889, 979, 947 |
| Change of channel until the first picture, median of 20 | 199, 236, 248, 324, 308 ms | 316, 420, 416, 393, 314 ms |

Other work ran on the same machine, so the rounds differ. The web view was ahead in none of them. The comparison is not completely even: below the web view the picture filled the whole window, a third more pixels than next to the list of egui. With a video card the distance will be another one, and that was not measured.

What was not measured, but read:

- On macOS a web view only becomes transparent through a private setting of WebKit. We do not use those, so there the picture could not lie below the controls.
- Each system has another web view, and the picture has to be put below it in another way on each: a GTK overlay, a window below WebView2, a view below WKWebView.

## Decision

[egui](https://github.com/emilk/egui) with its window layer eframe, on OpenGL. The engine draws into a texture in the same OpenGL context, and the interface draws that texture and then the controls. Nothing is copied through the memory of the program. The licences are MIT and Apache 2.0.

- It shapes text and takes missing letters from the fonts of the system. Names in Arabic, Chinese or Hindi are common in lists.
- It hands everything to screen readers through AccessKit, on all three systems.
- It draws when something changes. An idle window does nothing.

iced has no way to screen readers yet. Slint is not under a licence of our list. gpui and Masonry are younger than egui.

## Consequences

- The controls are ours, not those of each system. They follow one set of [design tokens](../../crates/hopdial-app/src/theme.rs).
- egui does not reorder lines that mix directions of writing completely yet. That is followed at its project.
- macOS calls OpenGL old, and still has it on every Mac. When it goes, the engine and egui both have other ways to draw, and the change stays inside of `hopdial-engine` and the window.
