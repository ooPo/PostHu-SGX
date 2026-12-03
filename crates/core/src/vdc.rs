//! HuC6270 video display controller.
//!
//! The VDC owns 64 KiB of VRAM (32K 16-bit words), draws one background layer
//! from a tile map and up to 64 sprites, and raises interrupts for vertical
//! blank, a programmable raster line, sprite events and DMA completion.
//!
//! It outputs 9-bit palette indices (0-255 background, 256-511 sprites); the
//! VCE turns those into colours.
//!
//! Timing is modelled per scanline: [`Vdc::begin_frame`] latches the vertical
//! display window, [`Vdc::begin_line`] advances counters and raises interrupts,
//! and [`Vdc::render_line`] draws the line using the registers at that moment.

/// Status register bits.
pub mod status {
    /// Sprite 0 collided with another sprite.
    pub const CR: u8 = 0x01;
    /// Too many sprites on a line.
    pub const OR: u8 = 0x02;
    /// Raster counter matched RCR.
    pub const RR: u8 = 0x04;
    /// SATB DMA finished.
    pub const DS: u8 = 0x08;
    /// VRAM-to-VRAM DMA finished.
    pub const DV: u8 = 0x10;
    /// Vertical blank started.
    pub const VD: u8 = 0x20;
}

// Register numbers (selected by writing the address register at port 0).
const MAWR: usize = 0x00;
const MARR: usize = 0x01;
const VWR: usize = 0x02;
const CR: usize = 0x05;
const RCR: usize = 0x06;
const BXR: usize = 0x07;
const BYR: usize = 0x08;
const MWR: usize = 0x09;
const HSR: usize = 0x0A;
const HDR: usize = 0x0B;
const VPR: usize = 0x0C;
const VDW: usize = 0x0D;
const DCR: usize = 0x0F;
const SOUR: usize = 0x10;
const DESR: usize = 0x11;
const LENR: usize = 0x12;
const SATB: usize = 0x13;

// Control register (CR) bits.
const CR_COLLISION_IRQ: u16 = 0x0001;
const CR_OVERFLOW_IRQ: u16 = 0x0002;
const CR_RASTER_IRQ: u16 = 0x0004;
const CR_VBLANK_IRQ: u16 = 0x0008;
const CR_SPRITES: u16 = 0x0040;
const CR_BACKGROUND: u16 = 0x0080;

// DMA control register (DCR) bits.
const DCR_SATB_IRQ: u16 = 0x0001;
const DCR_VRAM_IRQ: u16 = 0x0002;
const DCR_SRC_DEC: u16 = 0x0004;
const DCR_DST_DEC: u16 = 0x0008;
const DCR_SATB_AUTO: u16 = 0x0010;

/// Words of VRAM fitted to the PC Engine. The VDC can address 64K words;
/// the upper half is absent (writes are ignored, reads return 0).
const VRAM_WORDS: usize = 0x8000;
/// Sprites per line, counted in 16-pixel-wide cells.
const SPRITE_CELLS_PER_LINE: u32 = 16;
/// The raster counter reads 64 on the first displayed line; sprite Y uses the same origin.
const RASTER_FIRST_LINE: u16 = 64;
/// Sprite X coordinate of the left edge of the display.
const SPRITE_X_ORIGIN: i32 = 32;
/// Lines the SATB DMA takes: 256 words at one word per VDC slot during
/// blanking, roughly four lines.
const SATB_DMA_LINES: u32 = 4;
/// Lines per frame; the vertical window is clamped to fit.
const LINES_PER_FRAME: u32 = 263;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Vdc {
    #[serde(with = "crate::state_codec::words")]
    vram: Vec<u16>,
    /// Sprite attribute table: 64 sprites × 4 words, filled by SATB DMA.
    #[serde(with = "crate::state_codec::words")]
    sat: Vec<u16>,
    regs: [u16; 0x20],
    /// Address register: selects which register ports 2/3 access.
    ar: usize,
    status: u8,
    /// Status flags raised since [`Vdc::take_raised`] last collected them,
    /// for the frame log.
    #[serde(skip)]
    raised: u8,
    irq: bool,
    /// Prefetched word for VRAM reads through VRR.
    read_buffer: u16,
    satb_pending: bool,
    /// Lines until the running SATB DMA completes (0 = none running).
    satb_dma_lines_left: u32,

    // Per-frame and per-line state.
    display_start: u32,
    display_end: u32,
    raster: u16,
    /// Background row being drawn (before wrapping to the map height).
    bg_y: u16,
    in_display: bool,
    first_display_line: bool,
    /// The display just ended; vblank is raised at this line's display point.
    vblank_starting: bool,
    /// Burst mode: background and sprites were both off when the frame
    /// began, so the VDC shows no picture this frame and leaves VRAM to the
    /// CPU and DMA.
    burst: bool,
    /// A VRAM-to-VRAM DMA was started during the active display and waits
    /// for the vertical blank.
    vram_dma_pending: bool,
    /// MWR's VRAM and sprite access widths (bits 0-3), which take effect
    /// at the start of the vertical blank (HuC6270 manual).
    access_widths: u16,

    // Scratch buffers for one line.
    #[serde(skip)]
    sprite_line: Vec<SpritePixel>,
    #[serde(skip)]
    bg_line: Vec<u16>,
    #[serde(skip)]
    layer_line: Vec<Layers>,
    /// Draw every sprite on a line, past the hardware's 16 cells (a display
    /// setting: the overflow flag and interrupt still happen as usual).
    #[serde(skip)]
    unlimited_sprites: bool,
    /// [`Vdc::scan_sprites`] has raised this line's sprite flags.
    #[serde(skip)]
    sprite_flags_done: bool,
}

/// One pixel of a VDC's output, with its layers kept apart.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Layers {
    /// Background palette index (0-255), 0 if transparent.
    pub bg: u16,
    /// Sprite palette index (256-511), 0 if no sprite.
    pub sprite: u16,
    /// The sprite is drawn in front of the background (SPBG set).
    pub sprite_in_front: bool,
}

impl Layers {
    /// The palette index shown when this VDC is alone: a sprite in front,
    /// or over transparent background; else the background; else the
    /// backdrop (entry 0).
    pub fn resolve(&self) -> u16 {
        if self.sprite != 0 && (self.sprite_in_front || self.bg == 0) {
            self.sprite
        } else {
            self.bg
        }
    }
}

#[derive(Clone, Copy, Default)]
struct SpritePixel {
    /// 0 = transparent, else 256 + palette * 16 + colour.
    index: u16,
    in_front: bool,
    /// Pixel belongs to sprite 0 (for collision detection).
    sprite_zero: bool,
}

impl Default for Vdc {
    fn default() -> Self {
        Self::new()
    }
}

impl Vdc {
    /// Whether a loaded state's values are ones the VDC can hold.
    pub(crate) fn state_ok(&self) -> bool {
        self.vram.len() == VRAM_WORDS && self.sat.len() == 256 && self.ar < 0x20
    }

    pub fn new() -> Self {
        Self {
            vram: vec![0; VRAM_WORDS],
            sat: vec![0; 256],
            regs: [0; 0x20],
            ar: 0,
            status: 0,
            raised: 0,
            irq: false,
            read_buffer: 0,
            satb_pending: false,
            satb_dma_lines_left: 0,
            display_start: 0,
            display_end: 0,
            raster: 0,
            bg_y: 0,
            in_display: false,
            first_display_line: false,
            vblank_starting: false,
            burst: false,
            vram_dma_pending: false,
            access_widths: 0,
            sprite_line: Vec::new(),
            bg_line: Vec::new(),
            layer_line: Vec::new(),
            unlimited_sprites: false,
            sprite_flags_done: false,
        }
    }

    /// All 32 register slots (for debugging; unused slots read as written).
    pub fn registers(&self) -> &[u16; 0x20] {
        &self.regs
    }

    /// A VRAM word (0 for the absent upper half), for debug views.
    pub fn vram_word(&self, addr: u16) -> u16 {
        self.vram_read(addr)
    }

    /// Sprite attribute table entry `n` (0-63): Y, X, pattern, attributes.
    pub fn sat_entry(&self, n: usize) -> [u16; 4] {
        [
            self.sat[n * 4],
            self.sat[n * 4 + 1],
            self.sat[n * 4 + 2],
            self.sat[n * 4 + 3],
        ]
    }

    /// Background map size in tiles (width, height), from MWR.
    pub fn map_size(&self) -> (u16, u16) {
        let mwr = self.regs[MWR];
        let w = [32, 64, 128, 128][usize::from((mwr >> 4) & 3)];
        (w, if mwr & 0x40 != 0 { 64 } else { 32 })
    }

    /// Colour (0-15) of pixel (x, y) of 8x8 background tile `tile`.
    pub fn tile_pixel(&self, tile: u16, x: u16, y: u16) -> u16 {
        let base = (tile & 0x0FFF) * 16 + (y & 7);
        let (p01, p23) = (self.vram_read(base), self.vram_read(base + 8));
        let bit = 7 - (x & 7);
        ((p01 >> bit) & 1)
            | (((p01 >> (bit + 8)) & 1) << 1)
            | (((p23 >> bit) & 1) << 2)
            | (((p23 >> (bit + 8)) & 1) << 3)
    }

    /// Colour (0-15) of pixel (x, y) of 16x16 sprite pattern `pattern` (0-1023).
    pub fn sprite_pixel(&self, pattern: u16, x: u16, y: u16) -> u16 {
        let addr = (pattern & 0x3FF) * 64 + (y & 15);
        let bit = 15 - (x & 15);
        (0..4u16).fold(0, |c, plane| {
            c | (((self.vram_read(addr + plane * 16) >> bit) & 1) << plane)
        })
    }

    /// The vertical display window latched for this frame: first line and
    /// one past the last, counted from the start of vertical sync.
    pub fn display_window(&self) -> (u32, u32) {
        (self.display_start, self.display_end)
    }

    /// The VDC's interrupt output (IRQ1).
    pub fn irq(&self) -> bool {
        self.irq
    }

    /// The console has 32K words of VRAM; the upper half of the VDC's
    /// 64K-word space reads as 0 and ignores writes. pcetech says reads
    /// there mirror the lower half (sometimes corrupted), but Xevious -
    /// Fardraut Saga points its sprite table at $8000 to hide every sprite
    /// on its story screens, and mirroring shows the map there as sprites.
    fn vram_read(&self, addr: u16) -> u16 {
        self.vram.get(usize::from(addr)).copied().unwrap_or(0)
    }

    fn vram_write(&mut self, addr: u16, value: u16) {
        if let Some(word) = self.vram.get_mut(usize::from(addr)) {
            *word = value;
        }
    }

    fn increment(&self) -> u16 {
        [1, 32, 64, 128][usize::from((self.regs[CR] >> 11) & 3)]
    }

    /// Signals an event. Its status flag (and the interrupt) is only set
    /// when the matching enable bit is on; games rely on this, e.g. Son Son II
    /// tests RR first in its vblank handler with raster interrupts disabled.
    fn raise(&mut self, flag: u8, enabled: bool) {
        if enabled {
            self.status |= flag;
            self.raised |= flag;
            self.irq = true;
        }
    }

    /// The status flags raised since the last call (for the frame log).
    pub fn take_raised(&mut self) -> u8 {
        std::mem::take(&mut self.raised)
    }

    /// The register ports 2 and 3 access (selected through port 0).
    pub fn selected_register(&self) -> usize {
        self.ar
    }

    // --- CPU interface ----------------------------------------------------------

    /// Reads port 0-3 (the VDC decodes two address lines).
    pub fn read(&mut self, port: u8) -> u8 {
        match port & 3 {
            0 => {
                // Reading status acknowledges the interrupt.
                let value = self.status;
                self.status = 0;
                self.irq = false;
                value
            }
            1 => 0,
            2 => self.read_buffer as u8,
            _ => {
                let value = (self.read_buffer >> 8) as u8;
                if self.ar == VWR {
                    self.regs[MARR] = self.regs[MARR].wrapping_add(self.increment());
                    self.read_buffer = self.vram_read(self.regs[MARR]);
                }
                value
            }
        }
    }

    pub fn write(&mut self, port: u8, value: u8) {
        match port & 3 {
            0 => self.ar = usize::from(value & 0x1F),
            1 => {}
            2 => self.write_register(false, value),
            _ => self.write_register(true, value),
        }
    }

    /// Writes the low or high byte of the selected register.
    fn write_register(&mut self, high: bool, value: u8) {
        let reg = self.ar;
        let old = self.regs[reg];
        let new = if high {
            (old & 0x00FF) | (u16::from(value) << 8)
        } else {
            (old & 0xFF00) | u16::from(value)
        };
        self.regs[reg] = new;

        match reg {
            VWR if high => {
                let addr = self.regs[MAWR];
                self.vram_write(addr, new);
                self.regs[MAWR] = addr.wrapping_add(self.increment());
            }
            MARR => self.read_buffer = self.vram_read(new),
            // Rewriting the vertical scroll restarts the background row count.
            BYR => self.bg_y = new,
            LENR if high => {
                if self.in_display && !self.burst {
                    self.vram_dma_pending = true;
                } else {
                    self.vram_dma();
                }
            }
            SATB => self.satb_pending = true,
            _ => {}
        }
    }

    /// VRAM-to-VRAM DMA, triggered by writing the high byte of LENR. The
    /// HuC6270 manual allows it only in the vertical blank or burst mode, so
    /// one started during the active display waits for the blank. It then
    /// runs instantly: the manual says a transfer still running when the
    /// display starts is cancelled, but gives no transfer rate.
    fn vram_dma(&mut self) {
        let dcr = self.regs[DCR];
        let step = |dec: bool| if dec { 0xFFFFu16 } else { 1 };
        let (src_step, dst_step) = (step(dcr & DCR_SRC_DEC != 0), step(dcr & DCR_DST_DEC != 0));
        let count = u32::from(self.regs[LENR]) + 1;
        for _ in 0..count {
            let word = self.vram_read(self.regs[SOUR]);
            self.vram_write(self.regs[DESR], word);
            self.regs[SOUR] = self.regs[SOUR].wrapping_add(src_step);
            self.regs[DESR] = self.regs[DESR].wrapping_add(dst_step);
        }
        self.regs[LENR] = 0xFFFF;
        self.raise(status::DV, dcr & DCR_VRAM_IRQ != 0);
    }

    /// Copies the sprite table from VRAM. The copy is done at once, but
    /// completion (DS) is signalled [`SATB_DMA_LINES`] lines later, as the
    /// real transfer takes that long; games see it as a separate interrupt.
    fn satb_dma(&mut self) {
        let base = self.regs[SATB];
        for i in 0..self.sat.len() {
            self.sat[i] = self.vram_read(base.wrapping_add(i as u16));
        }
        self.satb_dma_lines_left = SATB_DMA_LINES;
    }

    // --- timing -----------------------------------------------------------------

    /// Latches the vertical display window at the start of a frame (line 0 is
    /// the start of vertical sync).
    pub fn begin_frame(&mut self) {
        self.burst = self.regs[CR] & (CR_BACKGROUND | CR_SPRITES) == 0;
        let vsw = u32::from(self.regs[VPR] & 0x1F);
        let vds = u32::from(self.regs[VPR] >> 8);
        let vdw = u32::from(self.regs[VDW] & 0x1FF);
        // Sync lasts VSW+1 lines and the start delay VDS+2 lines.
        let start = (vsw + 1 + vds + 2).min(LINES_PER_FRAME - 2);
        self.display_start = start;
        self.display_end = (start + vdw + 1).min(LINES_PER_FRAME - 1);
    }

    /// Advances to `line`: updates the raster and scroll counters and raises
    /// the raster and vertical-blank interrupts.
    pub fn begin_line(&mut self, line: u32) {
        self.sprite_flags_done = false;
        if line == self.display_start {
            self.in_display = true;
            self.first_display_line = true;
            self.raster = RASTER_FIRST_LINE;
        } else {
            self.raster = (self.raster + 1) & 0x3FF;
        }

        if self.satb_dma_lines_left > 0 {
            self.satb_dma_lines_left -= 1;
            if self.satb_dma_lines_left == 0 {
                self.raise(status::DS, self.regs[DCR] & DCR_SATB_IRQ != 0);
            }
        }

        if line == self.display_end {
            self.in_display = false;
            self.vblank_starting = true;
        }

        if self.raster == self.regs[RCR] & 0x3FF {
            self.raise(status::RR, self.regs[CR] & CR_RASTER_IRQ != 0);
        }
    }

    /// Called when the horizontal blank, as the registers set it, ends.
    /// Vertical blank is signalled here rather than at the raster compare
    /// point: a raster interrupt set for the line after the display must
    /// arrive separately from vblank (Hisou Kihei X-SERD tests RR first and
    /// would otherwise skip its vblank work).
    pub fn end_hblank(&mut self) {
        if std::mem::take(&mut self.vblank_starting) {
            self.raise(status::VD, self.regs[CR] & CR_VBLANK_IRQ != 0);
            self.access_widths = self.regs[MWR] & 0x0F;
            if std::mem::take(&mut self.vram_dma_pending) {
                self.vram_dma();
            }
            if self.satb_pending || self.regs[DCR] & DCR_SATB_AUTO != 0 {
                self.satb_pending = false;
                self.satb_dma();
            }
        }
    }

    /// Called when the line's registers are sampled for drawing (see
    /// `system::LINE_SAMPLE_DELAY`); ends the horizontal blank first if
    /// [`Vdc::end_hblank`] has not been called. The background row counter
    /// advances here, so a BYR write at any point before it shows as row
    /// BYR + 1.
    pub fn begin_display_period(&mut self) {
        self.end_hblank();
        if !self.in_display {
            return;
        }
        if self.first_display_line {
            self.first_display_line = false;
            self.bg_y = self.regs[BYR];
        } else {
            self.bg_y = self.bg_y.wrapping_add(1);
        }
    }

    /// Whether the current line is inside the vertical display window.
    pub fn in_display(&self) -> bool {
        self.in_display
    }

    /// Dots from the raster interrupt point (end of the previous line's
    /// display) to the first displayed dot: end period (HDE), sync (HSW) and
    /// start delay (HDS), each counted in 8-dot units plus one.
    pub fn hblank_dots(&self) -> u32 {
        let hsw = u32::from(self.regs[HSR] & 0x1F);
        let hds = u32::from((self.regs[HSR] >> 8) & 0x7F);
        let hde = u32::from((self.regs[HDR] >> 8) & 0x7F);
        (hde + 1 + hsw + 1 + hds + 1) * 8
    }

    /// The display start delay (HDS) in dots: 8-dot units plus one.
    /// On the PC Engine the VCE generates sync, so the picture's horizontal
    /// place is set by this alone; the sync width (HSW) does not move it.
    pub fn display_start_dots(&self) -> u32 {
        (u32::from((self.regs[HSR] >> 8) & 0x7F) + 1) * 8
    }

    /// Width of the active display in pixels.
    pub fn display_width(&self) -> usize {
        (usize::from(self.regs[HDR] & 0x7F) + 1) * 8
    }

    // --- rendering --------------------------------------------------------------

    /// Draws the current line's background and sprite layers separately,
    /// `display_width()` pixels. The SuperGrafx priority mixer needs them
    /// apart; [`Vdc::render_line`] combines them for a single VDC.
    pub fn render_layers(&mut self, out: &mut Vec<Layers>) {
        let width = self.display_width();
        out.clear();
        out.resize(width, Layers::default());
        if self.burst {
            return;
        }

        if self.regs[CR] & CR_BACKGROUND != 0 {
            let mut bg_line = self.bg_line_scratch(width);
            self.render_background(&mut bg_line);
            self.bg_line = bg_line;
            for (px, &bg) in out.iter_mut().zip(&self.bg_line) {
                // Colour 0 of every background palette is transparent.
                px.bg = if bg & 0x0F == 0 { 0 } else { bg };
            }
        }
        if self.regs[CR] & CR_SPRITES != 0 {
            let raise = !std::mem::take(&mut self.sprite_flags_done);
            self.render_sprites(width, raise);
            for (px, sp) in out.iter_mut().zip(&self.sprite_line) {
                px.sprite = sp.index;
                px.sprite_in_front = sp.in_front;
            }
        }
    }

    /// Draws every sprite on a line instead of stopping at 16 cells.
    pub fn set_unlimited_sprites(&mut self, unlimited: bool) {
        self.unlimited_sprites = unlimited;
    }

    pub fn unlimited_sprites(&self) -> bool {
        self.unlimited_sprites
    }

    /// Draws the current line as palette indices, `display_width()` pixels.
    pub fn render_line(&mut self, out: &mut Vec<u16>) {
        let mut layers = std::mem::take(&mut self.layer_line);
        self.render_layers(&mut layers);
        out.clear();
        if self.burst {
            // The VDC outputs colour 0 marked as a sprite pixel.
            out.resize(layers.len(), 0x100);
        } else {
            out.extend(layers.iter().map(Layers::resolve));
        }
        self.layer_line = layers;
    }

    fn bg_line_scratch(&mut self, width: usize) -> Vec<u16> {
        let mut line = std::mem::take(&mut self.bg_line);
        line.clear();
        line.resize(width, 0);
        line
    }

    fn render_background(&self, out: &mut [u16]) {
        let mwr = self.regs[MWR];
        let map_w: u16 = [32, 64, 128, 128][usize::from((mwr >> 4) & 3)];
        let map_h: u16 = if mwr & 0x40 != 0 { 64 } else { 32 };
        let y = self.bg_y % (map_h * 8);
        let (row, fine_y) = (y / 8, y % 8);
        let mut x = self.regs[BXR] % (map_w * 8);

        // A tile at a time: its map entry and pattern words are read once
        // for up to 8 pixels. The map is a whole number of tiles wide, so
        // wrapping around it only happens at a tile's edge.
        let mut rest = out;
        while !rest.is_empty() {
            let entry = self.vram_read(row * map_w + x / 8);
            let tile = (entry & 0x0FFF) * 16 + fine_y;
            let (p01, p23) = (self.vram_read(tile), self.vram_read(tile + 8));
            let palette = (entry >> 12) << 4;
            let first = x % 8;
            let count = usize::from(8 - first).min(rest.len());
            let (pixels, after) = rest.split_at_mut(count);
            for (px, column) in pixels.iter_mut().zip(first..) {
                let bit = 7 - column;
                let colour = ((p01 >> bit) & 1)
                    | (((p01 >> (bit + 8)) & 1) << 1)
                    | (((p23 >> bit) & 1) << 2)
                    | (((p23 >> (bit + 8)) & 1) << 3);
                *px = palette | colour;
            }
            rest = after;
            x = (x + count as u16) % (map_w * 8);
        }
    }

    /// Finds the current line's sprites at the end of the horizontal blank
    /// and raises the overflow and sprite 0 collision flags then, as the
    /// hardware scans the sprite table during the blank; the line itself is
    /// drawn later (see `system::LINE_SAMPLE_DELAY`).
    pub fn scan_sprites(&mut self) {
        // Flags are only set while their interrupt is enabled, so without
        // either interrupt there is nothing to raise early.
        let irqs = CR_OVERFLOW_IRQ | CR_COLLISION_IRQ;
        if self.in_display
            && !self.burst
            && self.regs[CR] & CR_SPRITES != 0
            && self.regs[CR] & irqs != 0
        {
            self.render_sprites(self.display_width(), true);
            self.sprite_flags_done = true;
        }
    }

    /// How many sprite table entries the VDC can search for a line, and how
    /// many 16-pixel sprite cells it can fetch, from the HuC6270 manual's
    /// table (restrictions on sprite display). The search runs two entries
    /// per 8-dot character of the display, so all 64 only when the display
    /// is at least 32 characters wide; the fetch happens in the horizontal
    /// blank, whose length in characters is HDE + HSW + HDS + 3, and depends
    /// on the sprite access width (MWR bits 2-3). Both are capped at 16 cells
    /// as before.
    fn sprite_limits(&self) -> (usize, u32) {
        let hsw = u32::from(self.regs[HSR] & 0x1F);
        let hds = u32::from((self.regs[HSR] >> 8) & 0x7F);
        let hde = u32::from((self.regs[HDR] >> 8) & 0x7F);
        let blank = (hde + hsw + hds + 3).saturating_sub(2);
        let width = u32::from(self.regs[HDR] & 0x7F) + 1;
        let sm = (self.access_widths >> 2) & 3;
        let wide_access = sm >= 2;
        let search = match width {
            32.. => 64,
            _ if wide_access => 2 * width,
            _ => 2 * width + 1,
        };
        let fetch = match sm {
            0 | 1 => 2 * blank,
            2 => blank,
            _ => blank / 2,
        };
        (search as usize, fetch.min(SPRITE_CELLS_PER_LINE))
    }

    /// Draws the line's sprites into `sprite_line`, raising the overflow and
    /// collision flags if `raise`.
    fn render_sprites(&mut self, width: usize, raise: bool) {
        self.sprite_line.clear();
        self.sprite_line.resize(width, SpritePixel::default());
        let mut cells = 0;
        let (search, fetch) = self.sprite_limits();
        // Sprite access width 1 (MWR bits 2-3 = 01) fetches two of the four
        // planes, chosen by bit 0 of the pattern word: 4-colour sprites.
        let two_planes = (self.access_widths >> 2) & 3 == 1;

        for n in 0..64 {
            if n >= search && !self.unlimited_sprites {
                break;
            }
            let entry: [u16; 4] = self.sat[n * 4..n * 4 + 4].try_into().unwrap();
            let attr = entry[3];
            let height: u16 = [16, 32, 64, 64][usize::from((attr >> 12) & 3)];
            let top = entry[0] & 0x3FF;
            let row = self.raster.wrapping_sub(top) & 0x3FF;
            if row >= height {
                continue;
            }
            let cells_wide: u16 = if attr & 0x0100 != 0 { 2 } else { 1 };
            let before = cells;
            cells += u32::from(cells_wide);
            let mut cells_drawn = cells_wide;
            if cells > fetch {
                if raise && before <= fetch {
                    self.raise(status::OR, self.regs[CR] & CR_OVERFLOW_IRQ != 0);
                }
                if !self.unlimited_sprites {
                    if before >= fetch {
                        break;
                    }
                    // A 32-wide sprite with one cell left keeps its left half.
                    cells_drawn = (fetch - before) as u16;
                }
            }

            let flip_x = attr & 0x0800 != 0;
            let flip_y = attr & 0x8000 != 0;
            let row = if flip_y { height - 1 - row } else { row };
            // Wider/taller sprites ignore the low pattern bits they replace.
            let mut pattern = (entry[2] >> 1) & 0x3FF;
            if cells_wide == 2 {
                pattern &= !1;
            }
            pattern &= match height {
                16 => !0,
                32 => !2,
                _ => !6,
            };
            let palette = 0x100 | ((attr & 0x0F) << 4);
            let in_front = attr & 0x0080 != 0;
            let left = i32::from(entry[1] & 0x3FF) - SPRITE_X_ORIGIN;

            for cell in 0..cells_drawn {
                let cell_x = if flip_x { cells_wide - 1 - cell } else { cell };
                let addr = (pattern + cell_x + (row / 16) * 2) * 64 + row % 16;
                let planes = if two_planes {
                    let base = if entry[2] & 1 != 0 { addr + 32 } else { addr };
                    [self.vram_read(base), self.vram_read(base + 16), 0, 0]
                } else {
                    [0, 16, 32, 48].map(|p| self.vram_read(addr + p))
                };
                for px in 0..16u16 {
                    let x = left + i32::from(cell * 16 + px);
                    let Ok(x) = usize::try_from(x) else { continue };
                    if x >= width {
                        break;
                    }
                    let bit = if flip_x { px } else { 15 - px };
                    let colour = planes
                        .iter()
                        .enumerate()
                        .fold(0, |c, (i, plane)| c | (((plane >> bit) & 1) << i));
                    if colour == 0 {
                        continue;
                    }
                    let slot = &mut self.sprite_line[x];
                    if slot.index != 0 {
                        // A lower-numbered sprite already owns this pixel.
                        if raise && slot.sprite_zero {
                            self.raise(status::CR, self.regs[CR] & CR_COLLISION_IRQ != 0);
                        }
                        continue;
                    }
                    *slot = SpritePixel {
                        index: palette | colour,
                        in_front,
                        sprite_zero: n == 0,
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_reg(vdc: &mut Vdc, reg: u8, value: u16) {
        vdc.write(0, reg);
        vdc.write(2, value as u8);
        vdc.write(3, (value >> 8) as u8);
    }

    fn write_vram(vdc: &mut Vdc, addr: u16, words: &[u16]) {
        set_reg(vdc, MAWR as u8, addr);
        vdc.write(0, VWR as u8);
        for &w in words {
            vdc.write(2, w as u8);
            vdc.write(3, (w >> 8) as u8);
        }
    }

    /// A VDC with a 256-wide display and the usual horizontal blank,
    /// background and sprites on, first line ready.
    fn display() -> Vdc {
        let mut vdc = Vdc::new();
        set_reg(&mut vdc, HSR as u8, 0x0202);
        set_reg(&mut vdc, HDR as u8, 0x041F);
        set_reg(&mut vdc, VPR as u8, 0x0F02);
        set_reg(&mut vdc, VDW as u8, 0x00EF);
        set_reg(&mut vdc, CR as u8, CR_BACKGROUND | CR_SPRITES);
        vdc
    }

    /// A whole line: its start (raster compare) and its display point.
    fn step_line(vdc: &mut Vdc, line: u32) {
        vdc.begin_line(line);
        vdc.begin_display_period();
    }

    fn start_display(vdc: &mut Vdc) {
        vdc.begin_frame();
        for line in 0..=vdc.display_start {
            vdc.begin_line(line);
            vdc.begin_display_period();
        }
    }

    #[test]
    fn vram_write_and_read_with_increment() {
        let mut vdc = Vdc::new();
        set_reg(&mut vdc, CR as u8, 1 << 11); // increment 32
        write_vram(&mut vdc, 0x100, &[0x1234, 0x5678]);
        assert_eq!(vdc.vram[0x100], 0x1234);
        assert_eq!(vdc.vram[0x120], 0x5678);

        set_reg(&mut vdc, MARR as u8, 0x100);
        vdc.write(0, VWR as u8);
        assert_eq!((vdc.read(2), vdc.read(3)), (0x34, 0x12));
        assert_eq!((vdc.read(2), vdc.read(3)), (0x78, 0x56));
    }

    #[test]
    fn upper_vram_is_absent() {
        let mut vdc = Vdc::new();
        write_vram(&mut vdc, 0x8000, &[0xFFFF]);
        assert_eq!(vdc.vram_read(0x8000), 0);
    }

    #[test]
    fn display_window_from_registers() {
        let mut vdc = display();
        vdc.begin_frame();
        assert_eq!(vdc.display_start, 20);
        assert_eq!(vdc.display_end, 260);
        assert_eq!(vdc.display_width(), 256);
    }

    #[test]
    fn hblank_from_horizontal_registers() {
        let mut vdc = display();
        set_reg(&mut vdc, HSR as u8, 0x0202);
        set_reg(&mut vdc, HDR as u8, 0x041F);
        assert_eq!(vdc.hblank_dots(), (5 + 3 + 3) * 8);
        // Only HDS places the picture; HSW does not move it.
        assert_eq!(vdc.display_start_dots(), 3 * 8);
        set_reg(&mut vdc, HSR as u8, 0x0210);
        assert_eq!(vdc.display_start_dots(), 3 * 8);
    }

    #[test]
    fn vblank_interrupt_and_status_read_acknowledges() {
        let mut vdc = display();
        set_reg(&mut vdc, CR as u8, CR_VBLANK_IRQ);
        vdc.begin_frame();
        for line in 0..vdc.display_end {
            step_line(&mut vdc, line);
            assert!(!vdc.irq());
        }
        let end = vdc.display_end;
        step_line(&mut vdc, end);
        assert!(vdc.irq());
        assert_eq!(vdc.read(0) & status::VD, status::VD);
        assert!(!vdc.irq());
        assert_eq!(vdc.read(0), 0);
    }

    #[test]
    fn disabled_events_leave_status_clear() {
        let mut vdc = display();
        set_reg(&mut vdc, CR as u8, CR_VBLANK_IRQ);
        set_reg(&mut vdc, RCR as u8, 64 + 10);
        vdc.begin_frame();
        for line in 0..vdc.display_end {
            step_line(&mut vdc, line);
        }
        assert_eq!(vdc.read(0), 0, "raster match with RC off sets nothing");
        let end = vdc.display_end;
        step_line(&mut vdc, end);
        assert_eq!(vdc.read(0), status::VD);
    }

    #[test]
    fn vblank_follows_a_raster_interrupt_on_the_same_line() {
        let mut vdc = display();
        set_reg(&mut vdc, CR as u8, CR_VBLANK_IRQ | CR_RASTER_IRQ);
        vdc.begin_frame();
        // RCR for the first line after the display.
        let after_display = 64 + (vdc.display_end - vdc.display_start) as u16;
        set_reg(&mut vdc, RCR as u8, after_display);
        for line in 0..vdc.display_end {
            step_line(&mut vdc, line);
            vdc.read(0);
        }
        vdc.begin_line(vdc.display_end);
        assert_eq!(vdc.read(0), status::RR, "raster interrupt first, alone");
        vdc.begin_display_period();
        assert_eq!(vdc.read(0), status::VD, "then vblank");
    }

    #[test]
    fn raster_interrupt_on_matching_line() {
        let mut vdc = display();
        set_reg(&mut vdc, CR as u8, CR_RASTER_IRQ);
        set_reg(&mut vdc, RCR as u8, 64 + 10);
        vdc.begin_frame();
        let start = vdc.display_start;
        for line in 0..start + 10 {
            vdc.begin_line(line);
            assert!(!vdc.irq(), "line {line}");
        }
        vdc.begin_line(start + 10);
        assert!(vdc.irq());
        assert_eq!(vdc.read(0), status::RR);
    }

    #[test]
    fn background_tile_and_scroll() {
        let mut vdc = display();
        // Tile 0x100: every pixel colour 5 (planes 0 and 2 set).
        let tile = 0x100u16;
        write_vram(&mut vdc, tile * 16, &[0x00FF; 16]);
        // Map entry (1,0) uses tile 0x100 with palette 3.
        write_vram(&mut vdc, 1, &[(3 << 12) | tile]);
        start_display(&mut vdc);

        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert_eq!(line[7], 0, "map entry 0 is tile 0, all transparent");
        assert_eq!(line[8], 0x35);
        assert_eq!(line[15], 0x35);
        assert_eq!(line[16], 0);

        set_reg(&mut vdc, BXR as u8, 8);
        vdc.render_line(&mut line);
        assert_eq!(line[0], 0x35);
    }

    #[test]
    fn background_scrolls_within_tiles_and_wraps_around_the_map() {
        let mut vdc = display();
        // Tile 0x100's first row: column c has colour c + 1, all four
        // planes in use.
        let tile = 0x100u16;
        let (mut p01, mut p23) = (0u16, 0u16);
        for column in 0..8 {
            let (colour, bit) = (column + 1, 7 - column);
            p01 |= (colour & 1) << bit | ((colour >> 1) & 1) << (bit + 8);
            p23 |= ((colour >> 2) & 1) << bit | ((colour >> 3) & 1) << (bit + 8);
        }
        write_vram(&mut vdc, tile * 16, &[p01]);
        write_vram(&mut vdc, tile * 16 + 8, &[p23]);
        // The last two entries of the 32-wide map's first row, palettes 1
        // and 2; the rest of the row is transparent tile 0.
        write_vram(&mut vdc, 30, &[(1 << 12) | tile, (2 << 12) | tile]);
        // Start 3 pixels into entry 31, so the line wraps to entry 0 after
        // 5 pixels and ends 3 pixels into entry 31 again.
        set_reg(&mut vdc, BXR as u8, 31 * 8 + 3);
        start_display(&mut vdc);

        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert_eq!(line.len(), 256);
        assert_eq!(line[..5], [0x24, 0x25, 0x26, 0x27, 0x28]);
        assert!(line[5..245].iter().all(|&px| px == 0));
        assert_eq!(
            line[245..253],
            [0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18]
        );
        assert_eq!(line[253..], [0x21, 0x22, 0x23]);
    }

    #[test]
    fn byr_write_restarts_row_count() {
        let mut vdc = display();
        set_reg(&mut vdc, BYR as u8, 40);
        start_display(&mut vdc);
        assert_eq!(vdc.bg_y, 40, "the first displayed line shows BYR");

        // A write during the next line's horizontal blank (after its raster
        // interrupt, before its display) already affects that line.
        vdc.begin_line(vdc.display_start + 1);
        set_reg(&mut vdc, BYR as u8, 100);
        vdc.begin_display_period();
        assert_eq!(vdc.bg_y, 101, "the line after a BYR write shows BYR + 1");

        // A write during a line's display affects the following line.
        set_reg(&mut vdc, BYR as u8, 200);
        vdc.begin_line(vdc.display_start + 2);
        vdc.begin_display_period();
        assert_eq!(vdc.bg_y, 201);
    }

    fn put_sprite(vdc: &mut Vdc, n: usize, y: u16, x: u16, pattern: u16, attr: u16) {
        vdc.sat[n * 4..n * 4 + 4].copy_from_slice(&[y, x, pattern << 1, attr]);
    }

    #[test]
    fn sprite_draws_and_respects_priority() {
        let mut vdc = display();
        // Pattern 0x100 (VRAM $4000): plane 0 all set -> colour 1 everywhere.
        write_vram(&mut vdc, 0x100 * 64, &[0xFFFF; 16]);
        // Tile 0x100 is opaque (colour 1), tile 0x180 is empty. Map row 0:
        // opaque at columns 0 and 2 (x 0-7 and 16-23), empty elsewhere.
        write_vram(&mut vdc, 0x100 * 16, &[0x00FF; 8]);
        let mut row = [0x0180u16; 32];
        row[0] = 0x0100;
        row[2] = 0x0100;
        write_vram(&mut vdc, 0, &row);
        // Sprite 0: x 0-15, behind the background, palette 2.
        // Sprite 1: x 8-23, in front, palette 3.
        put_sprite(&mut vdc, 0, 64, 32, 0x100, 0x0002);
        put_sprite(&mut vdc, 1, 64, 40, 0x100, 0x0083);
        set_reg(
            &mut vdc,
            CR as u8,
            CR_BACKGROUND | CR_SPRITES | CR_COLLISION_IRQ,
        );
        start_display(&mut vdc);

        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert_eq!(line[0], 0x001, "background wins over a behind sprite");
        assert_eq!(
            line[10], 0x121,
            "lower sprite number wins where sprites overlap"
        );
        assert_eq!(line[18], 0x131, "front sprite wins over background");
        assert_eq!(line[30], 0x000, "backdrop where nothing is drawn");
        assert_eq!(vdc.status & status::CR, status::CR, "sprite 0 collided");
    }

    #[test]
    fn sprite_line_limit() {
        let mut vdc = display();
        write_vram(&mut vdc, 0x100 * 64, &[0xFFFF; 16]);
        for n in 0..17 {
            put_sprite(&mut vdc, n, 64, 32 + 16 * n as u16, 0x100, 0);
        }
        set_reg(&mut vdc, CR as u8, CR_SPRITES | CR_OVERFLOW_IRQ);
        start_display(&mut vdc);
        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert_ne!(line[255], 0, "16th sprite drawn");
        assert_eq!(vdc.status & status::OR, status::OR);

        // Sixteen sprites stacked at the left and a 17th at x = 100: drawn
        // only without the limit, and the overflow is reported either way.
        for unlimited in [false, true] {
            let mut vdc = display();
            vdc.set_unlimited_sprites(unlimited);
            write_vram(&mut vdc, 0x100 * 64, &[0xFFFF; 16]);
            for n in 0..16 {
                put_sprite(&mut vdc, n, 64, 32, 0x100, 0);
            }
            put_sprite(&mut vdc, 16, 64, 132, 0x100, 0);
            set_reg(&mut vdc, CR as u8, CR_SPRITES | CR_OVERFLOW_IRQ);
            start_display(&mut vdc);
            vdc.render_line(&mut line);
            assert_eq!(
                line[108] != 0,
                unlimited,
                "17th sprite, unlimited {unlimited}"
            );
            assert_eq!(vdc.status & status::OR, status::OR);
            assert!(vdc.irq());
        }
    }

    #[test]
    fn sprite_flags_raised_by_the_scan_not_again_when_drawn() {
        let mut vdc = display();
        write_vram(&mut vdc, 0x100 * 64, &[0xFFFF; 16]);
        for n in 0..17 {
            put_sprite(&mut vdc, n, 64, 32 + 16 * n as u16, 0x100, 0);
        }
        set_reg(&mut vdc, CR as u8, CR_SPRITES | CR_OVERFLOW_IRQ);
        start_display(&mut vdc);
        vdc.scan_sprites();
        assert_eq!(vdc.status & status::OR, status::OR, "raised by the scan");
        vdc.read(0); // reading the status clears it
        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert_eq!(vdc.status & status::OR, 0, "not raised again when drawn");
        assert_ne!(line[255], 0, "but the sprites are drawn");

        // Without a scan (as in the debugger), drawing raises the flags.
        vdc.begin_line(vdc.display_start + 1);
        vdc.begin_display_period();
        vdc.render_line(&mut line);
        assert_eq!(vdc.status & status::OR, status::OR);
    }

    #[test]
    fn sprite_limits_follow_the_horizontal_timing() {
        let mut vdc = display();
        assert_eq!(
            vdc.sprite_limits(),
            (64, 16),
            "HDE 4 + HSW 2 + HDS 2 + 3 = 11"
        );
        set_reg(&mut vdc, HSR as u8, 0x0101);
        set_reg(&mut vdc, HDR as u8, 0x021F);
        assert_eq!(
            vdc.sprite_limits(),
            (64, 10),
            "blank 2 + 1 + 1 + 3 = 7: 2 × 5"
        );
        set_reg(&mut vdc, MWR as u8, 0x08);
        vdc.access_widths = vdc.regs[MWR] & 0x0F;
        assert_eq!(vdc.sprite_limits(), (64, 5), "SM 2: 7 - 2");
        set_reg(&mut vdc, MWR as u8, 0x0C);
        vdc.access_widths = vdc.regs[MWR] & 0x0F;
        assert_eq!(vdc.sprite_limits(), (64, 2), "SM 3: (7 - 2) / 2");
        set_reg(&mut vdc, MWR as u8, 0x00);
        vdc.access_widths = vdc.regs[MWR] & 0x0F;
        set_reg(&mut vdc, HSR as u8, 0x0202);
        set_reg(&mut vdc, HDR as u8, 0x041B);
        assert_eq!(
            vdc.sprite_limits(),
            (57, 16),
            "28 characters wide: 2 × 28 + 1"
        );

        // With 10 cells, a 32-wide sprite starting at the 10th shows only
        // its left half and raises the overflow.
        let mut vdc = display();
        set_reg(&mut vdc, HSR as u8, 0x0101);
        set_reg(&mut vdc, HDR as u8, 0x021F);
        write_vram(&mut vdc, 0x100 * 64, &[0xFFFF; 128]);
        for n in 0..9 {
            put_sprite(&mut vdc, n, 64, 32, 0x100, 0);
        }
        put_sprite(&mut vdc, 9, 64, 132, 0x100, 0x0100);
        set_reg(&mut vdc, CR as u8, CR_SPRITES | CR_OVERFLOW_IRQ);
        start_display(&mut vdc);
        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert_ne!(line[100], 0, "left half");
        assert_eq!(line[116], 0, "right half dropped");
        assert_eq!(vdc.status & status::OR, status::OR);
    }

    #[test]
    fn two_plane_sprites_from_the_next_vertical_blank() {
        let mut vdc = display();
        // Pattern 0x100: planes 0-3 hold bits 0, 1, 2, 3 of colour 0xF.
        write_vram(&mut vdc, 0x100 * 64, &[0xFFFF; 64]);
        put_sprite(&mut vdc, 0, 64, 32, 0x100, 0);
        start_display(&mut vdc);
        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert_eq!(line[0], 0x10F, "four planes");

        // SM = 1: two planes only, and only after the next vertical blank.
        set_reg(&mut vdc, MWR as u8, 0x04);
        vdc.render_line(&mut line);
        assert_eq!(line[0], 0x10F, "not yet");
        for line in vdc.display_start + 1..=vdc.display_end {
            step_line(&mut vdc, line);
        }
        start_display(&mut vdc);
        vdc.render_line(&mut line);
        assert_eq!(line[0], 0x103, "planes 0-1");
        write_vram(&mut vdc, 0x100 * 64 + 32, &[0; 16]);
        vdc.sat[2] |= 1;
        vdc.render_line(&mut line);
        assert_eq!(line[0], 0x102, "pattern bit 0 selects planes 2-3");
    }

    #[test]
    fn burst_mode_when_the_frame_starts_blank() {
        let mut vdc = display();
        write_vram(&mut vdc, 0x100 * 64, &[0xFFFF; 16]);
        put_sprite(&mut vdc, 0, 64, 32, 0x100, 0);
        set_reg(&mut vdc, CR as u8, 0);
        vdc.begin_frame();
        // Turning the layers on mid-frame shows nothing until the next frame.
        set_reg(&mut vdc, CR as u8, CR_SPRITES);
        for line in 0..=vdc.display_start {
            step_line(&mut vdc, line);
        }
        let mut line = Vec::new();
        vdc.render_line(&mut line);
        assert!(line.iter().all(|&p| p == 0x100), "sprite colour 0");
        start_display(&mut vdc);
        vdc.render_line(&mut line);
        assert_eq!(line[0], 0x101, "the sprite next frame");

        // Turning them off mid-frame blanks to background colour 0.
        set_reg(&mut vdc, CR as u8, 0);
        vdc.render_line(&mut line);
        assert!(line.iter().all(|&p| p == 0));
    }

    #[test]
    fn vram_dma_waits_for_the_vertical_blank() {
        let mut vdc = display();
        write_vram(&mut vdc, 0x1000, &[7]);
        start_display(&mut vdc);
        set_reg(&mut vdc, SOUR as u8, 0x1000);
        set_reg(&mut vdc, DESR as u8, 0x2000);
        set_reg(&mut vdc, LENR as u8, 0);
        assert_eq!(vdc.vram[0x2000], 0, "not during the display");
        for line in vdc.display_start + 1..=vdc.display_end {
            step_line(&mut vdc, line);
        }
        assert_eq!(vdc.vram[0x2000], 7, "at the vertical blank");
    }

    #[test]
    fn vram_dma_and_satb_dma() {
        let mut vdc = display();
        write_vram(&mut vdc, 0x1000, &[1, 2, 3]);
        set_reg(&mut vdc, DCR as u8, DCR_VRAM_IRQ);
        set_reg(&mut vdc, SOUR as u8, 0x1000);
        set_reg(&mut vdc, DESR as u8, 0x2000);
        set_reg(&mut vdc, LENR as u8, 2);
        assert_eq!(&vdc.vram[0x2000..0x2003], &[1, 2, 3]);
        assert!(vdc.irq());
        assert_eq!(vdc.read(0), status::DV);

        set_reg(&mut vdc, DCR as u8, DCR_SATB_IRQ);
        set_reg(&mut vdc, SATB as u8, 0x1000);
        vdc.begin_frame();
        for line in 0..=vdc.display_end {
            step_line(&mut vdc, line);
        }
        assert_eq!(&vdc.sat[0..3], &[1, 2, 3]);
        assert_eq!(vdc.status & status::DS, 0, "DMA still running");
        for line in vdc.display_end + 1..=vdc.display_end + SATB_DMA_LINES {
            step_line(&mut vdc, line);
        }
        assert_eq!(vdc.status & status::DS, status::DS);
    }
}
