//! SDL3 desktop frontend.
//!
//!   supergrafx <card image>
//!
//! Esc quits. Dropping a .pce/.sgx file on the window loads it.
//!
//! Pad: arrow keys, Z = II, X = I, Right Shift or Backspace = Select,
//! Enter = Run.

use sdl3::audio::{AudioFormat, AudioSpec, AudioStreamOwner};
use sdl3::event::Event;
use sdl3::keyboard::{KeyboardState, Keycode, Scancode};
use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{FRect, ScaleMode, Texture, TextureCreator};
use sdl3::video::WindowContext;
use sgx_core::joypad::buttons;
use sgx_core::psg::SAMPLE_RATE;
use sgx_core::{Cartridge, System};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// Frame rate of the PC Engine: 21.477 MHz master clock / (1365 × 263) ≈ 59.826 Hz.
const FRAME_TIME: Duration = Duration::from_nanos(16_715_140);
/// The console's picture is shown at 4:3 regardless of the active pixel clock.
const DISPLAY_ASPECT: f32 = 4.0 / 3.0;
const INITIAL_SCALE: u32 = 3;
/// Audio kept queued ahead of the device, in output frames (~50 ms). More
/// adds latency; less risks gaps when a frame takes long to draw.
const AUDIO_QUEUE_FRAMES: usize = 2400;

/// Plays the emulator's audio. Emulation waits whenever enough audio is
/// queued, so the sound card's clock sets the speed.
struct Audio {
    stream: AudioStreamOwner,
    buffer: Vec<f32>,
}

impl Audio {
    fn open(sdl: &sdl3::Sdl) -> Result<Self, String> {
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

    /// Queues the samples produced by the last frame.
    fn push(&mut self, system: &mut System) {
        self.buffer.clear();
        system.drain_audio(&mut self.buffer);
        if let Err(e) = self.stream.put_data_f32(&self.buffer) {
            eprintln!("audio: {e}");
        }
    }

    /// Waits until the queue has drained to the target level.
    fn wait(&self) {
        let target = (AUDIO_QUEUE_FRAMES * 2 * size_of::<f32>()) as i32;
        while self.stream.queued_bytes().is_ok_and(|q| q > target) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn clear(&self) {
        let _ = self.stream.clear();
    }
}

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: supergrafx <card image (.pce/.sgx)>");
        return ExitCode::FAILURE;
    };
    match run(Path::new(&path)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}

const KEY_MAP: [(Scancode, u8); 9] = [
    (Scancode::Up, buttons::UP),
    (Scancode::Down, buttons::DOWN),
    (Scancode::Left, buttons::LEFT),
    (Scancode::Right, buttons::RIGHT),
    (Scancode::X, buttons::I),
    (Scancode::Z, buttons::II),
    (Scancode::RShift, buttons::SELECT),
    (Scancode::Backspace, buttons::SELECT),
    (Scancode::Return, buttons::RUN),
];

fn pad_state(keys: &KeyboardState) -> u8 {
    KEY_MAP
        .iter()
        .filter(|(key, _)| keys.is_scancode_pressed(*key))
        .fold(0, |pressed, (_, button)| pressed | button)
}

fn load(path: &Path) -> Result<System, String> {
    Cartridge::load(path)
        .map(System::new)
        .map(|mut system| {
            // SGX_MULTITAP=1 attaches the five-player multitap.
            if std::env::var("SGX_MULTITAP").is_ok_and(|v| v == "1") {
                system.set_multitap(true);
            }
            system
        })
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn window_title(path: &Path, system: &System) -> String {
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    format!("{name} — {} — supergrafx", system.model())
}

/// Largest 4:3 rectangle centred in the output.
fn fit_rect(out_w: u32, out_h: u32) -> FRect {
    let (out_w, out_h) = (out_w as f32, out_h as f32);
    let (w, h) = if out_w / out_h > DISPLAY_ASPECT {
        (out_h * DISPLAY_ASPECT, out_h)
    } else {
        (out_w, out_w / DISPLAY_ASPECT)
    };
    FRect::new((out_w - w) / 2.0, (out_h - h) / 2.0, w, h)
}

/// Streaming texture that is recreated whenever the emulated resolution changes.
struct Screen<'a> {
    creator: &'a TextureCreator<WindowContext>,
    texture: Option<Texture<'a>>,
    size: (u32, u32),
}

impl<'a> Screen<'a> {
    fn upload(&mut self, system: &System) -> Result<&Texture<'a>, String> {
        let frame = system.frame();
        let size = (frame.width() as u32, frame.height() as u32);
        if self.texture.is_none() || self.size != size {
            let mut tex = self
                .creator
                .create_texture_streaming(PixelFormat::XRGB8888, size.0, size.1)
                .map_err(|e| e.to_string())?;
            tex.set_scale_mode(ScaleMode::Nearest);
            self.texture = Some(tex);
            self.size = size;
        }
        let tex = self.texture.as_mut().expect("texture created above");
        let bytes: Vec<u8> = frame
            .pixels()
            .iter()
            .flat_map(|p| p.to_ne_bytes())
            .collect();
        tex.update(None, &bytes, frame.width() * 4)
            .map_err(|e| e.to_string())?;
        Ok(tex)
    }
}

fn run(path: &Path) -> Result<(), String> {
    let mut system = load(path)?;

    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let window = video
        .window(
            &window_title(path, &system),
            320 * INITIAL_SCALE,
            240 * INITIAL_SCALE,
        )
        .resizable()
        .high_pixel_density()
        .build()
        .map_err(|e| e.to_string())?;
    let mut canvas = window.into_canvas();
    let creator = canvas.texture_creator();
    let mut screen = Screen {
        creator: &creator,
        texture: None,
        size: (0, 0),
    };
    let mut events = sdl.event_pump().map_err(|e| e.to_string())?;
    let mut audio = match Audio::open(&sdl) {
        Ok(audio) => Some(audio),
        Err(e) => {
            eprintln!("no audio ({e}); running without sound");
            None
        }
    };

    let started = Instant::now();
    let mut next_frame = Instant::now();
    'running: loop {
        for event in events.poll_iter() {
            match event {
                Event::Quit { .. }
                | Event::KeyDown {
                    keycode: Some(Keycode::Escape),
                    ..
                } => {
                    break 'running;
                }
                Event::DropFile { filename, .. } => {
                    let dropped = Path::new(&filename);
                    match load(dropped) {
                        Ok(s) => {
                            system = s;
                            if let Some(audio) = &audio {
                                audio.clear();
                            }
                            let _ = canvas
                                .window_mut()
                                .set_title(&window_title(dropped, &system));
                        }
                        Err(msg) => eprintln!("{msg}"),
                    }
                }
                _ => {}
            }
        }

        system.set_pad(0, pad_state(&events.keyboard_state()));
        system.run_frame();

        let (out_w, out_h) = canvas.output_size().map_err(|e| e.to_string())?;
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        canvas.clear();
        let texture = screen.upload(&system)?;
        canvas
            .copy(texture, None, fit_rect(out_w, out_h))
            .map_err(|e| e.to_string())?;
        canvas.present();

        if let Some(audio) = &mut audio {
            audio.push(&mut system);
            audio.wait();
            continue;
        }

        // Without audio, pace to the console's frame rate with a timer.
        let mut discard = Vec::new();
        system.drain_audio(&mut discard);
        next_frame += FRAME_TIME;
        let now = Instant::now();
        if next_frame > now {
            std::thread::sleep(next_frame - now);
        } else if now - next_frame > FRAME_TIME * 4 {
            next_frame = now; // fell far behind (e.g. window dragged): don't race to catch up
        }
    }
    if std::env::var_os("SGX_STATS").is_some() {
        let secs = started.elapsed().as_secs_f64();
        let frames = system.frame_count();
        eprintln!(
            "{frames} frames in {secs:.2} s = {:.2} fps",
            frames as f64 / secs
        );
    }
    Ok(())
}
