//! HuC6280 programmable sound generator.
//!
//! Six channels, each playing a 32-step, 5-bit waveform at a 12-bit period,
//! or (DDA mode) outputting a value written directly by the CPU. Channels 5
//! and 6 can instead play noise. Channel 2 can act as an LFO that modulates
//! channel 1's frequency. Each channel has a 5-bit volume and 4-bit left/right
//! balance; a 4-bit main volume per side applies to all channels.
//!
//! The PSG is clocked at master / 6 (3.58 MHz). Output is produced at
//! [`SAMPLE_RATE`], each sample being the average of the PSG output over its
//! interval (a box filter), followed by a DC-blocking high-pass filter.

/// Output sample rate (stereo frames per second).
pub const SAMPLE_RATE: u32 = 48_000;

/// Master clock cycles per PSG clock.
const MASTER_PER_PSG_CLOCK: u32 = 6;
/// Master cycles `Psg::run` lets build up before making their sound.
const MAX_PENDING: u32 = 1 << 19;
/// The PSG clock is 39_375_000 / 11 Hz (master 236.25 MHz / 11, divided by 6).
/// Sample timing uses this exact ratio: each PSG clock advances a phase by
/// `SAMPLE_RATE * 11`, and a sample is due every `PSG_CLOCK_NUMERATOR`.
const PSG_CLOCK_NUMERATOR: u64 = 39_375_000;
const PHASE_PER_CLOCK: u64 = SAMPLE_RATE as u64 * 11;

/// Attenuation per volume step, in dB.
const DB_PER_STEP: f32 = 1.5;
/// Overall output scale. Games rarely drive all six channels at full volume
/// (typical peaks are under a third of that), so this leaves headroom while
/// keeping music at a usual level; the mix is clamped to ±1.
const MIX_SCALE: f32 = 1.0 / 3.0;
/// Interleaved samples kept when not drained (two seconds' worth).
const MAX_BUFFERED: usize = SAMPLE_RATE as usize * 2 * 2;
/// DC-blocker pole (high-pass corner around 6 Hz at 48 kHz).
const DC_POLE: f32 = 0.9992;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Channel {
    /// 12-bit wave period in PSG clocks per waveform step (0 means 4096).
    period: u16,
    /// $0804: bit 7 on, bit 6 DDA, bits 0-4 volume.
    control: u8,
    /// $0805: left volume in bits 4-7, right in bits 0-3.
    balance: u8,
    wave: [u8; 32],
    wave_pos: usize,
    write_pos: usize,
    dda: u8,
    /// PSG clocks until the next waveform step.
    counter: u32,
    /// $0807: bit 7 noise enable, bits 0-4 noise frequency (channels 5-6).
    noise: u8,
    noise_counter: u32,
    lfsr: u32,
    gain_left: f32,
    gain_right: f32,
    /// Output level (centred) integrated over the current sample interval.
    sum: i64,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            period: 0,
            control: 0,
            balance: 0,
            wave: [0; 32],
            wave_pos: 0,
            write_pos: 0,
            dda: 0,
            counter: 0x1000,
            noise: 0,
            noise_counter: 0,
            lfsr: 1,
            gain_left: 0.0,
            gain_right: 0.0,
            sum: 0,
        }
    }
}

impl Channel {
    fn on(&self) -> bool {
        self.control & 0x80 != 0
    }

    fn dda_mode(&self) -> bool {
        self.control & 0x40 != 0
    }

    fn noise_mode(&self) -> bool {
        self.noise & 0x80 != 0
    }

    fn wave_period(&self) -> u32 {
        if self.period == 0 {
            0x1000
        } else {
            u32::from(self.period)
        }
    }

    /// Noise frequency 0x1F is the fastest.
    fn noise_period(&self) -> u32 {
        match u32::from(!self.noise & 0x1F) {
            0 => 32,
            n => n * 64,
        }
    }

    /// Current output, centred on zero (-16..15); silent when off.
    fn level(&self, noise_capable: bool) -> i64 {
        if !self.on() {
            return 0;
        }
        let raw = if self.dda_mode() {
            self.dda
        } else if noise_capable && self.noise_mode() {
            if self.lfsr & 1 != 0 { 0x1F } else { 0 }
        } else {
            self.wave[self.wave_pos]
        };
        i64::from(raw) - 16
    }

    /// Runs `clocks` PSG clocks with wave period `period`, integrating the
    /// output level into `sum`.
    fn advance(&mut self, mut clocks: u32, period: u32, noise_capable: bool) {
        let noise = noise_capable && self.noise_mode();
        let stepping = self.on() && !self.dda_mode() && !noise;
        while clocks > 0 {
            let mut chunk = clocks;
            if stepping {
                chunk = chunk.min(self.counter);
            }
            if noise {
                chunk = chunk.min(self.noise_counter.max(1));
            }
            self.sum += self.level(noise_capable) * i64::from(chunk);
            clocks -= chunk;
            if stepping {
                self.counter -= chunk;
                if self.counter == 0 {
                    self.wave_pos = (self.wave_pos + 1) & 31;
                    self.counter = period;
                }
            }
            if noise {
                self.noise_counter = self.noise_counter.saturating_sub(chunk);
                if self.noise_counter == 0 {
                    // 15-bit LFSR (polynomial not verified against hardware).
                    let bit = (self.lfsr ^ (self.lfsr >> 1)) & 1;
                    self.lfsr = (self.lfsr >> 1) | (bit << 14);
                    self.noise_counter = self.noise_period();
                }
            }
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Psg {
    channels: [Channel; 6],
    selected: usize,
    /// $0801: left main volume in bits 4-7, right in bits 0-3.
    main_volume: u8,
    lfo_frequency: u8,
    lfo_control: u8,
    /// Gain for each total attenuation in volume steps.
    #[serde(skip, default = "gain_table")]
    gain_table: [f32; 92],

    /// Master cycles not yet converted to PSG clocks.
    master_remainder: u32,
    /// Master cycles elapsed but not yet synthesised. Output only changes on
    /// register writes, so synthesis is deferred until a write or a drain.
    pending: u32,
    /// Phase toward the next output sample, in units of 1 / PSG_CLOCK_NUMERATOR.
    phase: u64,
    /// PSG clocks integrated into the current sample.
    sample_clocks: u32,
    dc_in: [f32; 2],
    dc_out: [f32; 2],
    /// Interleaved stereo output not yet collected.
    #[serde(skip)]
    output: Vec<f32>,
}

/// Gain for each total attenuation, in volume steps of [`DB_PER_STEP`].
fn gain_table() -> [f32; 92] {
    let mut table = [0.0; 92];
    for (steps, gain) in table.iter_mut().enumerate() {
        *gain = 10f32.powf(-(steps as f32) * DB_PER_STEP / 20.0);
    }
    table
}

impl Default for Psg {
    fn default() -> Self {
        Self::new()
    }
}

impl Psg {
    /// Whether a loaded state's values are ones the PSG can hold.
    pub(crate) fn state_ok(&self) -> bool {
        self.channels.iter().all(|ch| {
            ch.wave_pos < 32
                && ch.write_pos < 32
                && ch.gain_left.is_finite()
                && ch.gain_right.is_finite()
        }) && self.dc_in.iter().chain(&self.dc_out).all(|v| v.is_finite())
            // Sound still to make: no more than `run` defers.
            && self.pending < MAX_PENDING
            && self.master_remainder < MASTER_PER_PSG_CLOCK
            && self.phase < PSG_CLOCK_NUMERATOR
    }

    pub fn new() -> Self {
        Self {
            channels: Default::default(),
            selected: 0,
            main_volume: 0,
            lfo_frequency: 0,
            lfo_control: 0,
            gain_table: gain_table(),
            master_remainder: 0,
            pending: 0,
            phase: 0,
            sample_clocks: 0,
            dc_in: [0.0; 2],
            dc_out: [0.0; 2],
            output: Vec::new(),
        }
    }

    /// Writes register `offset` (0-9; the PSG decodes four address lines).
    pub fn write(&mut self, offset: u8, value: u8) {
        self.catch_up();
        match offset & 0x0F {
            0 => self.selected = usize::from(value & 7),
            1 => {
                self.main_volume = value;
                for i in 0..6 {
                    self.update_gain(i);
                }
            }
            8 => self.lfo_frequency = value,
            9 => {
                self.lfo_control = value;
                if value & 0x80 != 0 {
                    // Resetting the LFO restarts channel 2's waveform.
                    self.channels[1].wave_pos = 0;
                }
            }
            reg => {
                // Selecting channels 6 and 7 addresses nothing.
                let Some(ch) = self.channels.get_mut(self.selected) else {
                    return;
                };
                match reg {
                    2 => ch.period = (ch.period & 0xF00) | u16::from(value),
                    3 => ch.period = (ch.period & 0x0FF) | (u16::from(value & 0x0F) << 8),
                    4 => {
                        // Writing DDA on with the channel off resets the
                        // waveform write position.
                        if value & 0xC0 == 0x40 {
                            ch.write_pos = 0;
                        }
                        ch.control = value;
                        self.update_gain(self.selected);
                    }
                    5 => {
                        ch.balance = value;
                        self.update_gain(self.selected);
                    }
                    6 => {
                        let sample = value & 0x1F;
                        if ch.dda_mode() {
                            ch.dda = sample;
                        } else {
                            // Stored even while the channel plays: the PSG
                            // manual describes writing with the channel off,
                            // but ignoring writes made while it is on cuts
                            // an instrument from Fire Pro Wrestling's intro
                            // (docs/NOTES.md).
                            ch.wave[ch.write_pos] = sample;
                            ch.write_pos = (ch.write_pos + 1) & 31;
                        }
                    }
                    7 => ch.noise = value,
                    _ => {}
                }
            }
        }
    }

    /// Per the PSG manual, a side is silent when the main, channel or
    /// balance volume is 0, or when the attenuation counted in 3 dB units
    /// (main, the channel volume's top four bits, balance) reaches 15 (the
    /// chip's 45 dB range); otherwise each channel step is 1.5 dB and each
    /// main or balance step 3 dB.
    fn update_gain(&mut self, i: usize) {
        let ch = &self.channels[i];
        let al = ch.control & 0x1F;
        let table = &self.gain_table;
        let side = |main: u8, bal: u8| {
            let coarse =
                u32::from(0x0F - main) + u32::from(0x0F - (al >> 1)) + u32::from(0x0F - bal);
            if main == 0 || bal == 0 || al == 0 || coarse >= 15 {
                return 0.0;
            }
            let steps =
                u32::from(0x1F - al) + 2 * u32::from(0x0F - main) + 2 * u32::from(0x0F - bal);
            table[steps as usize]
        };
        let gl = side(self.main_volume >> 4, ch.balance >> 4);
        let gr = side(self.main_volume & 0x0F, ch.balance & 0x0F);
        let ch = &mut self.channels[i];
        ch.gain_left = gl;
        ch.gain_right = gr;
    }

    /// The PSG manual: the LFO works only while channels 1 and 2 are both on.
    fn lfo_active(&self) -> bool {
        self.lfo_control & 0x80 == 0
            && self.lfo_control & 3 != 0
            && self.channels[0].on()
            && self.channels[1].on()
    }

    /// Advances the PSG by `master` master clock cycles.
    pub fn run(&mut self, master: u32) {
        self.pending += master;
        // Bound the deferred work (and the u32) to about a frame.
        if self.pending >= MAX_PENDING {
            self.catch_up();
        }
    }

    /// Synthesises everything up to the present.
    fn catch_up(&mut self) {
        let master = std::mem::take(&mut self.pending);
        let total = self.master_remainder + master;
        self.master_remainder = total % MASTER_PER_PSG_CLOCK;
        let mut clocks = total / MASTER_PER_PSG_CLOCK;
        while clocks > 0 {
            let to_sample = (PSG_CLOCK_NUMERATOR - self.phase).div_ceil(PHASE_PER_CLOCK) as u32;
            let chunk = clocks.min(to_sample);
            self.run_channels(chunk);
            self.sample_clocks += chunk;
            self.phase += u64::from(chunk) * PHASE_PER_CLOCK;
            clocks -= chunk;
            if self.phase >= PSG_CLOCK_NUMERATOR {
                self.phase -= PSG_CLOCK_NUMERATOR;
                self.emit_sample();
            }
        }
    }

    fn run_channels(&mut self, clocks: u32) {
        if self.lfo_active() {
            self.run_with_lfo(clocks);
        } else {
            for (i, ch) in self.channels.iter_mut().enumerate() {
                let period = ch.wave_period();
                ch.advance(clocks, period, i >= 4);
            }
        }
    }

    /// LFO: channel 2 steps at its period × the LFO frequency, and its
    /// current waveform value (centred: $10-$1F add 0 to 15, $00-$0F
    /// subtract 16 to 1), shifted left 0, 2 or 4 bits for LFO control 1-3,
    /// is added to channel 1's period (PSG manual 2.1.10). Channel 2 still
    /// sounds at its own volume, at the LFO rate.
    fn run_with_lfo(&mut self, mut clocks: u32) {
        let shift = [0, 0, 2, 4][usize::from(self.lfo_control & 3)];
        let lfo_mul = match self.lfo_frequency {
            0 => 0x100,
            f => u32::from(f),
        };
        while clocks > 0 {
            let lfo_period = self.channels[1].wave_period() * lfo_mul;
            let chunk = clocks.min(self.channels[1].counter.min(lfo_period).max(1));
            let modulation =
                (i32::from(self.channels[1].wave[self.channels[1].wave_pos]) - 16) << shift;
            let period =
                (self.channels[0].wave_period() as i32 + modulation).clamp(1, 0x1000) as u32;
            self.channels[0].advance(chunk, period, false);
            let ch2 = &mut self.channels[1];
            ch2.counter = ch2.counter.min(lfo_period);
            ch2.advance(chunk, lfo_period, false);
            for (i, ch) in self.channels.iter_mut().enumerate().skip(2) {
                let period = ch.wave_period();
                ch.advance(chunk, period, i >= 4);
            }
            clocks -= chunk;
        }
    }

    fn emit_sample(&mut self) {
        let clocks = self.sample_clocks.max(1) as f32;
        let (mut left, mut right) = (0.0f32, 0.0f32);
        for ch in &mut self.channels {
            let level = ch.sum as f32 / clocks / 16.0;
            left += level * ch.gain_left;
            right += level * ch.gain_right;
            ch.sum = 0;
        }
        self.sample_clocks = 0;
        for (side, value) in [left, right].into_iter().enumerate() {
            let x = value * MIX_SCALE;
            let y = x - self.dc_in[side] + DC_POLE * self.dc_out[side];
            self.dc_in[side] = x;
            self.dc_out[side] = y;
            self.output.push(y.clamp(-1.0, 1.0));
        }
        // If nobody collects the audio (e.g. headless tools), keep only
        // about the last second.
        if self.output.len() >= MAX_BUFFERED {
            self.output.drain(..MAX_BUFFERED / 2);
        }
    }

    /// Moves the samples produced so far (interleaved stereo, -1..1) into `out`.
    pub fn drain_samples(&mut self, out: &mut Vec<f32>) {
        self.catch_up();
        out.append(&mut self.output);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Master cycles per second (21.477 MHz).
    const MASTER_HZ: u32 = 21_477_273;

    fn psg_with_square(channel: u8, period: u16) -> Psg {
        let mut psg = Psg::new();
        psg.write(1, 0xFF);
        psg.write(0, channel);
        psg.write(4, 0x40); // reset write position
        psg.write(4, 0x00);
        for i in 0..32 {
            psg.write(6, if i < 16 { 0x1F } else { 0x00 });
        }
        psg.write(2, period as u8);
        psg.write(3, (period >> 8) as u8);
        psg.write(5, 0xFF);
        psg.write(4, 0x9F);
        psg
    }

    fn left(samples: &[f32]) -> Vec<f32> {
        samples.iter().step_by(2).copied().collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn rising_crossings(samples: &[f32]) -> usize {
        samples
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count()
    }

    fn run_seconds(psg: &mut Psg, seconds: f32) -> Vec<f32> {
        psg.run((MASTER_HZ as f32 * seconds) as u32);
        let mut out = Vec::new();
        psg.drain_samples(&mut out);
        out
    }

    #[test]
    fn produces_48k_stereo() {
        let mut psg = Psg::new();
        let out = run_seconds(&mut psg, 1.0);
        assert!((out.len() as i32 - 96_000).abs() <= 2, "{}", out.len());
    }

    #[test]
    fn tone_has_expected_frequency() {
        // 3_579_545 / (32 * 0x100) = 437 Hz.
        let mut psg = psg_with_square(0, 0x100);
        let out = left(&run_seconds(&mut psg, 1.0));
        let hz = rising_crossings(&out[4800..]) as f32 / 0.9;
        assert!((hz - 437.0).abs() < 3.0, "{hz} Hz");
    }

    #[test]
    fn off_channel_is_silent_and_volume_scales() {
        let mut psg = psg_with_square(0, 0x100);
        let loud = rms(&left(&run_seconds(&mut psg, 0.2))[2400..]);
        psg.write(4, 0x80 | (0x1F - 8)); // 8 steps = 12 dB quieter
        let quiet = rms(&left(&run_seconds(&mut psg, 0.2))[2400..]);
        psg.write(4, 0x1F); // off
        let off = rms(&left(&run_seconds(&mut psg, 0.2))[4800..]);
        let ratio_db = 20.0 * (loud / quiet).log10();
        assert!((ratio_db - 12.0).abs() < 0.5, "{ratio_db} dB");
        assert!(off < 1e-3, "{off}");
    }

    #[test]
    fn silent_at_the_45_db_floor() {
        // Main F, balance F: channel volume 2 (top bits 1) is 42 dB down by
        // the 3 dB count and still sounds; volume 1 (top bits 0) is silent.
        let mut psg = psg_with_square(0, 0x100);
        psg.write(4, 0x80 | 2);
        let faint = rms(&left(&run_seconds(&mut psg, 0.2))[2400..]);
        psg.write(4, 0x80 | 1);
        let floor = rms(&left(&run_seconds(&mut psg, 0.2))[4800..]);
        assert!(faint > 1e-4 && floor < 1e-5, "{faint} {floor}");
        // Main 8 and balance 8 (7 + 7 below F) with full channel volume
        // (top bits F): 14 units still sound; balance 7 makes 15: silent.
        psg.write(4, 0x80 | 0x1F);
        psg.write(1, 0x88);
        psg.write(5, 0x88);
        let quiet = rms(&left(&run_seconds(&mut psg, 0.2))[4800..]);
        psg.write(5, 0x77);
        let gone = rms(&left(&run_seconds(&mut psg, 0.2))[4800..]);
        assert!(quiet > 1e-4 && gone < 1e-5, "{quiet} {gone}");
    }

    #[test]
    fn balance_pans() {
        let mut psg = psg_with_square(0, 0x100);
        psg.write(5, 0xF0); // left only (right balance 0 = -45 dB)
        let out = run_seconds(&mut psg, 0.2);
        let l = rms(&left(&out)[2400..]);
        let r = rms(&out[4801..].iter().step_by(2).copied().collect::<Vec<_>>());
        assert!(l > 0.05 && r < l / 100.0, "{l} {r}");
    }

    #[test]
    fn dda_outputs_written_values() {
        let mut psg = Psg::new();
        psg.write(1, 0xFF);
        psg.write(0, 2);
        psg.write(5, 0xFF);
        psg.write(4, 0xDF); // on, DDA, full volume
        // Alternate the DDA value every ~1 ms: a 500 Hz square wave.
        let mut out = Vec::new();
        for i in 0..500 {
            psg.write(6, if i % 2 == 0 { 0x1F } else { 0x00 });
            psg.run(MASTER_HZ / 1000);
            psg.drain_samples(&mut out);
        }
        let hz = rising_crossings(&left(&out)[2400..]) as f32 / 0.45;
        assert!((hz - 500.0).abs() < 10.0, "{hz} Hz");
    }

    #[test]
    fn noise_only_on_channels_five_and_six() {
        let mut psg = psg_with_square(4, 0x100);
        psg.write(7, 0x9F);
        let out = left(&run_seconds(&mut psg, 0.5));
        // Noise has many more crossings than the 437 Hz tone would.
        assert!(rising_crossings(&out) > 2000, "{}", rising_crossings(&out));

        let mut psg = psg_with_square(0, 0x100);
        psg.write(7, 0x9F); // ignored on channel 1
        let out = left(&run_seconds(&mut psg, 1.0));
        let hz = rising_crossings(&out[4800..]) as f32 / 0.9;
        assert!((hz - 437.0).abs() < 3.0, "{hz} Hz");
    }

    #[test]
    fn lfo_needs_channels_one_and_two_on() {
        let mut psg = psg_with_square(0, 0x100);
        psg.write(9, 0x01);
        assert!(!psg.lfo_active(), "channel 2 off");
        psg.write(0, 1);
        psg.write(4, 0x80);
        assert!(psg.lfo_active());
        psg.write(9, 0x81);
        assert!(!psg.lfo_active(), "reset bit holds it");
    }

    #[test]
    fn lfo_modulates_channel_one() {
        let mut steady = psg_with_square(0, 0x100);
        let steady_out = left(&run_seconds(&mut steady, 1.0));

        let mut psg = psg_with_square(0, 0x100);
        // Channel 2: a ramp waveform, slow period, used as the LFO.
        psg.write(0, 1);
        psg.write(4, 0x40);
        psg.write(4, 0x00);
        for i in 0..32 {
            psg.write(6, i);
        }
        psg.write(2, 0x40);
        psg.write(3, 0x00);
        psg.write(5, 0xFF);
        psg.write(4, 0x9F);
        psg.write(8, 0x10);
        psg.write(9, 0x01);
        let out = left(&run_seconds(&mut psg, 1.0));
        assert_ne!(
            rising_crossings(&out[4800..]),
            rising_crossings(&steady_out[4800..])
        );
    }
}
