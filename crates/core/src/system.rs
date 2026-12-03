//! The whole console: owns every chip and steps them together.
//!
//! Design note: the CPU is the only bus master, so a single `Bus` struct owns
//! all memory-mapped devices (VDCs, VCE, VPC, PSG, I/O, card, and later the
//! CD-ROM unit) and the CPU borrows it mutably for each access. The timer and
//! interrupt controller are inside the HuC6280 and live in [`Cpu`].

use crate::arcade::ArcadeCard;
use crate::bram::BackupRam;
use crate::cart::{Cartridge, Hardware, Model};
use crate::cd::CdUnit;
use crate::colours::Colours;
use crate::cpu::{self, Cpu};
use crate::disc::Disc;
use crate::frame::Frame;
use crate::joypad::Joypad;
use crate::psg::Psg;
use crate::state_codec;
use crate::trace::{Entry, Event, Trace};
use crate::vce::{DotClock, Vce};
use crate::vdc::{Layers, Vdc};
use crate::vpc::Vpc;
use std::sync::Arc;

/// Master clock cycles per scanline and scanlines per frame (NTSC).
pub const MASTER_PER_LINE: u32 = 1365;

/// Master cycles past the end of the horizontal blank (as the VDC registers
/// set it) at which a line's scroll, control and colour registers are
/// sampled and the line drawn; in effect, how much earlier than that the
/// raster interrupt arrives. A CPU write counts as before it if its
/// instruction starts before it. Vertical blank is still signalled at the
/// end of the blank ([`crate::vdc::Vdc::end_hblank`]).
///
/// No documented figure was found, so this is calibrated on raster
/// handlers. They write the scroll registers in pairs, BYR and BXR a few
/// dozen cycles apart, and the pair must land on the same line: Street
/// Fighter II' writes BYR about 340 master cycles after its interrupt and
/// BXR 60 later, so sampling right at the end of the blank (352 cycles in
/// at 5 MHz) split them, drawing a torn row under its HUD and making the
/// split jump a line whenever the handler started late. Logging every
/// BYR/BXR pair over the card collection, 240 splits the fewest (25 games
/// at 1% or more of their pairs, against 68 with no delay; none at
/// 10 MHz, including uprough's hardware-tested demos). Above about 245 the
/// English translation of Street Fighter II' splits its pairs, and above
/// about 356 Gradius's title text moves up a line. Street Fighter II's
/// writes held up past 240 by its sound-timer interrupt (under 1%) still
/// miss.
pub const LINE_SAMPLE_DELAY: u32 = 240;
/// Where the output frame's left edge falls, in master cycles from the
/// fixed reference that a line's display start delay (HDS) counts from. The
/// frame is 1024 master cycles wide at every dot clock (256 / 341 / 512
/// dots).
///
/// Calibrated on the game library: with the picture starting
/// [`output_delay`] after the HDS delay, 402 of 417 surveyed cards centre
/// their picture at the same place, 672 cycles, at both 5 and 7 MHz (e.g.
/// HDS 2 with a 256-dot display, HDS 5 with 320 dots, HDS 3 with 352), and
/// the rest within 8 dots. This window is centred there, so those games
/// fill the frame as they always have and the others move as their
/// registers say.
const WINDOW_START: i64 = 160;

/// Master cycles between the end of the HDS delay and the first dot
/// appearing on screen. Not documented, so calibrated on software:
///
/// - 5 and 7 MHz: 16 dots (64 and 48 cycles), the one value that puts the
///   common commercial settings at the same place on screen.
/// - 10 MHz: no commercial card uses it, but three hardware-tested sources
///   agree. Chris Covell's demos and Artemio Urbina's 240p Test Suite (its
///   512-dot screens) both use HDS 11 with 512 dots, and Touko's SuperGrafx
///   programs HDS 10. -32 cycles centres HDS 11 like the commercial games
///   (HDS 10 lands 8 dots left of it). Following the 5 and 7 MHz pattern
///   instead (16 dots, +32 cycles) put all of them 32 dots right of centre,
///   cutting off their right edge.
fn output_delay(clock: DotClock) -> i64 {
    match clock {
        DotClock::Mhz5 => 64,
        DotClock::Mhz7 => 48,
        DotClock::Mhz10 => -32,
    }
}

/// Offset of the active display within an output row (negative crops it),
/// for a display start delay of `start_dots`.
fn picture_left(start_dots: u32, clock: DotClock) -> isize {
    let dot = i64::from(clock.master_per_dot());
    let start = i64::from(start_dots) * dot + output_delay(clock);
    ((start - WINDOW_START) / dot) as isize
}
pub const LINES_PER_FRAME: u32 = 263;
pub const MASTER_PER_FRAME: u32 = MASTER_PER_LINE * LINES_PER_FRAME;

/// The scanlines shown in the output frame. With the usual VDC settings the
/// active display starts on line 20 and is 240 lines tall.
pub const FIRST_VISIBLE_LINE: u32 = 20;
pub const VISIBLE_LINES: u32 = 240;

/// Save state header: magic, then format version and card CRC-32.
const STATE_MAGIC: [u8; 4] = *b"SGXS";
/// Bumped whenever the saved machine layout changes: the encoding
/// ([`crate::state_codec`]) stores fields in order with no names, so
/// `#[serde(default)]` cannot keep old states loadable, and a state from
/// another layout must be refused.
const STATE_VERSION: u32 = 5;

#[derive(Debug, PartialEq, Eq)]
pub enum StateError {
    NotAState,
    /// Made by a different (incompatible) version of the emulator.
    Version(u32),
    /// Made with a different card.
    OtherCard,
    Corrupt,
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::NotAState => f.write_str("not a save state"),
            StateError::Version(v) => write!(f, "save state format {v} is not supported"),
            StateError::OtherCard => f.write_str("save state is for a different game"),
            StateError::Corrupt => f.write_str("save state is damaged"),
        }
    }
}

impl std::error::Error for StateError {}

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
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Bus {
    pub cart: Cartridge,
    #[serde(with = "crate::state_codec::bytes")]
    pub ram: Vec<u8>,
    /// The (first) VDC.
    pub vdc: Vdc,
    /// SuperGrafx only: the second VDC and the priority controller.
    pub sgx: Option<SuperGrafxVideo>,
    pub vce: Vce,
    pub joypad: Joypad,
    pub psg: Psg,
    /// Backup RAM at bank $F7 (present unless removed with
    /// [`System::set_backup_ram_present`]).
    pub bram: Option<BackupRam>,
    /// The CD-ROM² unit, when attached ([`System::attach_cd`]).
    pub cd: Option<CdUnit>,
    /// The Arcade Card, when attached ([`System::attach_arcade_card`]).
    pub arcade: Option<ArcadeCard>,
    /// Whether writes are noted for the frame log, and those noted during
    /// the current instruction (see [`crate::trace`]).
    #[serde(skip)]
    tracing: bool,
    #[serde(skip)]
    noted: Vec<Event>,
}

/// The SuperGrafx's extra video hardware.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SuperGrafxVideo {
    pub vdc2: Vdc,
    pub vpc: Vpc,
}

/// Which device an I/O page offset selects.
enum IoTarget {
    Vdc(u8),
    Vdc2(u8),
    Vpc(u8),
    Vce(u8),
    Psg(u8),
    Joypad,
    /// CD-ROM interface registers ($1800-$1BFF).
    Cd(u16),
    /// Arcade Card registers ($1A00-$1AFF), when one is attached.
    Arcade(u8),
    None,
}

impl Bus {
    pub fn new(cart: Cartridge) -> Self {
        let ram = vec![0; work_ram_size(cart.model())];
        let joypad = Joypad::new(cart.region());
        let sgx = (cart.model() == Model::SuperGrafx).then(|| SuperGrafxVideo {
            vdc2: Vdc::new(),
            vpc: Vpc::new(),
        });
        Self {
            cart,
            ram,
            vdc: Vdc::new(),
            sgx,
            vce: Vce::new(),
            joypad,
            psg: Psg::new(),
            bram: Some(BackupRam::new()),
            cd: None,
            arcade: None,
            tracing: false,
            noted: Vec::new(),
        }
    }

    /// Notes a write to a VDC's port 2 or 3 for the frame log. VRAM data
    /// writes are left out: uploads would swamp the log.
    fn note_vdc_write(&mut self, chip: u8, port: u8) {
        if !self.tracing || port & 3 < 2 {
            return;
        }
        let vdc = match chip {
            0 => &self.vdc,
            _ => match &self.sgx {
                Some(s) => &s.vdc2,
                None => return,
            },
        };
        let reg = vdc.selected_register();
        if reg == 2 {
            return;
        }
        self.noted.push(Event::VdcRegister {
            chip,
            reg: reg as u8,
            value: vdc.registers()[reg],
            high: port & 3 == 3,
        });
    }

    /// Notes a VCE write for the frame log (made before the write, so the
    /// colour index is the one written).
    fn note_vce_write(&mut self, reg: u8, value: u8) {
        if !self.tracing {
            return;
        }
        match reg & 7 {
            0 => self.noted.push(Event::VceControl { value }),
            4 | 5 => {
                let index = self.vce.colour_address();
                let old = self.vce.colour(index);
                let value = if reg & 7 == 4 {
                    (old & 0x100) | u16::from(value)
                } else {
                    (old & 0xFF) | (u16::from(value & 1) << 8)
                };
                self.noted.push(Event::VceColour { index, value });
            }
            _ => {}
        }
    }

    fn ram_index(&self, bank: u8, offset: u16) -> usize {
        (usize::from(bank - 0xF8) * 0x2000 + usize::from(offset)) % self.ram.len()
    }

    fn io_target(&self, offset: u16) -> IoTarget {
        match offset {
            0x0000..=0x03FF => match self.cart.model() {
                Model::PcEngine => IoTarget::Vdc(offset as u8 & 3),
                // SuperGrafx: VDC1 at $00-$07, VPC at $08-$0F, VDC2 at
                // $10-$17, nothing at $18-$1F; repeated every 32 bytes.
                Model::SuperGrafx => match offset & 0x1F {
                    0x00..=0x07 => IoTarget::Vdc(offset as u8 & 3),
                    0x08..=0x0F => IoTarget::Vpc(offset as u8 & 7),
                    0x10..=0x17 => IoTarget::Vdc2(offset as u8 & 3),
                    _ => IoTarget::None,
                },
            },
            0x0400..=0x07FF => IoTarget::Vce(offset as u8 & 7),
            0x0800..=0x0BFF => IoTarget::Psg(offset as u8 & 0x0F),
            0x1000..=0x13FF => IoTarget::Joypad,
            0x1A00..=0x1AFF if self.arcade.is_some() => IoTarget::Arcade(offset as u8),
            0x1800..=0x1BFF => IoTarget::Cd(offset),
            _ => IoTarget::None,
        }
    }

    /// Reads without side effects, for debuggers and disassembly.
    pub fn peek(&self, addr: u32) -> u8 {
        let bank = (addr >> 13) as u8;
        let offset = (addr & 0x1FFF) as u16;
        match bank {
            0x00..=0x7F => self.cart.read(bank, offset),
            0xF7 => self.bram.as_ref().map_or(0xFF, |b| b.read(offset)),
            0x80..=0x87 => self.cd.as_ref().map_or(0xFF, |cd| {
                cd.ram[usize::from(bank - 0x80) * 0x2000 + usize::from(offset)]
            }),
            0xF8..=0xFB => self.ram[self.ram_index(bank, offset)],
            _ => 0xFF,
        }
    }
}

impl cpu::Bus for Bus {
    fn read(&mut self, addr: u32) -> u8 {
        let bank = (addr >> 13) as u8;
        if let (0x40..=0x43, Some(arcade)) = (bank, &mut self.arcade) {
            return arcade.read_port(usize::from(bank - 0x40));
        }
        if bank != 0xFF {
            return self.peek(addr);
        }
        match self.io_target((addr & 0x1FFF) as u16) {
            IoTarget::Vdc(port) => self.vdc.read(port),
            IoTarget::Vdc2(port) => self.sgx.as_mut().map_or(0xFF, |s| s.vdc2.read(port)),
            IoTarget::Vpc(reg) => self.sgx.as_ref().map_or(0xFF, |s| s.vpc.read(reg)),
            IoTarget::Vce(reg) => self.vce.read(reg),
            IoTarget::Joypad => self.joypad.read(),
            IoTarget::Arcade(reg) => self.arcade.as_mut().map_or(0xFF, |a| a.read(reg)),
            IoTarget::Cd(offset) => {
                // The backup RAM's lock shares these ports with the CD
                // interface, so both see every access: reading $1803 locks
                // it whether or not a CD unit answers the read.
                let bram = self.bram.as_mut().map_or(0xFF, |b| b.read_control(offset));
                match &mut self.cd {
                    Some(cd) => cd.read(offset),
                    None => bram,
                }
            }
            // The PSG is write-only (the CPU answers these reads itself).
            IoTarget::Psg(_) | IoTarget::None => 0xFF,
        }
    }

    fn write(&mut self, addr: u32, value: u8) {
        let bank = (addr >> 13) as u8;
        match bank {
            0x40..=0x43 if self.arcade.is_some() => {
                if let Some(arcade) = &mut self.arcade {
                    arcade.write_port(usize::from(bank - 0x40), value);
                }
            }
            0x00..=0x7F => self.cart.write(bank, (addr & 0x1FFF) as u16, value),
            0xF7 => {
                if let Some(b) = &mut self.bram {
                    b.write((addr & 0x1FFF) as u16, value);
                }
            }
            0x80..=0x87 => {
                if let Some(cd) = &mut self.cd {
                    cd.ram[usize::from(bank - 0x80) * 0x2000 + (addr & 0x1FFF) as usize] = value;
                }
            }
            0xF8..=0xFB => {
                let i = self.ram_index(bank, (addr & 0x1FFF) as u16);
                self.ram[i] = value;
            }
            0xFF => match self.io_target((addr & 0x1FFF) as u16) {
                IoTarget::Vdc(port) => {
                    self.vdc.write(port, value);
                    self.note_vdc_write(0, port);
                }
                IoTarget::Vdc2(port) => {
                    if let Some(s) = &mut self.sgx {
                        s.vdc2.write(port, value);
                    }
                    self.note_vdc_write(1, port);
                }
                IoTarget::Vpc(reg) => {
                    if let Some(s) = &mut self.sgx {
                        s.vpc.write(reg, value);
                        if self.tracing {
                            self.noted.push(Event::Vpc { reg, value });
                        }
                    }
                }
                IoTarget::Vce(reg) => {
                    self.note_vce_write(reg, value);
                    self.vce.write(reg, value);
                }
                IoTarget::Psg(reg) => self.psg.write(reg, value),
                IoTarget::Joypad => self.joypad.write(value),
                IoTarget::Arcade(reg) => {
                    if let Some(a) = &mut self.arcade {
                        a.write(reg, value);
                    }
                }
                IoTarget::Cd(offset) => {
                    // As for reads: writing $1807 unlocks the backup RAM, and
                    // the CD interface sees the same write.
                    if let Some(b) = &mut self.bram {
                        b.write_control(offset, value);
                    }
                    if let Some(cd) = &mut self.cd {
                        cd.write(offset, value);
                    }
                }
                IoTarget::None => {}
            },
            _ => {}
        }
    }

    fn irq_lines(&mut self) -> u8 {
        // Both VDCs drive the IRQ1 line.
        let vdc2 = self.sgx.as_ref().is_some_and(|s| s.vdc2.irq());
        let irq1 = if self.vdc.irq() || vdc2 { cpu::IRQ1 } else { 0 };
        let irq2 = if self.cd.as_ref().is_some_and(CdUnit::irq) {
            cpu::IRQ2
        } else {
            0
        };
        irq1 | irq2
    }

    fn write_vdc_direct(&mut self, port: u8, value: u8) {
        match &mut self.sgx {
            Some(s) if s.vpc.st_to_vdc2() => {
                s.vdc2.write(port, value);
                self.note_vdc_write(1, port);
            }
            _ => {
                self.vdc.write(port, value);
                self.note_vdc_write(0, port);
            }
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct System {
    cpu: Cpu,
    bus: Bus,
    frame: Frame,
    frame_count: u64,
    /// Current scanline, and master cycles elapsed within it.
    line: u32,
    line_pos: u32,
    line_drawn: bool,
    /// Master cycles into the current line at which the horizontal blank
    /// ends, and whether it has.
    blank_end_at: u32,
    blank_ended: bool,
    /// Master cycles into the current line at which it is drawn.
    draw_at: u32,
    #[serde(skip)]
    line_buffer: Vec<u16>,
    #[serde(skip)]
    layers: [Vec<Layers>; 2],
    /// The frame log, while enabled (see [`crate::trace`]).
    #[serde(skip)]
    trace: Option<Trace>,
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
            blank_end_at: 0,
            blank_ended: false,
            draw_at: 0,
            line_buffer: Vec::new(),
            layers: Default::default(),
            trace: None,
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

    /// Master cycles into the current scanline, and the point at which the
    /// line is drawn (see [`LINE_SAMPLE_DELAY`]).
    pub fn line_position(&self) -> (u32, u32) {
        (self.line_pos, self.draw_at)
    }

    /// Sets the buttons held on pad `index` (0 = player 1, up to 4 through
    /// the multitap); see [`crate::joypad::buttons`].
    pub fn set_pad(&mut self, index: usize, pressed: u16) {
        self.bus.joypad.set_pad(index, pressed);
    }

    /// Makes the pads 6-button pads (Avenue Pad 6), or 2-button ones.
    pub fn set_six_button(&mut self, enabled: bool) {
        self.bus.joypad.set_six_button(enabled);
    }

    /// Attaches or removes the five-player multitap (not attached by default).
    pub fn set_multitap(&mut self, attached: bool) {
        self.bus.joypad.set_multitap(attached);
    }

    /// Sets how colours look (see [`Colours`]); a display setting, kept
    /// through reset and loading states.
    pub fn set_colours(&mut self, colours: Arc<Colours>) {
        self.bus.vce.set_colours(colours);
    }

    /// Draws every sprite on a line instead of the hardware's 16 cells. The
    /// overflow flag and interrupt are unchanged, so games run the same.
    pub fn set_unlimited_sprites(&mut self, unlimited: bool) {
        self.bus.vdc.set_unlimited_sprites(unlimited);
        if let Some(s) = &mut self.bus.sgx {
            s.vdc2.set_unlimited_sprites(unlimited);
        }
    }

    /// Turns the frame log on or off (see [`crate::trace`]); the debugger
    /// keeps it on while open. Off, it costs nothing.
    pub fn set_trace(&mut self, on: bool) {
        if on != self.trace.is_some() {
            self.trace = on.then(Trace::default);
            self.bus.tracing = on;
            self.bus.noted.clear();
        }
    }

    /// The frame log, if on.
    pub fn trace(&self) -> Option<&Trace> {
        self.trace.as_ref()
    }

    /// Adds an event to the frame log at the beam's position. A change
    /// made before the line's registers are sampled is drawn on this line;
    /// later ones on the next.
    fn log(&mut self, position: u32, pc: Option<u16>, event: Event) {
        let drawn_on = if self.line_drawn {
            (self.line + 1) % LINES_PER_FRAME
        } else {
            self.line
        };
        if let Some(trace) = &mut self.trace {
            trace.push(Entry {
                line: self.line,
                position,
                drawn_on,
                pc,
                event,
            });
        }
    }

    /// Logs the interrupt and writes of the instruction that started at
    /// `pc`, at its starting position.
    fn log_instruction(&mut self, pc: u16) {
        let position = self.line_pos;
        if let Some(vector) = self.cpu.entered_interrupt() {
            self.log(position, Some(pc), Event::Interrupt { vector });
        }
        let noted = std::mem::take(&mut self.bus.noted);
        for &event in &noted {
            self.log(position, Some(pc), event);
        }
        self.bus.noted = noted;
        self.bus.noted.clear();
        self.log_vdc_flags(position);
    }

    /// Logs the VDC status flags raised since the last call.
    fn log_vdc_flags(&mut self, position: u32) {
        if self.trace.is_none() {
            return;
        }
        let flags = self.bus.vdc.take_raised();
        if flags != 0 {
            self.log(position, None, Event::VdcFlags { chip: 0, flags });
        }
        let flags = self.bus.sgx.as_mut().map_or(0, |s| s.vdc2.take_raised());
        if flags != 0 {
            self.log(position, None, Event::VdcFlags { chip: 1, flags });
        }
    }

    /// Carries the display settings over to `other` (a reset or restored
    /// machine).
    fn copy_display_settings(&self, other: &mut System) {
        other.set_colours(self.bus.vce.colours().clone());
        other.set_unlimited_sprites(self.bus.vdc.unlimited_sprites());
    }

    /// Presses the reset button: the machine restarts with the same card,
    /// keeping the backup RAM, the controller setup and display settings.
    pub fn reset(&mut self) {
        let cart = self.bus.cart.clone();
        let mut fresh = System::new(cart);
        self.copy_display_settings(&mut fresh);
        let bram = self.bus.bram.take();
        let multitap = self.bus.joypad.multitap();
        let six_button = self.bus.joypad.six_button();
        let mut old_cd = self.bus.cd.take();
        let arcade = self.bus.arcade.is_some();
        fresh.set_trace(self.trace.is_some());
        *self = fresh;
        if arcade {
            self.attach_arcade_card();
        }
        self.bus.bram = bram;
        self.bus.joypad.set_multitap(multitap);
        self.bus.joypad.set_six_button(six_button);
        if let Some(old) = &mut old_cd {
            self.attach_cd(None);
            if let Some(cd) = &mut self.bus.cd {
                cd.take_disc_from(old);
            }
        }
    }

    /// The loaded card.
    pub fn cartridge(&self) -> &Cartridge {
        &self.bus.cart
    }

    /// Captures the whole machine. The card ROM is not included, so a state
    /// can only be restored with the same card loaded (checked by CRC).
    ///
    /// The CD unit's buffers, whose length changes from frame to frame,
    /// come last: everything before them keeps its position from one
    /// state to the next, which keeps rewind's differences small.
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(160 * 1024);
        out.extend(STATE_MAGIC);
        out.extend(STATE_VERSION.to_le_bytes());
        out.extend(self.bus.cart.crc32().to_le_bytes());
        let buffers = self.bus.cd.as_ref().map(CdUnit::buffers);
        state_codec::encode_into(&mut out, &(self, buffers)).expect("machine state encodes");
        out
    }

    /// Restores a state made by [`System::save_state`] for the same card.
    /// Audio not yet collected is discarded; the picture updates on the
    /// next frame.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let header = STATE_MAGIC.len() + 8;
        if data.len() < header || data[..4] != STATE_MAGIC {
            return Err(StateError::NotAState);
        }
        let version = u32::from_le_bytes(data[4..8].try_into().unwrap());
        if version != STATE_VERSION {
            return Err(StateError::Version(version));
        }
        let crc = u32::from_le_bytes(data[8..12].try_into().unwrap());
        if crc != self.bus.cart.crc32() {
            return Err(StateError::OtherCard);
        }
        let (mut restored, buffers): (System, Option<crate::cd::Buffers>) =
            state_codec::decode(&data[header..]).map_err(|_| StateError::Corrupt)?;
        match (&mut restored.bus.cd, buffers) {
            (Some(cd), Some(buffers)) => cd.restore_buffers(buffers),
            (None, None) => {}
            _ => return Err(StateError::Corrupt),
        }
        if !restored.state_ok(&self.bus.cart) {
            return Err(StateError::Corrupt);
        }
        restored.bus.cart.take_rom_from(&mut self.bus.cart);
        if let (Some(new), Some(old)) = (&mut restored.bus.cd, &mut self.bus.cd) {
            new.take_disc_from(old);
        }
        self.copy_display_settings(&mut restored);
        let (width, height) = (restored.frame.width(), restored.frame.height());
        restored.frame = std::mem::take(&mut self.frame);
        restored.frame.resize(width, height);
        restored.bus.tracing = self.bus.tracing;
        restored.trace = self.trace.take();
        *self = restored;
        Ok(())
    }

    /// Whether a loaded state's values are ones this machine, with `card`
    /// in it, can hold: a damaged state must not make it misbehave later.
    fn state_ok(&self, card: &Cartridge) -> bool {
        let b = &self.bus;
        let model = card.model();
        b.cart.state_ok(card)
            && b.ram.len() == work_ram_size(model)
            && b.sgx.is_some() == (model == Model::SuperGrafx)
            && b.vdc.state_ok()
            && b.sgx.as_ref().is_none_or(|s| s.vdc2.state_ok())
            && b.vce.state_ok()
            && b.psg.state_ok()
            && b.bram.as_ref().is_none_or(BackupRam::state_ok)
            && b.cd.as_ref().is_none_or(CdUnit::state_ok)
            && b.arcade.as_ref().is_none_or(ArcadeCard::state_ok)
            && self.frame.height() == VISIBLE_LINES as usize
            && [256, 341, 512].contains(&self.frame.width())
            && self.line < LINES_PER_FRAME
            && self.line_pos < MASTER_PER_LINE
            && self.blank_end_at < MASTER_PER_LINE
            && self.draw_at < MASTER_PER_LINE
    }

    /// The backup RAM, if present (for saving to disk).
    pub fn backup_ram(&self) -> Option<&BackupRam> {
        self.bus.bram.as_ref()
    }

    pub fn backup_ram_mut(&mut self) -> Option<&mut BackupRam> {
        self.bus.bram.as_mut()
    }

    /// Adds or removes the backup RAM unit (present by default, as on a Duo
    /// or with a Tennokoe; some games behave differently without one).
    pub fn set_backup_ram_present(&mut self, present: bool) {
        if present != self.bus.bram.is_some() {
            self.bus.bram = present.then(BackupRam::new);
        }
    }

    /// Reads a logical address through the current MPRs, without side effects.
    pub fn peek_logical(&self, addr: u16) -> u8 {
        self.bus.peek(self.cpu.physical(addr))
    }

    /// Runs one CPU instruction (or interrupt entry) and advances video
    /// timing by the time it took. Returns true if a frame was completed.
    pub fn step_instruction(&mut self) -> bool {
        let pc = self.cpu.pc;
        let cycles = self.cpu.step(&mut self.bus);
        if self.trace.is_some() {
            self.log_instruction(pc);
        }
        self.advance(cycles)
    }

    /// Emulates until the current frame is complete.
    pub fn run_frame(&mut self) {
        while !self.step_instruction() {}
    }

    /// Run-ahead: emulates one frame, then `ahead` more with the same
    /// input, shows the last of them, and puts the machine back where the
    /// first frame left it. Games that take a frame or more to react to a
    /// button show the reaction that much sooner. Only the first frame's
    /// audio is kept, appended to `audio` (interleaved stereo, as
    /// [`System::drain_audio`] gives it). Afterwards the machine is exactly
    /// as [`System::run_frame`] would leave it; only the picture is ahead.
    pub fn run_frame_ahead(&mut self, ahead: u32, audio: &mut Vec<f32>) {
        self.run_frame();
        self.drain_audio(audio);
        if ahead == 0 {
            return;
        }
        let state = self.save_state();
        for _ in 0..ahead {
            self.run_frame();
        }
        // Keeps the picture of the last frame run, and drops its audio.
        self.load_state(&state)
            .expect("a state just saved by this machine loads");
    }

    /// Emulates until the current frame is complete, or until `stop` says
    /// so before an instruction (or interrupt entry) runs: for breakpoints.
    /// Returns true if it stopped early. `stop` is not asked before the
    /// first instruction, so a run can leave a breakpoint it stopped at.
    pub fn run_frame_until(&mut self, mut stop: impl FnMut(&Cpu) -> bool) -> bool {
        if self.step_instruction() {
            return false;
        }
        loop {
            if stop(&self.cpu) {
                return true;
            }
            if self.step_instruction() {
                return false;
            }
        }
    }

    fn begin_frame(&mut self) {
        self.bus.vdc.begin_frame();
        if let Some(s) = &mut self.bus.sgx {
            s.vdc2.begin_frame();
        }
        let width = self.bus.vce.dot_clock().output_width();
        self.frame.resize(width, VISIBLE_LINES as usize);
        self.begin_line(0);
    }

    /// Starts a scanline at the VDC's raster interrupt point. The line is
    /// drawn once the horizontal blank (whose length the VDC registers and dot
    /// clock set) has passed, so the CPU can change registers for it first.
    fn begin_line(&mut self, line: u32) {
        self.bus.vdc.begin_line(line);
        if let Some(s) = &mut self.bus.sgx {
            s.vdc2.begin_line(line);
        }
        let dot = self.bus.vce.dot_clock().master_per_dot();
        self.blank_end_at = (self.bus.vdc.hblank_dots() * dot).min(MASTER_PER_LINE - 1);
        self.draw_at = (self.blank_end_at + LINE_SAMPLE_DELAY).min(MASTER_PER_LINE - 1);
    }

    /// Moves the beam forward by `master` cycles: each line's picture is drawn
    /// once the horizontal blank has passed, and each new line starts by
    /// updating the VDC's counters (which may raise interrupts).
    fn advance(&mut self, master: u32) -> bool {
        self.bus.psg.run(master);
        if let Some(cd) = &mut self.bus.cd {
            cd.run(master);
        }
        self.line_pos += master;
        let mut frame_done = false;
        loop {
            if !self.blank_ended && self.line_pos >= self.blank_end_at {
                self.blank_ended = true;
                self.bus.vdc.end_hblank();
                if let Some(s) = &mut self.bus.sgx {
                    s.vdc2.end_hblank();
                }
                if (FIRST_VISIBLE_LINE..FIRST_VISIBLE_LINE + VISIBLE_LINES).contains(&self.line) {
                    self.bus.vdc.scan_sprites();
                    if let Some(s) = &mut self.bus.sgx {
                        s.vdc2.scan_sprites();
                    }
                }
                self.log_vdc_flags(self.blank_end_at);
            }
            if !self.line_drawn && self.line_pos >= self.draw_at {
                self.line_drawn = true;
                self.bus.vdc.begin_display_period();
                if let Some(s) = &mut self.bus.sgx {
                    s.vdc2.begin_display_period();
                }
                if (FIRST_VISIBLE_LINE..FIRST_VISIBLE_LINE + VISIBLE_LINES).contains(&self.line) {
                    self.draw_line((self.line - FIRST_VISIBLE_LINE) as usize);
                }
            }
            if self.line_pos < MASTER_PER_LINE {
                return frame_done;
            }
            self.line_pos -= MASTER_PER_LINE;
            self.line_drawn = false;
            self.blank_ended = false;
            self.line += 1;
            if self.line == LINES_PER_FRAME {
                self.line = 0;
                self.frame_count += 1;
                frame_done = true;
                if let Some(trace) = &mut self.trace {
                    trace.end_frame();
                }
                self.begin_frame();
            } else {
                self.begin_line(self.line);
            }
            self.log_vdc_flags(0);
        }
    }

    /// Draws one output row: the VDC's active display placed where its
    /// display start delay (HDS) puts it, with the overscan colour around it.
    fn draw_line(&mut self, row: usize) {
        let width = self.frame.width();
        let pixels = &mut self.frame.pixels_mut()[row * width..(row + 1) * width];
        let vce = &self.bus.vce;
        let vdc2_in_display = self.bus.sgx.as_ref().is_some_and(|s| s.vdc2.in_display());
        if !self.bus.vdc.in_display() && !vdc2_in_display {
            pixels.fill(vce.overscan());
            return;
        }
        match &mut self.bus.sgx {
            None => self.bus.vdc.render_line(&mut self.line_buffer),
            Some(s) => {
                // Render each VDC's layers (empty outside its display
                // window), then let the VPC pick each pixel.
                let width = self.bus.vdc.display_width();
                for (vdc, layers) in [&mut self.bus.vdc, &mut s.vdc2]
                    .into_iter()
                    .zip(&mut self.layers)
                {
                    if vdc.in_display() {
                        vdc.render_layers(layers);
                    } else {
                        layers.clear();
                    }
                    layers.resize(width.max(layers.len()), Layers::default());
                }
                self.line_buffer.clear();
                self.line_buffer.extend(
                    (0..width).map(|x| s.vpc.mix(x, [&self.layers[0][x], &self.layers[1][x]])),
                );
            }
        }
        let active = self.line_buffer.len();
        let left = picture_left(self.bus.vdc.display_start_dots(), vce.dot_clock());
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
        let start = out.len();
        self.bus.psg.drain_samples(out);
        if let Some(cd) = &mut self.bus.cd {
            cd.mix_into(&mut out[start..]);
        }
    }

    /// Loads a CD game: the System Card image becomes the card and the
    /// disc goes in an attached CD-ROM² unit.
    /// `disc` is a `.cue` sheet or a `.chd` image.
    pub fn open_cd(system_card: &std::path::Path, disc: &std::path::Path) -> Result<Self, String> {
        let cart =
            Cartridge::load(system_card).map_err(|e| format!("{}: {e}", system_card.display()))?;
        let image = disc;
        let disc = Disc::open(image).map_err(|e| format!("{}: {e}", image.display()))?;
        let mut system = System::new(cart);
        system.attach_cd(Some(disc));
        Ok(system)
    }

    /// Attaches an Arcade Card (2 MiB of RAM for Arcade CD-ROM² games).
    pub fn attach_arcade_card(&mut self) {
        self.bus.arcade = Some(ArcadeCard::new());
    }

    /// Attaches a CD-ROM² unit with `disc` in it. The card should be a
    /// System Card; the Super System Card's extra RAM is detected from it.
    pub fn attach_cd(&mut self, disc: Option<Disc>) {
        let super_card = match self.bus.cart.hardware() {
            Hardware::SuperSystemCard { us, .. } => Some(*us),
            _ => None,
        };
        self.bus.cd = Some(CdUnit::new(disc, super_card));
        self.bus.joypad.set_cd_attached(true);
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
    fn display_settings_survive_reset_and_states() {
        let mut rom = vec![0xEA; 0x2000];
        rom[..2].copy_from_slice(&[0x80, 0xFE]); // BRA -2
        rom[0x1FFE] = 0x00;
        rom[0x1FFF] = 0xE0;
        let mut system = System::new(Cartridge::from_bytes(rom, Model::SuperGrafx).unwrap());
        let composite = Arc::new(Colours::composite());
        system.set_colours(composite.clone());
        system.set_unlimited_sprites(true);
        // Colour 1 of the palette: GRB $001.
        system.bus.vce.write(2, 1);
        system.bus.vce.write(4, 1);
        system.bus.vce.write(5, 0);
        assert_eq!(system.bus.vce.rgb(1), composite.get(1, false));
        let state = system.save_state();

        system.reset();
        assert_eq!(**system.bus.vce.colours(), *composite);
        assert!(system.bus.sgx.as_ref().unwrap().vdc2.unlimited_sprites());

        system.set_colours(Arc::new(Colours::rgb()));
        system.load_state(&state).unwrap();
        assert_eq!(system.bus.vce.rgb(1), Colours::rgb().get(1, false));
        assert!(system.bus.vdc.unlimited_sprites());
    }

    #[test]
    fn run_ahead_shows_the_future_and_keeps_the_present() {
        // A card that counts frames in the background colour: at each
        // vblank interrupt, colour 0 goes up by one.
        let mut rom = vec![0xEA; 0x2000];
        #[rustfmt::skip]
        let code = [
            0xA9, 0xFF, 0x53, 0x01, // LDA #$FF; TAM #1: I/O at $0000
            0x03, 0x05, 0x13, 0x08, 0x23, 0x00, // CR = $0008 (vblank interrupt)
            0x58, 0x80, 0xFE, // CLI; BRA -2
        ];
        rom[..code.len()].copy_from_slice(&code);
        // At $E020: LDA $0000 (acknowledge); INC $2000; LDA $2000;
        // STZ $0402; STZ $0403; STA $0404; RTI (colour 0 = counter).
        rom[0x20..0x31].copy_from_slice(&[
            0xAD, 0x00, 0x00, 0xEE, 0x00, 0x20, 0xAD, 0x00, 0x20, 0x9C, 0x02, 0x04, 0x9C, 0x03,
            0x04, 0x8D, 0x04,
        ]);
        rom[0x31..0x34].copy_from_slice(&[0x04, 0x40, 0xEA]);
        rom[0x1FF8..0x1FFA].copy_from_slice(&[0x20, 0xE0]);
        rom[0x1FFE..].copy_from_slice(&[0x00, 0xE0]);
        let cart = || Cartridge::from_bytes(rom.clone(), Model::PcEngine).unwrap();
        let (mut plain, mut ahead) = (System::new(cart()), System::new(cart()));
        // MPR1 maps work RAM at $2000.
        for s in [&mut plain, &mut ahead] {
            s.cpu.mpr[1] = 0xF8;
        }
        let (mut audio, mut plain_audio) = (Vec::new(), Vec::new());
        for _ in 0..10 {
            plain.run_frame();
            plain.drain_audio(&mut plain_audio);
            ahead.run_frame_ahead(2, &mut audio);
        }
        // The machine is where plain running leaves it, with the same sound...
        let (a, b) = (ahead.save_state(), plain.save_state());
        let first = a.iter().zip(&b).position(|(x, y)| x != y);
        assert!(
            a.len() == b.len() && first.is_none(),
            "states differ at {first:?}"
        );
        assert_eq!(audio, plain_audio);
        assert_eq!(ahead.frame_count(), 10);
        // ...but the picture is two frames ahead.
        plain.run_frame();
        plain.run_frame();
        assert_eq!(ahead.frame().pixels(), plain.frame().pixels());
        assert!(!audio.is_empty());
    }

    #[test]
    fn frame_log_records_writes_flags_and_interrupts() {
        let mut rom = vec![0xEA; 0x2000];
        #[rustfmt::skip]
        let code = [
            0xA9, 0xFF, 0x53, 0x01, // LDA #$FF; TAM #1: I/O at $0000
            0x03, 0x05, 0x13, 0x08, 0x23, 0x00, // CR = $0008 (vblank interrupt)
            0x03, 0x08, 0x13, 0x34, 0x23, 0x00, // BYR = $0034
            0x58, 0x80, 0xFE, // CLI; BRA -2
        ];
        rom[..code.len()].copy_from_slice(&code);
        // The interrupt handler at $E020: LDA $0000 (acknowledge); RTI.
        rom[0x20..0x24].copy_from_slice(&[0xAD, 0x00, 0x00, 0x40]);
        rom[0x1FF8..0x1FFA].copy_from_slice(&[0x20, 0xE0]);
        rom[0x1FFE..].copy_from_slice(&[0x00, 0xE0]);
        let mut system = System::new(Cartridge::from_bytes(rom, Model::PcEngine).unwrap());
        system.set_trace(true);
        system.run_frame();
        let (entries, full) = system.trace().unwrap().last_frame();
        assert!(!full);
        let byr: Vec<_> = entries
            .iter()
            .filter(|e| matches!(e.event, Event::VdcRegister { reg: 8, .. }))
            .collect();
        assert_eq!(byr.len(), 2, "both bytes: {entries:#?}");
        assert_eq!(
            byr[0].event,
            Event::VdcRegister {
                chip: 0,
                reg: 8,
                value: 0x34,
                high: false
            }
        );
        assert_eq!(byr[0].pc, Some(0xE00C), "the ST1");
        let vblank = entries
            .iter()
            .position(|e| {
                e.event
                    == Event::VdcFlags {
                        chip: 0,
                        flags: crate::vdc::status::VD,
                    }
            })
            .expect("vblank flag raised");
        let irq = entries
            .iter()
            .position(|e| e.event == Event::Interrupt { vector: 0xFFF8 })
            .expect("interrupt taken");
        assert!(vblank < irq);
        assert_eq!(entries[irq].line, entries[vblank].line);
        assert!(entries[irq].position >= entries[vblank].position);

        // A change made after a line is drawn is drawn on the next line.
        for e in entries {
            assert!(e.drawn_on == e.line || e.drawn_on == (e.line + 1) % LINES_PER_FRAME);
        }
        // Turning it off drops the log.
        system.set_trace(false);
        assert!(system.trace().is_none());
    }

    #[test]
    fn run_frame_until_stops_before_the_instruction() {
        // At $E000: NOP; NOP; BRA -4 (back to the first NOP).
        let mut rom = vec![0xEA; 0x2000];
        rom[..4].copy_from_slice(&[0xEA, 0xEA, 0x80, 0xFC]);
        rom[0x1FFE] = 0x00;
        rom[0x1FFF] = 0xE0;
        let mut system = System::new(Cartridge::from_bytes(rom, Model::PcEngine).unwrap());
        assert!(system.run_frame_until(|cpu| cpu.pc == 0xE001));
        assert_eq!(system.cpu().pc, 0xE001);
        // Resuming leaves the breakpoint and comes back round to it.
        assert!(system.run_frame_until(|cpu| cpu.pc == 0xE001));
        assert_eq!(system.cpu().pc, 0xE001);
        // With nothing to stop at, the frame completes.
        let frame = system.frame_count();
        assert!(!system.run_frame_until(|_| false));
        assert_eq!(system.frame_count(), frame + 1);
    }

    #[test]
    fn common_settings_fill_the_frame() {
        // HDS 2 with 256 dots at 5 MHz fills the 256-wide frame.
        assert_eq!(picture_left(3 * 8, DotClock::Mhz5), 0);
        // HDS 5 with 320 dots at 7 MHz sits centred in 341.
        assert_eq!(picture_left(6 * 8, DotClock::Mhz7), (341 - 320) / 2);
        // HDS 3 with 352 dots at 7 MHz is cropped evenly.
        assert_eq!(picture_left(4 * 8, DotClock::Mhz7), (341 - 352) / 2);
        // A later start moves the picture right, a dot per dot.
        assert_eq!(picture_left(4 * 8, DotClock::Mhz5), 8);
        // HDS 11 with 512 dots at 10 MHz (Chris Covell, the 240p Test
        // Suite) fills the 512-wide frame; HDS 10 (Touko) sits 8 dots left.
        assert_eq!(picture_left(12 * 8, DotClock::Mhz10), 0);
        assert_eq!(picture_left(11 * 8, DotClock::Mhz10), -8);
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
            bus.vdc.begin_display_period();
        }
        assert_eq!(cpu::Bus::irq_lines(&mut bus), cpu::IRQ1);
    }

    #[test]
    fn supergrafx_io_map_and_st_routing() {
        use cpu::Bus as _;
        let mut bus = Bus::new(cart(Model::SuperGrafx));
        let io = 0x1F_E000;
        // Select CR on each VDC and enable vblank interrupts on VDC2 only,
        // via a mirror 32 bytes up.
        bus.write(io | 0x30, 5);
        bus.write(io | 0x32, 0x08);
        let sgx = bus.sgx.as_mut().unwrap();
        assert_eq!(
            sgx.vdc2.registers()[5],
            0x0008,
            "$10-$17 (mirrored) is VDC2"
        );
        assert_eq!(bus.vdc.registers()[5], 0, "VDC1 untouched");

        // VPC at $08-$0F.
        bus.write(io | 0x08, 0x5A);
        assert_eq!(bus.read(io | 0x08), 0x5A);

        // ST0/ST1 follow the VPC's select register.
        bus.write_vdc_direct(0, 6);
        bus.write_vdc_direct(2, 0x34);
        assert_eq!(bus.vdc.registers()[6], 0x34, "ST1 to VDC1 by default");
        bus.write(io | 0x0E, 1);
        bus.write_vdc_direct(0, 6);
        bus.write_vdc_direct(2, 0x56);
        assert_eq!(
            bus.sgx.as_ref().unwrap().vdc2.registers()[6],
            0x56,
            "ST1 to VDC2"
        );

        // VDC2's interrupt reaches IRQ1.
        let vdc2 = &mut bus.sgx.as_mut().unwrap().vdc2;
        vdc2.begin_frame();
        for line in 0..LINES_PER_FRAME {
            vdc2.begin_line(line);
            vdc2.begin_display_period();
        }
        assert_eq!(bus.irq_lines(), cpu::IRQ1);
    }

    #[test]
    fn pc_engine_has_no_second_vdc() {
        use cpu::Bus as _;
        let mut bus = Bus::new(cart(Model::PcEngine));
        assert!(bus.sgx.is_none());
        // $0010 mirrors VDC1 on a PC Engine.
        bus.write(0x1F_E010, 5);
        bus.write(0x1F_E012, 0x08);
        assert_eq!(bus.vdc.registers()[5], 0x0008);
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

    /// A small program: count frames in RAM from a vblank interrupt and
    /// write a moving tone to the PSG, so state shows up in several chips.
    fn busy_cart() -> Cartridge {
        let mut rom = vec![0xEA; 0x2000];
        let code: &[u8] = &[
            0x78, 0xD4, // SEI; CSH
            0xA9, 0xFF, 0x53, 0x01, // LDA #$FF; TAM #1
            0xA9, 0xF8, 0x53, 0x02, // LDA #$F8; TAM #2
            0x03, 0x05, 0x13, 0x08, 0x23, 0x00, // CR = vblank irq
            0x9C, 0x02, 0x14, // STZ $1402
            0x58, // CLI
            0x80, 0xFE, // BRA *
        ];
        rom[..code.len()].copy_from_slice(code);
        // IRQ1 handler at $E100: read status, INC $2000, write PSG, RTI.
        let handler: &[u8] = &[
            0xAD, 0x00, 0x00, 0xEE, 0x00, 0x20, 0xAD, 0x00, 0x20, 0x8D, 0x02, 0x08, 0x40,
        ];
        rom[0x100..0x100 + handler.len()].copy_from_slice(handler);
        rom[0x1FF8..0x1FFA].copy_from_slice(&[0x00, 0xE1]);
        rom[0x1FFE..0x2000].copy_from_slice(&[0x00, 0xE0]);
        Cartridge::from_bytes(rom, Model::PcEngine).unwrap()
    }

    #[test]
    fn save_state_round_trip_continues_identically() {
        let mut a = System::new(busy_cart());
        for _ in 0..10 {
            a.run_frame();
        }
        assert_eq!(a.bus().ram[0], 10, "the test program counts frames");
        let state = a.save_state();

        let mut b = System::new(busy_cart());
        b.load_state(&state).unwrap();
        for _ in 0..20 {
            a.run_frame();
            b.run_frame();
        }
        assert_eq!(a.bus().ram, b.bus().ram);
        assert_eq!(a.cpu().master_cycles(), b.cpu().master_cycles());
        assert_eq!(a.frame().hash(), b.frame().hash());
        let (mut audio_a, mut audio_b) = (Vec::new(), Vec::new());
        a.drain_audio(&mut audio_a);
        b.drain_audio(&mut audio_b);
        let n = audio_a.len().min(audio_b.len()).min(1000);
        assert_eq!(audio_a[audio_a.len() - n..], audio_b[audio_b.len() - n..]);
    }

    #[test]
    fn reset_restarts_but_keeps_backup_ram() {
        let mut system = System::new(busy_cart());
        system.backup_ram_mut().unwrap().load(b"HUBMsaved");
        for _ in 0..5 {
            system.run_frame();
        }
        system.reset();
        assert_eq!(system.bus().ram[0], 0, "work RAM cleared");
        assert_eq!(system.frame_count(), 0);
        assert_eq!(&system.backup_ram().unwrap().data()[..9], b"HUBMsaved");
    }

    #[test]
    fn save_state_rejects_other_cards_and_garbage() {
        let a = System::new(busy_cart());
        let state = a.save_state();
        let mut other = System::new(cart(Model::PcEngine));
        assert_eq!(other.load_state(&state), Err(StateError::OtherCard));
        assert_eq!(other.load_state(b"nonsense"), Err(StateError::NotAState));
        let mut b = System::new(busy_cart());
        assert_eq!(
            b.load_state(&state[..state.len() / 2]),
            Err(StateError::Corrupt)
        );
    }

    #[test]
    fn states_with_impossible_values_are_refused() {
        // Each damage, found by fuzzing (fuzz/), would have made the
        // machine panic or run out of memory after loading.
        let damages: [fn(&mut System); 4] = [
            |s| s.frame.resize(256, 10),
            |s| s.line = LINES_PER_FRAME,
            |s| s.line_pos = u32::MAX,
            |s| s.bus.ram.truncate(16),
        ];
        for (i, damage) in damages.iter().enumerate() {
            let mut a = System::new(busy_cart());
            a.run_frame();
            damage(&mut a);
            let mut b = System::new(busy_cart());
            assert_eq!(
                b.load_state(&a.save_state()),
                Err(StateError::Corrupt),
                "damage {i}"
            );
            b.run_frame();
        }
        let mut a = System::new(busy_cart());
        a.run_frame();
        let mut b = System::new(busy_cart());
        assert_eq!(b.load_state(&a.save_state()), Ok(()), "undamaged");
        // The same card as a SuperGrafx game: same CRC, other machine.
        let sgx = Cartridge::from_bytes(busy_cart().rom().to_vec(), Model::SuperGrafx).unwrap();
        let sgx_state = System::new(sgx).save_state();
        assert_eq!(b.load_state(&sgx_state), Err(StateError::Corrupt));
    }

    #[test]
    fn a_frame_is_one_frame_of_cycles() {
        let mut system = System::new(cart(Model::PcEngine));
        system.run_frame();
        let ran = system.cpu().master_cycles() as i64;
        assert!((ran - i64::from(MASTER_PER_FRAME)).abs() < 100);
    }
}
