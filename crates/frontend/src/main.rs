//! PostHu-SGX: SDL3 desktop app.
//!
//!   posthu-sgx [card image (.pce/.sgx) or CD image (.cue/.chd)]
//!
//! Without a file the menu opens to choose one; dropping a file on the
//! window also loads it. Esc (or a gamepad's Guide button or right-stick
//! click) opens the menu: open and recent games, save states, reset,
//! screenshots, and video, control (including remapping) and system
//! settings, which are saved to the settings file. Settings, backup RAM,
//! save states and screenshots live in the data directory (see `config`).
//!
//! Default pad keys: arrow keys, X = I, Z = II, Right Shift or Backspace =
//! Select, Enter = Run; with a 6-button pad, A, S, D, F = III-VI. Gamepad:
//! d-pad or left stick, East (B/○) = I, South (A/×) = II, Back = Select,
//! Start = Run; West, North and the shoulder buttons = III-VI.
//!
//! Hotkeys: F5 save state, F7 load state, 0-9 choose the state slot, P pause,
//! Tab (held) fast-forward, R (held; gamepad: left trigger) rewind, F3 reset, F2 screenshot, F6 scale mode,
//! F4 colours (composite / RGB / palette file), F8 filter (sharp / smooth / TV), F9 aspect, F11 fullscreen, F12 debugger, F1 key help,
//! Esc menu. The debugger opens in its own window; see `debugger`.

mod config;
mod crt;
mod debugger;
mod font;
mod input;
mod menu;

use config::{
    Aspect, ColourSetting, DEFAULT_KEYS, DEFAULT_PAD, Filter, JAPANESE_TV_WHITES, RegionSetting,
    Scale, Settings, SixButtonSetting,
};
use debugger::Debugger;
use font::{Font, Surface};
use input::Bindings;
use menu::{Action, Menu, Nav, Opt, Page};
use posthu_core::cart::Region;
use posthu_core::colours::Colours;
use posthu_core::psg::SAMPLE_RATE;
use posthu_core::rewind::Rewind;
use posthu_core::{Cartridge, System, png};
use sdl3::audio::{AudioFormat, AudioSpec, AudioStreamOwner};
use sdl3::dialog::{DialogFileFilter, show_open_file_dialog};
use sdl3::event::Event;
use sdl3::event::WindowEvent;
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::keyboard::{Keycode, Mod, Scancode};
use sdl3::mouse::MouseButton;
use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{BlendMode, Canvas, FRect, ScaleMode, Texture, TextureCreator};
use sdl3::video::{FullscreenType, Window, WindowContext};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, mpsc};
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
/// Memory for rewinding, and how often a state is recorded (in frames).
/// Rewinding steps back one recorded state per displayed frame, so it
/// runs at this many times normal speed.
const REWIND_BUDGET: usize = 64 << 20;
const REWIND_EVERY: u64 = 2;
/// Left-trigger travel that counts as held, for rewinding.
const TRIGGER_THRESHOLD: i16 = 16_000;
/// How long a status message stays on screen.
const MESSAGE_TIME: Duration = Duration::from_secs(3);

const HELP: &str = "Esc menu  F5/F7 save/load  Tab fast  R rewind  F12 debugger";

fn main() -> ExitCode {
    let path = std::env::args().nth(1).map(PathBuf::from);
    match run(path.as_deref()) {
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

// --- the loaded game ----------------------------------------------------------------

/// A running game and where its files go.
struct Session {
    system: System,
    name: String,
    data_dir: PathBuf,
    /// Recent states for rewinding.
    rewind: Rewind,
}

impl Session {
    fn load(path: &Path, settings: &Settings, data_dir: &Path) -> Result<Self, String> {
        let mut system = if posthu_core::disc::is_disc_image(path) {
            let card = settings.system_card_for(path, data_dir).ok_or_else(|| {
                "CD games need a System Card: choose one under System".to_string()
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
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        system.set_six_button(settings.six_button_for(&file_name));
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
            rewind: Rewind::new(REWIND_BUDGET),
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
        self.system.load_state(&data).map_err(|e| e.to_string())?;
        self.rewind.clear();
        Ok(())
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
    fn upload(&mut self, system: &System, filter: Filter) -> Result<&mut Texture<'a>, String> {
        let frame = system.frame();
        let size = (frame.width() as u32, frame.height() as u32);
        if self.texture.is_none() || self.size != size || self.filter != filter {
            let mut tex = self
                .creator
                .create_texture_streaming(PixelFormat::XRGB8888, size.0, size.1)
                .map_err(|e| e.to_string())?;
            tex.set_scale_mode(match filter {
                Filter::Nearest => ScaleMode::Nearest,
                Filter::Linear | Filter::Crt => ScaleMode::Linear,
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

/// The menu and messages, drawn at a low resolution and scaled up with
/// sharp pixels over the game.
struct Overlay<'a> {
    creator: &'a TextureCreator<WindowContext>,
    texture: Option<Texture<'a>>,
    surface: Surface,
    font: Font,
    bytes: Vec<u8>,
    /// Output pixels per overlay pixel.
    scale: u32,
    /// Where the menu's rows were drawn, for the mouse.
    hits: menu::Hits,
}

impl<'a> Overlay<'a> {
    fn begin(&mut self, out: (u32, u32)) {
        self.scale = (out.1 / 240).max(1);
        self.surface
            .reset((out.0 / self.scale) as i32, (out.1 / self.scale) as i32);
    }

    fn present(&mut self, canvas: &mut Canvas<Window>) -> Result<(), String> {
        let (w, h) = (self.surface.width as u32, self.surface.height as u32);
        if self
            .texture
            .as_ref()
            .is_none_or(|t| (t.width(), t.height()) != (w, h))
        {
            let mut tex = self
                .creator
                .create_texture_streaming(PixelFormat::ARGB8888, w, h)
                .map_err(|e| e.to_string())?;
            tex.set_scale_mode(ScaleMode::Nearest);
            tex.set_blend_mode(BlendMode::Blend);
            self.texture = Some(tex);
        }
        let tex = self.texture.as_mut().expect("created above");
        self.bytes.clear();
        self.bytes
            .extend(self.surface.pixels.iter().flat_map(|p| p.to_ne_bytes()));
        tex.update(None, &self.bytes, w as usize * 4)
            .map_err(|e| e.to_string())?;
        let rect = FRect::new(0.0, 0.0, (w * self.scale) as f32, (h * self.scale) as f32);
        canvas.copy(tex, None, rect).map_err(|e| e.to_string())
    }

    /// The menu row under a point in output pixels.
    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let (x, y) = (
            (x / self.scale as f32) as i32,
            (y / self.scale as f32) as i32,
        );
        self.hits
            .iter()
            .position(|&(rx, ry, rw, rh)| x >= rx && x < rx + rw && y >= ry && y < ry + rh)
    }
}

/// The debugger's window: the debugger drawn on a surface, scaled up.
struct DebugWindow {
    canvas: Canvas<Window>,
    creator: TextureCreator<WindowContext>,
    surface: Surface,
    bytes: Vec<u8>,
}

impl DebugWindow {
    fn open(video: &sdl3::VideoSubsystem) -> Result<Self, String> {
        let window = video
            .window(
                "PostHu-SGX debugger",
                debugger::WIDTH as u32,
                debugger::HEIGHT as u32,
            )
            .high_pixel_density()
            .build()
            .map_err(|e| e.to_string())?;
        let canvas = window.into_canvas();
        let creator = canvas.texture_creator();
        Ok(Self {
            canvas,
            creator,
            surface: Surface::new(),
            bytes: Vec::new(),
        })
    }

    fn id(&self) -> u32 {
        self.canvas.window().id()
    }

    /// Output pixels per debugger pixel: whole multiples when it fits.
    fn scale(&self) -> f32 {
        let (w, h) = self.canvas.output_size().unwrap_or((1, 1));
        let s = (w as f32 / debugger::WIDTH as f32).min(h as f32 / debugger::HEIGHT as f32);
        if s >= 1.0 { s.floor() } else { s }
    }

    /// A point in window coordinates as debugger pixels.
    fn to_surface(&self, x: f32, y: f32) -> (i32, i32) {
        let (w, _) = self.canvas.window().size();
        let (out_w, _) = self.canvas.output_size().unwrap_or((w, 0));
        let k = out_w as f32 / w.max(1) as f32 / self.scale();
        ((x * k) as i32, (y * k) as i32)
    }

    fn present(
        &mut self,
        debugger: &mut Debugger,
        font: &Font,
        system: Option<&System>,
    ) -> Result<(), String> {
        debugger.draw(&mut self.surface, font, system);
        let (w, h) = (self.surface.width as u32, self.surface.height as u32);
        let mut tex = self
            .creator
            .create_texture_streaming(PixelFormat::ARGB8888, w, h)
            .map_err(|e| e.to_string())?;
        tex.set_scale_mode(ScaleMode::Nearest);
        self.bytes.clear();
        self.bytes
            .extend(self.surface.pixels.iter().flat_map(|p| p.to_ne_bytes()));
        tex.update(None, &self.bytes, w as usize * 4)
            .map_err(|e| e.to_string())?;
        let s = self.scale();
        self.canvas.set_draw_color(Color::RGB(0x10, 0x14, 0x18));
        self.canvas.clear();
        self.canvas
            .copy(&tex, None, FRect::new(0.0, 0.0, w as f32 * s, h as f32 * s))
            .map_err(|e| e.to_string())?;
        self.canvas.present();
        Ok(())
    }
}

// --- main loop ------------------------------------------------------------------------------

/// What a file dialog was opened for.
#[derive(Clone, Copy)]
enum Pick {
    Game,
    /// A `.pal` colour file.
    Palette,
    /// The Japanese (false) or USA (true) System Card.
    SystemCard(bool),
}

/// "5 min ago" etc. for a file's modification time; None if missing.
fn age(path: &Path) -> Option<String> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let secs = modified.elapsed().map_or(0, |d| d.as_secs());
    Some(match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    })
}

fn is_fullscreen(canvas: &Canvas<Window>) -> bool {
    canvas.window().fullscreen_state() != FullscreenType::Off
}

/// Where file dialogs send what was chosen.
type Picks = (
    mpsc::Sender<(Pick, PathBuf)>,
    mpsc::Receiver<(Pick, PathBuf)>,
);

/// Everything the main loop changes besides the game itself.
struct App {
    settings: Settings,
    bindings: Bindings,
    data_dir: PathBuf,
    slot: u8,
    paused: bool,
    message: Option<(String, Instant)>,
    menu: Menu,
    recent: Vec<PathBuf>,
    picks: Picks,
    debugger: Debugger,
    /// The colour table chosen by the settings.
    colours: Arc<Colours>,
}

impl App {
    fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        eprintln!("{text}");
        self.message = Some((text, Instant::now()));
    }

    /// The message to show, if one is still current.
    fn current_message(&mut self) -> Option<&str> {
        if self
            .message
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > MESSAGE_TIME)
        {
            self.message = None;
        }
        self.message.as_ref().map(|(t, _)| t.as_str())
    }

    fn title(&self, session: Option<&Session>) -> String {
        match session {
            Some(s) if self.paused => {
                format!("{} — {} — paused — PostHu-SGX", s.name, s.system.model())
            }
            Some(s) => format!("{} — {} — PostHu-SGX", s.name, s.system.model()),
            None => "PostHu-SGX".to_string(),
        }
    }

    /// Writes the settings file and applies new bindings.
    fn settings_changed(&mut self) {
        if let Err(e) = config::save_settings(&self.data_dir, &self.settings) {
            self.say(e);
        }
        let (bindings, warnings) = Bindings::new(&self.settings);
        self.bindings = bindings;
        for w in warnings {
            self.say(w);
        }
    }

    /// Builds the colour table from the settings and gives it to the
    /// running game. A palette file that cannot be read falls back to
    /// composite, with a message.
    fn load_colours(&mut self, session: &mut Option<Session>) {
        let colours = match self.settings.colours {
            ColourSetting::Composite => Colours::composite(),
            ColourSetting::Rgb => Colours::rgb(),
            ColourSetting::File => {
                let read = match self.settings.palette_path(&self.data_dir) {
                    None => Err("no palette file chosen".to_string()),
                    Some(path) => std::fs::read(&path)
                        .map_err(|e| format!("{}: {e}", path.display()))
                        .and_then(|bytes| Colours::from_pal(&bytes)),
                };
                read.unwrap_or_else(|e| {
                    self.say(format!("palette file: {e}; using composite"));
                    Colours::composite()
                })
            }
        };
        let colours = match self.settings.japanese_tv {
            None => colours,
            Some(kelvin) => colours.as_japanese_tv(kelvin),
        };
        self.colours = Arc::new(colours);
        if let Some(s) = session {
            s.system.set_colours(self.colours.clone());
        }
    }

    fn load_game(&mut self, session: &mut Option<Session>, path: &Path, audio: Option<&Audio>) {
        if let Some(old) = session {
            old.save_bram();
        }
        match Session::load(path, &self.settings, &self.data_dir) {
            Ok(mut s) => {
                config::add_recent(&self.data_dir, &mut self.recent, path);
                s.system.set_colours(self.colours.clone());
                s.system.set_unlimited_sprites(!self.settings.sprite_limit);
                if self.settings.six_button == SixButtonSetting::Auto
                    && s.system.bus().joypad.six_button()
                {
                    self.say("6-button pad (this game supports it)");
                }
                *session = Some(s);
                self.paused = false;
                self.menu.close();
                if let Some(audio) = audio {
                    audio.clear();
                }
            }
            Err(msg) => self.say(msg),
        }
    }

    /// Opens a file dialog; the choice arrives through `picks`.
    fn pick_file(&mut self, pick: Pick, window: &Window) {
        let filters: &[DialogFileFilter] = match pick {
            Pick::Game => &[
                DialogFileFilter {
                    name: "PC Engine games",
                    pattern: "pce;sgx;cue;chd",
                },
                DialogFileFilter {
                    name: "All files",
                    pattern: "*",
                },
            ],
            Pick::SystemCard(_) => &[
                DialogFileFilter {
                    name: "System Card",
                    pattern: "pce",
                },
                DialogFileFilter {
                    name: "All files",
                    pattern: "*",
                },
            ],
            Pick::Palette => &[
                DialogFileFilter {
                    name: "Palette (512 colours)",
                    pattern: "pal",
                },
                DialogFileFilter {
                    name: "All files",
                    pattern: "*",
                },
            ],
        };
        let start = match pick {
            Pick::Game => self
                .recent
                .first()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf),
            Pick::SystemCard(_) | Pick::Palette => None,
        };
        let tx = self.picks.0.clone();
        let result = show_open_file_dialog(
            filters,
            start,
            false,
            window,
            Box::new(move |result, _| {
                if let Some(path) = result.ok().and_then(|p| p.into_iter().next()) {
                    let _ = tx.send((pick, path));
                }
            }),
        );
        if let Err(e) = result {
            self.say(e.to_string());
        }
    }

    fn handle_pick(
        &mut self,
        pick: Pick,
        path: PathBuf,
        session: &mut Option<Session>,
        audio: Option<&Audio>,
    ) {
        match pick {
            Pick::Game => self.load_game(session, &path, audio),
            Pick::SystemCard(us) => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if us {
                    self.settings.system_card_us = Some(path);
                } else {
                    self.settings.system_card = Some(path);
                }
                self.settings_changed();
                self.say(format!("System Card: {name}"));
            }
            Pick::Palette => {
                self.settings.palette_file = Some(path);
                self.settings.colours = ColourSetting::File;
                self.settings_changed();
                self.load_colours(session);
            }
        }
    }

    fn toggle(&mut self, opt: Opt, session: &mut Option<Session>) {
        let s = &mut self.settings;
        let system = session.as_mut().map(|s| &mut s.system);
        let next_game = "applies to the next game loaded";
        let note = match opt {
            Opt::Scale => {
                s.scale = match s.scale {
                    Scale::Fit => Scale::Integer,
                    Scale::Integer => Scale::Fit,
                };
                format!("scale: {:?}", s.scale).to_lowercase()
            }
            Opt::Aspect => {
                s.aspect = match s.aspect {
                    Aspect::Tv => Aspect::Square,
                    Aspect::Square => Aspect::Tv,
                };
                match s.aspect {
                    Aspect::Tv => "aspect: 4:3".into(),
                    Aspect::Square => "aspect: square pixels".into(),
                }
            }
            Opt::Filter => {
                s.filter = match s.filter {
                    Filter::Nearest => Filter::Linear,
                    Filter::Linear => Filter::Crt,
                    Filter::Crt => Filter::Nearest,
                };
                match s.filter {
                    Filter::Nearest => "filter: sharp".into(),
                    Filter::Linear => "filter: smooth".into(),
                    Filter::Crt => "filter: TV".into(),
                }
            }
            Opt::Colours => {
                s.colours = match s.colours {
                    ColourSetting::Composite => ColourSetting::Rgb,
                    ColourSetting::Rgb if s.palette_file.is_some() => ColourSetting::File,
                    ColourSetting::Rgb | ColourSetting::File => ColourSetting::Composite,
                };
                let note = match s.colours {
                    ColourSetting::Composite => "colours: composite",
                    ColourSetting::Rgb => "colours: RGB",
                    ColourSetting::File => "colours: palette file",
                };
                self.load_colours(session);
                note.into()
            }
            Opt::JapaneseTv => {
                // Off, then each white in turn, then off again.
                s.japanese_tv = match s.japanese_tv {
                    None => Some(JAPANESE_TV_WHITES[0]),
                    Some(k) => JAPANESE_TV_WHITES
                        .iter()
                        .position(|&w| w == k)
                        .and_then(|i| JAPANESE_TV_WHITES.get(i + 1))
                        .copied(),
                };
                self.load_colours(session);
                match self.settings.japanese_tv {
                    None => "Japanese TV colours: off".into(),
                    Some(k) => format!("Japanese TV colours: {k} K"),
                }
            }
            Opt::SpriteLimit => {
                s.sprite_limit = !s.sprite_limit;
                if let Some(sys) = system {
                    sys.set_unlimited_sprites(!s.sprite_limit);
                }
                String::new()
            }
            Opt::SixButton => {
                s.six_button = match s.six_button {
                    SixButtonSetting::Auto => SixButtonSetting::On,
                    SixButtonSetting::On => SixButtonSetting::Off,
                    SixButtonSetting::Off => SixButtonSetting::Auto,
                };
                if let Some(session) = session.as_mut() {
                    let six = s.six_button_for(&session.name);
                    session.system.set_six_button(six);
                }
                String::new()
            }
            Opt::Multitap => {
                s.multitap = !s.multitap;
                if let Some(sys) = system {
                    sys.set_multitap(s.multitap);
                }
                String::new()
            }
            Opt::Region => {
                s.region = match s.region {
                    RegionSetting::Auto => RegionSetting::Japan,
                    RegionSetting::Japan => RegionSetting::Usa,
                    RegionSetting::Usa => RegionSetting::Auto,
                };
                format!("region {next_game}")
            }
            Opt::BackupRam => {
                s.backup_ram = !s.backup_ram;
                format!("backup RAM {next_game}")
            }
            Opt::ArcadeCard => {
                s.arcade_card = !s.arcade_card;
                format!("Arcade Card {next_game}")
            }
            Opt::Rewind => {
                s.rewind = !s.rewind;
                if let Some(session) = session.as_mut() {
                    session.rewind.clear();
                }
                String::new()
            }
        };
        self.settings_changed();
        // In the menu the new value is visible; only say when it waits.
        let waits = note.contains(next_game) && session.is_some();
        if !note.is_empty() && (!self.menu.open || waits) {
            self.say(note);
        }
    }

    /// Carries out a menu choice or hotkey; returns true to quit.
    fn act(
        &mut self,
        action: Action,
        session: &mut Option<Session>,
        canvas: &mut Canvas<Window>,
        audio: Option<&Audio>,
    ) -> bool {
        match action {
            Action::Quit => return true,
            Action::Open => self.pick_file(Pick::Game, canvas.window()),
            Action::SystemCard(us) => self.pick_file(Pick::SystemCard(us), canvas.window()),
            Action::PaletteFile => self.pick_file(Pick::Palette, canvas.window()),
            Action::Recent(i) => {
                if let Some(path) = self.recent.get(i).cloned() {
                    self.load_game(session, &path, audio);
                }
            }
            Action::Toggle(opt) => self.toggle(opt, session),
            Action::Fullscreen => {
                let full = is_fullscreen(canvas);
                let _ = canvas.window_mut().set_fullscreen(!full);
            }
            Action::DefaultBindings(pad) => {
                if pad {
                    self.settings.pad = DEFAULT_PAD.map(String::from);
                } else {
                    self.settings.keys = DEFAULT_KEYS.map(String::from);
                }
                self.settings_changed();
            }
            Action::Debugger => {
                if self.debugger.open {
                    self.debugger.hide();
                } else {
                    self.menu.close();
                    self.debugger.show(session.as_ref().map(|s| &s.system));
                }
            }
            Action::Page(_) | Action::Bind(..) | Action::Back | Action::Nothing => {}
            Action::Resume
            | Action::SaveState(_)
            | Action::LoadState(_)
            | Action::Reset
            | Action::Screenshot => {
                let Some(s) = session.as_mut() else {
                    return false;
                };
                self.menu.close();
                match action {
                    Action::SaveState(n) => {
                        self.slot = n;
                        match s.save_state(n) {
                            Ok(()) => self.say(format!("saved state {n}")),
                            Err(e) => self.say(e),
                        }
                    }
                    Action::LoadState(n) => {
                        self.slot = n;
                        match s.load_state(n) {
                            Ok(()) => {
                                if let Some(audio) = audio {
                                    audio.clear();
                                }
                                self.say(format!("loaded state {n}"));
                            }
                            Err(e) => self.say(e),
                        }
                    }
                    Action::Reset => {
                        s.save_bram();
                        s.system.reset();
                        s.rewind.clear();
                        self.say("reset");
                    }
                    Action::Screenshot => match s.screenshot() {
                        Ok(path) => {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            self.say(format!("screenshot {name}"));
                        }
                        Err(e) => self.say(e),
                    },
                    _ => {}
                }
            }
        }
        false
    }

    /// The menu's current page, with live values.
    fn menu_items(&self, session: Option<&Session>, fullscreen: bool) -> Vec<menu::Item> {
        let page = self.menu.page();
        let ages: Vec<Option<String>> = match (page, session) {
            (Page::Save | Page::Load, Some(s)) => (0..10).map(|n| age(&s.state_path(n))).collect(),
            _ => Vec::new(),
        };
        menu::items(
            page,
            &menu::View {
                settings: &self.settings,
                has_game: session.is_some(),
                fullscreen,
                slot: self.slot,
                slot_ages: &ages,
                recent: &self.recent,
            },
        )
    }

    /// Moves around the menu; returns true to quit.
    fn navigate(
        &mut self,
        nav: Nav,
        session: &mut Option<Session>,
        canvas: &mut Canvas<Window>,
        audio: Option<&Audio>,
    ) -> bool {
        let items = self.menu_items(session.as_ref(), is_fullscreen(canvas));
        match self.menu.navigate(nav, &items) {
            Some(action) => self.act(action, session, canvas, audio),
            None => false,
        }
    }

    /// A key or gamepad button chosen while binding; `None` cancels.
    fn finish_binding(&mut self, name: Option<String>) {
        if let Some((pad, i)) = self.menu.capture.take()
            && let Some(name) = name
        {
            self.settings.bind(pad, i, &name);
            self.settings_changed();
        }
    }

    /// Handles a hotkey (menu closed); returns false for other keys.
    fn hotkey(
        &mut self,
        key: Keycode,
        session: &mut Option<Session>,
        canvas: &mut Canvas<Window>,
        audio: Option<&Audio>,
    ) -> bool {
        let digits = [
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
        ];
        let action = match key {
            Keycode::F1 => {
                self.say(HELP);
                return true;
            }
            Keycode::F2 => Action::Screenshot,
            Keycode::F3 => Action::Reset,
            Keycode::F5 => Action::SaveState(self.slot),
            Keycode::F7 => Action::LoadState(self.slot),
            Keycode::F4 => Action::Toggle(Opt::Colours),
            Keycode::F6 => Action::Toggle(Opt::Scale),
            Keycode::F8 => Action::Toggle(Opt::Filter),
            Keycode::F9 => Action::Toggle(Opt::Aspect),
            Keycode::F11 => Action::Fullscreen,
            Keycode::F12 => Action::Debugger,
            Keycode::P if session.is_some() => {
                self.paused = !self.paused;
                if let Some(audio) = audio {
                    audio.clear();
                }
                return true;
            }
            k => match digits.iter().position(|&d| d == k) {
                Some(d) => {
                    self.slot = d as u8;
                    self.say(format!("state slot {d}"));
                    return true;
                }
                None => return false,
            },
        };
        self.act(action, session, canvas, audio);
        true
    }
}

fn run(path: Option<&Path>) -> Result<(), String> {
    let data_dir = config::data_dir();
    if let Some(note) = config::migrate_legacy_data_dir(&data_dir) {
        eprintln!("{note}");
    }
    let settings = config::load_settings(&data_dir);
    let (bindings, warnings) = Bindings::new(&settings);
    for w in warnings {
        eprintln!("settings: {w}");
    }
    let mut app = App {
        recent: config::load_recent(&data_dir),
        settings,
        bindings,
        data_dir,
        slot: 0,
        paused: false,
        message: None,
        menu: Menu::new(),
        picks: mpsc::channel(),
        debugger: Debugger::new(),
        colours: Arc::new(Colours::composite()),
    };
    app.load_colours(&mut None);
    let mut session: Option<Session> = None;
    if let Some(path) = path {
        app.load_game(&mut session, path, None);
    }
    if session.is_none() {
        app.menu.show();
    }

    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let window = video
        .window(
            &app.title(session.as_ref()),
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
    let mut tv = crt::Crt::new(&creator);
    let mut overlay = Overlay {
        creator: &creator,
        texture: None,
        surface: Surface::new(),
        font: Font::new(),
        bytes: Vec::new(),
        scale: 1,
        hits: Vec::new(),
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
    let mut was_rewinding = false;
    let mut debug_window: Option<DebugWindow> = None;
    let mut was_halted = false;
    'running: loop {
        // Window points to output pixels, for the mouse.
        let point_scale = {
            let (w, _) = canvas.window().size();
            let (out_w, _) = canvas.output_size().unwrap_or((w, 0));
            out_w as f32 / w.max(1) as f32
        };
        for event in events.poll_iter() {
            let a = audio.as_ref();
            // The debugger window's own events.
            if let Some(dw) = &debug_window
                && event.get_window_id() == Some(dw.id())
            {
                let system = session.as_mut().map(|s| &mut s.system);
                match event {
                    Event::Window {
                        win_event: WindowEvent::CloseRequested,
                        ..
                    }
                    | Event::KeyDown {
                        keycode: Some(Keycode::F12),
                        repeat: false,
                        ..
                    } => app.debugger.hide(),
                    Event::KeyDown {
                        keycode: Some(key),
                        keymod,
                        ..
                    } => {
                        let shift = keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
                        app.debugger.key(key, shift, system);
                    }
                    Event::MouseWheel {
                        y,
                        mouse_x,
                        mouse_y,
                        ..
                    } => {
                        let (x, py) = dw.to_surface(mouse_x, mouse_y);
                        app.debugger
                            .wheel(x, py, y.round() as i32, system.map(|s| &*s));
                    }
                    Event::MouseButtonDown {
                        mouse_btn: MouseButton::Left,
                        x,
                        y,
                        ..
                    } => {
                        let (x, y) = dw.to_surface(x, y);
                        app.debugger.click(x, y);
                    }
                    _ => {}
                }
                continue;
            }
            let quit = match event {
                Event::Quit { .. } => true,
                Event::Window {
                    win_event: WindowEvent::CloseRequested,
                    ..
                } => true,
                // Binding a key or button.
                Event::KeyDown {
                    scancode: Some(sc),
                    keycode,
                    repeat: false,
                    ..
                } if app.menu.capture.is_some() => {
                    let pad = app.menu.capture.is_some_and(|(pad, _)| pad);
                    let cancel = keycode == Some(Keycode::Escape);
                    if cancel || !pad {
                        app.finish_binding((!cancel).then(|| sc.name().to_string()));
                    }
                    false
                }
                Event::GamepadButtonDown { button, .. } if app.menu.capture.is_some() => {
                    if app.menu.capture.is_some_and(|(pad, _)| pad) {
                        let name = input::pad_button_name(button).map(String::from);
                        if name.is_some() || input::is_menu_button(button) {
                            app.finish_binding(name);
                        }
                    }
                    false
                }
                // The menu.
                Event::KeyDown {
                    keycode: Some(key),
                    repeat,
                    ..
                } if app.menu.open => {
                    let nav = match key {
                        Keycode::Up => Some(Nav::Up),
                        Keycode::Down => Some(Nav::Down),
                        Keycode::Left => Some(Nav::Left),
                        Keycode::Right => Some(Nav::Right),
                        Keycode::Return | Keycode::KpEnter | Keycode::Space => Some(Nav::Accept),
                        Keycode::Escape | Keycode::Backspace => Some(Nav::Back),
                        _ => None,
                    };
                    match nav {
                        Some(nav) => app.navigate(nav, &mut session, &mut canvas, a),
                        None if !repeat => {
                            app.hotkey(key, &mut session, &mut canvas, a);
                            false
                        }
                        None => false,
                    }
                }
                Event::GamepadButtonDown { button, .. } if app.menu.open => {
                    let nav = match button {
                        Button::DPadUp => Some(Nav::Up),
                        Button::DPadDown => Some(Nav::Down),
                        Button::DPadLeft => Some(Nav::Left),
                        Button::DPadRight => Some(Nav::Right),
                        Button::South => Some(Nav::Accept),
                        Button::East => Some(Nav::Back),
                        b if input::is_menu_button(b) => {
                            app.act(Action::Resume, &mut session, &mut canvas, a);
                            None
                        }
                        _ => None,
                    };
                    nav.is_some_and(|nav| app.navigate(nav, &mut session, &mut canvas, a))
                }
                Event::MouseMotion { x, y, .. } if app.menu.open => {
                    if let Some(row) = overlay.hit(x * point_scale, y * point_scale) {
                        app.menu.select(row);
                    }
                    false
                }
                Event::MouseButtonDown {
                    mouse_btn, x, y, ..
                } if app.menu.open && app.menu.capture.is_none() => match mouse_btn {
                    MouseButton::Left => match overlay.hit(x * point_scale, y * point_scale) {
                        Some(row) => {
                            app.menu.select(row);
                            app.navigate(Nav::Accept, &mut session, &mut canvas, a)
                        }
                        None => false,
                    },
                    MouseButton::Right => app.navigate(Nav::Back, &mut session, &mut canvas, a),
                    _ => false,
                },
                // Playing.
                Event::KeyDown {
                    keycode: Some(Keycode::Escape),
                    ..
                } => {
                    app.menu.show();
                    false
                }
                Event::GamepadButtonDown { button, .. } if input::is_menu_button(button) => {
                    app.menu.show();
                    false
                }
                Event::KeyDown {
                    keycode: Some(key),
                    repeat: false,
                    ..
                } => {
                    app.hotkey(key, &mut session, &mut canvas, a);
                    false
                }
                Event::GamepadAdded { which, .. } if gamepad.is_none() => {
                    gamepad = gamepads.as_ref().and_then(|g| g.open(which).ok());
                    if gamepad.is_some() {
                        app.say("gamepad connected");
                    }
                    false
                }
                Event::GamepadRemoved { which, .. } => {
                    if gamepad.as_ref().and_then(|g| g.id().ok()) == Some(which) {
                        gamepad = None;
                        app.say("gamepad disconnected");
                    }
                    false
                }
                Event::DropFile { filename, .. } => {
                    app.load_game(&mut session, Path::new(&filename), a);
                    false
                }
                _ => false,
            };
            if quit {
                break 'running;
            }
        }
        while let Ok((pick, path)) = app.picks.1.try_recv() {
            app.handle_pick(pick, path, &mut session, audio.as_ref());
        }
        if session.is_none() && !app.menu.open {
            app.menu.show();
        }
        if app.debugger.open != debug_window.is_some() {
            debug_window = None;
            if app.debugger.open {
                match DebugWindow::open(&video) {
                    Ok(w) => debug_window = Some(w),
                    Err(e) => {
                        app.say(format!("no debugger window: {e}"));
                        app.debugger.hide();
                    }
                }
            }
        }
        if app.debugger.halted != was_halted {
            was_halted = app.debugger.halted;
            if let Some(audio) = &audio {
                audio.clear();
            }
        }

        let keys = events.keyboard_state();
        let fast = keys.is_scancode_pressed(Scancode::Tab) && !app.menu.open;
        let running = session.is_some() && !app.paused && !app.menu.open && !app.debugger.halted;
        let rewind_held = app.settings.rewind
            && ((keys.is_scancode_pressed(Scancode::R) && !app.bindings.uses_key(Scancode::R))
                || gamepad
                    .as_ref()
                    .is_some_and(|g| g.axis(Axis::TriggerLeft) > TRIGGER_THRESHOLD));
        let rewinding = running && rewind_held;
        if rewinding
            && !was_rewinding
            && let Some(audio) = &audio
        {
            audio.clear();
        }
        was_rewinding = rewinding;
        if let Some(s) = session.as_mut().filter(|_| running) {
            if rewinding {
                // Step back one recorded state and show its next frame.
                if let Some(state) = s.rewind.pop() {
                    let state = state.to_vec();
                    if s.system.load_state(&state).is_ok() {
                        s.system.set_pad(0, 0);
                        s.system.run_frame();
                    }
                }
            } else {
                // Keys typed into the debugger window don't press buttons.
                let keyboard = if canvas.window().has_input_focus() {
                    app.bindings.keyboard(&keys)
                } else {
                    0
                };
                let pressed = keyboard | gamepad.as_ref().map_or(0, |g| app.bindings.gamepad(g));
                s.system.set_pad(0, pressed);
                for _ in 0..if fast { FAST_FORWARD_FRAMES } else { 1 } {
                    if app.settings.rewind && s.system.frame_count() % REWIND_EVERY == 0 {
                        s.rewind.push(s.system.save_state());
                    }
                    if app.debugger.run_frame(&mut s.system) {
                        break;
                    }
                }
            }
            if s.system.frame_count() % BRAM_SAVE_INTERVAL == 0 {
                s.save_bram();
            }
        }

        let new_title = app.title(session.as_ref());
        if new_title != title {
            let _ = canvas.window_mut().set_title(&new_title);
            title = new_title;
        }
        let out = canvas.output_size().map_err(|e| e.to_string())?;
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        canvas.clear();
        if let Some(s) = &session {
            let frame_size = (s.system.frame().width(), s.system.frame().height());
            let rect = display_rect(out, frame_size, &app.settings);
            let texture = screen.upload(&s.system, app.settings.filter)?;
            if app.settings.filter == Filter::Crt {
                tv.draw(&mut canvas, texture, rect, frame_size.1)?;
            } else {
                canvas
                    .copy(&*texture, None, rect)
                    .map_err(|e| e.to_string())?;
            }
        }
        let message = if rewinding {
            let at_start = session.as_ref().is_some_and(|s| s.rewind.is_empty());
            Some(
                if at_start {
                    "<< rewind: no further"
                } else {
                    "<< rewind"
                }
                .to_string(),
            )
        } else {
            app.current_message().map(String::from)
        };
        if app.menu.open || message.is_some() {
            overlay.begin(out);
            overlay.hits.clear();
            if app.menu.open {
                let items = app.menu_items(session.as_ref(), is_fullscreen(&canvas));
                overlay.hits = menu::draw(&mut overlay.surface, &overlay.font, &app.menu, &items);
            }
            if let Some(text) = &message {
                menu::draw_message(&mut overlay.surface, &overlay.font, text);
            }
            overlay.present(&mut canvas)?;
        }
        canvas.present();
        if let Some(dw) = &mut debug_window {
            dw.present(
                &mut app.debugger,
                &overlay.font,
                session.as_ref().map(|s| &s.system),
            )?;
        }

        // Pacing: the audio queue sets the speed while a game runs at
        // normal speed; otherwise (menu, pause, fast-forward, no audio
        // device) the frame clock does and sound is dropped.
        match (&mut audio, session.as_mut()) {
            (Some(audio), Some(s)) if running && !fast && !rewinding => {
                audio.push(&mut s.system);
                audio.wait();
                continue;
            }
            (_, Some(s)) => {
                let mut discard = Vec::new();
                s.system.drain_audio(&mut discard);
            }
            _ => {}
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
    if let Some(s) = &mut session {
        s.save_bram();
        if std::env::var_os("POSTHU_STATS").is_some() {
            let secs = started.elapsed().as_secs_f64();
            let frames = s.system.frame_count();
            eprintln!(
                "{frames} frames in {secs:.2} s = {:.2} fps",
                frames as f64 / secs
            );
        }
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
