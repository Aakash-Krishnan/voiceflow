//! Watches the keyboard for a push-to-talk choice made of modifiers only, with a low-level hook on its own thread.
//!
//! Privacy: the hook sees every key, but looks only at whether it is a modifier, Escape or something else. No key is
//! recorded, kept or logged. The decisions are made in `hold.rs`.
//!
//! All state lives on the hook's thread, so there are no locks, and the callback returns in microseconds.
use super::{Sink, button, chosen, running};
use crate::{
    button as click,
    hold::{self, Key, Machine, Reply},
    log,
};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    time::Instant,
};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        StationsAndDesktops::{CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop},
        Threading::GetCurrentThreadId,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
            KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, PeekMessageW,
            PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN,
            WM_SYSKEYDOWN, WM_TIMER,
        },
    },
};

/// Text is about to be inserted: release the held keys.
const TYPING: u32 = WM_APP;
/// Press the key that does nothing.
const MASK: u32 = WM_APP + 1;
/// A virtual key code that Windows assigns to nothing.
const NOTHING: u16 = 0xE8;
/// How often time, the mouse and lost releases are looked at while a modifier is down.
const FAST_MS: u32 = 15;
/// And while none is: the hook is put back then, in case Windows has removed it for being slow.
const IDLE_MS: u32 = 30_000;

/// Physical key, its virtual key code, and whether it is an "extended" key.
const MODIFIERS: [(u16, u16, bool); 8] = [
    (hold::LCTRL, 0xA2, false),
    (hold::RCTRL, 0xA3, true),
    (hold::LALT, 0xA4, false),
    (hold::RALT, 0xA5, true),
    (hold::LSHIFT, 0xA0, false),
    (hold::RSHIFT, 0xA1, false),
    (hold::LSUPER, 0x5B, true),
    (hold::RSUPER, 0x5C, true),
];

/// The hook thread; 0 if there is no hook.
static THREAD: AtomicU32 = AtomicU32::new(0);

struct Watcher {
    machine: Machine,
    sink: Sink,
    began: Instant,
    hook: HHOOK,
    timer: usize,
    fast: bool,
    last_tick: u64,
    /// Keys the system reported up at the last tick, though no release arrived.
    missing: u16,
}

thread_local! {
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Watcher) -> T) -> Option<T> {
    WATCHER.with(|w| w.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Starts the hook. False if Windows refused it.
pub fn start(sink: Sink) -> bool {
    let (started, wait) = mpsc::channel();
    std::thread::spawn(move || run(sink, started));
    wait.recv().unwrap_or(false)
}

pub fn ready() -> bool {
    THREAD.load(Ordering::Acquire) != 0
}

/// Asks for the held keys to be released, which happens shortly after. Does nothing unless they are push to talk.
pub fn release_for_typing() {
    post(THREAD.load(Ordering::Acquire), TYPING);
}

fn post(thread: u32, message: u32) {
    if thread != 0 {
        // SAFETY: no preconditions; a message to a thread that has gone is dropped.
        let _ = unsafe { PostThreadMessageW(thread, message, WPARAM(0), LPARAM(0)) };
    }
}

fn install() -> Option<HHOOK> {
    // SAFETY: the callback has the required signature and lives as long as the program.
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(callback), Some(module.into()), 0).ok()
    }
}

fn run(sink: Sink, started: mpsc::Sender<bool>) {
    let mut message = MSG::default();
    // SAFETY: the pointer is valid for the call, which only creates this thread's message queue.
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
    let Some(hook) = install() else {
        let _ = started.send(false);
        return;
    };
    // SAFETY: a timer of this thread, without a window or callback.
    let timer = unsafe { SetTimer(None, 0, IDLE_MS, None) };
    let watcher = Watcher {
        machine: Machine::default(),
        sink,
        began: Instant::now(),
        hook,
        timer,
        fast: false,
        last_tick: 0,
        missing: 0,
    };
    WATCHER.with(|w| *w.borrow_mut() = Some(watcher));
    // SAFETY: no preconditions.
    let thread = unsafe { GetCurrentThreadId() };
    THREAD.store(thread, Ordering::Release);
    let _ = started.send(true);
    // The hook is called from inside GetMessageW.
    // SAFETY: the pointer is valid for the call.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // A panic must not end the thread, and push to talk with it.
        let handled = log::survive("keyboard watcher", || match message.message {
            WM_TIMER => {
                if with(Watcher::tick).unwrap_or(false) {
                    send(&[(NOTHING, false, false), (NOTHING, true, false)]);
                }
            }
            MASK => send(&[(NOTHING, false, false), (NOTHING, true, false)]),
            TYPING => {
                let keys = with(|w| w.machine.typing()).unwrap_or(0);
                if keys != 0 {
                    // The nothing key first: a release right after the press would open a menu or change the keyboard.
                    let mut events = vec![(NOTHING, false, false), (NOTHING, true, false)];
                    events.extend(MODIFIERS.iter().filter(|m| keys & m.0 != 0).map(|m| (m.1, true, m.2)));
                    // Only releases are ever injected, so this can't leave a key stuck down. No borrow is held: the
                    // hook runs while this call does.
                    send(&events);
                }
            }
            _ => {}
        });
        if !handled {
            // What was under way is ended, so that it doesn't go on for ever.
            with(|w| {
                let action = w.machine.reset();
                w.act(action);
                w.retime();
            });
        }
    }
    THREAD.store(0, Ordering::Release);
}

/// Injects key events, each marked as ours: virtual key, whether it is a release, whether it is an extended key.
fn send(events: &[(u16, bool, bool)]) {
    let inputs: Vec<INPUT> = events
        .iter()
        .map(|&(vk, up, extended)| {
            let mut flags = KEYBD_EVENT_FLAGS::default();
            if up {
                flags |= KEYEVENTF_KEYUP;
            }
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            // SAFETY: no preconditions.
            let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) } as u16;
            let ki =
                KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: super::MARK };
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
        })
        .collect();
    // SAFETY: the slice holds complete INPUT values of the size given.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

fn down(vk: u16) -> bool {
    // SAFETY: no preconditions.
    unsafe { GetAsyncKeyState(vk.into()) < 0 }
}

/// A button that means another shortcut: any but the one chosen for push to talk.
fn mouse_down() -> bool {
    let ours = button();
    let buttons =
        [(0x01, click::OFF), (0x02, click::OFF), (0x04, click::MIDDLE), (0x05, click::BACK), (0x06, click::FORWARD)];
    buttons.into_iter().any(|(vk, which)| (which == click::OFF || which != ours) && down(vk))
}

/// False while the lock screen or a permission prompt has the keyboard.
pub(super) fn desktop_visible() -> bool {
    // SAFETY: the handle is closed again right away.
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) {
            Ok(desktop) => {
                let _ = CloseDesktop(desktop);
                true
            }
            Err(_) => false,
        }
    }
}

impl Watcher {
    fn now(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    fn act(&self, action: Option<hold::Action>) {
        if let Some(action) = action {
            (self.sink)(action);
        }
    }

    /// Ticks often while a modifier is down, and rarely otherwise.
    fn retime(&mut self) {
        let fast = self.machine.active();
        if fast != self.fast {
            self.fast = fast;
            self.last_tick = self.now();
            // SAFETY: replaces this thread's own timer.
            self.timer = unsafe { SetTimer(None, self.timer, if fast { FAST_MS } else { IDLE_MS }, None) };
        }
    }

    fn key(&mut self, key: Key, down: bool) -> Reply {
        let action = self.machine.choose(chosen());
        self.act(action);
        let reply = self.machine.key(self.now(), key, down, running());
        self.act(reply.action);
        self.retime();
        reply
    }

    /// Returns whether to press the key that does nothing.
    fn tick(&mut self) -> bool {
        let action = self.machine.choose(chosen());
        self.act(action);
        if !self.machine.active() {
            self.retime();
            if let Some(hook) = install() {
                // SAFETY: the handle is that of our own hook.
                let _ = unsafe { UnhookWindowsHookEx(std::mem::replace(&mut self.hook, hook)) };
            }
            return false;
        }
        let now = self.now();
        // Asleep, or behind the lock screen: releases may have gone unseen.
        let gone = now - self.last_tick > 2000 || (self.machine.has_released() && !desktop_visible());
        self.last_tick = now;
        if gone {
            let action = self.machine.reset();
            self.act(action);
            self.retime();
            return false;
        }
        // A release that never arrived. Two ticks in a row: the system may not have caught up with a press.
        let held = self.machine.held();
        let missing = MODIFIERS.iter().filter(|m| held & m.0 != 0 && !down(m.1)).fold(0, |all, m| all | m.0);
        let action = self.machine.lost(now, missing & self.missing, running());
        self.act(action);
        self.missing = missing;
        let reply = self.machine.tick(now, mouse_down(), running());
        self.act(reply.action);
        self.retime();
        reply.mask
    }
}

/// True if the key is to be kept from other apps.
fn on_key(vk: u32, down: bool) -> bool {
    let key = match vk as u16 {
        // The generic codes come from injected input only.
        0x10 => Key::Modifier(hold::LSHIFT),
        0x11 => Key::Modifier(hold::LCTRL),
        0x12 => Key::Modifier(hold::LALT),
        0x1B => Key::Escape,
        // Keys that stand for nothing, which other tools press for the same reason we do.
        NOTHING | 0xFF => return false,
        // Browser, volume and media keys are in no shortcut with modifiers, and headsets press them by themselves.
        0xA6..=0xB7 => return false,
        vk => MODIFIERS.iter().find(|m| m.1 == vk).map_or(Key::Other, |m| Key::Modifier(m.0)),
    };
    let reply = with(|w| w.key(key, down)).unwrap_or_default();
    if reply.mask {
        // Posted, not sent from inside the hook.
        // SAFETY: no preconditions.
        post(unsafe { GetCurrentThreadId() }, MASK);
    }
    reply.swallow
}

unsafe extern "system" fn callback(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for this hook and code, Windows passes a pointer to a KBDLLHOOKSTRUCT that lives for the call.
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        // Our own typing and releases are not the user's. Other injected input counts like the keyboard.
        if event.dwExtraInfo != super::MARK {
            let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            // A panic must not cross into Windows.
            if std::panic::catch_unwind(|| on_key(event.vkCode, down)).unwrap_or(false) {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: passes on what we were given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
