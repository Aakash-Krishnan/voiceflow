//! Systems VoiceFlow doesn't support yet: it builds, copies to the clipboard and mutes nothing.
use crate::spot::Area;
use enigo::Key;

pub fn paste_keys() -> (Key, Key) {
    (Key::Control, Key::Unicode('v'))
}

pub fn private_set(clipboard: &mut arboard::Clipboard) -> arboard::Set<'_> {
    clipboard.set()
}

pub fn modifiers_down() -> bool {
    false
}

pub fn button_down() -> bool {
    false
}

pub fn full_screen(_screen: Area) -> bool {
    false
}

pub fn take_keyboard(_bar: usize) -> bool {
    false
}

pub fn give_keyboard(_window: usize) {}

pub fn has_keyboard(_bar: usize) -> bool {
    false
}

pub fn window_exists(_window: usize) -> bool {
    false
}

pub fn front_window() -> Option<(usize, bool)> {
    None
}

pub fn os_version() -> String {
    std::env::consts::OS.into()
}

pub fn reveal(_file: &std::path::Path) -> bool {
    false
}

pub struct Mute;

impl Mute {
    pub fn new() -> Option<Self> {
        None
    }
}
