# supergrafx

A PC Engine / TurboGrafx-16 / SuperGrafx emulator written in Rust.

**Status:** early scaffolding (milestone 0 of [docs/PLAN.md](docs/PLAN.md)). Cards load, but
no CPU or video emulation exists yet: the window shows a test pattern.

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

`.sgx` files run as SuperGrafx, everything else as PC Engine. Esc quits; drop a
file on the window to load it.

### Tools

```sh
cargo run -p sgx-tools -- info game.pce        # what the loader sees
cargo run -p sgx-tools -- scan roms/           # load every image in a folder
cargo run -p sgx-tools -- run game.pce 600     # headless, prints final frame hash
```

## Layout

| Crate | Purpose |
|---|---|
| `crates/core` | Emulation core. No platform dependencies. |
| `crates/frontend` | SDL3 desktop app (`supergrafx`). |
| `crates/tools` | Headless runner and diagnostics (`sgxtool`). |

## License

MIT. See [LICENSE](LICENSE).
