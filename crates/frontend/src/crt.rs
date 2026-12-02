//! The "TV" filter: the picture scaled smoothly, with scanlines and a faint
//! RGB stripe mask multiplied over it, and a little of the picture added
//! back as glow. Everything is drawn by the renderer's blend modes, so it
//! costs the emulator nothing.

use sdl3::pixels::PixelFormat;
use sdl3::render::{BlendMode, Canvas, FRect, RenderTarget, ScaleMode, Texture, TextureCreator};

/// Brightness between lines, as a fraction of the line centre.
const GAP: f32 = 0.35;
/// The mask's dimmer stripes (of 255).
const MASK: u8 = 210;
/// Strength of the glow added back (of 255).
const GLOW: u8 = 70;

/// Brightness at `t` (0 = top, 1 = bottom) across one console line: 1.0
/// at the centre falling to `GAP` at the edges.
fn brightness(t: f32) -> f32 {
    let c = ((t - 0.5) * std::f32::consts::PI).cos();
    GAP + (1.0 - GAP) * c * c
}

/// Scanline brightness for each of `height` screen rows showing `lines`
/// console lines: the profile averaged over the part of a line each row
/// covers, so every line gets the same total light however the rows fall
/// (sampling it at one point per row makes bands at uneven scales).
pub fn scanline_rows(lines: usize, height: u32) -> Vec<f32> {
    const SAMPLES: usize = 16;
    let per_row = lines as f32 / height as f32;
    (0..height)
        .map(|y| {
            let top = y as f32 * per_row;
            (0..SAMPLES)
                .map(|k| brightness((top + (k as f32 + 0.5) / SAMPLES as f32 * per_row).fract()))
                .sum::<f32>()
                / SAMPLES as f32
        })
        .collect()
}

pub struct Crt<'a, C> {
    creator: &'a TextureCreator<C>,
    /// The scanline pattern for (console lines, screen rows).
    scanlines: Option<((usize, u32), Texture<'a>)>,
    /// The mask, for a picture this many pixels wide.
    mask: Option<(u32, Texture<'a>)>,
}

fn argb_bytes(pixels: impl Iterator<Item = [u8; 3]>) -> Vec<u8> {
    pixels
        .flat_map(|[r, g, b]| {
            (0xFF00_0000u32 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).to_ne_bytes()
        })
        .collect()
}

impl<'a, C> Crt<'a, C> {
    pub fn new(creator: &'a TextureCreator<C>) -> Self {
        Self {
            creator,
            scanlines: None,
            mask: None,
        }
    }

    fn texture(
        &self,
        w: u32,
        h: u32,
        bytes: &[u8],
        scale: ScaleMode,
    ) -> Result<Texture<'a>, String> {
        let mut t = self
            .creator
            .create_texture_static(PixelFormat::ARGB8888, w, h)
            .map_err(|e| e.to_string())?;
        t.update(None, bytes, w as usize * 4)
            .map_err(|e| e.to_string())?;
        t.set_scale_mode(scale);
        t.set_blend_mode(BlendMode::Mod);
        Ok(t)
    }

    /// Draws `picture` (`lines` tall) into `rect` with the TV look.
    pub fn draw<T: RenderTarget>(
        &mut self,
        canvas: &mut Canvas<T>,
        picture: &mut Texture,
        rect: FRect,
        lines: usize,
    ) -> Result<(), String> {
        picture.set_scale_mode(ScaleMode::Linear);
        canvas
            .copy(picture, None, rect)
            .map_err(|e| e.to_string())?;

        let height = rect.h.round().max(1.0) as u32;
        let key = (lines, height);
        if self.scanlines.as_ref().is_none_or(|(k, _)| *k != key) {
            let rows = scanline_rows(lines, height).into_iter().map(|b| {
                let v = (b * 255.0).round() as u8;
                [v, v, v]
            });
            let t = self.texture(1, height, &argb_bytes(rows), ScaleMode::Nearest)?;
            self.scanlines = Some((key, t));
        }
        let width = rect.w.round().max(1.0) as u32;
        if self.mask.as_ref().is_none_or(|(w, _)| *w != width) {
            let stripes = (0..width).map(|x| match x % 3 {
                0 => [255, MASK, MASK],
                1 => [MASK, 255, MASK],
                _ => [MASK, MASK, 255],
            });
            let t = self.texture(width, 1, &argb_bytes(stripes), ScaleMode::Nearest)?;
            self.mask = Some((width, t));
        }
        let scanlines = self.scanlines.as_ref().map(|(_, t)| t);
        let mask = self.mask.as_ref().map(|(_, t)| t);
        for t in [scanlines, mask].into_iter().flatten() {
            canvas.copy(t, None, rect).map_err(|e| e.to_string())?;
        }

        picture.set_blend_mode(BlendMode::Add);
        picture.set_alpha_mod(GLOW);
        let glow = canvas.copy(picture, None, rect).map_err(|e| e.to_string());
        picture.set_blend_mode(BlendMode::None);
        picture.set_alpha_mod(255);
        glow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanlines_are_dark_between_lines_and_even_at_any_scale() {
        // Exact 4x: centre rows bright, edge rows dark.
        let r = scanline_rows(240, 960);
        assert!(r[1] > 0.85 && r[0] < 0.55, "{:?}", &r[..4]);
        // Uneven 3.125x: the light per console line is the same everywhere.
        let (lines, height) = (240, 750);
        let r = scanline_rows(lines, height);
        let per_line = height as f32 / lines as f32;
        let light: Vec<f32> = (0..lines)
            .map(|l| {
                (0..height as usize)
                    .map(|y| {
                        let (a, b) = (y as f32 / per_line, (y + 1) as f32 / per_line);
                        let overlap = (b.min(l as f32 + 1.0) - a.max(l as f32)).max(0.0);
                        r[y] * overlap / (b - a)
                    })
                    .sum()
            })
            .collect();
        let (min, max) = light
            .iter()
            .fold((f32::MAX, 0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        assert!(max - min < 0.03 * max, "light per line varies {min}..{max}");
    }
}
