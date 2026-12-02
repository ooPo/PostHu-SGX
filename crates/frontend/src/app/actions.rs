//! Menu choices, settings toggles and hotkeys.

use super::{App, Pick, is_fullscreen};
use crate::audio::Audio;
use crate::config::{
    Aspect, ColourSetting, DEFAULT_KEYS, DEFAULT_PAD, Filter, MAX_RUN_AHEAD, RegionSetting, Scale,
    SixButtonSetting,
};
use crate::menu::{Action, Opt};
use crate::session::Session;
use sdl3::keyboard::Keycode;
use sdl3::render::Canvas;
use sdl3::video::Window;

const HELP: &str = "Esc menu  F5/F7 save/load  Tab fast  R rewind  F12 debugger";

impl App {
    fn toggle(&mut self, opt: Opt, session: &mut Option<Session>) {
        let s = &mut self.settings;
        let system = session.as_mut().map(|s| &mut s.system);
        let next_game = "applies to the next game loaded";
        let note = match opt {
            Opt::Scale => {
                s.scale = match s.scale {
                    Scale::Fit => Scale::Integer,
                    Scale::Integer => Scale::Fit,
                };
                format!("scale: {:?}", s.scale).to_lowercase()
            }
            Opt::Aspect => {
                s.aspect = match s.aspect {
                    Aspect::Tv => Aspect::Square,
                    Aspect::Square => Aspect::Tv,
                };
                match s.aspect {
                    Aspect::Tv => "aspect: 4:3".into(),
                    Aspect::Square => "aspect: square pixels".into(),
                }
            }
            Opt::Filter => {
                s.filter = match s.filter {
                    Filter::Nearest => Filter::Linear,
                    Filter::Linear => Filter::Crt,
                    Filter::Crt => Filter::Nearest,
                };
                match s.filter {
                    Filter::Nearest => "filter: sharp".into(),
                    Filter::Linear => "filter: smooth".into(),
                    Filter::Crt => "filter: CRT".into(),
                }
            }
            Opt::Colours => {
                s.colours = match s.colours {
                    ColourSetting::Composite => ColourSetting::Rgb,
                    ColourSetting::Rgb if s.palette_file.is_some() => ColourSetting::File,
                    ColourSetting::Rgb | ColourSetting::File => ColourSetting::Composite,
                };
                let note = match s.colours {
                    ColourSetting::Composite => "signal: composite",
                    ColourSetting::Rgb => "signal: RGB",
                    ColourSetting::File => "signal: palette file",
                };
                self.load_colours(session);
                note.into()
            }
            Opt::JapaneseTv => {
                s.japanese_tv = !s.japanese_tv;
                self.load_colours(session);
                if self.settings.japanese_tv {
                    "display: Japanese TV".into()
                } else {
                    "display: monitor".into()
                }
            }
            Opt::SpriteLimit => {
                s.sprite_limit = !s.sprite_limit;
                if let Some(sys) = system {
                    sys.set_unlimited_sprites(!s.sprite_limit);
                }
                String::new()
            }
            Opt::SixButton => {
                s.six_button = match s.six_button {
                    SixButtonSetting::Auto => SixButtonSetting::On,
                    SixButtonSetting::On => SixButtonSetting::Off,
                    SixButtonSetting::Off => SixButtonSetting::Auto,
                };
                if let Some(session) = session.as_mut() {
                    let six = s.six_button_for(&session.name);
                    session.system.set_six_button(six);
                }
                String::new()
            }
            Opt::Multitap => {
                s.multitap = !s.multitap;
                if let Some(sys) = system {
                    sys.set_multitap(s.multitap);
                }
                String::new()
            }
            Opt::Region => {
                s.region = match s.region {
                    RegionSetting::Auto => RegionSetting::Japan,
                    RegionSetting::Japan => RegionSetting::Usa,
                    RegionSetting::Usa => RegionSetting::Auto,
                };
                format!("region {next_game}")
            }
            Opt::BackupRam => {
                s.backup_ram = !s.backup_ram;
                format!("backup RAM {next_game}")
            }
            Opt::ArcadeCard => {
                s.arcade_card = !s.arcade_card;
                format!("Arcade Card {next_game}")
            }
            Opt::Rewind => {
                s.rewind = !s.rewind;
                if let Some(session) = session.as_mut() {
                    session.rewind.clear();
                }
                String::new()
            }
            Opt::RunAhead => {
                s.run_ahead = (s.run_ahead + 1) % (MAX_RUN_AHEAD + 1);
                String::new()
            }
        };
        self.settings_changed();
        // In the menu the new value is visible; only say when it waits.
        let waits = note.contains(next_game) && session.is_some();
        if !note.is_empty() && (!self.menu.open || waits) {
            self.say(note);
        }
    }

    /// Carries out a menu choice or hotkey; returns true to quit.
    pub(super) fn act(
        &mut self,
        action: Action,
        session: &mut Option<Session>,
        canvas: &mut Canvas<Window>,
        audio: Option<&Audio>,
    ) -> bool {
        match action {
            Action::Quit => return true,
            Action::Open => self.pick_file(Pick::Game, canvas.window()),
            Action::SystemCard(us) => self.pick_file(Pick::SystemCard(us), canvas.window()),
            Action::PaletteFile => self.pick_file(Pick::Palette, canvas.window()),
            Action::Recent(i) => {
                if let Some(path) = self.recent.get(i).cloned() {
                    self.load_game(session, &path, audio);
                }
            }
            Action::Toggle(opt) => self.toggle(opt, session),
            Action::Fullscreen => {
                let full = is_fullscreen(canvas);
                let _ = canvas.window_mut().set_fullscreen(!full);
            }
            Action::DefaultBindings(pad) => {
                if pad {
                    self.settings.pad = DEFAULT_PAD.map(String::from);
                } else {
                    self.settings.keys = DEFAULT_KEYS.map(String::from);
                }
                self.settings_changed();
            }
            Action::Debugger => {
                if self.debugger.open {
                    self.debugger.hide();
                } else {
                    self.menu.close();
                    self.debugger.show(session.as_ref().map(|s| &s.system));
                }
            }
            Action::Page(_) | Action::Bind(..) | Action::Back | Action::Nothing => {}
            Action::Resume
            | Action::SaveState(_)
            | Action::LoadState(_)
            | Action::Reset
            | Action::Screenshot => {
                let Some(s) = session.as_mut() else {
                    return false;
                };
                self.menu.close();
                match action {
                    Action::SaveState(n) => {
                        self.slot = n;
                        match s.save_state(n) {
                            Ok(()) => self.say(format!("saved state {n}")),
                            Err(e) => self.say(e),
                        }
                    }
                    Action::LoadState(n) => {
                        self.slot = n;
                        match s.load_state(n) {
                            Ok(()) => {
                                if let Some(audio) = audio {
                                    audio.clear();
                                }
                                self.say(format!("loaded state {n}"));
                            }
                            Err(e) => self.say(e),
                        }
                    }
                    Action::Reset => {
                        s.save_bram();
                        s.system.reset();
                        s.rewind.clear();
                        self.say("reset");
                    }
                    Action::Screenshot => match s.screenshot() {
                        Ok(path) => {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            self.say(format!("screenshot {name}"));
                        }
                        Err(e) => self.say(e),
                    },
                    _ => {}
                }
            }
        }
        false
    }

    /// Handles a hotkey (menu closed); returns false for other keys.
    pub(super) fn hotkey(
        &mut self,
        key: Keycode,
        session: &mut Option<Session>,
        canvas: &mut Canvas<Window>,
        audio: Option<&Audio>,
    ) -> bool {
        let digits = [
            Keycode::_0,
            Keycode::_1,
            Keycode::_2,
            Keycode::_3,
            Keycode::_4,
            Keycode::_5,
            Keycode::_6,
            Keycode::_7,
            Keycode::_8,
            Keycode::_9,
        ];
        let action = match key {
            Keycode::F1 => {
                self.say(HELP);
                return true;
            }
            Keycode::F2 => Action::Screenshot,
            Keycode::F3 => Action::Reset,
            Keycode::F5 => Action::SaveState(self.slot),
            Keycode::F7 => Action::LoadState(self.slot),
            Keycode::F4 => Action::Toggle(Opt::Colours),
            Keycode::F6 => Action::Toggle(Opt::Scale),
            Keycode::F8 => Action::Toggle(Opt::Filter),
            Keycode::F9 => Action::Toggle(Opt::Aspect),
            Keycode::F11 => Action::Fullscreen,
            Keycode::F12 => Action::Debugger,
            Keycode::P if session.is_some() => {
                self.paused = !self.paused;
                if let Some(audio) = audio {
                    audio.clear();
                }
                return true;
            }
            k => match digits.iter().position(|&d| d == k) {
                Some(d) => {
                    self.slot = d as u8;
                    self.say(format!("state slot {d}"));
                    return true;
                }
                None => return false,
            },
        };
        self.act(action, session, canvas, audio);
        true
    }
}
