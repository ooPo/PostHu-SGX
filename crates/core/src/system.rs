//! The whole console: owns every chip and steps them together.
//!
//! Design note: the CPU is the only bus master, so a single `Bus` struct owns
//! all memory-mapped devices (VDCs, VCE, VPC, PSG, I/O, card, and later the
//! CD-ROM unit) and the CPU borrows it mutably for each access. The timer and
//! interrupt controller are inside the HuC6280 and live in [`Cpu`].

use crate::cart::{Cartridge, Model};
use crate::cpu::{self, Cpu};
use crate::frame::Frame;

/// Master clock cycles per scanline and scanlines per frame (NTSC).
pub const MASTER_PER_LINE: u32 = 1365;
pub const LINES_PER_FRAME: u32 = 263;
pub const MASTER_PER_FRAME: u32 = MASTER_PER_LINE * LINES_PER_FRAME;

/// Work RAM size: 8 KiB on PC Engine, 32 KiB on SuperGrafx.
pub fn work_ram_size(model: Model) -> usize {
    match model {
        Model::PcEngine => 0x2000,
        Model::SuperGrafx => 0x8000,
    }
}

/// Everything the CPU reaches through the physical memory map:
///
/// | Banks     | Device                                         |
/// |-----------|------------------------------------------------|
/// | $00-$7F   | HuCard ROM                                     |
/// | $F8-$FB   | Work RAM (PC Engine: 8 KiB mirrored ×4)        |
/// | $FF       | I/O page: VDC, VCE, PSG, timer, I/O port, IRQ  |
pub struct Bus {
    pub cart: Cartridge,
    pub ram: Vec<u8>,
    // Milestones 2-8 add: vdc[2], vce, vpc, psg, joypad, cd.
}

impl Bus {
    fn ram_index(&self, bank: u8, offset: u16) -> usize {
        (usize::from(bank - 0xF8) * 0x2000 + usize::from(offset)) % self.ram.len()
    }

    /// Reads without side effects, for debuggers and disassembly.
    pub fn peek(&self, addr: u32) -> u8 {
        let bank = (addr >> 13) as u8;
        let offset = (addr & 0x1FFF) as u16;
        match bank {
            0x00..=0x7F => self.cart.read(bank, offset),
            0xF8..=0xFB => self.ram[self.ram_index(bank, offset)],
            _ => 0xFF,
        }
    }
}

impl cpu::Bus for Bus {
    fn read(&mut self, addr: u32) -> u8 {
        // I/O devices are not emulated yet and read as open bus.
        self.peek(addr)
    }

    fn write(&mut self, addr: u32, value: u8) {
        let bank = (addr >> 13) as u8;
        if let 0xF8..=0xFB = bank {
            let i = self.ram_index(bank, (addr & 0x1FFF) as u16);
            self.ram[i] = value;
        }
    }

    fn irq_lines(&mut self) -> u8 {
        0
    }
}

pub struct System {
    cpu: Cpu,
    bus: Bus,
    frame: Frame,
    frame_count: u64,
    /// Master cycles run past the end of the previous frame.
    overshoot: u32,
}

impl System {
    pub fn new(cart: Cartridge) -> Self {
        let ram = vec![0; work_ram_size(cart.model())];
        let mut bus = Bus { cart, ram };
        let mut cpu = Cpu::new();
        cpu.reset(&mut bus);
        Self {
            cpu,
            bus,
            frame: Frame::new(256, 240),
            frame_count: 0,
            overshoot: 0,
        }
    }

    pub fn model(&self) -> Model {
        self.bus.cart.model()
    }

    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    pub fn bus(&self) -> &Bus {
        &self.bus
    }

    /// Reads a logical address through the current MPRs, without side effects.
    pub fn peek_logical(&self, addr: u16) -> u8 {
        self.bus.peek(self.cpu.physical(addr))
    }

    /// Runs a single CPU instruction (or interrupt entry); returns master cycles.
    pub fn step_instruction(&mut self) -> u32 {
        self.cpu.step(&mut self.bus)
    }

    /// Emulates one video frame.
    pub fn run_frame(&mut self) {
        let mut elapsed = self.overshoot;
        while elapsed < MASTER_PER_FRAME {
            elapsed += self.cpu.step(&mut self.bus);
        }
        self.overshoot = elapsed - MASTER_PER_FRAME;
        self.draw_test_pattern();
        self.frame_count += 1;
    }

    /// Placeholder picture until the VDC exists: scrolling colour bars.
    fn draw_test_pattern(&mut self) {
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
    fn pc_engine_ram_mirrors_across_f8_to_fb() {
        let mut bus = Bus {
            cart: cart(Model::PcEngine),
            ram: vec![0; 0x2000],
        };
        cpu::Bus::write(&mut bus, (0xFB << 13) | 0x10, 0x77);
        assert_eq!(bus.peek((0xF8 << 13) | 0x10), 0x77);

        let mut bus = Bus {
            cart: cart(Model::SuperGrafx),
            ram: vec![0; 0x8000],
        };
        cpu::Bus::write(&mut bus, (0xFB << 13) | 0x10, 0x77);
        assert_eq!(
            bus.peek((0xF8 << 13) | 0x10),
            0x00,
            "SuperGrafx banks are distinct"
        );
    }

    #[test]
    fn boots_from_reset_vector_in_bank_zero() {
        // A ROM whose reset vector points at $E010.
        let mut rom = vec![0xEA; 0x2000];
        rom[0x1FFE] = 0x10;
        rom[0x1FFF] = 0xE0;
        let system = System::new(Cartridge::from_bytes(rom, Model::PcEngine).unwrap());
        assert_eq!(system.cpu().pc, 0xE010);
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
        assert_eq!(a.cpu().master_cycles(), b.cpu().master_cycles());
        assert_eq!(a.frame_count(), 5);
    }
}
