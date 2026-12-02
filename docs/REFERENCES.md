# References

Public documentation this emulator is written from. Only links and our own notes
belong here; do not paste third-party documents or code into the repository.

| Topic | Source |
|---|---|
| HuC6280, HuC6270, HuC6260, HuC6202, PSG | Archaic Pixels wiki (https://www.archaicpixels.com) |
| PC Engine hardware overview, VDC timing | Charles MacDonald, "TurboGrafx-16 Hardware Notes" (`pcetech.txt`; tested on a TurboGrafx-16) |
| SuperGrafx, VPC priority | Charles MacDonald, "NEC SuperGrafx hardware notes" (`sgxtech.txt`; tested on a SuperGrafx, marked preliminary) |
| Chip manuals | Hudson Soft: HuC6280 CMOS 8-bit Microprocessor Hardware Manual and Software Manual; HuC6280 CMOS Programmable Sound Generator Manual; HuC6270 CMOS Video Display Controller Manual; HuC6260 CMOS Video Color Encoder Manual |
| System and CD | Hudson Soft: HuC62 System Outline Note; HuC62 Tech Notes; Hu7 CD System BIOS Manual, Software Manual and PSG Driver |
| Arcade Card | "AC Address Registers" notes (`AC_Regs_WIP.txt`, work in progress; author not named in our copy) |
| 65C02 base instruction set | WDC W65C02S datasheet |
| Composite colours | Kitrinx's TG16 palette generator (https://github.com/Kitrinx/TG16_Palette, MIT; see `THIRD_PARTY.md`), from furrtek's dump of the composite encoder's lookup table and Artemio Urbina's vectorscope measurements |
| Japanese TV colours | ARIB TR-B9 (Japanese P22 phosphor chromaticities); Dogway's grade shader (https://github.com/Dogway/emulation-random, GPL; read for its method and its 8500 K default, no code taken); Dan Mons, "Colour Malarkey" (https://retrorgb.com/colour-malarkey.html) |
| CPU validation vectors | SingleStepTests 65x02 (https://github.com/SingleStepTests/65x02), fetched into `tests/external/` |

Copies of the documents above are kept locally in `docs/community/`, which
is gitignored: they are not ours to redistribute.

Public-domain test programs used for manual checks (user-supplied, not in git):
240p Test Suite (Artemio Urbina), Color test (Bonknuts), PadTest (Chris Covell).
