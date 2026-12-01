# Implementation notes

## HuC6280: open questions

Behaviour the 65C02 test vectors cannot confirm, implemented from documentation
or as the most plausible choice. Revisit when test ROMs or game behaviour show
a difference.

| Area | Current choice | Doubt |
|---|---|---|
| `BIT #imm` | Sets Z only (65C02) | Some sources say the HuC6280 also sets N and V from the operand. |
| `TSB`/`TRB` | Set Z only (65C02) | Some sources say N and V are set from the memory operand. |
| `ST0/ST1/ST2` cycles | 5, with no extra VDC-access penalty | Could be 4 + 1 penalty; same total unless the penalty is modelled separately. |
| `TMA` with several bits | Reads the lowest selected MPR | Hardware may OR the selected MPRs. Rarely used. |
| Unused opcodes | 1-byte, 2-cycle NOPs | Not verified per opcode. |
| Interrupt latency | Checked before every instruction | A 6502 delays one instruction after CLI/PLP; the HuC6280 may too. |
| VDC/VCE access | No extra wait cycle yet | The HuC6280 adds one cycle for accesses to the VDC and VCE at high speed. Needed in milestone 3. |
| Block transfers | Interrupts are held off for the whole transfer; the timer catches up afterwards | Matches docs; timer catch-up is an approximation. |

## Video (VDC / VCE): approximations

| Area | Current choice | Doubt / to do |
|---|---|---|
| Line timing | Each line: counters and interrupts at the start, CPU runs 341 master cycles, then the line is drawn | Real raster interrupts fire near the end of the previous line's display; the gap depends on the dot clock. Revisit in milestone 3. |
| Vertical window | Display starts VSW+1 + VDS+2 lines after sync; output shows lines 20-259 | Fits the usual settings (VSW=2, VDS=15). Games that start higher are cropped. |
| Horizontal position | Active area centred in a fixed width per dot clock (256 / 341 / 512) | HSW/HDS positioning is ignored. |
| `BYR` writes | The line after a write shows row BYR + 1 | Matches documentation; verify with raster-split games. |
| VRAM-to-VRAM DMA | Instant | Takes time on hardware; games rarely depend on it. |
| SATB DMA | At the start of vertical blank, instant; DS flag immediately | Real DMA takes a few lines. |
| Sprite limit | 16 cells (16 px each) per line; later sprites dropped | Real hardware also has per-line fetch timing limits. |
| CG mode (MWR bit 7), sprite 2-bpp modes | Ignored | Rarely used. |
| Region | `(USA)`/`(U)` in the file name selects TurboGrafx-16; else Japan | US cards lock out on a Japanese console. A CLI override is still to come. |
| SuperGrafx | Only VDC1 is mapped | VDC2 and the VPC are milestone 5. |

## Known game issues

| Game | Symptom | Notes |
|---|---|---|
| Kore ga Pro Yakyuu '90 (J) | Black screen; main loop idles in state 0 | Vblank interrupts run. Look again after milestone 3 timing work. |
| Momotarou Densetsu II (J) | "No backup unit" message | Correct without backup RAM; needs bank $F7 battery RAM (milestone 7). |

## Test vectors

`cpu::vector_tests` runs 209 opcodes × 1000 SingleStepTests Rockwell 65C02
vectors; all pass. Excluded: the HuC6280-only opcodes, BRK (different
vector) and opcodes that are unused on the HuC6280. P bits 4 and 5 are not
compared (B is not a real bit; bit 5 is T on the HuC6280).
