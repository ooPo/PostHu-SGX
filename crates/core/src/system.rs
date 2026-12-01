//! The whole console: owns every chip and steps them together.
//!
//! Design note: the CPU is the only bus master, so a single `Bus` struct owns
//! all memory-mapped devices (VDCs, VCE, VPC, PSG, timer, I/O, card, and later
//! the CD-ROM unit) and the CPU borrows it mutably for each instruction. This
//! keeps Rust's ownership rules simple: no shared references between chips.

use crate::cart::{Cartridge, Model};
use crate::frame::Frame;

/// Work RAM size: 8 KiB on PC Engine, 32 KiB on SuperGrafx.
pub fn work_ram_size(model: Model) -> usize {
    match model {
        Model::PcEngine => 0x2000,
        Model::SuperGrafx => 0x8000,
    }
}

/// Everything the CPU can reach through the memory map.
pub struct Bus {
    pub cart: Cartridge,
    pub ram: Vec<u8>,
    // Milestones 2-8 add: vdc[2], vce, vpc, psg, timer, irq, joypad, cd.
}

pub struct System {
    bus: Bus,
    frame: Frame,
    frame_count: u64,
}

impl System {
    pub fn new(cart: Cartridge) -> Self {
        let ram = vec![0; work_ram_size(cart.model())];
        Self {
            bus: Bus { cart, ram },
            frame: Frame::new(256, 240),
            frame_count: 0,
        }
    }

    pub fn model(&self) -> Model {
        self.bus.cart.model()
    }

    pub fn bus(&self) -> &Bus {
        &self.bus
    }

    /// Emulates one video frame.
    ///
    /// Placeholder until the CPU and VDC exist: draws a scrolling colour-bar
    /// test pattern so the frontend and tooling can be exercised end to end.
    pub fn run_frame(&mut self) {
        let shift = self.frame_count as usize;
        let width = self.frame.width();
        for (y, row) in self.frame.pixels_mut().chunks_exact_mut(width).enumerate() {
            for (x, px) in row.iter_mut().enumerate() {
                let bar = ((x + shift) / 32) % 8;
                // Eight bars: the 3-bit RGB colours, darkened toward the bottom.
                let level = 0xFF - (y as u32 * 0x80 / 240);
                let r = if bar & 4 != 0 { level } else { 0 };
                let g = if bar & 2 != 0 { level } else { 0 };
                let b = if bar & 1 != 0 { level } else { 0 };
                *px = (r << 16) | (g << 8) | b;
            }
        }
        self.frame_count += 1;
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cart(model: Model) -> Cartridge {
        Cartridge::from_bytes(vec![0; 0x2000], model).unwrap()
    }

    #[test]
    fn ram_size_follows_model() {
        assert_eq!(System::new(cart(Model::PcEngine)).bus().ram.len(), 0x2000);
        assert_eq!(System::new(cart(Model::SuperGrafx)).bus().ram.len(), 0x8000);
    }

    #[test]
    fn frames_are_deterministic() {
        let mut a = System::new(cart(Model::PcEngine));
        let mut b = System::new(cart(Model::PcEngine));
        for _ in 0..5 {
            a.run_frame();
            b.run_frame();
        }
        assert_eq!(a.frame().hash(), b.frame().hash());
        assert_eq!(a.frame_count(), 5);
    }
}
