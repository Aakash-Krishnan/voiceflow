use crate::spot::Area;
use enigo::Key;
use std::process::Command;

/// Command+V, with V by its key code: a character would depend on the keyboard layout.
pub fn paste_keys() -> (Key, Key) {
    (Key::Meta, Key::Other(9))
}

pub fn private_set(clipboard: &mut arboard::Clipboard) -> arboard::Set<'_> {
    clipboard.set()
}

pub fn modifiers_down() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    // SAFETY: 0 is the combined session state; no other preconditions.
    let flags = unsafe { CGEventSourceFlagsState(0) };
    flags & 0x001E_0000 != 0 // shift, control, option, command
}

/// Whether the main mouse button is down.
pub fn button_down() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
    }
    // SAFETY: 0 is the combined session state and the left button; no other preconditions.
    unsafe { CGEventSourceButtonState(0, 0) }
}

/// Not needed: a full-screen app has a space of its own on a Mac.
pub fn full_screen(_screen: Area) -> bool {
    false
}

/// Makes VoiceFlow the active app, so that the bar can be typed in. A "window" is a process id here.
pub fn take_keyboard(_bar: usize) -> bool {
    activate(std::process::id() as usize)
}

pub fn give_keyboard(app: usize) {
    activate(app);
}

pub fn has_keyboard(_bar: usize) -> bool {
    front_window().is_some_and(|(_, own)| own)
}

pub fn window_exists(app: usize) -> bool {
    running(app).is_some()
}

fn running(pid: usize) -> Option<objc2::rc::Retained<objc2_app_kit::NSRunningApplication>> {
    objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(pid as _)
}

fn activate(pid: usize) -> bool {
    let options = objc2_app_kit::NSApplicationActivationOptions::empty();
    running(pid).is_some_and(|app| app.activateWithOptions(options))
}

/// The app in front, and whether it is ours.
pub fn front_window() -> Option<(usize, bool)> {
    let app = objc2_app_kit::NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = app.processIdentifier();
    (pid > 0).then_some((pid as usize, pid as u32 == std::process::id()))
}

pub fn os_version() -> String {
    let version = Command::new("/usr/bin/sw_vers").arg("-productVersion").output();
    let version = version.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string()).unwrap_or_default();
    format!("macOS {version}")
}

/// Shows the file in Finder.
pub fn reveal(file: &std::path::Path) -> bool {
    Command::new("/usr/bin/open").arg("-R").arg(file).status().is_ok_and(|status| status.success())
}

pub struct Mute;

fn script(line: &str) -> Option<String> {
    let out = Command::new("/usr/bin/osascript").args(["-e", line]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

impl Mute {
    /// None if the sound was already muted or can't be controlled.
    pub fn new() -> Option<Self> {
        if script("output muted of (get volume settings)")? != "false" {
            return None;
        }
        script("set volume output muted true")?;
        Some(Self)
    }
}

impl Drop for Mute {
    fn drop(&mut self) {
        script("set volume output muted false");
    }
}
