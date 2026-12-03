//! CD-ROM² interface unit: the drive (an NEC SCSI-like device), its
//! interface registers at $1800-$18FF, 64 KiB of RAM, CD audio playback,
//! the ADPCM voice chip and the audio fader.
//!
//! # Drive protocol
//!
//! The host selects the drive by writing $1800, then exchanges bytes on
//! $1801 with an ACK handshake (bit 7 of $1802): the drive raises REQ (bit
//! 6 of $1800) when it has or wants a byte; the host sets ACK, the drive
//! drops REQ, the host clears ACK and the drive moves on. $1808 reads a data
//! byte and acknowledges it in one go, which the BIOS uses to read whole
//! sectors in a tight loop. The phase shows in $1800:
//!
//! | $1800 & $F8 | Phase                       |
//! |-------------|-----------------------------|
//! | $D0         | command (host sends bytes)  |
//! | $C8         | data in (drive sends bytes) |
//! | $D8         | status                      |
//! | $F8         | message in                  |
//! | $00         | bus free                    |
//!
//! Interrupt flags ($1803, enabled by the same bits of $1802; IRQ2):
//! $04 ADPCM half-way, $08 ADPCM end, $20 command done (status phase
//! reached), $40 data ready (a sector can be read).
//!
//! Commands: TEST UNIT READY ($00), REQUEST SENSE ($03), READ(6) ($08),
//! and NEC's audio commands: set play start ($D8), set play end and mode
//! ($D9), pause ($DA), read sub-channel Q ($DD) and read the table of
//! contents ($DE).

use crate::adpcm::Adpcm;
use crate::disc::{self, DATA_SECTOR, Disc, RAW_SECTOR, TrackKind, bcd};

/// Master clock cycles per second.
const MASTER_HZ: u64 = 21_477_273;
/// One sector at single speed (1/75 s).
const MASTER_PER_SECTOR: u32 = (MASTER_HZ / 75) as u32;
/// Seek time: a fixed part plus a part proportional to the distance, up
/// to about half a second across the disc.
const SEEK_BASE: u32 = (MASTER_HZ / 50) as u32;
const SEEK_FULL_DISC: u64 = MASTER_HZ / 2;
const DISC_SECTORS: u64 = 75 * 60 * 74;
/// Output sample timing, matching the PSG's: each master cycle advances a
/// phase by 48000 × 11; a sample is due every 236 250 000.
const PHASE_PER_MASTER: u64 = crate::psg::SAMPLE_RATE as u64 * 11;
const PHASE_PER_SAMPLE: u64 = 236_250_000;
/// CD audio (44.1 kHz) per output sample (48 kHz).
const CDDA_STEP: f64 = 44_100.0 / crate::psg::SAMPLE_RATE as f64;
/// Mix levels relative to the PSG's ±1 output.
const CDDA_GAIN: f32 = 0.5;
const ADPCM_GAIN: f32 = 0.5;
/// Synthesis is deferred until a register access or this many cycles.
const MAX_PENDING: u32 = 1 << 16;
/// Undrained audio kept when nobody collects it (two seconds).
const MAX_BUFFERED: usize = crate::psg::SAMPLE_RATE as usize * 2 * 2;

pub mod irq {
    pub const ADPCM_HALF: u8 = 0x04;
    pub const ADPCM_END: u8 = 0x08;
    pub const DONE: u8 = 0x20;
    pub const READY: u8 = 0x40;
}

// $1800 signal bits.
const BSY: u8 = 0x80;
const REQ: u8 = 0x40;
const MSG: u8 = 0x20;
const CD: u8 = 0x10;
const IO: u8 = 0x08;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Phase {
    BusFree,
    Command,
    DataIn,
    Status,
    Message,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum AudioState {
    Stopped,
    Playing,
    Paused,
}

/// What happens when CD audio reaches its end position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum EndMode {
    Stop,
    Repeat,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct CdUnit {
    #[serde(skip)]
    disc: Option<Disc>,
    /// Data sectors delivered since power-on (diagnostics; not saved).
    #[serde(skip)]
    sectors_read: u64,
    /// 64 KiB of RAM at banks $80-$87.
    #[serde(with = "crate::state_codec::bytes")]
    pub ram: Vec<u8>,

    // Interface registers.
    irq_enable: u8,
    ack: bool,
    irq_status: u8,
    host_data: u8,
    reset_line: bool,
    fader: u8,
    /// Toggles on each CD-DA sample latch; tells $1805/$1806 which channel.
    sample_channel: bool,
    latched_sample: i16,

    // Drive.
    phase: Phase,
    req: bool,
    drive_data: u8,
    // The buffers whose length varies are saved after the rest of the
    // machine ([`CdUnit::buffers`]), so in rewind the rest keeps its
    // position from one state to the next.
    #[serde(skip)]
    command: Vec<u8>,
    #[serde(skip)]
    buffer: Vec<u8>,
    buffer_pos: usize,
    /// Sectors still to read, and the next one.
    read_lba: u32,
    read_left: u32,
    /// Master cycles until the next drive event (a sector being ready, or
    /// a delayed status), or `None`.
    event_in: Option<u32>,
    status_byte: u8,

    // CD audio.
    audio: AudioState,
    audio_start: u32,
    audio_end: u32,
    audio_mode: EndMode,
    audio_lba: u32,
    /// The CD audio sector being played (with the frame carried over from
    /// the last). Saved: without it a restored state skips the rest of the
    /// sector, which run-ahead would do every frame.
    #[serde(skip)]
    audio_frames: Vec<(i16, i16)>,
    audio_pos: f64,

    pub adpcm: Adpcm,
    /// ADPCM DMA ($180B): CD data goes straight into ADPCM RAM.
    adpcm_dma: u8,

    // Volume fades ($180F): current gains and how much they drop per sample.
    cdda_volume: f32,
    adpcm_volume: f32,
    fade_step: f32,

    pending: u32,
    sample_phase: u64,
    /// Mixed samples not yet added to the PSG's output (saved, so a
    /// restored state plays on without a gap).
    #[serde(skip)]
    output: Vec<f32>,
    super_card_id: Option<bool>,
}

/// [`CdUnit::buffers`], for saving.
#[derive(serde::Serialize)]
pub(crate) struct BuffersRef<'a> {
    #[serde(with = "crate::state_codec::bytes")]
    command: &'a [u8],
    #[serde(with = "crate::state_codec::bytes")]
    buffer: &'a [u8],
    audio_frames: &'a [(i16, i16)],
    output: &'a [f32],
}

/// The same, loaded.
#[derive(serde::Deserialize)]
pub(crate) struct Buffers {
    #[serde(with = "crate::state_codec::bytes")]
    command: Vec<u8>,
    #[serde(with = "crate::state_codec::bytes")]
    buffer: Vec<u8>,
    audio_frames: Vec<(i16, i16)>,
    output: Vec<f32>,
}

impl CdUnit {
    /// Whether a loaded state's values are ones the CD unit can hold.
    pub(crate) fn state_ok(&self) -> bool {
        self.ram.len() == 0x1_0000
            && self.adpcm.state_ok()
            && self.buffer_pos <= self.buffer.len()
            // The sector being played, with one frame carried over.
            && self.audio_frames.len() <= RAW_SECTOR / 4 + 1
            && (0.0..=(RAW_SECTOR / 4 + 1) as f64).contains(&self.audio_pos)
            && [self.cdda_volume, self.adpcm_volume, self.fade_step]
                .iter()
                .all(|v| v.is_finite())
            && self.output.len() <= MAX_BUFFERED
            // Audio still to make: no more than one call to `run` defers.
            && self.pending < MAX_PENDING
            && self.sample_phase < PHASE_PER_SAMPLE
    }

    /// A CD unit with `disc` in the drive. `super_card` is `Some` with a
    /// Super System Card inserted (`Some(true)` for the US one), which
    /// answers at $18C5-$18C7.
    pub fn new(disc: Option<Disc>, super_card: Option<bool>) -> Self {
        Self {
            disc,
            sectors_read: 0,
            ram: vec![0; 0x1_0000],
            irq_enable: 0,
            ack: false,
            irq_status: 0,
            host_data: 0,
            reset_line: false,
            fader: 0,
            sample_channel: false,
            latched_sample: 0,
            phase: Phase::BusFree,
            req: false,
            drive_data: 0,
            command: Vec::new(),
            buffer: Vec::new(),
            buffer_pos: 0,
            read_lba: 0,
            read_left: 0,
            event_in: None,
            status_byte: 0,
            audio: AudioState::Stopped,
            audio_start: 0,
            audio_end: 0,
            audio_mode: EndMode::Stop,
            audio_lba: 0,
            audio_frames: Vec::new(),
            audio_pos: 0.0,
            adpcm: Adpcm::default(),
            adpcm_dma: 0,
            cdda_volume: 1.0,
            adpcm_volume: 1.0,
            fade_step: 0.0,
            pending: 0,
            sample_phase: 0,
            output: Vec::new(),
            super_card_id: super_card,
        }
    }

    /// Data sectors the drive has delivered since power-on (not kept in
    /// save states). A game that loads shows hundreds; a System Card that
    /// refused the disc, a handful.
    pub fn sectors_read(&self) -> u64 {
        self.sectors_read
    }

    pub fn disc(&self) -> Option<&Disc> {
        self.disc.as_ref()
    }

    /// Re-attaches the disc after loading a save state.
    pub(crate) fn take_disc_from(&mut self, other: &mut CdUnit) {
        self.disc = other.disc.take();
    }

    /// The buffers whose length varies, for saving at the end of a state.
    pub(crate) fn buffers(&self) -> BuffersRef<'_> {
        BuffersRef {
            command: &self.command,
            buffer: &self.buffer,
            audio_frames: &self.audio_frames,
            output: &self.output,
        }
    }

    pub(crate) fn restore_buffers(&mut self, b: Buffers) {
        self.command = b.command;
        self.buffer = b.buffer;
        self.audio_frames = b.audio_frames;
        self.output = b.output;
    }

    /// IRQ2 output.
    pub fn irq(&self) -> bool {
        self.irq_status & self.irq_enable & 0x7C != 0
    }

    // --- interface registers ------------------------------------------------------

    fn signals(&self) -> u8 {
        let phase = match self.phase {
            Phase::BusFree => 0,
            Phase::Command => BSY | CD,
            Phase::DataIn => BSY | IO,
            Phase::Status => BSY | CD | IO,
            Phase::Message => BSY | MSG | CD | IO,
        };
        phase | if self.req { REQ } else { 0 }
    }

    pub fn read(&mut self, offset: u16) -> u8 {
        self.catch_up();
        match offset & 0xFF {
            0x00 => self.signals(),
            0x01 => self.drive_data,
            0x02 => self.irq_enable | if self.ack { 0x80 } else { 0 },
            0x03 => {
                let channel = if self.sample_channel { 0x02 } else { 0 };
                self.irq_status | channel
            }
            0x04 => {
                if self.reset_line {
                    0x02
                } else {
                    0
                }
            }
            0x05 => self.latched_sample as u8,
            0x06 => (self.latched_sample >> 8) as u8,
            0x08 => {
                // Data byte with automatic acknowledge.
                let value = self.drive_data;
                if self.phase == Phase::DataIn && self.req {
                    self.advance_data_in();
                }
                value
            }
            0x0A => self.adpcm.read_data(),
            0x0B => self.adpcm_dma,
            // Bit 2 is a momentary "write in progress" flag; writes here are
            // instant, so it reads clear (the BIOS waits for it to clear
            // while a DMA is still running).
            0x0C => self.adpcm.status(false),
            0x0D => self.adpcm.control(),
            // The Super System Card's signature: $AA $55, version 3. It is on
            // the card, so a US card's reversed bus reverses it too.
            0xC5..=0xC7 => match self.super_card_id {
                Some(us) => {
                    let value = [0xAA, 0x55, 0x03][usize::from(offset & 0xFF) - 0xC5];
                    if us { u8::reverse_bits(value) } else { value }
                }
                None => 0xFF,
            },
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, offset: u16, value: u8) {
        self.catch_up();
        match offset & 0xFF {
            0x00 => self.select(),
            0x01 => self.host_data = value,
            0x02 => {
                self.irq_enable = value & 0x7F;
                let ack = value & 0x80 != 0;
                if ack && !self.ack {
                    self.ack_rising();
                } else if !ack && self.ack {
                    self.ack_falling();
                }
                self.ack = ack;
            }
            0x04 => {
                let reset = value & 0x02 != 0;
                if reset && !self.reset_line {
                    self.reset_drive();
                }
                self.reset_line = reset;
            }
            0x05 => {
                // Latch the current CD audio sample for $1805/$1806.
                self.sample_channel = !self.sample_channel;
                self.latched_sample = self.current_cdda_sample(self.sample_channel);
            }
            0x08 => self.adpcm.set_address_low(value),
            0x09 => self.adpcm.set_address_high(value),
            0x0A => self.adpcm.write_data(value),
            0x0B => self.adpcm_dma = value & 0x03,
            0x0D => self.adpcm.set_control(value),
            0x0E => self.adpcm.set_rate(value),
            0x0F => self.set_fader(value),
            _ => {}
        }
    }

    fn set_fader(&mut self, value: u8) {
        self.fader = value;
        if value & 0x08 == 0 {
            self.cdda_volume = 1.0;
            self.adpcm_volume = 1.0;
            self.fade_step = 0.0;
        } else {
            // Bit 2 picks the fast (2.5 s) or slow (6 s) fade.
            let seconds = if value & 0x04 != 0 { 2.5 } else { 6.0 };
            self.fade_step = 1.0 / (seconds * crate::psg::SAMPLE_RATE as f32);
        }
    }

    fn reset_drive(&mut self) {
        self.phase = Phase::BusFree;
        self.req = false;
        self.command.clear();
        self.read_left = 0;
        self.event_in = None;
        self.audio = AudioState::Stopped;
        self.irq_status &= !(irq::DONE | irq::READY);
    }

    // --- drive: bus phases -----------------------------------------------------------

    fn select(&mut self) {
        if self.phase != Phase::BusFree {
            return;
        }
        self.phase = Phase::Command;
        self.command.clear();
        self.req = true;
        self.irq_status &= !(irq::DONE | irq::READY);
    }

    fn ack_rising(&mut self) {
        if self.req {
            self.req = false;
            if self.phase == Phase::Command {
                self.command.push(self.host_data);
            }
        }
    }

    fn ack_falling(&mut self) {
        if self.req {
            return; // no byte was taken
        }
        match self.phase {
            Phase::Command => {
                let len = match self.command.first() {
                    Some(&op) if op < 0x20 => 6,
                    Some(_) => 10,
                    None => return,
                };
                if self.command.len() >= len {
                    self.execute();
                } else {
                    self.req = true;
                }
            }
            Phase::DataIn => self.advance_data_in_after_ack(),
            Phase::Status => {
                self.phase = Phase::Message;
                self.drive_data = 0;
                self.req = true;
            }
            Phase::Message => {
                self.phase = Phase::BusFree;
                self.drive_data = 0;
            }
            Phase::BusFree => {}
        }
    }

    /// $1808: take the current data byte and move on at once.
    fn advance_data_in(&mut self) {
        self.req = false;
        self.advance_data_in_after_ack();
    }

    fn advance_data_in_after_ack(&mut self) {
        self.buffer_pos += 1;
        if let Some(&b) = self.buffer.get(self.buffer_pos) {
            self.drive_data = b;
            self.req = true;
            return;
        }
        // Buffer emptied.
        self.irq_status &= !irq::READY;
        if self.read_left > 0 {
            self.event_in = Some(MASTER_PER_SECTOR);
        } else {
            self.enter_status(0);
        }
    }

    fn enter_status(&mut self, status: u8) {
        // An ADPCM DMA ends with the transfer: $180B reads clear again.
        // (Garou Densetsu Special polls bit 0 for this; the BIOS clears
        // the register itself after waiting for DONE.)
        self.adpcm_dma = 0;
        self.phase = Phase::Status;
        self.status_byte = status;
        self.drive_data = status;
        self.req = true;
        self.irq_status |= irq::DONE;
    }

    /// Sends `bytes` in a data-in phase, then status.
    fn send_data(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return self.enter_status(0);
        }
        self.buffer = bytes;
        self.buffer_pos = 0;
        self.drive_data = self.buffer[0];
        self.phase = Phase::DataIn;
        self.req = true;
    }

    // --- drive: commands ------------------------------------------------------------------

    /// Decodes a position from an audio command (bytes 2-4, type in byte 9).
    fn audio_position(&self, cmd: &[u8]) -> u32 {
        match cmd[9] & 0xC0 {
            0x00 => u32::from(cmd[2]) << 16 | u32::from(cmd[3]) << 8 | u32::from(cmd[4]),
            0x40 => disc::msf_to_lba(
                disc::from_bcd(cmd[2]),
                disc::from_bcd(cmd[3]),
                disc::from_bcd(cmd[4]),
            ),
            0x80 => {
                let track = disc::from_bcd(cmd[2]) as u8;
                let disc = self.disc.as_ref();
                disc.and_then(|d| d.track(track))
                    .map(|t| t.start)
                    .or(disc.map(Disc::leadout))
                    .unwrap_or(0)
            }
            _ => 0,
        }
    }

    fn execute(&mut self) {
        let cmd = std::mem::take(&mut self.command);
        let mut cmd10 = [0u8; 10];
        cmd10[..cmd.len().min(10)].copy_from_slice(&cmd[..cmd.len().min(10)]);
        let c = &cmd10;
        match c[0] {
            0x08 => {
                // READ(6): 21-bit LBA, sector count (0 = 256).
                let lba = (u32::from(c[1] & 0x1F) << 16) | (u32::from(c[2]) << 8) | u32::from(c[3]);
                let count = if c[4] == 0 { 256 } else { u32::from(c[4]) };
                self.audio = AudioState::Stopped;
                let distance = u64::from(lba.abs_diff(self.read_lba));
                let seek =
                    SEEK_BASE + (distance.min(DISC_SECTORS) * SEEK_FULL_DISC / DISC_SECTORS) as u32;
                self.read_lba = lba;
                self.read_left = count;
                self.phase = Phase::DataIn;
                self.req = false;
                self.event_in = Some(seek + MASTER_PER_SECTOR);
            }
            0xD8 => {
                // Audio start: seek there, then play (bit 0 of byte 1) or pause.
                self.audio_start = self.audio_position(c);
                self.audio_lba = self.audio_start;
                self.audio_frames.clear();
                self.audio_pos = 0.0;
                self.audio_end = self.disc.as_ref().map_or(0, Disc::leadout);
                self.audio_mode = EndMode::Stop;
                self.audio = if c[1] & 0x01 != 0 {
                    AudioState::Playing
                } else {
                    AudioState::Paused
                };
                self.enter_status(0);
            }
            0xD9 => {
                // Audio end and mode; starts playback from the start position.
                self.audio_end = self.audio_position(c);
                match c[1] & 0x03 {
                    0 => {
                        self.audio = AudioState::Stopped;
                        self.enter_status(0);
                    }
                    1 => {
                        self.audio_mode = EndMode::Repeat;
                        self.audio = AudioState::Playing;
                        self.enter_status(0);
                    }
                    2 => {
                        // Play once. The BIOS does not wait for this
                        // status; it flushes it (ACKing through status and
                        // message) when it next finds the drive busy, so
                        // the status must be ready at once.
                        self.audio_mode = EndMode::Stop;
                        self.audio = AudioState::Playing;
                        self.enter_status(0);
                    }
                    _ => {
                        self.audio_mode = EndMode::Stop;
                        self.audio = AudioState::Playing;
                        self.enter_status(0);
                    }
                }
            }
            0xDA => {
                if self.audio == AudioState::Playing {
                    self.audio = AudioState::Paused;
                }
                self.enter_status(0);
            }
            0xDD => {
                let data = self.subchannel_q();
                self.send_data(data.to_vec());
            }
            0xDE => {
                let data = self.table_of_contents(c[1], c[2]);
                self.send_data(data);
            }
            0x03 => self.send_data(vec![0; 10]),
            _ => self.enter_status(0),
        }
    }

    fn subchannel_q(&self) -> [u8; 10] {
        let status = match self.audio {
            AudioState::Playing => 0,
            AudioState::Paused => 2,
            AudioState::Stopped => 3,
        };
        let lba = self.audio_lba;
        let track = self.disc.as_ref().and_then(|d| d.track_at(lba).cloned());
        let (number, start, data) = track.map_or((1, 0, false), |t| {
            (t.number, t.start, t.kind == TrackKind::Data)
        });
        let rel = lba.saturating_sub(start);
        let (rm, rs, rf) = (rel / 4500, rel / 75 % 60, rel % 75);
        let (am, as_, af) = disc::lba_to_msf(lba);
        [
            status,
            if data { 0x41 } else { 0x01 },
            bcd(u32::from(number)),
            0x01,
            bcd(rm),
            bcd(rs),
            bcd(rf),
            bcd(am),
            bcd(as_),
            bcd(af),
        ]
    }

    fn table_of_contents(&self, kind: u8, track: u8) -> Vec<u8> {
        let Some(disc) = self.disc.as_ref() else {
            return vec![0; 4];
        };
        let tracks = disc.tracks();
        match kind {
            0 => {
                let first = tracks.first().map_or(1, |t| t.number);
                let last = tracks.last().map_or(1, |t| t.number);
                vec![bcd(u32::from(first)), bcd(u32::from(last))]
            }
            1 => {
                let (m, s, f) = disc::lba_to_msf(disc.leadout());
                vec![bcd(m), bcd(s), bcd(f)]
            }
            _ => {
                let number = disc::from_bcd(track) as u8;
                let (start, kind) = disc.track(number).map_or((disc.leadout(), 0), |t| {
                    (t.start, if t.kind == TrackKind::Data { 0x04 } else { 0 })
                });
                let (m, s, f) = disc::lba_to_msf(start);
                vec![bcd(m), bcd(s), bcd(f), kind]
            }
        }
    }

    /// A READ's next sector has arrived: fill the buffer and raise REQ.
    fn sector_ready(&mut self) {
        let mut sector = [0u8; DATA_SECTOR];
        let ok = self
            .disc
            .as_mut()
            .is_some_and(|d| d.read_data(self.read_lba, &mut sector).is_ok());
        if !ok {
            // Reading past the end of the disc or without one: report an error.
            self.read_left = 0;
            return self.enter_status(0x02);
        }
        self.read_lba += 1;
        self.read_left -= 1;
        self.sectors_read += 1;
        self.irq_status |= irq::READY;
        self.send_data(sector.to_vec());
    }

    // --- time -----------------------------------------------------------------------

    /// Advances by `master` master cycles.
    pub fn run(&mut self, master: u32) {
        self.pending += master;
        let event_due = self.event_in.is_some_and(|e| self.pending >= e);
        if event_due
            || self.pending >= MAX_PENDING
            || (self.adpcm_dma != 0 && self.phase == Phase::DataIn)
        {
            self.catch_up();
        }
    }

    fn catch_up(&mut self) {
        let mut master = std::mem::take(&mut self.pending);
        while master > 0 {
            let step = self.event_in.map_or(master, |e| e.min(master));
            self.generate_audio(step);
            master -= step;
            if let Some(e) = &mut self.event_in {
                *e -= step;
                if *e == 0 {
                    self.event_in = None;
                    if self.read_left > 0 && self.phase == Phase::DataIn {
                        self.sector_ready();
                    }
                }
            }
            self.run_adpcm_dma();
        }
    }

    /// With ADPCM DMA on, sector data flows into ADPCM RAM as it arrives.
    fn run_adpcm_dma(&mut self) {
        while self.adpcm_dma != 0 && self.phase == Phase::DataIn && self.req {
            self.adpcm.dma_write(self.drive_data);
            self.advance_data_in();
        }
    }

    fn generate_audio(&mut self, master: u32) {
        self.sample_phase += u64::from(master) * PHASE_PER_MASTER;
        while self.sample_phase >= PHASE_PER_SAMPLE {
            self.sample_phase -= PHASE_PER_SAMPLE;
            let (l, r) = self.next_cdda_sample();
            let a = self.adpcm.next_sample(&mut self.irq_status);
            if self.fade_step > 0.0 {
                if self.fader & 0x02 != 0 {
                    self.adpcm_volume = (self.adpcm_volume - self.fade_step).max(0.0);
                } else {
                    self.cdda_volume = (self.cdda_volume - self.fade_step).max(0.0);
                }
            }
            let cd = CDDA_GAIN * self.cdda_volume;
            let ad = a * ADPCM_GAIN * self.adpcm_volume;
            self.output.push(l * cd + ad);
            self.output.push(r * cd + ad);
        }
        if self.output.len() >= MAX_BUFFERED {
            self.output.drain(..MAX_BUFFERED / 2);
        }
    }

    /// Loads the next audio sector into the frame buffer.
    fn fetch_audio_sector(&mut self) -> bool {
        if self.audio_lba >= self.audio_end {
            match self.audio_mode {
                EndMode::Repeat => self.audio_lba = self.audio_start,
                EndMode::Stop => {
                    self.audio = AudioState::Stopped;
                    return false;
                }
            }
        }
        let mut raw = [0u8; RAW_SECTOR];
        let ok = self
            .disc
            .as_mut()
            .is_some_and(|d| d.read_raw(self.audio_lba, &mut raw).is_ok());
        self.audio_lba += 1;
        if !ok {
            self.audio = AudioState::Stopped;
            return false;
        }
        self.audio_frames.clear();
        self.audio_frames
            .extend(raw.as_chunks::<4>().0.iter().map(|f| {
                (
                    i16::from_le_bytes([f[0], f[1]]),
                    i16::from_le_bytes([f[2], f[3]]),
                )
            }));
        true
    }

    fn next_cdda_sample(&mut self) -> (f32, f32) {
        if self.audio != AudioState::Playing {
            return (0.0, 0.0);
        }
        // Keep two frames ahead for interpolation.
        while self.audio_pos as usize + 1 >= self.audio_frames.len() {
            let carry = self.audio_frames.last().copied();
            let consumed = self.audio_frames.len() as f64;
            if !self.fetch_audio_sector() {
                return (0.0, 0.0);
            }
            if let Some(last) = carry {
                self.audio_frames.insert(0, last);
                self.audio_pos -= consumed - 1.0;
            } else {
                self.audio_pos = 0.0;
            }
        }
        let i = self.audio_pos as usize;
        let t = (self.audio_pos - i as f64) as f32;
        let (a, b) = (self.audio_frames[i], self.audio_frames[i + 1]);
        self.audio_pos += CDDA_STEP;
        let mix = |x: i16, y: i16| (f32::from(x) * (1.0 - t) + f32::from(y) * t) / 32768.0;
        (mix(a.0, b.0), mix(a.1, b.1))
    }

    fn current_cdda_sample(&self, right: bool) -> i16 {
        let i = self.audio_pos as usize;
        self.audio_frames
            .get(i)
            .map_or(0, |&(l, r)| if right { r } else { l })
    }

    /// Adds the CD unit's audio to `out` (interleaved stereo, already holding
    /// the PSG's samples), sample for sample. Samples beyond `out`'s length
    /// are kept for next time.
    pub fn mix_into(&mut self, out: &mut [f32]) {
        self.catch_up();
        let n = out.len().min(self.output.len());
        let start = out.len() - n;
        for (o, s) in out[start..].iter_mut().zip(&self.output[..n]) {
            *o = (*o + s).clamp(-1.0, 1.0);
        }
        self.output.drain(..n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disc with a 2-sector audio track 1 and a 4-sector data track 2
    /// whose sectors start with their index.
    fn disc() -> Disc {
        let cue = "FILE \"a.bin\" BINARY\n TRACK 01 AUDIO\n  INDEX 01 00:00:00\n\
                   FILE \"d.bin\" BINARY\n TRACK 02 MODE1/2048\n  INDEX 01 00:00:00\n";
        let audio = vec![0x10; RAW_SECTOR * 2];
        let data: Vec<u8> = (0..4u8)
            .flat_map(|i| std::iter::once(i).chain(std::iter::repeat_n(0xEE, 2047)))
            .collect();
        Disc::from_memory(cue, vec![("a.bin", audio), ("d.bin", data)]).unwrap()
    }

    fn phase(cd: &mut CdUnit) -> u8 {
        cd.read(0x00) & 0xF8
    }

    /// Sends a command the way the BIOS does.
    fn command(cd: &mut CdUnit, bytes: &[u8]) {
        cd.write(0x01, 0x81);
        cd.write(0x00, 0x81);
        for &b in bytes {
            assert_eq!(phase(cd), 0xD0, "command phase with REQ");
            cd.write(0x01, b);
            cd.write(0x02, 0x80);
            assert_eq!(cd.read(0x00) & REQ, 0, "REQ drops on ACK");
            cd.write(0x02, 0x00);
        }
    }

    /// Reads the status and message bytes; returns the status.
    fn finish(cd: &mut CdUnit) -> u8 {
        assert_eq!(phase(cd), 0xD8, "status phase");
        let status = cd.read(0x01);
        cd.write(0x02, 0x80);
        cd.write(0x02, 0x00);
        assert_eq!(phase(cd), 0xF8, "message phase");
        cd.write(0x02, 0x80);
        cd.write(0x02, 0x00);
        assert_eq!(phase(cd), 0x00, "bus free");
        status
    }

    fn wait(cd: &mut CdUnit, frames: u32) {
        for _ in 0..frames {
            cd.run(358_995);
            cd.catch_up();
        }
    }

    #[test]
    fn test_unit_ready() {
        let mut cd = CdUnit::new(Some(disc()), None);
        command(&mut cd, &[0x00, 0, 0, 0, 0, 0]);
        assert_eq!(cd.read(0x03) & irq::DONE, irq::DONE);
        assert_eq!(finish(&mut cd), 0);
    }

    #[test]
    fn read_sectors_through_1808() {
        let mut cd = CdUnit::new(Some(disc()), None);
        command(&mut cd, &[0x08, 0x00, 0x00, 0x03, 0x02, 0x00]); // LBA 3, 2 sectors
        assert_eq!(phase(&mut cd), 0x88, "seeking: data phase, no REQ");
        wait(&mut cd, 10);
        assert_eq!(phase(&mut cd), 0xC8);
        assert_eq!(cd.read(0x03) & irq::READY, irq::READY);
        let first: Vec<u8> = (0..DATA_SECTOR).map(|_| cd.read(0x08)).collect();
        assert_eq!(
            first[0], 1,
            "LBA 3 is data sector 1 (track 2 starts at LBA 2)"
        );
        assert!(first[1..].iter().all(|&b| b == 0xEE));
        assert_eq!(cd.read(0x03) & irq::READY, 0);
        wait(&mut cd, 2);
        assert_eq!(cd.read(0x08), 2);
        for _ in 1..DATA_SECTOR {
            cd.read(0x08);
        }
        assert_eq!(finish(&mut cd), 0);
    }

    #[test]
    fn table_of_contents() {
        let mut cd = CdUnit::new(Some(disc()), None);
        command(&mut cd, &[0xDE, 0x00, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!((cd.read(0x08), cd.read(0x08)), (0x01, 0x02));
        finish(&mut cd);
        command(&mut cd, &[0xDE, 0x02, 0x02, 0, 0, 0, 0, 0, 0, 0]);
        let bytes: Vec<u8> = (0..4).map(|_| cd.read(0x08)).collect();
        assert_eq!(
            bytes,
            vec![0x00, 0x02, 0x02, 0x04],
            "track 2 at 00:02:02, data"
        );
        finish(&mut cd);
    }

    #[test]
    fn cd_audio_plays_and_reports_position() {
        let mut cd = CdUnit::new(Some(disc()), None);
        // Play track 1 (type $80 = track number), once.
        command(&mut cd, &[0xD8, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 0x80]);
        finish(&mut cd);
        command(&mut cd, &[0xD9, 0x03, 0x02, 0, 0, 0, 0, 0, 0, 0x80]);
        finish(&mut cd);
        wait(&mut cd, 1);
        let mut out = vec![0.0; 1600];
        cd.mix_into(&mut out);
        // Samples of 0x1010 (0.125 of full scale) at the CD audio mix level.
        assert!(
            out.iter().any(|&s| (s - 0.125 * CDDA_GAIN).abs() < 1e-3),
            "audio from track 1"
        );
        wait(&mut cd, 10);
        command(&mut cd, &[0xDD, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.read(0x08), 3, "stopped after the end of track 1");
    }

    #[test]
    fn adpcm_dma_from_disc() {
        let mut cd = CdUnit::new(Some(disc()), None);
        command(&mut cd, &[0x08, 0x00, 0x00, 0x02, 0x01, 0x00]);
        cd.write(0x0B, 0x02);
        wait(&mut cd, 10);
        assert_eq!(cd.read(0x03) & irq::DONE, irq::DONE, "transfer complete");
        assert_eq!(cd.read(0x0B), 0x00, "DMA register clears at the end");
        assert_eq!(finish(&mut cd), 0);
        // Read ADPCM RAM back from address 0 the way the BIOS does: a dummy
        // read with bit 3 set and another after clearing it.
        cd.write(0x08, 0);
        cd.write(0x09, 0);
        cd.write(0x0D, 0x08);
        cd.read(0x0A);
        cd.write(0x0D, 0x00);
        cd.read(0x0A);
        assert_eq!(cd.read(0x0A), 0x00, "first byte of data sector 0");
        assert_eq!(cd.read(0x0A), 0xEE);
    }

    #[test]
    fn super_card_signature() {
        let mut cd = CdUnit::new(None, Some(false));
        assert_eq!(
            (cd.read(0xC5), cd.read(0xC6), cd.read(0xC7)),
            (0xAA, 0x55, 0x03)
        );
        let mut cd = CdUnit::new(None, Some(true));
        assert_eq!(
            (cd.read(0xC5), cd.read(0xC6), cd.read(0xC7)),
            (0x55, 0xAA, 0xC0),
            "US card"
        );
        let mut cd = CdUnit::new(None, None);
        assert_eq!(cd.read(0xC5), 0xFF);
    }
}
