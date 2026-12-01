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

## Test vectors

`cpu::vector_tests` runs 209 opcodes × 1000 SingleStepTests Rockwell 65C02
vectors; all pass. Excluded: the HuC6280-only opcodes, BRK (different
vector) and opcodes that are unused on the HuC6280. P bits 4 and 5 are not
compared (B is not a real bit; bit 5 is T on the HuC6280).
