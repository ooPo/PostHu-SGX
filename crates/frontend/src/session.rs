//! The loaded game and where its files go: backup RAM, save states and
//! screenshots.

use crate::config::{RegionSetting, Settings};
use posthu_core::cart::Region;
use posthu_core::rewind::Rewind;
use posthu_core::{Cartridge, System, png};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Memory for rewinding.
const REWIND_BUDGET: usize = 64 << 20;

/// A running game and where its files go.
pub struct Session {
    pub system: System,
    pub name: String,
    data_dir: PathBuf,
    /// Recent states for rewinding.
    pub rewind: Rewind,
    /// Sound kept from a run-ahead frame, not yet played.
    audio: Vec<f32>,
}

impl Session {
    pub fn load(path: &Path, settings: &Settings, data_dir: &Path) -> Result<Self, String> {
        let mut system = if posthu_core::disc::is_disc_image(path) {
            let card = settings.system_card_for(path, data_dir).ok_or_else(|| {
                "CD games need a System Card: choose one under System".to_string()
            })?;
            System::open_cd(&card, path)?
        } else {
            let mut cart = Cartridge::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
            match settings.region {
                RegionSetting::Auto => {}
                RegionSetting::Japan => cart.set_region(Region::Japan),
                RegionSetting::Usa => cart.set_region(Region::Usa),
            }
            System::new(cart)
        };
        system.set_multitap(settings.multitap);
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        system.set_six_button(settings.six_button_for(&file_name));
        if system.bus().cd.is_some() && settings.arcade_card {
            system.attach_arcade_card();
        }
        system.set_backup_ram_present(settings.backup_ram);
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let session = Self {
            system,
            name,
            data_dir: data_dir.to_path_buf(),
            rewind: Rewind::new(REWIND_BUDGET),
            audio: Vec::new(),
        };
        let mut session = session;
        if let Ok(bytes) = std::fs::read(session.bram_path())
            && let Some(bram) = session.system.backup_ram_mut()
        {
            bram.load(&bytes);
        }
        Ok(session)
    }

    /// Runs one frame, with `ahead` frames of run-ahead (see
    /// [`System::run_frame_ahead`]).
    pub fn run_frame_ahead(&mut self, ahead: u32) {
        self.system.run_frame_ahead(ahead, &mut self.audio);
    }

    /// Moves the sound produced since the last call to `out`.
    pub fn drain_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.audio);
        self.system.drain_audio(out);
    }

    fn file(&self, dir: &str, name: String) -> PathBuf {
        self.data_dir.join(dir).join(name)
    }

    fn bram_path(&self) -> PathBuf {
        self.file("saves", format!("{}.brm", self.name))
    }

    pub fn state_path(&self, slot: u8) -> PathBuf {
        self.file("states", format!("{}.{slot}.state", self.name))
    }

    /// Writes the backup RAM to disk if a game changed it.
    pub fn save_bram(&mut self) {
        let path = self.bram_path();
        let Some(bram) = self.system.backup_ram_mut() else {
            return;
        };
        if !bram.is_dirty() {
            return;
        }
        match write_file(&path, bram.data()) {
            Ok(()) => bram.clear_dirty(),
            Err(e) => eprintln!("{e}"),
        }
    }

    pub fn save_state(&self, slot: u8) -> Result<(), String> {
        write_file(&self.state_path(slot), &self.system.save_state())
    }

    pub fn load_state(&mut self, slot: u8) -> Result<(), String> {
        let path = self.state_path(slot);
        let data = std::fs::read(&path).map_err(|_| format!("slot {slot} is empty"))?;
        self.system.load_state(&data).map_err(|e| e.to_string())?;
        self.rewind.clear();
        Ok(())
    }

    pub fn screenshot(&self) -> Result<PathBuf, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = self.file("screenshots", format!("{}-{stamp}.png", self.name));
        let f = self.system.frame();
        write_file(&path, &png::encode(f.width(), f.height(), f.pixels()))?;
        Ok(path)
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}
