//! The whole console: owns every chip and steps them together.
//!
//! Design note: the CPU is the only bus master, so a single `Bus` struct owns
//! all memory-mapped devices (VDCs, VCE, VPC, PSG, I/O, card, and later the
//! CD-ROM unit) and the CPU borrows it mutably for each access. The timer and
//! interrupt controller are inside the HuC6280 and live in [`Cpu`].

use crate::cart::{Cartridge, Model};
use crate::cpu::{self, Cpu};
use crate::frame::Frame;
use crate::joypad::Joypad;
use crate::psg::Psg;
use crate::vce::Vce;
use crate::vdc::Vdc;

/// Master clock cycles per scanline and scanlines per frame (NTSC).
pub const MASTER_PER_LINE: u32 = 1365;
pub const LINES_PER_FRAME: u32 = 263;
pub const MASTER_PER_FRAME: u32 = MASTER_PER_LINE * LINES_PER_FRAME;

/// The scanlines shown in the output frame. With the usual VDC settings the
/// active display starts on line 20 and is 240 lines tall.
pub const FIRST_VISIBLE_LINE: u32 = 20;
pub const VISIBLE_LINES: u32 = 240;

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
    pub vdc: Vdc,
    pub vce: Vce,
    pub joypad: Joypad,
    pub psg: Psg,
    // Later milestones add: second VDC and VPC, CD-ROM.
}

/// Which device an I/O page offset selects.
enum IoTarget {
    Vdc(u8),
    Vce(u8),
    Psg(u8),
    Joypad,
    None,
}

impl Bus {
    pub fn new(cart: Cartridge) -> Self {
        let ram = vec![0; work_ram_size(cart.model())];
        let joypad = Joypad::new(cart.region());
        Self {
            cart,
            ram,
            vdc: Vdc::new(),
            vce: Vce::new(),
            joypad,
            psg: Psg::new(),
        }
    }

    fn ram_index(&self, bank: u8, offset: u16) -> usize {
        (usize::from(bank - 0xF8) * 0x2000 + usize::from(offset)) % self.ram.len()
    }

    fn io_target(&self, offset: u16) -> IoTarget {
        match offset {
            0x0000..=0x03FF => match self.cart.model() {
                Model::PcEngine => IoTarget::Vdc(offset as u8 & 3),
                // SuperGrafx: VDC1 at $00-$07, VPC at $08-$0F, VDC2 at $10-$17.
                // Only VDC1 is emulated so far.
                Model::SuperGrafx => match offset & 0x1F {
                    0x00..=0x07 => IoTarget::Vdc(offset as u8 & 3),
                    _ => IoTarget::None,
                },
            },
            0x0400..=0x07FF => IoTarget::Vce(offset as u8 & 7),
            0x0800..=0x0BFF => IoTarget::Psg(offset as u8 & 0x0F),
            0x1000..=0x13FF => IoTarget::Joypad,
            _ => IoTarget::None,
        }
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
        if addr >> 13 != 0xFF {
            return self.peek(addr);
        }
        match self.io_target((addr & 0x1FFF) as u16) {
            IoTarget::Vdc(port) => self.vdc.read(port),
            IoTarget::Vce(reg) => self.vce.read(reg),
            IoTarget::Joypad => self.joypad.read(),
            // The PSG is write-only (the CPU answers these reads itself).
            IoTarget::Psg(_) | IoTarget::None => 0xFF,
        }
    }

    fn write(&mut self, addr: u32, value: u8) {
        let bank = (addr >> 13) as u8;
        match bank {
            0xF8..=0xFB => {
                let i = self.ram_index(bank, (addr & 0x1FFF) as u16);
                self.ram[i] = value;
            }
            0xFF => match self.io_target((addr & 0x1FFF) as u16) {
                IoTarget::Vdc(port) => self.vdc.write(port, value),
                IoTarget::Vce(reg) => self.vce.write(reg, value),
                IoTarget::Psg(reg) => self.psg.write(reg, value),
                IoTarget::Joypad => self.joypad.write(value),
                IoTarget::None => {}
            },
            _ => {}
        }
    }

    fn irq_lines(&mut self) -> u8 {
        if self.vdc.irq() { cpu::IRQ1 } else { 0 }
    }
}

pub struct System {
    cpu: Cpu,
    bus: Bus,
    frame: Frame,
    frame_count: u64,
    /// Current scanline, and master cycles elapsed within it.
    line: u32,
    line_pos: u32,
    line_drawn: bool,
    /// Master cycles into the current line at which its display starts.
    draw_at: u32,
    line_buffer: Vec<u16>,
}

impl System {
    pub fn new(cart: Cartridge) -> Self {
        let mut bus = Bus::new(cart);
        let mut cpu = Cpu::new();
        cpu.reset(&mut bus);
        let mut system = Self {
            cpu,
            bus,
            frame: Frame::new(256, VISIBLE_LINES as usize),
            frame_count: 0,
            line: 0,
            line_pos: 0,
            line_drawn: false,
            draw_at: 0,
            line_buffer: Vec::new(),
        };
        system.begin_frame();
        system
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

    /// Current scanline (0 = start of vertical sync).
    pub fn line(&self) -> u32 {
        self.line
    }

    /// Master cycles into the current scanline, and the point at which its
    /// display starts (and the line is drawn).
    pub fn line_position(&self) -> (u32, u32) {
        (self.line_pos, self.draw_at)
    }

    /// Sets the buttons held on pad `index` (0 = player 1, up to 4 through
    /// the multitap); see [`crate::joypad::buttons`].
    pub fn set_pad(&mut self, index: usize, pressed: u8) {
        self.bus.joypad.set_pad(index, pressed);
    }

    /// Attaches or removes the five-player multitap (attached by default).
    pub fn set_multitap(&mut self, attached: bool) {
        self.bus.joypad.set_multitap(attached);
    }

    /// Reads a logical address through the current MPRs, without side effects.
    pub fn peek_logical(&self, addr: u16) -> u8 {
        self.bus.peek(self.cpu.physical(addr))
    }

    /// Runs one CPU instruction (or interrupt entry) and advances video
    /// timing by the time it took. Returns true if a frame was completed.
    pub fn step_instruction(&mut self) -> bool {
        let cycles = self.cpu.step(&mut self.bus);
        self.advance(cycles)
    }

    /// Emulates until the current frame is complete.
    pub fn run_frame(&mut self) {
        while !self.step_instruction() {}
    }

    fn begin_frame(&mut self) {
        self.bus.vdc.begin_frame();
        let width = self.bus.vce.dot_clock().output_width();
        self.frame.resize(width, VISIBLE_LINES as usize);
        self.begin_line(0);
    }

    /// Starts a scanline at the VDC's raster interrupt point. The line is
    /// drawn once the horizontal blank (whose length the VDC registers and dot
    /// clock set) has passed, so the CPU can change registers for it first.
    fn begin_line(&mut self, line: u32) {
        self.bus.vdc.begin_line(line);
        let dot = self.bus.vce.dot_clock().master_per_dot();
        self.draw_at = (self.bus.vdc.hblank_dots() * dot).min(MASTER_PER_LINE - 1);
    }

    /// Moves the beam forward by `master` cycles: each line's picture is drawn
    /// once the horizontal blank has passed, and each new line starts by
    /// updating the VDC's counters (which may raise interrupts).
    fn advance(&mut self, master: u32) -> bool {
        self.bus.psg.run(master);
        self.line_pos += master;
        let mut frame_done = false;
        loop {
            if !self.line_drawn && self.line_pos >= self.draw_at {
                self.line_drawn = true;
                self.bus.vdc.begin_display_period();
                if (FIRST_VISIBLE_LINE..FIRST_VISIBLE_LINE + VISIBLE_LINES).contains(&self.line) {
                    self.draw_line((self.line - FIRST_VISIBLE_LINE) as usize);
                }
            }
            if self.line_pos < MASTER_PER_LINE {
                return frame_done;
            }
            self.line_pos -= MASTER_PER_LINE;
            self.line_drawn = false;
            self.line += 1;
            if self.line == LINES_PER_FRAME {
                self.line = 0;
                self.frame_count += 1;
                frame_done = true;
                self.begin_frame();
            } else {
                self.begin_line(self.line);
            }
        }
    }

    /// Draws one output row: the VDC's active display centred in the frame,
    /// with the overscan colour around it.
    fn draw_line(&mut self, row: usize) {
        let width = self.frame.width();
        let pixels = &mut self.frame.pixels_mut()[row * width..(row + 1) * width];
        let vce = &self.bus.vce;
        if !self.bus.vdc.in_display() {
            pixels.fill(vce.overscan());
            return;
        }
        self.bus.vdc.render_line(&mut self.line_buffer);
        let active = self.line_buffer.len();
        // Offset of the active area within the row; negative crops it.
        let left = (width as isize - active as isize) / 2;
        for (x, px) in pixels.iter_mut().enumerate() {
            let src = x as isize - left;
            *px = if (0..active as isize).contains(&src) {
                vce.rgb(self.line_buffer[src as usize])
            } else {
                vce.overscan()
            };
        }
    }

    /// Moves the audio produced so far into `out`: interleaved stereo
    /// samples in -1..1 at [`crate::psg::SAMPLE_RATE`].
    pub fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.bus.psg.drain_samples(out);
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
        let mut bus = Bus::new(cart(Model::PcEngine));
        cpu::Bus::write(&mut bus, (0xFB << 13) | 0x10, 0x77);
        assert_eq!(bus.peek((0xF8 << 13) | 0x10), 0x77);

        let mut bus = Bus::new(cart(Model::SuperGrafx));
        cpu::Bus::write(&mut bus, (0xFB << 13) | 0x10, 0x77);
        assert_eq!(
            bus.peek((0xF8 << 13) | 0x10),
            0x00,
            "SuperGrafx banks are distinct"
        );
    }

    #[test]
    fn vdc_is_mirrored_through_the_first_kilobyte() {
        let mut bus = Bus::new(cart(Model::PcEngine));
        // Select register 5 (CR) through a mirror and enable vblank interrupts.
        cpu::Bus::write(&mut bus, 0x1F_E000 | 0x3FC, 5);
        cpu::Bus::write(&mut bus, 0x1F_E000 | 0x002, 0x08);
        bus.vdc.begin_frame();
        for line in 0..LINES_PER_FRAME {
            bus.vdc.begin_line(line);
        }
        assert_eq!(cpu::Bus::irq_lines(&mut bus), cpu::IRQ1);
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

    #[test]
    fn a_frame_produces_a_frame_of_audio() {
        let mut system = System::new(cart(Model::PcEngine));
        let mut audio = Vec::new();
        for _ in 0..60 {
            system.run_frame();
        }
        system.drain_audio(&mut audio);
        // 60 frames at 59.826 Hz = 1.003 s of 48 kHz stereo.
        let expected = 2.0 * 48_000.0 * 60.0 / 59.826;
        assert!(
            (audio.len() as f64 - expected).abs() < 4.0,
            "{}",
            audio.len()
        );
    }

    #[test]
    fn a_frame_is_one_frame_of_cycles() {
        let mut system = System::new(cart(Model::PcEngine));
        system.run_frame();
        let ran = system.cpu().master_cycles() as i64;
        assert!((ran - i64::from(MASTER_PER_FRAME)).abs() < 100);
    }
}
