//! Audio output. Emulation waits whenever enough audio is queued, so the
//! sound card's clock sets the speed.

use crate::session::Session;
use posthu_core::psg::SAMPLE_RATE;
use sdl3::audio::{AudioFormat, AudioSpec, AudioStreamOwner};
use std::time::Duration;

/// Audio kept queued ahead of the device, in output frames (~50 ms). More
/// adds latency; less risks gaps when a frame takes long to draw.
const AUDIO_QUEUE_FRAMES: usize = 2400;

/// Plays the emulator's audio. Emulation waits whenever enough audio is
/// queued, so the sound card's clock sets the speed.
pub struct Audio {
    stream: AudioStreamOwner,
    buffer: Vec<f32>,
}

impl Audio {
    pub fn open(sdl: &sdl3::Sdl) -> Result<Self, String> {
        let spec = AudioSpec {
            freq: Some(SAMPLE_RATE as i32),
            channels: Some(2),
            format: Some(AudioFormat::f32_sys()),
        };
        let device = sdl
            .audio()
            .and_then(|a| a.open_playback_device(&spec))
            .map_err(|e| e.to_string())?;
        let stream = device
            .open_device_stream(Some(&spec))
            .map_err(|e| e.to_string())?;
        stream.resume().map_err(|e| e.to_string())?;
        Ok(Self {
            stream,
            buffer: Vec::new(),
        })
    }

    /// Queues the samples produced since the last call.
    pub fn push(&mut self, session: &mut Session) {
        self.buffer.clear();
        session.drain_audio(&mut self.buffer);
        if let Err(e) = self.stream.put_data_f32(&self.buffer) {
            eprintln!("audio: {e}");
        }
    }

    /// Waits until the queue has drained to the target level.
    pub fn wait(&self) {
        let target = (AUDIO_QUEUE_FRAMES * 2 * size_of::<f32>()) as i32;
        while self.stream.queued_bytes().is_ok_and(|q| q > target) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn clear(&self) {
        let _ = self.stream.clear();
    }
}
