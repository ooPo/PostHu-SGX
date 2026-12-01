//! HuC6202 video priority controller (SuperGrafx only).
//!
//! Combines the output of the two VDCs. Two horizontal windows, both starting
//! at the left edge of the display, split each line into four regions:
//! inside both windows, inside only window 1, inside only window 2, and
//! outside both. Each region has a 4-bit setting:
//!
//! - bit 0: show VDC1, bit 1: show VDC2
//! - bits 2-3: priority mode (front to back):
//!   - 0: VDC1 sprites, VDC1 background, VDC2 sprites, VDC2 background
//!   - 1: VDC1 sprites, VDC2 sprites, VDC1 background, VDC2 background
//!   - 2: VDC1 background, VDC2 sprites, VDC2 background, VDC1 sprites
//!
//! A VDC's sprites marked "behind background" stay behind that VDC's own
//! background in every mode.
//!
//! The VPC also selects which VDC the CPU's ST0/ST1/ST2 instructions reach.
//!
//! Registers (offsets within the VPC's eight bytes):
//!
//! | Offset | Contents                                                     |
//! |--------|--------------------------------------------------------------|
//! | 0      | bits 0-3: both windows; bits 4-7: window 2 only              |
//! | 1      | bits 0-3: window 1 only; bits 4-7: outside both windows      |
//! | 2, 3   | window 1 width, low 8 / high 2 bits                          |
//! | 4, 5   | window 2 width, low 8 / high 2 bits                          |
//! | 6      | bit 0: ST0/ST1/ST2 go to VDC2 (reads back)                   |

use crate::vdc::Layers;

/// Window widths count from 64 at the left edge of the display, so values
/// below 64 make a window empty.
const WINDOW_ORIGIN: u16 = 64;

/// One layer of one VDC in a priority order.
#[derive(Clone, Copy)]
enum Layer {
    FrontSprites(usize),
    Background(usize),
    /// Sprites marked behind their own VDC's background.
    BackSprites(usize),
}

use Layer::*;

/// Front-to-back layer orders for priority modes 0-2 (mode 3 acts as 0).
const ORDERS: [[Layer; 6]; 3] = [
    [
        FrontSprites(0),
        Background(0),
        BackSprites(0),
        FrontSprites(1),
        Background(1),
        BackSprites(1),
    ],
    [
        FrontSprites(0),
        FrontSprites(1),
        Background(0),
        BackSprites(0),
        Background(1),
        BackSprites(1),
    ],
    [
        Background(0),
        FrontSprites(1),
        Background(1),
        BackSprites(1),
        FrontSprites(0),
        BackSprites(0),
    ],
];

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Vpc {
    /// Settings for: both windows, window 2 only, window 1 only, neither.
    regions: [u8; 4],
    window: [u16; 2],
    st_to_vdc2: bool,
}

impl Default for Vpc {
    fn default() -> Self {
        Self::new()
    }
}

impl Vpc {
    /// Power-on state is undefined; both VDCs shown in normal priority is a
    /// safe default (every SuperGrafx game sets these registers anyway).
    pub fn new() -> Self {
        Self {
            regions: [0x03; 4],
            window: [0; 2],
            st_to_vdc2: false,
        }
    }

    pub fn read(&self, offset: u8) -> u8 {
        match offset & 7 {
            0 => self.regions[0] | (self.regions[1] << 4),
            1 => self.regions[2] | (self.regions[3] << 4),
            2 => self.window[0] as u8,
            3 => (self.window[0] >> 8) as u8,
            4 => self.window[1] as u8,
            5 => (self.window[1] >> 8) as u8,
            // Readable so interrupt handlers can save and restore it.
            6 => u8::from(self.st_to_vdc2),
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, offset: u8, value: u8) {
        let low = |w: u16| (w & 0x300) | u16::from(value);
        let high = |w: u16| (w & 0x0FF) | (u16::from(value & 3) << 8);
        match offset & 7 {
            0 => {
                self.regions[0] = value & 0x0F;
                self.regions[1] = value >> 4;
            }
            1 => {
                self.regions[2] = value & 0x0F;
                self.regions[3] = value >> 4;
            }
            2 => self.window[0] = low(self.window[0]),
            3 => self.window[0] = high(self.window[0]),
            4 => self.window[1] = low(self.window[1]),
            5 => self.window[1] = high(self.window[1]),
            6 => self.st_to_vdc2 = value & 1 != 0,
            _ => {}
        }
    }

    /// Whether ST0/ST1/ST2 currently address VDC2.
    pub fn st_to_vdc2(&self) -> bool {
        self.st_to_vdc2
    }

    fn setting(&self, x: usize) -> u8 {
        let pos = x as u16 + WINDOW_ORIGIN;
        let in1 = pos < self.window[0];
        let in2 = pos < self.window[1];
        match (in1, in2) {
            (true, true) => self.regions[0],
            (false, true) => self.regions[1],
            (true, false) => self.regions[2],
            (false, false) => self.regions[3],
        }
    }

    /// Combines one pixel of each VDC into a palette index.
    pub fn mix(&self, x: usize, vdc: [&Layers; 2]) -> u16 {
        let setting = self.setting(x);
        let enabled = [setting & 1 != 0, setting & 2 != 0];
        let order = &ORDERS[usize::from((setting >> 2) & 3) % 3];
        for layer in order {
            let (index, value) = match *layer {
                FrontSprites(i) => (
                    i,
                    if vdc[i].sprite_in_front {
                        vdc[i].sprite
                    } else {
                        0
                    },
                ),
                Background(i) => (i, vdc[i].bg),
                BackSprites(i) => (
                    i,
                    if vdc[i].sprite_in_front {
                        0
                    } else {
                        vdc[i].sprite
                    },
                ),
            };
            if enabled[index] && value != 0 {
                return value;
            }
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1_BG: Layers = Layers {
        bg: 0x011,
        sprite: 0,
        sprite_in_front: false,
    };
    const V2_BG: Layers = Layers {
        bg: 0x022,
        sprite: 0,
        sprite_in_front: false,
    };
    const V1_BG_SP: Layers = Layers {
        bg: 0x011,
        sprite: 0x111,
        sprite_in_front: true,
    };
    const V2_SP: Layers = Layers {
        bg: 0x022,
        sprite: 0x122,
        sprite_in_front: true,
    };
    const EMPTY: Layers = Layers {
        bg: 0,
        sprite: 0,
        sprite_in_front: false,
    };

    fn vpc(setting: u8) -> Vpc {
        let mut vpc = Vpc::new();
        vpc.write(0, setting | (setting << 4));
        vpc.write(1, setting | (setting << 4));
        vpc
    }

    #[test]
    fn mode_0_vdc1_in_front() {
        let vpc = vpc(0x03);
        assert_eq!(vpc.mix(0, [&V1_BG, &V2_SP]), 0x011);
        assert_eq!(vpc.mix(0, [&EMPTY, &V2_SP]), 0x122);
        assert_eq!(vpc.mix(0, [&EMPTY, &EMPTY]), 0);
    }

    #[test]
    fn mode_1_vdc2_sprites_over_vdc1_background() {
        let vpc = vpc(0x07);
        assert_eq!(vpc.mix(0, [&V1_BG, &V2_SP]), 0x122);
        assert_eq!(
            vpc.mix(0, [&V1_BG_SP, &V2_SP]),
            0x111,
            "VDC1 sprites still on top"
        );
    }

    #[test]
    fn mode_2_vdc1_sprites_behind_vdc2() {
        let vpc = vpc(0x0B);
        assert_eq!(
            vpc.mix(0, [&V1_BG_SP, &V2_SP]),
            0x011,
            "VDC1 background on top"
        );
        let v1_sprite_only = Layers { bg: 0, ..V1_BG_SP };
        assert_eq!(
            vpc.mix(0, [&v1_sprite_only, &V2_BG]),
            0x022,
            "VDC2 covers VDC1 sprites"
        );
        assert_eq!(vpc.mix(0, [&v1_sprite_only, &EMPTY]), 0x111);
    }

    #[test]
    fn disabled_vdc_is_hidden() {
        let vpc = vpc(0x02);
        assert_eq!(vpc.mix(0, [&V1_BG_SP, &V2_BG]), 0x022);
        let vpc = self::vpc(0x00);
        assert_eq!(vpc.mix(0, [&V1_BG_SP, &V2_BG]), 0);
    }

    #[test]
    fn windows_select_regions() {
        let mut vpc = Vpc::new();
        vpc.write(0, 0x21); // both: VDC1 only; window 2 only: VDC2 only
        vpc.write(1, 0x03); // window 1 only: both VDCs; outside: nothing
        vpc.write(2, 64 + 10); // window 1: x 0-9
        vpc.write(3, 0);
        vpc.write(4, 64 + 20); // window 2: x 0-19
        vpc.write(5, 0);
        let px = [&V1_BG, &V2_BG];
        assert_eq!(vpc.mix(5, px), 0x011, "inside both");
        assert_eq!(vpc.mix(15, px), 0x022, "window 2 only");
        assert_eq!(vpc.mix(25, px), 0, "outside both");

        vpc.write(2, 64 + 30); // window 1 now wider than window 2
        assert_eq!(
            vpc.mix(25, px),
            0x011,
            "window 1 only: both shown, VDC1 in front"
        );
    }

    #[test]
    fn registers_read_back() {
        let mut vpc = Vpc::new();
        vpc.write(0, 0x5A);
        vpc.write(3, 0xFF);
        assert_eq!(vpc.read(0), 0x5A);
        assert_eq!(vpc.read(3), 0x03);
        vpc.write(6, 1);
        assert!(vpc.st_to_vdc2());
        // Handlers save the select register, clear it and restore it.
        let saved = vpc.read(6);
        vpc.write(6, 0);
        vpc.write(6, saved);
        assert!(vpc.st_to_vdc2());
        vpc.write(6, 0);
        let saved = vpc.read(6);
        vpc.write(6, saved);
        assert!(!vpc.st_to_vdc2());
    }
}
