# Plan

## Ground rules

- **Clean-room.** Implement from hardware documentation. Other emulators may be
  run to compare behaviour, but their source is never copied or translated.
- **No copyrighted data in git.** No ROMs, BIOS, CD images or screenshots of
  commercial games. Tests that need real games read them from `$POSTHU_ROM_DIR`
  and skip when it is unset. Golden data is stored as hashes.
- **External test suites** are downloaded into `tests/external/` (git-ignored),
  never vendored.
- **One bus owns all chips.** The CPU borrows the `Bus` mutably per access; no
  shared references between components.

## Milestones

0. **Scaffold** ✅ Cargo workspace, license (now BSD 3-Clause), card loader (copier-header
   strip, `.sgx` detection), SDL3 window with test pattern, `posthu-tool`.
1. **HuC6280 CPU** ✅ All opcodes, MPR banking, timer, IRQ controller,
   speed switch, block transfers, `T` flag, `ST0/1/2`. Disassembler and trace
   log. Validate against the 65C02 single-step tests plus our own tests for the
   HuC6280-only instructions. Open questions: `docs/NOTES.md`.
2. **Video (PC Engine)** ✅ One HuC6270 VDC + HuC6260 VCE, scanline renderer,
   vblank/RCR interrupts, VRAM–VRAM and SATB DMA. Targets: 240p Test Suite,
   Color test, simple games boot. Also added: a basic joypad, region
   selection, `posthu-tool shot`/`sheet`. Approximations: `docs/NOTES.md`.
3. **Timing and input** ✅ VDC/VCE wait cycles, line timing from the VDC's
   horizontal registers, interrupt-mask latency, multitap. PadTest passes;
   four games fixed by hardware-behaviour corrections (see `docs/NOTES.md`).
4. **Audio** ✅ PSG (6 wavetable channels, DDA, noise, LFO, stereo
   volume), box-filtered to 48 kHz; SDL3 playback paces emulation.
   `posthu-tool wav` records audio with level statistics.
5. **SuperGrafx** ✅ Second VDC, HuC6202 VPC priority modes and windows,
   ST0/1/2 routing, 32 KiB RAM. All 7 retail titles reach gameplay with both
   layers; homebrew demos run.
6. **Compatibility sweep** ✅ `posthu-tool sweep` runs every unique image with
   scripted input, classifies crash / runaway / blank / static / silent, and
   writes a report and contact sheets to `reports/` (git-ignored). Street
   Fighter II' mapper and Populous RAM added; 674 of 676 images run. See
   `docs/COMPATIBILITY.md`.
7. **Polish** ✅ Backup RAM (bank $F7, saved per game), save states with
   slots, settings file, hotkeys (pause, reset, fast-forward, screenshot,
   fullscreen), gamepad support, scaling/aspect/filter options. Debug views
   via `posthu-tool dump` (palette, VRAM tiles and sprite patterns, BG map, SAT).
8. **CD-ROM²** ✅ CD images (cue/bin), the CD interface and drive, CD audio,
   ADPCM, 64 KiB CD RAM, Super System Card RAM; System Card 1.0-3.0 (user
   supplied). 8 of 9 test discs run; the ninth needed the Arcade Card.
9. **CHD images** ✅ through the `chd` crate; byte-identical to the cue
   versions of the test discs.
10. **Arcade Card and 6-button pad** ✅ All 9 test discs run; PadTest
    recognises the Avenue Pad 6.
11. **App usability** ✅ In-window menu (keyboard, gamepad, mouse) with
    native file picker, recent games, state slots with ages, video,
    control and system settings saved back into `settings.txt`; key and
    gamepad remapping; on-screen messages; starts without a game.
12. **Rewind and TV filter** ✅ Hold R (or the left trigger) to rewind
    through about a minute or more of play, exact to the byte; a TV
    filter with scanlines (even at any scale), RGB mask and glow.
13. **CD sweep** ✅ The sweep runs `.cue`/`.chd` discs too (deduplicated
    across formats), System Card by region, and reports discs that never
    boot past a warning screen.
14. **Debugger** ✅ A second window with CPU, code, memory and video state,
    breakpoints and stepping by instruction, call, line or frame.
15. **Regression check** ✅ `posthu-tool regress record/check`: picture
    and audio hashes every 10 seconds over a whole collection, with old,
    new and difference contact sheets for what changed. Baselines stay out
    of git.
16. **Code health** ✅ The desktop app's 1,480-line `main.rs` split into
    `app` (state, actions, events, and running and drawing a frame),
    `session`, `audio` and `video`.
17. **Frame log** ✅ The debugger lists each frame's video register
    writes, VDC flags and interrupts with the line, the point in the line,
    and the line each change is drawn on.
18. **Run-ahead** ✅ Up to 3 frames, off by default; the machine state
    stays exactly as without it.
19. **Public release** ✅ CI on Linux, Windows and macOS (formatting,
    Clippy, tests with the CPU vectors cached and pinned, `cargo deny`).
    A tag builds the Linux and Windows downloads (0.1.0, 2026-12-02);
    `scripts/macos-app.sh` builds a universal macOS app, not yet in the
    release workflow as GitHub's macOS runners time out. The app has an
    icon on every system.
20. **Speed and robustness** ✅ Backgrounds drawn a tile at a time
    (25-47% faster); the emulator's own save-state encoding in place of
    bincode, with large buffers copied whole; CD rewind fixed (state
    version 5); fuzz targets for save states, cue sheets, CHD images and
    cards, with loaded states checked for values the machine could never
    hold and damaged CHDs refused.
21. **Next:** try the Linux download on a desktop; hardware test programs
    for the open timing questions; accuracy follow-ups as games turn them
    up (more CD coverage). Mid-line register changes are not planned: the
    HuC6270 manual says the chip takes scroll changes once per line (see
    NOTES.md). A browser build is not planned.
