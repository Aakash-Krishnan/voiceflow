//! Systems VoiceFlow doesn't support yet: modifier-only shortcuts and mouse buttons are not watched.
use super::Sink;

pub fn start(_keyboard: Sink, _button: Sink) -> bool {
    false
}

pub fn ready() -> bool {
    false
}

pub fn release_for_typing() {}
