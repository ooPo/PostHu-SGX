# PostHu-SGX

<img src="assets/posthu-sgx.png" width="128" align="right" alt="PostHu-SGX icon: a game card">

*A Post-Human SuperGrafx Emulator*

PostHu-SGX emulates NEC's PC Engine family: the PC Engine, the TurboGrafx-16
and the rare SuperGrafx, with its second video chip and priority mixer, plus
the CD-ROM² add-on. It is written in Rust from public hardware
documentation, with a small, portable emulation core, an SDL3 desktop app
and a set of command-line tools for testing and debugging.

The aim is accuracy you can check. The CPU is validated against 204,000
instruction test vectors and its cycle counts against the HuC6280 manual;
every hardware rule is recorded with where it comes from (a manual, the
game whose behaviour settled it, or a calibration over the whole library);
a sweep tool runs an entire card and CD collection headless and reports
what works; and a regression check shows exactly which games look or sound
different after each change.

<table>
  <tr>
    <td align="center"><img src="docs/images/blockos.png" height="200" alt="Blockos"><br><sub><b>Blockos</b> by Mooz</sub></td>
    <td align="center"><img src="docs/images/echos-quest.png" height="200" alt="Echo's Quest"><br><sub><b>Echo's Quest</b> by Trilinear</sub></td>
    <td align="center"><img src="docs/images/bug-hunt.png" height="200" alt="Bug Hunt"><br><sub><b>Bug Hunt</b> by cabbage (Neo Team)</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/raster-grid.png" height="200" alt="Raster Grid"><br><sub><b>Raster Grid</b> by Chris Covell<br>per-line raster effects</sub></td>
    <td align="center"><img src="docs/images/fractal-engine-2.png" height="200" alt="Fractal Engine 2"><br><sub><b>Fractal Engine 2</b> by Chris Covell<br>SuperGrafx, 10.74 MHz mode</sub></td>
    <td align="center"><img src="docs/images/240p-test-suite.png" height="200" alt="240p Test Suite"><br><sub><b>240p Test Suite</b> by Artemio Urbina<br>7.16 MHz mode</sub></td>
  </tr>
</table>

<sub>Screenshots of freely distributed homebrew in the console's composite
colours, shown with credit to their authors. The programs themselves are not part of this repository.</sub>

## Features

- **Three consoles:** PC Engine, TurboGrafx-16 (with region detection, so US
  cards pass their region check) and SuperGrafx (two VDCs, the HuC6202
  priority mixer and its windows, 32 KiB RAM).
- **HuC6280 CPU:** the full instruction set, including block transfers, the
  `T` flag, the MMU, timer and interrupt controller, with cycle timing and
  video-chip wait states. Passes 204,000 65C02 test vectors plus its own
  HuC6280 tests.
- **Video:** tiled backgrounds with scrolling, 64 sprites in all sizes
  (and the 4-colour sprite mode), priorities and the per-line sprite limits
  the chip's timing sets, per-line raster effects, burst mode, VRAM and
  sprite-table DMA, and all three pixel clocks (256, 341 and 512 wide).
- **Sound:** the six-channel wavetable PSG with direct sample playback
  (DDA), noise and LFO, resampled to 48 kHz. The audio clock paces the
  emulation.
- **Cards:** all HuCard sizes, including the split 384 KiB layout, the
  Street Fighter II' bank switcher and Populous's on-card RAM.
- **CD-ROM² and Super CD-ROM²:** `.cue`/`.bin` or compressed `.chd` images
  with your own System Card; the drive, CD audio, ADPCM voice samples, the
  Super System Card's extra RAM and the Arcade Card.
- **Saving:** backup RAM (as on a Duo or with a Tennokoe) saved per game,
  and save states in ten slots per game.
- **Playing:** an in-window menu (keyboard, gamepad or mouse) with file
  picker, recent games and save-state slots; remappable keyboard and
  gamepad, 2- or 6-button pads (6-button automatically for the games that
  support it), optional five-player multitap, pause,
  reset, 4× fast-forward, rewind, run-ahead (up to 3 frames, to cut input
  lag), screenshots, fullscreen, and fit,
  integer, 4:3 or square-pixel scaling with sharp, smooth or CRT-style
  (scanlines, RGB mask and glow) filtering, the console's composite colours
  (or plain RGB, or your own `.pal` file), optionally shown as a Japanese
  TV showed them (its phosphors and its bluer white), and an option to
  lift the per-line sprite limit.
- **Debugger:** a second window (F12) with the CPU state, a disassembly
  that follows the program counter, breakpoints, stepping by instruction,
  over calls, by scanline or by frame, a memory view of the CPU's address
  space or VRAM, the VDC registers, the palette, tiles, the sprite table,
  and a frame log of every video register write and interrupt with the
  line and point in the line where it happened.
- **Compatibility:** in a test collection of 676 unique card images (retail
  games, translations, hacks, prototypes and homebrew), 675 show a picture
  (the other is a test cart that is blank by design), and all 9 test discs
  run. See [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md).
- **Tools:** headless runner, instruction tracer with beam position,
  disassembler, VRAM, palette and sprite dumps, audio recorder, save-state
  verifier, the compatibility sweep with contact sheets, and a regression
  check that reports which games look or sound different after a change.
- **Clean-room and BSD licensed:** written from documentation, not from
  other emulators' source. The composite colour table comes from Kitrinx's
  MIT-licensed palette generator; see [THIRD_PARTY.md](THIRD_PARTY.md).

## No game data included

This repository contains no ROMs, BIOS images or other copyrighted game data, and
never will. Supply your own dumps, and your own System Card for CD games. The
`roms/` and `cdroms/` directories and all card and CD image extensions are
git-ignored.

The emulator is written from public hardware documentation
([docs/REFERENCES.md](docs/REFERENCES.md)), not from other emulators' source code.

PC Engine, SuperGrafx, TurboGrafx-16 and CD-ROM² are trademarks of their
respective owners. They are used here only to say what PostHu-SGX
emulates; the project is not affiliated with or endorsed by them.

## Downloads

Ready-built Linux, Windows and macOS versions are on the
[releases page](https://github.com/ooPo/PostHu-SGX/releases), with the
command-line tool and the licence notices of every library they contain.
See [CHANGELOG.md](CHANGELOG.md) for what changed in each release, and
build from source for the latest changes. None of them is signed by a
publisher, so the first start needs a confirmation:

- **Windows** (64-bit): SmartScreen may warn that the program is
  unrecognised. Choose *More info*, then *Run anyway*.
- **macOS** 11 or later, on Apple Silicon or Intel: the app isn't
  notarised by Apple, so the first time you open it macOS refuses. Choose
  *Done*, then open *System Settings > Privacy & Security*, find the
  message about PostHu-SGX near the bottom and choose *Open Anyway*. (On
  macOS 14 and earlier, Control-click the app and choose *Open* instead.)
- **Linux** (64-bit): needs glibc 2.35 or later (Ubuntu 22.04 or newer,
  or the like), a desktop with X11 or Wayland, and ALSA, PulseAudio or
  PipeWire sound.

On Linux, to add PostHu-SGX to your desktop's menu with its icon, copy
the files from the download into place:

```sh
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
cp posthu-sgx posthu-tool ~/.local/bin/
cp io.github.oopo.posthu-sgx.desktop ~/.local/share/applications/
cp posthu-sgx.png ~/.local/share/icons/hicolor/256x256/apps/
```

## Building

Requires Rust 1.89 or later (from [rustup](https://rustup.rs)) and the
SDL3 library:

- **macOS:** `brew install sdl3`
- **Linux:** your distribution's SDL3 development package, e.g.
  `sudo apt install libsdl3-dev` (Debian 13, Ubuntu 25.04 and later) or
  `sudo dnf install SDL3-devel` (Fedora)
- **Without an SDL3 package** (Windows, older Linux): build SDL3 along with
  the app, which needs CMake and a C compiler (on Windows, Visual Studio's
  C++ build tools):
  `cargo build --release --features posthu-sgx/bundled-sdl`. On Linux,
  install the development packages for the sound and display systems you
  use first (ALSA, PulseAudio or PipeWire; X11 or Wayland), or SDL3 is
  built without them. The list CI installs on Ubuntu is in
  [.github/workflows/ci.yml](.github/workflows/ci.yml).

```sh
cargo build --release
cargo test
```

On macOS, `scripts/macos-app.sh <dir>` builds the downloadable
`PostHu-SGX.app` (for Apple Silicon and Intel, SDL3 included), which
needs CMake and both Rust targets:
`rustup target add aarch64-apple-darwin x86_64-apple-darwin`.

The app is `target/release/posthu-sgx`. CI builds and tests it on Linux,
Windows and macOS; day-to-day play testing has been on macOS, and the
release downloads have also been tried on Windows.

`.chd` support uses the BSD-licensed [`chd`](https://crates.io/crates/chd)
crate and its pure-Rust decompressors; build with `--no-default-features` to
leave it out.

## Running

```sh
cargo run --release -p posthu-sgx                      # opens the menu
cargo run --release -p posthu-sgx -- path/to/game.pce  # starts a game
```

Esc opens the menu (on a gamepad: Guide/Home, or click the right stick).
From it you can open a game or pick a recent one, save and load states in
ten slots, reset, take screenshots, and change video, controls and system
settings, including remapping the keyboard and gamepad and choosing your
System Card files. The menu works with the keyboard (arrows, Enter, Esc),
a gamepad (d-pad, South to choose, East to go back) or the mouse. Changes
are saved to the settings file straight away.

<table align="center">
  <tr>
    <td align="center"><img src="docs/images/menu.png" height="300" alt="The PostHu-SGX menu over Bug Hunt"><br><sub>The menu</sub></td>
    <td align="center"><img src="docs/images/debugger.png" height="300" alt="The PostHu-SGX debugger paused in Bug Hunt"><br><sub>The debugger (F12), see <a href="#debugger">below</a></sub></td>
  </tr>
</table>
<p align="center"><sub>Both over <b>Bug Hunt</b> by cabbage (Neo Team)</sub></p>

`.sgx` files run as SuperGrafx, `.cue` and `.chd` files as CD-ROM² games
(see `system_card` below), everything else as PC Engine. To make a `.chd`,
use MAME's `chdman createcd -i game.cue -o game.chd` (Homebrew: `rom-tools`). Files tagged
`(USA)` run as a TurboGrafx-16 (US cards refuse to run on a Japanese console);
untagged files are checked for a region test in their boot code.

Default controls (change them under Controls in the menu):

| Pad | Keyboard | Gamepad |
|---|---|---|
| D-pad | Arrow keys | D-pad or left stick |
| I / II | X / Z | East (B / ○) / South (A / ×) |
| Select | Right Shift or Backspace | Back |
| Run | Enter | Start |
| III / IV / V / VI (6-button pad) | A / S / D / F | West / North / L shoulder / R shoulder |

| Key | Action |
|---|---|
| F5 / F7 | Save / load state in the current slot |
| 0-9 | Choose the state slot |
| P | Pause |
| Tab (hold) | Fast-forward (4×, no sound) |
| R (hold) | Rewind (2×, no sound); gamepad: left trigger |
| F3 | Reset |
| F2 | Screenshot |
| F4 | Signal (composite / RGB / palette file) |
| F6 / F8 / F9 | Scale mode (fit / integer), filter (sharp / smooth / CRT), aspect (4:3 / square pixels) |
| F11 | Fullscreen |
| F12 | Debugger window |
| F1 | Show a short key reminder |
| Esc | Menu |

Drop a file on the window to load it. Quit from the menu, with Cmd+Q, or
by closing the window.

### Debugger

F12 (or Debugger in the menu) opens the debugger in its own window; the game
keeps running until it stops at a breakpoint or you pause it. In the
debugger window:

| Key | Action |
|---|---|
| Space | Run / pause |
| S / O | Step one instruction / step over a subroutine call (JSR, BSR) |
| L / F | Run to the next scanline / to the end of the frame |
| B | Toggle a breakpoint at the code cursor (or click a line's left edge) |
| G | Go to an address (type it in hex, then Enter) in the code or memory pane |
| Tab | Switch between the code and memory panes; arrows and Page Up/Down scroll |
| Home | Code cursor back to the program counter |
| V | Memory view: CPU addresses or VRAM |
| T / P / , . | Tiles, sprite table or frame log; tile palette; tile page |
| [ ] / Q | Frame log: page up / down (with Shift: start / end); quiet (hide colour writes and timer interrupts) |
| 1 / 2 | Which VDC to show (SuperGrafx) |
| F12 | Close (the game runs on) |

The mouse wheel scrolls the pane under the pointer. Keys pressed in the
debugger window don't reach the game.

The frame log lists, for the last frame (or the frame so far while
paused), every VDC register write except VRAM data, VCE and SuperGrafx
priority writes, VDC flags as they are raised, and interrupts taken. Each
row gives the scanline, the master cycles into it, `>n` when the change is
drawn on the next line (it came after the line was sampled; the header
gives that point), the instruction's address and the change. For example,
Gradius's title writes BXR before line 116 is drawn and BYR after it, so
the two land on different lines.

### Settings and saved files

Everything is kept in one data folder (override with `POSTHU_DATA_DIR`):
`~/Library/Application Support/PostHu-SGX` on macOS, `%APPDATA%\PostHu-SGX`
on Windows, `~/.local/share/posthu-sgx` elsewhere (a `supergrafx` folder from
before the rename is moved there on first start). It contains:

- `settings.txt`: scale, aspect, filter, colours (composite / rgb / file,
  with `palette_file`), Japanese TV (`japanese_tv`, with its white in `japanese_tv_white`, 8500 K by default), sprite limit, region (auto / japan / usa),
  multitap, 6-button pads (auto / on / off), backup RAM, Arcade Card, rewind, run-ahead (0-3 frames), the controls, and
  `system_card` (plus optionally `system_card_us`, used for discs tagged
  `(USA)`): the System Card images CD games run with. Use a Super System
  Card (3.0) to play Super CD-ROM² games too. Written with commented
  defaults on first run; the menu updates it in place and keeps your
  comments.
- `recent.txt`: the last ten games opened.
- `saves/`: backup RAM per game (`<game>.brm`), written whenever a game
  changes it and on exit.
- `states/`: save states (`<game>.<slot>.state`). States are tied to the
  exact card image (by CRC) and to the emulator's state format version,
  so a new release may not load states from an older one (the changelog
  says when); backup RAM saves always carry over.
- `screenshots/`.

Backup RAM (as on a Duo or with a Tennokoe) is present by default, so games
that save to it work; turn it off in the settings to emulate a bare console.

### Tools

```sh
cargo run -p posthu-tools -- info game.pce        # what the loader sees
cargo run -p posthu-tools -- scan roms/           # load every image in a folder
cargo run -p posthu-tools -- run game.pce 600     # headless, prints final frame hash
cargo run -p posthu-tools -- trace game.pce 200 600 300:run   # 200 instructions from frame 600
cargo run -p posthu-tools -- vdc game.pce 600     # VDC (and SuperGrafx VPC) registers
cargo run -p posthu-tools -- dis game.pce E000 40 600   # disassemble after 600 frames
cargo run -p posthu-tools -- dump game.pce 600 out/ 300:run   # palette, tiles, sprites, map, SAT
cargo run -p posthu-tools -- statecheck game.pce 2400   # save/load a state, check runs match
cargo run -p posthu-tools -- rewindcheck game.pce 3600  # rewind buffer: cost, and exact stepping back
cargo run --release -p posthu-tools -- bench 1800 a.pce b.sgx ...  # emulation speed, state save+load time
cargo run --release -p posthu-tools -- sweep roms/ reports/sweep   # compatibility sweep (cards and discs)
cargo run --release -p posthu-tools -- regress record|check ...    # regression check, see below
cargo run -p posthu-tools -- wav game.pce 600 out.wav 300:run   # record audio, print levels
cargo run -p posthu-tools -- shot game.pce 600 out.png 300:run   # screenshot, scripted input
cargo run -p posthu-tools -- sheet 900 out.png a.pce b.pce ...   # contact sheet of many games
```

`POSTHU_MULTITAP=1` attaches the multitap in the tools as well.
`POSTHU_COLOURS=composite` (or a `.pal` file) gives the tools' images the
window app's colours; they use plain RGB by default.
`POSTHU_BIOS=path/to/system-card.pce` lets the tools run `.cue`/`.chd` images;
`POSTHU_BIOS_US` optionally names a card for discs tagged `(USA)`.
`POSTHU_STATS=1` makes the window app print its average frame rate on exit.

`bench` needs a release build to mean anything. To see whether a change made
emulation faster or slower, run it with the same games before and after,
with nothing else busy. Expect a few percent of noise between runs.

## Tests

```sh
scripts/fetch-cpu-tests.sh   # once: ~100 MB of 65C02 test vectors into tests/external/
cargo test --release
```

Without the vectors, the CPU vector test is skipped (it prints a note).

The code that reads files people supply (save states, cue sheets, `.chd`
images and card images) also has fuzz targets, which feed it millions of
damaged inputs; see [fuzz/README.md](fuzz/README.md).

### Regression check against a game collection

`regress` runs every unique image in a folder for a minute with the
sweep's scripted presses, and records a hash of the picture and of the
audio every 10 seconds, with the pictures themselves. After a change,
`check` runs them again and lists the images that differ, with the first
checkpoint where the picture or the audio changed, and contact sheets of
the old picture, the new one and the changed pixels. It exits with an
error if anything changed; record again once the changes are understood.

```sh
cargo run --release -p posthu-tools -- regress record roms/ reports/regress/cards
cargo run --release -p posthu-tools -- regress check roms/ reports/regress/cards reports/regress/out
cargo run --release -p posthu-tools -- regress check roms/ reports/regress/cards reports/regress/out galaga "r-type"
```

The last form runs only the images whose path contains one of the words.
Discs need `POSTHU_BIOS` as above. A baseline holds pictures of the games,
so keep it in `reports/` (ignored by git); the whole card collection takes
about 5 minutes and 25 MB.

## Documentation

| File | Contents |
|---|---|
| [docs/PLAN.md](docs/PLAN.md) | Milestones and ground rules |
| [docs/NOTES.md](docs/NOTES.md) | How each part of the hardware is modelled, and the source of each rule: a manual, a game, a calibration or an assumption |
| [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) | Sweep results, visible changes and known issues |
| [docs/REFERENCES.md](docs/REFERENCES.md) | Documentation the emulator is written from (titles only; copies are kept outside git) |
| [fuzz/README.md](fuzz/README.md) | Fuzzing the file readers |

## Layout

| Directory | Purpose |
|---|---|
| `crates/core` | Emulation core. No platform dependencies. |
| `crates/frontend` | SDL3 desktop app (`posthu-sgx`). |
| `crates/tools` | Headless runner and diagnostics (`posthu-tool`). |
| `fuzz` | Fuzz targets (a separate workspace, nightly Rust). |
| `assets` | The app icon (`icon.svg`) and the files made from it by `scripts/make-icons.py`, plus the Linux desktop entry. |
| `scripts` | CPU test vector download, licence notices, the macOS app bundle, icons. |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md): the clean-room rule, what to put
in a bug report, and the checks to run before a pull request.

## License

BSD 3-Clause. See [LICENSE](LICENSE), and [THIRD_PARTY.md](THIRD_PARTY.md)
for the composite colour table (MIT), the Japanese phosphor
chromaticities, and the licences of the libraries PostHu-SGX is built
with.
