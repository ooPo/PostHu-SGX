//! SDL3 desktop frontend.
//!
//!   supergrafx <card image>
//!
//! Esc quits. Dropping a .pce/.sgx file on the window loads it.

use sdl3::event::Event;
use sdl3::keyboard::Keycode;
use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{FRect, ScaleMode, Texture, TextureCreator};
use sdl3::video::WindowContext;
use sgx_core::{Cartridge, System};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// Frame rate of the PC Engine: 21.477 MHz master clock / (1365 × 263) ≈ 59.826 Hz.
const FRAME_TIME: Duration = Duration::from_nanos(16_715_140);
/// The console's picture is shown at 4:3 regardless of the active pixel clock.
const DISPLAY_ASPECT: f32 = 4.0 / 3.0;
const INITIAL_SCALE: u32 = 3;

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

fn load(path: &Path) -> Result<System, String> {
    Cartridge::load(path)
        .map(System::new)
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

        system.run_frame();

        let (out_w, out_h) = canvas.output_size().map_err(|e| e.to_string())?;
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        canvas.clear();
        let texture = screen.upload(&system)?;
        canvas
            .copy(texture, None, fit_rect(out_w, out_h))
            .map_err(|e| e.to_string())?;
        canvas.present();

        // Pace to the console's frame rate; audio will drive timing once it exists.
        next_frame += FRAME_TIME;
        let now = Instant::now();
        if next_frame > now {
            std::thread::sleep(next_frame - now);
        } else if now - next_frame > FRAME_TIME * 4 {
            next_frame = now; // fell far behind (e.g. window dragged): don't race to catch up
        }
    }
    Ok(())
}
