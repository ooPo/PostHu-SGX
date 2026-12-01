//! The I/O port at $1000: standard 2-button pads, optionally through a
//! five-player multitap.
//!
//! Writing selects which half of the pad is visible (SEL, bit 0) and drives
//! the clear line (CLR, bit 1). Reading returns the selected four buttons,
//! active low, plus fixed system bits.
//!
//! With a multitap, setting CLR selects pad 1 and every rising edge of SEL
//! (with CLR low) moves to the next pad. Past the fifth pad the data lines
//! read low.

use crate::cart::Region;

/// Button bits for [`Joypad::set_pad`].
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

/// Pads a multitap accepts.
pub const MULTITAP_PORTS: usize = 5;

/// Bit 6 high: a Japanese PC Engine; low: a TurboGrafx-16.
const REGION_JAPAN: u8 = 0x40;
/// Bit 7 high: no CD-ROM unit attached.
const NO_CD: u8 = 0x80;
/// Bits 4-5 are not connected and read high.
const UNUSED: u8 = 0x30;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Joypad {
    region: Region,
    multitap: bool,
    pads: [u8; MULTITAP_PORTS],
    /// Pad the multitap currently routes to the port.
    selected: usize,
    sel: bool,
    clr: bool,
    /// A CD-ROM unit is attached (bit 7 reads low).
    #[serde(default)]
    cd_attached: bool,
}

impl Joypad {
    /// A port with a single pad. A multitap can be attached with
    /// [`Joypad::set_multitap`]; it is off by default because early games
    /// read the pad without the CLR reset, which walks a multitap past its
    /// fifth port (Youkai Douchuuki then sees every button held and resets).
    pub fn new(region: Region) -> Self {
        Self {
            region,
            multitap: false,
            pads: [0; MULTITAP_PORTS],
            selected: 0,
            sel: false,
            clr: false,
            cd_attached: false,
        }
    }

    pub fn set_cd_attached(&mut self, attached: bool) {
        self.cd_attached = attached;
    }

    pub fn multitap(&self) -> bool {
        self.multitap
    }

    pub fn set_multitap(&mut self, attached: bool) {
        self.multitap = attached;
        self.selected = 0;
    }

    /// Sets the pressed buttons of pad `index` (0-4); see [`buttons`].
    pub fn set_pad(&mut self, index: usize, pressed: u8) {
        self.pads[index] = pressed;
    }

    pub fn read(&self) -> u8 {
        let pad = if self.multitap {
            self.pads.get(self.selected)
        } else {
            Some(&self.pads[0])
        };
        let nibble = match pad {
            _ if self.clr => 0,
            None => 0,
            Some(&p) if self.sel => !(p >> 4) & 0x0F,
            Some(&p) => !p & 0x0F,
        };
        let region = if self.region == Region::Japan {
            REGION_JAPAN
        } else {
            0
        };
        let cd = if self.cd_attached { 0 } else { NO_CD };
        cd | region | UNUSED | nibble
    }

    pub fn write(&mut self, value: u8) {
        let sel = value & 1 != 0;
        let clr = value & 2 != 0;
        if self.multitap {
            if clr {
                self.selected = 0;
            } else if sel && !self.sel {
                self.selected += 1;
            }
        }
        self.sel = sel;
        self.clr = clr;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The usual read sequence: reset with CLR, then per pad read the
    /// directions (SEL=1) and buttons (SEL=0), then raise SEL to advance.
    fn read_all(pad: &mut Joypad, count: usize) -> Vec<u8> {
        pad.write(1);
        pad.write(3);
        pad.write(1);
        (0..count)
            .map(|_| {
                let dirs = pad.read() & 0x0F;
                pad.write(0);
                let btns = pad.read() & 0x0F;
                pad.write(1);
                (dirs << 4) | btns
            })
            .collect()
    }

    #[test]
    fn reads_selected_half_active_low() {
        let mut pad = Joypad::new(Region::Japan);
        pad.set_pad(0, buttons::RUN | buttons::LEFT);
        pad.write(1);
        assert_eq!(pad.read() & 0x0F, 0x07, "directions: left pressed");
        pad.write(0);
        assert_eq!(pad.read() & 0x0F, 0x07, "buttons: run pressed");
        pad.write(1);
        assert_eq!(
            pad.read() & 0x0F,
            0x07,
            "without a multitap SEL edges stay on pad 1"
        );
        pad.write(3);
        assert_eq!(pad.read() & 0x0F, 0x00, "CLR forces the data lines low");
        assert_eq!(pad.read() & 0xF0, 0xF0);
        assert_eq!(
            Joypad::new(Region::Usa).read() & 0x40,
            0,
            "TurboGrafx-16 clears bit 6"
        );
    }

    #[test]
    fn multitap_cycles_through_five_pads() {
        let mut pad = Joypad::new(Region::Japan);
        pad.set_multitap(true);
        pad.set_pad(0, buttons::I);
        pad.set_pad(2, buttons::UP);
        pad.set_pad(4, buttons::RUN | buttons::DOWN);
        let raw = read_all(&mut pad, 6);
        // Active low: 0xFF means nothing pressed.
        assert_eq!(raw[0], !buttons::I);
        assert_eq!(raw[1], 0xFF);
        assert_eq!(raw[2], !buttons::UP);
        assert_eq!(raw[3], 0xFF);
        assert_eq!(raw[4], !(buttons::RUN | buttons::DOWN));
        assert_eq!(raw[5], 0x00, "past the fifth pad the lines read low");

        // A new CLR pulse starts again at pad 1.
        assert_eq!(read_all(&mut pad, 1)[0], !buttons::I);
    }
}
