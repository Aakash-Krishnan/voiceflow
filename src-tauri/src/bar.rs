//! The Flow Bar's window: when it is there and where. Between dictations it shows the resting pill, unless the user
//! turned that off. Everything that shows or places it runs on the main thread, one thing at a time, except dragging,
//! which only moves it. The lock on [`BarWindow`] is never held while calling into a window.
use crate::{
    App, hold, keyboard,
    lock::Locked,
    log, platform,
    spot::{self, Area, Edge, Place},
};
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow};

/// Between the window and the edge of the screen, in logical pixels. The resting pill and the language button have a few
/// transparent pixels around them, so both end up some 16 to 24 from the edge.
const PILL_GAP: f64 = 8.0;
const BAR_GAP: f64 = 16.0;
/// How often a resting bar is checked: a full-screen app, or a monitor, resolution or taskbar that changed.
const CHECK: Duration = Duration::from_secs(2);
/// How often an open list of languages is checked for the user having gone elsewhere.
const LIST_CHECK: Duration = Duration::from_millis(50);

/// A monitor: the part windows may use, all of it, and its scale.
#[derive(Clone, Copy)]
struct Screen {
    work: Area,
    whole: Area,
    scale: f64,
}

impl From<&Monitor> for Screen {
    fn from(m: &Monitor) -> Self {
        let area = |p: &PhysicalPosition<i32>, s: &PhysicalSize<u32>| Area {
            x: p.x,
            y: p.y,
            width: s.width as i32,
            height: s.height as i32,
        };
        let work = m.work_area();
        Self { work: area(&work.position, &work.size), whole: area(m.position(), m.size()), scale: m.scale_factor() }
    }
}

#[derive(Default)]
pub struct BarWindow {
    /// The page has loaded, so there is something to show.
    ready: bool,
    dragging: bool,
    /// The monitor of the dictation going on.
    dictating: Option<Screen>,
    pub place: Place,
    /// The list of languages, while it is open.
    list: Option<List>,
}

#[derive(Clone, Copy)]
struct List {
    /// Tells this opening from any other.
    id: u64,
    /// The window that was in front when it opened.
    previous: Option<usize>,
}

/// What the bar's page needs to know besides the dictation.
#[derive(Clone, Serialize)]
pub struct BarState {
    /// The pill is shown between dictations.
    pill: bool,
    edge: Edge,
    /// Push to talk.
    shortcut: String,
    /// The language to be spoken.
    language: String,
    /// It is found out at each dictation, among `spoken`.
    auto: bool,
    /// The languages the user speaks.
    spoken: Vec<String>,
    /// Why VoiceFlow can't be used as set up, in a few words.
    problem: Option<String>,
}

/// Not on the main thread: finding a problem waits for shortcut registration, which needs it.
pub fn state(app: &AppHandle) -> BarState {
    let state = app.state::<App>();
    let settings = state.settings();
    let problem = crate::problem(app).map(|p| p.short);
    let edge = state.bar.locked().place.edge;
    let (pill, shortcut, language) = (settings.always_show_bar, settings.hold_shortcut, settings.language);
    let (auto, spoken) = (settings.auto_language, settings.languages);
    BarState { pill, edge, shortcut, language, auto, spoken, problem }
}

/// Tells the page what changed and puts the window where it now belongs. Not on the main thread, as for [`state`].
pub fn changed(app: &AppHandle) {
    let _ = app.emit_to("bar", "bar", state(app));
    update(app);
}

fn update(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || apply(&handle));
}

/// The page has loaded.
pub fn ready(app: &AppHandle) {
    app.state::<App>().bar.locked().ready = true;
    update(app);
}

/// The list of languages opens: the one time the bar takes the keyboard, so that the user can type a search. If the
/// system refuses, the list still works with the mouse. Called on the main thread.
pub fn open_list(app: &AppHandle) {
    let Some(bar) = app.get_webview_window("bar") else { return };
    let state = app.state::<App>();
    let (busy, open) = {
        let window = state.bar.locked();
        (window.dictating.is_some() || window.dragging, window.list)
    };
    if busy {
        let _ = bar.emit("close-list", ());
        return;
    }
    if open.is_some() {
        return;
    }
    static OPENED: AtomicU64 = AtomicU64::new(0);
    let id = OPENED.fetch_add(1, Ordering::Relaxed);
    let previous = platform::front_window().map(|(window, _)| window).filter(|&w| w != platform::bar());
    state.bar.locked().list = Some(List { id, previous });
    let _ = bar.set_focusable(true);
    let had_it = platform::take_keyboard();
    if had_it {
        let _ = bar.as_ref().set_focus();
    } else {
        let _ = bar.set_focusable(false);
    }
    watch_list(app.clone(), id, had_it, previous);
}

/// Closes the list once the user has gone elsewhere: to another window, or clicking outside the bar.
fn watch_list(app: AppHandle, id: u64, had_it: bool, previous: Option<usize>) {
    std::thread::spawn(move || {
        let open = || app.state::<App>().bar.locked().list.is_some_and(|l| l.id == id);
        let mut down = platform::button_down();
        while open() {
            std::thread::sleep(LIST_CHECK);
            let pressed = platform::button_down();
            let clicked_outside = pressed && !down && pointer_outside(&app);
            down = pressed;
            let front = platform::front_window().map(|(window, _)| window).filter(|_| !platform::has_keyboard());
            if keyboard::gone(had_it, front, previous, clicked_outside) && open() {
                end_list_now(&app);
                return;
            }
        }
    });
}

fn pointer_outside(app: &AppHandle) -> bool {
    let Some(bar) = app.get_webview_window("bar") else { return false };
    let (Ok(at), Ok(from), Ok(size)) = (bar.cursor_position(), bar.outer_position(), bar.outer_size()) else {
        return false;
    };
    let inside = |v: f64, start: i32, length: u32| v >= f64::from(start) && v < f64::from(start) + f64::from(length);
    !(inside(at.x, from.x, size.width) && inside(at.y, from.y, size.height))
}

/// The list closes, for whatever reason: the bar can't be typed in any more, and the keyboard goes back to where it
/// was unless the user has moved on. Called on the main thread.
pub fn end_list(app: &AppHandle) {
    let state = app.state::<App>();
    let Some(list) = state.bar.locked().list.take() else { return };
    platform::done_with_keyboard();
    let Some(bar) = app.get_webview_window("bar") else { return };
    let _ = bar.emit("close-list", ());
    let has_it = platform::has_keyboard();
    let back = keyboard::give_back(has_it, list.previous, platform::window_exists);
    // While the bar still has the keyboard, so that the system allows it.
    if let Some(window) = back {
        platform::give_keyboard(window);
    }
    let _ = bar.set_focusable(false);
    // Nowhere to give it back to, such as a window since closed: hiding makes the system choose.
    if has_it && platform::has_keyboard() {
        let _ = bar.hide();
        apply(app);
    }
}

/// [`end_list`] from any other thread, returning once the keyboard is back, so that text can then be inserted.
pub fn end_list_now(app: &AppHandle) {
    if app.state::<App>().bar.locked().list.is_none() {
        return;
    }
    let (done, ended) = mpsc::channel();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        end_list(&handle);
        let _ = done.send(());
    });
    let _ = ended.recv_timeout(Duration::from_secs(1));
    let end = Instant::now() + Duration::from_millis(300);
    while platform::has_keyboard() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Keeps a resting bar where it belongs.
pub fn watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut ready = app.state::<App>().model_ready();
        loop {
            std::thread::sleep(CHECK);
            log::survive("bar", || {
                // A model can be deleted while VoiceFlow runs.
                if ready != app.state::<App>().model_ready() {
                    ready = !ready;
                    crate::downloads_changed(&app, |_| {});
                    changed(&app);
                }
                if app.state::<App>().settings().always_show_bar {
                    update(&app);
                }
            });
        }
    });
}

/// A dictation shows the bar on the screen the pointer is on, without taking the keyboard from the app in use.
pub fn dictation_started(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(bar) = handle.get_webview_window("bar") else { return };
        let screen = bar
            .cursor_position()
            .ok()
            .and_then(|p| bar.monitor_from_point(p.x, p.y).ok().flatten())
            .or_else(|| bar.primary_monitor().ok().flatten());
        handle.state::<App>().bar.locked().dictating = screen.as_ref().map(Screen::from);
        match screen {
            Some(_) => apply(&handle),
            None => drop(bar.show()),
        }
    });
}

pub fn dictation_ended(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        handle.state::<App>().bar.locked().dictating = None;
        apply(&handle);
    });
}

/// The screen the user keeps the bar on, or the main one if that is gone.
fn resting_screen(bar: &WebviewWindow, place: &Place) -> Option<Screen> {
    let mut monitors = bar.available_monitors().ok()?;
    let names = monitors.iter().map(|m| m.name().map(String::as_str));
    match spot::saved_monitor(names, place.monitor.as_deref()) {
        Some(i) => Some(Screen::from(&monitors.swap_remove(i))),
        None => bar.primary_monitor().ok().flatten().or_else(|| monitors.into_iter().next()).map(|m| Screen::from(&m)),
    }
}

/// Where a window of this size goes now, and the screen that is on.
fn target(app: &AppHandle, bar: &WebviewWindow, size: PhysicalSize<u32>) -> Option<(PhysicalPosition<i32>, Screen)> {
    let state = app.state::<App>();
    let pill = state.settings().always_show_bar;
    let (dictating, place) = {
        let window = state.bar.locked();
        (window.dictating, window.place.clone())
    };
    let screen = dictating.or_else(|| resting_screen(bar, &place))?;
    // Without the pill there is nothing to drag, and the bar is where it always was.
    let edge = if pill { place.edge } else { Edge::Bottom };
    let gap = if dictating.is_some() { BAR_GAP } else { PILL_GAP };
    let gap = (gap * screen.scale) as i32;
    let (x, y) = spot::at(screen.work, edge, size.width as i32, size.height as i32, gap);
    Some((PhysicalPosition::new(x, y), screen))
}

/// Shows or hides the window and puts it in its place.
fn apply(app: &AppHandle) {
    let Some(bar) = app.get_webview_window("bar") else { return };
    let state = app.state::<App>();
    let (ready, dragging, dictating) = {
        let window = state.bar.locked();
        (window.ready, window.dragging, window.dictating.is_some())
    };
    let pill = state.settings().always_show_bar;
    if !dictating && dragging {
        return;
    }
    let Ok(size) = bar.outer_size() else { return };
    let spot = target(app, &bar, size);
    let hidden = !dictating && (!pill || !ready || spot.is_some_and(|(_, screen)| platform::full_screen(screen.whole)));
    let visible = bar.is_visible().unwrap_or(false);
    if hidden {
        end_list(app);
        if visible {
            let _ = bar.hide();
        }
        return;
    }
    if let Some((at, _)) = spot
        && bar.outer_position().ok() != Some(at)
    {
        let _ = bar.set_position(at);
    }
    if !visible {
        let _ = bar.show();
    }
}

/// Makes the window as big as what the page shows, keeping its edge of the screen. Called on the main thread.
pub fn fit(app: &AppHandle, size: PhysicalSize<u32>) {
    let Some(bar) = app.get_webview_window("bar") else { return };
    let dragged = {
        let window = app.state::<App>();
        let window = window.bar.locked();
        window.dragging && window.dictating.is_none()
    };
    // Size and position change in one step. While dragged, the pointer says where it is.
    match target(app, &bar, size) {
        Some((at, _)) if !dragged => platform::set_bounds(&bar, at, size),
        _ => drop(bar.set_size(size)),
    }
}

/// Moves the pill with the pointer until the mouse button is let go, then snaps it to the nearest place. The window is
/// only ever moved, never activated, so the app in use keeps the keyboard. Not on the main thread.
pub fn drag(app: &AppHandle) {
    let Some(bar) = app.get_webview_window("bar") else { return };
    let state = app.state::<App>();
    if !state.settings().always_show_bar {
        return;
    }
    end_list_now(app);
    {
        let mut window = state.bar.locked();
        if window.dragging || window.dictating.is_some() {
            return;
        }
        window.dragging = true;
    }
    // However this ends, also by a panic: a bar still held to be dragged would never be put in its place again.
    struct Dropped<'a>(&'a AppHandle);
    impl Drop for Dropped<'_> {
        fn drop(&mut self) {
            self.0.state::<App>().bar.locked().dragging = false;
        }
    }
    let dropped = Dropped(app);
    let dictating = || state.bar.locked().dictating.is_some();
    let end = Instant::now() + Duration::from_secs(60);
    while platform::button_down() && !dictating() && Instant::now() < end {
        if let (Ok(pointer), Ok(size)) = (bar.cursor_position(), bar.outer_size()) {
            let centre = |p: f64, length: u32| p as i32 - length as i32 / 2;
            let at = PhysicalPosition::new(centre(pointer.x, size.width), centre(pointer.y, size.height));
            let _ = bar.set_position(at);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // A dictation that began meanwhile has taken the bar: it stays where it was kept before.
    if !dictating()
        && let Ok(pointer) = bar.cursor_position()
        && let Ok(Some(monitor)) = bar.monitor_from_point(pointer.x, pointer.y)
    {
        let edge = spot::nearest(Screen::from(&monitor).work, pointer.x, pointer.y);
        let place = Place { edge, monitor: monitor.name().cloned() };
        if let Err(e) = state.store.save_bar_place(&place) {
            log::warn("bar position", &e);
        }
        state.bar.locked().place = place;
    }
    drop(dropped);
    changed(app);
}

/// The short form of why push to talk can't be watched for.
pub fn watcher_reason(keys: &str) -> String {
    if cfg!(target_os = "macos") && hold::modifiers_only(keys).is_some() {
        "Needs Accessibility permission. Open VoiceFlow.".into()
    } else {
        format!("Can't watch for {keys}. Open VoiceFlow.")
    }
}
