//! Arcade Card (Arcade Card Pro / Duo): 2 MiB of RAM for Arcade CD-ROM²
//! games, reached through four address "ports", plus a shift register.
//!
//! Each port has 16 registers at $1A00 + 16 × port:
//!
//! | Offset | Register                                                     |
//! |--------|--------------------------------------------------------------|
//! | 0, 1   | data: reads or writes RAM at the port's address              |
//! | 2-4    | base address (24 bits, the RAM uses 21)                      |
//! | 5, 6   | offset (16 bits)                                             |
//! | 7, 8   | increment (16 bits)                                          |
//! | 9      | control (see below)                                          |
//! | A      | writing adds the offset to the base                          |
//!
//! Control: bit 0 auto-increment after each data access; bit 1 address is
//! base + offset; bit 2 the increment is signed and bit 3 the offset (both
//! matter only when added to the 24-bit base); bit 4 the increment goes to
//! the base (else to the offset); bits 5-6 also add the offset to the base
//! when the offset's low byte (1) or high byte (2) is written. Mode 3 adds
//! nothing on those writes: Garou Densetsu Special sets it, adds through
//! register A, then clears the offset high byte first, and the fight fails
//! to load if that write adds too. Bit 7 is said to select a word-wide data
//! port; it is stored but has no effect here.
//!
//! Banks $40-$43 are the four ports' data registers too: any address in
//! bank $40 + n accesses port n.
//!
//! $1AE0-$1AE3 hold a 32-bit value; writing $1AE4 shifts it (low nibble as
//! a signed amount: positive left, negative right) and $1AE5 rotates it the
//! same way. $1AFE reads the version ($10) and $1AFF the ID ($51).

/// RAM on the card.
const RAM_SIZE: usize = 0x20_0000;
const ADDRESS_MASK: u32 = RAM_SIZE as u32 - 1;

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Port {
    base: u32,
    offset: u16,
    increment: u16,
    control: u8,
}

impl Port {
    /// The offset as added to the base: sign-extended if control bit 3.
    fn offset_to_add(&self) -> u32 {
        sign_extend(self.offset, self.control & 0x08 != 0)
    }

    fn address(&self) -> u32 {
        let mut address = self.base;
        if self.control & 0x02 != 0 {
            address = address.wrapping_add(self.offset_to_add());
        }
        address & ADDRESS_MASK
    }

    fn after_access(&mut self) {
        if self.control & 0x01 == 0 {
            return;
        }
        if self.control & 0x10 != 0 {
            let increment = sign_extend(self.increment, self.control & 0x04 != 0);
            self.base = self.base.wrapping_add(increment) & 0xFF_FFFF;
        } else {
            self.offset = self.offset.wrapping_add(self.increment);
        }
    }

    /// Adds the offset to the base if control bits 5-6 select `trigger`
    /// (1: low byte written, 2: high byte written).
    fn maybe_add_offset(&mut self, trigger: u8) {
        if (self.control >> 5) & 0x03 == trigger {
            self.add_offset();
        }
    }

    fn add_offset(&mut self) {
        self.base = self.base.wrapping_add(self.offset_to_add()) & 0xFF_FFFF;
    }
}

/// A 16-bit value widened for adding to the 24-bit base.
fn sign_extend(value: u16, signed: bool) -> u32 {
    if signed {
        value as i16 as i32 as u32
    } else {
        u32::from(value)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct ArcadeCard {
    /// Allocated on the first write; until then every byte reads 0. Most
    /// CD games never touch the card, and their save states (taken every
    /// frame by run-ahead and rewind) then leave out 2 MiB of zeros.
    #[serde(with = "crate::state_codec::bytes")]
    ram: Vec<u8>,
    ports: [Port; 4],
    shift: u32,
    shift_amount: u8,
    rotate_amount: u8,
}

impl Default for ArcadeCard {
    fn default() -> Self {
        Self::new()
    }
}

/// Shifts (or rotates) by a signed 4-bit amount: 1-7 left, 8-15 right by
/// 16 - n.
fn shift_by(value: u32, amount: u8, rotate: bool) -> u32 {
    let n = amount & 0x0F;
    match n {
        0 => value,
        1..=7 if rotate => value.rotate_left(u32::from(n)),
        1..=7 => value << n,
        _ if rotate => value.rotate_right(u32::from(16 - n)),
        _ => value >> (16 - n),
    }
}

impl ArcadeCard {
    /// Whether a loaded state's values are ones the card can hold: its RAM
    /// is allocated whole or not at all.
    pub(crate) fn state_ok(&self) -> bool {
        self.ram.is_empty() || self.ram.len() == RAM_SIZE
    }

    pub fn new() -> Self {
        Self {
            ram: Vec::new(),
            ports: [Port::default(); 4],
            shift: 0,
            shift_amount: 0,
            rotate_amount: 0,
        }
    }

    /// Reads a port's data register.
    pub fn read_port(&mut self, port: usize) -> u8 {
        let p = &mut self.ports[port & 3];
        let value = self.ram.get(p.address() as usize).copied().unwrap_or(0);
        p.after_access();
        value
    }

    pub fn write_port(&mut self, port: usize, value: u8) {
        let address = self.ports[port & 3].address() as usize;
        self.ram_mut()[address] = value;
        self.ports[port & 3].after_access();
    }

    fn ram_mut(&mut self) -> &mut [u8] {
        if self.ram.is_empty() {
            self.ram = vec![0; RAM_SIZE];
        }
        &mut self.ram
    }

    /// Reads $1A00-$1AFF (`offset` is the low byte).
    pub fn read(&mut self, offset: u8) -> u8 {
        if offset < 0x40 {
            let port = usize::from(offset >> 4);
            let p = self.ports[port];
            return match offset & 0x0F {
                0x0 | 0x1 => self.read_port(port),
                0x2 => p.base as u8,
                0x3 => (p.base >> 8) as u8,
                0x4 => (p.base >> 16) as u8,
                0x5 => p.offset as u8,
                0x6 => (p.offset >> 8) as u8,
                0x7 => p.increment as u8,
                0x8 => (p.increment >> 8) as u8,
                0x9 => p.control,
                _ => 0xFF,
            };
        }
        match offset {
            0xE0..=0xE3 => (self.shift >> (8 * u32::from(offset - 0xE0))) as u8,
            0xE4 => self.shift_amount,
            0xE5 => self.rotate_amount,
            0xEC | 0xED => 0x00,
            0xFE => 0x10,
            0xFF => 0x51,
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, offset: u8, value: u8) {
        if offset < 0x40 {
            let port = usize::from(offset >> 4);
            let set_byte = |word: u32, byte: u32| {
                (word & !(0xFF << (8 * byte))) | (u32::from(value) << (8 * byte))
            };
            match offset & 0x0F {
                0x0 | 0x1 => self.write_port(port, value),
                reg => {
                    let p = &mut self.ports[port];
                    match reg {
                        0x2..=0x4 => p.base = set_byte(p.base, u32::from(reg - 2)),
                        0x5 => {
                            p.offset = set_byte(u32::from(p.offset), 0) as u16;
                            p.maybe_add_offset(1);
                        }
                        0x6 => {
                            p.offset = set_byte(u32::from(p.offset), 1) as u16;
                            p.maybe_add_offset(2);
                        }
                        0x7 => p.increment = set_byte(u32::from(p.increment), 0) as u16,
                        0x8 => p.increment = set_byte(u32::from(p.increment), 1) as u16,
                        0x9 => p.control = value,
                        0xA => p.add_offset(),
                        _ => {}
                    }
                }
            }
            return;
        }
        match offset {
            0xE0..=0xE3 => {
                let shift = 8 * u32::from(offset - 0xE0);
                self.shift = (self.shift & !(0xFF << shift)) | (u32::from(value) << shift);
            }
            0xE4 => {
                self.shift_amount = value;
                self.shift = shift_by(self.shift, value, false);
            }
            0xE5 => {
                self.rotate_amount = value;
                self.shift = shift_by(self.shift, value, true);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_port(
        card: &mut ArcadeCard,
        port: u8,
        base: u32,
        offset: u16,
        increment: u16,
        control: u8,
    ) {
        let r = port * 0x10;
        for (i, b) in base.to_le_bytes()[..3].iter().enumerate() {
            card.write(r + 2 + i as u8, *b);
        }
        card.write(r + 9, control);
        card.write(r + 5, offset as u8);
        card.write(r + 6, (offset >> 8) as u8);
        card.write(r + 7, increment as u8);
        card.write(r + 8, (increment >> 8) as u8);
    }

    #[test]
    fn auto_increment_through_the_base() {
        let mut card = ArcadeCard::new();
        set_port(&mut card, 0, 0x1F_FFFE, 0, 1, 0x11);
        for v in [1, 2, 3] {
            card.write(0x00, v);
        }
        assert_eq!(card.ram[0x1F_FFFE..], [1, 2], "wraps at 2 MiB");
        assert_eq!(card.ram[0], 3);
        set_port(&mut card, 1, 0x1F_FFFE, 0, 1, 0x11);
        assert_eq!(
            [card.read(0x10), card.read(0x11), card.read(0x10)],
            [1, 2, 3]
        );
    }

    #[test]
    fn offset_addressing_and_increment_of_offset() {
        let mut card = ArcadeCard::new();
        card.ram_mut()[0x1000 + 0x20] = 0xAB;
        card.ram_mut()[0x1000 + 0x22] = 0xCD;
        set_port(&mut card, 2, 0x1000, 0x20, 2, 0x03);
        assert_eq!(card.read(0x20), 0xAB);
        assert_eq!(card.read(0x20), 0xCD, "offset advanced by the increment");
        assert_eq!(card.read(0x25), 0x24, "offset register");
        assert_eq!(card.read(0x22), 0x00, "base unchanged");
        // Signed offset: base 0x1000 + (-0x10).
        card.ram_mut()[0x0FF0] = 0x77;
        set_port(&mut card, 2, 0x1000, 0xFFF0, 0, 0x0A);
        assert_eq!(card.read(0x20), 0x77);
    }

    #[test]
    fn offset_added_to_base_on_trigger() {
        let mut card = ArcadeCard::new();
        set_port(&mut card, 3, 0x100, 0, 0, 0x60);
        card.write(0x35, 0x40);
        card.write(0x36, 0x00);
        assert_eq!(
            card.read(0x32),
            0x00,
            "mode 3 adds nothing on offset writes"
        );
        card.write(0x3A, 0);
        assert_eq!(card.read(0x32), 0x40, "register A adds: base 0x100 + 0x40");
        assert_eq!(card.read(0x33), 0x01);

        // Mode 2 adds on the high byte; register A adds in any mode.
        set_port(&mut card, 0, 0x100, 0, 0, 0x40);
        card.write(0x05, 0x10);
        assert_eq!(card.read(0x02), 0x00, "low byte: no add");
        card.write(0x06, 0x00);
        assert_eq!(card.read(0x02), 0x10, "high byte: base 0x100 + 0x10");
        card.write(0x09, 0x00);
        card.write(0x0A, 0);
        assert_eq!(card.read(0x02), 0x20, "register A with mode 0");

        // A signed offset subtracts when added to the base.
        set_port(&mut card, 1, 0x100, 0xFFF0, 0, 0x08);
        card.write(0x1A, 0);
        assert_eq!((card.read(0x12), card.read(0x13)), (0xF0, 0x00));
    }

    #[test]
    fn ram_is_allocated_by_the_first_write() {
        let mut card = ArcadeCard::new();
        let mut state = Vec::new();
        crate::state_codec::encode_into(&mut state, &card).unwrap();
        let empty = state.len();
        assert!(
            empty < 1024,
            "an unused card's state is small: {empty} bytes"
        );
        set_port(&mut card, 0, 0x1234, 0, 1, 0x01);
        assert_eq!(card.read(0x00), 0, "unused RAM reads 0");
        assert!(card.ram.is_empty(), "reading doesn't allocate");
        set_port(&mut card, 0, 0x1234, 0, 1, 0x01);
        card.write(0x00, 0x5A);
        set_port(&mut card, 0, 0x1234, 0, 1, 0x01);
        assert_eq!(card.read(0x00), 0x5A);
        assert_eq!(card.ram.len(), RAM_SIZE);
    }

    #[test]
    fn signed_increment_moves_the_base_down() {
        let mut card = ArcadeCard::new();
        card.ram_mut()[0x1000] = 1;
        card.ram_mut()[0x0FFF] = 2;
        set_port(&mut card, 0, 0x1000, 0, 0xFFFF, 0x15);
        assert_eq!([card.read(0x00), card.read(0x00)], [1, 2]);
        assert_eq!(card.read(0x04), 0x00, "no carry into the top byte");
        // Unsigned, the same increment adds 0xFFFF.
        set_port(&mut card, 1, 0x1000, 0, 0xFFFF, 0x11);
        card.read(0x10);
        assert_eq!(
            (card.read(0x12), card.read(0x13), card.read(0x14)),
            (0xFF, 0x0F, 0x01)
        );
    }

    #[test]
    fn shift_register_and_id() {
        let mut card = ArcadeCard::new();
        card.write(0xE0, 0x01);
        card.write(0xE4, 4);
        assert_eq!(card.read(0xE0), 0x10);
        card.write(0xE4, 0x0E); // right by 2
        assert_eq!(card.read(0xE0), 0x04);
        card.write(0xE0, 0x01);
        card.write(0xE5, 0x0F); // rotate right by 1
        assert_eq!(card.read(0xE3), 0x80);
        assert_eq!((card.read(0xFE), card.read(0xFF)), (0x10, 0x51));
    }
}
