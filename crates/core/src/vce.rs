//! HuC6260 video colour encoder.
//!
//! Holds the 512-entry palette (256 background, 256 sprite colours, each a
//! 9-bit GRB value) and selects the pixel clock. Entry 0 is the backdrop and
//! entry 256 the overscan border colour.

use crate::colours::Colours;
use std::sync::Arc;

/// Pixel clock, selected by bits 0-1 of the control register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DotClock {
    /// 5.37 MHz: master / 4.
    Mhz5,
    /// 7.16 MHz: master / 3.
    Mhz7,
    /// 10.74 MHz: master / 2.
    Mhz10,
}

impl DotClock {
    /// Master clock cycles per dot.
    pub fn master_per_dot(self) -> u32 {
        match self {
            DotClock::Mhz5 => 4,
            DotClock::Mhz7 => 3,
            DotClock::Mhz10 => 2,
        }
    }

    /// Output width covering the same picture area at every clock, so that
    /// all three fill a 4:3 display.
    pub fn output_width(self) -> usize {
        match self {
            DotClock::Mhz5 => 256,
            DotClock::Mhz7 => 341,
            DotClock::Mhz10 => 512,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Vce {
    control: u8,
    /// Colour table address (9 bits).
    addr: u16,
    #[serde(with = "crate::state_codec::words")]
    palette: Vec<u16>,
    /// `palette` converted to 0x00RRGGBB.
    #[serde(skip, default = "blank_rgb")]
    rgb: [u32; 512],
    /// How GRB values look on screen: a display setting, not machine state.
    #[serde(skip)]
    colours: Arc<Colours>,
}

impl Default for Vce {
    fn default() -> Self {
        Self::new()
    }
}

fn blank_rgb() -> [u32; 512] {
    [0; 512]
}

impl Vce {
    /// Whether a loaded state's values are ones the VCE can hold.
    pub(crate) fn state_ok(&self) -> bool {
        self.palette.len() == 512 && self.addr < 512
    }

    /// Recomputes the RGB cache from the palette (after loading a state).
    pub(crate) fn rebuild_rgb(&mut self) {
        let gray = self.grayscale();
        for (rgb, &colour) in self.rgb.iter_mut().zip(&self.palette) {
            *rgb = self.colours.get(colour, gray);
        }
    }

    /// Changes the colour table (see [`Colours`]).
    pub fn set_colours(&mut self, colours: Arc<Colours>) {
        self.colours = colours;
        self.rebuild_rgb();
    }

    pub fn colours(&self) -> &Arc<Colours> {
        &self.colours
    }

    pub fn new() -> Self {
        Self {
            control: 0,
            addr: 0,
            palette: vec![0; 512],
            rgb: [0; 512],
            colours: Arc::default(),
        }
    }

    pub fn dot_clock(&self) -> DotClock {
        match self.control & 3 {
            0 => DotClock::Mhz5,
            1 => DotClock::Mhz7,
            _ => DotClock::Mhz10,
        }
    }

    fn grayscale(&self) -> bool {
        self.control & 0x80 != 0
    }

    /// Colour of a 9-bit palette index as 0x00RRGGBB.
    #[inline]
    pub fn rgb(&self, index: u16) -> u32 {
        self.rgb[usize::from(index & 0x1FF)]
    }

    /// The 9-bit GRB value of palette entry `index`.
    pub fn colour(&self, index: u16) -> u16 {
        self.palette[usize::from(index & 0x1FF)]
    }

    /// The border colour shown outside the active display.
    pub fn overscan(&self) -> u32 {
        self.rgb[0x100]
    }

    fn set_colour(&mut self, colour: u16) {
        let i = usize::from(self.addr);
        self.palette[i] = colour & 0x1FF;
        self.rgb[i] = self.colours.get(self.palette[i], self.grayscale());
    }

    /// The colour table address the next colour write goes to.
    pub fn colour_address(&self) -> u16 {
        self.addr
    }

    /// Reads register `offset` (the VCE decodes three address lines).
    pub fn read(&mut self, offset: u8) -> u8 {
        match offset & 7 {
            4 => self.palette[usize::from(self.addr)] as u8,
            5 => {
                let high = (self.palette[usize::from(self.addr)] >> 8) as u8 | 0xFE;
                self.addr = (self.addr + 1) & 0x1FF;
                high
            }
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, offset: u8, value: u8) {
        match offset & 7 {
            0 => {
                let was_gray = self.grayscale();
                self.control = value;
                if was_gray != self.grayscale() {
                    self.rebuild_rgb();
                }
            }
            2 => self.addr = (self.addr & 0x100) | u16::from(value),
            3 => self.addr = (self.addr & 0x0FF) | (u16::from(value & 1) << 8),
            4 => {
                let colour = (self.palette[usize::from(self.addr)] & 0x100) | u16::from(value);
                self.set_colour(colour);
            }
            5 => {
                let colour =
                    (self.palette[usize::from(self.addr)] & 0xFF) | (u16::from(value & 1) << 8);
                self.set_colour(colour);
                self.addr = (self.addr + 1) & 0x1FF;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_write_read_and_autoincrement() {
        let mut vce = Vce::new();
        vce.write(2, 0xFF);
        vce.write(3, 0x00);
        // Entry $0FF = G7 R0 B7 -> 0b111_000_111.
        vce.write(4, 0xC7);
        vce.write(5, 0x01);
        // Address advanced to $100 (overscan colour): pure red.
        vce.write(4, 0x38);
        vce.write(5, 0x00);
        assert_eq!(vce.rgb(0xFF), 0x0000_FFFF);
        assert_eq!(vce.overscan(), 0xFF_0000);

        vce.write(2, 0xFF);
        vce.write(3, 0x00);
        assert_eq!(vce.read(4), 0xC7);
        assert_eq!(vce.read(5), 0xFF);
        assert_eq!(
            vce.read(4),
            0x38,
            "read of the high byte advanced the address"
        );
    }

    #[test]
    fn dot_clock_and_grayscale() {
        let mut vce = Vce::new();
        assert_eq!(vce.dot_clock(), DotClock::Mhz5);
        vce.write(0, 0x01);
        assert_eq!(vce.dot_clock(), DotClock::Mhz7);
        vce.write(0, 0x03);
        assert_eq!(vce.dot_clock(), DotClock::Mhz10);

        vce.write(4, 0x38); // entry 0 red
        vce.write(5, 0x00);
        vce.write(0, 0x80);
        let gray = vce.rgb(0);
        assert_eq!(gray >> 16, gray & 0xFF, "grayscale has equal channels");
        vce.write(0, 0x00);
        assert_eq!(vce.rgb(0), 0xFF_0000);
    }
}
