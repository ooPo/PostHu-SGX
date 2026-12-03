//! Backup RAM: 2 KiB of battery-backed RAM at physical bank $F7, provided by
//! the Tennokoe 2 / Tennokoe Bank, the CD-ROM² interface unit and the Duo.
//!
//! It is locked after power-on. Writing a value with bit 7 set to $1807
//! unlocks it; reading $1803 locks it again. While locked, reads return $FF
//! and writes are ignored.

/// Size of the backup RAM.
pub const BRAM_SIZE: usize = 0x800;

/// An empty, formatted backup RAM: the "HUBM" signature, the address of the
/// end of the RAM ($8800) and of the first free byte ($8010).
const FORMATTED_HEADER: [u8; 8] = *b"HUBM\x00\x88\x10\x80";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct BackupRam {
    #[serde(with = "crate::state_codec::bytes")]
    data: Vec<u8>,
    unlocked: bool,
    /// Set by writes; cleared by whoever saves it to disk.
    dirty: bool,
}

impl Default for BackupRam {
    fn default() -> Self {
        Self::new()
    }
}

impl BackupRam {
    /// Whether a loaded state's values are ones the backup RAM can hold.
    pub(crate) fn state_ok(&self) -> bool {
        self.data.len() == BRAM_SIZE
    }

    /// A formatted, empty backup RAM.
    pub fn new() -> Self {
        let mut data = vec![0; BRAM_SIZE];
        data[..FORMATTED_HEADER.len()].copy_from_slice(&FORMATTED_HEADER);
        Self {
            data,
            unlocked: false,
            dirty: false,
        }
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Replaces the contents (e.g. from a save file); a short image is
    /// padded with zeros, a long one truncated.
    pub fn load(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(BRAM_SIZE);
        self.data[..n].copy_from_slice(&bytes[..n]);
        self.data[n..].fill(0);
        self.dirty = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn clear_dirty(&mut self) {
        self.dirty = false;
    }

    /// Read of bank $F7.
    pub fn read(&self, offset: u16) -> u8 {
        match self.data.get(usize::from(offset)) {
            Some(&b) if self.unlocked => b,
            _ => 0xFF,
        }
    }

    /// Write to bank $F7.
    pub fn write(&mut self, offset: u16, value: u8) {
        if !self.unlocked {
            return;
        }
        if let Some(b) = self.data.get_mut(usize::from(offset))
            && *b != value
        {
            *b = value;
            self.dirty = true;
        }
    }

    /// Read of the CD interface registers ($1800-$1BFF). Only the lock side
    /// effect is emulated; no CD unit answers yet.
    pub fn read_control(&mut self, offset: u16) -> u8 {
        if offset & 0x0F == 0x03 {
            self.unlocked = false;
        }
        0xFF
    }

    pub fn write_control(&mut self, offset: u16, value: u8) {
        if offset & 0x0F == 0x07 {
            self.unlocked = value & 0x80 != 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_formatted_and_locked() {
        let mut bram = BackupRam::new();
        assert_eq!(bram.read(0), 0xFF, "locked");
        bram.write_control(0x07, 0x80);
        assert_eq!(
            &[bram.read(0), bram.read(1), bram.read(2), bram.read(3)],
            b"HUBM"
        );
    }

    #[test]
    fn lock_unlock_and_dirty() {
        let mut bram = BackupRam::new();
        bram.write(0x10, 0x42);
        assert!(!bram.is_dirty(), "writes ignored while locked");
        bram.write_control(0x07, 0x80);
        bram.write(0x10, 0x42);
        assert!(bram.is_dirty());
        assert_eq!(bram.read(0x10), 0x42);
        assert_eq!(bram.read(0x800), 0xFF, "only 2 KiB");
        bram.read_control(0x03);
        assert_eq!(bram.read(0x10), 0xFF, "reading $1803 locks");
    }
}
