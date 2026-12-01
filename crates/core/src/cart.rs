//! HuCard / SuperGrafx card image loading.
//!
//! Card images are raw dumps of the ROM, optionally preceded by a 512-byte
//! header added by old copier devices. Nothing in the image says whether it
//! targets the SuperGrafx, so that is decided from the file extension.

use std::fmt;
use std::path::Path;

/// Size of one HuC6280 memory bank.
pub const BANK_SIZE: usize = 0x2000;
/// Size of the header some copier devices prepend to the dump.
pub const COPIER_HEADER_SIZE: usize = 512;
/// The largest plain HuCard is 2.5 MiB (Street Fighter II' with its mapper).
pub const MAX_ROM_SIZE: usize = 0x28_0000;

/// Which market the console is from, as reported by the I/O port. US games
/// refuse to run on a Japanese console and some Japanese games the reverse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Japan,
    /// TurboGrafx-16 (North America).
    Usa,
}

/// Which console a card image is meant for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// PC Engine / TurboGrafx-16: one VDC, 8 KiB work RAM.
    PcEngine,
    /// SuperGrafx: two VDCs, the VPC mixer and 32 KiB work RAM.
    SuperGrafx,
}

impl fmt::Display for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Model::PcEngine => "PC Engine",
            Model::SuperGrafx => "SuperGrafx",
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CartError {
    Empty,
    TooLarge(usize),
}

impl fmt::Display for CartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CartError::Empty => f.write_str("image contains no ROM data"),
            CartError::TooLarge(n) => {
                write!(
                    f,
                    "image is {n} bytes; the largest supported HuCard is {MAX_ROM_SIZE}"
                )
            }
        }
    }
}

impl std::error::Error for CartError {}

/// A loaded card image with any copier header removed.
#[derive(Clone)]
pub struct Cartridge {
    rom: Vec<u8>,
    model: Model,
    region: Region,
    had_copier_header: bool,
    /// ROM offset for each of the 128 card banks ($00-$7F).
    bank_map: [usize; 128],
}

impl fmt::Debug for Cartridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cartridge")
            .field("rom_len", &self.rom.len())
            .field("model", &self.model)
            .field("had_copier_header", &self.had_copier_header)
            .finish()
    }
}

impl Cartridge {
    /// Builds a cartridge from raw image bytes.
    pub fn from_bytes(mut bytes: Vec<u8>, model: Model) -> Result<Self, CartError> {
        // A dump is a whole number of banks; an extra 512 bytes is a copier header.
        let had_copier_header = bytes.len() % BANK_SIZE == COPIER_HEADER_SIZE;
        if had_copier_header {
            bytes.drain(..COPIER_HEADER_SIZE);
        }
        if bytes.is_empty() {
            return Err(CartError::Empty);
        }
        if bytes.len() > MAX_ROM_SIZE {
            return Err(CartError::TooLarge(bytes.len()));
        }
        let bank_map = bank_map(bytes.len().div_ceil(BANK_SIZE));
        Ok(Self {
            rom: bytes,
            model,
            region: Region::Japan,
            had_copier_header,
            bank_map,
        })
    }

    /// Picks the console model from a file name: `.sgx` means SuperGrafx.
    pub fn model_for_path(path: &Path) -> Model {
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("sgx") => Model::SuperGrafx,
            _ => Model::PcEngine,
        }
    }

    /// Guesses the region from a file name: a `(USA)` or `(U)` tag means a
    /// TurboGrafx-16 card, anything else a PC Engine card.
    pub fn region_for_path(path: &Path) -> Region {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_uppercase());
        match name {
            Some(n) if n.contains("(USA") || n.contains("(U)") => Region::Usa,
            _ => Region::Japan,
        }
    }

    /// Reads an image from disk, choosing the model from its extension and
    /// the region from its name.
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        let bytes = std::fs::read(path).map_err(LoadError::Io)?;
        let mut cart =
            Self::from_bytes(bytes, Self::model_for_path(path)).map_err(LoadError::Cart)?;
        cart.region = Self::region_for_path(path);
        Ok(cart)
    }

    pub fn region(&self) -> Region {
        self.region
    }

    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }

    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    pub fn model(&self) -> Model {
        self.model
    }

    pub fn had_copier_header(&self) -> bool {
        self.had_copier_header
    }

    /// Number of 8 KiB banks, rounding a partial final bank up.
    pub fn bank_count(&self) -> usize {
        self.rom.len().div_ceil(BANK_SIZE)
    }

    /// CRC-32 (IEEE) of the ROM data without header, as used by dump databases.
    pub fn crc32(&self) -> u32 {
        crc32(&self.rom)
    }

    /// Reads card bank `bank` ($00-$7F) at `offset` within the bank.
    #[inline]
    pub fn read(&self, bank: u8, offset: u16) -> u8 {
        let base = self.bank_map[usize::from(bank & 0x7F)];
        // A partial final bank reads as open bus.
        self.rom
            .get(base + usize::from(offset & 0x1FFF))
            .copied()
            .unwrap_or(0xFF)
    }
}

/// Maps the 128 card banks onto a ROM of `banks` banks.
///
/// - Power-of-two sizes mirror across the whole range.
/// - 384 KiB cards are a 256 KiB chip at $00-$3F and a 128 KiB chip at
///   $40-$7F, each mirrored within its half.
/// - Other sizes are linear; banks past the end mirror the part above the
///   largest power of two (e.g. 768 KiB: $60-$7F mirror $40-$5F).
/// - ROMs over 1 MiB show their first 1 MiB until a mapper is implemented.
fn bank_map(banks: usize) -> [usize; 128] {
    let mut map = [0; 128];
    for (b, entry) in map.iter_mut().enumerate() {
        let bank = if banks.is_power_of_two() || banks >= 128 {
            b % banks.min(128)
        } else if banks == 48 {
            if b < 64 { b % 32 } else { 32 + (b - 64) % 16 }
        } else if b < banks {
            b
        } else {
            let first = 1 << banks.ilog2();
            first + (b - first) % (banks - first)
        };
        *entry = bank * BANK_SIZE;
    }
    map
}

#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    Cart(CartError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "could not read file: {e}"),
            LoadError::Cart(e) => write!(f, "invalid card image: {e}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Bitwise CRC-32 (reflected polynomial 0xEDB88320). Only used at load time.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_copier_header() {
        let mut image = vec![0xAA; COPIER_HEADER_SIZE];
        image.extend(std::iter::repeat_n(0x55, BANK_SIZE * 2));
        let cart = Cartridge::from_bytes(image, Model::PcEngine).unwrap();
        assert!(cart.had_copier_header());
        assert_eq!(cart.rom().len(), BANK_SIZE * 2);
        assert!(cart.rom().iter().all(|&b| b == 0x55));
    }

    #[test]
    fn keeps_headerless_image() {
        let cart = Cartridge::from_bytes(vec![0; BANK_SIZE * 48], Model::PcEngine).unwrap();
        assert!(!cart.had_copier_header());
        assert_eq!(cart.bank_count(), 48);
    }

    #[test]
    fn rejects_empty_and_oversized() {
        assert_eq!(
            Cartridge::from_bytes(vec![], Model::PcEngine).unwrap_err(),
            CartError::Empty
        );
        assert_eq!(
            Cartridge::from_bytes(vec![0; COPIER_HEADER_SIZE], Model::PcEngine).unwrap_err(),
            CartError::Empty
        );
        let big = MAX_ROM_SIZE + BANK_SIZE;
        assert_eq!(
            Cartridge::from_bytes(vec![0; big], Model::PcEngine).unwrap_err(),
            CartError::TooLarge(big)
        );
    }

    #[test]
    fn model_from_extension() {
        assert_eq!(
            Cartridge::model_for_path(Path::new("a/Game.SGX")),
            Model::SuperGrafx
        );
        assert_eq!(
            Cartridge::model_for_path(Path::new("a/Game.pce")),
            Model::PcEngine
        );
        assert_eq!(
            Cartridge::model_for_path(Path::new("noext")),
            Model::PcEngine
        );
    }

    #[test]
    fn power_of_two_roms_mirror() {
        let mut rom = vec![0; BANK_SIZE * 32];
        rom[BANK_SIZE * 31] = 0xAB;
        let cart = Cartridge::from_bytes(rom, Model::PcEngine).unwrap();
        assert_eq!(cart.read(31, 0), 0xAB);
        assert_eq!(cart.read(63, 0), 0xAB);
        assert_eq!(cart.read(127, 0), 0xAB);
    }

    #[test]
    fn split_384k_layout() {
        // 48 banks, each filled with its own index.
        let rom: Vec<u8> = (0..48u8)
            .flat_map(|b| std::iter::repeat_n(b, BANK_SIZE))
            .collect();
        let cart = Cartridge::from_bytes(rom, Model::PcEngine).unwrap();
        assert_eq!(cart.read(0x00, 0), 0);
        assert_eq!(cart.read(0x1F, 0), 31);
        assert_eq!(cart.read(0x20, 0), 0, "first 256 KiB mirrored at $20-$3F");
        assert_eq!(cart.read(0x40, 0), 32, "last 128 KiB at $40");
        assert_eq!(cart.read(0x4F, 0), 47);
        assert_eq!(cart.read(0x50, 0), 32, "and mirrored");
        assert_eq!(cart.read(0x7F, 0x1FFF), 47);
    }

    #[test]
    fn odd_sizes_are_linear() {
        // 29 banks (232 KiB), each filled with its own index.
        let rom: Vec<u8> = (0..29u8)
            .flat_map(|b| std::iter::repeat_n(b, BANK_SIZE))
            .collect();
        let cart = Cartridge::from_bytes(rom, Model::PcEngine).unwrap();
        assert_eq!(cart.read(0x18, 0), 24);
        assert_eq!(cart.read(0x1C, 0), 28);
        assert_eq!(
            cart.read(0x1D, 0),
            16,
            "past the end mirrors the part above 128 KiB"
        );
    }

    #[test]
    fn region_from_name() {
        assert_eq!(
            Cartridge::region_for_path(Path::new("R-Type (USA).pce")),
            Region::Usa
        );
        assert_eq!(
            Cartridge::region_for_path(Path::new("Bonk (U).pce")),
            Region::Usa
        );
        assert_eq!(
            Cartridge::region_for_path(Path::new("R-Type (Japan).pce")),
            Region::Japan
        );
        assert_eq!(
            Cartridge::region_for_path(Path::new("demo.pce")),
            Region::Japan
        );
    }

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
