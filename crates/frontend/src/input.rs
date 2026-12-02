//! Keyboard and gamepad bindings for the pad.

use crate::config::{PAD_BUTTONS, Settings, split_names};
use posthu_core::joypad::buttons;
use sdl3::gamepad::{Axis, Button, Gamepad};
use sdl3::keyboard::{KeyboardState, Scancode};

/// Left stick deflection that counts as a direction.
const STICK_THRESHOLD: i16 = 16_000;

/// Gamepad buttons that can be bound, by name. Guide and Right Stick are
/// left out: they open the menu.
pub const PAD_BUTTON_NAMES: [(&str, Button); 14] = [
    ("DPad Up", Button::DPadUp),
    ("DPad Down", Button::DPadDown),
    ("DPad Left", Button::DPadLeft),
    ("DPad Right", Button::DPadRight),
    ("South", Button::South),
    ("East", Button::East),
    ("West", Button::West),
    ("North", Button::North),
    ("Back", Button::Back),
    ("Start", Button::Start),
    ("Left Shoulder", Button::LeftShoulder),
    ("Right Shoulder", Button::RightShoulder),
    ("Left Stick", Button::LeftStick),
    ("Misc", Button::Misc1),
];

/// The name used in settings for a bindable gamepad button.
pub fn pad_button_name(button: Button) -> Option<&'static str> {
    PAD_BUTTON_NAMES
        .iter()
        .find(|(_, b)| *b == button)
        .map(|(n, _)| *n)
}

/// Gamepad buttons that open or close the menu.
pub fn is_menu_button(button: Button) -> bool {
    matches!(button, Button::Guide | Button::RightStick)
}

pub struct Bindings {
    keys: Vec<(Scancode, u16)>,
    pad: Vec<(Button, u16)>,
}

impl Bindings {
    /// Reads the bindings from the settings; unknown names are reported.
    pub fn new(settings: &Settings) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let mut keys = Vec::new();
        let mut pad = Vec::new();
        for (i, (name, _, bit)) in PAD_BUTTONS.iter().enumerate() {
            for key in split_names(&settings.keys[i]) {
                match Scancode::from_name(key) {
                    Some(sc) => keys.push((sc, *bit)),
                    None => warnings.push(format!("key_{name}: unknown key `{key}`")),
                }
            }
            for b in split_names(&settings.pad[i]) {
                match PAD_BUTTON_NAMES
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(b))
                {
                    Some((_, button)) => pad.push((*button, *bit)),
                    None => warnings.push(format!("pad_{name}: unknown gamepad button `{b}`")),
                }
            }
        }
        (Self { keys, pad }, warnings)
    }

    /// Whether `key` is bound to a pad button.
    pub fn uses_key(&self, key: Scancode) -> bool {
        self.keys.iter().any(|(k, _)| *k == key)
    }

    pub fn keyboard(&self, keys: &KeyboardState) -> u16 {
        self.keys
            .iter()
            .filter(|(key, _)| keys.is_scancode_pressed(*key))
            .fold(0, |pressed, (_, button)| pressed | button)
    }

    pub fn gamepad(&self, pad: &Gamepad) -> u16 {
        let mut pressed = self
            .pad
            .iter()
            .filter(|(b, _)| pad.button(*b))
            .fold(0, |pressed, (_, button)| pressed | button);
        let (x, y) = (pad.axis(Axis::LeftX), pad.axis(Axis::LeftY));
        if x < -STICK_THRESHOLD {
            pressed |= buttons::LEFT;
        }
        if x > STICK_THRESHOLD {
            pressed |= buttons::RIGHT;
        }
        if y < -STICK_THRESHOLD {
            pressed |= buttons::UP;
        }
        if y > STICK_THRESHOLD {
            pressed |= buttons::DOWN;
        }
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bindings_are_all_known() {
        let (b, warnings) = Bindings::new(&Settings::default());
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(b.keys.len(), 13, "Select has two keys");
        assert_eq!(b.pad.len(), 12);
        for (sc, _) in &b.keys {
            assert_eq!(
                Scancode::from_name(sc.name()),
                Some(*sc),
                "names round-trip"
            );
        }
    }
}
