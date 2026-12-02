//! The app's state besides the running game: settings, the menu, messages,
//! file dialogs and the debugger. Its methods are spread over submodules:
//! `actions` (menu choices, settings and hotkeys), `events` (keyboard,
//! gamepad, mouse and window events) and `play` (running and drawing a
//! frame).

mod actions;
mod events;
mod play;

use crate::audio::Audio;
use crate::config::Settings;
use crate::config::{self, ColourSetting, SixButtonSetting};
use crate::debugger::Debugger;
use crate::input::Bindings;
use crate::menu::{self, Menu, Nav, Page};
use crate::session::Session;
use posthu_core::colours::Colours;
use sdl3::GamepadSubsystem;
use sdl3::dialog::{DialogFileFilter, show_open_file_dialog};
use sdl3::gamepad::Gamepad;
use sdl3::render::Canvas;
use sdl3::video::{FullscreenType, Window};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// How long a status message stays on screen.
const MESSAGE_TIME: Duration = Duration::from_secs(3);

/// What a file dialog was opened for.
#[derive(Clone, Copy)]
enum Pick {
    Game,
    /// A `.pal` colour file.
    Palette,
    /// The Japanese (false) or USA (true) System Card.
    SystemCard(bool),
}

/// "5 min ago" etc. for a file's modification time; None if missing.
fn age(path: &Path) -> Option<String> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let secs = modified.elapsed().map_or(0, |d| d.as_secs());
    Some(match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    })
}

fn is_fullscreen(canvas: &Canvas<Window>) -> bool {
    canvas.window().fullscreen_state() != FullscreenType::Off
}

/// Where file dialogs send what was chosen.
type Picks = (
    mpsc::Sender<(Pick, PathBuf)>,
    mpsc::Receiver<(Pick, PathBuf)>,
);

/// Everything the main loop changes besides the game itself.
pub struct App {
    settings: Settings,
    bindings: Bindings,
    data_dir: PathBuf,
    slot: u8,
    paused: bool,
    message: Option<(String, Instant)>,
    menu: Menu,
    recent: Vec<PathBuf>,
    picks: Picks,
    debugger: Debugger,
    /// The colour table chosen by the settings.
    colours: Arc<Colours>,
    gamepads: Option<GamepadSubsystem>,
    /// The first gamepad connected, which drives player 1.
    gamepad: Option<Gamepad>,
    /// The window title last set.
    title: String,
    was_rewinding: bool,
    was_halted: bool,
}

impl App {
    /// Loads the settings and recent games, and the game in `path` if any
    /// (otherwise the menu opens).
    pub fn new(path: Option<&Path>, session: &mut Option<Session>, sdl: &sdl3::Sdl) -> Self {
        let data_dir = config::data_dir();
        // Shown on screen as well as printed: Windows release builds have
        // no console.
        let mut notes: Vec<String> = config::migrate_legacy_data_dir(&data_dir)
            .into_iter()
            .collect();
        let (settings, warnings) = config::load_settings(&data_dir);
        notes.extend(warnings);
        let (bindings, warnings) = Bindings::new(&settings);
        notes.extend(warnings.into_iter().map(|w| format!("settings: {w}")));
        let gamepads = sdl.gamepad().ok();
        let gamepad = gamepads.as_ref().and_then(|g| {
            let first = g.gamepads().ok()?.into_iter().next()?;
            g.open(first).ok()
        });
        let mut app = App {
            recent: config::load_recent(&data_dir),
            settings,
            bindings,
            data_dir,
            slot: 0,
            paused: false,
            message: None,
            menu: Menu::new(),
            picks: mpsc::channel(),
            debugger: Debugger::new(),
            colours: Arc::new(Colours::composite()),
            gamepads,
            gamepad,
            title: String::new(),
            was_rewinding: false,
            was_halted: false,
        };
        for note in notes {
            app.say(note);
        }
        app.load_colours(&mut None);
        if let Some(path) = path {
            app.load_game(session, path, None);
        }
        if session.is_none() {
            app.menu.show();
        }
        app
    }

    fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        eprintln!("{text}");
        self.message = Some((text, Instant::now()));
    }

    /// The message to show, if one is still current.
    fn current_message(&mut self) -> Option<&str> {
        if self
            .message
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > MESSAGE_TIME)
        {
            self.message = None;
        }
        self.message.as_ref().map(|(t, _)| t.as_str())
    }

    pub fn title(&self, session: Option<&Session>) -> String {
        match session {
            Some(s) if self.paused => {
                format!("{} — {} — paused — PostHu-SGX", s.name, s.system.model())
            }
            Some(s) => format!("{} — {} — PostHu-SGX", s.name, s.system.model()),
            None => "PostHu-SGX".to_string(),
        }
    }

    /// Writes the settings file and applies new bindings.
    fn settings_changed(&mut self) {
        if let Err(e) = config::save_settings(&self.data_dir, &self.settings) {
            self.say(e);
        }
        let (bindings, warnings) = Bindings::new(&self.settings);
        self.bindings = bindings;
        for w in warnings {
            self.say(w);
        }
    }

    /// Builds the colour table from the settings and gives it to the
    /// running game. A palette file that cannot be read falls back to
    /// composite, with a message.
    fn load_colours(&mut self, session: &mut Option<Session>) {
        let colours = match self.settings.colours {
            ColourSetting::Composite => Colours::composite(),
            ColourSetting::Rgb => Colours::rgb(),
            ColourSetting::File => {
                let read = match self.settings.palette_path(&self.data_dir) {
                    None => Err("no palette file chosen".to_string()),
                    Some(path) => std::fs::read(&path)
                        .map_err(|e| format!("{}: {e}", path.display()))
                        .and_then(|bytes| Colours::from_pal(&bytes)),
                };
                read.unwrap_or_else(|e| {
                    self.say(format!("palette file: {e}; using composite"));
                    Colours::composite()
                })
            }
        };
        let colours = if self.settings.japanese_tv {
            colours.as_japanese_tv(self.settings.japanese_tv_white)
        } else {
            colours
        };
        self.colours = Arc::new(colours);
        if let Some(s) = session {
            s.system.set_colours(self.colours.clone());
        }
    }

    fn load_game(&mut self, session: &mut Option<Session>, path: &Path, audio: Option<&Audio>) {
        if let Some(old) = session {
            old.save_bram();
        }
        match Session::load(path, &self.settings, &self.data_dir) {
            Ok(mut s) => {
                config::add_recent(&self.data_dir, &mut self.recent, path);
                s.system.set_colours(self.colours.clone());
                s.system.set_unlimited_sprites(!self.settings.sprite_limit);
                if self.settings.six_button == SixButtonSetting::Auto
                    && s.system.bus().joypad.six_button()
                {
                    self.say("6-button pad (this game supports it)");
                }
                *session = Some(s);
                self.paused = false;
                self.menu.close();
                if let Some(audio) = audio {
                    audio.clear();
                }
            }
            Err(msg) => self.say(msg),
        }
    }

    /// Opens a file dialog; the choice arrives through `picks`.
    fn pick_file(&mut self, pick: Pick, window: &Window) {
        let filters: &[DialogFileFilter] = match pick {
            Pick::Game => &[
                DialogFileFilter {
                    name: "PC Engine games",
                    pattern: "pce;sgx;cue;chd",
                },
                DialogFileFilter {
                    name: "All files",
                    pattern: "*",
                },
            ],
            Pick::SystemCard(_) => &[
                DialogFileFilter {
                    name: "System Card",
                    pattern: "pce",
                },
                DialogFileFilter {
                    name: "All files",
                    pattern: "*",
                },
            ],
            Pick::Palette => &[
                DialogFileFilter {
                    name: "Palette (512 colours)",
                    pattern: "pal",
                },
                DialogFileFilter {
                    name: "All files",
                    pattern: "*",
                },
            ],
        };
        let start = match pick {
            Pick::Game => self
                .recent
                .first()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf),
            Pick::SystemCard(_) | Pick::Palette => None,
        };
        let tx = self.picks.0.clone();
        let result = show_open_file_dialog(
            filters,
            start,
            false,
            window,
            Box::new(move |result, _| {
                if let Some(path) = result.ok().and_then(|p| p.into_iter().next()) {
                    let _ = tx.send((pick, path));
                }
            }),
        );
        if let Err(e) = result {
            self.say(e.to_string());
        }
    }

    fn handle_pick(
        &mut self,
        pick: Pick,
        path: PathBuf,
        session: &mut Option<Session>,
        audio: Option<&Audio>,
    ) {
        match pick {
            Pick::Game => self.load_game(session, &path, audio),
            Pick::SystemCard(us) => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if us {
                    self.settings.system_card_us = Some(path);
                } else {
                    self.settings.system_card = Some(path);
                }
                self.settings_changed();
                self.say(format!("System Card: {name}"));
            }
            Pick::Palette => {
                self.settings.palette_file = Some(path);
                self.settings.colours = ColourSetting::File;
                self.settings_changed();
                self.load_colours(session);
            }
        }
    }

    /// The menu's current page, with live values.
    fn menu_items(&self, session: Option<&Session>, fullscreen: bool) -> Vec<menu::Item> {
        let page = self.menu.page();
        let ages: Vec<Option<String>> = match (page, session) {
            (Page::Save | Page::Load, Some(s)) => (0..10).map(|n| age(&s.state_path(n))).collect(),
            _ => Vec::new(),
        };
        menu::items(
            page,
            &menu::View {
                settings: &self.settings,
                has_game: session.is_some(),
                fullscreen,
                slot: self.slot,
                slot_ages: &ages,
                recent: &self.recent,
            },
        )
    }

    /// Moves around the menu; returns true to quit.
    fn navigate(
        &mut self,
        nav: Nav,
        session: &mut Option<Session>,
        canvas: &mut Canvas<Window>,
        audio: Option<&Audio>,
    ) -> bool {
        let items = self.menu_items(session.as_ref(), is_fullscreen(canvas));
        match self.menu.navigate(nav, &items) {
            Some(action) => self.act(action, session, canvas, audio),
            None => false,
        }
    }

    /// A key or gamepad button chosen while binding; `None` cancels.
    fn finish_binding(&mut self, name: Option<String>) {
        if let Some((pad, i)) = self.menu.capture.take()
            && let Some(name) = name
        {
            self.settings.bind(pad, i, &name);
            self.settings_changed();
        }
    }
}
