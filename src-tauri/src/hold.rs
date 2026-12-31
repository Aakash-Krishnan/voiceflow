//! Push to talk with modifier keys only, such as Ctrl+Shift or Fn, which the shortcut plugin can't do. This is the
//! whole of the decision, as a pure state machine: keys and times go in, actions come out. The code in `platform/`
//! watches the keyboard and feeds it. It keeps which modifiers are down and nothing else: no key is recorded or logged.
//!
//! - Held alone for [`HOLD`] ms: push to talk, until one of them is let go.
//! - Tapped twice: hands-free, until tapped once more.
//! - Any other key or mouse button with them means another shortcut: nothing happens, or the dictation that just began
//!   is dropped, unless text has already been inserted.

/// How long the keys must be down to mean push to talk, in milliseconds. A shorter press is a tap.
pub const HOLD: u64 = 200;
/// The longest pause between the two taps of a double-tap.
pub const GAP: u64 = 400;

/// A key pressed this shortly before the chosen ones, and not let go, is part of the same shortcut. Not longer: some
/// keys never report their release, such as Play on many headsets, and must not block push to talk for good.
const TOGETHER: u64 = 700;

/// Kinds of modifier, as bits of a choice of keys. Bit `n` stands for the two physical keys at bits `2n` and `2n + 1`.
pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;
/// The Windows or Command key.
pub const SUPER: u8 = 8;
/// macOS only.
pub const FN: u8 = 16;

/// Physical keys, as bits of the set that is down.
pub const LCTRL: u16 = 1;
#[cfg(any(windows, test))]
pub const RCTRL: u16 = 1 << 1;
pub const LALT: u16 = 1 << 2;
#[cfg(windows)]
pub const RALT: u16 = 1 << 3;
pub const LSHIFT: u16 = 1 << 4;
#[cfg(any(windows, test))]
pub const RSHIFT: u16 = 1 << 5;
pub const LSUPER: u16 = 1 << 6;
#[cfg(windows)]
pub const RSUPER: u16 = 1 << 7;
#[cfg(any(target_os = "macos", test))]
pub const FNKEY: u16 = 1 << 8;

pub const DEFAULT: &str = if cfg!(target_os = "macos") { "Fn" } else { "Ctrl+Shift" };

/// The kinds of modifier among the physical keys.
pub fn kinds(keys: u16) -> u8 {
    (0..5).filter(|n| keys & (0b11 << (2 * n)) != 0).fold(0, |all, n| all | 1 << n)
}

/// The choice a shortcut such as "Ctrl+Shift" stands for, if it is modifiers only and they are enough: two or more,
/// or Fn on a Mac.
pub fn modifiers_only(shortcut: &str) -> Option<u8> {
    if shortcut == "Fn" {
        return cfg!(target_os = "macos").then_some(FN);
    }
    let mut chosen = 0;
    for name in shortcut.split('+') {
        let kind = match name {
            "Ctrl" => CTRL,
            "Alt" => ALT,
            "Shift" => SHIFT,
            "Super" => SUPER,
            _ => return None,
        };
        chosen |= kind;
    }
    (chosen.count_ones() >= 2).then_some(chosen)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    /// One physical modifier key, such as [`LCTRL`].
    Modifier(u16),
    Escape,
    /// Any other key, or a mouse button. Which one is of no interest.
    Other,
}

/// The dictation that is going on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Running {
    Idle,
    Hold,
    HandsFree,
    /// Recording has ended and the text is being written.
    Writing,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    /// Push to talk begins.
    Start,
    /// Push to talk ends.
    Finish,
    /// A double-tap.
    HandsFree,
    /// A tap while hands-free.
    StopHandsFree,
    /// The push to talk that just began was another shortcut after all: drop it silently.
    Abort,
    /// Escape.
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Reply {
    /// Keep this key event from the other apps.
    pub swallow: bool,
    /// Press a key that does nothing, so that letting the modifiers go doesn't open a menu or change the keyboard.
    pub mask: bool,
    pub action: Option<Action>,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum State {
    #[default]
    Idle,
    /// The chosen keys went down at this time, alone.
    Pending(u64),
    /// They went down at this time and are on their way up: a tap, if nothing else happens.
    Tapping(u64),
    /// Push to talk.
    Holding,
    /// Nothing more until all modifiers are up.
    Spent,
}

#[derive(Default)]
pub struct Machine {
    chosen: u8,
    /// The modifiers physically down.
    down: u16,
    /// Those among them that the system has been told are up.
    released: u16,
    state: State,
    /// Some text has been inserted during this push to talk.
    inserted: bool,
    escape: bool,
    last_tap: Option<u64>,
    /// When a key other than a modifier last went down, until one is let go. Not which one.
    other: Option<u64>,
}

impl Machine {
    /// The keys to watch for; 0 for none.
    pub fn choose(&mut self, chosen: u8) -> Option<Action> {
        if chosen == self.chosen {
            return None;
        }
        let action = (self.state == State::Holding).then_some(Action::Finish);
        self.chosen = chosen;
        self.state = if self.down == 0 { State::Idle } else { State::Spent };
        self.last_tap = None;
        action
    }

    /// Any modifier is down, so time and the mouse have to be watched.
    pub fn active(&self) -> bool {
        self.down != 0
    }

    /// The keys that are down as far as the system knows too.
    pub fn held(&self) -> u16 {
        self.down & !self.released
    }

    #[cfg(any(windows, test))]
    pub fn has_released(&self) -> bool {
        self.released != 0
    }

    fn matched(&self) -> bool {
        self.chosen != 0 && kinds(self.down) == self.chosen
    }

    /// Something other than the chosen keys happened.
    fn disqualify(&mut self) -> Option<Action> {
        self.last_tap = None;
        match self.state {
            State::Holding if self.inserted => None,
            State::Holding => {
                self.state = State::Spent;
                Some(Action::Abort)
            }
            State::Idle if self.down == 0 => None,
            _ => {
                self.state = State::Spent;
                None
            }
        }
    }

    pub fn key(&mut self, now: u64, key: Key, down: bool, running: Running) -> Reply {
        let mut reply = Reply::default();
        if !matches!(key, Key::Modifier(_)) {
            self.other = down.then_some(now);
        }
        match (key, down) {
            (Key::Modifier(bit), true) if self.down & bit != 0 => {
                // Auto-repeat would press a released key again.
                reply.swallow = self.released & bit != 0;
            }
            (Key::Modifier(bit), true) => {
                self.down |= bit;
                if self.chosen == 0 {
                } else if kinds(bit) & self.chosen == 0 || matches!(self.state, State::Tapping(_)) {
                    reply.action = self.disqualify();
                } else if self.state == State::Idle && self.matched() {
                    if self.other.is_some_and(|t| now - t <= TOGETHER) {
                        reply.action = self.disqualify();
                        return reply;
                    }
                    self.state = State::Pending(now);
                    // A tap that means something must not also change the keyboard layout or open a menu.
                    reply.mask = running == Running::HandsFree || self.last_tap.is_some_and(|t| now - t <= GAP);
                }
            }
            // Releases are never kept from the system: a key can't be left stuck down.
            (Key::Modifier(bit), false) => {
                self.released &= !bit;
                if self.down & bit == 0 {
                    return reply;
                }
                self.down &= !bit;
                if !self.matched() {
                    match self.state {
                        State::Pending(since) if now - since < HOLD => self.state = State::Tapping(since),
                        State::Pending(_) => self.state = State::Spent,
                        State::Holding => {
                            reply.action = Some(Action::Finish);
                            self.state = State::Spent;
                        }
                        _ => {}
                    }
                }
                if self.down == 0 {
                    if let State::Tapping(since) = self.state
                        && now - since < HOLD
                    {
                        reply.action = self.tap(now, since, running);
                    }
                    self.state = State::Idle;
                }
            }
            (Key::Escape, true) if self.escape => reply.swallow = true,
            (Key::Escape, true) if self.state == State::Holding || (running != Running::Idle && self.matched()) => {
                // Ctrl+Shift+Esc would open the Task Manager.
                self.escape = true;
                self.state = State::Spent;
                self.last_tap = None;
                reply.swallow = true;
                reply.action = Some(Action::Cancel);
            }
            (Key::Escape, false) => reply.swallow = std::mem::take(&mut self.escape),
            (Key::Escape | Key::Other, true) => reply.action = self.disqualify(),
            (Key::Other, false) => {}
        }
        reply
    }

    fn tap(&mut self, now: u64, since: u64, running: Running) -> Option<Action> {
        let last = self.last_tap.take();
        if running == Running::HandsFree {
            Some(Action::StopHandsFree)
        } else if last.is_some_and(|t| since - t <= GAP) {
            Some(Action::HandsFree)
        } else {
            self.last_tap = Some(now);
            None
        }
    }

    /// Time has passed. `other`: a mouse button is down.
    pub fn tick(&mut self, now: u64, other: bool, running: Running) -> Reply {
        let mut reply = Reply::default();
        if other {
            reply.action = self.disqualify();
        }
        match self.state {
            State::Pending(since) if now - since >= HOLD => {
                if running == Running::HandsFree {
                    // Only a tap ends hands-free: a long press is probably another shortcut.
                    self.state = State::Spent;
                    self.last_tap = None;
                } else {
                    self.state = State::Holding;
                    self.inserted = false;
                    self.last_tap = None;
                    reply.mask = true;
                    reply.action = Some(Action::Start);
                }
            }
            State::Tapping(since) if now - since >= HOLD => self.state = State::Spent,
            _ => {}
        }
        reply
    }

    /// Text is about to be inserted. Returns the keys the system must now be told are up, so that typing doesn't
    /// turn into shortcuts.
    pub fn typing(&mut self) -> u16 {
        if self.state != State::Holding {
            return 0;
        }
        self.inserted = true;
        let ours = (0..5).filter(|n| self.chosen & (1 << n) != 0).fold(0, |all, n| all | 0b11 << (2 * n));
        let keys = self.held() & ours;
        self.released |= keys;
        keys
    }

    /// The system says these keys are up, though their release never arrived.
    pub fn lost(&mut self, now: u64, keys: u16, running: Running) -> Option<Action> {
        let mut action = None;
        let gone = keys & self.held();
        // A release that went missing is no tap.
        if gone != 0 && matches!(self.state, State::Pending(_) | State::Tapping(_)) {
            self.state = State::Spent;
            self.last_tap = None;
        }
        for bit in (0..9).map(|n| 1 << n).filter(|bit| gone & bit != 0) {
            action = self.key(now, Key::Modifier(bit), false, running).action.or(action);
        }
        action
    }

    /// The keyboard was out of sight, such as behind the lock screen or while asleep: assume all keys are up.
    #[cfg(any(windows, test))]
    pub fn reset(&mut self) -> Option<Action> {
        let action = (self.state == State::Holding).then_some(Action::Finish);
        *self = Self { chosen: self.chosen, ..Default::default() };
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Running::{HandsFree, Idle, Writing};

    /// Drives a machine watching Ctrl+Shift.
    struct Keyboard {
        machine: Machine,
        now: u64,
        running: Running,
        done: Vec<Action>,
    }

    impl Keyboard {
        fn new() -> Self {
            let mut machine = Machine::default();
            machine.choose(CTRL | SHIFT);
            Self { machine, now: 1000, running: Idle, done: Vec::new() }
        }

        fn note(&mut self, reply: Reply) -> Reply {
            if let Some(action) = reply.action {
                self.done.push(action);
                self.running = match action {
                    Action::Start => Running::Hold,
                    Action::HandsFree => HandsFree,
                    _ => Idle,
                };
            }
            reply
        }

        /// Lets time pass, with a tick every 15 ms as the real timer does.
        fn wait(&mut self, ms: u64) {
            let end = self.now + ms;
            while self.now < end {
                self.now = end.min(self.now + 15);
                let reply = self.machine.tick(self.now, false, self.running);
                self.note(reply);
            }
        }

        fn event(&mut self, key: Key, down: bool) -> Reply {
            let reply = self.machine.key(self.now, key, down, self.running);
            self.note(reply)
        }

        fn down(&mut self, keys: &[u16]) {
            for &k in keys {
                self.event(Key::Modifier(k), true);
            }
        }

        fn up(&mut self, keys: &[u16]) {
            for &k in keys {
                self.event(Key::Modifier(k), false);
            }
        }

        fn tap(&mut self) {
            self.down(&[LCTRL, LSHIFT]);
            self.wait(80);
            self.up(&[LSHIFT, LCTRL]);
        }

        fn took(&mut self) -> Vec<Action> {
            std::mem::take(&mut self.done)
        }
    }

    use Action::{Abort, Cancel, Finish, Start, StopHandsFree};

    #[test]
    fn a_key_that_never_reports_its_release_does_not_block_push_to_talk() {
        let mut m = Machine::default();
        m.choose(CTRL | SHIFT);
        m.key(0, Key::Other, true, Running::Idle);
        m.key(5000, Key::Modifier(LCTRL), true, Running::Idle);
        m.key(5010, Key::Modifier(LSHIFT), true, Running::Idle);
        assert_eq!(m.tick(5010 + HOLD, false, Running::Idle).action, Some(Action::Start));
    }

    #[test]
    fn a_key_already_held_makes_it_another_shortcut() {
        for (released, expected) in [(false, None), (true, Some(Action::Start))] {
            let mut m = Machine::default();
            m.choose(CTRL | SHIFT);
            m.key(1000, Key::Other, true, Running::Idle);
            if released {
                m.key(1100, Key::Other, false, Running::Idle);
            }
            m.key(1200, Key::Modifier(LCTRL), true, Running::Idle);
            m.key(1210, Key::Modifier(LSHIFT), true, Running::Idle);
            assert_eq!(m.tick(1210 + HOLD, false, Running::Idle).action, expected);
        }
    }

    #[test]
    fn modifier_only_choices_need_two_keys() {
        assert_eq!(modifiers_only("Ctrl+Shift"), Some(CTRL | SHIFT));
        assert_eq!(modifiers_only("Alt+Super"), Some(ALT | SUPER));
        for no in ["Shift", "Ctrl", "Ctrl+Ctrl", "Ctrl+Shift+Space", "F8", ""] {
            assert_eq!(modifiers_only(no), None, "{no}");
        }
        assert_eq!(modifiers_only("Fn").is_some(), cfg!(target_os = "macos"));
        assert_eq!(kinds(RCTRL | LSHIFT), CTRL | SHIFT);
        assert_eq!(kinds(FNKEY), FN);
    }

    #[test]
    fn holding_starts_after_the_threshold_and_letting_go_finishes() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(HOLD - 1);
        assert_eq!(k.took(), []);
        k.wait(1); // the timer alone, with no new key event
        assert_eq!(k.took(), [Start]);
        k.wait(3000);
        k.up(&[LSHIFT]);
        assert_eq!(k.took(), [Finish]);
        k.up(&[LCTRL]);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn either_release_order_and_either_press_order() {
        for (press, release) in [([LSHIFT, LCTRL], LCTRL), ([LCTRL, LSHIFT], LCTRL), ([RSHIFT, RCTRL], RSHIFT)] {
            let mut k = Keyboard::new();
            k.down(&press);
            k.wait(300);
            k.up(&[release]);
            assert_eq!(k.took(), [Start, Finish], "{press:?}");
        }
    }

    #[test]
    fn left_and_right_keys_mix() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, RSHIFT]);
        k.wait(300);
        k.down(&[LSHIFT]);
        k.up(&[RSHIFT]); // Shift is still held
        assert_eq!(k.took(), [Start]);
        k.up(&[LSHIFT]);
        assert_eq!(k.took(), [Finish]);
    }

    #[test]
    fn auto_repeat_changes_nothing() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        for _ in 0..20 {
            k.wait(33);
            assert!(!k.event(Key::Modifier(LSHIFT), true).swallow);
        }
        assert_eq!(k.took(), [Start]);
    }

    #[test]
    fn one_tap_does_nothing() {
        let mut k = Keyboard::new();
        k.tap();
        k.wait(2000);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn a_double_tap_goes_hands_free_and_one_tap_ends_it() {
        let mut k = Keyboard::new();
        k.tap();
        k.wait(GAP);
        k.tap();
        assert_eq!(k.took(), [Action::HandsFree]);
        k.wait(5000);
        k.tap();
        assert_eq!(k.took(), [StopHandsFree]);
        // and the next tap is a first one again
        k.wait(100);
        k.tap();
        assert_eq!(k.took(), []);
    }

    #[test]
    fn taps_too_far_apart_are_two_single_taps() {
        let mut k = Keyboard::new();
        k.tap();
        k.wait(GAP + 1);
        k.tap();
        assert_eq!(k.took(), []);
    }

    #[test]
    fn very_fast_double_presses_work_without_a_tick() {
        let mut k = Keyboard::new();
        for _ in 0..2 {
            k.down(&[LCTRL, LSHIFT]);
            k.up(&[LCTRL, LSHIFT]);
        }
        assert_eq!(k.took(), [Action::HandsFree]);
    }

    #[test]
    fn a_tap_then_a_hold_is_push_to_talk() {
        let mut k = Keyboard::new();
        k.tap();
        k.wait(100);
        k.down(&[LCTRL, LSHIFT]);
        k.wait(500);
        k.up(&[LCTRL, LSHIFT]);
        assert_eq!(k.took(), [Start, Finish]);
    }

    #[test]
    fn a_long_hold_during_hands_free_does_not_end_it() {
        let mut k = Keyboard::new();
        k.running = HandsFree;
        k.down(&[LCTRL, LSHIFT]);
        k.wait(600);
        k.up(&[LCTRL, LSHIFT]);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn another_key_before_the_threshold_leaves_it_alone() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(50);
        assert_eq!(k.event(Key::Other, true), Reply::default()); // reaches the app
        k.wait(1000);
        k.up(&[LCTRL, LSHIFT]);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn a_shortcut_typed_quickly_is_no_tap() {
        let mut k = Keyboard::new();
        k.tap();
        k.down(&[LCTRL, LSHIFT]);
        k.event(Key::Other, true);
        k.event(Key::Other, false);
        k.up(&[LCTRL, LSHIFT]);
        k.tap();
        assert_eq!(k.took(), []);
    }

    #[test]
    fn another_key_after_the_threshold_drops_the_dictation() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        let reply = k.event(Key::Other, true);
        assert!(!reply.swallow);
        assert_eq!(k.took(), [Start, Abort]);
        k.up(&[LCTRL, LSHIFT]);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn a_mouse_button_counts_as_another_key() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        let reply = k.machine.tick(k.now, true, k.running);
        k.note(reply);
        assert_eq!(k.took(), [Start, Abort]);
    }

    #[test]
    fn keys_after_text_was_inserted_are_ignored() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        k.machine.typing();
        k.event(Key::Other, true);
        k.down(&[LALT]);
        assert_eq!(k.took(), [Start]);
        k.up(&[LSHIFT]);
        assert_eq!(k.took(), [Finish]);
    }

    #[test]
    fn a_key_already_down_stops_it_from_starting() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        let reply = k.machine.tick(k.now + HOLD, true, Idle);
        k.note(reply);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn an_extra_modifier_disqualifies() {
        // before, between and after the chosen keys, and after the threshold
        for (keys, wait) in [([LALT, LCTRL, LSHIFT], 0), ([LCTRL, LALT, LSHIFT], 0), ([LCTRL, LSHIFT, LSUPER], 100)] {
            let mut k = Keyboard::new();
            k.down(&keys[..2]);
            k.wait(wait);
            k.down(&keys[2..]);
            k.wait(500);
            // letting the extra key go must not start it late
            k.up(&[keys[2], LALT]);
            k.wait(500);
            k.up(&[LCTRL, LSHIFT]);
            assert_eq!(k.took(), [], "{keys:?}");
        }
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        k.down(&[LALT]);
        assert_eq!(k.took(), [Start, Abort]);
    }

    #[test]
    fn escape_cancels_while_the_keys_are_held() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        assert!(k.event(Key::Escape, true).swallow);
        assert!(k.event(Key::Escape, true).swallow); // repeat
        assert!(k.event(Key::Escape, false).swallow);
        assert_eq!(k.took(), [Start, Cancel]);
        k.up(&[LCTRL, LSHIFT]);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn escape_with_the_keys_cancels_hands_free_and_writing() {
        for running in [HandsFree, Writing] {
            let mut k = Keyboard::new();
            k.running = running;
            k.down(&[LCTRL, LSHIFT]);
            assert!(k.event(Key::Escape, true).swallow);
            assert_eq!(k.took(), [Cancel]);
        }
    }

    #[test]
    fn escape_is_left_alone_when_nothing_is_dictating() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        assert!(!k.event(Key::Escape, true).swallow); // the Task Manager
        assert!(!k.event(Key::Escape, false).swallow);
        k.wait(500);
        assert_eq!(k.took(), []);
    }

    #[test]
    fn typing_releases_the_held_keys_once_and_swallows_their_repeats() {
        let mut k = Keyboard::new();
        assert_eq!(k.machine.typing(), 0);
        k.down(&[LCTRL, RSHIFT]);
        k.wait(400);
        assert_eq!(k.machine.typing(), LCTRL | RSHIFT);
        assert_eq!(k.machine.typing(), 0);
        assert!(k.event(Key::Modifier(RSHIFT), true).swallow);
        // the system says they are up: that is our doing, not a lost release
        assert_eq!(k.machine.lost(k.now, LCTRL | RSHIFT, k.running), None);
        // releases always get through, and finish
        assert!(!k.event(Key::Modifier(RSHIFT), false).swallow);
        assert_eq!(k.took(), [Start, Finish]);
        // still held, still not to be pressed again
        assert!(k.event(Key::Modifier(LCTRL), true).swallow);
        assert!(!k.event(Key::Modifier(LCTRL), false).swallow);
        // a new press is a real one
        assert!(!k.event(Key::Modifier(LCTRL), true).swallow);
    }

    #[test]
    fn a_tap_is_not_released_for_typing() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        assert_eq!(k.machine.typing(), 0);
    }

    #[test]
    fn a_release_that_never_arrives_still_finishes() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        assert_eq!(k.machine.lost(k.now, LSHIFT, k.running), Some(Finish));
        assert_eq!(k.machine.lost(k.now, LCTRL, k.running), None);
        assert!(!k.machine.active());
        // a lost release is no tap
        k.down(&[LCTRL, LSHIFT]);
        k.machine.lost(k.now, LCTRL | LSHIFT, Idle);
        k.tap();
        assert_eq!(k.took(), [Start]);
    }

    #[test]
    fn locking_the_screen_resets_everything() {
        let mut k = Keyboard::new();
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        k.machine.typing();
        assert_eq!(k.machine.reset(), Some(Finish));
        assert!(!k.machine.active() && !k.machine.has_released());
        k.down(&[LCTRL, LSHIFT]);
        k.wait(400);
        assert_eq!(k.took(), [Start, Start]);
    }

    #[test]
    fn pausing_stops_the_watching_and_nothing_else() {
        let mut k = Keyboard::new();
        assert_eq!(k.machine.choose(0), None);
        k.down(&[LCTRL, LSHIFT]);
        k.wait(500);
        k.up(&[LCTRL, LSHIFT]);
        assert_eq!(k.took(), []);
        k.machine.choose(CTRL | SHIFT);
        k.down(&[LCTRL, LSHIFT]);
        k.wait(500);
        assert_eq!(k.machine.choose(0), Some(Finish));
    }

    #[test]
    fn fn_alone_works_like_any_other_choice() {
        let mut k = Keyboard::new();
        k.machine.choose(FN);
        k.down(&[FNKEY]);
        k.wait(400);
        k.up(&[FNKEY]);
        assert_eq!(k.took(), [Start, Finish]);
    }

    #[test]
    fn only_meaningful_presses_are_masked() {
        let mut k = Keyboard::new();
        // a lone tap keeps doing what Windows does with it
        k.down(&[LCTRL]);
        assert!(!k.event(Key::Modifier(LSHIFT), true).mask);
        k.up(&[LSHIFT, LCTRL]);
        k.down(&[LCTRL]);
        assert!(k.event(Key::Modifier(LSHIFT), true).mask); // second tap
        k.up(&[LSHIFT, LCTRL]);
        k.running = Idle;
        k.wait(GAP * 2);
        k.down(&[LCTRL, LSHIFT]);
        assert!(k.machine.tick(k.now + HOLD, false, Idle).mask); // push to talk
    }
}
