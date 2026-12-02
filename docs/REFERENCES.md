# References

Public documentation this emulator is written from. Only links and our own notes
belong here; do not paste third-party documents or code into the repository.

| Topic | Source |
|---|---|
| HuC6280, HuC6270, HuC6260, HuC6202, PSG | Archaic Pixels wiki (https://www.archaicpixels.com) |
| PC Engine hardware overview, VDC timing | Charles MacDonald's PC Engine technical notes |
| 65C02 base instruction set | WDC W65C02S datasheet |
| Composite colours | Kitrinx's TG16 palette generator (https://github.com/Kitrinx/TG16_Palette, MIT; see `THIRD_PARTY.md`), from furrtek's dump of the composite encoder's lookup table and Artemio Urbina's vectorscope measurements |
| CPU validation vectors | SingleStepTests 65x02 (https://github.com/SingleStepTests/65x02), fetched into `tests/external/` |

Public-domain test programs used for manual checks (user-supplied, not in git):
240p Test Suite (Artemio Urbina), Color test (Bonknuts), PadTest (Chris Covell).
