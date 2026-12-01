//! Settings file and data directories.
//!
//! Everything lives under one data directory (override with `POSTHU_DATA_DIR`):
//!
//! - macOS: `~/Library/Application Support/PostHu-SGX`
//! - Windows: `%APPDATA%\PostHu-SGX`
//! - others: `$XDG_DATA_HOME/posthu-sgx` or `~/.local/share/posthu-sgx`
//!
//! A data directory from before the rename (`supergrafx`) is moved to the
//! new location on first start.
//!
//! It holds `settings.txt`, `saves/` (backup RAM), `states/` and
//! `screenshots/`. The settings file is `key = value` lines; `#` starts a
//! comment. A commented default is written on first run.

use std::path::{Path, PathBuf};

pub const DEFAULT_SETTINGS: &str = "\
# PostHu-SGX settings. Lines are `key = value`; `#` starts a comment.

# How the picture fills the window: fit (as large as possible) or integer
# (whole multiples of the console's line count, for even scanlines).
scale = fit

# Picture shape: 4:3 (as on a TV) or square (one console pixel per square).
aspect = 4:3

# Scaling filter: nearest (sharp) or linear (smooth).
filter = nearest

# Console region: auto (from the file name or the game's own check),
# japan (PC Engine) or usa (TurboGrafx-16).
region = auto

# Five-player multitap. Some early games misbehave with one attached.
multitap = false

# Backup RAM (Tennokoe / CD-ROM / Duo), saved per game.
backup_ram = true

# 6-button pads (Avenue Pad 6) for games that support them, such as Street
# Fighter II'. Leave off for other games: they can misread the extra buttons.
six_button = false

# Arcade Card for CD games (needed by Arcade CD-ROM² games).
arcade_card = true

# System Card images for CD-ROM² games (.cue/.chd). Use a Super System Card
# (version 3.0) to play Super CD-ROM² games too. system_card_us, if set, is
# used for discs tagged (USA). Paths may be relative to this folder.
# system_card = bios/Super CD-ROM System (Japan) (v3.0).pce
# system_card_us = bios/TurboGrafx CD Super System Card (USA) (v3.0).pce
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Fit,
    Integer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aspect {
    Tv,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionSetting {
    Auto,
    Japan,
    Usa,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub scale: Scale,
    pub aspect: Aspect,
    pub filter: Filter,
    pub region: RegionSetting,
    pub multitap: bool,
    pub backup_ram: bool,
    pub six_button: bool,
    pub arcade_card: bool,
    pub system_card: Option<PathBuf>,
    pub system_card_us: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scale: Scale::Fit,
            aspect: Aspect::Tv,
            filter: Filter::Nearest,
            region: RegionSetting::Auto,
            multitap: false,
            backup_ram: true,
            six_button: false,
            arcade_card: true,
            system_card: None,
            system_card_us: None,
        }
    }
}

impl Settings {
    /// The System Card for a disc: `system_card_us` for discs tagged
    /// `(USA)` when set, else `system_card`. Relative paths are resolved
    /// against the data directory.
    pub fn system_card_for(&self, cue: &Path, data_dir: &Path) -> Option<PathBuf> {
        let name = cue
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_uppercase())
            .unwrap_or_default();
        let us = name.contains("(USA") || name.contains("(U)");
        let card = if us {
            self.system_card_us.as_ref().or(self.system_card.as_ref())
        } else {
            self.system_card.as_ref()
        };
        card.map(|p| {
            if p.is_absolute() {
                p.clone()
            } else {
                data_dir.join(p)
            }
        })
    }

    /// Parses a settings file. Unknown keys and bad values are reported as
    /// warnings and otherwise ignored.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut s = Settings::default();
        let mut warnings = Vec::new();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                warnings.push(format!("line {}: expected `key = value`", n + 1));
                continue;
            };
            let raw_value = value.trim();
            let (key, value) = (key.trim(), raw_value.to_ascii_lowercase());
            let bool_value = match value.as_str() {
                "true" | "yes" | "on" | "1" => Some(true),
                "false" | "no" | "off" | "0" => Some(false),
                _ => None,
            };
            let v = value.as_str();
            let ok = match key {
                "scale" => pick(v, &[("fit", Scale::Fit), ("integer", Scale::Integer)])
                    .map(|x| s.scale = x),
                "aspect" => pick(
                    v,
                    &[
                        ("4:3", Aspect::Tv),
                        ("tv", Aspect::Tv),
                        ("square", Aspect::Square),
                    ],
                )
                .map(|x| s.aspect = x),
                "filter" => pick(
                    v,
                    &[("nearest", Filter::Nearest), ("linear", Filter::Linear)],
                )
                .map(|x| s.filter = x),
                "region" => pick(
                    v,
                    &[
                        ("auto", RegionSetting::Auto),
                        ("japan", RegionSetting::Japan),
                        ("jp", RegionSetting::Japan),
                        ("usa", RegionSetting::Usa),
                        ("us", RegionSetting::Usa),
                    ],
                )
                .map(|x| s.region = x),
                "multitap" => bool_value.map(|b| s.multitap = b),
                "backup_ram" => bool_value.map(|b| s.backup_ram = b),
                "six_button" => bool_value.map(|b| s.six_button = b),
                "arcade_card" => bool_value.map(|b| s.arcade_card = b),
                "system_card" => {
                    s.system_card = Some(PathBuf::from(raw_value));
                    Some(())
                }
                "system_card_us" => {
                    s.system_card_us = Some(PathBuf::from(raw_value));
                    Some(())
                }
                _ => {
                    warnings.push(format!("line {}: unknown setting `{key}`", n + 1));
                    continue;
                }
            };
            if ok.is_none() {
                warnings.push(format!("line {}: bad value `{value}` for `{key}`", n + 1));
            }
        }
        (s, warnings)
    }
}

/// The option whose name matches `value`.
fn pick<T: Copy>(value: &str, options: &[(&str, T)]) -> Option<T> {
    options
        .iter()
        .find(|(name, _)| *name == value)
        .map(|&(_, v)| v)
}

/// The platform's folder for application data, and the name used in it.
fn platform_data_dir(name_macos_windows: &str, name_other: &str) -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
            .join(name_macos_windows)
    } else if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or(home)
            .join(name_macos_windows)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join(name_other)
    }
}

/// The data directory (created on demand by the callers that write to it).
pub fn data_dir() -> PathBuf {
    match std::env::var_os("POSTHU_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => platform_data_dir("PostHu-SGX", "posthu-sgx"),
    }
}

/// Moves the data directory used before the project was renamed
/// (`supergrafx`) to `dir`, if `dir` does not exist yet. Returns a note for
/// the user when something was moved or could not be.
pub fn migrate_legacy_data_dir(dir: &Path) -> Option<String> {
    let legacy = platform_data_dir("supergrafx", "supergrafx");
    if dir.exists() || !legacy.is_dir() || std::env::var_os("POSTHU_DATA_DIR").is_some() {
        return None;
    }
    if let Some(parent) = dir.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    Some(match std::fs::rename(&legacy, dir) {
        Ok(()) => format!("moved {} to {}", legacy.display(), dir.display()),
        Err(e) => format!(
            "could not move {} to {}: {e}",
            legacy.display(),
            dir.display()
        ),
    })
}

/// Loads `settings.txt` from the data directory, creating it with the
/// commented defaults if it does not exist.
pub fn load_settings(dir: &Path) -> Settings {
    let path = dir.join("settings.txt");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&path, DEFAULT_SETTINGS);
            DEFAULT_SETTINGS.to_string()
        }
    };
    let (settings, warnings) = Settings::parse(&text);
    for w in warnings {
        eprintln!("{}: {w}", path.display());
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_file_parses_to_defaults() {
        let (s, warnings) = Settings::parse(DEFAULT_SETTINGS);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn system_card_paths_keep_case_and_follow_region() {
        let (s, warnings) = Settings::parse(
            "system_card = bios/Super CD-ROM System (Japan).pce\nsystem_card_us = /abs/TG Card (USA).pce\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let data = Path::new("/data");
        assert_eq!(
            s.system_card_for(Path::new("Ys (Japan).cue"), data)
                .unwrap(),
            Path::new("/data/bios/Super CD-ROM System (Japan).pce")
        );
        assert_eq!(
            s.system_card_for(Path::new("Ys (USA).cue"), data).unwrap(),
            Path::new("/abs/TG Card (USA).pce")
        );
        let (s, _) = Settings::parse("system_card = /j.pce\n");
        assert_eq!(
            s.system_card_for(Path::new("Ys (USA).cue"), data).unwrap(),
            Path::new("/j.pce"),
            "falls back"
        );
        assert_eq!(
            Settings::default().system_card_for(Path::new("x.cue"), data),
            None
        );
    }

    #[test]
    fn parses_values_and_reports_problems() {
        let (s, warnings) = Settings::parse(
            "scale = integer\nfilter=LINEAR # smooth\nmultitap = yes\nregion = usa\nbogus = 1\naspect = wide\n",
        );
        assert_eq!(s.scale, Scale::Integer);
        assert_eq!(s.filter, Filter::Linear);
        assert!(s.multitap);
        assert_eq!(s.region, RegionSetting::Usa);
        assert_eq!(s.aspect, Aspect::Tv, "bad value keeps the default");
        assert_eq!(warnings.len(), 2);
    }
}
