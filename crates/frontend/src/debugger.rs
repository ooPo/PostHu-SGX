//! The debugger: a second window showing the machine's state (CPU, code,
//! memory, VDC registers, palette, tiles and sprites), with breakpoints and
//! stepping.
//!
//! Keys (in the debugger window): Space run / pause, S step an instruction,
//! O step over a subroutine call, L step to the next line, F step a frame,
//! B toggle a breakpoint at the code cursor, G go to an address, Tab switch
//! between the code and memory panes, V change the memory view (CPU /
//! VRAM), T tiles or sprites, P / Shift+P tile palette, comma / period tile
//! page, 1 / 2 which VDC (SuperGrafx), Home back to the PC. The mouse wheel
//! scrolls the pane under it; clicking a code line moves the cursor there,
//! and clicking its left edge toggles a breakpoint.
//!
//! T also shows the frame log (see `posthu_core::trace`): every VDC
//! register write (except VRAM data), VCE and SuperGrafx priority write,
//! VDC flag and interrupt of the last frame (or, while halted, the frame
//! so far), with the line, master cycles into it, the line the change is
//! drawn on when that is the next one, and the instruction's address.
//! [ and ] page through it (with Shift: to the start or end), and Q
//! (quiet) hides or shows colour writes and timer interrupts, which some
//! games make hundreds of times a frame.

use crate::font::{ADVANCE, Font, Surface};
use posthu_core::System;
use posthu_core::cpu::{disassemble, flags};
use posthu_core::trace::{Entry, Event};
use posthu_core::vdc::{Vdc, status};
use sdl3::keyboard::Keycode;
use std::collections::BTreeSet;

/// Size of the debugger's surface, in font pixels.
pub const WIDTH: i32 = 784;
pub const HEIGHT: i32 = 600;
const ROW: i32 = 10;
const MARGIN: i32 = 6;
/// Left edge of the right-hand column.
const RIGHT: i32 = 448;

const CODE_ROW: i32 = 7;
const CODE_ROWS: usize = 30;
const MEM_ROW: i32 = 39;
const MEM_ROWS: u32 = 16;
const HELP_ROW: i32 = 57;

/// Rows of the frame log shown at once.
const LOG_ROWS: usize = 32;

/// Tiles shown per page (32 across, 16 down).
const TILES_PER_PAGE: u16 = 512;

/// Instructions a "step line" gives up after (a frame's worth or more).
const STEP_LINE_LIMIT: usize = 200_000;

const BG: u32 = 0xFF10_1418;
const TEXT: u32 = 0xFFE0_E0E0;
const DIM: u32 = 0xFF80_8890;
const HEAD: u32 = 0xFFFF_D866;
const PC: u32 = 0xFF66_FF88;
const BREAK: u32 = 0xFFFF_5555;
const CURSOR: u32 = 0xFF2A_3550;
const CURSOR_DIM: u32 = 0xFF1E_2534;

const VDC_NAMES: [&str; 0x14] = [
    "MAWR", "MARR", "VWR", "-", "-", "CR", "RCR", "BXR", "BYR", "MWR", "HSR", "HDR", "VPR", "VDW",
    "VCR", "DCR", "SOUR", "DESR", "LENR", "SATB",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pane {
    Code,
    Memory,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Space {
    /// The CPU's logical address space, through the current MPRs.
    Cpu,
    /// A VDC's video RAM, in words.
    Vram,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lower {
    Tiles,
    Sprites,
    /// The frame log.
    Log,
}

pub struct Debugger {
    /// Whether the debugger window is open; breakpoints apply only then.
    pub open: bool,
    /// Emulation stopped (at a breakpoint, by stepping or by Space).
    pub halted: bool,
    pub breakpoints: BTreeSet<u16>,
    /// Stop when the PC gets here (for stepping over a call).
    run_to: Option<u16>,
    status: String,
    focus: Pane,
    code_top: u16,
    code_row: usize,
    space: Space,
    mem_addr: u16,
    /// Which VDC the VDC, VRAM, tile and sprite views show.
    vdc: usize,
    lower: Lower,
    tile_page: u16,
    tile_palette: u16,
    /// An address being typed after G.
    entry: Option<String>,
    /// Addresses of the code rows drawn last, for the mouse.
    code_rows: Vec<u16>,
    /// First frame log entry shown.
    log_top: usize,
    /// Whether the frame log hides VCE colour writes and timer interrupts.
    log_quiet: bool,
}

fn hex(c: Keycode) -> Option<char> {
    let name = c.name();
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) if ch.is_ascii_hexdigit() => Some(ch.to_ascii_uppercase()),
        _ => None,
    }
}

fn vdc_of(system: &System, n: usize) -> &Vdc {
    match (&system.bus().sgx, n) {
        (Some(s), 1) => &s.vdc2,
        _ => &system.bus().vdc,
    }
}

impl Debugger {
    pub fn new() -> Self {
        Self {
            open: false,
            halted: false,
            breakpoints: BTreeSet::new(),
            run_to: None,
            status: String::new(),
            focus: Pane::Code,
            code_top: 0,
            code_row: 0,
            space: Space::Cpu,
            mem_addr: 0x2000,
            vdc: 0,
            lower: Lower::Tiles,
            tile_page: 0,
            tile_palette: 0,
            entry: None,
            code_rows: Vec::new(),
            log_top: 0,
            log_quiet: false,
        }
    }

    /// Opens the debugger; the code view starts at the PC.
    pub fn show(&mut self, system: Option<&System>) {
        self.open = true;
        self.status = "running".into();
        if let Some(system) = system {
            self.follow_pc(system);
        }
    }

    /// Closes the debugger and lets the game run on.
    pub fn hide(&mut self) {
        self.open = false;
        self.halted = false;
        self.run_to = None;
        self.entry = None;
    }

    /// Runs one frame, stopping at a breakpoint or a step-over target.
    /// Returns true if it stopped.
    pub fn run_frame(&mut self, system: &mut System) -> bool {
        if !self.open || (self.breakpoints.is_empty() && self.run_to.is_none()) {
            system.run_frame();
            return false;
        }
        let (breakpoints, run_to) = (&self.breakpoints, self.run_to);
        let stopped =
            system.run_frame_until(|cpu| breakpoints.contains(&cpu.pc) || run_to == Some(cpu.pc));
        if stopped {
            let pc = system.cpu().pc;
            let why = if self.run_to == Some(pc) {
                "stepped over"
            } else {
                "breakpoint"
            };
            self.halt(system, format!("{why} at ${pc:04X}"));
        }
        stopped
    }

    fn halt(&mut self, system: &System, status: String) {
        self.halted = true;
        self.run_to = None;
        self.status = status;
        self.follow_pc(system);
    }

    // --- code listing ---------------------------------------------------------------------

    fn length(system: &System, addr: u16) -> u16 {
        disassemble(addr, |a| system.peek_logical(a)).bytes.len() as u16
    }

    /// The instruction before `addr`. Code can't be disassembled backwards
    /// with certainty, so this walks forward from each of the 24 bytes
    /// before `addr` and takes the instruction that most walks landing
    /// exactly on `addr` end with (walks resynchronise on real code).
    fn back(system: &System, addr: u16) -> u16 {
        let mut votes: Vec<(u16, u32)> = Vec::new();
        for k in 1..=24u16 {
            let mut a = addr.wrapping_sub(k);
            let mut last = a;
            let mut left = k;
            while left > 0 {
                let len = Self::length(system, a).min(left + 1);
                if len > left {
                    break;
                }
                last = a;
                a = a.wrapping_add(len);
                left -= len;
            }
            if left == 0 {
                match votes.iter_mut().find(|(s, _)| *s == last) {
                    Some((_, n)) => *n += 1,
                    None => votes.push((last, 1)),
                }
            }
        }
        votes
            .into_iter()
            .max_by_key(|&(start, n)| (n, addr.wrapping_sub(start)))
            .map_or(addr.wrapping_sub(1), |(start, _)| start)
    }

    fn listing(&self, system: &System) -> Vec<u16> {
        let mut addr = self.code_top;
        (0..CODE_ROWS)
            .map(|_| {
                let a = addr;
                addr = addr.wrapping_add(Self::length(system, a));
                a
            })
            .collect()
    }

    /// Puts the code cursor on the PC, scrolling only if it is off screen.
    fn follow_pc(&mut self, system: &System) {
        let pc = system.cpu().pc;
        if let Some(row) = self.listing(system)[..CODE_ROWS - 3]
            .iter()
            .position(|&a| a == pc)
        {
            self.code_row = row;
            return;
        }
        self.code_top = Self::back(system, Self::back(system, pc));
        self.code_row = self
            .listing(system)
            .iter()
            .position(|&a| a == pc)
            .unwrap_or_else(|| {
                self.code_top = pc;
                0
            });
    }

    fn code_up(&mut self, system: &System) {
        if self.code_row > 0 {
            self.code_row -= 1;
        } else {
            self.code_top = Self::back(system, self.code_top);
        }
    }

    fn code_down(&mut self, system: &System) {
        if self.code_row + 1 < CODE_ROWS {
            self.code_row += 1;
        } else {
            self.code_top = self
                .code_top
                .wrapping_add(Self::length(system, self.code_top));
        }
    }

    fn scroll_code(&mut self, system: &System, lines: i32) {
        for _ in 0..lines.unsigned_abs() {
            self.code_top = if lines < 0 {
                Self::back(system, self.code_top)
            } else {
                self.code_top
                    .wrapping_add(Self::length(system, self.code_top))
            };
        }
    }

    fn cursor_addr(&self, system: &System) -> u16 {
        self.listing(system)[self.code_row]
    }

    fn toggle_breakpoint(&mut self, addr: u16) {
        if !self.breakpoints.remove(&addr) {
            self.breakpoints.insert(addr);
        }
    }

    // --- memory ---------------------------------------------------------------------------

    /// Bytes (CPU) or words (VRAM) per memory row.
    fn per_row(&self) -> u16 {
        match self.space {
            Space::Cpu => 16,
            Space::Vram => 8,
        }
    }

    fn scroll_memory(&mut self, rows: i32) {
        let step = i32::from(self.per_row()) * rows;
        self.mem_addr = (i32::from(self.mem_addr) + step).rem_euclid(0x1_0000) as u16;
    }

    // --- stepping -------------------------------------------------------------------------

    fn step(&mut self, system: &mut System) {
        system.step_instruction();
        self.halt(system, "step".into());
    }

    fn step_over(&mut self, system: &mut System) {
        let pc = system.cpu().pc;
        // JSR and BSR return to the next instruction.
        if matches!(system.peek_logical(pc), 0x20 | 0x44) {
            self.run_to = Some(pc.wrapping_add(Self::length(system, pc)));
            self.halted = false;
            self.status = "running to return".into();
        } else {
            self.step(system);
        }
    }

    fn step_line(&mut self, system: &mut System) {
        let line = system.line();
        for _ in 0..STEP_LINE_LIMIT {
            system.step_instruction();
            if system.line() != line {
                break;
            }
        }
        let status = format!("line {}", system.line());
        self.halt(system, status);
    }

    fn step_frame(&mut self, system: &mut System) {
        let breakpoints = &self.breakpoints;
        let stopped = system.run_frame_until(|cpu| breakpoints.contains(&cpu.pc));
        let pc = system.cpu().pc;
        let status = if stopped {
            format!("breakpoint at ${pc:04X}")
        } else {
            format!("frame {}", system.frame_count())
        };
        self.halt(system, status);
    }

    // --- input ----------------------------------------------------------------------------

    /// Handles a key pressed in the debugger window.
    pub fn key(&mut self, key: Keycode, shift: bool, system: Option<&mut System>) {
        if let Some(text) = &mut self.entry {
            match key {
                Keycode::Escape => self.entry = None,
                Keycode::Backspace => {
                    text.pop();
                }
                Keycode::Return | Keycode::KpEnter => {
                    let value = u16::from_str_radix(text, 16).ok();
                    self.entry = None;
                    if let Some(addr) = value {
                        match self.focus {
                            Pane::Code => {
                                self.code_top = addr;
                                self.code_row = 0;
                            }
                            Pane::Memory => {
                                self.mem_addr = addr - addr % self.per_row();
                            }
                        }
                    }
                }
                k => {
                    if let Some(c) = hex(k).filter(|_| text.len() < 4) {
                        text.push(c);
                    }
                }
            }
            return;
        }
        let Some(system) = system else {
            return;
        };
        let sgx = system.bus().sgx.is_some();
        match key {
            Keycode::Space => {
                if self.halted {
                    self.halted = false;
                    self.status = "running".into();
                } else {
                    self.halt(system, "paused".into());
                }
            }
            Keycode::S => self.step(system),
            Keycode::O => self.step_over(system),
            Keycode::L => self.step_line(system),
            Keycode::F => self.step_frame(system),
            Keycode::B => {
                let addr = self.cursor_addr(system);
                self.toggle_breakpoint(addr);
            }
            Keycode::G => self.entry = Some(String::new()),
            Keycode::Tab => {
                self.focus = match self.focus {
                    Pane::Code => Pane::Memory,
                    Pane::Memory => Pane::Code,
                };
            }
            Keycode::V => {
                self.space = match self.space {
                    Space::Cpu => Space::Vram,
                    Space::Vram => Space::Cpu,
                };
                self.mem_addr -= self.mem_addr % self.per_row();
            }
            Keycode::T => {
                self.lower = match self.lower {
                    Lower::Tiles => Lower::Sprites,
                    Lower::Sprites => Lower::Log,
                    Lower::Log => Lower::Tiles,
                };
            }
            Keycode::LeftBracket if shift => self.log_top = 0,
            Keycode::RightBracket if shift => self.log_top = usize::MAX,
            Keycode::LeftBracket => self.log_top = self.log_top.saturating_sub(LOG_ROWS),
            Keycode::RightBracket => self.log_top = self.log_top.saturating_add(LOG_ROWS),
            Keycode::Q => {
                self.log_quiet = !self.log_quiet;
                self.log_top = 0;
            }
            Keycode::P => {
                self.tile_palette = (self.tile_palette + if shift { 31 } else { 1 }) % 32;
            }
            Keycode::Comma => {
                self.tile_page = (self.tile_page + 7) % 8;
            }
            Keycode::Period => {
                self.tile_page = (self.tile_page + 1) % 8;
            }
            Keycode::_1 => self.vdc = 0,
            Keycode::_2 if sgx => self.vdc = 1,
            Keycode::Home => self.follow_pc(system),
            Keycode::Up | Keycode::Down | Keycode::PageUp | Keycode::PageDown => {
                let (dir, n) = match key {
                    Keycode::Up => (-1, 1),
                    Keycode::Down => (1, 1),
                    Keycode::PageUp => (-1, CODE_ROWS as i32),
                    _ => (1, CODE_ROWS as i32),
                };
                match self.focus {
                    Pane::Code => {
                        for _ in 0..n {
                            if dir < 0 {
                                self.code_up(system);
                            } else {
                                self.code_down(system);
                            }
                        }
                    }
                    Pane::Memory => {
                        let rows = if n == 1 { 1 } else { MEM_ROWS as i32 };
                        self.scroll_memory(dir * rows);
                    }
                }
            }
            _ => {}
        }
    }

    /// Scrolls the pane under (x, y) (in surface pixels).
    pub fn wheel(&mut self, x: i32, y: i32, lines: i32, system: Option<&System>) {
        let Some(system) = system else {
            return;
        };
        if x >= RIGHT {
            if self.lower == Lower::Log && y >= MARGIN + 24 * ROW {
                let step = -lines as isize * 3;
                self.log_top = self.log_top.saturating_add_signed(step);
            }
            return;
        }
        if y < MEM_ROW * ROW {
            self.scroll_code(system, -lines * 3);
        } else {
            self.scroll_memory(-lines * 3);
        }
    }

    /// A click at (x, y) (in surface pixels).
    pub fn click(&mut self, x: i32, y: i32) {
        let row = (y - MARGIN) / ROW - CODE_ROW;
        if x >= RIGHT || !(0..CODE_ROWS as i32).contains(&row) {
            if x < RIGHT && (y - MARGIN) / ROW >= MEM_ROW {
                self.focus = Pane::Memory;
            }
            return;
        }
        let row = row as usize;
        self.focus = Pane::Code;
        if let Some(&addr) = self.code_rows.get(row) {
            if x < MARGIN + 2 * ADVANCE {
                self.toggle_breakpoint(addr);
            }
            self.code_row = row;
        }
    }

    // --- drawing --------------------------------------------------------------------------

    /// Draws the debugger onto `s` (resized to [`WIDTH`] x [`HEIGHT`]).
    pub fn draw(&mut self, s: &mut Surface, font: &Font, system: Option<&System>) {
        s.reset(WIDTH, HEIGHT);
        s.fill(0, 0, WIDTH, HEIGHT, BG);
        let Some(system) = system else {
            s.text(font, MARGIN, MARGIN, "No game loaded.", TEXT);
            return;
        };
        self.draw_cpu(s, font, system);
        self.draw_code(s, font, system);
        self.draw_memory(s, font, system);
        self.draw_vdc(s, font, system);
        self.draw_palette(s, font, system);
        match self.lower {
            Lower::Tiles => self.draw_tiles(s, font, system),
            Lower::Sprites => self.draw_sprites(s, font, system),
            Lower::Log => self.draw_log(s, font, system),
        }
        self.draw_help(s, font);
    }

    fn draw_cpu(&self, s: &mut Surface, font: &Font, system: &System) {
        let c = system.cpu();
        let at = |row: i32| MARGIN + row * ROW;
        let state = if self.halted { "HALTED" } else { "running" };
        s.text(font, MARGIN, at(0), "CPU", HEAD);
        s.text(
            font,
            MARGIN + 6 * ADVANCE,
            at(0),
            &format!("{state:<8}{}", self.status),
            if self.halted { BREAK } else { DIM },
        );
        s.text(
            font,
            MARGIN,
            at(1),
            &format!(
                "PC {:04X}   A {:02X}   X {:02X}   Y {:02X}   S {:02X}",
                c.pc, c.a, c.x, c.y, c.s
            ),
            TEXT,
        );
        let names = [
            (flags::N, 'N'),
            (flags::V, 'V'),
            (flags::T, 'T'),
            (flags::B, 'B'),
            (flags::D, 'D'),
            (flags::I, 'I'),
            (flags::Z, 'Z'),
            (flags::C, 'C'),
        ];
        s.text(font, MARGIN, at(2), &format!("P  {:02X}", c.p), TEXT);
        for (i, (bit, name)) in names.iter().enumerate() {
            let on = c.p & bit != 0;
            let x = MARGIN + (6 + i as i32 * 2) * ADVANCE;
            s.text(font, x, at(2), &name.to_string(), if on { PC } else { DIM });
        }
        let mpr: Vec<String> = c.mpr.iter().map(|m| format!("{m:02X}")).collect();
        let speed = if c.high_speed() { "7.16" } else { "1.79" };
        s.text(
            font,
            MARGIN,
            at(3),
            &format!("MPR {}   {speed} MHz", mpr.join(" ")),
            TEXT,
        );
        let (pos, draw_at) = system.line_position();
        s.text(
            font,
            MARGIN,
            at(4),
            &format!(
                "frame {}   line {:3}   cycle {:4} / {}   draws at {}",
                system.frame_count(),
                system.line(),
                pos,
                posthu_core::system::MASTER_PER_LINE,
                draw_at
            ),
            DIM,
        );
    }

    fn draw_code(&mut self, s: &mut Surface, font: &Font, system: &System) {
        let at = |row: i32| MARGIN + row * ROW;
        let focus = self.focus == Pane::Code;
        s.text(
            font,
            MARGIN,
            at(CODE_ROW - 1),
            "Code",
            if focus { HEAD } else { DIM },
        );
        let pc = system.cpu().pc;
        self.code_rows = self.listing(system);
        for (i, &addr) in self.code_rows.iter().enumerate() {
            let y = at(CODE_ROW + i as i32);
            if i == self.code_row {
                s.fill(
                    MARGIN - 2,
                    y - 1,
                    RIGHT - MARGIN - 8,
                    ROW,
                    if focus { CURSOR } else { CURSOR_DIM },
                );
            }
            if self.breakpoints.contains(&addr) {
                s.fill(MARGIN + 1, y + 1, 5, 5, BREAK);
            }
            let ins = disassemble(addr, |a| system.peek_logical(a));
            let mut bytes: String = ins
                .bytes
                .iter()
                .take(3)
                .map(|b| format!("{b:02X} "))
                .collect();
            if ins.bytes.len() > 3 {
                bytes.push_str("..");
            }
            let marker = if addr == pc { ">" } else { " " };
            let colour = if addr == pc { PC } else { TEXT };
            s.text(
                font,
                MARGIN + ADVANCE,
                y,
                &format!("{marker}{addr:04X}  {bytes:<11} {}", ins.text),
                colour,
            );
        }
    }

    fn draw_memory(&self, s: &mut Surface, font: &Font, system: &System) {
        let at = |row: i32| MARGIN + row * ROW;
        let focus = self.focus == Pane::Memory;
        let title = match self.space {
            Space::Cpu => "Memory  (CPU addresses)".to_string(),
            Space::Vram => format!("Memory  (VRAM of VDC{}, words)", self.vdc + 1),
        };
        s.text(
            font,
            MARGIN,
            at(MEM_ROW - 1),
            &title,
            if focus { HEAD } else { DIM },
        );
        let vdc = vdc_of(system, self.vdc);
        for r in 0..MEM_ROWS {
            let base = self
                .mem_addr
                .wrapping_add((r as u16).wrapping_mul(self.per_row()));
            let line = match self.space {
                Space::Cpu => {
                    let bytes: Vec<u8> = (0..16)
                        .map(|i| system.peek_logical(base.wrapping_add(i)))
                        .collect();
                    let hexes: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
                    let text: String = bytes
                        .iter()
                        .map(|&b| {
                            if (0x20..0x7F).contains(&b) {
                                b as char
                            } else {
                                '.'
                            }
                        })
                        .collect();
                    format!("{base:04X}  {}  {text}", hexes.join(" "))
                }
                Space::Vram => {
                    let words: Vec<String> = (0..8)
                        .map(|i| format!("{:04X}", vdc.vram_word(base.wrapping_add(i))))
                        .collect();
                    format!("{base:04X}  {}", words.join(" "))
                }
            };
            s.text(font, MARGIN, at(MEM_ROW + r as i32), &line, TEXT);
        }
    }

    fn draw_vdc(&self, s: &mut Surface, font: &Font, system: &System) {
        let at = |row: i32| MARGIN + row * ROW;
        let sgx = system.bus().sgx.is_some();
        let vdc = vdc_of(system, self.vdc);
        let title = if sgx {
            format!("VDC{}  (1 / 2 to switch)", self.vdc + 1)
        } else {
            "VDC".to_string()
        };
        s.text(font, RIGHT, at(0), &title, HEAD);
        let regs = vdc.registers();
        for (i, name) in VDC_NAMES.iter().enumerate() {
            if *name == "-" {
                continue;
            }
            let (col, row) = (i as i32 / 10, i as i32 % 10);
            s.text(
                font,
                RIGHT + col * 27 * ADVANCE,
                at(1 + row),
                &format!("{i:02X} {name:<5}{:04X}", regs[i]),
                TEXT,
            );
        }
        let (first, last) = vdc.display_window();
        let clock = match system.bus().vce.dot_clock() {
            posthu_core::vce::DotClock::Mhz5 => "5.37",
            posthu_core::vce::DotClock::Mhz7 => "7.16",
            posthu_core::vce::DotClock::Mhz10 => "10.74",
        };
        s.text(
            font,
            RIGHT,
            at(11),
            &format!(
                "lines {first}..{last}  width {}  dots {clock} MHz",
                vdc.display_width()
            ),
            DIM,
        );
    }

    fn draw_palette(&self, s: &mut Surface, font: &Font, system: &System) {
        let at = |row: i32| MARGIN + row * ROW;
        s.text(
            font,
            RIGHT,
            at(13),
            "Palette  (background, then sprites)",
            HEAD,
        );
        let vce = &system.bus().vce;
        let top = at(14);
        for i in 0..512u16 {
            let (col, row) = (i32::from(i % 16), i32::from(i / 16));
            // Two blocks of 16 palettes side by side: background, sprites.
            let (block, row) = (row / 16, row % 16);
            let x = RIGHT + block * 168 + col * 10;
            let y = top + row * 6;
            s.fill(x, y, 9, 5, 0xFF00_0000 | vce.rgb(i));
        }
        // Mark the tile palette.
        let (block, row) = (
            i32::from(self.tile_palette) / 16,
            i32::from(self.tile_palette) % 16,
        );
        if self.lower == Lower::Tiles {
            s.fill(RIGHT + block * 168 - 4, top + row * 6 + 1, 2, 3, HEAD);
        }
    }

    fn draw_tiles(&self, s: &mut Surface, font: &Font, system: &System) {
        let at = |row: i32| MARGIN + row * ROW;
        let first = self.tile_page * TILES_PER_PAGE;
        s.text(
            font,
            RIGHT,
            at(24),
            &format!(
                "Tiles {first:03X}-{:03X}  palette {}{}",
                first + TILES_PER_PAGE - 1,
                self.tile_palette % 16,
                if self.tile_palette >= 16 {
                    " (sprite)"
                } else {
                    ""
                }
            ),
            HEAD,
        );
        let vdc = vdc_of(system, self.vdc);
        let vce = &system.bus().vce;
        let (left, top) = (RIGHT, at(25));
        for t in 0..TILES_PER_PAGE {
            let (tx, ty) = (i32::from(t % 32) * 10, i32::from(t / 32) * 10);
            for y in 0..8u16 {
                for x in 0..8u16 {
                    let c = vdc.tile_pixel(first + t, x, y);
                    let argb = 0xFF00_0000 | vce.rgb(self.tile_palette * 16 + c);
                    s.fill(
                        left + tx + i32::from(x),
                        top + ty + i32::from(y),
                        1,
                        1,
                        argb,
                    );
                }
            }
        }
    }

    fn draw_sprites(&self, s: &mut Surface, font: &Font, system: &System) {
        let at = |row: i32| MARGIN + row * ROW;
        s.text(
            font,
            RIGHT,
            at(24),
            "Sprites  (x, y, pattern, palette, size)",
            HEAD,
        );
        let vdc = vdc_of(system, self.vdc);
        for n in 0..64 {
            let [y, x, pattern, attr] = vdc.sat_entry(n);
            let w = if attr & 0x0100 != 0 { 32 } else { 16 };
            let h = [16, 32, 64, 64][usize::from((attr >> 12) & 3)];
            let flip = match (attr & 0x0800 != 0, attr & 0x8000 != 0) {
                (false, false) => "  ",
                (true, false) => "h ",
                (false, true) => " v",
                (true, true) => "hv",
            };
            let behind = if attr & 0x80 == 0 { "b" } else { " " };
            let text = format!(
                "{n:02} {:3} {:3} {:03X} {:X} {w}x{h:<2}{flip}{behind}",
                x & 0x3FF,
                y & 0x3FF,
                (pattern >> 1) & 0x3FF,
                attr & 0xF,
            );
            let (col, row) = (n as i32 / 32, n as i32 % 32);
            let blank = x & 0x3FF == 0 && y & 0x3FF == 0;
            s.text(
                font,
                RIGHT + col * 28 * ADVANCE,
                at(25 + row),
                &text,
                if blank { DIM } else { TEXT },
            );
        }
    }

    fn draw_log(&mut self, s: &mut Surface, font: &Font, system: &System) {
        let at = |row: i32| MARGIN + row * ROW;
        let Some(trace) = system.trace() else {
            s.text(font, RIGHT, at(24), "Frame log: off", HEAD);
            return;
        };
        let ((entries, full), which) = if self.halted {
            (trace.this_frame(), "this frame so far")
        } else {
            (trace.last_frame(), "last frame")
        };
        let shown: Vec<&Entry> = entries
            .iter()
            .filter(|e| !self.log_quiet || !is_noise(&e.event))
            .collect();
        self.log_top = self.log_top.min(shown.len().saturating_sub(LOG_ROWS));
        let (_, draw_at) = system.line_position();
        s.text(
            font,
            RIGHT,
            at(24),
            &format!(
                "Log: {which}, {}{}{}  drawn at +{draw_at}",
                shown.len(),
                if full { "+" } else { "" },
                if self.log_quiet { " quiet" } else { "" }
            ),
            HEAD,
        );
        let sgx = system.bus().sgx.is_some();
        for (row, entry) in shown.iter().skip(self.log_top).take(LOG_ROWS).enumerate() {
            let next = if entry.drawn_on != entry.line {
                format!(">{:<3}", entry.drawn_on)
            } else {
                "    ".into()
            };
            let pc = entry.pc.map_or("    ".into(), |pc| format!("{pc:04X}"));
            let (text, colour) = describe(&entry.event, sgx);
            s.text(
                font,
                RIGHT,
                at(25 + row as i32),
                &format!("{:3} +{:4} {next} {pc} {text}", entry.line, entry.position),
                colour,
            );
        }
    }

    fn draw_help(&self, s: &mut Surface, font: &Font) {
        let y = MARGIN + HELP_ROW * ROW;
        if let Some(text) = &self.entry {
            let pane = match self.focus {
                Pane::Code => "code",
                Pane::Memory => "memory",
            };
            s.text(
                font,
                MARGIN,
                y,
                &format!("Go to ({pane}) address: ${text}_   Enter go, Esc cancel"),
                HEAD,
            );
            return;
        }
        s.text(
            font,
            MARGIN,
            y,
            "Space run/pause  S step  O step over  L line  F frame  B breakpoint  G go to  Home PC",
            DIM,
        );
        s.text(
            font,
            MARGIN,
            y + ROW,
            "Tab code/memory  V CPU/VRAM  T tiles/sprites/log  P palette  , . tile page  [ ] log page  Q quiet  F12 close",
            DIM,
        );
    }
}

/// Events the quiet frame log leaves out: colour writes and timer
/// interrupts, which some games make hundreds of times a frame.
fn is_noise(event: &Event) -> bool {
    matches!(
        event,
        Event::VceColour { .. } | Event::Interrupt { vector: 0xFFFA }
    )
}

/// A frame log event as text, and its colour.
fn describe(event: &Event, sgx: bool) -> (String, u32) {
    let chip = |n: u8| {
        if sgx {
            format!("VDC{}", n + 1)
        } else {
            "VDC".into()
        }
    };
    match *event {
        Event::VdcRegister {
            chip: n,
            reg,
            value,
            high,
        } => {
            let name = VDC_NAMES.get(usize::from(reg)).copied().unwrap_or("-");
            let byte = if high { "hi" } else { "lo" };
            (
                format!("{} {reg:02X} {name:<5}{byte} {value:04X}", chip(n)),
                TEXT,
            )
        }
        Event::VceControl { value } => (format!("VCE control {value:02X}"), DIM),
        Event::VceColour { index, value } => (format!("VCE colour {index:03X} = {value:03X}"), DIM),
        Event::Vpc { reg, value } => (format!("VPC {reg:X} = {value:02X}"), DIM),
        Event::VdcFlags { chip: n, flags } => {
            let names = [
                (status::CR, "collision"),
                (status::OR, "overflow"),
                (status::RR, "raster"),
                (status::DS, "SATB DMA"),
                (status::DV, "VRAM DMA"),
                (status::VD, "vblank"),
            ];
            let set: Vec<&str> = names
                .iter()
                .filter(|(bit, _)| flags & bit != 0)
                .map(|&(_, name)| name)
                .collect();
            (format!("{} flag: {}", chip(n), set.join(", ")), HEAD)
        }
        Event::Interrupt { vector } => {
            let name = match vector {
                0xFFF8 => "IRQ1 (VDC)",
                0xFFFA => "timer",
                0xFFF6 => "IRQ2 (CD / BRK)",
                _ => "interrupt",
            };
            (format!("-> {name} handler"), PC)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posthu_core::{Cartridge, Model};

    /// A card whose reset code is NOP; JSR $E010; NOP; BRA -6, with an RTS
    /// at $E010.
    fn system() -> System {
        let mut rom = vec![0xEA; 0x2000];
        rom[..7].copy_from_slice(&[0xEA, 0x20, 0x10, 0xE0, 0xEA, 0x80, 0xF9]);
        rom[0x10] = 0x60;
        rom[0x1FFE] = 0x00;
        rom[0x1FFF] = 0xE0;
        System::new(Cartridge::from_bytes(rom, Model::PcEngine).unwrap())
    }

    #[test]
    fn breakpoints_halt_and_step_over_returns() {
        let mut sys = system();
        let mut d = Debugger::new();
        d.show(Some(&sys));
        d.breakpoints.insert(0xE001);
        assert!(d.run_frame(&mut sys));
        assert!(d.halted);
        assert_eq!(sys.cpu().pc, 0xE001);
        assert_eq!(d.cursor_addr(&sys), 0xE001, "the cursor follows the PC");

        // Step over the JSR: runs on until the PC is back after it.
        d.key(Keycode::O, false, Some(&mut sys));
        assert!(!d.halted);
        assert!(d.run_frame(&mut sys));
        assert_eq!(sys.cpu().pc, 0xE004);

        // A plain step goes into the call.
        d.key(Keycode::Space, false, Some(&mut sys));
        assert!(d.run_frame(&mut sys), "back at the breakpoint");
        d.key(Keycode::S, false, Some(&mut sys));
        assert_eq!(sys.cpu().pc, 0xE010);

        // With the debugger closed, breakpoints don't apply.
        d.hide();
        assert!(!d.run_frame(&mut sys));
    }

    #[test]
    fn listing_steps_backwards_by_whole_instructions() {
        let sys = system();
        assert_eq!(Debugger::back(&sys, 0xE004), 0xE001, "over the 3-byte JSR");
        assert_eq!(Debugger::back(&sys, 0xE005), 0xE004);
        assert_eq!(Debugger::back(&sys, 0xE007), 0xE005, "over the BRA");
    }

    #[test]
    fn goto_and_breakpoint_by_keys() {
        let mut sys = system();
        let mut d = Debugger::new();
        d.show(Some(&sys));
        for k in [
            Keycode::G,
            Keycode::E,
            Keycode::_0,
            Keycode::_0,
            Keycode::_4,
        ] {
            d.key(k, false, Some(&mut sys));
        }
        d.key(Keycode::Return, false, Some(&mut sys));
        assert_eq!(d.cursor_addr(&sys), 0xE004);
        d.key(Keycode::B, false, Some(&mut sys));
        assert!(d.breakpoints.contains(&0xE004));
        // Memory goto aligns to the row.
        d.key(Keycode::Tab, false, Some(&mut sys));
        for k in [
            Keycode::G,
            Keycode::_2,
            Keycode::_0,
            Keycode::_1,
            Keycode::_7,
        ] {
            d.key(k, false, Some(&mut sys));
        }
        d.key(Keycode::Return, false, Some(&mut sys));
        assert_eq!(d.mem_addr, 0x2010);
    }

    #[test]
    fn draws_within_the_surface() {
        let mut sys = system();
        sys.run_frame();
        let mut d = Debugger::new();
        d.show(Some(&sys));
        let (mut s, font) = (Surface::new(), Font::new());
        d.draw(&mut s, &font, Some(&sys));
        assert_eq!((s.width, s.height), (WIDTH, HEIGHT));
        d.key(Keycode::T, false, Some(&mut sys));
        d.key(Keycode::V, false, Some(&mut sys));
        d.draw(&mut s, &font, Some(&sys));
        d.draw(&mut s, &font, None);
    }

    #[test]
    fn frame_log_view_pages_and_filters() {
        let mut sys = system();
        sys.set_trace(true);
        sys.run_frame();
        sys.run_frame();
        let mut d = Debugger::new();
        d.show(Some(&sys));
        d.key(Keycode::T, false, Some(&mut sys));
        d.key(Keycode::T, false, Some(&mut sys));
        assert_eq!(d.lower, Lower::Log);
        let (mut s, font) = (Surface::new(), Font::new());
        d.draw(&mut s, &font, Some(&sys));
        // Paging past the end is held at the last page.
        d.key(Keycode::RightBracket, true, Some(&mut sys));
        d.draw(&mut s, &font, Some(&sys));
        let (entries, _) = sys.trace().unwrap().last_frame();
        assert_eq!(d.log_top, entries.len().saturating_sub(LOG_ROWS));
        d.key(Keycode::LeftBracket, true, Some(&mut sys));
        assert_eq!(d.log_top, 0);
        d.key(Keycode::Q, false, Some(&mut sys));
        assert!(d.log_quiet);
        d.key(Keycode::T, false, Some(&mut sys));
        assert_eq!(d.lower, Lower::Tiles);
    }

    #[test]
    fn frame_log_text() {
        let (text, _) = describe(
            &Event::VdcRegister {
                chip: 1,
                reg: 8,
                value: 0x34,
                high: false,
            },
            true,
        );
        assert_eq!(text, "VDC2 08 BYR  lo 0034");
        let (text, _) = describe(
            &Event::VdcFlags {
                chip: 0,
                flags: status::RR | status::VD,
            },
            false,
        );
        assert_eq!(text, "VDC flag: raster, vblank");
    }
}
