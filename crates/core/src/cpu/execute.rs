//! Instruction execution.

use super::{Bus, Cpu, VEC_IRQ2_BRK, flags::*};

/// Base CPU cycles per opcode. Additional cycles are added for taken branches
/// (+2), decimal-mode ADC/SBC (+1), T-mode ALU operations (+3), block
/// transfers (+6 per byte) and, at high speed, each VDC/VCE access (+1; so
/// ST0/ST1/ST2 take 4 + 1). Unused opcodes execute as 2-cycle NOPs.
#[rustfmt::skip]
pub(super) const CYCLES: [u8; 256] = [
//  0   1   2   3   4   5   6   7   8   9   A   B   C   D   E   F
    8,  7,  3,  4,  6,  4,  6,  7,  3,  2,  2,  2,  7,  5,  7,  6, // 0
    2,  7,  7,  4,  6,  4,  6,  7,  2,  5,  2,  2,  7,  5,  7,  6, // 1
    7,  7,  3,  4,  4,  4,  6,  7,  4,  2,  2,  2,  5,  5,  7,  6, // 2
    2,  7,  7,  2,  4,  4,  6,  7,  2,  5,  2,  2,  5,  5,  7,  6, // 3
    7,  7,  3,  4,  8,  4,  6,  7,  3,  2,  2,  2,  4,  5,  7,  6, // 4
    2,  7,  7,  5,  3,  4,  6,  7,  2,  5,  3,  2,  2,  5,  7,  6, // 5
    7,  7,  2,  2,  4,  4,  6,  7,  4,  2,  2,  2,  7,  5,  7,  6, // 6
    2,  7,  7, 17,  4,  4,  6,  7,  2,  5,  4,  2,  7,  5,  7,  6, // 7
    4,  7,  2,  7,  4,  4,  4,  7,  2,  2,  2,  2,  5,  5,  5,  6, // 8
    2,  7,  7,  8,  4,  4,  4,  7,  2,  5,  2,  2,  5,  5,  5,  6, // 9
    2,  7,  2,  7,  4,  4,  4,  7,  2,  2,  2,  2,  5,  5,  5,  6, // A
    2,  7,  7,  8,  4,  4,  4,  7,  2,  5,  2,  2,  5,  5,  5,  6, // B
    2,  7,  2, 17,  4,  4,  6,  7,  2,  2,  2,  2,  5,  5,  7,  6, // C
    2,  7,  7, 17,  3,  4,  6,  7,  2,  5,  3,  2,  2,  5,  7,  6, // D
    2,  7,  2, 17,  4,  4,  6,  7,  2,  2,  2,  2,  5,  5,  7,  6, // E
    2,  7,  7, 17,  2,  4,  6,  7,  2,  5,  4,  2,  2,  5,  7,  6, // F
];

/// Addressing modes that produce an effective address.
#[derive(Clone, Copy)]
enum Mode {
    Zp,
    ZpX,
    ZpY,
    Abs,
    AbsX,
    AbsY,
    /// (zp,X)
    Izx,
    /// (zp),Y
    Izy,
    /// (zp)
    Izp,
}

/// Operations of the regular ALU group (opcodes `aaabbb01` and `aaa10010`).
#[derive(Clone, Copy, PartialEq)]
enum Alu {
    Ora,
    And,
    Eor,
    Adc,
    Sta,
    Lda,
    Cmp,
    Sbc,
}

#[derive(Clone, Copy)]
enum BlockMode {
    /// TII: source and destination increment.
    IncInc,
    /// TDD: both decrement.
    DecDec,
    /// TIN: source increments, destination fixed.
    IncFixed,
    /// TIA: source increments, destination alternates between two addresses.
    IncAlt,
    /// TAI: source alternates, destination increments.
    AltInc,
}

impl Cpu {
    fn effective_address<B: Bus>(&mut self, bus: &mut B, mode: Mode) -> u16 {
        match mode {
            Mode::Zp => {
                let zp = self.fetch(bus);
                self.zp_addr(zp)
            }
            Mode::ZpX => {
                let zp = self.fetch(bus).wrapping_add(self.x);
                self.zp_addr(zp)
            }
            Mode::ZpY => {
                let zp = self.fetch(bus).wrapping_add(self.y);
                self.zp_addr(zp)
            }
            Mode::Abs => self.fetch16(bus),
            Mode::AbsX => self.fetch16(bus).wrapping_add(u16::from(self.x)),
            Mode::AbsY => self.fetch16(bus).wrapping_add(u16::from(self.y)),
            Mode::Izx => {
                let zp = self.fetch(bus).wrapping_add(self.x);
                self.read_zp16(bus, zp)
            }
            Mode::Izy => {
                let zp = self.fetch(bus);
                self.read_zp16(bus, zp).wrapping_add(u16::from(self.y))
            }
            Mode::Izp => {
                let zp = self.fetch(bus);
                self.read_zp16(bus, zp)
            }
        }
    }

    fn load<B: Bus>(&mut self, bus: &mut B, mode: Mode) -> u8 {
        let addr = self.effective_address(bus, mode);
        self.read(bus, addr)
    }

    fn store<B: Bus>(&mut self, bus: &mut B, mode: Mode, value: u8) {
        let addr = self.effective_address(bus, mode);
        self.write(bus, addr, value);
    }

    /// Read-modify-write on memory.
    fn modify<B: Bus>(&mut self, bus: &mut B, mode: Mode, f: fn(&mut Self, u8) -> u8) {
        let addr = self.effective_address(bus, mode);
        let value = self.read(bus, addr);
        let result = f(self, value);
        self.write(bus, addr, result);
    }

    #[inline]
    fn flag(&self, f: u8) -> bool {
        self.p & f != 0
    }

    #[inline]
    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.p |= f;
        } else {
            self.p &= !f;
        }
    }

    #[inline]
    fn set_nz(&mut self, value: u8) -> u8 {
        self.set_flag(Z, value == 0);
        self.set_flag(N, value & 0x80 != 0);
        value
    }

    // --- arithmetic -----------------------------------------------------------

    fn add(&mut self, acc: u8, value: u8) -> u8 {
        let carry = u8::from(self.flag(C));
        if self.flag(D) {
            self.extra_cycles += 1;
            return self.add_decimal(acc, value, carry);
        }
        let sum = u16::from(acc) + u16::from(value) + u16::from(carry);
        let result = sum as u8;
        self.set_flag(C, sum > 0xFF);
        self.set_flag(V, (!(acc ^ value) & (acc ^ result)) & 0x80 != 0);
        self.set_nz(result)
    }

    /// 65C02-style BCD addition: N and Z reflect the decimal result.
    fn add_decimal(&mut self, acc: u8, value: u8, carry: u8) -> u8 {
        let mut lo = i16::from(acc & 0x0F) + i16::from(value & 0x0F) + i16::from(carry);
        if lo >= 0x0A {
            lo = ((lo + 0x06) & 0x0F) + 0x10;
        }
        // V comes from the signed sum after the low-digit adjustment.
        let signed = i16::from((acc & 0xF0) as i8) + i16::from((value & 0xF0) as i8) + lo;
        self.set_flag(V, !(-128..=127).contains(&signed));

        let mut sum = i16::from(acc & 0xF0) + i16::from(value & 0xF0) + lo;
        if sum >= 0xA0 {
            sum += 0x60;
        }
        self.set_flag(C, sum >= 0x100);
        self.set_nz(sum as u8)
    }

    fn subtract(&mut self, acc: u8, value: u8) -> u8 {
        if !self.flag(D) {
            return self.add(acc, !value);
        }
        self.extra_cycles += 1;
        let borrow = i16::from(!self.flag(C));
        let diff = i16::from(acc) - i16::from(value) - borrow;
        // C and V are as for binary subtraction.
        let binary = diff as u8;
        self.set_flag(C, diff >= 0);
        self.set_flag(V, ((acc ^ value) & (acc ^ binary)) & 0x80 != 0);

        let lo = i16::from(acc & 0x0F) - i16::from(value & 0x0F) - borrow;
        let mut result = diff;
        if result < 0 {
            result -= 0x60;
        }
        if lo < 0 {
            result -= 0x06;
        }
        self.set_nz(result as u8)
    }

    fn compare(&mut self, reg: u8, value: u8) {
        self.set_flag(C, reg >= value);
        self.set_nz(reg.wrapping_sub(value));
    }

    fn alu<B: Bus>(&mut self, bus: &mut B, op: Alu, opcode: u8, t: bool) {
        let mode = match opcode & 0x1F {
            0x01 => Some(Mode::Izx),
            0x05 => Some(Mode::Zp),
            0x09 => None,
            0x0D => Some(Mode::Abs),
            0x11 => Some(Mode::Izy),
            0x12 => Some(Mode::Izp),
            0x15 => Some(Mode::ZpX),
            0x19 => Some(Mode::AbsY),
            0x1D => Some(Mode::AbsX),
            _ => unreachable!("not an ALU-group opcode: {opcode:02X}"),
        };

        if op == Alu::Sta {
            let mode = mode.expect("STA has no immediate form");
            return self.store(bus, mode, self.a);
        }
        let value = match mode {
            None => self.fetch(bus),
            Some(m) => self.load(bus, m),
        };

        // With T set, ORA/AND/EOR/ADC operate on zero page [X] instead of A.
        let t_target = matches!(op, Alu::Ora | Alu::And | Alu::Eor | Alu::Adc) && t;
        let acc_addr = self.zp_addr(self.x);
        let acc = if t_target {
            self.extra_cycles += 3;
            self.read(bus, acc_addr)
        } else {
            self.a
        };

        let result = match op {
            Alu::Ora => self.set_nz(acc | value),
            Alu::And => self.set_nz(acc & value),
            Alu::Eor => self.set_nz(acc ^ value),
            Alu::Adc => self.add(acc, value),
            Alu::Lda => self.set_nz(value),
            Alu::Cmp => return self.compare(self.a, value),
            Alu::Sbc => self.subtract(acc, value),
            Alu::Sta => unreachable!(),
        };

        if t_target {
            self.write(bus, acc_addr, result);
        } else {
            self.a = result;
        }
    }

    // --- shifts and increments -----------------------------------------------

    fn asl(&mut self, v: u8) -> u8 {
        self.set_flag(C, v & 0x80 != 0);
        self.set_nz(v << 1)
    }

    fn lsr(&mut self, v: u8) -> u8 {
        self.set_flag(C, v & 0x01 != 0);
        self.set_nz(v >> 1)
    }

    fn rol(&mut self, v: u8) -> u8 {
        let carry_in = u8::from(self.flag(C));
        self.set_flag(C, v & 0x80 != 0);
        self.set_nz((v << 1) | carry_in)
    }

    fn ror(&mut self, v: u8) -> u8 {
        let carry_in = if self.flag(C) { 0x80 } else { 0 };
        self.set_flag(C, v & 0x01 != 0);
        self.set_nz((v >> 1) | carry_in)
    }

    fn inc(&mut self, v: u8) -> u8 {
        self.set_nz(v.wrapping_add(1))
    }

    fn dec(&mut self, v: u8) -> u8 {
        self.set_nz(v.wrapping_sub(1))
    }

    /// Opcodes `xxxxxx10` with a shift/rotate/inc/dec in bits 7-5; picks the mode.
    fn shift_mode(opcode: u8) -> Mode {
        match opcode & 0x1F {
            0x06 => Mode::Zp,
            0x16 => Mode::ZpX,
            0x0E => Mode::Abs,
            0x1E => Mode::AbsX,
            _ => unreachable!("not a shift-group opcode: {opcode:02X}"),
        }
    }

    // --- bit tests ------------------------------------------------------------

    fn bit(&mut self, value: u8) {
        self.set_flag(Z, self.a & value == 0);
        self.set_flag(N, value & 0x80 != 0);
        self.set_flag(V, value & 0x40 != 0);
    }

    /// TSB/TRB test like BIT: unlike the 65C02, the HuC6280 also copies bits
    /// 7 and 6 of the memory operand (before modification) into N and V.
    /// Games use `TSB` + `BMI` as a test-and-set lock (e.g. Toy Shop Boys).
    fn tsb(&mut self, v: u8) -> u8 {
        self.bit(v);
        v | self.a
    }

    fn trb(&mut self, v: u8) -> u8 {
        self.bit(v);
        v & !self.a
    }

    fn tst<B: Bus>(&mut self, bus: &mut B, mode: Mode) {
        let mask = self.fetch(bus);
        let value = self.load(bus, mode);
        self.set_flag(Z, mask & value == 0);
        self.set_flag(N, value & 0x80 != 0);
        self.set_flag(V, value & 0x40 != 0);
    }

    // --- control flow -----------------------------------------------------------

    fn branch<B: Bus>(&mut self, bus: &mut B, taken: bool) {
        let offset = self.fetch(bus) as i8;
        if taken {
            self.pc = self.pc.wrapping_add_signed(i16::from(offset));
            self.extra_cycles += 2;
        }
    }

    /// BBRn / BBSn: branch on bit `n` of a zero-page byte being `set`.
    fn branch_on_bit<B: Bus>(&mut self, bus: &mut B, n: u8, set: bool) {
        let zp = self.fetch(bus);
        let value = self.read(bus, self.zp_addr(zp));
        self.branch(bus, (value >> n) & 1 == u8::from(set));
    }

    fn push_pc_minus_one<B: Bus>(&mut self, bus: &mut B) {
        let [lo, hi] = self.pc.wrapping_sub(1).to_le_bytes();
        self.push(bus, hi);
        self.push(bus, lo);
    }

    fn block_transfer<B: Bus>(&mut self, bus: &mut B, mode: BlockMode) {
        let mut src = self.fetch16(bus);
        let mut dst = self.fetch16(bus);
        let len = self.fetch16(bus);
        let count = if len == 0 { 0x1_0000 } else { u32::from(len) };

        self.push(bus, self.y);
        self.push(bus, self.a);
        self.push(bus, self.x);

        let mut alternate = false;
        for _ in 0..count {
            let value = self.read(bus, src);
            self.write(bus, dst, value);
            match mode {
                BlockMode::IncInc => {
                    src = src.wrapping_add(1);
                    dst = dst.wrapping_add(1);
                }
                BlockMode::DecDec => {
                    src = src.wrapping_sub(1);
                    dst = dst.wrapping_sub(1);
                }
                BlockMode::IncFixed => src = src.wrapping_add(1),
                BlockMode::IncAlt => {
                    src = src.wrapping_add(1);
                    dst = if alternate {
                        dst.wrapping_sub(1)
                    } else {
                        dst.wrapping_add(1)
                    };
                }
                BlockMode::AltInc => {
                    src = if alternate {
                        src.wrapping_sub(1)
                    } else {
                        src.wrapping_add(1)
                    };
                    dst = dst.wrapping_add(1);
                }
            }
            alternate = !alternate;
        }

        self.x = self.pull(bus);
        self.a = self.pull(bus);
        self.y = self.pull(bus);
        self.extra_cycles += 6 * count;
    }

    // --- dispatch ---------------------------------------------------------------

    pub(super) fn execute<B: Bus>(&mut self, bus: &mut B, opcode: u8, t: bool) {
        use Mode::*;

        // Regular ALU group: `aaabbb01`, plus `aaa10010` for (zp). On the
        // HuC6280, $89 (STA # on a 6502) is BIT #.
        if (opcode & 0x03 == 0x01 || opcode & 0x1F == 0x12) && opcode != 0x89 {
            let op = [
                Alu::Ora,
                Alu::And,
                Alu::Eor,
                Alu::Adc,
                Alu::Sta,
                Alu::Lda,
                Alu::Cmp,
                Alu::Sbc,
            ][usize::from(opcode >> 5)];
            return self.alu(bus, op, opcode, t);
        }

        match opcode {
            // Shifts, rotates, increments, decrements.
            0x06 | 0x16 | 0x0E | 0x1E => self.modify(bus, Self::shift_mode(opcode), Self::asl),
            0x26 | 0x36 | 0x2E | 0x3E => self.modify(bus, Self::shift_mode(opcode), Self::rol),
            0x46 | 0x56 | 0x4E | 0x5E => self.modify(bus, Self::shift_mode(opcode), Self::lsr),
            0x66 | 0x76 | 0x6E | 0x7E => self.modify(bus, Self::shift_mode(opcode), Self::ror),
            0xC6 | 0xD6 | 0xCE | 0xDE => self.modify(bus, Self::shift_mode(opcode), Self::dec),
            0xE6 | 0xF6 | 0xEE | 0xFE => self.modify(bus, Self::shift_mode(opcode), Self::inc),
            0x0A => self.a = self.asl(self.a),
            0x2A => self.a = self.rol(self.a),
            0x4A => self.a = self.lsr(self.a),
            0x6A => self.a = self.ror(self.a),
            0x1A => self.a = self.inc(self.a),
            0x3A => self.a = self.dec(self.a),
            0xE8 => self.x = self.inc(self.x),
            0xCA => self.x = self.dec(self.x),
            0xC8 => self.y = self.inc(self.y),
            0x88 => self.y = self.dec(self.y),

            // Loads and stores of X and Y, STZ.
            0xA2 => {
                let v = self.fetch(bus);
                self.x = self.set_nz(v);
            }
            0xA6 => {
                let v = self.load(bus, Zp);
                self.x = self.set_nz(v);
            }
            0xB6 => {
                let v = self.load(bus, ZpY);
                self.x = self.set_nz(v);
            }
            0xAE => {
                let v = self.load(bus, Abs);
                self.x = self.set_nz(v);
            }
            0xBE => {
                let v = self.load(bus, AbsY);
                self.x = self.set_nz(v);
            }
            0xA0 => {
                let v = self.fetch(bus);
                self.y = self.set_nz(v);
            }
            0xA4 => {
                let v = self.load(bus, Zp);
                self.y = self.set_nz(v);
            }
            0xB4 => {
                let v = self.load(bus, ZpX);
                self.y = self.set_nz(v);
            }
            0xAC => {
                let v = self.load(bus, Abs);
                self.y = self.set_nz(v);
            }
            0xBC => {
                let v = self.load(bus, AbsX);
                self.y = self.set_nz(v);
            }
            0x86 => self.store(bus, Zp, self.x),
            0x96 => self.store(bus, ZpY, self.x),
            0x8E => self.store(bus, Abs, self.x),
            0x84 => self.store(bus, Zp, self.y),
            0x94 => self.store(bus, ZpX, self.y),
            0x8C => self.store(bus, Abs, self.y),
            0x64 => self.store(bus, Zp, 0),
            0x74 => self.store(bus, ZpX, 0),
            0x9C => self.store(bus, Abs, 0),
            0x9E => self.store(bus, AbsX, 0),

            // Compares.
            0xE0 => {
                let v = self.fetch(bus);
                self.compare(self.x, v);
            }
            0xE4 | 0xEC => {
                let v = self.load(bus, if opcode == 0xE4 { Zp } else { Abs });
                self.compare(self.x, v);
            }
            0xC0 => {
                let v = self.fetch(bus);
                self.compare(self.y, v);
            }
            0xC4 | 0xCC => {
                let v = self.load(bus, if opcode == 0xC4 { Zp } else { Abs });
                self.compare(self.y, v);
            }

            // Bit tests.
            0x89 => {
                // Unlike the 65C02, immediate BIT also copies bits 7 and 6
                // into N and V: the HuC6280 software manual gives the same
                // flags for every BIT addressing mode.
                let v = self.fetch(bus);
                self.bit(v);
            }
            0x24 => {
                let v = self.load(bus, Zp);
                self.bit(v);
            }
            0x34 => {
                let v = self.load(bus, ZpX);
                self.bit(v);
            }
            0x2C => {
                let v = self.load(bus, Abs);
                self.bit(v);
            }
            0x3C => {
                let v = self.load(bus, AbsX);
                self.bit(v);
            }
            0x04 => self.modify(bus, Zp, Self::tsb),
            0x0C => self.modify(bus, Abs, Self::tsb),
            0x14 => self.modify(bus, Zp, Self::trb),
            0x1C => self.modify(bus, Abs, Self::trb),
            0x83 => self.tst(bus, Zp),
            0xA3 => self.tst(bus, ZpX),
            0x93 => self.tst(bus, Abs),
            0xB3 => self.tst(bus, AbsX),

            // RMBn / SMBn.
            0x07 | 0x17 | 0x27 | 0x37 | 0x47 | 0x57 | 0x67 | 0x77 => {
                let mask = 1u8 << (opcode >> 4);
                let addr = self.effective_address(bus, Zp);
                let v = self.read(bus, addr);
                self.write(bus, addr, v & !mask);
            }
            0x87 | 0x97 | 0xA7 | 0xB7 | 0xC7 | 0xD7 | 0xE7 | 0xF7 => {
                let mask = 1u8 << ((opcode >> 4) - 8);
                let addr = self.effective_address(bus, Zp);
                let v = self.read(bus, addr);
                self.write(bus, addr, v | mask);
            }

            // Branches.
            0x10 => self.branch(bus, !self.flag(N)),
            0x30 => self.branch(bus, self.flag(N)),
            0x50 => self.branch(bus, !self.flag(V)),
            0x70 => self.branch(bus, self.flag(V)),
            0x90 => self.branch(bus, !self.flag(C)),
            0xB0 => self.branch(bus, self.flag(C)),
            0xD0 => self.branch(bus, !self.flag(Z)),
            0xF0 => self.branch(bus, self.flag(Z)),
            0x80 => {
                // BRA's base cycle count already includes the jump.
                let offset = self.fetch(bus) as i8;
                self.pc = self.pc.wrapping_add_signed(i16::from(offset));
            }
            0x0F | 0x1F | 0x2F | 0x3F | 0x4F | 0x5F | 0x6F | 0x7F => {
                self.branch_on_bit(bus, opcode >> 4, false)
            }
            0x8F | 0x9F | 0xAF | 0xBF | 0xCF | 0xDF | 0xEF | 0xFF => {
                self.branch_on_bit(bus, (opcode >> 4) - 8, true)
            }

            // Jumps, calls, returns.
            0x4C => self.pc = self.fetch16(bus),
            0x6C => {
                let ptr = self.fetch16(bus);
                self.pc = self.read16(bus, ptr);
            }
            0x7C => {
                let ptr = self.fetch16(bus).wrapping_add(u16::from(self.x));
                self.pc = self.read16(bus, ptr);
            }
            0x20 => {
                let target = self.fetch16(bus);
                self.push_pc_minus_one(bus);
                self.pc = target;
            }
            0x44 => {
                let offset = self.fetch(bus) as i8;
                self.push_pc_minus_one(bus);
                self.pc = self.pc.wrapping_add_signed(i16::from(offset));
            }
            0x60 => {
                let lo = self.pull(bus);
                let hi = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, hi]).wrapping_add(1);
            }
            0x40 => {
                self.p = self.pull(bus) & !B;
                let lo = self.pull(bus);
                let hi = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x00 => {
                // BRK skips a signature byte.
                self.pc = self.pc.wrapping_add(1);
                self.enter_interrupt(bus, VEC_IRQ2_BRK, true);
            }

            // Stack.
            0x48 => self.push(bus, self.a),
            0xDA => self.push(bus, self.x),
            0x5A => self.push(bus, self.y),
            0x08 => self.push(bus, self.p | B),
            0x68 => {
                let v = self.pull(bus);
                self.a = self.set_nz(v);
            }
            0xFA => {
                let v = self.pull(bus);
                self.x = self.set_nz(v);
            }
            0x7A => {
                let v = self.pull(bus);
                self.y = self.set_nz(v);
            }
            0x28 => self.p = self.pull(bus) & !B,

            // Transfers and swaps.
            0xAA => self.x = self.set_nz(self.a),
            0xA8 => self.y = self.set_nz(self.a),
            0x8A => self.a = self.set_nz(self.x),
            0x98 => self.a = self.set_nz(self.y),
            0xBA => self.x = self.set_nz(self.s),
            0x9A => self.s = self.x,
            0x22 => std::mem::swap(&mut self.a, &mut self.x),
            0x42 => std::mem::swap(&mut self.a, &mut self.y),
            0x02 => std::mem::swap(&mut self.x, &mut self.y),
            0x62 => self.a = 0,
            0x82 => self.x = 0,
            0xC2 => self.y = 0,

            // Flags.
            0x18 => self.set_flag(C, false),
            0x38 => self.set_flag(C, true),
            0x58 => self.set_flag(I, false),
            0x78 => self.set_flag(I, true),
            0xB8 => self.set_flag(V, false),
            0xD8 => self.set_flag(D, false),
            0xF8 => self.set_flag(D, true),
            0xF4 => self.set_flag(T, true),

            // HuC6280-specific.
            0x53 => {
                // TAM: copy A into every MPR whose bit is set.
                let mask = self.fetch(bus);
                for i in 0..8 {
                    if mask & (1 << i) != 0 {
                        self.mpr[i] = self.a;
                    }
                }
            }
            0x43 => {
                // TMA: read the MPR selected by the (lowest) set bit.
                let mask = self.fetch(bus);
                if mask != 0 {
                    self.a = self.mpr[mask.trailing_zeros() as usize];
                }
            }
            0x03 | 0x13 | 0x23 => {
                // ST0/ST1/ST2 write VDC registers 0, 2 and 3 directly.
                let value = self.fetch(bus);
                let reg = match opcode {
                    0x03 => 0,
                    0x13 => 2,
                    _ => 3,
                };
                self.video_wait(super::IO_PAGE);
                bus.write_vdc_direct(reg, value);
            }
            0x54 => self.high_speed = false,
            0xD4 => self.high_speed = true,
            0x73 => self.block_transfer(bus, BlockMode::IncInc),
            0xC3 => self.block_transfer(bus, BlockMode::DecDec),
            0xD3 => self.block_transfer(bus, BlockMode::IncFixed),
            0xE3 => self.block_transfer(bus, BlockMode::IncAlt),
            0xF3 => self.block_transfer(bus, BlockMode::AltInc),

            // NOP and the unused opcodes.
            _ => {}
        }
    }
}
