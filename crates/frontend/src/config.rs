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
//! It holds `settings.txt`, `recent.txt`, `saves/` (backup RAM), `states/`
//! and `screenshots/`. The settings file is `key = value` lines; `#` starts
//! a comment. A commented default is written on first run. Changes made in
//! the menu are written back by updating those lines, keeping comments.

use posthu_core::joypad::buttons;
use std::path::{Path, PathBuf};

/// The pad's buttons: setting-name suffix, display name, button bit.
pub const PAD_BUTTONS: [(&str, &str, u16); 12] = [
    ("up", "Up", buttons::UP),
    ("down", "Down", buttons::DOWN),
    ("left", "Left", buttons::LEFT),
    ("right", "Right", buttons::RIGHT),
    ("i", "I", buttons::I),
    ("ii", "II", buttons::II),
    ("select", "Select", buttons::SELECT),
    ("run", "Run", buttons::RUN),
    ("iii", "III", buttons::III),
    ("iv", "IV", buttons::IV),
    ("v", "V", buttons::V),
    ("vi", "VI", buttons::VI),
];

/// Default keyboard keys (SDL key names) for [`PAD_BUTTONS`].
pub const DEFAULT_KEYS: [&str; 12] = [
    "Up",
    "Down",
    "Left",
    "Right",
    "X",
    "Z",
    "Right Shift, Backspace",
    "Return",
    "A",
    "S",
    "D",
    "F",
];

/// Default gamepad buttons for [`PAD_BUTTONS`] (names from `input`).
pub const DEFAULT_PAD: [&str; 12] = [
    "DPad Up",
    "DPad Down",
    "DPad Left",
    "DPad Right",
    "East",
    "South",
    "Back",
    "Start",
    "West",
    "North",
    "Left Shoulder",
    "Right Shoulder",
];

/// Games kept in the recent list.
pub const RECENT_GAMES: usize = 10;

pub const DEFAULT_SETTINGS: &str = "\
# PostHu-SGX settings. Lines are `key = value`; `#` starts a comment.

# How the picture fills the window: fit (as large as possible) or integer
# (whole multiples of the console's line count, for even scanlines).
scale = fit

# Picture shape: 4:3 (as on a TV) or square (one console pixel per square).
aspect = 4:3

# Scaling filter: nearest (sharp), linear (smooth) or crt (scanlines,
# a faint RGB mask and glow).
filter = nearest

# Signal (the colours the console sends out): composite (as a stock
# console's video output looks), rgb (the console's digital colours, as an
# RGB mod shows them) or file (the .pal file set by palette_file: 512 RGB
# colours, 1536 bytes).
colours = composite
# palette_file = palettes/my-palette.pal

# Display (what the picture is shown on): false shows the signal as it is on
# your monitor; true shows it as a Japanese TV did, with its phosphors and
# its bluer white. japanese_tv_white is that white in kelvin (6500-9300):
# the sets were sold at 9300 K, and 8500 K is closer to how they measured.
japanese_tv = false
japanese_tv_white = 8500

# The hardware shows at most 16 sprites (in 16-pixel cells) on a line and
# drops the rest, which makes busy scenes flicker. Off draws them all; the
# game still sees the limit, so it plays the same.
sprite_limit = true

# Console region: auto (from the file name or the game's own check),
# japan (PC Engine) or usa (TurboGrafx-16).
region = auto

# Five-player multitap. Some early games misbehave with one attached.
multitap = false

# Backup RAM (Tennokoe / CD-ROM / Duo), saved per game.
backup_ram = true

# 6-button pads (Avenue Pad 6): auto (only for the games that support them,
# such as Street Fighter II'), on or off. Other games misread the extra
# buttons, so held buttons flicker on and off.
six_button = auto

# Arcade Card for CD games (needed by Arcade CD-ROM² games).
arcade_card = true

# Rewind: hold R (or a gamepad's left trigger) to run the game backwards.
# Keeps up to 64 MB of recent play (about a minute for CD games, much more
# for cards).
rewind = true

# Run-ahead: 0 (off) to 3 frames. Many games take a frame or two to react to
# a button; run-ahead shows the reaction that much sooner by running ahead
# and showing a later frame, then going back. Too many frames makes some
# games skip or jitter: use the smallest number that feels right. Costs a
# little more processor time per frame.
run_ahead = 0

# System Card images for CD-ROM² games (.cue/.chd). Use a Super System Card
# (version 3.0) to play Super CD-ROM² games too. system_card_us, if set, is
# used for discs tagged (USA). Paths may be relative to this folder.
# system_card = bios/Super CD-ROM System (Japan) (v3.0).pce
# system_card_us = bios/TurboGrafx CD Super System Card (USA) (v3.0).pce

# Controls: the keys and gamepad buttons for each pad button, several
# separated by commas. Keys use SDL's names; gamepad buttons are DPad Up,
# DPad Down, DPad Left, DPad Right, South, East, West, North, Back, Start,
# Left Shoulder, Right Shoulder, Left Stick, Misc. The left stick always
# works as the d-pad. Easiest to change from the menu (Esc).
key_up = Up
key_down = Down
key_left = Left
key_right = Right
key_i = X
key_ii = Z
key_select = Right Shift, Backspace
key_run = Return
key_iii = A
key_iv = S
key_v = D
key_vi = F
pad_up = DPad Up
pad_down = DPad Down
pad_left = DPad Left
pad_right = DPad Right
pad_i = East
pad_ii = South
pad_select = Back
pad_run = Start
pad_iii = West
pad_iv = North
pad_v = Left Shoulder
pad_vi = Right Shoulder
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
    /// Scanlines, mask and glow (see `crt`).
    Crt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourSetting {
    Composite,
    Rgb,
    /// The `.pal` file in `palette_file`.
    File,
}

/// The range of whites, in kelvin, `japanese_tv_white` accepts.
const JAPANESE_TV_WHITES: std::ops::RangeInclusive<u32> = 6500..=9300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SixButtonSetting {
    /// For the games that support it (see `posthu_core::joypad::six_button_game`).
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionSetting {
    Auto,
    Japan,
    Usa,
}

/// The most frames of run-ahead offered.
pub const MAX_RUN_AHEAD: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub scale: Scale,
    pub aspect: Aspect,
    pub filter: Filter,
    pub colours: ColourSetting,
    pub palette_file: Option<PathBuf>,
    /// Show colours as a Japanese TV did (see `Colours::as_japanese_tv`).
    pub japanese_tv: bool,
    /// That TV's white, in kelvin.
    pub japanese_tv_white: u32,
    pub sprite_limit: bool,
    pub region: RegionSetting,
    pub multitap: bool,
    pub backup_ram: bool,
    pub six_button: SixButtonSetting,
    pub arcade_card: bool,
    pub rewind: bool,
    /// Frames of run-ahead (0 = off), at most [`MAX_RUN_AHEAD`].
    pub run_ahead: u32,
    pub system_card: Option<PathBuf>,
    pub system_card_us: Option<PathBuf>,
    /// Keyboard keys and gamepad buttons for each of [`PAD_BUTTONS`], as
    /// comma-separated names.
    pub keys: [String; 12],
    pub pad: [String; 12],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scale: Scale::Fit,
            aspect: Aspect::Tv,
            filter: Filter::Nearest,
            colours: ColourSetting::Composite,
            palette_file: None,
            japanese_tv: false,
            japanese_tv_white: 8500,
            sprite_limit: true,
            region: RegionSetting::Auto,
            multitap: false,
            backup_ram: true,
            six_button: SixButtonSetting::Auto,
            arcade_card: true,
            rewind: true,
            run_ahead: 0,
            system_card: None,
            system_card_us: None,
            keys: DEFAULT_KEYS.map(String::from),
            pad: DEFAULT_PAD.map(String::from),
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
        card.map(|p| resolve(p, data_dir))
    }

    /// Whether the game called `name` gets 6-button pads.
    pub fn six_button_for(&self, name: &str) -> bool {
        match self.six_button {
            SixButtonSetting::Auto => posthu_core::joypad::six_button_game(name),
            SixButtonSetting::On => true,
            SixButtonSetting::Off => false,
        }
    }

    /// `palette_file`, resolved against the data directory.
    pub fn palette_path(&self, data_dir: &Path) -> Option<PathBuf> {
        self.palette_file.as_ref().map(|p| resolve(p, data_dir))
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
                    &[
                        ("nearest", Filter::Nearest),
                        ("linear", Filter::Linear),
                        ("crt", Filter::Crt),
                        ("tv", Filter::Crt),
                    ],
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
                "colours" | "colors" => pick(
                    v,
                    &[
                        ("composite", ColourSetting::Composite),
                        ("rgb", ColourSetting::Rgb),
                        ("file", ColourSetting::File),
                    ],
                )
                .map(|x| s.colours = x),
                "japanese_tv" => bool_value.map(|b| s.japanese_tv = b),
                "japanese_tv_white" => v
                    .trim_end_matches('k')
                    .trim()
                    .parse()
                    .ok()
                    .filter(|k| JAPANESE_TV_WHITES.contains(k))
                    .map(|k| s.japanese_tv_white = k),
                "palette_file" => {
                    s.palette_file = Some(PathBuf::from(raw_value));
                    Some(())
                }
                "sprite_limit" => bool_value.map(|b| s.sprite_limit = b),
                "multitap" => bool_value.map(|b| s.multitap = b),
                "backup_ram" => bool_value.map(|b| s.backup_ram = b),
                "six_button" => match (v, bool_value) {
                    ("auto", _) => Some(SixButtonSetting::Auto),
                    (_, Some(true)) => Some(SixButtonSetting::On),
                    (_, Some(false)) => Some(SixButtonSetting::Off),
                    _ => None,
                }
                .map(|x| s.six_button = x),
                "arcade_card" => bool_value.map(|b| s.arcade_card = b),
                "rewind" => bool_value.map(|b| s.rewind = b),
                "run_ahead" => match v {
                    "off" => Some(0),
                    n => n.parse().ok().filter(|n| *n <= MAX_RUN_AHEAD),
                }
                .map(|n| s.run_ahead = n),
                "system_card" => {
                    s.system_card = Some(PathBuf::from(raw_value));
                    Some(())
                }
                "system_card_us" => {
                    s.system_card_us = Some(PathBuf::from(raw_value));
                    Some(())
                }
                k if binding_slot(k).is_some() => {
                    let (pad, i) = binding_slot(k).expect("checked");
                    let list = if pad { &mut s.pad } else { &mut s.keys };
                    list[i] = raw_value.to_string();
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

    /// Every setting as it is written in the file.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let on = |b: bool| if b { "true" } else { "false" }.to_string();
        let mut p = vec![
            (
                "scale".into(),
                match self.scale {
                    Scale::Fit => "fit",
                    Scale::Integer => "integer",
                }
                .into(),
            ),
            (
                "aspect".into(),
                match self.aspect {
                    Aspect::Tv => "4:3",
                    Aspect::Square => "square",
                }
                .into(),
            ),
            (
                "filter".into(),
                match self.filter {
                    Filter::Nearest => "nearest",
                    Filter::Linear => "linear",
                    Filter::Crt => "crt",
                }
                .into(),
            ),
            (
                "colours".into(),
                match self.colours {
                    ColourSetting::Composite => "composite",
                    ColourSetting::Rgb => "rgb",
                    ColourSetting::File => "file",
                }
                .into(),
            ),
            ("japanese_tv".into(), on(self.japanese_tv)),
            (
                "japanese_tv_white".into(),
                self.japanese_tv_white.to_string(),
            ),
            ("sprite_limit".into(), on(self.sprite_limit)),
            (
                "region".into(),
                match self.region {
                    RegionSetting::Auto => "auto",
                    RegionSetting::Japan => "japan",
                    RegionSetting::Usa => "usa",
                }
                .into(),
            ),
            ("multitap".into(), on(self.multitap)),
            ("backup_ram".into(), on(self.backup_ram)),
            (
                "six_button".into(),
                match self.six_button {
                    SixButtonSetting::Auto => "auto",
                    SixButtonSetting::On => "true",
                    SixButtonSetting::Off => "false",
                }
                .into(),
            ),
            ("arcade_card".into(), on(self.arcade_card)),
            ("rewind".into(), on(self.rewind)),
            ("run_ahead".into(), self.run_ahead.to_string()),
        ];
        for (key, path) in [
            ("palette_file", &self.palette_file),
            ("system_card", &self.system_card),
            ("system_card_us", &self.system_card_us),
        ] {
            if let Some(path) = path {
                p.push((key.into(), path.display().to_string()));
            }
        }
        for (i, (name, _, _)) in PAD_BUTTONS.iter().enumerate() {
            p.push((format!("key_{name}"), self.keys[i].clone()));
        }
        for (i, (name, _, _)) in PAD_BUTTONS.iter().enumerate() {
            p.push((format!("pad_{name}"), self.pad[i].clone()));
        }
        p
    }

    /// Binds `name` to pad button `index` alone, removing it from the
    /// other buttons.
    pub fn bind(&mut self, gamepad: bool, index: usize, name: &str) {
        let list = if gamepad {
            &mut self.pad
        } else {
            &mut self.keys
        };
        for (i, entry) in list.iter_mut().enumerate() {
            if i == index {
                *entry = name.to_string();
            } else {
                *entry = split_names(entry)
                    .filter(|n| !n.eq_ignore_ascii_case(name))
                    .collect::<Vec<_>>()
                    .join(", ");
            }
        }
    }
}

/// `path`, relative to `data_dir` unless absolute.
fn resolve(path: &Path, data_dir: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        data_dir.join(path)
    }
}

/// The comma-separated names in a binding.
pub fn split_names(list: &str) -> impl Iterator<Item = &str> {
    list.split(',').map(str::trim).filter(|n| !n.is_empty())
}

/// `key_<button>` → (false, index); `pad_<button>` → (true, index).
fn binding_slot(key: &str) -> Option<(bool, usize)> {
    let (pad, button) = if let Some(b) = key.strip_prefix("key_") {
        (false, b)
    } else {
        (true, key.strip_prefix("pad_")?)
    };
    let i = PAD_BUTTONS.iter().position(|(n, _, _)| *n == button)?;
    Some((pad, i))
}

/// `text` with the settings that differ from it changed to `settings`:
/// a line setting the key is replaced (or a commented-out example of it),
/// else the setting is appended. Comments and order are kept.
pub fn update_settings_text(text: &str, settings: &Settings) -> String {
    let (old, _) = Settings::parse(text);
    let old_pairs = old.pairs();
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let key_of = |line: &str, commented: bool| -> Option<String> {
        let mut l = line.trim();
        if commented {
            l = l.strip_prefix('#')?.trim_start();
        } else {
            l = l.split('#').next()?;
        }
        let (k, _) = l.split_once('=')?;
        Some(k.trim().to_string())
    };
    for (key, value) in settings.pairs() {
        if old_pairs.iter().any(|(k, v)| *k == key && *v == value) {
            continue;
        }
        let new_line = format!("{key} = {value}");
        let active = lines
            .iter()
            .rposition(|l| key_of(l, false).as_deref() == Some(key.as_str()));
        let example = || {
            lines
                .iter()
                .position(|l| key_of(l, true).as_deref() == Some(key.as_str()))
        };
        match active.or_else(example) {
            Some(i) => lines[i] = new_line,
            None => lines.push(new_line),
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Writes changed settings into `settings.txt` (see [`update_settings_text`]).
pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), String> {
    let path = dir.join("settings.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| DEFAULT_SETTINGS.to_string());
    let _ = std::fs::create_dir_all(dir);
    std::fs::write(&path, update_settings_text(&text, settings))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The recently played games, most recent first.
pub fn load_recent(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join("recent.txt"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(PathBuf::from)
        .take(RECENT_GAMES)
        .collect()
}

/// Moves `game` to the front of the recent list and saves it.
pub fn add_recent(dir: &Path, recent: &mut Vec<PathBuf>, game: &Path) {
    let game = std::fs::canonicalize(game).unwrap_or_else(|_| game.to_path_buf());
    recent.retain(|p| *p != game);
    recent.insert(0, game);
    recent.truncate(RECENT_GAMES);
    let text: String = recent
        .iter()
        .map(|p| format!("{}\n", p.display()))
        .collect();
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join("recent.txt"), text);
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
/// commented defaults if it does not exist. Also returns warnings about
/// lines that could not be used.
pub fn load_settings(dir: &Path) -> (Settings, Vec<String>) {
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
    let warnings = warnings
        .into_iter()
        .map(|w| format!("settings.txt: {w}"))
        .collect();
    (settings, warnings)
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

    #[test]
    fn updates_keep_comments_and_replace_examples() {
        let mut s = Settings {
            scale: Scale::Integer,
            system_card: Some(PathBuf::from("/cards/super.pce")),
            ..Settings::default()
        };
        s.bind(false, 4, "Space");
        let text = update_settings_text(DEFAULT_SETTINGS, &s);
        assert!(text.contains("\nscale = integer\n"));
        assert!(
            text.contains("\nsystem_card = /cards/super.pce\n"),
            "example replaced"
        );
        assert!(
            text.contains("# system_card_us = bios/"),
            "other example kept"
        );
        assert!(text.contains("\nkey_i = Space\n"));
        assert!(text.contains("# How the picture fills the window"));
        assert_eq!(text.lines().count(), DEFAULT_SETTINGS.lines().count());
        assert_eq!(Settings::parse(&text).0, s);
        // A short file keeps its lines and gets only the change appended.
        let short = "# mine\nfilter = linear\n";
        let mut s = Settings::parse(short).0;
        s.scale = Scale::Integer;
        assert_eq!(
            update_settings_text(short, &s),
            "# mine\nfilter = linear\nscale = integer\n"
        );
    }

    #[test]
    fn binding_moves_a_key_between_buttons() {
        let mut s = Settings::default();
        s.bind(false, 0, "Backspace");
        assert_eq!(s.keys[0], "Backspace");
        assert_eq!(s.keys[6], "Right Shift", "taken from Select");
        s.bind(true, 5, "East");
        assert_eq!((s.pad[4].as_str(), s.pad[5].as_str()), ("", "East"));
    }
}
