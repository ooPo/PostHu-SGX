# Compatibility

Measured with `posthu-tool sweep` (see the README) over a local collection of
1,470 card images, 676 unique by CRC-32: retail PC Engine, TurboGrafx-16 and
SuperGrafx games, translations, hacks, prototypes, homebrew and test carts.
Each image runs for 30 seconds with Run and I pressed periodically.

The sweep catches crashes, runaway CPUs and blank screens; it cannot judge
whether graphics or sound are *correct*. Contact sheets of every image were
reviewed by eye for obvious corruption at milestone 7. Since then,
`posthu-tool regress` (see the README) shows exactly which images look or
sound different after each change, and those were reviewed instead.

## Latest result (milestone 15, December 2026)

| Result | Count |
|---|---|
| Runs, shows a picture | 675 |
| Blank | 1 (expected, see below) |
| Crash / runaway CPU | 0 |

Of the 675, 34 showed an unchanging picture for the last 10 seconds (title
screens, menus and board games waiting for input) and 78 were silent
(almost all homebrew demos without sound). Against the milestone 7 run:
Battle Royale (USA) now starts (timer fix below); Busou Keiji - Cyber Cross
(J) is now silent on its title, because it sets every channel's balance
to 0, which the PSG manual says mutes the channel (it played at -43 dB
before); and Meteor Blaster (PD) lost a -74 dB residue the same way.

## Visible changes from accuracy work since milestone 7

| Image | Change | Cause (see `docs/NOTES.md`) |
|---|---|---|
| Street Fighter II' (J), Victory Run, R-Type | Split screens no longer jump a line or draw a torn row | Lines sampled 240 master cycles after the horizontal blank. |
| Street Fighter II' Champion Edition (J) and translation | Score bar correct instead of garbage digits | `BIT #imm` sets N and V on the HuC6280. |
| Drop Off, Bull Fight, Volfied and two others | Different sound | LFO depth and channel 2 as the PSG manual gives them. |
| Fighting Run (J) | Pilot portraits and robots drawn correctly instead of noise | 4-colour sprites (sprite access width 1). |
| Fantasy Zone, Tricky and others | Frames started with the display off show the sprite backdrop, not half-loaded graphics | VDC burst mode. |
| Galaga '88 / '90 | A few starfield dots (sprites 57-63) not shown | Sprite search limit for a 28-character display; looks right by eye. |
| Juuouki (J) | Left half of a 32-pixel enemy shown where it vanished | Sprite fetch limit keeps the left half of a split sprite. |
| Xevious - Fardraut Saga (J) | Unchanged on purpose | Upper VRAM reads 0, not a mirror; the game relies on it to hide sprites. |

## CD-ROM² discs

`posthu-tool sweep` runs discs too (`.cue` and `.chd`; the same disc in
both formats runs once), with the System Card from `POSTHU_BIOS`
(`POSTHU_BIOS_US` for discs tagged USA) and an Arcade Card:

```sh
POSTHU_BIOS=... POSTHU_BIOS_US=... posthu-tool sweep cdroms reports/cd-sweep 3600
```

Discs get one extra status, **no boot**: under 128 KiB loaded in the whole
run. That is what a System Card refusing the disc, or a game's own "wrong
System Card" / "needs an Arcade Card" screen, looks like (6-47 sectors in
testing, against 200+ for every game that ran). Run with System Card 1.0
and no Arcade Card, the sweep marks exactly the five Super CD-ROM² and
Arcade games as no boot and the four plain CD-ROM² games as ok. With the
right cards all nine run (one minute, 5 seconds for the whole sweep):

| Disc | Result |
|---|---|
| Akumajou Dracula X - Chi no Rondo (J) | Intro |
| Beyond Shadowgate (USA) | Gameplay |
| Bonk III - Bonk's Big Adventure (USA) | Gameplay |
| The Dynastic Hero (USA) | Title (after two fixes, see `docs/NOTES.md`) |
| Garou Densetsu Special (J) | Fights (Arcade Card; after the `$180B` fix) |
| Valis II (J) | Gameplay |
| Valis III (USA) | Cut-scenes and gameplay |
| Ys Book I & II (USA) | Intro; its CD audio matches track 21 of the disc |
| Ys I & II (J) | Gameplay (after the ADPCM read fix) |

## Known issues

| Image | Symptom | Notes |
|---|---|---|
| Color test (PD) | Reported blank | Correct: it fills the screen with one colour. |
| Gradius, Salamander, Coryoon | Not confirmed: raster splits could land a line off | Their split handlers write the two scroll registers far apart, so they may be taken on different lines; no visible fault has been seen. See NOTES.md (Line timing). |
| Power League II (J) | Field perspective may be one line off | Follows the BYR + 1 rule; needs a hardware comparison. |
| Energy (J) | Silent, static title for ~30 s | Correct: the game ignores Run until its attract timer runs out. |

## Fixed during the sweep

| Image | Cause |
|---|---|
| Toy Shop Boys (J) | TSB/TRB must set N and V from memory (used as a test-and-set lock). |
| Hisou Kihei X-SERD (J) and its translation | Vblank must arrive after a raster interrupt set for the same line. |
| Youkai Douchuuki (J) | Reads the pad without the multitap reset; the multitap is now off by default. |
| Final Lap Twin Challenge (hack) | US region lockout; untagged images now detect the region from their boot code. |
| Street Fighter II' (J) and translation | 2.5 MiB bank-switching mapper. |
| Populous (J) | 32 KiB on-card RAM. |
| Momotarou Densetsu II (J), Ten no Koe Bank (J) and other saving games | Backup RAM added (milestone 7). |
| Maniac Pro Wres (J) | RTI must let one instruction run before a pending interrupt (found when backup RAM changed its timing). |
| Battle Royale (USA) | Polls the timer counter with reload 0 until it reads non-zero; a read on the borrow cycle now sees the 7-bit wrap ($7F). No other card or disc changed. |
