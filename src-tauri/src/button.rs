//! Push to talk with a mouse button, as a pure state machine like `hold.rs`: presses and times go in, actions come out.
//! The code in `platform/` watches the mouse and feeds it.
//!
//! - Held for [`HOLD`] ms: push to talk, until it is let go.
//! - Clicked twice: hands-free, until clicked once more.
//! - Clicked once while nothing is dictating: nothing.
//!
//! A press that is kept from the other apps has its release kept from them too, whatever happens in between.
use crate::hold::{Action, GAP, HOLD, Running};

/// The buttons that can be chosen; [`OFF`] for none, and for any other button.
pub const OFF: u8 = 0;
pub const MIDDLE: u8 = 1;
/// The first side button.
pub const BACK: u8 = 2;
/// The second side button.
pub const FORWARD: u8 = 3;

/// The button a setting stands for. None if it isn't one.
pub fn code(setting: &str) -> Option<u8> {
    match setting {
        "" => Some(OFF),
        "middle" => Some(MIDDLE),
        "back" => Some(BACK),
        "forward" => Some(FORWARD),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Reply {
    /// Keep this event from the other apps.
    pub swallow: bool,
    pub action: Option<Action>,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum State {
    /// Nothing is under way. The button may still be down, with nothing more to come of it.
    #[default]
    Idle,
    /// Pressed at this time.
    Pending(u64),
    /// Push to talk.
    Holding,
}

#[derive(Default)]
pub struct Machine {
    chosen: u8,
    /// The buttons whose press was kept from the other apps, until their release: bit `n` for button `n`. More than one
    /// if another was chosen while the first was down.
    kept: u8,
    state: State,
    last_click: Option<u64>,
}

impl Machine {
    /// The button to watch for; [`OFF`] for none.
    pub fn choose(&mut self, chosen: u8) -> Option<Action> {
        if chosen == self.chosen {
            return None;
        }
        self.chosen = chosen;
        self.lost()
    }

    /// The mouse has to be watched: a button is chosen, or a release is still to be kept from the other apps.
    #[cfg(any(windows, test))]
    pub fn watching(&self) -> bool {
        self.chosen != OFF || self.kept != 0
    }

    /// Time has to be watched.
    pub fn waiting(&self) -> bool {
        self.state != State::Idle
    }

    /// The button watched for, which is the one that is down while time has to be watched.
    #[cfg(target_os = "macos")]
    pub fn chosen(&self) -> u8 {
        self.chosen
    }

    pub fn press(&mut self, now: u64, button: u8, running: Running) -> Reply {
        let mut reply = Reply::default();
        if button == OFF {
            return reply;
        }
        // Pressed again without having been let go: the release was never seen.
        let bit = 1 << button;
        if self.kept & bit != 0 {
            if button == self.chosen {
                reply.action = self.lost();
            }
            self.kept &= !bit;
        }
        if button == self.chosen {
            self.kept |= bit;
            reply.swallow = true;
            // While the keyboard's push to talk is on, the button adds nothing, and must not end it.
            self.state = if running == Running::Hold { State::Idle } else { State::Pending(now) };
        }
        reply
    }

    pub fn release(&mut self, now: u64, button: u8, running: Running) -> Reply {
        let mut reply = Reply::default();
        if button == OFF || self.kept & (1 << button) == 0 {
            return reply;
        }
        self.kept &= !(1 << button);
        reply.swallow = true;
        // One chosen before: what it began ended when the choice changed.
        if button != self.chosen {
            return reply;
        }
        match std::mem::take(&mut self.state) {
            State::Pending(since) if now - since < HOLD => reply.action = self.click(now, since, running),
            State::Holding => reply.action = Some(Action::Finish),
            _ => {}
        }
        reply
    }

    fn click(&mut self, now: u64, since: u64, running: Running) -> Option<Action> {
        let last = self.last_click.take();
        match running {
            Running::Hold => None,
            Running::HandsFree => Some(Action::StopHandsFree),
            _ if last.is_some_and(|t| since - t <= GAP) => Some(Action::HandsFree),
            _ => {
                self.last_click = Some(now);
                None
            }
        }
    }

    /// Time has passed.
    pub fn tick(&mut self, now: u64, running: Running) -> Option<Action> {
        let State::Pending(since) = self.state else { return None };
        if now - since < HOLD {
            return None;
        }
        self.last_click = None;
        // Only a click ends hands-free, and a push to talk that is on already is left to whoever began it.
        if matches!(running, Running::HandsFree | Running::Hold) {
            self.state = State::Idle;
            return None;
        }
        self.state = State::Holding;
        Some(Action::Start)
    }

    /// The release may never be seen, such as behind the lock screen or while asleep: end what is under way. Should it
    /// come after all, it is still kept from the other apps.
    pub fn lost(&mut self) -> Option<Action> {
        self.last_click = None;
        (std::mem::take(&mut self.state) == State::Holding).then_some(Action::Finish)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::{Finish, HandsFree as Double, Start, StopHandsFree};
    use Running::{HandsFree, Hold, Idle, Writing};

    struct Mouse {
        machine: Machine,
        now: u64,
        running: Running,
        done: Vec<Action>,
    }

    impl Mouse {
        fn new() -> Self {
            let mut machine = Machine::default();
            machine.choose(BACK);
            Self { machine, now: 1000, running: Idle, done: Vec::new() }
        }

        fn note(&mut self, action: Option<Action>) {
            if let Some(action) = action {
                self.done.push(action);
                self.running = match action {
                    Start => Hold,
                    Double => HandsFree,
                    _ => Idle,
                };
            }
        }

        fn wait(&mut self, ms: u64) {
            let end = self.now + ms;
            while self.now < end {
                self.now = end.min(self.now + 15);
                let action = self.machine.tick(self.now, self.running);
                self.note(action);
            }
        }

        fn press(&mut self) -> bool {
            let reply = self.machine.press(self.now, BACK, self.running);
            self.note(reply.action);
            reply.swallow
        }

        fn release(&mut self) -> bool {
            let reply = self.machine.release(self.now, BACK, self.running);
            self.note(reply.action);
            reply.swallow
        }

        fn click(&mut self) {
            assert!(self.press());
            self.wait(80);
            assert!(self.release());
        }

        fn took(&mut self) -> Vec<Action> {
            std::mem::take(&mut self.done)
        }
    }

    #[test]
    fn settings_name_the_buttons() {
        let codes = ["", "middle", "back", "forward", "left"].map(code);
        assert_eq!(codes, [Some(OFF), Some(MIDDLE), Some(BACK), Some(FORWARD), None]);
    }

    #[test]
    fn holding_starts_after_the_threshold_and_letting_go_finishes() {
        let mut m = Mouse::new();
        assert!(m.press());
        m.wait(HOLD - 1);
        assert_eq!(m.took(), []);
        m.wait(1);
        assert_eq!(m.took(), [Start]);
        m.wait(3000);
        assert!(m.release());
        assert_eq!(m.took(), [Finish]);
    }

    #[test]
    fn one_click_does_nothing() {
        let mut m = Mouse::new();
        m.click();
        m.wait(2000);
        assert_eq!(m.took(), []);
    }

    #[test]
    fn a_double_click_goes_hands_free_and_one_click_ends_it() {
        let mut m = Mouse::new();
        m.click();
        m.wait(GAP);
        m.click();
        assert_eq!(m.took(), [Double]);
        m.wait(5000);
        m.click();
        assert_eq!(m.took(), [StopHandsFree]);
        m.wait(100);
        m.click();
        assert_eq!(m.took(), []);
    }

    #[test]
    fn clicks_too_far_apart_are_two_single_clicks() {
        let mut m = Mouse::new();
        m.click();
        m.wait(GAP + 1);
        m.click();
        assert_eq!(m.took(), []);
    }

    #[test]
    fn a_click_then_a_hold_is_push_to_talk() {
        let mut m = Mouse::new();
        m.click();
        m.wait(100);
        m.press();
        m.wait(500);
        m.release();
        assert_eq!(m.took(), [Start, Finish]);
    }

    #[test]
    fn a_long_press_does_not_end_hands_free() {
        let mut m = Mouse::new();
        m.running = HandsFree;
        m.press();
        m.wait(600);
        assert!(m.release());
        assert_eq!(m.took(), []);
    }

    #[test]
    fn it_can_start_while_the_last_dictation_is_being_written() {
        let mut m = Mouse::new();
        m.running = Writing;
        m.press();
        m.wait(500);
        assert_eq!(m.took(), [Start]);
    }

    #[test]
    fn the_keyboards_push_to_talk_is_neither_joined_nor_ended() {
        let mut m = Mouse::new();
        m.running = Hold; // the keys are held
        assert!(m.press()); // still ours: the app must not see it
        m.wait(500);
        assert!(m.release());
        m.click();
        m.click();
        assert_eq!(m.took(), []);
        // the keys went down and started after the button did
        m.running = Idle;
        m.press();
        m.wait(100);
        m.running = Hold;
        m.wait(500);
        assert!(m.release());
        assert_eq!(m.took(), []);
    }

    #[test]
    fn other_buttons_are_left_alone() {
        let mut m = Mouse::new();
        for button in [OFF, MIDDLE, FORWARD] {
            assert_eq!(m.machine.press(m.now, button, Idle), Reply::default());
            assert_eq!(m.machine.release(m.now, button, Idle), Reply::default());
        }
        // nor does one of them interrupt ours
        m.press();
        m.wait(300);
        m.machine.press(m.now, MIDDLE, Hold);
        m.machine.release(m.now, MIDDLE, Hold);
        m.release();
        assert_eq!(m.took(), [Start, Finish]);
    }

    #[test]
    fn a_release_that_was_missed_is_still_kept_if_it_comes() {
        let mut m = Mouse::new();
        m.press();
        m.wait(500);
        let action = m.machine.lost();
        m.note(action);
        assert_eq!(m.took(), [Start, Finish]);
        assert!(!m.machine.waiting());
        m.wait(500);
        assert!(m.release());
        assert_eq!(m.took(), []);
    }

    #[test]
    fn pressing_again_ends_a_dictation_whose_release_was_never_seen() {
        let mut m = Mouse::new();
        m.press();
        m.wait(500);
        assert!(m.press());
        assert_eq!(m.took(), [Start, Finish]);
        assert!(m.release());
        assert_eq!(m.took(), []);
    }

    #[test]
    fn turning_it_off_while_down_finishes_and_keeps_the_release() {
        for chosen in [OFF, FORWARD] {
            let mut m = Mouse::new();
            m.press();
            m.wait(500);
            let action = m.machine.choose(chosen);
            m.note(action);
            assert_eq!(m.took(), [Start, Finish]);
            assert!(m.machine.watching());
            assert!(m.release());
            assert_eq!(m.machine.watching(), chosen != OFF);
            // the old button does its own job again
            assert!(!m.press());
            assert!(!m.release());
        }
    }

    #[test]
    fn a_second_button_chosen_during_a_hold_loses_neither_release() {
        let mut m = Mouse::new();
        m.press();
        m.wait(500);
        let action = m.machine.choose(FORWARD);
        m.note(action);
        assert!(m.machine.press(m.now, FORWARD, m.running).swallow);
        // the old one's release is still kept, and does not end what the new one began
        assert!(m.release());
        m.wait(500);
        let reply = m.machine.release(m.now, FORWARD, m.running);
        m.note(reply.action);
        assert!(reply.swallow);
        assert_eq!(m.took(), [Start, Finish, Start, Finish]);
        assert!(!m.machine.release(m.now, FORWARD, m.running).swallow);
    }

    #[test]
    fn a_missed_release_of_a_button_no_longer_chosen_halves_no_later_click() {
        let mut m = Mouse::new();
        m.press();
        m.machine.choose(OFF);
        assert!(!m.press());
        assert!(!m.release());
    }

    #[test]
    fn a_button_already_down_when_chosen_keeps_its_release() {
        let mut m = Mouse::new();
        m.machine.choose(OFF);
        assert!(!m.press());
        m.machine.choose(BACK);
        assert!(!m.release()); // the app saw the press
    }
}
