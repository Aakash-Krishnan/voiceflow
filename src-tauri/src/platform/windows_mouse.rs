//! Watches for a push-to-talk mouse button, with a low-level hook on its own thread. Such a hook is told of every move of
//! the mouse, so it is there only while a button is chosen.
//!
//! The chosen button's press and release are kept from other apps. Everything else is passed on at once, and nothing is
//! recorded or logged. The decisions are made in `button.rs`.
//!
//! Windows doesn't count an event that a hook kept as input, so the button can't be asked about afterwards: a release
//! that never arrives shows only as the lock screen, sleep or the next press.
//!
//! All state lives on the hook's thread, so there are no locks, and the callback returns in microseconds.
use super::{Sink, button, keys::desktop_visible, running};
use crate::{
    button::{self as click, Machine},
    log,
};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicU32, Ordering},
    time::Instant,
};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, KillTimer, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
        PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_APP, WM_MBUTTONDOWN,
        WM_MBUTTONUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP,
    },
};

/// The choice of button has changed, or the hook is no longer needed.
const CHANGED: u32 = WM_APP;
/// How often time is looked at while the button is down.
const FAST_MS: u32 = 15;
/// And while it isn't: the hook is put back then, in case Windows has removed it for being slow.
const IDLE_MS: u32 = 30_000;

/// The hook thread; 0 if there is none.
static THREAD: AtomicU32 = AtomicU32::new(0);

struct Watcher {
    machine: Machine,
    sink: Sink,
    began: Instant,
    hook: Option<HHOOK>,
    timer: usize,
    /// Of the timer; 0 if there is none.
    every: u32,
    last_tick: u64,
}

thread_local! {
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Watcher) -> T) -> Option<T> {
    WATCHER.with(|w| w.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Starts the thread. It hooks the mouse only once a button is chosen.
pub fn start(sink: Sink) {
    std::thread::spawn(move || run(sink));
}

/// The choice of button has changed.
pub fn changed() {
    post(THREAD.load(Ordering::Acquire));
}

fn post(thread: u32) {
    if thread != 0 {
        // SAFETY: no preconditions; a message to a thread that has gone is dropped.
        let _ = unsafe { PostThreadMessageW(thread, CHANGED, WPARAM(0), LPARAM(0)) };
    }
}

fn install() -> Option<HHOOK> {
    // SAFETY: the callback has the required signature and lives as long as the program.
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        SetWindowsHookExW(WH_MOUSE_LL, Some(callback), Some(module.into()), 0).ok()
    }
}

fn unhook(hook: HHOOK) {
    // SAFETY: the handle is that of our own hook.
    let _ = unsafe { UnhookWindowsHookEx(hook) };
}

fn run(sink: Sink) {
    let mut message = MSG::default();
    // SAFETY: the pointer is valid for the call, which only creates this thread's message queue.
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
    let watcher = Watcher {
        machine: Machine::default(),
        sink,
        began: Instant::now(),
        hook: None,
        timer: 0,
        every: 0,
        last_tick: 0,
    };
    WATCHER.with(|w| *w.borrow_mut() = Some(watcher));
    // SAFETY: no preconditions.
    let thread = unsafe { GetCurrentThreadId() };
    THREAD.store(thread, Ordering::Release);
    with(Watcher::refresh);
    // The hook is called from inside GetMessageW.
    // SAFETY: the pointer is valid for the call.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // A panic must not end the thread, and the mouse button with it.
        let handled = log::survive("mouse watcher", || match message.message {
            WM_TIMER => drop(with(Watcher::tick)),
            CHANGED => drop(with(Watcher::refresh)),
            _ => {}
        });
        if !handled {
            with(|w| {
                let action = w.machine.lost();
                w.act(action);
                w.retime();
            });
        }
    }
    THREAD.store(0, Ordering::Release);
}

impl Watcher {
    fn now(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    fn act(&self, action: Option<crate::hold::Action>) {
        if let Some(action) = action {
            (self.sink)(action);
        }
    }

    /// Takes up the choice of button, and hooks the mouse or lets it go.
    fn refresh(&mut self) {
        let action = self.machine.choose(button());
        self.act(action);
        match (self.machine.watching(), self.hook) {
            // Tried again at the next tick if Windows refuses.
            (true, None) => self.hook = install(),
            (false, Some(hook)) => {
                unhook(hook);
                self.hook = None;
            }
            _ => {}
        }
        self.retime();
    }

    /// Ticks often while the button is down, rarely while one is chosen, and otherwise not at all.
    fn retime(&mut self) {
        let every = match (self.machine.waiting(), self.machine.watching()) {
            (true, _) => FAST_MS,
            (false, true) => IDLE_MS,
            (false, false) => 0,
        };
        if every == self.every {
            return;
        }
        self.every = every;
        self.last_tick = self.now();
        // SAFETY: a timer of this thread, without a window or callback: made, replaced or removed.
        unsafe {
            if every == 0 {
                let _ = KillTimer(None, self.timer);
                self.timer = 0;
            } else {
                self.timer = SetTimer(None, self.timer, every, None);
            }
        }
    }

    fn tick(&mut self) {
        self.refresh();
        if !self.machine.waiting() {
            if let Some(old) = self.hook
                && let Some(new) = install()
            {
                unhook(old);
                self.hook = Some(new);
            }
            return;
        }
        let now = self.now();
        // Asleep, or behind the lock screen: the release may have gone unseen.
        let gone = now - self.last_tick > 2000 || !desktop_visible();
        self.last_tick = now;
        let action = if gone { self.machine.lost() } else { self.machine.tick(now, running()) };
        self.act(action);
        self.retime();
    }

    /// True if the event is to be kept from other apps.
    fn button(&mut self, pressed: u8, down: bool) -> bool {
        let action = self.machine.choose(button());
        self.act(action);
        let now = self.now();
        let reply = if down {
            self.machine.press(now, pressed, running())
        } else {
            self.machine.release(now, pressed, running())
        };
        self.act(reply.action);
        self.retime();
        if !self.machine.watching() {
            // Unhooked once this call is over.
            // SAFETY: no preconditions.
            post(unsafe { GetCurrentThreadId() });
        }
        reply.swallow
    }
}

unsafe extern "system" fn callback(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let message = wparam.0 as u32;
    // Moves, wheels and the other buttons go straight on.
    if code == HC_ACTION as i32 && matches!(message, WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP) {
        // SAFETY: for this hook and code, Windows passes a pointer to a MSLLHOOKSTRUCT that lives for the call.
        let event = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if event.dwExtraInfo != super::MARK {
            let pressed = match (message, event.mouseData >> 16) {
                (WM_MBUTTONDOWN | WM_MBUTTONUP, _) => click::MIDDLE,
                (_, 1) => click::BACK,
                (_, 2) => click::FORWARD,
                _ => click::OFF,
            };
            let down = matches!(message, WM_MBUTTONDOWN | WM_XBUTTONDOWN);
            // A panic must not cross into Windows.
            if std::panic::catch_unwind(|| with(|w| w.button(pressed, down)) == Some(true)).unwrap_or(false) {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: passes on what we were given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
