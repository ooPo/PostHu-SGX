//! HuC6280 disassembler.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Imp,
    Acc,
    Imm,
    Zp,
    ZpX,
    ZpY,
    Abs,
    AbsX,
    AbsY,
    /// (abs)
    Ind,
    /// (abs,X)
    IndX,
    /// (zp)
    Izp,
    /// (zp,X)
    Izx,
    /// (zp),Y
    Izy,
    Rel,
    /// zp, rel (BBRn/BBSn)
    ZpRel,
    /// #imm, zp (TST)
    ImmZp,
    ImmZpX,
    ImmAbs,
    ImmAbsX,
    /// src, dst, len
    Block,
}

impl Mode {
    fn len(self) -> u16 {
        match self {
            Mode::Imp | Mode::Acc => 1,
            Mode::Imm | Mode::Zp | Mode::ZpX | Mode::ZpY | Mode::Izp | Mode::Izx | Mode::Izy => 2,
            Mode::Rel => 2,
            Mode::Abs | Mode::AbsX | Mode::AbsY | Mode::Ind | Mode::IndX => 3,
            Mode::ZpRel | Mode::ImmZp | Mode::ImmZpX => 3,
            Mode::ImmAbs | Mode::ImmAbsX => 4,
            Mode::Block => 7,
        }
    }
}

use Mode::*;

#[rustfmt::skip]
const OPCODES: [(&str, Mode); 256] = [
    // 0x00
    ("BRK", Imp), ("ORA", Izx), ("SXY", Imp), ("ST0", Imm), ("TSB", Zp), ("ORA", Zp), ("ASL", Zp), ("RMB0", Zp),
    ("PHP", Imp), ("ORA", Imm), ("ASL", Acc), ("???", Imp), ("TSB", Abs), ("ORA", Abs), ("ASL", Abs), ("BBR0", ZpRel),
    // 0x10
    ("BPL", Rel), ("ORA", Izy), ("ORA", Izp), ("ST1", Imm), ("TRB", Zp), ("ORA", ZpX), ("ASL", ZpX), ("RMB1", Zp),
    ("CLC", Imp), ("ORA", AbsY), ("INC", Acc), ("???", Imp), ("TRB", Abs), ("ORA", AbsX), ("ASL", AbsX), ("BBR1", ZpRel),
    // 0x20
    ("JSR", Abs), ("AND", Izx), ("SAX", Imp), ("ST2", Imm), ("BIT", Zp), ("AND", Zp), ("ROL", Zp), ("RMB2", Zp),
    ("PLP", Imp), ("AND", Imm), ("ROL", Acc), ("???", Imp), ("BIT", Abs), ("AND", Abs), ("ROL", Abs), ("BBR2", ZpRel),
    // 0x30
    ("BMI", Rel), ("AND", Izy), ("AND", Izp), ("???", Imp), ("BIT", ZpX), ("AND", ZpX), ("ROL", ZpX), ("RMB3", Zp),
    ("SEC", Imp), ("AND", AbsY), ("DEC", Acc), ("???", Imp), ("BIT", AbsX), ("AND", AbsX), ("ROL", AbsX), ("BBR3", ZpRel),
    // 0x40
    ("RTI", Imp), ("EOR", Izx), ("SAY", Imp), ("TMA", Imm), ("BSR", Rel), ("EOR", Zp), ("LSR", Zp), ("RMB4", Zp),
    ("PHA", Imp), ("EOR", Imm), ("LSR", Acc), ("???", Imp), ("JMP", Abs), ("EOR", Abs), ("LSR", Abs), ("BBR4", ZpRel),
    // 0x50
    ("BVC", Rel), ("EOR", Izy), ("EOR", Izp), ("TAM", Imm), ("CSL", Imp), ("EOR", ZpX), ("LSR", ZpX), ("RMB5", Zp),
    ("CLI", Imp), ("EOR", AbsY), ("PHY", Imp), ("???", Imp), ("???", Imp), ("EOR", AbsX), ("LSR", AbsX), ("BBR5", ZpRel),
    // 0x60
    ("RTS", Imp), ("ADC", Izx), ("CLA", Imp), ("???", Imp), ("STZ", Zp), ("ADC", Zp), ("ROR", Zp), ("RMB6", Zp),
    ("PLA", Imp), ("ADC", Imm), ("ROR", Acc), ("???", Imp), ("JMP", Ind), ("ADC", Abs), ("ROR", Abs), ("BBR6", ZpRel),
    // 0x70
    ("BVS", Rel), ("ADC", Izy), ("ADC", Izp), ("TII", Block), ("STZ", ZpX), ("ADC", ZpX), ("ROR", ZpX), ("RMB7", Zp),
    ("SEI", Imp), ("ADC", AbsY), ("PLY", Imp), ("???", Imp), ("JMP", IndX), ("ADC", AbsX), ("ROR", AbsX), ("BBR7", ZpRel),
    // 0x80
    ("BRA", Rel), ("STA", Izx), ("CLX", Imp), ("TST", ImmZp), ("STY", Zp), ("STA", Zp), ("STX", Zp), ("SMB0", Zp),
    ("DEY", Imp), ("BIT", Imm), ("TXA", Imp), ("???", Imp), ("STY", Abs), ("STA", Abs), ("STX", Abs), ("BBS0", ZpRel),
    // 0x90
    ("BCC", Rel), ("STA", Izy), ("STA", Izp), ("TST", ImmAbs), ("STY", ZpX), ("STA", ZpX), ("STX", ZpY), ("SMB1", Zp),
    ("TYA", Imp), ("STA", AbsY), ("TXS", Imp), ("???", Imp), ("STZ", Abs), ("STA", AbsX), ("STZ", AbsX), ("BBS1", ZpRel),
    // 0xA0
    ("LDY", Imm), ("LDA", Izx), ("LDX", Imm), ("TST", ImmZpX), ("LDY", Zp), ("LDA", Zp), ("LDX", Zp), ("SMB2", Zp),
    ("TAY", Imp), ("LDA", Imm), ("TAX", Imp), ("???", Imp), ("LDY", Abs), ("LDA", Abs), ("LDX", Abs), ("BBS2", ZpRel),
    // 0xB0
    ("BCS", Rel), ("LDA", Izy), ("LDA", Izp), ("TST", ImmAbsX), ("LDY", ZpX), ("LDA", ZpX), ("LDX", ZpY), ("SMB3", Zp),
    ("CLV", Imp), ("LDA", AbsY), ("TSX", Imp), ("???", Imp), ("LDY", AbsX), ("LDA", AbsX), ("LDX", AbsY), ("BBS3", ZpRel),
    // 0xC0
    ("CPY", Imm), ("CMP", Izx), ("CLY", Imp), ("TDD", Block), ("CPY", Zp), ("CMP", Zp), ("DEC", Zp), ("SMB4", Zp),
    ("INY", Imp), ("CMP", Imm), ("DEX", Imp), ("???", Imp), ("CPY", Abs), ("CMP", Abs), ("DEC", Abs), ("BBS4", ZpRel),
    // 0xD0
    ("BNE", Rel), ("CMP", Izy), ("CMP", Izp), ("TIN", Block), ("CSH", Imp), ("CMP", ZpX), ("DEC", ZpX), ("SMB5", Zp),
    ("CLD", Imp), ("CMP", AbsY), ("PHX", Imp), ("???", Imp), ("???", Imp), ("CMP", AbsX), ("DEC", AbsX), ("BBS5", ZpRel),
    // 0xE0
    ("CPX", Imm), ("SBC", Izx), ("???", Imp), ("TIA", Block), ("CPX", Zp), ("SBC", Zp), ("INC", Zp), ("SMB6", Zp),
    ("INX", Imp), ("SBC", Imm), ("NOP", Imp), ("???", Imp), ("CPX", Abs), ("SBC", Abs), ("INC", Abs), ("BBS6", ZpRel),
    // 0xF0
    ("BEQ", Rel), ("SBC", Izy), ("SBC", Izp), ("TAI", Block), ("SET", Imp), ("SBC", ZpX), ("INC", ZpX), ("SMB7", Zp),
    ("SED", Imp), ("SBC", AbsY), ("PLX", Imp), ("???", Imp), ("???", Imp), ("SBC", AbsX), ("INC", AbsX), ("BBS7", ZpRel),
];

/// One decoded instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub addr: u16,
    pub bytes: Vec<u8>,
    pub text: String,
}

/// Decodes the instruction at logical `addr`, reading bytes through `peek`.
pub fn disassemble(addr: u16, mut peek: impl FnMut(u16) -> u8) -> Instruction {
    let opcode = peek(addr);
    let (name, mode) = OPCODES[usize::from(opcode)];
    let bytes: Vec<u8> = (0..mode.len())
        .map(|i| peek(addr.wrapping_add(i)))
        .collect();
    let b = |i: usize| bytes[i];
    let w = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let rel = |i: usize, next: u16| next.wrapping_add_signed(i16::from(bytes[i] as i8));
    let next = addr.wrapping_add(mode.len());

    let operand = match mode {
        Imp => String::new(),
        Acc => "A".into(),
        Imm => format!("#${:02X}", b(1)),
        Zp => format!("${:02X}", b(1)),
        ZpX => format!("${:02X},X", b(1)),
        ZpY => format!("${:02X},Y", b(1)),
        Abs => format!("${:04X}", w(1)),
        AbsX => format!("${:04X},X", w(1)),
        AbsY => format!("${:04X},Y", w(1)),
        Ind => format!("(${:04X})", w(1)),
        IndX => format!("(${:04X},X)", w(1)),
        Izp => format!("(${:02X})", b(1)),
        Izx => format!("(${:02X},X)", b(1)),
        Izy => format!("(${:02X}),Y", b(1)),
        Rel => format!("${:04X}", rel(1, next)),
        ZpRel => format!("${:02X}, ${:04X}", b(1), rel(2, next)),
        ImmZp => format!("#${:02X}, ${:02X}", b(1), b(2)),
        ImmZpX => format!("#${:02X}, ${:02X},X", b(1), b(2)),
        ImmAbs => format!("#${:02X}, ${:04X}", b(1), w(2)),
        ImmAbsX => format!("#${:02X}, ${:04X},X", b(1), w(2)),
        Block => format!("${:04X}, ${:04X}, ${:04X}", w(1), w(3), w(5)),
    };
    let text = if operand.is_empty() {
        name.to_string()
    } else {
        format!("{name} {operand}")
    };
    Instruction { addr, bytes, text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dis(bytes: &[u8]) -> String {
        disassemble(0x8000, |a| {
            bytes.get(usize::from(a - 0x8000)).copied().unwrap_or(0)
        })
        .text
    }

    #[test]
    fn formats_common_modes() {
        assert_eq!(dis(&[0xA9, 0x12]), "LDA #$12");
        assert_eq!(dis(&[0xBD, 0x34, 0x12]), "LDA $1234,X");
        assert_eq!(dis(&[0xB1, 0x20]), "LDA ($20),Y");
        assert_eq!(dis(&[0x7C, 0x00, 0xE0]), "JMP ($E000,X)");
        assert_eq!(dis(&[0xD0, 0xFE]), "BNE $8000");
        assert_eq!(dis(&[0x0A]), "ASL A");
    }

    #[test]
    fn formats_huc6280_modes() {
        assert_eq!(dis(&[0x53, 0x01]), "TAM #$01");
        assert_eq!(
            dis(&[0x73, 0x00, 0x20, 0x00, 0x40, 0x10, 0x00]),
            "TII $2000, $4000, $0010"
        );
        assert_eq!(dis(&[0x83, 0x80, 0x10]), "TST #$80, $10");
        assert_eq!(dis(&[0xB3, 0x01, 0x00, 0x30]), "TST #$01, $3000,X");
        assert_eq!(dis(&[0x8F, 0x10, 0x02]), "BBS0 $10, $8005");
        assert_eq!(dis(&[0x03, 0x05]), "ST0 #$05");
    }

    #[test]
    fn lengths_match_byte_counts() {
        assert_eq!(disassemble(0, |_| 0x73).bytes.len(), 7);
        assert_eq!(disassemble(0, |_| 0x93).bytes.len(), 4);
        assert_eq!(disassemble(0, |_| 0xEA).bytes.len(), 1);
    }
}
