# Contributing

This project follows the [umpty handbook](https://github.com/umpty/handbook). Read `process.md` there before the first change.

```sh
make check
```

runs the lint, tests and audit of CI. `make fmt` formats. A change is ready when `make check` passes.

## Requirements

- Rust through [rustup](https://rustup.rs); the toolchain is pinned in `rust-toolchain.toml`
- make and a C compiler
- `make setup` installs the remaining tools, and on macOS and Windows the engine
- On Linux: libmpv (`libmpv2`), and a driver for Vulkan, for which `mesa-vulkan-drivers` is enough. The tests draw with it

On macOS the engine is fetched when a build of exactly [these sources](engine/sources.txt) was published. Otherwise it is built, which takes about ten minutes and needs Python 3 and, for Intel, nasm.

## Tests

The decoder (`hopdial-decoder`) is a program of its own. `cargo test --workspace` builds it; the tests of `hopdial-app` look for it next to the test programs.

No test shows a window or makes a sound. The engine draws into memory, and the interface is drawn by `egui_kittest`.

```sh
make pictures
```

draws every state of the interface into `target/pictures`.

`crates/hopdial-app/src/window.rs` is left out of the coverage. It only connects the window of the system, OpenGL and the engine. `hopdial-engine/src/decoder.rs`, `sandbox.rs`, `bin/decoder.rs` and `remote_screen.rs` are left out as well: the first three run in the process of the decoder, which has no right to write the files of the coverage, and the last one draws with OpenGL. `tests/remote` runs the decoder for real, and with its rights taken away on macOS. `.github/workflows/live.yml` runs it on Linux, Windows and macOS with a real window, and looks for the picture in screenshots.

The pictures and sounds that the tests play are made by `crates/hopdial-lab/media/make.sh`, which needs ffmpeg with x264 and x265.

## The engine for macOS

`.github/workflows/engine.yml` builds it when `engine/macos.sh` or `engine/sources.txt` changed on `main`, and publishes it with its sources as a release named `engine-<recipe>`. Then the recipe and the checksum go into `engine/macos.sha256`:

```sh
echo "$(engine/recipe.sh) <checksum of libmpv.2.dylib>" > engine/macos.sha256
```

## Deviations

- The licence is the LGPL 2.1 or later, so `LICENSE` and `deny.toml` belong to the project. The reason is in [the decision about the engine](docs/decisions/0002-engine.md).
- `.github/shipped.sh` belongs to the project, because the packages hold a font and an engine that are no crates.
- `hopdial-engine` calls libmpv and OpenGL, and `hopdial-keys` the media controls of macOS and Windows. They are the only crates with `unsafe`. The tests of the engine run against the real library.
