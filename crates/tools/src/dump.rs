//! Debug views of the video state: palette, VRAM as tiles and sprite
//! patterns, the background map and the sprite attribute table.

use posthu_core::System;
use posthu_core::png;
use posthu_core::vce::Vce;
use posthu_core::vdc::Vdc;
use std::fmt::Write as _;
use std::path::Path;

/// Greys for viewing graphics without their palette.
fn grey(colour: u16) -> u32 {
    let v = u32::from(colour) * 17;
    (v << 16) | (v << 8) | v
}

fn save(dir: &Path, name: &str, w: usize, h: usize, pixels: &[u32]) -> Result<(), String> {
    let path = dir.join(name);
    std::fs::write(&path, png::encode(w, h, pixels)).map_err(|e| format!("{}: {e}", path.display()))
}

/// 16 × 32 swatches of 12 px: rows 0-15 background palettes, 16-31 sprites.
fn palette(vce: &Vce) -> (usize, usize, Vec<u32>) {
    const S: usize = 12;
    let (w, h) = (16 * S, 32 * S);
    let mut px = vec![0; w * h];
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = (i % w / S, i / w / S);
        *p = vce.rgb((y * 16 + x) as u16);
    }
    (w, h, px)
}

/// All 2048 background tiles, 64 per row.
fn tiles(vdc: &Vdc) -> (usize, usize, Vec<u32>) {
    let (w, h) = (64 * 8, 32 * 8);
    let mut px = vec![0; w * h];
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let tile = (y / 8 * 64 + x / 8) as u16;
        *p = grey(vdc.tile_pixel(tile, x as u16, y as u16));
    }
    (w, h, px)
}

/// All 512 sprite patterns, 32 per row.
fn patterns(vdc: &Vdc) -> (usize, usize, Vec<u32>) {
    let (w, h) = (32 * 16, 16 * 16);
    let mut px = vec![0; w * h];
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let pattern = (y / 16 * 32 + x / 16) as u16;
        *p = grey(vdc.sprite_pixel(pattern, x as u16, y as u16));
    }
    (w, h, px)
}

/// The whole virtual background, in its palettes.
fn bg_map(vdc: &Vdc, vce: &Vce) -> (usize, usize, Vec<u32>) {
    let (mw, mh) = vdc.map_size();
    let (w, h) = (usize::from(mw) * 8, usize::from(mh) * 8);
    let mut px = vec![0; w * h];
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = ((i % w) as u16, (i / w) as u16);
        let entry = vdc.vram_word(y / 8 * mw + x / 8);
        let colour = vdc.tile_pixel(entry & 0x0FFF, x, y);
        *p = vce.rgb(if colour == 0 {
            0
        } else {
            ((entry >> 12) << 4) | colour
        });
    }
    (w, h, px)
}

fn sat_text(vdc: &Vdc) -> String {
    let mut out = String::from(" #    x    y  pattern  size   pal  front  flip\n");
    for n in 0..64 {
        let [y, x, pattern, attr] = vdc.sat_entry(n);
        let width = if attr & 0x0100 != 0 { 32 } else { 16 };
        let height = [16, 32, 64, 64][usize::from((attr >> 12) & 3)];
        let flip = match (attr & 0x0800 != 0, attr & 0x8000 != 0) {
            (false, false) => "-",
            (true, false) => "x",
            (false, true) => "y",
            (true, true) => "xy",
        };
        let _ = writeln!(
            out,
            "{n:>2}  {:>4} {:>4}  {:>5}    {width}x{height:<2}  {:>3}  {:>5}  {flip}",
            i32::from(x & 0x3FF) - 32,
            i32::from(y & 0x3FF) - 64,
            format!("${:03X}", (pattern >> 1) & 0x3FF),
            attr & 0x0F,
            if attr & 0x80 != 0 { "yes" } else { "no" },
        );
    }
    out
}

pub fn dump(system: &System, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let bus = system.bus();
    let (w, h, px) = palette(&bus.vce);
    save(dir, "palette.png", w, h, &px)?;
    let mut vdcs = vec![("vdc1", &bus.vdc)];
    if let Some(sgx) = &bus.sgx {
        vdcs.push(("vdc2", &sgx.vdc2));
    }
    // A PC Engine has one VDC; drop the prefix there.
    let single = vdcs.len() == 1;
    for (name, vdc) in vdcs {
        let prefix = if single {
            String::new()
        } else {
            format!("{name}_")
        };
        let (w, h, px) = tiles(vdc);
        save(dir, &format!("{prefix}bg_tiles.png"), w, h, &px)?;
        let (w, h, px) = patterns(vdc);
        save(dir, &format!("{prefix}sprite_patterns.png"), w, h, &px)?;
        let (w, h, px) = bg_map(vdc, &bus.vce);
        save(dir, &format!("{prefix}bg_map.png"), w, h, &px)?;
        let path = dir.join(format!("{prefix}sat.txt"));
        std::fs::write(&path, sat_text(vdc)).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if let Some(cd) = &bus.cd {
        for (name, data) in [
            ("adpcm_ram.bin", cd.adpcm.ram()),
            ("cd_ram.bin", &cd.ram[..]),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}
