# Fuzzing

Fuzz targets for the parts of the core that read files people supply:
each must load or give an error, never crash, hang or run out of memory.

| Target  | Input                         | Then                                      |
|---------|-------------------------------|-------------------------------------------|
| `state` | a save state (after the header) | runs a frame and saves again           |
| `cue`   | a cue sheet, a zero byte, its track files (`a.bin`, `b.bin`) | reads sectors around every track boundary |
| `chd`   | a `.chd` image                | the same                                  |
| `card`  | a model byte, then a card image | runs two frames: CPU, video and sound  |

They need nightly Rust and cargo-fuzz:

```sh
rustup toolchain install nightly --profile minimal
cargo install --locked cargo-fuzz
```

Make the starting inputs, from synthetic data only (a CHD too, if MAME's
`chdman` is installed), then run a target:

```sh
fuzz/make-seeds.sh
cd fuzz
cargo +nightly fuzz run -O state corpus/state -- -max_len=262144
```

On all cores, collecting every failure instead of stopping at the first:

```sh
cargo +nightly fuzz run -O state corpus/state -- -fork=8 \
    -ignore_crashes=1 -ignore_timeouts=1 -ignore_ooms=1 \
    -max_total_time=600 -max_len=262144 -rss_limit_mb=4096 -timeout=10
```

Failures are written to `artifacts/<target>/`; rerun one with
`cargo +nightly fuzz run -O <target> <file>`. When fixing one, add a unit
test for it in the core, since the fuzz inputs themselves are not kept.
`corpus/`, `artifacts/` and the build are ignored by git: never commit
them, as inputs grown from a real game or state would contain its data.

The `state` target fixes the card (8 KiB of NOPs) so that it can supply
the right header; `load_state` checks each part of a loaded state with
`state_ok`, and refuses values the machine could never hold itself.
