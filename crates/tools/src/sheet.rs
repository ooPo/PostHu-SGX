//! Contact sheets: many frames tiled into one image.

use posthu_core::Frame;

pub const CELL_W: usize = 256;
pub const CELL_H: usize = 240;
pub const COLUMNS: usize = 4;

/// Tiles `frames`, each scaled to 256x240, four per row. Returns the image
/// width, height and pixels.
pub fn tile(frames: &[&Frame]) -> (usize, usize, Vec<u32>) {
    tile_columns(frames, COLUMNS)
}

/// Tiles `frames`, each scaled to 256x240, `columns` per row.
pub fn tile_columns(frames: &[&Frame], columns: usize) -> (usize, usize, Vec<u32>) {
    let rows = frames.len().div_ceil(columns);
    let width = CELL_W * columns.min(frames.len()).max(1);
    let height = CELL_H * rows.max(1);
    let mut pixels = vec![0x20_2020u32; width * height];
    for (i, f) in frames.iter().enumerate() {
        let (ox, oy) = ((i % columns) * CELL_W, (i / columns) * CELL_H);
        for y in 0..CELL_H {
            for x in 0..CELL_W {
                let src =
                    f.pixels()[(y * f.height() / CELL_H) * f.width() + x * f.width() / CELL_W];
                pixels[(oy + y) * width + ox + x] = src;
            }
        }
    }
    (width, height, pixels)
}
