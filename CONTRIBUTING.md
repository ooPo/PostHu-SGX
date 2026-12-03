# Contributing to PostHu-SGX

Bug reports, test results from real hardware and pull requests are all
welcome. A few rules keep the project clean and its sources traceable.

## Clean-room

PostHu-SGX is written from hardware documentation and from testing games,
not from other emulators.

- Don't copy, translate or paraphrase code from other emulators, and don't
  read their source while working on the same part of PostHu-SGX.
- Running another emulator to compare what a game does is fine.
- Each hardware rule should say where it comes from: a manual, a hardware
  test, or a game whose behaviour settles it. Record it in
  [docs/NOTES.md](docs/NOTES.md), and add any new document to
  [docs/REFERENCES.md](docs/REFERENCES.md).
- Material from other projects (tables, measurements, code) needs a
  licence compatible with BSD 3-Clause and an entry in
  [THIRD_PARTY.md](THIRD_PARTY.md). Please ask in an issue first.

## No game data

Never include ROMs, BIOS or System Card images, CD images, or screenshots
of commercial games, or save states (they contain parts of the game), in
issues, pull requests or the repository. Name the
game and its region instead. Screenshots of freely distributed homebrew,
or of your own test programs, are fine.

Tests that need real games read them from `$POSTHU_ROM_DIR` and skip when
it is unset; golden data is stored as hashes.

## Reporting a bug

Please give:

- the game's full name and region (e.g. *Gradius (Japan)*), and whether
  it is a card, a SuperGrafx card or a CD;
- for CD games, which System Card you use;
- what happens and what should happen, and where in the game;
- the PostHu-SGX version or commit, and your operating system.

Please don't attach save states either: they hold a copy of the
console's memory, which includes parts of the game. Describe how to reach
the problem instead (e.g. "stage 3, after the first boss").

## Pull requests

Before submitting:

```sh
cargo fmt --all
cargo clippy --all-targets
cargo test --release
```

If you change how files are read (save states, cue sheets, `.chd`
images, card images), fuzzing them for a while is worthwhile: see
`fuzz/README.md`.

If you add or update a dependency, also run `cargo deny check` (install it
with `cargo install --locked cargo-deny`). It checks the new dependency's
licence against the list in `deny.toml`, along with security advisories.

- Keep each pull request to one change, with a commit message that says
  what changed and why.
- Emulation changes should come with a test where one is practical, and
  a note of which games they were checked with. If you have a game
  collection, run the regression check (see the README) before and after.
- The icon is drawn in `assets/icon.svg`; after changing it, run
  `scripts/make-icons.py` (needs `rsvg-convert`, and macOS for the
  `.icns`) and commit the files it makes.
- By contributing, you agree that your contribution is licensed under the
  project's BSD 3-Clause licence.
