# Implementation notes

How the emulator models each part of the hardware, and why. Each table row
says where the rule comes from:

- **Documented:** from a manual or hardware notes listed in
  [REFERENCES.md](REFERENCES.md) (Hudson's chip manuals, Charles
  MacDonald's TurboGrafx-16 and SuperGrafx notes, the Arcade Card notes).
- **Settled by a game:** the game that breaks under any other rule is named.
  Where a document and a game disagree, the game wins and both are recorded.
- **Calibrated:** a value chosen to fit the whole game collection, with
  how it was measured.
- **Assumed:** the most plausible choice, still open.

`posthu-tool regress` (see the README) shows which games look or sound
different after a change; the counts of changed games below come from it
or from the scans that preceded it, over a local collection of 676 card
images and 9 discs.

## HuC6280 CPU

| Area | Current choice | Source and doubts |
|---|---|---|
| Cycle counts | The table in `cpu/execute.rs`, plus +2 for a taken branch, +3 in T mode, +1 in decimal mode and 6 per byte moved by a block transfer | Checked against every table in the HuC6280 software manual: all match. CSH and CSL (3 cycles) have no table in our copy. |
| `ST0/ST1/ST2` cycles | 4 + 1 VDC wait cycle at high speed | The manual's total of 5; the split is assumed. |
| `TMA` with several bits | Reads the lowest selected MPR | Assumed: the manual describes one MPR; hardware may OR them. Rarely used. |
| Unused opcodes | 1-byte, 2-cycle NOPs | Assumed; not verified per opcode. |
| VDC/VCE wait | +1 cycle per access to $0000-$07FF of the I/O page, at high speed only | Documented for high speed; no wait at low speed is assumed. |
| Block transfers | Interrupts are held off for the whole transfer; the timer catches up afterwards | Documented; the timer catch-up is an approximation. |

### Settled by game behaviour

| Behaviour | Evidence |
|---|---|
| CLI, SEI and PLP change the interrupt mask one instruction late (as on a 6502) | Nazo no Mascarade's timer handler does `CLI` then acknowledges the timer; with immediate CLI it re-enters itself forever. |
| RTI also unmasks one instruction late, so a still-pending interrupt is taken only after one instruction of the interrupted code (unlike a 6502) | Maniac Pro Wres re-enters its timer handler, which returns without acknowledging when busy; with immediate RTI the outer handler never advances. |
| TSB and TRB set N and V from the memory operand (before modification), like BIT | Toy Shop Boys uses `LDA #$80 / TSB lock / BMI busy` as a test-and-set lock. |
| `BIT #imm` sets N and V from the operand, like the other BIT modes (the 65C02 sets Z only) | The HuC6280 software manual gives the same flags for every BIT mode. Street Fighter II' Champion Edition (and its translation) showed a garbage score bar (`100000000 YL0050000`) with the 65C02 rule, and the homebrew Crash wrong score digits; 14 cards changed in all. Opcode $89 is left out of the 65C02 vector test. |
| A timer read sees a decrement that happened earlier in the same instruction; a read on the borrow cycle itself returns $7F (the 7-bit wrap) rather than the reload value | Battle Royale waits with reload 0 for `$0C00` to read non-zero. The HuC6280 manual (section 2.7) warns that a read during counting "can become invalid" and should be done twice. |

## Video (VDC / VCE)

| Area | Current choice | Source and doubts |
|---|---|---|
| Japanese TV colours | The menu's Display item (monitor / Japanese TV); off by default. On, each colour goes to linear light, through the Japanese P22 phosphors (red 0.625, 0.350; green 0.280, 0.605; blue 0.152, 0.062, from ARIB TR-B9) with the TV's white at D65, then per-channel gains move white to the CIE daylight colour at the temperature in `japanese_tv_white` (6500-9300 K, 8500 by default; the menu only turns it on or off), the largest gain 1; out-of-range colours are clipped | Japanese sets were sold at 9300 K (+27 MPCD) and games were drawn on them; Dogway's grade shader and the RetroRGB "Colour Malarkey" article (see REFERENCES) both show the result cooler than D65, and grade defaults to 8500 K as closer to how sets measured. A first version used the full 9300 K + 27 MPCD white (x 0.281, y 0.311) with sRGB phosphors: far too blue and dark. A second adapted the eye fully to the TV's white (Bradford), which cancels the temperature almost entirely. Daylight whites are used instead of 9300 K + 27 MPCD, which is greener. Not modelled: CRT gamma, gamut compression. |
| Line timing | A line starts at the raster interrupt point (end of the previous line's display). The horizontal blank ends (HDE+1 + HSW+1 + HDS+1) × 8 dots later: vertical blank (VD), SATB DMA and the sprite scan (overflow and sprite 0 collision flags) happen there. The line's registers are sampled and the line drawn 240 master cycles after that (`LINE_SAMPLE_DELAY`) | Whole line drawn at once with the registers at that moment. That matches the chip for scrolling: the HuC6270 manual says a BXR or BYR change "will become valid with the next scanning line", so the VDC itself takes them once per line; only the point at which it does is unknown. The 240 is calibrated, not documented (pcetech, the HuC6270 manual and the Hudson tech notes give no position within the line). Raster handlers write BYR and BXR as a pair a few dozen cycles apart, and the pair should land on the same line: Street Fighter II' writes BYR about 340 master cycles after its interrupt and BXR 60 later, so with the line sampled at the end of the blank it drew a torn row under the HUD, and the split jumped a line when the handler started late. Over the whole card collection 240 splits the fewest pairs (25 games at 1% or more of their pairs, against 68 with no delay; none at 10 MHz, including uprough's hardware-tested demos). Above about 245 the English translation of Street Fighter II' splits its pairs; above about 356 Gradius's title text moves up a line. A fixed time fits all three dot clocks better than a fixed number of dots. Konami's Gradius, Salamander and Coryoon write their pairs so far apart that no single point keeps them together (Gradius's title: BXR 471 and BYR 687 master cycles after its raster interrupt, which the debugger's frame log shows). Checked with the frame log over the card collection (December 2026): separate points for BXR and BYR help little (45 games with 1% or more of their pairs on different lines, 32 at best; counted per interrupt handler, so not comparable with the figures above). Only taking both at the very start of the line keeps nearly all pairs together (about 15 games), but that needs the raster interrupt one line earlier than pcetech measured, and Hudson's split-screen example in the HuC62 tech notes already comes out right with the current timing. In Gradius's title the BXR written is the value already there, so nothing visibly changes. |
| Vertical window | Display starts VSW+1 + VDS+2 lines after sync; output shows lines 20-259 | Fits the usual settings (VSW=2, VDS=15). Games that start higher are cropped. |
| Horizontal position | The frame is a fixed 1024-master-cycle window (256 / 341 / 512 dots). Each line's picture starts (HDS+1) × 8 + 16 dots after a fixed reference; HSW does not move it, since the VCE generates sync | Calibrated on the library, not on hardware: 402 of 417 commercial cards centre their picture at the same place at 5 and 7 MHz under this rule, and the rest within 8 dots. Counting HSW as well scattered them (Strip Fighter II, with HSW 16, would shift 112 pixels). The 16-dot delay is the one value that lines up the 5 and 7 MHz settings. 10 MHz has its own delay (-32 master cycles instead of +32): no commercial card uses that clock, and the 5/7 MHz pattern put every 10 MHz program 32 dots right of centre, but Chris Covell's demos and the 240p Test Suite (both HDS 11 with 512 dots) and Touko's SuperGrafx programs (HDS 10) agree on the setting, so HDS 11 is taken as centred. Read per line, so mid-frame HDS changes move the lines below. HDS 3 at 5 MHz (the HuC / MagicKit library default, 32 homebrew titles) shows 8 dots right of the commercial HDS 2, as its registers say. |
| VRAM-to-VRAM DMA | Runs at once, but one started during the active display (outside burst mode) waits for the vertical blank | The HuC6270 manual allows it only in the vertical blank or burst mode, and says a transfer still running when the display starts is cancelled without DV; it gives no transfer rate, so the cancel is not modelled (pcetech guesses halt-and-resume instead). Only Legendary Axe II and Ankoku Densetsu (16 words) start one during a live display in the collection; Takeda Shingen and World Class Baseball start theirs with both layers off. |
| SATB DMA | Copied at the start of vertical blank; DS raised 4 lines later | Exact duration unverified. |
| Sprite limit | Per line, the VDC searches 64 table entries, or 2 × width + 1 when the display is under 32 characters wide (2 × width with SM 2-3); it fetches 2 × (blank − 2) cells, where blank = HDE + HSW + HDS + 3 characters, (blank − 2) with SM 2 and half that with SM 3, at most 16. Overflow is raised when the fetch limit is passed; a 32-wide sprite with one cell left keeps its left half. The frontend can lift both limits (`sprite_limit = false`); flags still happen as usual | Table from the HuC6270 manual (restrictions on sprite display); the left-half rule from pcetech. Of the 426 games scanned, Galaga '88 and '90 (28 characters wide) lose a few starfield dots made of sprites 57-63 (the result looks right by eye); Yo, Bro, Beyond Shadowgate and R-Type have lines past their fetch limit; Juuouki now shows the left half of a 32-wide enemy it lost before. Not checked against hardware. |
| Burst mode | If background and sprites are both off when a frame begins, the whole frame shows sprite colour 0 ($100), even if they are turned on during it; turning them off mid-frame shows background colour 0 | HuC6270 manual (burst mode) and pcetech; whether the state is latched at the start of the frame or of the display is pcetech's open question (we take the frame). Every game passes through it while loading; Fantasy Zone no longer shows a half-loaded frame, and Tricky's blank frames take the sprite colour. With a SuperGrafx, a VDC in burst mode passes transparent pixels to the VPC. |
| Colours | Three tables (`colours.rs`): even RGB (each 3-bit level × 255/7, the core's default and what the tools use), composite (Kitrinx's generator output: the stock console's composite encoder is a non-linear lookup table, not an encoding of the RGB), or a user `.pal` file | Grayscale (VCE control bit 7) in composite uses the generator's conversion with the colour-difference signals at zero: assumed to be what turning the colour off does on the encoder; unverified. RGB and `.pal` grayscale use Rec. 601 luma. |
| Upper VRAM ($8000-$FFFF) | Reads 0, writes ignored | pcetech says reads mirror the lower 32K words, sometimes corrupted. Scanning the collection, about 30 games read up there (background, sprite patterns, SATB and VRAM DMA sources, CPU reads), but with mirroring only three final frames changed (Xevious and both Victory Run releases): Xevious - Fardraut Saga, which sets SATB to $8000 on its story screens to hide all sprites, then shows the map at $0000 as garbage sprites; and Victory Run, whose junk bottom road row gains more stray pixels. Reading 0 (or $FFFF) keeps every sprite off-screen, so 0 stays. |
| Access widths (MWR bits 0-3) | Take effect at the start of the vertical blank. Sprite width 1 (bits 2-3 = 01) fetches two planes, chosen by bit 0 of the sprite's pattern word, giving 4-colour sprites. The 4-colour background (VRAM width 3) and CG mode (bit 7) are not implemented | From the HuC6270 manual. Fighting Run uses the 2-plane sprites for most of the game: its pilot portraits and robots were noise before. Over the 426 games scanned, no game uses VRAM width 3 or CG mode; only Ys I & II and Fighting Run change these bits during the display. |

### Settled by game behaviour

| Behaviour | Evidence |
|---|---|
| The background row counter advances when each line's display starts, so a BYR write before that point (e.g. in a raster handler during horizontal blank) shows as row BYR + 1 on that line | R-Type's status-bar split draws a stray HUD line otherwise. Power League II's perspective field changes with it; not yet compared to hardware. |
| Status flags are only set when their interrupt is enabled | Son Son II's vblank handler tests RR first with raster interrupts off; a stale RR sends it down the wrong path and the game never starts. |
| SATB DMA completion is a separate, later interrupt from vblank | Kore ga Pro Yakyuu '90 waits for a DS-only interrupt; when DS arrived with VD it never left its first state. |
| Vblank (VD) is raised at the end of horizontal blank, after the raster compare point of the same line | Hisou Kihei X-SERD sets RCR to the line after the display and tests RR first; if both arrive together it skips its vblank work. |

## SuperGrafx (VPC)

| Area | Current choice | Source and doubts |
|---|---|---|
| Region registers | $08: bits 0-3 inside both windows, 4-7 window 2 only; $09: bits 0-3 window 1 only, 4-7 outside both | Consistent with the games: Ghouls 'n Ghosts covers the screen with window 2 and shows both VDCs in "window 2 only". |
| Priority modes | Each VDC resolves its own priority and passes one pixel plus a sprite flag; VDC1's pixel wins unless transparent, except mode 1 (a VDC2 sprite beats a VDC1 background pixel) and mode 2 (a VDC2 background pixel beats a VDC1 sprite, cutting the sprite's shape out of VDC1's background). Mode 3 acts as 0 | The single-pixel model is from sgxtech (Charles MacDonald, tested on a SuperGrafx), which gives modes 1 and 2 the other way round; under its numbering 1941, Aldynes, Darius Plus and Madou King Granzort (all mode 1) lose their player sprites, so we keep the game-checked numbering. The change from a six-layer order left all seven games' screenshots identical. Mode 2 is used by none of them. |
| Windows | Both start at the left edge; a pixel is inside when x + 64 < width | The 64 offset is from documentation; no game seen yet uses a partial window. |
| Line width | VDC1's display width; VDC2's output is cut or padded to match | The two VDCs are normally programmed identically. |
| Power-on VPC | Both VDCs shown, mode 0, no windows | Undefined on hardware; all games set it. |
| $0E (ST target) | Reads back its value | Flappy Bird SGX saves and restores it in its interrupt handler. |

## CD-ROM²

The drive protocol follows what the System Card BIOS does: selection by a
write to $1800; phases read from `$1800 & $F8` ($D0 command, $C8 data in,
$D8 status, $F8 message, $00 bus free); ACK on bit 7 of $1802, with REQ
dropping while ACK is high; $1808 reads a data byte and acknowledges it.
The BIOS reads a sector's 2048 bytes from $1808 without checking REQ, so a
whole sector is made available at once.

### Settled by game or BIOS behaviour

| Behaviour | Evidence |
|---|---|
| ADPCM RAM is played low nibble first | Valis II's sample data decodes to a smooth waveform that way in all 16 busy 4 KiB blocks, and to noise the other way. |
| The ADPCM read pointer is held at the latched address while $180D bit 3 is set; reads then reload the buffer without advancing | The BIOS's `AD_READ` makes one dummy read with bit 3 set and one after clearing it. Without the hold, Ys I & II (J), which keeps graphics in ADPCM RAM, loads every byte one place late. |
| $180C bit 2 is a momentary write-busy flag, not "DMA enabled" | `AD_TRANS` waits for it to clear while the DMA is still on. |
| The Super System Card answers $AA $55 $03 at $18C5-$18C7; the US card returns them bit-reversed ($55 $AA $C0) | The US BIOS compares against the reversed values and hard-codes version 3. The Dynastic Hero refuses to start otherwise. |
| `$D9` (audio end) mode 2 returns its status at once | The BIOS does not wait for it and flushes it when it next finds the drive busy; holding it back hangs The Dynastic Hero. |

### CHD images

Read with the `chd` crate (feature `chd`, on by default). Tracks come from
the `CHT2`/`CHTR` metadata: `FRAMES` frames are stored per track, starting on
a multiple of 4 within the file; a `PGTYPE` beginning with `V` means the
pregap is among them, otherwise the pregap plays as silence. Audio is stored
big-endian and swapped on reading. The local-disc test checks that each CHD
in `cdroms/` gives the same track table and the same bytes as its cue sheet.

Damaged files: the crate (0.4.0) can divide by zero on old headers,
index out of bounds while decoding, and size allocations and work from
the header (found by fuzzing). So the header is checked first (no more
than a 99-minute CD; hunks a whole number of CD frames, at most
1 MiB), and panics inside the crate are caught and reported as damaged
data.

### Drive and audio

| Area | Current choice | Source and doubts |
|---|---|---|
| Seek time | 20 ms plus up to 0.5 s in proportion to the distance; then 1/75 s per sector | Real drives vary; no game seen depends on it yet. |
| `$D8` byte 1 bit 0 | Play at once; clear = seek and pause | From documentation. |
| `$D9` modes | 0 stop, 1 repeat, 2 and 3 play once | Mode 2 may also signal the end on hardware. |
| Sub-channel Q status | 0 playing, 2 paused, 3 stopped | From documentation. |
| ADPCM half / end | Half ($1803 bit 2) while the remaining length is below $8000; end ($180C bit 0, $1803 bit 3) when it reaches 0, stopping if $180D bit 6 | The Hu7 BIOS manual's AD_STAT reports "more / less than a half buffer of data left" (half of the 64 KiB buffer, not of the sample), and the System Card's AD_STAT reads exactly $180C bit 0 (stopped), $1803 bit 2 (half) and $180C bit 3 or $180D bit 5 (busy); pcetech's "$180C bit 1 = halted" does not match that code. AD_PLAY always writes $60 (play, stop at the end) and keeps its repeat mode in RAM, so repeating is the BIOS's job. Beyond Shadowgate, Garou Densetsu Special and both Ys I & II discs play samples that start, run their full length and end. |
| Fader ($180F) | Bit 3 starts a fade (bit 2: 2.5 s, else 6 s) of CD audio, or of ADPCM with bit 1 | Durations and values $08/$0A/$0C/$0E from the Hu7 BIOS manual (CD_FADE). pcetech measured the CD audio fades on hardware as about 8 s and 2 s. |
| Mix levels | CD audio and ADPCM at half scale beside the PSG | By ear on real hardware; not measured. |
| Errors | Reading past the disc gives status $02 | Sense data is all zero. |
| `$180B` | Reads 0 again once an ADPCM DMA transfer ends | Garou Densetsu Special polls bit 0; the BIOS clears it itself. |
| Not emulated | Games Express cards | |

### Arcade Card

2 MiB through four ports at $1A00-$1A3F (also banks $40-$43), a 32-bit
shift/rotate register at $1AE0-$1AE5, and ID $10/$51 at $1AFE/$1AFF;
register layout in `arcade.rs`. Attached for CD games by default (setting
`arcade_card`, `POSTHU_ARCADE=0` in the tools to leave it out). Its 2 MiB
is only allocated when a game first writes to it, so the many CD games
that never use the card don't carry it in every save state.

| Area | Current choice | Source and doubts |
|---|---|---|
| Base wrap | Base is 24 bits, addresses masked to 21 | Upper base bits may not be stored. |
| Shift amounts | Low nibble as a signed amount: 1-7 shift left, 8-15 right by 16 − n; the high nibble is kept and reads back | From AC_Regs_WIP; Garou Densetsu Special uses it. |
| Offset add modes | Register A always adds the offset to the base; control bits 5-6 also add it when the offset's low (1) or high (2) byte is written; 3 adds nothing on those writes | Register A and modes 1/2 as in the AC_Regs_WIP notes (author not named in our copy). That document tentatively has mode 3 add on both bytes, but Garou Densetsu Special sets mode 3, adds through register A and then clears the offset high byte first; with "both" the extra add breaks its graphics and the fight never loads. |
| Signed values | Control bit 3 sign-extends the offset and bit 2 the increment when either is added to the 24-bit base | From AC_Regs_WIP; the increment's sign was ignored before. |
| `$1AEC-$1AED` | Read 0 | From AC_Regs_WIP. |

## Audio (PSG)

| Area | Current choice | Source and doubts |
|---|---|---|
| Volume curve | 1.5 dB per channel-volume step, 3 dB per main/balance step. Silent when the main, channel or balance volume is 0, or when (F − main) + (F − top four bits of the channel volume) + (F − balance) reaches 15 (45 dB) | The silence rule and step sizes are from the HuC6280 PSG manual (2.3, Amplitude Level Control); its "about" 1.5/3 dB steps are taken as exact. |
| Noise | 15-bit LFSR; period (31 − freq) × 64 PSG clocks (32 at freq 31) | The rate is the PSG manual's (master / (2 × 32 × 2 × NF), NF the complement of the frequency); frequency 31 is undefined there. The polynomial is not documented. |
| LFO | Runs while LFO control bits 0-1 are non-zero, bit 7 is clear and channels 1 and 2 are both on. Channel 2 steps at its period × LFO frequency (0 = 256); its centred value ($10-$1F → 0 to 15, $00-$0F → −16 to −1), shifted left 0, 2 or 4 bits for control 1-3, is added to channel 1's period. Channel 2 still sounds at its own volume | All from the PSG manual (2.1.9, 2.1.10, 2.2.2). Before, the shifts were 0/4/8 and channel 2 was muted; changing them altered the audio of Drop Off, Bull Fight, Drop Rock Hora Hora, Thunder Blade and Volfied. LFO frequency 0 is undefined in the manual. |
| Waveform writes | Accepted whenever DDA is off, even while the channel plays | The PSG manual describes writing with the channel off ("data can now be written"), which suggests writes are ignored while it plays. Ignoring them changes the audio of 33 cards; Champions Forever Boxing writes waveforms while playing 937,000 times a minute, and Fire Pro Wrestling - Combination Tag's intro loses an instrument (8-12 dB quieter). Kept until it can be judged by ear or on hardware. |
| Write-pointer reset | Writing $0804 with DDA on (and the channel off) | PSG manual 2.1.5: DDA set resets the waveform address counter ("reset counter mode"). |
| Output | Each channel centred on 0 (silent when off); box-filtered to 48 kHz, DC-blocked, mix gain 1/3 with clamp | Real output is unipolar with an analogue filter; switching channels on/off can click slightly differently. |
| Timing | Synthesis catches up on each register write, so writes take effect at instruction granularity | Sub-instruction timing is not modelled (inaudible). |

## Input

- A single pad by default; the `multitap` setting (`POSTHU_MULTITAP=1` in
  the tools) attaches a five-player multitap. Early games read the pad without pulsing CLR, which
  walks a multitap one port per frame; Youkai Douchuuki then reads past the
  fifth port and resets.
- Past the fifth pad the multitap returns 0 on the data lines (assumed).
- 6-button pad (setting `six_button`, `POSTHU_SIX_BUTTON=1`): each rising
  edge of CLR toggles between the normal state and one where the directions
  read low and the buttons read III-VI. Chris Covell's PadTest identifies it
  as an Avenue Pad 6 and shows all six buttons, and Street Fighter II'
  uses III-VI in a fight (with the nibbles swapped it hangs on its title
  screen, so the mapping is settled). 2-button games misread the extra
  state: one that reads the pad once a frame sees held buttons only every
  other frame. So the default, `auto` (`POSTHU_SIX_BUTTON=auto` in the
  tools), attaches the pad only for games on a list of titles that
  support it (`joypad::six_button_game`). Telling them apart by how they
  read the pad was tried on the whole card collection and failed: Street
  Fighter II', Strip Fighter II and HuC-built games all read twice a
  frame, back to back, but the HuC games break with the pad (they use one
  of the two reads), Falcon double-reads every frame to filter glitches,
  and Garou Densetsu Special's two reads are as close together as other
  games' glitch filters. With `auto`, only the Street Fighter II' and Strip
  Fighter II images behave differently from a 2-button pad.

## Cards

- Region: the `region` setting (auto / japan / usa) can force it. On auto,
  a `(USA)`/`(U)` or `(Japan)`/`(J)` file name tag wins; otherwise the boot
  bank is scanned for the region check (`LDA $1000 / AND #$40` then `BEQ`
  = US card, `BNE` = Japanese card); default Japan. US cards lock out on a
  Japanese console.
- Street Fighter II' (2.5 MiB): writes to $1FF0-$1FF3 of bank 0 select the
  512 KiB page at $40-$7F.
- Populous (by CRC): 32 KiB RAM at banks $40-$43.
- Backup RAM: 2 KiB at bank $F7, present by default. Locked at power-on;
  writing bit 7 to $1807 unlocks it, reading $1803 locks it. A new one is
  formatted (`HUBM`, end $8800, next free $8010). The rest of the CD
  interface ($1800-$1BFF) reads $FF.
- Arcade Card: see the CD section.

## Save states

`SGXS`, format version (u32), card CRC-32 (u32), then the machine
serialised with serde in the emulator's own encoding (`state_codec.rs`):
fixed-width little-endian fields in order, `u64` lengths, `u32` enum
variants. That is the layout bincode 1 writes by default, which the
emulator used until it was declared unmaintained. Large buffers (RAM,
VRAM) are copied whole rather than item by item, with the same bytes.

Rewind keeps each older state as its XOR with the next, so fields should
stay where they are from one state to the next. Fixed widths see to that,
and anything whose length changes between frames goes at the very end:
since version 5, the CD unit's command, data, audio sector and mixed
audio buffers follow the rest of the machine. Before, they sat in the
middle and moved everything after them, so nearly every CD state was
kept whole and the rewind budget held about 2 seconds of a CD game
instead of minutes. Rewind also handles states of different lengths: the
shared part is XORed and the older state's extra bytes kept as they are.

The card ROM, the frame's pixels and scratch buffers are not stored;
derived tables (RGB palette, volume table, bank map) are rebuilt on load.
Bump `STATE_VERSION` in `system.rs` whenever a saved struct changes:
fields are stored by position without names, so `#[serde(default)]`
cannot keep older states loadable, and a state from another layout must
be refused rather than misread (now version 5). Everything that affects
what the machine does next must be in the state, buffers included: until
version 4 the CD audio sector being played was left out, so a restored
state skipped the rest of it. Run-ahead (below) restores a state every
frame and would have skipped CD music constantly. `posthu-tool
statecheck` verifies that a restored machine runs identically to the
original, and `posthu-tool rewindcheck` that rewind steps back exactly
and what it costs.

A loaded state is checked before it is used: each part has a `state_ok`
that refuses values the machine could never hold (a frame of the wrong
size, an index past its table, RAM of the wrong length, a SuperGrafx
state for a PC Engine, more sound still to make than a frame produces).
Fuzzing found that such values crashed the emulator or ran it out of
memory. Every card and disc in the regression collections passed the
check after every instruction of a minute's play, so it should
refuse no state a game can produce.

### Run-ahead

`System::run_frame_ahead` runs the frame, saves the state, runs up to 3
more frames with the same buttons, and restores the state, keeping the last
frame's picture and the first frame's sound. Afterwards the machine is
byte-for-byte where plain running leaves it, sound included (checked on
cards, SuperGrafx and every test disc). The frontend leaves it out while
fast-forwarding, rewinding or with the debugger open. Cost: with 2 frames
of run-ahead, each frame shown takes three frames of emulation plus a
save and a load (12-30 µs, or 0.3 ms for a game using the Arcade Card),
so about 400 fps against 1,000-1,400 without it (worked out from
`posthu-tool bench`).

### Rewind

Every second frame the app records a save state into a 64 MiB buffer
(`posthu_core::rewind`). Only the newest state is whole; each older one is
the XOR with the state after it, with runs of zeros squeezed out, so
stepping back is one decode and the oldest entries drop off the front.
Holding rewind loads one older state per displayed frame and runs a frame
to show it (2× speed, silent). Measured with `posthu-tool rewindcheck`
over a minute of play: cards ~0.5 KB per entry (over an hour fits), CD
games 1-2.5 KB (a quarter to half an hour); recording costs 0.03 ms per
frame for a card, 0.2 ms for a CD game and 1.1 ms for one using the
Arcade Card. Each older state is compared with the next in 64-byte
blocks, so long unchanged stretches (most of RAM) cost little.

## Known game issues

See also [COMPATIBILITY.md](COMPATIBILITY.md).

| Game | Symptom | Notes |
|---|---|---|
| Power League II (J) | Field perspective shifted by one line compared with milestone 2 | Follows the BYR + 1 rule above; needs a hardware comparison. |
| Gradius, Salamander, Coryoon | Not confirmed: raster splits could land a line off | Their split handlers write BYR and BXR far apart, so the two may be taken on different lines (see Line timing); no visible fault has been seen. Drawing mid-line changes would not help, as the chip takes scroll changes once per line. Needs a hardware comparison. |

## Test vectors

`cpu::vector_tests` runs 204 opcodes × 1000 SingleStepTests Rockwell 65C02
vectors; all pass. Excluded: the HuC6280-only opcodes, BRK (different
vector), opcodes that are unused on the HuC6280, and those whose flags
differ on it (TSB, TRB, `BIT #imm`). P bits 4 and 5 are not
compared (B is not a real bit; bit 5 is T on the HuC6280).
