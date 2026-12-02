//! HuC6280 CPU: a 65C02 core extended with an MMU, a timer, an interrupt
//! controller, block-transfer and VDC-store instructions, and a speed switch.
//!
//! The PSG is also on the HuC6280 die but lives on the [`Bus`] because nothing
//! in the CPU depends on it.
//!
//! Addresses:
//! - *logical*: the 16-bit address an instruction uses.
//! - *physical*: 21 bits, `MPR[logical >> 13] << 13 | (logical & 0x1FFF)`.
//!
//! The zero page and stack live at logical $2000 and $2100 (normally mapped to
//! work RAM through MPR1), not at $0000 and $0100 as on a 6502.

mod disasm;
mod execute;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vector_tests;

pub use disasm::{Instruction, disassemble};

/// Memory and devices outside the CPU, addressed physically.
pub trait Bus {
    fn read(&mut self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, value: u8);
    /// External interrupt request lines: [`IRQ2`] (CD-ROM / expansion) and [`IRQ1`] (VDC).
    fn irq_lines(&mut self) -> u8;

    /// A write by ST0/ST1/ST2 to VDC port `port` (0, 2 or 3). These always
    /// reach a VDC whatever the MPRs say; on a SuperGrafx the VPC chooses
    /// which one. By default this is an ordinary write to the I/O page.
    fn write_vdc_direct(&mut self, port: u8, value: u8) {
        self.write(IO_PAGE | u32::from(port), value);
    }
}

/// Interrupt sources, as bits of the controller's request/disable registers.
pub const IRQ2: u8 = 0x01;
pub const IRQ1: u8 = 0x02;
pub const TIQ: u8 = 0x04;

/// Status flags.
pub mod flags {
    pub const C: u8 = 0x01;
    pub const Z: u8 = 0x02;
    pub const I: u8 = 0x04;
    pub const D: u8 = 0x08;
    /// Only ever appears in the copy of P pushed by PHP and BRK.
    pub const B: u8 = 0x10;
    /// Memory-operation flag: the next ORA/AND/EOR/ADC targets zero page [X] instead of A.
    pub const T: u8 = 0x20;
    pub const V: u8 = 0x40;
    pub const N: u8 = 0x80;
}

/// Vectors (logical addresses, read through MPR7).
const VEC_IRQ2_BRK: u16 = 0xFFF6;
const VEC_IRQ1: u16 = 0xFFF8;
const VEC_TIMER: u16 = 0xFFFA;
const VEC_RESET: u16 = 0xFFFE;

/// The I/O page is physical bank $FF.
const IO_PAGE: u32 = 0x1F_E000;
/// Master clock (21.477 MHz) cycles per CPU cycle at each speed.
const MASTER_PER_CYCLE_FAST: u32 = 3;
const MASTER_PER_CYCLE_SLOW: u32 = 12;
/// The timer decrements once per 1024 fast-speed CPU cycles, whatever the CPU speed.
const MASTER_PER_TIMER_TICK: u32 = 1024 * MASTER_PER_CYCLE_FAST;
/// CPU cycles taken to enter an interrupt handler.
const INTERRUPT_CYCLES: u32 = 8;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Timer {
    reload: u8,
    counter: u8,
    enabled: bool,
    /// Master cycles accumulated toward the next decrement.
    prescaler: u32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Cpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    /// Status register. B is never stored here; T is.
    pub p: u8,
    pub pc: u16,
    /// Memory-mapping registers: physical bank for each 8 KiB logical window.
    pub mpr: [u8; 8],
    high_speed: bool,
    timer: Timer,
    /// Pending timer interrupt, cleared by writing $1403.
    timer_irq: bool,
    /// Interrupt disable mask ($1402).
    irq_disable: u8,
    /// The I flag as seen by the interrupt poll (lags I by one instruction
    /// after CLI, SEI and PLP).
    irq_masked: bool,
    /// Last value written to (or read from) the internal I/O registers. Reads
    /// of write-only or partly-defined bits return it.
    io_buffer: u8,
    /// Extra CPU cycles accumulated while executing the current instruction.
    extra_cycles: u32,
    /// Base cycles of the instruction being executed, for placing reads
    /// within it (see `read_timer`).
    #[serde(skip)]
    instruction_cycles: u32,
    /// The vector of the interrupt the last step entered, for the frame log.
    #[serde(skip)]
    entered: Option<u16>,
    /// Total master clock cycles since power-on.
    master_cycles: u64,
    zp_base: u16,
    stack_base: u16,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            a: 0,
            x: 0,
            y: 0,
            s: 0xFF,
            p: flags::I,
            pc: 0,
            // Only MPR7 has a defined power-on value; the rest are set by
            // software. These are deterministic stand-ins.
            mpr: [0xFF, 0xF8, 0, 0, 0, 0, 0, 0],
            high_speed: false,
            timer: Timer::default(),
            timer_irq: false,
            irq_disable: 0,
            irq_masked: true,
            io_buffer: 0,
            extra_cycles: 0,
            instruction_cycles: 0,
            entered: None,
            master_cycles: 0,
            zp_base: 0x2000,
            stack_base: 0x2100,
        }
    }

    /// Performs a reset: maps bank 0 at $E000, enters slow mode with
    /// interrupts disabled and jumps through the reset vector.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.mpr[7] = 0;
        self.p = flags::I;
        self.irq_masked = true;
        self.high_speed = false;
        self.timer = Timer::default();
        self.timer_irq = false;
        self.irq_disable = 0;
        self.pc = self.read16(bus, VEC_RESET);
    }

    pub fn high_speed(&self) -> bool {
        self.high_speed
    }

    pub fn master_cycles(&self) -> u64 {
        self.master_cycles
    }

    /// Translates a logical address to a physical one through the MPRs.
    #[inline]
    pub fn physical(&self, addr: u16) -> u32 {
        (u32::from(self.mpr[usize::from(addr >> 13)]) << 13) | u32::from(addr & 0x1FFF)
    }

    /// The vector of the interrupt handler the last [`Cpu::step`] entered,
    /// if it entered one.
    pub fn entered_interrupt(&self) -> Option<u16> {
        self.entered
    }

    /// Runs one instruction, or enters one interrupt handler, and returns the
    /// master clock cycles it took.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        self.extra_cycles = 0;
        self.entered = None;
        let cycles = if let Some(vector) = self.pending_interrupt(bus) {
            self.enter_interrupt(bus, vector, false);
            self.entered = Some(vector);
            INTERRUPT_CYCLES
        } else {
            let opcode = self.fetch(bus);
            // T applies to exactly one instruction; SET re-arms it.
            let t = self.p & flags::T != 0;
            self.p &= !flags::T;
            let i_before = self.p & flags::I != 0;
            self.instruction_cycles = u32::from(execute::CYCLES[usize::from(opcode)]);
            self.execute(bus, opcode, t);
            // Interrupts are polled during an instruction's last cycle. CLI,
            // SEI, PLP and RTI change I after that poll, so the next
            // instruction still runs under the old setting. (For RTI this
            // means one instruction of the interrupted code always runs
            // before a still-pending interrupt is taken again; Maniac Pro
            // Wres relies on it to make progress when its timer handler is
            // re-entered.)
            self.irq_masked = match opcode {
                0x58 | 0x78 | 0x28 | 0x40 => i_before,
                _ => self.p & flags::I != 0,
            };
            u32::from(execute::CYCLES[usize::from(opcode)])
        } + self.extra_cycles;

        let per = if self.high_speed {
            MASTER_PER_CYCLE_FAST
        } else {
            MASTER_PER_CYCLE_SLOW
        };
        let master = cycles * per;
        self.tick_timer(master);
        self.master_cycles += u64::from(master);
        master
    }

    // --- interrupts ---------------------------------------------------------

    fn requested_irqs<B: Bus>(&self, bus: &mut B) -> u8 {
        let timer = if self.timer_irq { TIQ } else { 0 };
        (bus.irq_lines() & (IRQ1 | IRQ2)) | timer
    }

    fn pending_interrupt<B: Bus>(&self, bus: &mut B) -> Option<u16> {
        if self.irq_masked {
            return None;
        }
        let active = self.requested_irqs(bus) & !self.irq_disable;
        // Priority: timer, then IRQ1, then IRQ2.
        if active & TIQ != 0 {
            Some(VEC_TIMER)
        } else if active & IRQ1 != 0 {
            Some(VEC_IRQ1)
        } else if active & IRQ2 != 0 {
            Some(VEC_IRQ2_BRK)
        } else {
            None
        }
    }

    /// Pushes PC and P, then jumps through `vector`. BRK sets B in the pushed P.
    fn enter_interrupt<B: Bus>(&mut self, bus: &mut B, vector: u16, brk: bool) {
        let [lo, hi] = self.pc.to_le_bytes();
        self.push(bus, hi);
        self.push(bus, lo);
        let pushed = if brk { self.p | flags::B } else { self.p };
        self.push(bus, pushed);
        self.p = (self.p | flags::I) & !(flags::D | flags::T);
        self.irq_masked = true;
        self.pc = self.read16(bus, vector);
    }

    // --- timer --------------------------------------------------------------

    fn tick_timer(&mut self, master: u32) {
        if !self.timer.enabled {
            return;
        }
        self.timer.prescaler += master;
        while self.timer.prescaler >= MASTER_PER_TIMER_TICK {
            self.timer.prescaler -= MASTER_PER_TIMER_TICK;
            if self.timer.counter == 0 {
                self.timer.counter = self.timer.reload;
                self.timer_irq = true;
            } else {
                self.timer.counter -= 1;
            }
        }
    }

    /// The downcounter as a read sees it. The timer advances after each
    /// instruction, but a read happens on the instruction's last cycle, so
    /// a tick earlier in the instruction is already visible. A borrow that
    /// lands on the read cycle itself shows the 7-bit wrap ($7F) before the
    /// reload value arrives: the manual warns that a read "can become
    /// invalid" and should be done twice. Battle Royale polls the counter
    /// with reload 0 until it reads non-zero, and only gets out this way.
    fn read_timer(&self) -> u8 {
        let t = &self.timer;
        if !t.enabled {
            return t.counter & 0x7F;
        }
        let per = if self.high_speed {
            MASTER_PER_CYCLE_FAST
        } else {
            MASTER_PER_CYCLE_SLOW
        };
        let read_end = (self.instruction_cycles + self.extra_cycles).max(1) * per;
        let read_start = read_end - per;
        let tick_at = MASTER_PER_TIMER_TICK - t.prescaler;
        if tick_at > read_end {
            t.counter & 0x7F
        } else if t.counter != 0 {
            (t.counter - 1) & 0x7F
        } else if tick_at > read_start {
            0x7F
        } else {
            t.reload & 0x7F
        }
    }

    // --- memory -------------------------------------------------------------

    /// At high speed the VDC and VCE ($0000-$07FF of the I/O page) cannot
    /// keep up with the CPU, which waits one extra cycle per access.
    #[inline]
    fn video_wait(&mut self, addr: u32) {
        if self.high_speed && addr & 0x1FFF < 0x0800 {
            self.extra_cycles += 1;
        }
    }

    fn read_physical<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u8 {
        if addr < IO_PAGE {
            return bus.read(addr);
        }
        self.video_wait(addr);
        let value = match addr & 0x1FFF {
            // PSG registers are write-only.
            0x0800..=0x0BFF => return self.io_buffer,
            0x0C00..=0x0FFF => self.read_timer() | (self.io_buffer & 0x80),
            0x1000..=0x13FF => bus.read(addr),
            0x1400..=0x17FF => match addr & 3 {
                2 => self.irq_disable | (self.io_buffer & 0xF8),
                3 => self.requested_irqs(bus) | (self.io_buffer & 0xF8),
                _ => self.io_buffer,
            },
            _ => return bus.read(addr),
        };
        self.io_buffer = value;
        value
    }

    fn write_physical<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u8) {
        if addr < IO_PAGE {
            return bus.write(addr, value);
        }
        self.video_wait(addr);
        let offset = addr & 0x1FFF;
        if (0x0800..0x1800).contains(&offset) {
            self.io_buffer = value;
        }
        match offset {
            0x0C00..=0x0FFF => {
                if addr & 1 == 0 {
                    self.timer.reload = value & 0x7F;
                } else {
                    let enable = value & 1 != 0;
                    if enable && !self.timer.enabled {
                        self.timer.counter = self.timer.reload;
                        self.timer.prescaler = 0;
                    }
                    self.timer.enabled = enable;
                }
            }
            0x1400..=0x17FF => match addr & 3 {
                2 => self.irq_disable = value & 0x07,
                3 => self.timer_irq = false,
                _ => {}
            },
            _ => bus.write(addr, value),
        }
    }

    #[inline]
    fn read<B: Bus>(&mut self, bus: &mut B, addr: u16) -> u8 {
        self.read_physical(bus, self.physical(addr))
    }

    #[inline]
    fn write<B: Bus>(&mut self, bus: &mut B, addr: u16, value: u8) {
        self.write_physical(bus, self.physical(addr), value);
    }

    fn read16<B: Bus>(&mut self, bus: &mut B, addr: u16) -> u16 {
        let lo = self.read(bus, addr);
        let hi = self.read(bus, addr.wrapping_add(1));
        u16::from_le_bytes([lo, hi])
    }

    #[inline]
    fn zp_addr(&self, offset: u8) -> u16 {
        self.zp_base | u16::from(offset)
    }

    /// Reads a 16-bit pointer from the zero page, wrapping within it.
    fn read_zp16<B: Bus>(&mut self, bus: &mut B, offset: u8) -> u16 {
        let lo = self.read(bus, self.zp_addr(offset));
        let hi = self.read(bus, self.zp_addr(offset.wrapping_add(1)));
        u16::from_le_bytes([lo, hi])
    }

    #[inline]
    fn fetch<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let value = self.read(bus, self.pc);
        self.pc = self.pc.wrapping_add(1);
        value
    }

    fn fetch16<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        u16::from_le_bytes([lo, hi])
    }

    fn push<B: Bus>(&mut self, bus: &mut B, value: u8) {
        self.write(bus, self.stack_base | u16::from(self.s), value);
        self.s = self.s.wrapping_sub(1);
    }

    fn pull<B: Bus>(&mut self, bus: &mut B) -> u8 {
        self.s = self.s.wrapping_add(1);
        self.read(bus, self.stack_base | u16::from(self.s))
    }
}
