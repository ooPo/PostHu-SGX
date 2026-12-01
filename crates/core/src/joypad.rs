//! The I/O port at $1000: one standard 2-button pad.
//!
//! Writing selects which half of the pad is visible (SEL, bit 0) and pulses
//! the clear line used by the multitap (CLR, bit 1). Reading returns the
//! selected four buttons, active low, plus fixed system bits.

/// Button bits for [`Joypad::set_buttons`].
pub mod buttons {
    pub const I: u8 = 0x01;
    pub const II: u8 = 0x02;
    pub const SELECT: u8 = 0x04;
    pub const RUN: u8 = 0x08;
    pub const UP: u8 = 0x10;
    pub const RIGHT: u8 = 0x20;
    pub const DOWN: u8 = 0x40;
    pub const LEFT: u8 = 0x80;
}

use crate::cart::Region;

/// Bit 6 high: a Japanese PC Engine; low: a TurboGrafx-16.
const REGION_JAPAN: u8 = 0x40;
/// Bit 7 high: no CD-ROM unit attached.
const NO_CD: u8 = 0x80;
/// Bits 4-5 are not connected and read high.
const UNUSED: u8 = 0x30;

#[derive(Debug)]
pub struct Joypad {
    region: Region,
    pressed: u8,
    sel: bool,
    clr: bool,
}

impl Joypad {
    pub fn new(region: Region) -> Self {
        Self {
            region,
            pressed: 0,
            sel: false,
            clr: false,
        }
    }

    pub fn set_buttons(&mut self, pressed: u8) {
        self.pressed = pressed;
    }

    pub fn read(&self) -> u8 {
        let nibble = if self.clr {
            0
        } else if self.sel {
            !(self.pressed >> 4) & 0x0F
        } else {
            !self.pressed & 0x0F
        };
        let region = if self.region == Region::Japan {
            REGION_JAPAN
        } else {
            0
        };
        NO_CD | region | UNUSED | nibble
    }

    pub fn write(&mut self, value: u8) {
        self.sel = value & 1 != 0;
        self.clr = value & 2 != 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_selected_half_active_low() {
        let mut pad = Joypad::new(Region::Japan);
        pad.set_buttons(buttons::RUN | buttons::LEFT);
        pad.write(1);
        assert_eq!(pad.read() & 0x0F, 0x07, "directions: left pressed");
        pad.write(0);
        assert_eq!(pad.read() & 0x0F, 0x07, "buttons: run pressed");
        pad.write(3);
        assert_eq!(pad.read() & 0x0F, 0x00, "CLR forces the data lines low");
        assert_eq!(pad.read() & 0xF0, 0xF0);
        assert_eq!(
            Joypad::new(Region::Usa).read() & 0x40,
            0,
            "TurboGrafx-16 clears bit 6"
        );
    }
}
