//! PostHu-SGX: SDL3 desktop app.
//!
//!   posthu-sgx <card image (.pce/.sgx) or CD image (.cue/.chd)>
//!
//! Dropping a file on the window loads it. CD images run with the System
//! Card set in the settings file. Settings, backup RAM,
//! save states and screenshots live in the data directory (see `config`).
//!
//! Pad (keyboard): arrow keys, X = I, Z = II, Right Shift or Backspace =
//! Select, Enter = Run. A connected gamepad also works: d-pad or left stick,
//! East (B/○) = I, South (A/×) = II, Back = Select, Start = Run.
//! With a 6-button pad (setting `six_button`), III-VI are A, S, D, F on the
//! keyboard and West, North and the two shoulder buttons on a gamepad.
//!
//! Keys: F5 save state, F7 load state, 0-9 choose the state slot, P pause,
//! Tab (held) fast-forward, F3 reset, F2 screenshot, F6 scale mode,
//! F8 filter, F9 aspect, F11 fullscreen, F1 key help, Esc quit.

mod config;

use config::{Aspect, Filter, RegionSetting, Scale, Settings};
use posthu_core::cart::Region;
use posthu_core::joypad::buttons;
use posthu_core::psg::SAMPLE_RATE;
use posthu_core::{Cartridge, System, png};
use sdl3::audio::{AudioFormat, AudioSpec, AudioStreamOwner};
use sdl3::event::Event;
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::keyboard::{KeyboardState, Keycode, Scancode};
use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{FRect, ScaleMode, Texture, TextureCreator};
use sdl3::video::WindowContext;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Frame rate of the PC Engine: 21.477 MHz master clock / (1365 × 263) ≈ 59.826 Hz.
const FRAME_TIME: Duration = Duration::from_nanos(16_715_140);
const INITIAL_SCALE: u32 = 3;
/// Audio kept queued ahead of the device, in output frames (~50 ms). More
/// adds latency; less risks gaps when a frame takes long to draw.
const AUDIO_QUEUE_FRAMES: usize = 2400;
/// Frames emulated per displayed frame while fast-forwarding.
const FAST_FORWARD_FRAMES: usize = 4;
/// How often backup RAM is written to disk when it has changed.
const BRAM_SAVE_INTERVAL: u64 = 120;
/// How long a status message stays in the title bar.
const MESSAGE_TIME: Duration = Duration::from_secs(2);
/// Left stick deflection that counts as a direction.
const STICK_THRESHOLD: i16 = 16_000;

const HELP: &str = "F5 save · F7 load · 0-9 slot · P pause · Tab fast · F3 reset · \
                    F2 shot · F6 scale · F8 filter · F9 aspect · F11 full";

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!(
            "usage: posthu-sgx <card image (.pce/.sgx) or CD image (.cue/.chd)>\n\nkeys: {HELP}"
        );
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

// --- audio ----------------------------------------------------------------------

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

    /// Queues the samples produced since the last call.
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

// --- input ----------------------------------------------------------------------

const KEY_MAP: [(Scancode, u16); 13] = [
    (Scancode::Up, buttons::UP),
    (Scancode::Down, buttons::DOWN),
    (Scancode::Left, buttons::LEFT),
    (Scancode::Right, buttons::RIGHT),
    (Scancode::X, buttons::I),
    (Scancode::Z, buttons::II),
    (Scancode::RShift, buttons::SELECT),
    (Scancode::Backspace, buttons::SELECT),
    (Scancode::Return, buttons::RUN),
    (Scancode::A, buttons::III),
    (Scancode::S, buttons::IV),
    (Scancode::D, buttons::V),
    (Scancode::F, buttons::VI),
];

const PAD_MAP: [(Button, u16); 12] = [
    (Button::DPadUp, buttons::UP),
    (Button::DPadDown, buttons::DOWN),
    (Button::DPadLeft, buttons::LEFT),
    (Button::DPadRight, buttons::RIGHT),
    (Button::East, buttons::I),
    (Button::South, buttons::II),
    (Button::Back, buttons::SELECT),
    (Button::Start, buttons::RUN),
    (Button::West, buttons::III),
    (Button::North, buttons::IV),
    (Button::LeftShoulder, buttons::V),
    (Button::RightShoulder, buttons::VI),
];

fn keyboard_buttons(keys: &KeyboardState) -> u16 {
    KEY_MAP
        .iter()
        .filter(|(key, _)| keys.is_scancode_pressed(*key))
        .fold(0, |pressed, (_, button)| pressed | button)
}

fn gamepad_buttons(pad: &Gamepad) -> u16 {
    let mut pressed = PAD_MAP
        .iter()
        .filter(|(b, _)| pad.button(*b))
        .fold(0, |pressed, (_, button)| pressed | button);
    let (x, y) = (pad.axis(Axis::LeftX), pad.axis(Axis::LeftY));
    if x < -STICK_THRESHOLD {
        pressed |= buttons::LEFT;
    }
    if x > STICK_THRESHOLD {
        pressed |= buttons::RIGHT;
    }
    if y < -STICK_THRESHOLD {
        pressed |= buttons::UP;
    }
    if y > STICK_THRESHOLD {
        pressed |= buttons::DOWN;
    }
    pressed
}

// --- the loaded game ----------------------------------------------------------------

/// A running game and where its files go.
struct Session {
    system: System,
    name: String,
    data_dir: PathBuf,
}

impl Session {
    fn load(path: &Path, settings: &Settings, data_dir: &Path) -> Result<Self, String> {
        let mut system = if posthu_core::disc::is_disc_image(path) {
            let card = settings.system_card_for(path, data_dir).ok_or_else(|| {
                format!(
                    "{}: CD games need a System Card; set system_card in {}",
                    path.display(),
                    data_dir.join("settings.txt").display()
                )
            })?;
            System::open_cd(&card, path)?
        } else {
            let mut cart = Cartridge::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
            match settings.region {
                RegionSetting::Auto => {}
                RegionSetting::Japan => cart.set_region(Region::Japan),
                RegionSetting::Usa => cart.set_region(Region::Usa),
            }
            System::new(cart)
        };
        system.set_multitap(settings.multitap);
        system.set_six_button(settings.six_button);
        if system.bus().cd.is_some() && settings.arcade_card {
            system.attach_arcade_card();
        }
        system.set_backup_ram_present(settings.backup_ram);
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let session = Self {
            system,
            name,
            data_dir: data_dir.to_path_buf(),
        };
        let mut session = session;
        if let Ok(bytes) = std::fs::read(session.bram_path())
            && let Some(bram) = session.system.backup_ram_mut()
        {
            bram.load(&bytes);
        }
        Ok(session)
    }

    fn file(&self, dir: &str, name: String) -> PathBuf {
        self.data_dir.join(dir).join(name)
    }

    fn bram_path(&self) -> PathBuf {
        self.file("saves", format!("{}.brm", self.name))
    }

    fn state_path(&self, slot: u8) -> PathBuf {
        self.file("states", format!("{}.{slot}.state", self.name))
    }

    /// Writes the backup RAM to disk if a game changed it.
    fn save_bram(&mut self) {
        let path = self.bram_path();
        let Some(bram) = self.system.backup_ram_mut() else {
            return;
        };
        if !bram.is_dirty() {
            return;
        }
        match write_file(&path, bram.data()) {
            Ok(()) => bram.clear_dirty(),
            Err(e) => eprintln!("{e}"),
        }
    }

    fn save_state(&self, slot: u8) -> Result<(), String> {
        write_file(&self.state_path(slot), &self.system.save_state())
    }

    fn load_state(&mut self, slot: u8) -> Result<(), String> {
        let path = self.state_path(slot);
        let data = std::fs::read(&path).map_err(|_| format!("slot {slot} is empty"))?;
        self.system.load_state(&data).map_err(|e| e.to_string())
    }

    fn screenshot(&self) -> Result<PathBuf, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = self.file("screenshots", format!("{}-{stamp}.png", self.name));
        let f = self.system.frame();
        write_file(&path, &png::encode(f.width(), f.height(), f.pixels()))?;
        Ok(path)
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

// --- display --------------------------------------------------------------------------

/// Where the picture goes in a window of `out` pixels.
fn display_rect(out: (u32, u32), frame: (usize, usize), settings: &Settings) -> FRect {
    let (out_w, out_h) = (out.0 as f32, out.1 as f32);
    let aspect = match settings.aspect {
        Aspect::Tv => 4.0 / 3.0,
        Aspect::Square => frame.0 as f32 / frame.1 as f32,
    };
    let (w, h) = match settings.scale {
        Scale::Fit if out_w / out_h > aspect => (out_h * aspect, out_h),
        Scale::Fit => (out_w, out_w / aspect),
        Scale::Integer => {
            // Whole multiples of the line count that still fit.
            let lines = frame.1 as f32;
            let mut k = (out_h / lines).floor().max(1.0);
            while k > 1.0 && lines * k * aspect > out_w {
                k -= 1.0;
            }
            (lines * k * aspect, lines * k)
        }
    };
    FRect::new(
        ((out_w - w) / 2.0).round(),
        ((out_h - h) / 2.0).round(),
        w.round(),
        h.round(),
    )
}

/// Streaming texture, recreated when the emulated resolution or the filter
/// changes.
struct Screen<'a> {
    creator: &'a TextureCreator<WindowContext>,
    texture: Option<Texture<'a>>,
    size: (u32, u32),
    filter: Filter,
    bytes: Vec<u8>,
}

impl<'a> Screen<'a> {
    fn upload(&mut self, system: &System, filter: Filter) -> Result<&Texture<'a>, String> {
        let frame = system.frame();
        let size = (frame.width() as u32, frame.height() as u32);
        if self.texture.is_none() || self.size != size || self.filter != filter {
            let mut tex = self
                .creator
                .create_texture_streaming(PixelFormat::XRGB8888, size.0, size.1)
                .map_err(|e| e.to_string())?;
            tex.set_scale_mode(match filter {
                Filter::Nearest => ScaleMode::Nearest,
                Filter::Linear => ScaleMode::Linear,
            });
            self.texture = Some(tex);
            self.size = size;
            self.filter = filter;
        }
        let tex = self.texture.as_mut().expect("texture created above");
        self.bytes.clear();
        self.bytes
            .extend(frame.pixels().iter().flat_map(|p| p.to_ne_bytes()));
        tex.update(None, &self.bytes, frame.width() * 4)
            .map_err(|e| e.to_string())?;
        Ok(tex)
    }
}

// --- main loop ------------------------------------------------------------------------------

/// Everything the main loop changes besides the game itself.
struct App {
    settings: Settings,
    slot: u8,
    paused: bool,
    message: Option<(String, Instant)>,
}

impl App {
    fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        eprintln!("{text}");
        self.message = Some((text, Instant::now()));
    }

    fn title(&mut self, session: &Session) -> String {
        if self
            .message
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > MESSAGE_TIME)
        {
            self.message = None;
        }
        let mut title = format!("{} — {}", session.name, session.system.model());
        if self.paused {
            title.push_str(" — paused");
        }
        if let Some((text, _)) = &self.message {
            title.push_str(" — ");
            title.push_str(text);
        }
        title.push_str(" — PostHu-SGX");
        title
    }

    /// Handles a hotkey; returns false for keys that are not hotkeys.
    fn hotkey(&mut self, key: Keycode, session: &mut Session, audio: Option<&Audio>) -> bool {
        let digit = |k: Keycode| {
            [
                Keycode::_0,
                Keycode::_1,
                Keycode::_2,
                Keycode::_3,
                Keycode::_4,
                Keycode::_5,
                Keycode::_6,
                Keycode::_7,
                Keycode::_8,
                Keycode::_9,
            ]
            .iter()
            .position(|&d| d == k)
        };
        match key {
            Keycode::F1 => self.say(HELP),
            Keycode::F2 => match session.screenshot() {
                Ok(path) => self.say(format!("screenshot {}", path.display())),
                Err(e) => self.say(e),
            },
            Keycode::F3 => {
                session.save_bram();
                session.system.reset();
                self.say("reset");
            }
            Keycode::F5 => match session.save_state(self.slot) {
                Ok(()) => self.say(format!("saved state {}", self.slot)),
                Err(e) => self.say(e),
            },
            Keycode::F7 => match session.load_state(self.slot) {
                Ok(()) => {
                    if let Some(audio) = audio {
                        audio.clear();
                    }
                    self.say(format!("loaded state {}", self.slot));
                }
                Err(e) => self.say(e),
            },
            Keycode::F6 => {
                self.settings.scale = match self.settings.scale {
                    Scale::Fit => Scale::Integer,
                    Scale::Integer => Scale::Fit,
                };
                self.say(format!("scale: {:?}", self.settings.scale).to_lowercase());
            }
            Keycode::F8 => {
                self.settings.filter = match self.settings.filter {
                    Filter::Nearest => Filter::Linear,
                    Filter::Linear => Filter::Nearest,
                };
                self.say(format!("filter: {:?}", self.settings.filter).to_lowercase());
            }
            Keycode::F9 => {
                self.settings.aspect = match self.settings.aspect {
                    Aspect::Tv => Aspect::Square,
                    Aspect::Square => Aspect::Tv,
                };
                self.say(match self.settings.aspect {
                    Aspect::Tv => "aspect: 4:3",
                    Aspect::Square => "aspect: square pixels",
                });
            }
            Keycode::P => {
                self.paused = !self.paused;
                if let Some(audio) = audio {
                    audio.clear();
                }
            }
            k => match digit(k) {
                Some(d) => {
                    self.slot = d as u8;
                    self.say(format!("state slot {d}"));
                }
                None => return false,
            },
        }
        true
    }
}

fn run(path: &Path) -> Result<(), String> {
    let data_dir = config::data_dir();
    if let Some(note) = config::migrate_legacy_data_dir(&data_dir) {
        eprintln!("{note}");
    }
    let settings = config::load_settings(&data_dir);
    let mut session = Session::load(path, &settings, &data_dir)?;
    let mut app = App {
        settings,
        slot: 0,
        paused: false,
        message: None,
    };

    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let window = video
        .window(
            &app.title(&session),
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
        filter: Filter::Nearest,
        bytes: Vec::new(),
    };
    let mut events = sdl.event_pump().map_err(|e| e.to_string())?;
    let mut audio = match Audio::open(&sdl) {
        Ok(audio) => Some(audio),
        Err(e) => {
            eprintln!("no audio ({e}); running without sound");
            None
        }
    };
    let gamepads = sdl.gamepad().ok();
    let mut gamepad: Option<Gamepad> = gamepads.as_ref().and_then(|g| {
        let first = g.gamepads().ok()?.into_iter().next()?;
        g.open(first).ok()
    });

    let started = Instant::now();
    let mut next_frame = Instant::now();
    let mut title = String::new();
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
                Event::KeyDown {
                    keycode: Some(Keycode::F11),
                    repeat: false,
                    ..
                } => {
                    let full =
                        canvas.window().fullscreen_state() != sdl3::video::FullscreenType::Off;
                    let _ = canvas.window_mut().set_fullscreen(!full);
                }
                Event::KeyDown {
                    keycode: Some(key),
                    repeat: false,
                    ..
                } => {
                    app.hotkey(key, &mut session, audio.as_ref());
                }
                Event::GamepadAdded { which, .. } if gamepad.is_none() => {
                    gamepad = gamepads.as_ref().and_then(|g| g.open(which).ok());
                    if gamepad.is_some() {
                        app.say("gamepad connected");
                    }
                }
                Event::GamepadRemoved { which, .. } => {
                    if gamepad.as_ref().and_then(|g| g.id().ok()) == Some(which) {
                        gamepad = None;
                        app.say("gamepad disconnected");
                    }
                }
                Event::DropFile { filename, .. } => {
                    session.save_bram();
                    match Session::load(Path::new(&filename), &app.settings, &data_dir) {
                        Ok(s) => {
                            session = s;
                            app.paused = false;
                            if let Some(audio) = &audio {
                                audio.clear();
                            }
                        }
                        Err(msg) => app.say(msg),
                    }
                }
                _ => {}
            }
        }

        let keys = events.keyboard_state();
        let fast = keys.is_scancode_pressed(Scancode::Tab);
        if !app.paused {
            let pressed = keyboard_buttons(&keys) | gamepad.as_ref().map_or(0, gamepad_buttons);
            session.system.set_pad(0, pressed);
            for _ in 0..if fast { FAST_FORWARD_FRAMES } else { 1 } {
                session.system.run_frame();
            }
            if session.system.frame_count() % BRAM_SAVE_INTERVAL == 0 {
                session.save_bram();
            }
        }

        let new_title = app.title(&session);
        if new_title != title {
            let _ = canvas.window_mut().set_title(&new_title);
            title = new_title;
        }
        let out = canvas.output_size().map_err(|e| e.to_string())?;
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        canvas.clear();
        let frame_size = (
            session.system.frame().width(),
            session.system.frame().height(),
        );
        let texture = screen.upload(&session.system, app.settings.filter)?;
        canvas
            .copy(texture, None, display_rect(out, frame_size, &app.settings))
            .map_err(|e| e.to_string())?;
        canvas.present();

        // Pacing: the audio queue sets the speed, except when paused or
        // fast-forwarding (sound is dropped) or without an audio device.
        match &mut audio {
            Some(audio) if !app.paused && !fast => {
                audio.push(&mut session.system);
                audio.wait();
                continue;
            }
            _ => {
                let mut discard = Vec::new();
                session.system.drain_audio(&mut discard);
            }
        }
        if fast {
            next_frame = Instant::now();
            continue;
        }
        next_frame += FRAME_TIME;
        let now = Instant::now();
        if next_frame > now {
            std::thread::sleep(next_frame - now);
        } else if now - next_frame > FRAME_TIME * 4 {
            next_frame = now; // fell far behind (e.g. window dragged): don't race to catch up
        }
    }
    session.save_bram();
    if std::env::var_os("POSTHU_STATS").is_some() {
        let secs = started.elapsed().as_secs_f64();
        let frames = session.system.frame_count();
        eprintln!(
            "{frames} frames in {secs:.2} s = {:.2} fps",
            frames as f64 / secs
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(scale: Scale, aspect: Aspect) -> Settings {
        Settings {
            scale,
            aspect,
            ..Settings::default()
        }
    }

    #[test]
    fn fit_keeps_4_3() {
        let r = display_rect((1600, 900), (256, 240), &settings(Scale::Fit, Aspect::Tv));
        assert_eq!((r.w, r.h), (1200.0, 900.0));
        assert_eq!(r.x, 200.0);
    }

    #[test]
    fn integer_scale_uses_whole_multiples_of_lines() {
        let r = display_rect(
            (1600, 900),
            (256, 240),
            &settings(Scale::Integer, Aspect::Tv),
        );
        assert_eq!(r.h, 720.0, "3 × 240");
        let r = display_rect(
            (500, 900),
            (256, 240),
            &settings(Scale::Integer, Aspect::Tv),
        );
        assert_eq!(r.h, 240.0, "narrow window: falls back to 1×");
    }

    #[test]
    fn square_pixels_follow_frame_width() {
        let r = display_rect(
            (2048, 960),
            (512, 240),
            &settings(Scale::Integer, Aspect::Square),
        );
        assert_eq!((r.w, r.h), (2048.0, 960.0));
    }
}
