//! When the bar, which borrows the keyboard only while its list of languages is open, gives it up and to whom. Pure
//! functions; `bar.rs` acts on them. Windows are numbers, as `platform` hands them out.

/// Whether the user has gone elsewhere, so that the list is to be closed. `had_it`: the bar got the keyboard when the
/// list opened. `front`: the window in front now, if it isn't the bar's and there is one. `previous`: the one that was
/// in front when the list opened.
pub fn gone(had_it: bool, front: Option<usize>, previous: Option<usize>, clicked_outside: bool) -> bool {
    // With the keyboard, any other window in front means the user went to it. Without, only a new one does.
    clicked_outside || front.is_some_and(|f| had_it || Some(f) != previous)
}

/// The window to give the keyboard back to as the list closes: only if the bar still has it, so that a window the
/// user has gone to meanwhile is left alone, and only if the one remembered is still there.
pub fn give_back(has_it: bool, previous: Option<usize>, exists: impl Fn(usize) -> bool) -> Option<usize> {
    previous.filter(|&w| has_it && exists(w))
}

/// The window to give the keyboard straight back to when the bar is made active. A click on it does that while another
/// window of ours is in front, although the bar takes no focus: its web view focuses itself. `borrowing`: the list is
/// open, so the bar is meant to have it. `from`: the window that was active, 0 if it was another app's.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn taken_by_a_click(borrowing: bool, from: usize) -> Option<usize> {
    (!borrowing && from != 0).then_some(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_goes_back_to_the_window_it_came_from() {
        assert_eq!(give_back(true, Some(7), |_| true), Some(7));
    }

    #[test]
    fn a_window_the_user_went_to_meanwhile_keeps_it() {
        assert_eq!(give_back(false, Some(7), |_| true), None);
    }

    #[test]
    fn a_click_on_the_bar_leaves_the_keyboard_with_our_window() {
        assert_eq!(taken_by_a_click(false, 7), Some(7));
        assert_eq!(taken_by_a_click(true, 7), None); // the list of languages is typed in
        assert_eq!(taken_by_a_click(false, 0), None); // another app's window: left to Windows
    }

    #[test]
    fn a_window_that_was_closed_is_not_brought_back() {
        assert_eq!(give_back(true, Some(7), |_| false), None);
        assert_eq!(give_back(true, None, |_| true), None);
    }

    #[test]
    fn going_to_another_window_or_clicking_elsewhere_closes_the_list() {
        assert!(!gone(true, None, Some(7), false));
        assert!(gone(true, Some(8), Some(7), false));
        assert!(gone(true, Some(7), Some(7), false)); // back to the window it came from
        // Windows refused the keyboard: the same app stays in front until the user does something
        assert!(!gone(false, Some(7), Some(7), false));
        assert!(gone(false, Some(8), Some(7), false));
        assert!(gone(false, Some(7), Some(7), true));
    }
}
