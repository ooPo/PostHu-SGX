//! The CD unit's ADPCM voice chip (an OKI MSM5205 with 64 KiB of RAM).
//!
//! Registers (in the CD interface's space):
//!
//! | Reg   | Use                                                           |
//! |-------|---------------------------------------------------------------|
//! | $1808 | address latch, low byte (write)                               |
//! | $1809 | address latch, high byte                                      |
//! | $180A | RAM data: writes go to the write pointer; reads come from the |
//! |       | read pointer through a one-byte buffer, so the first read     |
//! |       | after setting the address returns the old buffer              |
//! | $180C | status: bit 0 end reached, bit 2 write busy, bit 3 playing    |
//! | $180D | control: bit 7 reset; bit 1 write pointer = latch (minus one  |
//! |       | if bit 0); bit 3 read pointer = latch (held while set); bit 4 |
//! |       | length = latch;                                               |
//! |       | bit 5 play from the read pointer; bit 6 stop at length 0      |
//! | $180E | rate: 32 kHz / (16 - n)                                       |
//!
//! Playback consumes a byte (two 4-bit samples) per two sample periods,
//! counting the length down. Passing half (length below $8000) raises the
//! ADPCM-half interrupt; reaching zero raises ADPCM-end.

use crate::cd::irq;

/// Order of the two samples packed in a byte: low nibble first. Settled
/// from game data: Valis II's ADPCM RAM decodes to a smooth waveform this
/// way round (and to noise the other way) in every block.
const HIGH_NIBBLE_FIRST: bool = false;
/// The chip's base clock divided down: 32 kHz / (16 - rate).
const RATE_BASE_HZ: u32 = 32_000;

const STEPS: [i16; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552,
];
const INDEX_ADJUST: [i8; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Adpcm {
    #[serde(with = "crate::state_codec::bytes")]
    ram: Vec<u8>,
    latch: u16,
    read_ptr: u16,
    write_ptr: u16,
    length: u16,
    read_buffer: u8,
    control: u8,
    rate: u8,
    playing: bool,
    ended: bool,
    /// Second sample of the current byte is next.
    second_nibble: bool,
    signal: i16,
    step_index: usize,
    /// Accumulates sample-rate ticks against the 48 kHz output.
    phase: u32,
}

impl Default for Adpcm {
    fn default() -> Self {
        Self {
            ram: vec![0; 0x1_0000],
            latch: 0,
            read_ptr: 0,
            write_ptr: 0,
            length: 0,
            read_buffer: 0,
            control: 0,
            rate: 0,
            playing: false,
            ended: false,
            second_nibble: false,
            signal: 0,
            step_index: 0,
            phase: 0,
        }
    }
}

impl Adpcm {
    /// Whether a loaded state's values are ones the ADPCM unit can hold.
    pub(crate) fn state_ok(&self) -> bool {
        self.ram.len() == 0x1_0000
            && self.step_index < STEPS.len()
            && self.rate < 16
            // Playback can stop with up to one step's phase left over.
            && self.phase < crate::psg::SAMPLE_RATE + RATE_BASE_HZ
    }

    /// The 64 KiB sample RAM (for debug dumps).
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn set_address_low(&mut self, v: u8) {
        self.latch = (self.latch & 0xFF00) | u16::from(v);
    }

    pub fn set_address_high(&mut self, v: u8) {
        self.latch = (self.latch & 0x00FF) | (u16::from(v) << 8);
    }

    pub fn write_data(&mut self, v: u8) {
        self.ram[usize::from(self.write_ptr)] = v;
        self.write_ptr = self.write_ptr.wrapping_add(1);
    }

    /// A byte from the CD drive's ADPCM DMA.
    pub fn dma_write(&mut self, v: u8) {
        self.write_data(v);
    }

    /// Reads RAM through the one-byte buffer. While control bit 3 is set
    /// the read pointer is held at the latched address, so reads reload the
    /// buffer from it without moving on. The BIOS relies on this: it reads
    /// once with bit 3 set and once after clearing it, then reads data.
    pub fn read_data(&mut self) -> u8 {
        let value = self.read_buffer;
        self.read_buffer = self.ram[usize::from(self.read_ptr)];
        if self.control & 0x08 == 0 {
            self.read_ptr = self.read_ptr.wrapping_add(1);
        }
        value
    }

    pub fn control(&self) -> u8 {
        self.control
    }

    pub fn set_rate(&mut self, v: u8) {
        self.rate = v & 0x0F;
    }

    pub fn status(&self, write_busy: bool) -> u8 {
        u8::from(self.ended)
            | if write_busy { 0x04 } else { 0 }
            | if self.playing { 0x08 } else { 0 }
    }

    pub fn set_control(&mut self, v: u8) {
        if v & 0x80 != 0 {
            self.read_ptr = 0;
            self.write_ptr = 0;
            self.length = 0;
            self.playing = false;
            self.ended = false;
        }
        if v & 0x02 != 0 {
            self.write_ptr = self.latch.wrapping_sub(u16::from(v & 0x01));
        }
        if v & 0x08 != 0 {
            self.read_ptr = self.latch;
        }
        if v & 0x10 != 0 {
            self.length = self.latch;
        }
        let play = v & 0x20 != 0;
        if play && self.control & 0x20 == 0 {
            self.playing = true;
            self.ended = false;
            self.second_nibble = false;
            self.signal = 0;
            self.step_index = 0;
        } else if !play {
            self.playing = false;
        }
        self.control = v;
    }

    fn decode(&mut self, nibble: u8) {
        let step = STEPS[self.step_index];
        let mut diff = step >> 3;
        if nibble & 1 != 0 {
            diff += step >> 2;
        }
        if nibble & 2 != 0 {
            diff += step >> 1;
        }
        if nibble & 4 != 0 {
            diff += step;
        }
        if nibble & 8 != 0 {
            diff = -diff;
        }
        self.signal = (self.signal + diff).clamp(-2048, 2047);
        let index = self.step_index as i32 + i32::from(INDEX_ADJUST[usize::from(nibble & 7)]);
        self.step_index = index.clamp(0, 48) as usize;
    }

    /// Plays one ADPCM sample period: decodes a nibble, and after the second
    /// nibble of a byte moves on, counting the length down.
    fn tick(&mut self, irq_status: &mut u8) {
        let byte = self.ram[usize::from(self.read_ptr)];
        let first = if HIGH_NIBBLE_FIRST {
            byte >> 4
        } else {
            byte & 0x0F
        };
        let second = if HIGH_NIBBLE_FIRST {
            byte & 0x0F
        } else {
            byte >> 4
        };
        self.decode(if self.second_nibble { second } else { first });
        self.second_nibble = !self.second_nibble;
        if self.second_nibble {
            return;
        }
        self.read_ptr = self.read_ptr.wrapping_add(1);
        if self.length == 0 {
            self.ended = true;
            *irq_status |= irq::ADPCM_END;
            *irq_status &= !irq::ADPCM_HALF;
            if self.control & 0x40 != 0 {
                self.playing = false;
            }
            return;
        }
        self.length -= 1;
        if self.length < 0x8000 {
            *irq_status |= irq::ADPCM_HALF;
        } else {
            *irq_status &= !irq::ADPCM_HALF;
        }
    }

    /// The output for one 48 kHz sample, in -1..1.
    pub fn next_sample(&mut self, irq_status: &mut u8) -> f32 {
        if !self.playing {
            return 0.0;
        }
        let rate_hz = RATE_BASE_HZ / (16 - u32::from(self.rate));
        self.phase += rate_hz;
        while self.phase >= crate::psg::SAMPLE_RATE && self.playing {
            self.phase -= crate::psg::SAMPLE_RATE;
            self.tick(irq_status);
        }
        f32::from(self.signal) / 2048.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(adpcm: &mut Adpcm, bytes: &[u8]) {
        adpcm.set_address_low(0);
        adpcm.set_address_high(0);
        adpcm.set_control(0x03);
        adpcm.set_control(0x02);
        adpcm.set_control(0x00);
        for &b in bytes {
            adpcm.write_data(b);
        }
    }

    #[test]
    fn plays_length_bytes_then_ends() {
        let mut adpcm = Adpcm::default();
        load(&mut adpcm, &[0x77; 100]);
        adpcm.set_address_low(0);
        adpcm.set_control(0x08); // read pointer 0
        adpcm.set_address_low(50);
        adpcm.set_control(0x10); // length 50
        adpcm.set_rate(0x0E); // 16 kHz
        adpcm.set_control(0x60);
        let mut flags = 0;
        let mut rising = 0;
        let mut prev = 0.0;
        for _ in 0..48_000 {
            let s = adpcm.next_sample(&mut flags);
            if s > prev {
                rising += 1;
            }
            prev = s;
        }
        assert!(rising > 0, "a positive nibble ramps the signal up");
        assert!(!adpcm.playing, "stopped at the end");
        assert_eq!(flags & irq::ADPCM_END, irq::ADPCM_END);
        assert_eq!(adpcm.status(false) & 0x01, 0x01);
        assert_eq!(adpcm.read_ptr, 51, "50 bytes plus the final one");
    }

    #[test]
    fn decoder_follows_oki_steps() {
        let mut adpcm = Adpcm::default();
        adpcm.decode(0x7); // +step*(1/8+1/4+1/2+1) = 16 * 1.875 = 30
        assert_eq!(adpcm.signal, 2 + 4 + 8 + 16);
        assert_eq!(adpcm.step_index, 8);
        adpcm.decode(0x8); // negative, smallest step: -(34 >> 3)
        assert_eq!(adpcm.signal, 30 - 4);
        assert_eq!(adpcm.step_index, 7);
    }
}
