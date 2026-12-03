# Changelog

## 0.2.0 (2026-12-03)

Faster emulation, much longer rewind in CD games, sturdier file loading,
and an icon. Downloads are for 64-bit Linux and Windows; on macOS, build
from source (see the README).

**Save states from 0.1.0 no longer load** (the format changed to fix
rewind). In-game saves in backup RAM (`.brm` files) are not affected.

- **Rewind in CD games** now goes back about a quarter of an hour. It
  used to reach only a couple of seconds back.
- **Faster:** emulation is 25-47% faster, and save states, run-ahead and
  rewind cost a fraction of what they did.
- **Damaged files:** a damaged save state or `.chd` image is refused with
  a message instead of crashing or hanging the emulator.
- **An icon:** for the Windows `.exe`, the window, and on Linux a
  desktop menu entry (see the README for where to copy it).
- **macOS:** `scripts/macos-app.sh` builds a Mac app, with the icon, for
  Apple Silicon and Intel (macOS 11 or later). There is no macOS download
  yet.
- **posthu-tool bench** measures emulation speed and the cost of a save
  state, for checking that a change made things faster.

### First launch

- **Windows:** the program isn't signed, so SmartScreen may warn that it
  is unrecognised. Choose *More info*, then *Run anyway*.
- **Linux:** needs glibc 2.35 or later (Ubuntu 22.04 or newer), a
  desktop with X11 or Wayland, and ALSA, PulseAudio or PipeWire sound.
- Settings, saves and screenshots stay where 0.1.0 put them.

## 0.1.0 (2026-12-02)

The first release of PostHu-SGX, a PC Engine, TurboGrafx-16, SuperGrafx
and CD-ROM² emulator.

Downloads are for 64-bit Linux and Windows. On macOS, build from source
(see the README). No games or System Card images are included: bring
your own.

### What it does

- **Consoles:** PC Engine, TurboGrafx-16 and SuperGrafx, with the
  SuperGrafx's second video chip and priority mixer.
- **Cards:** all HuCard sizes, the Street Fighter II' mapper and
  Populous's on-card RAM. In a test collection of 676 card images, 675
  show a picture (the other is blank by design).
- **CD-ROM² and Super CD-ROM²:** `.cue`/`.bin` and `.chd` images with your
  own System Card, including CD audio, ADPCM and the Arcade Card. All 9
  test discs run.
- **Playing:** menu with recent games and ten save-state slots per game,
  backup RAM, remappable keyboard and gamepad, 6-button pads, multitap,
  fast-forward, rewind, run-ahead (up to 3 frames), screenshots, and
  fullscreen.
- **Picture:** sharp, smooth or CRT filter; the console's composite colours,
  plain RGB or your own palette file; optional Japanese TV colours.
- **Debugger:** a second window (F12) with disassembly, breakpoints,
  stepping, memory, VRAM, palette, tiles, sprites and a frame log of video
  register writes and interrupts.
- **posthu-tool:** a command-line runner and diagnostics, including the
  compatibility sweep and regression check.

### Known issues

- Gradius, Salamander and Coryoon: raster splits might land a line off
  (not seen; needs a hardware comparison).
- Power League II: the field perspective may be one line off.
- Only 9 CD games have been tested so far. Reports of CD games that fail
  are especially welcome.

See [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) for the full results.

### First launch

- **Windows:** the program isn't signed, so SmartScreen may warn that it
  is unrecognised. Choose *More info*, then *Run anyway*.
- **Linux:** the app needs a desktop with X11 or Wayland and works with
  ALSA, PulseAudio or PipeWire sound. It was built on Ubuntu 22.04 and
  needs a system at least that new (glibc 2.35).
- Settings, saves and screenshots go in `%APPDATA%\PostHu-SGX` on Windows
  and `~/.local/share/posthu-sgx` on Linux.
