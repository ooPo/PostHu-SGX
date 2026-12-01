# supergrafx

A PC Engine / TurboGrafx-16 / SuperGrafx emulator written in Rust.

**Status:** milestone 7 of [docs/PLAN.md](docs/PLAN.md). PC Engine / TurboGrafx-16 and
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

| Pad | Keyboard | Gamepad |
|---|---|---|
| D-pad | Arrow keys | D-pad or left stick |
| I / II | X / Z | East (B / ○) / South (A / ×) |
| Select | Right Shift or Backspace | Back |
| Run | Enter | Start |

| Key | Action |
|---|---|
| F5 / F7 | Save / load state in the current slot |
| 0-9 | Choose the state slot |
| P | Pause |
| Tab (hold) | Fast-forward (4×, no sound) |
| F3 | Reset |
| F2 | Screenshot |
| F6 / F8 / F9 | Scale mode (fit / integer), filter (nearest / linear), aspect (4:3 / square pixels) |
| F11 | Fullscreen |
| F1 | Show these keys in the title bar |
| Esc | Quit |

Drop a file on the window to load it. Status messages appear in the title bar.

### Settings and saved files

Everything is kept in one data folder (override with `SGX_DATA_DIR`):
`~/Library/Application Support/supergrafx` on macOS, `%APPDATA%\supergrafx`
on Windows, `~/.local/share/supergrafx` elsewhere. It contains:

- `settings.txt`: scale, aspect, filter, region (auto / japan / usa),
  multitap and backup RAM. Written with commented defaults on first run.
- `saves/`: backup RAM per game (`<game>.brm`), written whenever a game
  changes it and on exit.
- `states/`: save states (`<game>.<slot>.state`). States are tied to the
  exact card image (by CRC) and to the emulator's state format version.
- `screenshots/`.

Backup RAM (as on a Duo or with a Tennokoe) is present by default, so games
that save to it work; turn it off in the settings to emulate a bare console.

### Tools

```sh
cargo run -p sgx-tools -- info game.pce        # what the loader sees
cargo run -p sgx-tools -- scan roms/           # load every image in a folder
cargo run -p sgx-tools -- run game.pce 600     # headless, prints final frame hash
cargo run -p sgx-tools -- trace game.pce 200 600 300:run   # 200 instructions from frame 600
cargo run -p sgx-tools -- vdc game.pce 600     # VDC (and SuperGrafx VPC) registers
cargo run -p sgx-tools -- dis game.pce E000 40 600   # disassemble after 600 frames
cargo run -p sgx-tools -- dump game.pce 600 out/ 300:run   # palette, tiles, sprites, map, SAT
cargo run -p sgx-tools -- statecheck game.pce 2400   # save/load a state, check runs match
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
