//! Where the words of a dictation go, as it is going on. Pure: it is told which window is in front and what was found to
//! have the keyboard there, and says whether to type and whether the Flow Bar is to show the words. The text itself
//! stays with `live.rs`, whose rules hold whatever is decided here.
//!
//! - The window the dictation is for can change only until it has had a text box, or any text: then it stays.
//! - A change takes two answers in a row, so that nothing flickers, and one wrong "no" does nothing.
//! - A password box counts at once, and for the rest of the dictation.
use crate::focus::Text;

/// How long the first real answer is waited for before the words are shown after all.
const WAIT: u64 = 400;
/// An answer older than this no longer says anything.
const STALE: u64 = 1000;

/// One answer about what has the keyboard.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub window: usize,
    pub text: Text,
    /// Tells this answer from the one before.
    pub seq: u64,
    /// Milliseconds since it was given.
    pub age: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// Nothing is known yet.
    Waiting,
    /// A text box in the window the dictation is for.
    Here,
    /// Can't tell: type, and show the words too.
    Unsure,
    /// Nowhere to type: no text box, or another window.
    Away,
    /// A password box.
    Secret,
}

pub struct Route {
    class: Class,
    /// A change seen once, and in which window.
    pending: Option<(Class, usize)>,
    seq: u64,
    target: Option<usize>,
    /// The target has had a text box or text.
    anchored: bool,
}

impl Route {
    /// `target`: the window that was in front at the start, if text can go there.
    pub fn new(target: Option<usize>) -> Self {
        Self { class: Class::Waiting, pending: None, seq: 0, target, anchored: false }
    }

    /// `now`: milliseconds since the start. `front`: the window in front, ours included.
    pub fn update(&mut self, now: u64, front: Option<usize>, reading: Option<Reading>) {
        if self.class == Class::Secret {
            return;
        }
        let elsewhere = front.is_some() && front != self.target;
        match reading.filter(|r| r.age <= STALE) {
            Some(r) if Some(r.window) == front && r.seq != self.seq => {
                self.seq = r.seq;
                self.answer(r);
            }
            // Heard already, or about a window that has since gone from the front.
            Some(_) => {}
            None if now >= WAIT => {
                self.class = if elsewhere { Class::Away } else { Class::Unsure };
                self.pending = None;
            }
            None => {}
        }
        if self.class == Class::Waiting && now >= WAIT {
            self.class = if elsewhere { Class::Away } else { Class::Unsure };
        }
    }

    fn answer(&mut self, r: Reading) {
        if r.text == Text::Secret {
            return self.adopt(Class::Secret, r.window);
        }
        let here = self.target == Some(r.window);
        let seen = match r.text {
            Text::Yes if here || !self.anchored => Class::Here,
            Text::Unknown if here => Class::Unsure,
            _ => Class::Away,
        };
        if seen == self.class && (seen != Class::Here || here) {
            self.pending = None;
        } else if (self.class == Class::Waiting && seen == Class::Here) || self.pending == Some((seen, r.window)) {
            self.adopt(seen, r.window);
        } else {
            // "Unknown" is not the real answer that is being waited for.
            self.pending = (self.class != Class::Waiting || seen != Class::Unsure).then_some((seen, r.window));
        }
    }

    fn adopt(&mut self, class: Class, window: usize) {
        self.class = class;
        self.pending = None;
        if matches!(class, Class::Here | Class::Secret) && !self.anchored {
            self.target = Some(window);
            self.anchored = true;
        }
    }

    /// The last word, as the text is about to be written. The newest answer counts at once if it finds a text box, and
    /// casts doubt on one if it finds none.
    pub fn finish(&mut self, front: Option<usize>, reading: Option<Reading>) -> Class {
        if self.class == Class::Secret {
            return Class::Secret;
        }
        let now = reading.filter(|r| r.age <= STALE && Some(r.window) == front);
        match now {
            Some(r) if r.text == Text::Secret => self.adopt(Class::Secret, r.window),
            Some(r) if r.text == Text::Yes && (!self.anchored || self.target == front) => {
                self.adopt(Class::Here, r.window)
            }
            _ => {
                let doubted = now.is_some_and(|r| r.text == Text::No);
                self.class = match self.class {
                    _ if self.target.is_none() || front != self.target => Class::Away,
                    Class::Away => Class::Away,
                    Class::Here if !doubted => Class::Here,
                    _ => Class::Unsure,
                };
            }
        }
        self.class
    }

    /// Text has reached the target, which now stays.
    pub fn inserted(&mut self) {
        self.anchored = true;
    }

    pub fn target(&self) -> Option<usize> {
        self.target
    }

    pub fn secret(&self) -> bool {
        self.class == Class::Secret
    }

    /// Whether words may be typed while the user speaks.
    pub fn may_type(&self) -> bool {
        matches!(self.class, Class::Here | Class::Unsure)
    }

    /// Whether the Flow Bar shows the words. `live`: they are typed while the user speaks; if not, the bar is the only
    /// place to see them.
    pub fn shows_words(&self, live: bool) -> bool {
        match self.class {
            Class::Secret => false,
            Class::Waiting | Class::Here => !live,
            Class::Unsure | Class::Away => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: usize = 1;
    const B: usize = 2;

    /// A dictation started in window A, with an answer every 250 ms.
    struct Run {
        route: Route,
        now: u64,
        seq: u64,
    }

    impl Run {
        fn new() -> Self {
            Run { route: Route::new(Some(A)), now: 0, seq: 0 }
        }
        fn hear(&mut self, window: usize, text: Text) -> Class {
            self.now += 250;
            self.seq += 1;
            let reading = Reading { window, text, seq: self.seq, age: 0 };
            self.route.update(self.now, Some(window), Some(reading));
            // the same answer, looked at again, counts once
            self.route.update(self.now + 20, Some(window), Some(reading));
            self.route.class
        }
        fn twice(&mut self, window: usize, text: Text) -> Class {
            self.hear(window, text);
            self.hear(window, text)
        }
    }

    #[test]
    fn a_text_box_is_taken_at_once_and_the_words_stay_hidden() {
        let mut run = Run::new();
        assert!(!run.route.shows_words(true) && !run.route.may_type());
        assert_eq!(run.hear(A, Text::Yes), Class::Here);
        assert!(run.route.may_type() && !run.route.shows_words(true));
        // not typed while speaking: the bar is the only place to see them
        assert!(run.route.shows_words(false));
    }

    #[test]
    fn a_no_takes_two_answers() {
        let mut run = Run::new();
        assert_eq!(run.hear(A, Text::No), Class::Waiting);
        assert_eq!(run.hear(A, Text::No), Class::Away);
        assert!(run.route.shows_words(true) && !run.route.may_type());
        let mut run = Run::new();
        run.hear(A, Text::Yes);
        assert_eq!(run.hear(A, Text::No), Class::Here);
        assert_eq!(run.hear(A, Text::Yes), Class::Here);
        assert_eq!(run.hear(A, Text::No), Class::Here);
        assert_eq!(run.hear(A, Text::No), Class::Away);
    }

    #[test]
    fn an_unknown_waits_for_a_real_answer_before_showing_the_words() {
        let mut run = Run::new();
        assert_eq!(run.hear(A, Text::Unknown), Class::Waiting);
        assert_eq!(run.hear(A, Text::Unknown), Class::Unsure);
        assert!(run.route.may_type() && run.route.shows_words(true));
        // no answer at all
        let mut route = Route::new(Some(A));
        route.update(100, Some(A), None);
        assert_eq!(route.class, Class::Waiting);
        route.update(400, Some(A), None);
        assert_eq!(route.class, Class::Unsure);
    }

    #[test]
    fn an_old_answer_is_unknown() {
        let mut run = Run::new();
        run.hear(A, Text::Yes);
        run.route.update(3000, Some(A), Some(Reading { window: A, text: Text::Yes, seq: 1, age: 1001 }));
        assert_eq!(run.route.class, Class::Unsure);
    }

    #[test]
    fn a_text_box_clicked_in_another_window_gets_the_words_if_there_was_none() {
        let mut run = Run::new();
        run.twice(A, Text::No);
        assert_eq!(run.hear(B, Text::Yes), Class::Away);
        assert_eq!(run.hear(B, Text::Yes), Class::Here);
        assert_eq!(run.route.target(), Some(B));
        assert!(run.route.may_type() && !run.route.shows_words(true));
    }

    #[test]
    fn a_window_that_has_had_a_text_box_stays_the_only_one() {
        let mut run = Run::new();
        run.hear(A, Text::Yes);
        assert_eq!(run.twice(B, Text::Yes), Class::Away);
        assert_eq!(run.route.target(), Some(A));
        assert!(!run.route.may_type() && run.route.shows_words(true));
        // back again: it carries on
        assert_eq!(run.twice(A, Text::Yes), Class::Here);
        assert!(run.route.may_type() && !run.route.shows_words(true));
    }

    #[test]
    fn text_typed_where_it_could_not_be_told_keeps_that_window() {
        let mut run = Run::new();
        run.twice(A, Text::Unknown);
        run.route.inserted();
        assert_eq!(run.twice(B, Text::Yes), Class::Away);
        assert_eq!(run.route.target(), Some(A));
    }

    #[test]
    fn an_unknown_in_another_window_is_not_typed_into() {
        let mut run = Run::new();
        run.twice(A, Text::No);
        assert_eq!(run.twice(B, Text::Unknown), Class::Away);
        // in the window it began in, it is typed as ever
        assert_eq!(run.twice(A, Text::Unknown), Class::Unsure);
    }

    #[test]
    fn starting_in_our_own_window_takes_the_first_text_box_elsewhere() {
        let mut route = Route::new(None);
        route.update(100, Some(9), Some(Reading { window: 9, text: Text::No, seq: 1, age: 0 }));
        route.update(350, Some(9), Some(Reading { window: 9, text: Text::No, seq: 2, age: 0 }));
        assert_eq!(route.class, Class::Away);
        route.update(600, Some(B), Some(Reading { window: B, text: Text::Yes, seq: 3, age: 0 }));
        route.update(850, Some(B), Some(Reading { window: B, text: Text::Yes, seq: 4, age: 0 }));
        assert_eq!((route.class, route.target()), (Class::Here, Some(B)));
    }

    #[test]
    fn a_password_box_counts_at_once_and_for_good() {
        for before in [None, Some(Text::Yes), Some(Text::No)] {
            let mut run = Run::new();
            if let Some(text) = before {
                run.twice(A, text);
            }
            assert_eq!(run.hear(A, Text::Secret), Class::Secret, "{before:?}");
            assert!(!run.route.shows_words(false) && !run.route.may_type());
            assert_eq!(run.twice(A, Text::Yes), Class::Secret);
            assert_eq!(run.route.finish(Some(B), None), Class::Secret);
        }
    }

    #[test]
    fn at_the_end_a_new_text_box_counts_and_a_single_no_only_casts_doubt() {
        let reading = |window, text| Some(Reading { window, text, seq: 99, age: 0 });
        let mut run = Run::new();
        run.twice(A, Text::No);
        assert_eq!(run.route.finish(Some(A), reading(A, Text::Yes)), Class::Here);
        let mut run = Run::new();
        run.hear(A, Text::Yes);
        assert_eq!(run.route.finish(Some(A), reading(A, Text::No)), Class::Unsure);
        let mut run = Run::new();
        run.hear(A, Text::Yes);
        assert_eq!(run.route.finish(Some(B), reading(B, Text::Yes)), Class::Away);
        let mut run = Run::new();
        run.twice(A, Text::No);
        assert_eq!(run.route.finish(Some(A), reading(A, Text::Unknown)), Class::Away);
        // one "no" and then the end: not enough to hold the text back
        let mut run = Run::new();
        run.hear(A, Text::No);
        assert_eq!(run.route.finish(Some(A), reading(A, Text::No)), Class::Unsure);
        assert_eq!(Route::new(None).finish(Some(A), None), Class::Away);
    }
}
