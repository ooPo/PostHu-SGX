//! The in-window menu: pages of items, navigation, and drawing.
//!
//! Pages are rebuilt from the current state every frame ([`items`]), so
//! the values shown are always live. Choosing an item yields an
//! [`Action`] for the main loop; moving between pages is handled here.

use crate::config::{
    Aspect, ColourSetting, Filter, PAD_BUTTONS, RegionSetting, Scale, Settings, SixButtonSetting,
};
use crate::font::{ADVANCE, Font, GLYPH_H, Surface, text_width};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    Save,
    Load,
    Recent,
    Video,
    Controls,
    Keyboard,
    Gamepad,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opt {
    Scale,
    Aspect,
    Filter,
    Colours,
    JapaneseTv,
    SpriteLimit,
    SixButton,
    Multitap,
    Region,
    BackupRam,
    ArcadeCard,
    Rewind,
    RunAhead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Resume,
    Open,
    Page(Page),
    Recent(usize),
    SaveState(u8),
    LoadState(u8),
    Reset,
    Screenshot,
    /// Open or close the debugger window.
    Debugger,
    Toggle(Opt),
    Fullscreen,
    /// Wait for a key (false) or gamepad button (true) for a pad button.
    Bind(bool, usize),
    DefaultBindings(bool),
    /// Choose a System Card file: Japan (false) or USA (true).
    SystemCard(bool),
    /// Choose a `.pal` colour file.
    PaletteFile,
    Back,
    Quit,
    Nothing,
}

pub struct Item {
    pub label: String,
    pub value: String,
    pub action: Action,
}

fn item(label: impl Into<String>, value: impl Into<String>, action: Action) -> Item {
    Item {
        label: label.into(),
        value: value.into(),
        action,
    }
}

/// What the menu shows besides the settings.
pub struct View<'a> {
    pub settings: &'a Settings,
    pub has_game: bool,
    pub fullscreen: bool,
    pub slot: u8,
    /// How long ago each state slot was saved (None = empty); only needed
    /// for the save and load pages.
    pub slot_ages: &'a [Option<String>],
    pub recent: &'a [PathBuf],
}

pub fn title(page: Page) -> &'static str {
    match page {
        Page::Main => concat!("PostHu-SGX ", env!("CARGO_PKG_VERSION")),
        Page::Save => "Save state",
        Page::Load => "Load state",
        Page::Recent => "Recent games",
        Page::Video => "Video",
        Page::Controls => "Controls",
        Page::Keyboard => "Keyboard",
        Page::Gamepad => "Gamepad",
        Page::System => "System",
    }
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_stem().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The items of `page`.
pub fn items(page: Page, v: &View) -> Vec<Item> {
    let s = v.settings;
    let more = ">";
    let mut list = match page {
        Page::Main => {
            let mut l = Vec::new();
            if v.has_game {
                l.push(item("Resume", "", Action::Resume));
            }
            l.push(item("Open game...", "", Action::Open));
            l.push(item("Recent games", more, Action::Page(Page::Recent)));
            if v.has_game {
                l.push(item("Save state", more, Action::Page(Page::Save)));
                l.push(item("Load state", more, Action::Page(Page::Load)));
                l.push(item("Reset", "", Action::Reset));
                l.push(item("Screenshot", "", Action::Screenshot));
                l.push(item("Debugger", "F12", Action::Debugger));
            }
            l.push(item("Video", more, Action::Page(Page::Video)));
            l.push(item("Controls", more, Action::Page(Page::Controls)));
            l.push(item("System", more, Action::Page(Page::System)));
            l.push(item("Quit", "", Action::Quit));
            return l;
        }
        Page::Save | Page::Load => (0..10u8)
            .map(|n| {
                let age = v.slot_ages.get(usize::from(n)).cloned().flatten();
                let mark = if n == v.slot { "*" } else { " " };
                let value = age.unwrap_or_else(|| "empty".into());
                let action = if page == Page::Save {
                    Action::SaveState(n)
                } else {
                    Action::LoadState(n)
                };
                item(format!("Slot {n}{mark}"), value, action)
            })
            .collect(),
        Page::Recent if v.recent.is_empty() => vec![item("(none yet)", "", Action::Nothing)],
        Page::Recent => v
            .recent
            .iter()
            .enumerate()
            .map(|(i, p)| item(file_name(p), "", Action::Recent(i)))
            .collect(),
        Page::Video => vec![
            item(
                "Scale",
                match s.scale {
                    Scale::Fit => "fit",
                    Scale::Integer => "integer",
                },
                Action::Toggle(Opt::Scale),
            ),
            item(
                "Aspect",
                match s.aspect {
                    Aspect::Tv => "4:3",
                    Aspect::Square => "square pixels",
                },
                Action::Toggle(Opt::Aspect),
            ),
            item(
                "Filter",
                match s.filter {
                    Filter::Nearest => "sharp",
                    Filter::Linear => "smooth",
                    Filter::Crt => "CRT",
                },
                Action::Toggle(Opt::Filter),
            ),
            item(
                "Display",
                if s.japanese_tv {
                    "Japanese TV"
                } else {
                    "monitor"
                },
                Action::Toggle(Opt::JapaneseTv),
            ),
            item(
                "Signal",
                match s.colours {
                    ColourSetting::Composite => "composite",
                    ColourSetting::Rgb => "RGB",
                    ColourSetting::File => "palette file",
                },
                Action::Toggle(Opt::Colours),
            ),
            item(
                "Palette file",
                s.palette_file
                    .as_deref()
                    .map_or("not set".into(), file_name),
                Action::PaletteFile,
            ),
            item(
                "Sprite limit",
                on_off(s.sprite_limit),
                Action::Toggle(Opt::SpriteLimit),
            ),
            item("Fullscreen", on_off(v.fullscreen), Action::Fullscreen),
        ],
        Page::Controls => vec![
            item(
                "6-button pad",
                match s.six_button {
                    SixButtonSetting::Auto => "auto",
                    SixButtonSetting::On => "on",
                    SixButtonSetting::Off => "off",
                },
                Action::Toggle(Opt::SixButton),
            ),
            item(
                "Rewind (hold R)",
                on_off(s.rewind),
                Action::Toggle(Opt::Rewind),
            ),
            item(
                "Run-ahead",
                match s.run_ahead {
                    0 => "off".into(),
                    1 => "1 frame".into(),
                    n => format!("{n} frames"),
                },
                Action::Toggle(Opt::RunAhead),
            ),
            item(
                "Multitap",
                on_off(s.multitap),
                Action::Toggle(Opt::Multitap),
            ),
            item("Keyboard", more, Action::Page(Page::Keyboard)),
            item("Gamepad", more, Action::Page(Page::Gamepad)),
        ],
        Page::Keyboard | Page::Gamepad => {
            let pad = page == Page::Gamepad;
            let bound = if pad { &s.pad } else { &s.keys };
            let mut l: Vec<Item> = PAD_BUTTONS
                .iter()
                .enumerate()
                .map(|(i, (_, name, _))| {
                    let value = if bound[i].is_empty() {
                        "-".to_string()
                    } else {
                        bound[i].clone()
                    };
                    item(*name, value, Action::Bind(pad, i))
                })
                .collect();
            l.push(item("Restore defaults", "", Action::DefaultBindings(pad)));
            l
        }
        Page::System => {
            let card = |p: &Option<PathBuf>| p.as_deref().map_or("not set".into(), file_name);
            vec![
                item(
                    "Region",
                    match s.region {
                        RegionSetting::Auto => "auto",
                        RegionSetting::Japan => "Japan",
                        RegionSetting::Usa => "USA",
                    },
                    Action::Toggle(Opt::Region),
                ),
                item(
                    "Backup RAM",
                    on_off(s.backup_ram),
                    Action::Toggle(Opt::BackupRam),
                ),
                item(
                    "Arcade Card",
                    on_off(s.arcade_card),
                    Action::Toggle(Opt::ArcadeCard),
                ),
                item(
                    "System Card",
                    card(&s.system_card),
                    Action::SystemCard(false),
                ),
                item(
                    "System Card (USA)",
                    card(&s.system_card_us),
                    Action::SystemCard(true),
                ),
            ]
        }
    };
    list.push(item("Back", "", Action::Back));
    list
}

/// One step of menu navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    /// Left/right change a setting in place.
    Left,
    Right,
    Accept,
    Back,
}

pub struct Menu {
    pub open: bool,
    /// Pages entered, each with its selected row.
    stack: Vec<(Page, usize)>,
    /// Waiting for a key (false) or gamepad button (true) for a pad button.
    pub capture: Option<(bool, usize)>,
}

impl Menu {
    pub fn new() -> Self {
        Self {
            open: false,
            stack: vec![(Page::Main, 0)],
            capture: None,
        }
    }

    pub fn page(&self) -> Page {
        self.stack.last().expect("never empty").0
    }

    pub fn selected(&self) -> usize {
        self.stack.last().expect("never empty").1
    }

    pub fn select(&mut self, row: usize) {
        self.stack.last_mut().expect("never empty").1 = row;
    }

    pub fn show(&mut self) {
        self.open = true;
        self.stack.truncate(1);
        self.stack[0].1 = 0;
        self.capture = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.capture = None;
    }

    /// Applies `nav` to the page showing `items`. Page changes happen here;
    /// other choices are returned. Back from the first page returns
    /// [`Action::Resume`] (the caller ignores it when no game is loaded).
    pub fn navigate(&mut self, nav: Nav, items: &[Item]) -> Option<Action> {
        let n = items.len();
        let row = self.selected().min(n.saturating_sub(1));
        match nav {
            Nav::Up => self.select((row + n - 1) % n),
            Nav::Down => self.select((row + 1) % n),
            Nav::Left | Nav::Right => {
                if let Action::Toggle(_) | Action::Fullscreen = items[row].action {
                    return Some(items[row].action);
                }
            }
            Nav::Back => return self.back(),
            Nav::Accept => match items[row].action {
                Action::Page(page) => self.stack.push((page, 0)),
                Action::Back => return self.back(),
                Action::Bind(pad, i) => self.capture = Some((pad, i)),
                Action::Nothing => {}
                action => return Some(action),
            },
        }
        None
    }

    fn back(&mut self) -> Option<Action> {
        if self.stack.len() > 1 {
            self.stack.pop();
            None
        } else {
            Some(Action::Resume)
        }
    }
}

// --- drawing ------------------------------------------------------------------

/// Rows are this many pixels apart.
pub const ROW: i32 = 11;
const PAD: i32 = 6;

const DIM: u32 = 0xB000_0000;
const PANEL: u32 = 0xFF14_1A2C;
const EDGE: u32 = 0xFF46_5A96;
const HILITE: u32 = 0xFF2E_4C9C;
const TITLE: u32 = 0xFFFF_D25A;
const TEXT: u32 = 0xFFE6_E6EE;
const VALUE: u32 = 0xFF96_C3FF;
const HINT: u32 = 0xFF8C_8CA0;

/// `text` shortened to at most `max` characters by replacing its middle
/// with "..." (the end of a file name often tells files apart).
pub fn fit(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_string();
    }
    if max <= 3 {
        return ".".repeat(max);
    }
    let keep = max - 3;
    let tail = keep.div_ceil(2);
    let head = keep - tail;
    let mut out: String = chars[..head].iter().collect();
    out.push_str("...");
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// A row's label and value, shortened to fit in `max` characters with a
/// gap of `gap` between them. The value gets at least half the room.
fn fit_row(label: &str, value: &str, max: usize, gap: usize) -> (String, String) {
    let (l, v) = (label.chars().count(), value.chars().count());
    if v == 0 {
        return (fit(label, max), String::new());
    }
    if l + gap + v <= max {
        return (label.to_string(), value.to_string());
    }
    let room = max.saturating_sub(gap);
    let value_room = room.saturating_sub(l).max(room / 2).min(v);
    let value = fit(value, value_room);
    let label = fit(label, room - value.chars().count());
    (label, value)
}

/// Where each item was drawn, for mouse clicks: (x, y, w, h) per row.
pub type Hits = Vec<(i32, i32, i32, i32)>;

/// Draws the menu over the whole surface (dimming the game behind it).
pub fn draw(surface: &mut Surface, font: &Font, menu: &Menu, items: &[Item]) -> Hits {
    surface.fill(0, 0, surface.width, surface.height, DIM);
    let title = title(menu.page());
    let hint = match menu.capture {
        Some((false, i)) => format!("Press a key for {} (Esc cancels)", PAD_BUTTONS[i].1),
        Some((true, i)) => format!("Press a button for {} (Esc cancels)", PAD_BUTTONS[i].1),
        None => "Enter: choose  Esc: back".to_string(),
    };
    // The widest text that fits on the surface, in characters.
    let frame = 2 * PAD + 3 * ADVANCE + 4;
    let max_chars = ((surface.width - frame + 1) / ADVANCE).max(8) as usize;
    let hint = fit(&hint, max_chars);
    let rows: Vec<(String, String)> = items
        .iter()
        .map(|i| fit_row(&i.label, &i.value, max_chars, 3))
        .collect();
    let rows_w = rows
        .iter()
        .map(|(l, v)| text_width(l) + 3 * ADVANCE + text_width(v))
        .max()
        .unwrap_or(0);
    let inner_w = rows_w
        .max(text_width(title))
        .max(text_width(&hint))
        .max(28 * ADVANCE)
        .min(max_chars as i32 * ADVANCE);
    let w = inner_w + 2 * PAD + 3 * ADVANCE;
    let h = (items.len() as i32 + 4) * ROW + 2 * PAD;
    let x = ((surface.width - w) / 2).max(0);
    let y = ((surface.height - h) / 2).max(0);

    surface.fill(x - 1, y - 1, w + 2, h + 2, EDGE);
    surface.fill(x, y, w, h, PANEL);
    let left = x + PAD + 2 * ADVANCE;
    let right = x + w - PAD - ADVANCE;
    surface.text(font, left, y + PAD, title, TITLE);
    let mut hits = Vec::new();
    let top = y + PAD + 2 * ROW;
    let selected = menu.selected().min(items.len().saturating_sub(1));
    for (n, (label, value)) in rows.iter().enumerate() {
        let ry = top + n as i32 * ROW;
        let row = (x + 2, ry - 2, w - 4, ROW);
        if n == selected {
            surface.fill(row.0, row.1, row.2, row.3, HILITE);
            surface.text(font, x + PAD, ry, ">", TITLE);
        }
        surface.text(font, left, ry, label, TEXT);
        surface.text(font, right - text_width(value), ry, value, VALUE);
        hits.push(row);
    }
    let hint_y = top + (items.len() as i32 + 1) * ROW;
    let hint_color = if menu.capture.is_some() { TITLE } else { HINT };
    surface.text(font, left, hint_y, &hint, hint_color);
    hits
}

/// Draws a status message in the bottom-left corner.
pub fn draw_message(surface: &mut Surface, font: &Font, text: &str) {
    let max_chars = ((surface.width - 8 - 2 * PAD + 1) / ADVANCE).max(8) as usize;
    let text = &fit(text, max_chars);
    let w = text_width(text) + 2 * PAD;
    let h = GLYPH_H + 2 * PAD - 2;
    let y = surface.height - h - 4;
    surface.fill(4, y, w, h, 0xD000_0000);
    surface.text(font, 4 + PAD, y + PAD - 1, text, TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(settings: &Settings, has_game: bool) -> View<'_> {
        View {
            settings,
            has_game,
            fullscreen: false,
            slot: 0,
            slot_ages: &[],
            recent: &[],
        }
    }

    #[test]
    fn navigation_enters_pages_and_returns_actions() {
        let s = Settings::default();
        let v = view(&s, true);
        let mut m = Menu::new();
        m.show();
        let main = items(Page::Main, &v);
        assert_eq!(main[0].action, Action::Resume);
        assert_eq!(m.navigate(Nav::Up, &main), None);
        assert_eq!(
            main[m.selected()].action,
            Action::Quit,
            "wraps to the bottom"
        );
        // Down to Video, enter it.
        let video = main
            .iter()
            .position(|i| i.action == Action::Page(Page::Video))
            .unwrap();
        m.select(video);
        assert_eq!(m.navigate(Nav::Accept, &main), None);
        assert_eq!(m.page(), Page::Video);
        let page = items(Page::Video, &v);
        assert_eq!(
            m.navigate(Nav::Right, &page),
            Some(Action::Toggle(Opt::Scale))
        );
        assert_eq!(m.navigate(Nav::Back, &page), None);
        assert_eq!(m.page(), Page::Main);
        assert_eq!(m.navigate(Nav::Back, &main), Some(Action::Resume));
    }

    #[test]
    fn without_a_game_only_game_independent_items_show() {
        let s = Settings::default();
        let main = items(Page::Main, &view(&s, false));
        assert_eq!(main[0].action, Action::Open);
        assert!(
            !main
                .iter()
                .any(|i| matches!(i.action, Action::Reset | Action::Page(Page::Save)))
        );
    }

    #[test]
    fn binding_waits_for_input() {
        let s = Settings::default();
        let v = view(&s, true);
        let mut m = Menu::new();
        m.show();
        m.stack.push((Page::Keyboard, 4));
        let page = items(Page::Keyboard, &v);
        assert_eq!((page[4].label.as_str(), page[4].value.as_str()), ("I", "X"));
        assert_eq!(m.navigate(Nav::Accept, &page), None);
        assert_eq!(m.capture, Some((false, 4)));
    }

    #[test]
    fn long_text_is_shortened_in_the_middle() {
        assert_eq!(fit("short", 10), "short");
        assert_eq!(
            fit("[BIOS] Super CD-ROM System (Japan) (v3.0)", 20),
            "[BIOS] S...n) (v3.0)"
        );
        assert_eq!(fit("abcdef", 3), "...");
        let (l, v) = fit_row("System Card", &"x".repeat(80), 40, 3);
        assert_eq!((l.as_str(), v.chars().count()), ("System Card", 26));
        let (l, v) = fit_row(&"y".repeat(60), "on", 40, 3);
        assert_eq!((l.chars().count(), v.as_str()), (35, "on"));
    }

    #[test]
    fn long_system_card_names_stay_on_screen() {
        let s = Settings {
            system_card: Some(PathBuf::from(format!(
                "/b/{}.pce",
                "Very Long System Card Name ".repeat(6)
            ))),
            ..Settings::default()
        };
        let v = view(&s, true);
        let mut m = Menu::new();
        m.show();
        m.stack.push((Page::System, 0));
        for width in [320, 427, 200] {
            let mut surface = Surface::new();
            surface.reset(width, 240);
            let hits = draw(&mut surface, &Font::new(), &m, &items(Page::System, &v));
            for (x, _, w, _) in hits {
                assert!(x >= 0 && x + w <= width, "row {x}+{w} within {width}");
            }
        }
    }

    #[test]
    fn draws_within_the_surface() {
        let s = Settings::default();
        let v = view(&s, true);
        let mut m = Menu::new();
        m.show();
        let mut surface = Surface::new();
        surface.reset(320, 240);
        let page = items(Page::Main, &v);
        let hits = draw(&mut surface, &Font::new(), &m, &page);
        assert_eq!(hits.len(), page.len());
        let (_, y, _, h) = *hits.last().unwrap();
        assert!(y + h < 240, "fits in 240 lines");
    }
}
