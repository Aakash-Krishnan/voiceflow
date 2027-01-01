//! Watches for a push-to-talk choice made of modifiers only, such as Fn, or of a mouse button. NOT TESTED on a Mac.
//!
//! The monitors see keys pressed in any app, once the user allows VoiceFlow under Accessibility. They look only at
//! whether it is a modifier, Escape or something else. No key is recorded, kept or logged. They can't keep a key from
//! the other apps, nor a mouse button. The decisions are made in `hold.rs` and `button.rs`, on a thread of their own.
use super::{Sink, button, chosen, running};
use crate::{
    button as click,
    hold::{self, Action, Key, Machine},
    log,
};
use block2::RcBlock;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
use std::{
    ptr::NonNull,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
}

/// The modifier flags, the same in AppKit and Core Graphics, and the key each stands for. Left and right are not told
/// apart here.
const FLAGS: [(u64, u16); 5] = [
    (1 << 17, hold::LSHIFT),
    (1 << 18, hold::LCTRL),
    (1 << 19, hold::LALT),
    (1 << 20, hold::LSUPER),
    (1 << 23, hold::FNKEY),
];
const FN_KEY_CODE: u16 = 63;
/// Some keyboards send this as well when the globe key is pressed.
const GLOBE_KEY_CODE: u16 = 179;
const ESCAPE_KEY_CODE: u16 = 53;
const CAPS_LOCK_KEY_CODE: u16 = 57;

enum Input {
    Flags {
        keys: u16,
        code: u16,
    },
    Key(Key),
    /// A mouse button other than the two main ones, by its number.
    Button {
        number: isize,
        down: bool,
    },
    Typing,
}

/// Mouse button numbers, and what `button.rs` calls them.
const BUTTONS: [(isize, u8); 3] = [(2, click::MIDDLE), (3, click::BACK), (4, click::FORWARD)];

static INPUT: OnceLock<Sender<Input>> = OnceLock::new();
/// When VoiceFlow last typed or pasted, in milliseconds: the monitors see that too.
static INJECTED: AtomicU64 = AtomicU64::new(0);

fn millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn injected() {
    INJECTED.store(millis(), Ordering::Relaxed);
}

fn keys_of(flags: u64) -> u16 {
    FLAGS.iter().filter(|f| flags & f.0 != 0).fold(0, |all, f| all | f.1)
}

fn see(to: &Sender<Input>, event: &NSEvent) {
    let kind = event.r#type();
    let input = if kind == NSEventType::FlagsChanged {
        let code = event.keyCode();
        if code == CAPS_LOCK_KEY_CODE {
            Input::Key(Key::Other)
        } else {
            Input::Flags { keys: keys_of(event.modifierFlags().bits() as u64), code }
        }
    } else if kind == NSEventType::KeyDown {
        let code = event.keyCode();
        if code == GLOBE_KEY_CODE || millis().saturating_sub(INJECTED.load(Ordering::Relaxed)) < 150 {
            return;
        }
        Input::Key(if code == ESCAPE_KEY_CODE { Key::Escape } else { Key::Other })
    } else if kind == NSEventType::OtherMouseDown || kind == NSEventType::OtherMouseUp {
        Input::Button { number: event.buttonNumber(), down: kind == NSEventType::OtherMouseDown }
    } else {
        Input::Key(Key::Other) // a mouse button
    };
    let _ = to.send(input);
}

/// Has to be called on the main thread. False without the Accessibility permission.
pub fn start(sink: Sink, button: Sink) -> bool {
    let (tx, rx) = mpsc::channel();
    let _ = INPUT.set(tx.clone());
    std::thread::spawn(move || {
        // Started again after a panic, with what was under way ended.
        while !log::survive("keyboard watcher", || watch(&rx, &sink, &button)) {
            sink(Action::Finish);
            button(Action::Finish);
        }
    });
    let mask = NSEventMask::FlagsChanged
        | NSEventMask::KeyDown
        | NSEventMask::LeftMouseDown
        | NSEventMask::RightMouseDown
        | NSEventMask::OtherMouseDown
        | NSEventMask::OtherMouseUp;
    // Events for other apps.
    let elsewhere = tx.clone();
    let block = RcBlock::new(move |event: NonNull<NSEvent>| {
        // SAFETY: the event is alive for the call.
        see(&elsewhere, unsafe { event.as_ref() });
    });
    // The monitors stay for as long as the app runs.
    std::mem::forget(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block));
    // Events for our own windows.
    let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: the event is alive for the call.
        see(&tx, unsafe { event.as_ref() });
        event.as_ptr()
    });
    // SAFETY: the block returns the event it was given.
    std::mem::forget(unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) });
    ready()
}

pub fn ready() -> bool {
    // SAFETY: no preconditions.
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Text is about to be inserted. Nothing is released on a Mac: Fn doesn't turn typing into shortcuts, and with other
/// modifiers the text waits.
pub fn release_for_typing() {
    if let Some(input) = INPUT.get() {
        let _ = input.send(Input::Typing);
    }
}

fn watch(input: &Receiver<Input>, sink: &Sink, button_sink: &Sink) {
    let began = Instant::now();
    let mut machine = Machine::default();
    let mut keys = 0;
    let mut clicks = click::Machine::default();
    // The button was up at the last tick, though no release arrived.
    let mut missing = false;
    loop {
        let got = if machine.active() || clicks.waiting() {
            input.recv_timeout(Duration::from_millis(15))
        } else {
            input.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let now = began.elapsed().as_millis() as u64;
        let act = |action: Option<hold::Action>| {
            if let Some(action) = action {
                sink(action);
            }
        };
        let act_button = |action: Option<hold::Action>| {
            if let Some(action) = action {
                button_sink(action);
            }
        };
        act(machine.choose(chosen()));
        act_button(clicks.choose(button()));
        match got {
            Ok(Input::Flags { keys: mut new, code }) => {
                // Arrow and function keys carry the Fn flag too: only the Fn key itself may press it.
                if code != FN_KEY_CODE && keys & hold::FNKEY == 0 {
                    new &= !hold::FNKEY;
                }
                for bit in FLAGS.map(|f| f.1) {
                    if (keys ^ new) & bit != 0 {
                        act(machine.key(now, Key::Modifier(bit), new & bit != 0, running()).action);
                    }
                }
                keys = new;
            }
            Ok(Input::Key(key)) => {
                act(machine.key(now, key, true, running()).action);
                // Releases of these are not watched.
                machine.key(now, key, false, running());
            }
            Ok(Input::Button { number, down }) => {
                let pressed = BUTTONS.iter().find(|b| b.0 == number).map_or(click::OFF, |b| b.1);
                let reply =
                    if down { clicks.press(now, pressed, running()) } else { clicks.release(now, pressed, running()) };
                act_button(reply.action);
                // Any other button with the modifiers means another shortcut.
                if down && !reply.swallow {
                    act(machine.key(now, Key::Other, true, running()).action);
                    machine.key(now, Key::Other, false, running());
                }
            }
            Ok(Input::Typing) => {
                machine.typing();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if machine.active() {
            // Releases that never arrived. Presses are taken from the events only.
            // SAFETY: 0 is the combined session state; no other preconditions.
            let lost = keys & !keys_of(unsafe { CGEventSourceFlagsState(0) });
            keys &= !lost;
            act(machine.lost(now, lost, running()));
            act(machine.tick(now, false, running()).action);
        }
        if clicks.waiting() {
            let number = BUTTONS.iter().find(|b| b.1 == clicks.chosen()).map_or(0, |b| b.0);
            // SAFETY: 0 is the combined session state; no other preconditions.
            let up = !unsafe { CGEventSourceButtonState(0, number as u32) };
            // Two ticks in a row: the release may still be on its way.
            if up && missing {
                act_button(clicks.lost());
            } else {
                act_button(clicks.tick(now, running()));
            }
            missing = up;
        }
    }
}
