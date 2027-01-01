//! What differs between Windows and macOS: the app in front, pasting into it, and muting other sound.
use crate::{
    focus::Text,
    hold::{self, Action, Running},
    live::needs_paste,
    lock::Locked,
    log,
    route::Reading,
};
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::{
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "other.rs")]
mod native;

/// The watcher for a push-to-talk choice of modifiers only.
#[cfg_attr(windows, path = "windows_keys.rs")]
#[cfg_attr(target_os = "macos", path = "macos_keys.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "other_keys.rs")]
mod keys;

/// The watcher for a push-to-talk mouse button. On a Mac the keyboard's watcher sees the mouse too.
#[cfg(windows)]
#[path = "windows_mouse.rs"]
mod mouse;

/// Finds out whether what has the keyboard takes text.
#[cfg_attr(windows, path = "windows_focus.rs")]
#[cfg_attr(not(windows), path = "other_focus.rs")]
mod probe;

pub use keys::{ready as watcher_ready, release_for_typing};
#[cfg(windows)]
pub use native::set_bounds;
pub use native::{Mute, button_down, front_window, full_screen, give_keyboard, os_version, reveal, window_exists};
use native::{modifiers_down, paste_keys, private_set};

/// Where the watcher sends what it decides.
pub type Sink = Box<dyn Fn(Action) + Send>;

/// Marks the keys VoiceFlow presses itself, so that the watcher passes over them.
const MARK: usize = 0x5646_4C57;

static CHOSEN: AtomicU8 = AtomicU8::new(0);
static BUTTON: AtomicU8 = AtomicU8::new(0);
static RUNNING: AtomicU8 = AtomicU8::new(0);

/// The modifiers the watcher is to look for, as in `hold.rs`; 0 for none.
pub fn watch_for(modifiers: u8) {
    CHOSEN.store(modifiers, Ordering::Release);
}

/// The mouse button to watch for, as in `button.rs`; 0 for none.
pub fn watch_button(button: u8) {
    BUTTON.store(button, Ordering::Release);
    #[cfg(windows)]
    mouse::changed();
}

/// Starts watching the keyboard and the mouse, whose push to talk each have somewhere to go. False if the keyboard
/// can't be watched.
pub fn start_watcher(keyboard: Sink, button: Sink) -> bool {
    #[cfg(windows)]
    {
        mouse::start(button);
        keys::start(keyboard)
    }
    #[cfg(not(windows))]
    keys::start(keyboard, button)
}

/// Tells the watcher what is going on.
pub fn set_running(running: Running) {
    RUNNING.store(running as u8, Ordering::Release);
}

#[cfg(any(windows, target_os = "macos"))]
fn chosen() -> u8 {
    CHOSEN.load(Ordering::Acquire)
}

#[cfg(any(windows, target_os = "macos"))]
fn button() -> u8 {
    BUTTON.load(Ordering::Acquire)
}

#[cfg(any(windows, target_os = "macos"))]
fn running() -> Running {
    match RUNNING.load(Ordering::Acquire) {
        1 => Running::Hold,
        2 => Running::HandsFree,
        3 => Running::Writing,
        _ => Running::Idle,
    }
}

/// Moves and resizes a window of ours.
#[cfg(not(windows))]
pub fn set_bounds(window: &tauri::WebviewWindow, at: tauri::PhysicalPosition<i32>, size: tauri::PhysicalSize<u32>) {
    let _ = window.set_size(size);
    let _ = window.set_position(at);
}

/// The bar's window, once there is one. 0 where windows aren't told apart.
static BAR: AtomicUsize = AtomicUsize::new(0);

/// Called on the thread that made the window.
#[cfg(windows)]
pub fn set_bar(window: usize) {
    BAR.store(window, Ordering::Release);
    native::give_back_after_clicks(window);
}

pub fn bar() -> usize {
    BAR.load(Ordering::Acquire)
}

/// The bar is meant to have the keyboard, from when it asks for it until it is done.
static BORROWING: AtomicBool = AtomicBool::new(false);

/// Lets the bar be typed in. False if the system refused.
pub fn take_keyboard() -> bool {
    BORROWING.store(true, Ordering::Release);
    native::take_keyboard(bar())
}

/// The bar no longer needs the keyboard.
pub fn done_with_keyboard() {
    BORROWING.store(false, Ordering::Release);
}

pub fn has_keyboard() -> bool {
    native::has_keyboard(bar())
}

/// Our main window. 0 where windows aren't told apart.
static MAIN: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
pub fn set_main(window: usize) {
    MAIN.store(window, Ordering::Release);
}

/// The scratchpad's text area has the focus in our page. The one time our own window takes text.
static WRITING: AtomicBool = AtomicBool::new(false);

pub fn set_writing(writing: bool) {
    WRITING.store(writing, Ordering::Release);
}

/// The window in front that text could go to: any but our own, and never the bar. Our main window counts while the
/// scratchpad is being written in.
pub fn foreground() -> Option<usize> {
    let (window, own) = front_window()?;
    (window != bar() && is_target(window, own)).then_some(window)
}

fn is_target(window: usize, own: bool) -> bool {
    let (main, writing) = (MAIN.load(Ordering::Acquire), WRITING.load(Ordering::Acquire));
    takes_text(window, own, main, writing, own_window_is_the_target())
}

/// `only_own`: a test, in which our own window is the one and only target.
fn takes_text(window: usize, own: bool, main: usize, writing: bool, only_own: bool) -> bool {
    if only_own { own } else { !own || (writing && (main == 0 || window == main)) }
}

/// Debug builds only: with `VOICEFLOW_TEST_TARGET=self` our own window is the one and only target, so that a test can't
/// type into another app.
#[cfg(debug_assertions)]
fn own_window_is_the_target() -> bool {
    std::env::var("VOICEFLOW_TEST_TARGET").is_ok_and(|v| v == "self")
}

#[cfg(not(debug_assertions))]
fn own_window_is_the_target() -> bool {
    false
}

/// Whether text can go into `target` now: it is still in front, and no held key would turn typing into shortcuts.
pub fn may_insert(target: Option<usize>) -> bool {
    target.is_some() && foreground() == target && !modifiers_down()
}

/// The window in front, ours included, but never the bar.
pub fn in_front() -> Option<usize> {
    front_window().map(|(window, _)| window).filter(|&window| window != bar())
}

/// How often the control with the keyboard is asked about during a dictation.
const ASK_EVERY: Duration = Duration::from_millis(250);

static WATCHING: AtomicBool = AtomicBool::new(false);
/// The newest answer: the window, what was found, its number, and when.
static ANSWER: Mutex<Option<(usize, Text, u64, Instant)>> = Mutex::new(None);

/// Asks, on a thread of its own, what has the keyboard, for as long as it lives. The answers can be slow to come, so
/// nothing ever waits for one.
pub struct Watch;

impl Watch {
    pub fn start() -> Self {
        static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();
        *ANSWER.locked() = None;
        WATCHING.store(true, Ordering::Release);
        THREAD.get_or_init(|| std::thread::spawn(keep_asking).thread().clone()).unpark();
        Watch
    }

    /// The newest answer, if there is one.
    pub fn latest(&self) -> Option<Reading> {
        let (window, text, seq, at) = (*ANSWER.locked())?;
        Some(Reading { window, text, seq, age: at.elapsed().as_millis() as u64 })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        WATCHING.store(false, Ordering::Release);
    }
}

/// [`ask`], started again after a panic, or a password box would never be found again.
fn keep_asking() {
    loop {
        log::survive("watching for a text box", ask);
        // Not at once: the same thing may panic again.
        std::thread::sleep(ASK_EVERY);
    }
}

fn ask() {
    static ANSWERS: AtomicU64 = AtomicU64::new(1);
    // It has no windows: UI Automation asks that of the thread that calls it.
    let mut probe = probe::Probe::new();
    loop {
        if !WATCHING.load(Ordering::Acquire) {
            std::thread::park();
            continue;
        }
        if let Some(window) = in_front() {
            // Only a window of ours is asked about differently: the probe says "no text box" unless it may be typed in.
            let text = probe.read(window, is_target(window, true));
            let seq = ANSWERS.fetch_add(1, Ordering::Relaxed);
            *ANSWER.locked() = Some((window, text, seq, Instant::now()));
        }
        // Woken early when a dictation starts.
        std::thread::park_timeout(ASK_EVERY);
    }
}

/// Presses Enter in `target`, once the text has gone in. Not if it is no longer in front or a modifier is held, which
/// would make another shortcut of it. [`Paste::Pasted`] if it was pressed.
pub fn press_enter(target: Option<usize>, cancelled: &mut dyn FnMut() -> bool) -> Paste {
    // A moment for the app to take in what was typed.
    std::thread::sleep(Duration::from_millis(50));
    let click = || keyboard().is_some_and(|mut keys| keys.key(Key::Return, Direction::Click).is_ok());
    match wait_to_paste(modifiers_down, cancelled, Duration::from_secs(2)) {
        Wait::Cancelled => Paste::Cancelled,
        Wait::Go if may_insert(target) && click() => Paste::Pasted,
        _ => Paste::NotSet,
    }
}

/// Types into a password box, which `target` has been found to hold. Never through the clipboard. A line break or tab
/// would send the form or leave the box, so each becomes a space.
pub fn type_secret(text: &str, target: Option<usize>, cancelled: &mut dyn FnMut() -> bool) -> Paste {
    match wait_to_paste(modifiers_down, cancelled, Duration::from_secs(2)) {
        Wait::Cancelled => Paste::Cancelled,
        Wait::Go if may_insert(target) && type_text(&text.replace(char::is_control, " ")) => Paste::Pasted,
        _ => Paste::NotSet,
    }
}

/// Whether text can be typed while this push to talk is held. Shortcut keys that stay down, such as Ctrl, would turn
/// it into shortcuts, so then it goes in when they are let go. Modifiers alone are released for the system first: on
/// Windows always, on a Mac only Fn needs nothing of the kind.
pub fn types_while_held(shortcut: &str) -> bool {
    match hold::modifiers_only(shortcut) {
        Some(modifiers) => cfg!(windows) || modifiers == hold::FN,
        None => !shortcut.split('+').any(|key| ["Ctrl", "Alt", "Shift", "Super"].contains(&key)),
    }
}

/// Something to press keys with, marked as ours.
fn keyboard() -> Option<Enigo> {
    #[cfg(target_os = "macos")]
    keys::injected();
    let settings =
        Settings { open_prompt_to_get_permissions: false, windows_dw_extra_info: Some(MARK), ..Default::default() };
    Enigo::new(&settings).ok()
}

/// Types the text as characters, whatever the keyboard layout.
fn type_text(text: &str) -> bool {
    keyboard().is_some_and(|mut keys| keys.text(text).is_ok())
}

pub struct Clipboard(Mutex<Option<arboard::Clipboard>>);

/// What was on the clipboard before a paste, to be put back.
#[derive(Debug)]
enum Saved {
    Files(Vec<PathBuf>),
    Rich { html: String, text: Option<String> },
    Text(String),
    Image(arboard::ImageData<'static>),
}

/// Picks what to keep of everything the clipboard offers. Copied files come with no other form worth keeping; a
/// picture copied from a web page comes with HTML too, but only the picture pastes everywhere.
fn choose(
    files: Option<Vec<PathBuf>>,
    text: Option<String>,
    html: Option<String>,
    image: impl FnOnce() -> Option<arboard::ImageData<'static>>,
) -> Option<Saved> {
    if let Some(files) = files.filter(|f| !f.is_empty()) {
        return Some(Saved::Files(files));
    }
    let html = html.filter(|h| !h.is_empty());
    if let Some(text) = text.filter(|t| !t.is_empty()) {
        return Some(match html {
            Some(html) => Saved::Rich { html, text: Some(text) },
            None => Saved::Text(text),
        });
    }
    image().map(Saved::Image).or_else(|| html.map(|html| Saved::Rich { html, text: None }))
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Paste {
    Pasted,
    /// The text is on the clipboard only.
    Copied,
    /// The clipboard couldn't be used, so the text is not on it.
    NotSet,
    /// The clipboard is as it was.
    Cancelled,
}

#[derive(Debug, PartialEq)]
enum Wait {
    Go,
    /// Shortcut keys still held would turn Ctrl+V into something else.
    StillHeld,
    Cancelled,
}

/// Waits for the modifier keys to be let go, watching for a cancel.
fn wait_to_paste(held: impl Fn() -> bool, cancelled: &mut dyn FnMut() -> bool, limit: Duration) -> Wait {
    let end = Instant::now() + limit;
    loop {
        if cancelled() {
            return Wait::Cancelled;
        }
        if !held() {
            return Wait::Go;
        }
        if Instant::now() >= end {
            return Wait::StillHeld;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Default for Clipboard {
    fn default() -> Self {
        Self(Mutex::new(arboard::Clipboard::new().ok()))
    }
}

impl Clipboard {
    fn with<T>(&self, f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Option<T> {
        let mut slot = self.0.locked();
        if slot.is_none() {
            *slot = arboard::Clipboard::new().ok();
        }
        f(slot.as_mut()?).ok()
    }

    pub fn set(&self, text: &str) -> bool {
        self.with(|c| private_set(c).text(text)).is_some()
    }

    fn save(&self) -> Option<Saved> {
        let files = self.with(|c| c.get().file_list());
        let text = self.with(|c| c.get_text());
        let html = self.with(|c| c.get().html());
        choose(files, text, html, || self.with(|c| c.get_image()))
    }

    fn restore(&self, saved: Saved) {
        self.with(|c| match saved {
            // Setting files doesn't clear what is there, on Windows.
            Saved::Files(files) => c.clear().and_then(|()| private_set(c).file_list(&files)),
            Saved::Rich { html, text } => private_set(c).html(html, text),
            Saved::Text(text) => private_set(c).text(text),
            Saved::Image(image) => c.set_image(image),
        });
    }

    /// Puts `text` into `target`, which [`may_insert`] has allowed. It is typed, which leaves the clipboard alone, unless
    /// typing it would press Enter or Tab.
    pub fn insert(&self, text: &str, target: Option<usize>) -> bool {
        if needs_paste(text) {
            self.paste(text, target, &mut || !may_insert(target)) == Paste::Pasted
        } else {
            type_text(text)
        }
    }

    /// Ends a dictation whose beginning is already in `target`: inserts the rest there, or copies it.
    pub fn deliver(&self, rest: &str, target: Option<usize>, cancelled: &mut dyn FnMut() -> bool) -> Paste {
        if rest.is_empty() {
            return if cancelled() { Paste::Cancelled } else { Paste::Pasted };
        }
        match wait_to_paste(modifiers_down, cancelled, Duration::from_secs(2)) {
            Wait::Cancelled => Paste::Cancelled,
            Wait::Go if may_insert(target) && self.insert(rest, target) => Paste::Pasted,
            _ if self.set(rest) => Paste::Copied,
            _ => Paste::NotSet,
        }
    }

    /// Pastes into `target` and puts back what was on the clipboard. If `target` is no longer in front, the shortcut
    /// keys are still held or pasting isn't allowed, the text stays on the clipboard. `cancelled` is asked up to the
    /// moment of pasting.
    pub fn paste(&self, text: &str, target: Option<usize>, cancelled: &mut dyn FnMut() -> bool) -> Paste {
        if cancelled() {
            return Paste::Cancelled;
        }
        let saved = self.save();
        if !self.set(text) {
            return Paste::NotSet;
        }
        match wait_to_paste(modifiers_down, cancelled, Duration::from_secs(2)) {
            Wait::Cancelled => {
                match saved {
                    Some(saved) => self.restore(saved),
                    None => drop(self.with(|c| c.clear())),
                }
                return Paste::Cancelled;
            }
            Wait::StillHeld => return Paste::Copied,
            Wait::Go => {}
        }
        if target.is_none() || foreground() != target || press_paste().is_none() {
            return Paste::Copied;
        }
        // The other app reads the clipboard after it handles the key press.
        std::thread::sleep(Duration::from_millis(400));
        if self.with(|c| c.get_text()).as_deref() == Some(text)
            && let Some(saved) = saved
        {
            self.restore(saved);
        }
        Paste::Pasted
    }
}

fn press_paste() -> Option<()> {
    let mut keys = keyboard()?;
    let (modifier, v): (Key, Key) = paste_keys();
    keys.key(modifier, Direction::Press).ok()?;
    let pressed = keys.key(v, Direction::Click);
    keys.key(modifier, Direction::Release).ok()?;
    pressed.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Option<arboard::ImageData<'static>> {
        Some(arboard::ImageData { width: 1, height: 1, bytes: vec![0; 4].into() })
    }

    #[test]
    fn copied_files_and_formatting_are_kept() {
        let some = |s: &str| Some(s.to_string());
        let files = vec![PathBuf::from("a.txt")];
        assert!(matches!(choose(Some(files), some("a.txt"), None, || None), Some(Saved::Files(f)) if f.len() == 1));
        let rich = choose(Some(vec![]), some("bold"), some("<b>bold</b>"), || None);
        assert!(matches!(rich, Some(Saved::Rich { text: Some(t), .. }) if t == "bold"));
        assert!(matches!(choose(None, some("plain"), None, || None), Some(Saved::Text(_))));
        // a picture copied from a web page
        assert!(matches!(choose(None, None, some("<img>"), picture), Some(Saved::Image(_))));
        assert!(matches!(choose(None, None, some("<hr>"), || None), Some(Saved::Rich { text: None, .. })));
        assert!(choose(None, None, None, || None).is_none());
    }

    #[test]
    fn our_window_takes_text_only_while_the_scratchpad_is_written_in() {
        const MAIN: usize = 7;
        let target = |window, own, writing| takes_text(window, own, MAIN, writing, false);
        assert!(!target(MAIN, true, false)); // the search box, settings
        assert!(target(MAIN, true, true));
        assert!(!target(8, true, true)); // another window of ours, such as the tray menu's
        assert!(target(8, false, false) && target(8, false, true)); // other apps, as ever
        // where windows aren't told apart, as on a Mac
        assert!(takes_text(7, true, 0, true, false));
        // a test: our own window and no other
        assert!(takes_text(MAIN, true, MAIN, false, true) && !takes_text(8, false, MAIN, false, true));
    }

    #[test]
    fn push_to_talk_with_keys_that_stay_down_types_afterwards() {
        assert!(types_while_held("F8"));
        assert!(!types_while_held("Ctrl+Shift+Space"));
        assert_eq!(types_while_held("Ctrl+Shift"), cfg!(windows));
    }

    #[test]
    fn keys_held_too_long_stop_the_paste() {
        let mut never = || false;
        assert_eq!(wait_to_paste(|| false, &mut never, Duration::ZERO), Wait::Go);
        assert_eq!(wait_to_paste(|| true, &mut never, Duration::from_millis(30)), Wait::StillHeld);
        // a cancel is reported once, while the keys are still held
        let mut asked = 0;
        let mut once = || {
            asked += 1;
            asked == 2
        };
        assert_eq!(wait_to_paste(|| true, &mut once, Duration::from_secs(1)), Wait::Cancelled);
    }
}
