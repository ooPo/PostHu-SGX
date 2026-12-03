//! Drawing: where the picture goes, the game's texture, the menu overlay
//! and the debugger's window.

use crate::config::{Aspect, Filter, Scale, Settings};
use crate::crt::Crt;
use crate::debugger::{self, Debugger};
use crate::font::{Font, Surface};
use crate::menu;
use posthu_core::System;
use sdl3::pixels::{Color, PixelFormat};
use sdl3::render::{BlendMode, Canvas, FRect, ScaleMode, Texture, TextureCreator};
use sdl3::video::{Window, WindowContext};

/// The app's identifier: Linux desktops match windows to their
/// `.desktop` file and icon with it, and the macOS bundle uses it too.
pub const APP_ID: &str = "io.github.oopo.posthu-sgx";

/// Gives a window the app icon, on Windows and Linux. On macOS the app
/// bundle's icon is used, which is sharper in the Dock.
pub fn set_icon(window: &mut Window) {
    const SIZE: u32 = 128;
    // RGBA pixels, made from assets/icon.svg by scripts/make-icons.py.
    static PIXELS: &[u8; (SIZE * SIZE * 4) as usize] =
        include_bytes!("../../../assets/window-icon.rgba");
    if cfg!(target_os = "macos") {
        return;
    }
    let mut pixels = PIXELS.to_vec();
    if let Ok(icon) =
        sdl3::surface::Surface::from_data(&mut pixels, SIZE, SIZE, SIZE * 4, PixelFormat::RGBA32)
    {
        window.set_icon(icon);
    }
}

/// Where the picture goes in a window of `out` pixels.
pub fn display_rect(out: (u32, u32), frame: (usize, usize), settings: &Settings) -> FRect {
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

/// What the game's window is drawn with: the picture, the CRT filter and
/// the menu overlay.
pub struct Layers<'a> {
    pub screen: Screen<'a>,
    pub crt: Crt<'a, WindowContext>,
    pub overlay: Overlay<'a>,
}

impl<'a> Layers<'a> {
    pub fn new(creator: &'a TextureCreator<WindowContext>) -> Self {
        Self {
            screen: Screen {
                creator,
                texture: None,
                size: (0, 0),
                filter: Filter::Nearest,
                bytes: Vec::new(),
            },
            crt: Crt::new(creator),
            overlay: Overlay {
                creator,
                texture: None,
                surface: Surface::new(),
                font: Font::new(),
                bytes: Vec::new(),
                scale: 1,
                hits: Vec::new(),
            },
        }
    }
}

/// Streaming texture, recreated when the emulated resolution or the filter
/// changes.
pub struct Screen<'a> {
    creator: &'a TextureCreator<WindowContext>,
    texture: Option<Texture<'a>>,
    size: (u32, u32),
    filter: Filter,
    bytes: Vec<u8>,
}

impl<'a> Screen<'a> {
    pub fn upload(&mut self, system: &System, filter: Filter) -> Result<&mut Texture<'a>, String> {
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
pub struct Overlay<'a> {
    creator: &'a TextureCreator<WindowContext>,
    texture: Option<Texture<'a>>,
    pub surface: Surface,
    pub font: Font,
    bytes: Vec<u8>,
    /// Output pixels per overlay pixel.
    scale: u32,
    /// Where the menu's rows were drawn, for the mouse.
    pub hits: menu::Hits,
}

impl<'a> Overlay<'a> {
    pub fn begin(&mut self, out: (u32, u32)) {
        self.scale = (out.1 / 240).max(1);
        self.surface
            .reset((out.0 / self.scale) as i32, (out.1 / self.scale) as i32);
    }

    pub fn present(&mut self, canvas: &mut Canvas<Window>) -> Result<(), String> {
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
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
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
pub struct DebugWindow {
    canvas: Canvas<Window>,
    creator: TextureCreator<WindowContext>,
    surface: Surface,
    bytes: Vec<u8>,
}

impl DebugWindow {
    pub fn open(video: &sdl3::VideoSubsystem) -> Result<Self, String> {
        let mut window = video
            .window(
                "PostHu-SGX debugger",
                debugger::WIDTH as u32,
                debugger::HEIGHT as u32,
            )
            .high_pixel_density()
            .build()
            .map_err(|e| e.to_string())?;
        set_icon(&mut window);
        let canvas = window.into_canvas();
        let creator = canvas.texture_creator();
        Ok(Self {
            canvas,
            creator,
            surface: Surface::new(),
            bytes: Vec::new(),
        })
    }

    pub fn id(&self) -> u32 {
        self.canvas.window().id()
    }

    /// Output pixels per debugger pixel: whole multiples when it fits.
    fn scale(&self) -> f32 {
        let (w, h) = self.canvas.output_size().unwrap_or((1, 1));
        let s = (w as f32 / debugger::WIDTH as f32).min(h as f32 / debugger::HEIGHT as f32);
        if s >= 1.0 { s.floor() } else { s }
    }

    /// A point in window coordinates as debugger pixels.
    pub fn to_surface(&self, x: f32, y: f32) -> (i32, i32) {
        let (w, _) = self.canvas.window().size();
        let (out_w, _) = self.canvas.output_size().unwrap_or((w, 0));
        let k = out_w as f32 / w.max(1) as f32 / self.scale();
        ((x * k) as i32, (y * k) as i32)
    }

    pub fn present(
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
