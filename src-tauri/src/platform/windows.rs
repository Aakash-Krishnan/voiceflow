use super::BORROWING;
use crate::{
    keyboard,
    spot::{self, Area},
};
use arboard::SetExtWindows;
use enigo::Key;
use std::{os::windows::process::CommandExt, sync::atomic::Ordering};
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Media::Audio::{Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender},
    System::{
        Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
        Threading::{AttachThreadInput, GetCurrentThreadId},
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT,
        },
        Shell::{DefSubclassProc, QUNS_PRESENTATION_MODE, SHQueryUserNotificationState, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_STYLE, GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindowLongW, GetWindowRect,
            GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW, SWP_NOACTIVATE,
            SWP_NOZORDER, SetForegroundWindow, SetWindowPos, WA_INACTIVE, WM_ACTIVATE, WM_APP, WS_CAPTION,
        },
    },
};

/// Keeps what VoiceFlow puts on the clipboard out of Windows' clipboard sync, which would send it off this computer.
pub fn private_set(clipboard: &mut arboard::Clipboard) -> arboard::Set<'_> {
    clipboard.set().exclude_from_cloud()
}

/// Ctrl+V, with V by its key code: a character would depend on the keyboard layout.
pub fn paste_keys() -> (Key, Key) {
    (Key::Control, Key::V)
}

pub fn modifiers_down() -> bool {
    // SAFETY: no preconditions.
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| unsafe { GetAsyncKeyState(k.0.into()) } < 0)
}

/// Whether a mouse button is down. Either of the two: the user may have swapped them.
pub fn button_down() -> bool {
    // SAFETY: no preconditions.
    [VK_LBUTTON, VK_RBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0.into()) } < 0)
}

/// Whether the app in front fills all of `screen`, such as a video or a game, or Windows is set to presenting. A
/// maximized window is not full screen, even where a hidden taskbar lets it reach every edge.
pub fn full_screen(screen: Area) -> bool {
    // SAFETY: no preconditions.
    if unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| state == QUNS_PRESENTATION_MODE) {
        return true;
    }
    let Some((window, false)) = front_window() else { return false };
    let window = HWND(window as *mut _);
    let mut rect = RECT::default();
    let mut class = [0u16; 32];
    // SAFETY: the handle may have gone meanwhile, which these calls report; the pointers are valid for each call.
    let (shown, rect_read, maximized, length) = unsafe {
        let shown = window != GetShellWindow() && IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool();
        let rect_read = GetWindowRect(window, &mut rect).is_ok();
        let captioned = GetWindowLongW(window, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        (shown, rect_read, captioned && IsZoomed(window).as_bool(), GetClassNameW(window, &mut class))
    };
    // The desktop fills the screen too.
    let desktop = matches!(String::from_utf16_lossy(&class[..length.max(0) as usize]).as_str(), "Progman" | "WorkerW");
    let area = Area { x: rect.left, y: rect.top, width: rect.right - rect.left, height: rect.bottom - rect.top };
    shown && rect_read && !maximized && !desktop && spot::covers(area, screen)
}

/// Moves and resizes a window of ours in one step, so that it is never drawn half done, and without giving it the
/// keyboard. `size` is that of its content.
pub fn set_bounds(window: &WebviewWindow, at: PhysicalPosition<i32>, size: PhysicalSize<u32>) {
    let (Ok(handle), Ok(outer), Ok(inner)) = (window.hwnd(), window.outer_size(), window.inner_size()) else { return };
    let width = size.width + outer.width.saturating_sub(inner.width);
    let height = size.height + outer.height.saturating_sub(inner.height);
    let flags = SWP_NOACTIVATE | SWP_NOZORDER;
    // SAFETY: the handle is that of a window that is alive.
    let _ = unsafe { SetWindowPos(HWND(handle.0), None, at.x, at.y, width as i32, height as i32, flags) };
}

/// Posted by the bar to itself: give the keyboard back to the window in `wparam`.
const GIVE_BACK: u32 = WM_APP + 0x56;

/// Keeps a click on the bar from taking the keyboard from our own window. Not being focusable is enough only while
/// another app is in front, and so would answering `WM_MOUSEACTIVATE`: the web view asks for the focus itself.
pub fn give_back_after_clicks(bar: usize) {
    // SAFETY: called on the thread that made the window, and the procedure lives as long as the program.
    let _ = unsafe { SetWindowSubclass(HWND(bar as *mut _), Some(bar_procedure), 1, 0) };
}

unsafe extern "system" fn bar_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let borrowing = || BORROWING.load(Ordering::Acquire);
    if message == WM_ACTIVATE
        && wparam.0 & 0xFFFF != WA_INACTIVE as usize
        && let Some(from) = keyboard::taken_by_a_click(borrowing(), lparam.0 as usize)
    {
        // Afterwards: the activation is still going on.
        // SAFETY: the window is the one this message is for.
        let _ = unsafe { PostMessageW(Some(window), GIVE_BACK, WPARAM(from), LPARAM(0)) };
    }
    if message == GIVE_BACK {
        // Not to a window that has been closed to the tray or minimized meanwhile.
        let from = HWND(wparam.0 as *mut _);
        // SAFETY: a handle that is gone is reported by these calls.
        let shown = unsafe { IsWindowVisible(from).as_bool() && !IsIconic(from).as_bool() };
        // SAFETY: no preconditions.
        if shown && !borrowing() && unsafe { GetForegroundWindow() } == window {
            set_foreground(wparam.0);
        }
        return LRESULT(0);
    }
    // SAFETY: passes on the arguments this procedure was given.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// Brings the bar's window to the front, so that it can be typed in. Windows may refuse.
pub fn take_keyboard(bar: usize) -> bool {
    set_foreground(bar)
}

/// Gives the keyboard back to a window that had it.
pub fn give_keyboard(window: usize) {
    set_foreground(window);
}

pub fn has_keyboard(bar: usize) -> bool {
    front_window().is_some_and(|(window, _)| window == bar)
}

pub fn window_exists(window: usize) -> bool {
    // SAFETY: any value is allowed; one that is no window is reported.
    unsafe { IsWindow(Some(HWND(window as *mut _))) }.as_bool()
}

/// Puts a window in front. Windows allows that to the app that has the keyboard or got the last input. A click on the
/// bar goes to the web view's own process, so when refused this asks again while sharing the input of the thread in
/// front. No key is pressed for it.
fn set_foreground(window: usize) -> bool {
    let window = HWND(window as *mut _);
    // SAFETY: a handle that is gone is reported by these calls; the input is detached again before returning.
    unsafe {
        if SetForegroundWindow(window).as_bool() && GetForegroundWindow() == window {
            return true;
        }
        let (own, front) = (GetCurrentThreadId(), GetWindowThreadProcessId(GetForegroundWindow(), None));
        if front != 0 && front != own && AttachThreadInput(own, front, true).as_bool() {
            let _ = SetForegroundWindow(window);
            let _ = AttachThreadInput(own, front, false);
        }
        GetForegroundWindow() == window
    }
}

/// The window in front, and whether it is ours.
pub fn front_window() -> Option<(usize, bool)> {
    // SAFETY: no preconditions; the process id pointer is valid for the call.
    unsafe {
        let window = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        (!window.is_invalid()).then_some((window.0 as usize, process == std::process::id()))
    }
}

/// The system's version. Asked of `RtlGetVersion`, which, unlike the documented call, gives it whatever the program's
/// manifest says.
pub fn os_version() -> String {
    /// `OSVERSIONINFOW`.
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(version: *mut Version) -> i32;
    }
    let size = size_of::<Version>() as u32;
    let mut version = Version { size, major: 0, minor: 0, build: 0, platform: 0, service_pack: [0; 128] };
    // SAFETY: the structure is laid out as the call expects, has its size set and is valid for writing.
    if unsafe { RtlGetVersion(&mut version) } != 0 {
        return "Windows".into();
    }
    format!("Windows {}.{}.{}", version.major, version.minor, version.build)
}

/// Shows the file in Explorer.
pub fn reveal(file: &std::path::Path) -> bool {
    // Explorer reads its command line its own way: the quotes go around the path only.
    let select = format!("/select,\"{}\"", file.display());
    // Its exit code says nothing.
    std::process::Command::new("explorer.exe").raw_arg(select).spawn().is_ok()
}

pub struct Mute(IAudioEndpointVolume);

impl Mute {
    /// None if the sound was already muted or can't be controlled.
    pub fn new() -> Option<Self> {
        // SAFETY: COM is initialized on this thread first; it stays initialized for the thread's life.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let speakers = devices.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let volume: IAudioEndpointVolume = speakers.Activate(CLSCTX_ALL, None).ok()?;
            if volume.GetMute().ok()?.as_bool() {
                return None;
            }
            volume.SetMute(true, std::ptr::null()).ok()?;
            Some(Self(volume))
        }
    }
}

impl Drop for Mute {
    fn drop(&mut self) {
        // SAFETY: the interface is alive.
        let _ = unsafe { self.0.SetMute(false, std::ptr::null()) };
    }
}
