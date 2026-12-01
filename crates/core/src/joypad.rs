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
//!
//! A 6-button pad (Avenue Pad 6) switches between two states on each rising
//! edge of CLR: the normal one, and one where the direction nibble reads all
//! low (which is how games detect the pad) and the button nibble carries
//! III, IV, V and VI.

use crate::cart::Region;

/// Button bits for [`Joypad::set_pad`].
pub mod buttons {
    pub const I: u16 = 0x001;
    pub const II: u16 = 0x002;
    pub const SELECT: u16 = 0x004;
    pub const RUN: u16 = 0x008;
    pub const UP: u16 = 0x010;
    pub const RIGHT: u16 = 0x020;
    pub const DOWN: u16 = 0x040;
    pub const LEFT: u16 = 0x080;
    /// The extra buttons of a 6-button pad.
    pub const III: u16 = 0x100;
    pub const IV: u16 = 0x200;
    pub const V: u16 = 0x400;
    pub const VI: u16 = 0x800;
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
    pads: [u16; MULTITAP_PORTS],
    /// The pads are 6-button pads, and which of their two states shows.
    #[serde(default)]
    six_button: bool,
    #[serde(default)]
    extra_state: bool,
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
            six_button: false,
            extra_state: false,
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
    /// Makes the pads 6-button pads (or 2-button ones again).
    pub fn set_six_button(&mut self, enabled: bool) {
        self.six_button = enabled;
        self.extra_state = false;
    }

    pub fn six_button(&self) -> bool {
        self.six_button
    }

    pub fn set_pad(&mut self, index: usize, pressed: u16) {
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
            Some(_) if self.six_button && self.extra_state && self.sel => 0,
            Some(&p) if self.six_button && self.extra_state => !(p >> 8) as u8 & 0x0F,
            Some(&p) if self.sel => !(p >> 4) as u8 & 0x0F,
            Some(&p) => !p as u8 & 0x0F,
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
        if clr && !self.clr && self.six_button {
            self.extra_state = !self.extra_state;
        }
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
        assert_eq!(raw[0], !buttons::I as u8);
        assert_eq!(raw[1], 0xFF);
        assert_eq!(raw[2], !buttons::UP as u8);
        assert_eq!(raw[3], 0xFF);
        assert_eq!(raw[4], !(buttons::RUN | buttons::DOWN) as u8);
        assert_eq!(raw[5], 0x00, "past the fifth pad the lines read low");

        // A new CLR pulse starts again at pad 1.
        assert_eq!(read_all(&mut pad, 1)[0], !buttons::I as u8);
    }

    #[test]
    fn six_button_pad_alternates_on_clr() {
        let mut pad = Joypad::new(Region::Japan);
        pad.set_six_button(true);
        pad.set_pad(0, buttons::I | buttons::LEFT | buttons::III | buttons::VI);
        // First read cycle (one CLR pulse): the extra state.
        let extra = read_all(&mut pad, 1)[0];
        assert_eq!(extra >> 4, 0x0, "directions all low identify the pad");
        assert_eq!(extra & 0x0F, !0x09u8 & 0x0F, "III and VI pressed");
        // Next cycle: the normal state.
        let normal = read_all(&mut pad, 1)[0];
        assert_eq!(normal, !(buttons::I | buttons::LEFT) as u8);
        // A 2-button pad never shows the extra state.
        pad.set_six_button(false);
        assert_eq!(
            read_all(&mut pad, 1)[0],
            !(buttons::I | buttons::LEFT) as u8
        );
    }
}
