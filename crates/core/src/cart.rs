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
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Region {
    Japan,
    /// TurboGrafx-16 (North America).
    Usa,
}

/// Which console a card image is meant for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Cartridge {
    /// Not part of save states; re-attached from the loaded card.
    #[serde(skip)]
    rom: Vec<u8>,
    /// CRC-32 of `rom`, worked out once: save states carry it, and run-ahead
    /// and rewind save and load a state every frame or two.
    #[serde(skip)]
    crc: u32,
    model: Model,
    region: Region,
    had_copier_header: bool,
    /// ROM offset for each of the 128 card banks ($00-$7F).
    #[serde(skip, default = "empty_bank_map")]
    bank_map: [usize; 128],
    hardware: Hardware,
}

/// Extra hardware on a few cards.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Hardware {
    /// ROM only.
    None,
    /// Street Fighter II': 2.5 MiB. Banks $00-$3F are the first 512 KiB;
    /// writing to $1FF0-$1FF3 of bank $00 selects which of the four
    /// following 512 KiB pages appears at $40-$7F.
    StreetFighter2 { page: u8 },
    /// Populous: 32 KiB of RAM at banks $40-$43.
    Populous {
        #[serde(with = "crate::state_codec::bytes")]
        ram: Vec<u8>,
    },
    /// Super System Card (CD-ROM² System 3.0): 192 KiB of RAM at $68-$7F.
    /// `us` marks the TurboGrafx-CD version, whose card bus is wired
    /// bit-reversed: registers on the card read back reversed.
    SuperSystemCard {
        #[serde(with = "crate::state_codec::bytes")]
        ram: Vec<u8>,
        us: bool,
    },
}

fn empty_bank_map() -> [usize; 128] {
    [0; 128]
}

/// Size of a Street Fighter II' card.
const SF2_SIZE: usize = 0x28_0000;
/// CRC-32s of Populous dumps, which need the on-card RAM.
const POPULOUS_CRCS: &[u32] = &[0x083C_956A];
const POPULOUS_RAM_BANKS: std::ops::RangeInclusive<u8> = 0x40..=0x43;
/// CRC-32s of Super System Card (3.0) dumps.
const SUPER_SYSTEM_CARD_JP: u32 = 0x6D9A_73EF;
const SUPER_SYSTEM_CARD_US: u32 = 0x2B5B_75FE;
const SUPER_RAM_BANKS: std::ops::RangeInclusive<u8> = 0x68..=0x7F;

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
    /// Whether a loaded state's card values fit this card (`self`, whose
    /// ROM the state will use).
    pub(crate) fn state_ok(&self, loaded: &Cartridge) -> bool {
        loaded.model == self.model
            && match &loaded.hardware {
                Hardware::None => true,
                Hardware::StreetFighter2 { page } => *page < 4,
                Hardware::Populous { ram } => ram.len() == 0x8000,
                Hardware::SuperSystemCard { ram, .. } => ram.len() == 0x3_0000,
            }
    }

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
        let crc = crc32(&bytes);
        let hardware = if bytes.len() == SF2_SIZE {
            Hardware::StreetFighter2 { page: 0 }
        } else if POPULOUS_CRCS.contains(&crc) {
            Hardware::Populous {
                ram: vec![0; 0x8000],
            }
        } else if let SUPER_SYSTEM_CARD_JP | SUPER_SYSTEM_CARD_US = crc {
            Hardware::SuperSystemCard {
                ram: vec![0; 0x3_0000],
                us: crc == SUPER_SYSTEM_CARD_US,
            }
        } else {
            Hardware::None
        };
        Ok(Self {
            rom: bytes,
            crc,
            model,
            region: Region::Japan,
            had_copier_header,
            bank_map,
            hardware,
        })
    }

    /// Picks the console model from a file name: `.sgx` means SuperGrafx.
    pub fn model_for_path(path: &Path) -> Model {
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("sgx") => Model::SuperGrafx,
            _ => Model::PcEngine,
        }
    }

    /// The region named by a file name tag, if any: `(USA)`/`(U)` for a
    /// TurboGrafx-16 card, `(Japan)`/`(J)` for a PC Engine card.
    pub fn region_tag(path: &Path) -> Option<Region> {
        let name = path.file_name()?.to_string_lossy().to_ascii_uppercase();
        if name.contains("(USA") || name.contains("(U)") {
            Some(Region::Usa)
        } else if name.contains("(JAPAN") || name.contains("(J)") {
            Some(Region::Japan)
        } else {
            None
        }
    }

    /// Guesses the region from the boot code. Region checks read the I/O
    /// port and test bit 6 (`LDA $1000 / AND #$40`): US cards branch away
    /// when it is clear (`BEQ`) and lock out otherwise; Japanese cards that
    /// check do the reverse (`BNE`). Without either, Japan is assumed.
    pub fn detect_region(&self) -> Region {
        const CHECK: [u8; 5] = [0xAD, 0x00, 0x10, 0x29, 0x40];
        // The reset code runs from bank 0, mapped at $E000.
        let boot = &self.rom[..self.rom.len().min(BANK_SIZE)];
        for window in boot.windows(CHECK.len() + 1) {
            if window[..CHECK.len()] == CHECK {
                match window[CHECK.len()] {
                    0xF0 => return Region::Usa,
                    0xD0 => return Region::Japan,
                    _ => {}
                }
            }
        }
        Region::Japan
    }

    /// Picks the region: a file name tag if present, else the boot code.
    pub fn region_for_path(&self, path: &Path) -> Region {
        Self::region_tag(path).unwrap_or_else(|| self.detect_region())
    }

    /// Reads an image from disk, choosing the model from its extension and
    /// the region from its name.
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        let bytes = std::fs::read(path).map_err(LoadError::Io)?;
        let mut cart =
            Self::from_bytes(bytes, Self::model_for_path(path)).map_err(LoadError::Cart)?;
        cart.region = cart.region_for_path(path);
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
        self.crc
    }

    /// Reads card bank `bank` ($00-$7F) at `offset` within the bank.
    #[inline]
    pub fn read(&self, bank: u8, offset: u16) -> u8 {
        let bank = bank & 0x7F;
        let base = match &self.hardware {
            Hardware::StreetFighter2 { page } if bank >= 0x40 => {
                0x8_0000 * (1 + usize::from(*page)) + usize::from(bank - 0x40) * BANK_SIZE
            }
            Hardware::Populous { ram } if POPULOUS_RAM_BANKS.contains(&bank) => {
                return ram[usize::from(bank - 0x40) * BANK_SIZE + usize::from(offset & 0x1FFF)];
            }
            Hardware::SuperSystemCard { ram, .. } if SUPER_RAM_BANKS.contains(&bank) => {
                return ram[usize::from(bank - 0x68) * BANK_SIZE + usize::from(offset & 0x1FFF)];
            }
            _ => self.bank_map[usize::from(bank)],
        };
        // A partial final bank reads as open bus.
        self.rom
            .get(base + usize::from(offset & 0x1FFF))
            .copied()
            .unwrap_or(0xFF)
    }
}

impl Cartridge {
    /// A CPU write to card bank `bank`: card RAM or mapper registers.
    pub fn write(&mut self, bank: u8, offset: u16, value: u8) {
        let bank = bank & 0x7F;
        match &mut self.hardware {
            Hardware::StreetFighter2 { page }
                if bank == 0 && (0x1FF0..=0x1FF3).contains(&offset) =>
            {
                *page = (offset & 3) as u8;
            }
            Hardware::Populous { ram } if POPULOUS_RAM_BANKS.contains(&bank) => {
                ram[usize::from(bank - 0x40) * BANK_SIZE + usize::from(offset & 0x1FFF)] = value;
            }
            Hardware::SuperSystemCard { ram, .. } if SUPER_RAM_BANKS.contains(&bank) => {
                ram[usize::from(bank - 0x68) * BANK_SIZE + usize::from(offset & 0x1FFF)] = value;
            }
            _ => {}
        }
    }

    /// Takes the ROM data (not stored in save states) from `other`, the
    /// same card loaded from disk.
    /// Moves the ROM (not part of save states) over from `other`, the card
    /// a state is being restored onto.
    pub(crate) fn take_rom_from(&mut self, other: &mut Cartridge) {
        self.rom = std::mem::take(&mut other.rom);
        self.crc = other.crc;
        self.bank_map = other.bank_map;
    }

    pub fn hardware(&self) -> &Hardware {
        &self.hardware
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
            Cartridge::region_tag(Path::new("R-Type (USA).pce")),
            Some(Region::Usa)
        );
        assert_eq!(
            Cartridge::region_tag(Path::new("Bonk (U).pce")),
            Some(Region::Usa)
        );
        assert_eq!(
            Cartridge::region_tag(Path::new("R-Type (Japan).pce")),
            Some(Region::Japan)
        );
        assert_eq!(Cartridge::region_tag(Path::new("demo.pce")), None);
    }

    fn boot_with(code: &[u8]) -> Cartridge {
        let mut rom = vec![0xEA; BANK_SIZE];
        rom[0x40..0x40 + code.len()].copy_from_slice(code);
        Cartridge::from_bytes(rom, Model::PcEngine).unwrap()
    }

    #[test]
    fn region_from_boot_code() {
        // LDA $1000; AND #$40; BEQ ok  -> US card
        assert_eq!(
            boot_with(&[0xAD, 0x00, 0x10, 0x29, 0x40, 0xF0, 0x0C]).detect_region(),
            Region::Usa
        );
        // ...; BNE ok -> Japanese card
        assert_eq!(
            boot_with(&[0xAD, 0x00, 0x10, 0x29, 0x40, 0xD0, 0x0C]).detect_region(),
            Region::Japan
        );
        assert_eq!(boot_with(&[]).detect_region(), Region::Japan);
        // A file name tag wins over the code.
        let us_code = boot_with(&[0xAD, 0x00, 0x10, 0x29, 0x40, 0xF0, 0x0C]);
        assert_eq!(
            us_code.region_for_path(Path::new("x (Japan).pce")),
            Region::Japan
        );
        assert_eq!(us_code.region_for_path(Path::new("hack.pce")), Region::Usa);
    }

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
