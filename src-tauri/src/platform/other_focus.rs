//! Not done for systems other than Windows: VoiceFlow can't tell whether a text box has the keyboard there, so it types
//! as it always has and shows the words too.
use crate::focus::Text;

pub struct Probe;

impl Probe {
    pub fn new() -> Self {
        Probe
    }

    pub fn read(&mut self, _window: usize, _own_is_target: bool) -> Text {
        Text::Unknown
    }
}
