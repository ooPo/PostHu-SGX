//! Keyboard, gamepad, mouse and window events.

use super::App;
use crate::audio::Audio;
use crate::input;
use crate::menu::{Action, Nav};
use crate::session::Session;
use crate::video::{DebugWindow, Overlay};
use sdl3::event::{Event, WindowEvent};
use sdl3::gamepad::Button;
use sdl3::keyboard::{Keycode, Mod};
use sdl3::mouse::MouseButton;
use sdl3::render::Canvas;
use sdl3::video::Window;
use std::path::Path;

impl App {
    /// Handles one event; returns true to quit.
    pub fn event(
        &mut self,
        event: Event,
        session: &mut Option<Session>,
        canvas: &mut Canvas<Window>,
        audio: Option<&Audio>,
        overlay: &Overlay,
        debug_window: Option<&DebugWindow>,
    ) -> bool {
        if let Some(dw) = debug_window
            && event.get_window_id() == Some(dw.id())
        {
            self.debugger_event(event, session, dw);
            return false;
        }
        // Window points to output pixels, for the mouse.
        let point_scale = {
            let (w, _) = canvas.window().size();
            let (out_w, _) = canvas.output_size().unwrap_or((w, 0));
            out_w as f32 / w.max(1) as f32
        };
        match event {
            Event::Quit { .. } => true,
            Event::Window {
                win_event: WindowEvent::CloseRequested,
                ..
            } => true,
            // Binding a key or button.
            Event::KeyDown {
                scancode: Some(sc),
                keycode,
                repeat: false,
                ..
            } if self.menu.capture.is_some() => {
                let pad = self.menu.capture.is_some_and(|(pad, _)| pad);
                let cancel = keycode == Some(Keycode::Escape);
                if cancel || !pad {
                    self.finish_binding((!cancel).then(|| sc.name().to_string()));
                }
                false
            }
            Event::GamepadButtonDown { button, .. } if self.menu.capture.is_some() => {
                if self.menu.capture.is_some_and(|(pad, _)| pad) {
                    let name = input::pad_button_name(button).map(String::from);
                    if name.is_some() || input::is_menu_button(button) {
                        self.finish_binding(name);
                    }
                }
                false
            }
            // The menu.
            Event::KeyDown {
                keycode: Some(key),
                repeat,
                ..
            } if self.menu.open => {
                let nav = match key {
                    Keycode::Up => Some(Nav::Up),
                    Keycode::Down => Some(Nav::Down),
                    Keycode::Left => Some(Nav::Left),
                    Keycode::Right => Some(Nav::Right),
                    Keycode::Return | Keycode::KpEnter | Keycode::Space => Some(Nav::Accept),
                    Keycode::Escape | Keycode::Backspace => Some(Nav::Back),
                    _ => None,
                };
                match nav {
                    Some(nav) => self.navigate(nav, session, canvas, audio),
                    None if !repeat => {
                        self.hotkey(key, session, canvas, audio);
                        false
                    }
                    None => false,
                }
            }
            Event::GamepadButtonDown { button, .. } if self.menu.open => {
                let nav = match button {
                    Button::DPadUp => Some(Nav::Up),
                    Button::DPadDown => Some(Nav::Down),
                    Button::DPadLeft => Some(Nav::Left),
                    Button::DPadRight => Some(Nav::Right),
                    Button::South => Some(Nav::Accept),
                    Button::East => Some(Nav::Back),
                    b if input::is_menu_button(b) => {
                        self.act(Action::Resume, session, canvas, audio);
                        None
                    }
                    _ => None,
                };
                nav.is_some_and(|nav| self.navigate(nav, session, canvas, audio))
            }
            Event::MouseMotion { x, y, .. } if self.menu.open => {
                if let Some(row) = overlay.hit(x * point_scale, y * point_scale) {
                    self.menu.select(row);
                }
                false
            }
            Event::MouseButtonDown {
                mouse_btn, x, y, ..
            } if self.menu.open && self.menu.capture.is_none() => match mouse_btn {
                MouseButton::Left => match overlay.hit(x * point_scale, y * point_scale) {
                    Some(row) => {
                        self.menu.select(row);
                        self.navigate(Nav::Accept, session, canvas, audio)
                    }
                    None => false,
                },
                MouseButton::Right => self.navigate(Nav::Back, session, canvas, audio),
                _ => false,
            },
            // Playing.
            Event::KeyDown {
                keycode: Some(Keycode::Escape),
                ..
            } => {
                self.menu.show();
                false
            }
            Event::GamepadButtonDown { button, .. } if input::is_menu_button(button) => {
                self.menu.show();
                false
            }
            Event::KeyDown {
                keycode: Some(key),
                repeat: false,
                ..
            } => {
                self.hotkey(key, session, canvas, audio);
                false
            }
            Event::GamepadAdded { which, .. } if self.gamepad.is_none() => {
                self.gamepad = self.gamepads.as_ref().and_then(|g| g.open(which).ok());
                if self.gamepad.is_some() {
                    self.say("gamepad connected");
                }
                false
            }
            Event::GamepadRemoved { which, .. } => {
                if self.gamepad.as_ref().and_then(|g| g.id().ok()) == Some(which) {
                    self.gamepad = None;
                    self.say("gamepad disconnected");
                }
                false
            }
            Event::DropFile { filename, .. } => {
                self.load_game(session, Path::new(&filename), audio);
                false
            }
            _ => false,
        }
    }

    /// An event for the debugger's window.
    fn debugger_event(&mut self, event: Event, session: &mut Option<Session>, dw: &DebugWindow) {
        let system = session.as_mut().map(|s| &mut s.system);
        match event {
            Event::Window {
                win_event: WindowEvent::CloseRequested,
                ..
            }
            | Event::KeyDown {
                keycode: Some(Keycode::F12),
                repeat: false,
                ..
            } => self.debugger.hide(),
            Event::KeyDown {
                keycode: Some(key),
                keymod,
                ..
            } => {
                let shift = keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
                self.debugger.key(key, shift, system);
            }
            Event::MouseWheel {
                y,
                mouse_x,
                mouse_y,
                ..
            } => {
                let (x, py) = dw.to_surface(mouse_x, mouse_y);
                self.debugger
                    .wheel(x, py, y.round() as i32, system.map(|s| &*s));
            }
            Event::MouseButtonDown {
                mouse_btn: MouseButton::Left,
                x,
                y,
                ..
            } => {
                let (x, y) = dw.to_surface(x, y);
                self.debugger.click(x, y);
            }
            _ => {}
        }
    }
}
