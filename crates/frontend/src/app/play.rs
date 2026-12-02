//! Running the game for one displayed frame, and drawing it.

use super::{App, is_fullscreen};
use crate::audio::Audio;
use crate::config::Filter;
use crate::menu;
use crate::session::Session;
use crate::video::{DebugWindow, Layers, display_rect};
use sdl3::gamepad::Axis;
use sdl3::keyboard::{KeyboardState, Scancode};
use sdl3::pixels::Color;
use sdl3::render::Canvas;
use sdl3::video::Window;

/// Frames emulated per displayed frame while fast-forwarding.
const FAST_FORWARD_FRAMES: usize = 4;
/// How often backup RAM is written to disk when it has changed.
const BRAM_SAVE_INTERVAL: u64 = 120;
/// How often a state is recorded for rewinding (in frames). Rewinding
/// steps back one recorded state per displayed frame, so it runs at this
/// many times normal speed.
const REWIND_EVERY: u64 = 2;
/// Left-trigger travel that counts as held, for rewinding.
const TRIGGER_THRESHOLD: i16 = 16_000;

/// What one displayed frame did, for pacing.
pub struct Frame {
    /// The game ran (not paused, in the menu or halted by the debugger).
    pub running: bool,
    pub fast: bool,
    pub rewinding: bool,
}

impl App {
    /// Work between events and the next frame: files chosen in dialogs,
    /// the menu when no game is loaded, and the debugger's window.
    pub fn update(
        &mut self,
        session: &mut Option<Session>,
        audio: Option<&Audio>,
        video: &sdl3::VideoSubsystem,
        debug_window: &mut Option<DebugWindow>,
    ) {
        while let Ok((pick, path)) = self.picks.1.try_recv() {
            self.handle_pick(pick, path, session, audio);
        }
        if session.is_none() && !self.menu.open {
            self.menu.show();
        }
        if self.debugger.open != debug_window.is_some() {
            *debug_window = None;
            if self.debugger.open {
                match DebugWindow::open(video) {
                    Ok(w) => *debug_window = Some(w),
                    Err(e) => {
                        self.say(format!("no debugger window: {e}"));
                        self.debugger.hide();
                    }
                }
            }
        }
        if self.debugger.halted != self.was_halted {
            self.was_halted = self.debugger.halted;
            if let Some(audio) = audio {
                audio.clear();
            }
        }
    }

    /// Runs the game for one displayed frame: one emulated frame, several
    /// when fast-forwarding, or one step back when rewinding. `focused` is
    /// whether the game's window has the keyboard.
    pub fn step(
        &mut self,
        session: &mut Option<Session>,
        keys: &KeyboardState,
        focused: bool,
        audio: Option<&Audio>,
    ) -> Frame {
        let fast = keys.is_scancode_pressed(Scancode::Tab) && !self.menu.open;
        let running = session.is_some() && !self.paused && !self.menu.open && !self.debugger.halted;
        let rewind_held = self.settings.rewind
            && ((keys.is_scancode_pressed(Scancode::R) && !self.bindings.uses_key(Scancode::R))
                || self
                    .gamepad
                    .as_ref()
                    .is_some_and(|g| g.axis(Axis::TriggerLeft) > TRIGGER_THRESHOLD));
        let rewinding = running && rewind_held;
        if rewinding
            && !self.was_rewinding
            && let Some(audio) = audio
        {
            audio.clear();
        }
        self.was_rewinding = rewinding;
        if let Some(s) = session.as_mut() {
            s.system.set_trace(self.debugger.open);
        }
        if let Some(s) = session.as_mut().filter(|_| running) {
            if rewinding {
                // Step back one recorded state and show its next frame.
                if let Some(state) = s.rewind.pop() {
                    let state = state.to_vec();
                    if s.system.load_state(&state).is_ok() {
                        s.system.set_pad(0, 0);
                        s.system.run_frame();
                    }
                }
            } else {
                // Keys typed into the debugger window don't press buttons.
                let keyboard = if focused {
                    self.bindings.keyboard(keys)
                } else {
                    0
                };
                let pressed = keyboard
                    | self
                        .gamepad
                        .as_ref()
                        .map_or(0, |g| self.bindings.gamepad(g));
                s.system.set_pad(0, pressed);
                // Run-ahead is left out while fast-forwarding (nothing to
                // gain) and with the debugger open (its breakpoints and
                // frame log should see only real frames).
                let ahead = if fast || self.debugger.open {
                    0
                } else {
                    self.settings.run_ahead
                };
                for _ in 0..if fast { FAST_FORWARD_FRAMES } else { 1 } {
                    if self.settings.rewind && s.system.frame_count() % REWIND_EVERY == 0 {
                        s.rewind.push(s.system.save_state());
                    }
                    if ahead > 0 {
                        s.run_frame_ahead(ahead);
                    } else if self.debugger.run_frame(&mut s.system) {
                        break;
                    }
                }
            }
            if s.system.frame_count() % BRAM_SAVE_INTERVAL == 0 {
                s.save_bram();
            }
        }
        Frame {
            running,
            fast,
            rewinding,
        }
    }

    /// Draws the game, the menu and any message, and the debugger's window.
    pub fn draw(
        &mut self,
        session: Option<&Session>,
        rewinding: bool,
        canvas: &mut Canvas<Window>,
        layers: &mut Layers,
        debug_window: Option<&mut DebugWindow>,
    ) -> Result<(), String> {
        let Layers {
            screen,
            crt,
            overlay,
        } = layers;
        let title = self.title(session);
        if title != self.title {
            let _ = canvas.window_mut().set_title(&title);
            self.title = title;
        }
        let out = canvas.output_size().map_err(|e| e.to_string())?;
        canvas.set_draw_color(Color::RGB(0, 0, 0));
        canvas.clear();
        if let Some(s) = session {
            let frame_size = (s.system.frame().width(), s.system.frame().height());
            let rect = display_rect(out, frame_size, &self.settings);
            let texture = screen.upload(&s.system, self.settings.filter)?;
            if self.settings.filter == Filter::Crt {
                crt.draw(canvas, texture, rect, frame_size.1)?;
            } else {
                canvas
                    .copy(&*texture, None, rect)
                    .map_err(|e| e.to_string())?;
            }
        }
        let message = if rewinding {
            let at_start = session.is_some_and(|s| s.rewind.is_empty());
            Some(
                if at_start {
                    "<< rewind: no further"
                } else {
                    "<< rewind"
                }
                .to_string(),
            )
        } else {
            self.current_message().map(String::from)
        };
        if self.menu.open || message.is_some() {
            overlay.begin(out);
            overlay.hits.clear();
            if self.menu.open {
                let items = self.menu_items(session, is_fullscreen(canvas));
                overlay.hits = menu::draw(&mut overlay.surface, &overlay.font, &self.menu, &items);
            }
            if let Some(text) = &message {
                menu::draw_message(&mut overlay.surface, &overlay.font, text);
            }
            overlay.present(canvas)?;
        }
        canvas.present();
        if let Some(dw) = debug_window {
            dw.present(
                &mut self.debugger,
                &overlay.font,
                session.map(|s| &s.system),
            )?;
        }
        Ok(())
    }
}
