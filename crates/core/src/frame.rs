//! The picture produced by one emulated frame.

/// A frame of video as 0x00RRGGBB pixels, row-major.
///
/// The visible width depends on the VCE pixel clock (roughly 256, 341 or 512
/// pixels), so the dimensions can change between frames.
/// In save states only the dimensions are kept; every frame is redrawn
/// completely, so the pixels follow on the next frame.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Frame {
    width: usize,
    height: usize,
    #[serde(skip)]
    pixels: Vec<u32>,
}

impl Default for Frame {
    fn default() -> Self {
        Self::new(256, 240)
    }
}

impl Frame {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height],
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.pixels
    }

    /// Changes the dimensions, keeping the allocation where possible.
    pub fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.pixels.resize(width * height, 0);
    }

    /// 64-bit FNV-1a hash of the dimensions and pixels, for golden-frame tests.
    pub fn hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let dims = [self.width as u32, self.height as u32];
        for word in dims.iter().chain(self.pixels.iter()) {
            for byte in word.to_le_bytes() {
                h ^= u64::from(byte);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        h
    }
}
