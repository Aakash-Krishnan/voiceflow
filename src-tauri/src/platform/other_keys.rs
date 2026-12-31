//! Systems VoiceFlow doesn't support yet: modifier-only shortcuts are not watched.
use super::Sink;

pub fn start(_sink: Sink) -> bool {
    false
}

pub fn ready() -> bool {
    false
}

pub fn release_for_typing() {}
