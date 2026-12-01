# supergrafx

A PC Engine / TurboGrafx-16 / SuperGrafx emulator written in Rust.

**Status:** milestone 6 of [docs/PLAN.md](docs/PLAN.md). PC Engine / TurboGrafx-16 and
SuperGrafx games play with graphics and sound; see [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md).

## No game data included

This repository contains no ROMs, BIOS images or other copyrighted game data, and
never will. Supply your own dumps. The `roms/` directory and all card/CD image
extensions are git-ignored.

The emulator is written from public hardware documentation
([docs/REFERENCES.md](docs/REFERENCES.md)), not from other emulators' source code.

## Building

Requires Rust 1.85+ and SDL3 (`brew install sdl3` on macOS).

```sh
cargo build --release
cargo test
```

## Running

```sh
cargo run --release -p sgx-frontend -- path/to/game.pce
```

`.sgx` files run as SuperGrafx, everything else as PC Engine. Files tagged
`(USA)` run as a TurboGrafx-16 (US cards refuse to run on a Japanese console);
untagged files are checked for a region test in their boot code.

| Pad | Keyboard |
|---|---|
| D-pad | Arrow keys |
| I / II | X / Z |
| Select | Right Shift or Backspace |
| Run | Enter |

The keyboard is pad 1; `SGX_MULTITAP=1` attaches a five-player multitap.
Esc quits; drop a file on the window to load it.

### Tools

```sh
cargo run -p sgx-tools -- info game.pce        # what the loader sees
cargo run -p sgx-tools -- scan roms/           # load every image in a folder
cargo run -p sgx-tools -- run game.pce 600     # headless, prints final frame hash
cargo run -p sgx-tools -- trace game.pce 200 600 300:run   # 200 instructions from frame 600
cargo run -p sgx-tools -- vdc game.pce 600     # VDC (and SuperGrafx VPC) registers
cargo run -p sgx-tools -- dis game.pce E000 40 600   # disassemble after 600 frames
cargo run --release -p sgx-tools -- sweep roms/ reports/sweep   # compatibility sweep
cargo run -p sgx-tools -- wav game.pce 600 out.wav 300:run   # record audio, print levels
cargo run -p sgx-tools -- shot game.pce 600 out.png 300:run   # screenshot, scripted input
cargo run -p sgx-tools -- sheet 900 out.png a.pce b.pce ...   # contact sheet of many games
```

`SGX_MULTITAP=1` attaches the multitap in the tools as well.
`SGX_STATS=1` makes the window app print its average frame rate on exit.

## Tests

```sh
scripts/fetch-cpu-tests.sh   # once: ~100 MB of 65C02 test vectors into tests/external/
cargo test --release
```

Without the vectors, the CPU vector test is skipped (it prints a note).

## Layout

| Crate | Purpose |
|---|---|
| `crates/core` | Emulation core. No platform dependencies. |
| `crates/frontend` | SDL3 desktop app (`supergrafx`). |
| `crates/tools` | Headless runner and diagnostics (`sgxtool`). |

## License

MIT. See [LICENSE](LICENSE).
